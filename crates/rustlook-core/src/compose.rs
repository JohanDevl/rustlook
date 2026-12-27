//! Writing mail: a new message, a reply, a forward.
//!
//! The body is typed in Markdown and becomes HTML when the message is saved or sent. A plain
//! text field is what GPUI edits well, Markdown keeps bold, lists and links one keystroke
//! away without leaving the keyboard, and what is sent is small, clean HTML. A message that
//! uses no Markdown at all is sent as the paragraphs it was typed as.
//!
//! Nothing here talks to a server: [`Draft`] is what the compose window edits, and
//! [`Draft::outgoing`] is what a [`MailSource`](crate::source::MailSource) saves or sends.

use std::path::{Path, PathBuf};

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use rustlook_store::{Message, Recipient};
use serde::{Deserialize, Serialize};

use crate::html::{Document, escape};

/// The files of one message may not weigh more than this. Exchange Online refuses messages
/// over 35 MB by default, and a file grows by a third when it is encoded for the mail.
pub const ATTACHMENTS_LIMIT: u64 = 25 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComposeKind {
    #[default]
    New,
    Reply,
    ReplyAll,
    Forward,
}

/// The words of the header put above a quoted message, in the language of the interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuoteLabels {
    pub from: String,
    pub sent: String,
    pub to: String,
    pub cc: String,
    pub subject: String,
    pub forwarded: String,
}

impl Default for QuoteLabels {
    fn default() -> Self {
        QuoteLabels {
            from: "From".into(),
            sent: "Sent".into(),
            to: "To".into(),
            cc: "Cc".into(),
            subject: "Subject".into(),
            forwarded: "Forwarded message".into(),
        }
    }
}

/// The message a reply or a forward starts from.
#[derive(Debug, Clone, Copy)]
pub struct Original<'a> {
    pub message: &'a Message,
    /// Its body, already sanitized.
    pub html: &'a str,
    /// When it was sent, written out for the reader.
    pub date: &'a str,
    pub labels: &'a QuoteLabels,
}

/// A file to send with the message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftAttachment {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub mime_type: String,
}

impl DraftAttachment {
    /// Describes the file at `path`. Fails when it is not a readable file.
    pub fn from_path(path: &Path) -> std::io::Result<DraftAttachment> {
        let metadata = std::fs::metadata(path)?;
        if !metadata.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "not a file",
            ));
        }
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(DraftAttachment {
            mime_type: mime_type_of(&name).to_owned(),
            path: path.to_owned(),
            name,
            size: metadata.len(),
        })
    }
}

/// A file of a forwarded message, which the server put in the draft by itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CarriedFile {
    pub name: String,
    pub size: u64,
}

/// The type of a file from its extension, for the common attachments.
pub fn mime_type_of(name: &str) -> &'static str {
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_lowercase());
    match extension.as_deref() {
        Some("pdf") => "application/pdf",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("txt" | "log" | "md") => "text/plain",
        Some("csv") => "text/csv",
        Some("html" | "htm") => "text/html",
        Some("json") => "application/json",
        Some("zip") => "application/zip",
        Some("doc") => "application/msword",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("xls") => "application/vnd.ms-excel",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Some("ppt") => "application/vnd.ms-powerpoint",
        Some("pptx") => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        Some("ics") => "text/calendar",
        Some("eml") => "message/rfc822",
        _ => "application/octet-stream",
    }
}

/// `1.4 MB`, `12 KB`, `300 B`.
pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let size = bytes as f64;
    if size >= KB * KB * KB {
        format!("{:.1} GB", size / (KB * KB * KB))
    } else if size >= KB * KB {
        format!("{:.1} MB", size / (KB * KB))
    } else if size >= KB {
        format!("{:.0} KB", size / KB)
    } else {
        format!("{bytes} B")
    }
}

/// What keeps a message from being sent, or deserves a second look before it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    NoRecipient,
    /// Something in a recipient field that is not an address.
    InvalidAddress(String),
    AttachmentsTooLarge {
        total: u64,
        limit: u64,
    },
    /// A file that was attached is gone or cannot be read.
    MissingAttachment(String),
    /// Allowed, but usually a slip.
    EmptySubject,
    /// Allowed, but usually a slip.
    EmptyBody,
}

impl Problem {
    /// Whether the message cannot be sent as it is.
    pub fn is_blocking(&self) -> bool {
        !matches!(self, Problem::EmptySubject | Problem::EmptyBody)
    }
}

/// The message being written.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub kind: ComposeKind,
    /// The id the server gave the draft, once it was saved there.
    pub remote_id: Option<String>,
    pub change_key: Option<String>,
    /// The message replied to or forwarded, by its server id.
    pub reference: Option<String>,
    pub to: Vec<Recipient>,
    pub cc: Vec<Recipient>,
    pub bcc: Vec<Recipient>,
    pub subject: String,
    /// What the user types, in Markdown.
    pub body: String,
    /// The quoted original, as HTML, placed under the body.
    pub quote: Option<String>,
    /// The files the user added.
    pub attachments: Vec<DraftAttachment>,
    /// The files of the forwarded message, known once the draft was saved.
    pub carried: Vec<CarriedFile>,
    /// Whether the forwarded message has files that the server did not put in the draft.
    pub files_left_out: bool,
}

/// What a source saves as a draft or sends.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutgoingMessage {
    /// The draft on the server to update, `None` to create one.
    pub remote_id: Option<String>,
    pub change_key: Option<String>,
    pub kind: ComposeKind,
    pub reference: Option<String>,
    pub to: Vec<Recipient>,
    pub cc: Vec<Recipient>,
    pub bcc: Vec<Recipient>,
    pub subject: String,
    pub html: String,
    /// The start of the body as plain text, for message lists.
    pub preview: String,
    /// The files to add to the draft.
    pub attachments: Vec<DraftAttachment>,
    /// The files the draft has from the message it forwards: not to be taken for ones of
    /// `attachments` that were already added.
    pub carried: Vec<CarriedFile>,
    /// The time of the device, Unix milliseconds.
    pub composed_at: i64,
}

const REPLY_PREFIXES: [&str; 5] = ["re:", "aw:", "sv:", "antw:", "rép:"];
const FORWARD_PREFIXES: [&str; 5] = ["fw:", "fwd:", "tr:", "wg:", "rv:"];

fn has_prefix(subject: &str, prefixes: &[&str]) -> bool {
    let subject = subject.trim_start().to_lowercase();
    prefixes.iter().any(|prefix| subject.starts_with(prefix))
}

/// `RE: subject`, without piling up prefixes on a thread that already has one.
pub fn reply_subject(subject: &str) -> String {
    let subject = subject.trim();
    if has_prefix(subject, &REPLY_PREFIXES) {
        subject.to_owned()
    } else {
        format!("RE: {subject}").trim_end().to_owned()
    }
}

/// `FW: subject`, without piling up prefixes.
pub fn forward_subject(subject: &str) -> String {
    let subject = subject.trim();
    if has_prefix(subject, &FORWARD_PREFIXES) {
        subject.to_owned()
    } else {
        format!("FW: {subject}").trim_end().to_owned()
    }
}

/// Whether `address` looks like `someone@some.domain`. The server has the last word.
pub fn is_valid_address(address: &str) -> bool {
    let Some((local, domain)) = address.rsplit_once('@') else {
        return false;
    };
    let plain = |text: &str| {
        !text.is_empty()
            && !text
                .chars()
                .any(|character| character.is_whitespace() || "<>(),;:\"".contains(character))
    };
    plain(local)
        && plain(domain)
        && !local.contains('@')
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains("..")
}

/// What a recipient field holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedRecipients {
    pub people: Vec<Recipient>,
    /// The entries that are not addresses, as typed.
    pub invalid: Vec<String>,
}

/// Reads `Ada Lovelace <ada@example.com>, alan@example.com; "Hopper, Grace" <grace@…>`.
/// Entries are separated by commas, semicolons or line ends; a separator inside quotes or
/// angle brackets does not count. The same address twice is kept once.
pub fn parse_recipients(text: &str) -> ParsedRecipients {
    let mut entries = Vec::new();
    let mut current = String::new();
    let (mut quoted, mut bracketed) = (false, false);
    for character in text.chars() {
        match character {
            '"' => quoted = !quoted,
            '<' if !quoted => bracketed = true,
            '>' if !quoted => bracketed = false,
            _ => {}
        }
        if matches!(character, ',' | ';' | '\n' | '\r') && !quoted && !bracketed {
            entries.push(std::mem::take(&mut current));
        } else {
            current.push(character);
        }
    }
    entries.push(current);

    let mut parsed = ParsedRecipients::default();
    for entry in entries {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let (name, address) = match (entry.rfind('<'), entry.rfind('>')) {
            (Some(open), Some(close)) if open < close => (
                entry[..open].trim().trim_matches('"').trim(),
                entry[open + 1..close].trim(),
            ),
            _ => ("", entry),
        };
        if !is_valid_address(address) {
            parsed.invalid.push(entry.to_owned());
            continue;
        }
        let known = |person: &Recipient| person.address.eq_ignore_ascii_case(address);
        if !parsed.people.iter().any(known) {
            parsed.people.push(Recipient::new(name, address));
        }
    }
    parsed
}

/// One recipient as a field shows it: `Ada Lovelace <ada@example.com>`.
pub fn format_recipient(person: &Recipient) -> String {
    let name = person.name.trim();
    if name.is_empty() || name.eq_ignore_ascii_case(&person.address) {
        person.address.clone()
    } else if name.contains([',', ';', '<', '>']) {
        format!("\"{}\" <{}>", name.replace('"', ""), person.address)
    } else {
        format!("{name} <{}>", person.address)
    }
}

/// Recipients as a field shows them, ready for [`parse_recipients`].
pub fn format_recipients(people: &[Recipient]) -> String {
    people
        .iter()
        .map(format_recipient)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The Markdown the user typed, as HTML. Raw HTML in the text is shown as text, not
/// interpreted, and a single line end is a line break, as in a mail.
pub fn markdown_to_html(markdown: &str) -> String {
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES;
    let events = Parser::new_ext(markdown, options).map(|event| match event {
        Event::Html(html) | Event::InlineHtml(html) => Event::Text(html),
        Event::SoftBreak => Event::HardBreak,
        other => other,
    });
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, events);
    html.trim_end().to_owned()
}

/// The Markdown without its marks, for previews.
fn markdown_to_text(markdown: &str) -> String {
    let mut text = String::new();
    for event in Parser::new_ext(markdown, Options::ENABLE_STRIKETHROUGH) {
        match event {
            Event::Text(part) | Event::Code(part) | Event::Html(part) | Event::InlineHtml(part) => {
                text.push_str(&part)
            }
            Event::SoftBreak | Event::HardBreak => text.push(' '),
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item) => text.push(' '),
            Event::Start(Tag::Item) if !text.ends_with(' ') && !text.is_empty() => text.push(' '),
            _ => {}
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn people_line(people: &[Recipient]) -> String {
    people
        .iter()
        .filter(|person| !person.label().is_empty())
        .map(|person| escape(&format_recipient(person)))
        .collect::<Vec<_>>()
        .join("; ")
}

/// The header Outlook puts above a quoted message.
fn quote_header(original: &Original<'_>) -> String {
    let labels = original.labels;
    let message = original.message;
    let mut lines = vec![format!(
        "<b>{}:</b> {}",
        escape(&labels.from),
        escape(&format_recipient(&message.sender))
    )];
    if !original.date.is_empty() {
        lines.push(format!(
            "<b>{}:</b> {}",
            escape(&labels.sent),
            escape(original.date)
        ));
    }
    if !message.to.is_empty() {
        lines.push(format!(
            "<b>{}:</b> {}",
            escape(&labels.to),
            people_line(&message.to)
        ));
    }
    if !message.cc.is_empty() {
        lines.push(format!(
            "<b>{}:</b> {}",
            escape(&labels.cc),
            people_line(&message.cc)
        ));
    }
    lines.push(format!(
        "<b>{}:</b> {}",
        escape(&labels.subject),
        escape(&message.subject)
    ));
    lines.join("<br>")
}

fn same_address(left: &str, right: &str) -> bool {
    left.trim().eq_ignore_ascii_case(right.trim())
}

/// `people` without `me`, without people who have no address, each address once.
fn others(people: &[Recipient], me: &str, already: &[Recipient]) -> Vec<Recipient> {
    let mut kept: Vec<Recipient> = Vec::new();
    for person in people {
        let known = |other: &Recipient| same_address(&other.address, &person.address);
        if person.address.trim().is_empty()
            || same_address(&person.address, me)
            || already.iter().any(known)
            || kept.iter().any(known)
        {
            continue;
        }
        kept.push(person.clone());
    }
    kept
}

impl Draft {
    /// An empty new message.
    pub fn new() -> Draft {
        Draft::default()
    }

    /// A reply to the sender of `original`, or to everyone on it with `all`. `me` is the
    /// address of the mailbox: its owner is not written to, and a reply to a message the
    /// owner sent goes to the people it was sent to.
    pub fn reply(original: &Original<'_>, me: &str, all: bool) -> Draft {
        let message = original.message;
        let mine = same_address(&message.sender.address, me);
        let to = if mine {
            others(&message.to, me, &[])
        } else {
            others(std::slice::from_ref(&message.sender), "", &[])
        };
        let cc = if all {
            let mut rest: Vec<Recipient> = Vec::new();
            if !mine {
                rest.extend(message.to.iter().cloned());
            }
            rest.extend(message.cc.iter().cloned());
            others(&rest, me, &to)
        } else {
            Vec::new()
        };
        Draft {
            kind: if all {
                ComposeKind::ReplyAll
            } else {
                ComposeKind::Reply
            },
            reference: Some(message.remote_id.clone()),
            to,
            cc,
            subject: reply_subject(&message.subject),
            quote: Some(format!(
                "<hr><p>{}</p><blockquote>{}</blockquote>",
                quote_header(original),
                original.html
            )),
            ..Draft::default()
        }
    }

    /// A forward of `original`: no recipient yet, the whole message under a header.
    pub fn forward(original: &Original<'_>) -> Draft {
        let message = original.message;
        Draft {
            kind: ComposeKind::Forward,
            reference: Some(message.remote_id.clone()),
            subject: forward_subject(&message.subject),
            quote: Some(format!(
                "<hr><p><b>{}</b></p><p>{}</p>{}",
                escape(&original.labels.forwarded),
                quote_header(original),
                original.html
            )),
            ..Draft::default()
        }
    }

    /// Whether nothing was written: such a draft is not worth saving.
    pub fn is_blank(&self) -> bool {
        let untouched_subject = match self.kind {
            ComposeKind::New => self.subject.trim().is_empty(),
            // A reply starts with a subject and recipients: only the text counts.
            _ => true,
        };
        self.body.trim().is_empty()
            && self.attachments.is_empty()
            && untouched_subject
            && (self.kind != ComposeKind::New || self.recipient_count() == 0)
    }

    pub fn recipient_count(&self) -> usize {
        self.to.len() + self.cc.len() + self.bcc.len()
    }

    pub fn attachments_size(&self) -> u64 {
        self.attachments.iter().map(|file| file.size).sum()
    }

    /// The body as it is sent: what was typed, then the quoted original.
    pub fn html(&self) -> String {
        let mut html = markdown_to_html(&self.body);
        if let Some(quote) = &self.quote {
            html.push_str(quote);
        }
        html
    }

    /// The start of what was typed, as plain text.
    pub fn preview(&self) -> String {
        let mut text = markdown_to_text(&self.body);
        if text.is_empty()
            && let Some(quote) = &self.quote
        {
            text = Document::from_sanitized_html(quote)
                .to_text()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
        }
        match text.char_indices().nth(200) {
            Some((cut, _)) => text[..cut].to_owned(),
            None => text,
        }
    }

    /// What stands in the way of sending, the blocking problems first.
    pub fn problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        if self.recipient_count() == 0 {
            problems.push(Problem::NoRecipient);
        }
        for person in self.to.iter().chain(&self.cc).chain(&self.bcc) {
            if !is_valid_address(&person.address) {
                problems.push(Problem::InvalidAddress(person.label().to_owned()));
            }
        }
        for file in &self.attachments {
            if !file.path.is_file() {
                problems.push(Problem::MissingAttachment(file.name.clone()));
            }
        }
        let total = self.attachments_size();
        if total > ATTACHMENTS_LIMIT {
            problems.push(Problem::AttachmentsTooLarge {
                total,
                limit: ATTACHMENTS_LIMIT,
            });
        }
        if self.subject.trim().is_empty() {
            problems.push(Problem::EmptySubject);
        }
        if self.body.trim().is_empty() && self.attachments.is_empty() && self.quote.is_none() {
            problems.push(Problem::EmptyBody);
        }
        problems
    }

    /// The message as a source saves or sends it.
    pub fn outgoing(&self, composed_at: i64) -> OutgoingMessage {
        OutgoingMessage {
            remote_id: self.remote_id.clone(),
            change_key: self.change_key.clone(),
            kind: self.kind,
            reference: self.reference.clone(),
            to: self.to.clone(),
            cc: self.cc.clone(),
            bcc: self.bcc.clone(),
            subject: self.subject.trim().to_owned(),
            html: self.html(),
            preview: self.preview(),
            attachments: self.attachments.clone(),
            carried: self.carried.clone(),
            composed_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message() -> Message {
        Message {
            id: 7,
            account_id: 1,
            folder_id: 1,
            remote_id: "remote-7".into(),
            conversation_id: None,
            sender: Recipient::new("Grace Hopper", "grace@example.com"),
            to: vec![
                Recipient::new("Ada Lovelace", "ada@example.com"),
                Recipient::new("Alan Turing", "alan@example.com"),
            ],
            cc: vec![
                Recipient::new("Team", "team@example.com"),
                Recipient::new("Ada again", "ADA@example.com"),
            ],
            bcc: Vec::new(),
            subject: "Release plan".into(),
            preview: String::new(),
            received_at: Some(0),
            sent_at: Some(0),
            is_read: true,
            is_flagged: false,
            is_draft: false,
            importance: rustlook_store::Importance::Normal,
            categories: Vec::new(),
            has_attachments: false,
            size: 0,
            change_key: None,
            has_body: true,
            sender_internal: false,
            kind: Some(rustlook_store::MessageKind::Message),
        }
    }

    fn addresses(people: &[Recipient]) -> Vec<&str> {
        people
            .iter()
            .map(|person| person.address.as_str())
            .collect()
    }

    #[test]
    fn subjects_get_one_prefix_whatever_the_language_of_the_thread() {
        assert_eq!(reply_subject("Release plan"), "RE: Release plan");
        assert_eq!(reply_subject("Re: Release plan"), "Re: Release plan");
        assert_eq!(reply_subject("RE: Release plan"), "RE: Release plan");
        assert_eq!(reply_subject("AW: Plan"), "AW: Plan");
        assert_eq!(reply_subject(""), "RE:");
        assert_eq!(forward_subject("Release plan"), "FW: Release plan");
        assert_eq!(forward_subject("TR: Release plan"), "TR: Release plan");
        assert_eq!(forward_subject("RE: Release plan"), "FW: RE: Release plan");
        assert_eq!(
            reply_subject("Regarding the plan"),
            "RE: Regarding the plan"
        );
    }

    #[test]
    fn addresses_are_checked_loosely() {
        for good in [
            "ada@example.com",
            "a.b+tag@sub.example.co.uk",
            "ADA@EXAMPLE.COM",
        ] {
            assert!(is_valid_address(good), "{good}");
        }
        for bad in [
            "",
            "ada",
            "ada@",
            "@example.com",
            "ada@example",
            "a da@example.com",
            "ada@exa mple.com",
            "ada@@example.com",
            "ada@.example.com",
            "ada@example..com",
            "ada@example.com.",
            "<ada@example.com>",
        ] {
            assert!(!is_valid_address(bad), "{bad}");
        }
    }

    #[test]
    fn a_recipient_field_is_read_with_names_quotes_and_any_separator() {
        let parsed = parse_recipients(
            "Ada Lovelace <ada@example.com>, alan@example.com; \"Hopper, Grace\" <grace@example.com>\nbob, ADA@example.com,,",
        );
        assert_eq!(
            parsed.people,
            [
                Recipient::new("Ada Lovelace", "ada@example.com"),
                Recipient::new("", "alan@example.com"),
                Recipient::new("Hopper, Grace", "grace@example.com"),
            ]
        );
        assert_eq!(parsed.invalid, ["bob"]);
        assert_eq!(parse_recipients("  "), ParsedRecipients::default());
    }

    #[test]
    fn recipients_survive_being_shown_and_read_again() {
        let people = vec![
            Recipient::new("Ada Lovelace", "ada@example.com"),
            Recipient::new("", "alan@example.com"),
            Recipient::new("Hopper, Grace", "grace@example.com"),
            Recipient::new("team@example.com", "team@example.com"),
        ];
        let shown = format_recipients(&people);
        assert_eq!(
            shown,
            "Ada Lovelace <ada@example.com>, alan@example.com, \"Hopper, Grace\" <grace@example.com>, team@example.com"
        );
        let read = parse_recipients(&shown).people;
        assert_eq!(addresses(&read), addresses(&people));
        assert_eq!(read[2].name, "Hopper, Grace");
    }

    #[test]
    fn markdown_becomes_the_html_of_a_mail() {
        let html = markdown_to_html(
            "Hello **Ada**,\n\nTwo things:\n\n- the *plan*\n- the [doc](https://example.com/doc)\n\nSee you\nGrace",
        );
        assert_eq!(
            html,
            "<p>Hello <strong>Ada</strong>,</p>\n<p>Two things:</p>\n<ul>\n<li>the <em>plan</em></li>\n<li>the <a href=\"https://example.com/doc\">doc</a></li>\n</ul>\n<p>See you<br />\nGrace</p>"
        );
    }

    #[test]
    fn html_typed_in_a_message_is_text_not_markup() {
        let html =
            markdown_to_html("Use <script>alert(1)</script> or a <b>tag</b>\n\n<div>block</div>");
        assert!(
            !html.contains("<script>") && !html.contains("<b>") && !html.contains("<div>"),
            "{html}"
        );
        assert!(
            html.contains("&lt;script&gt;") && html.contains("&lt;div&gt;"),
            "{html}"
        );
    }

    #[test]
    fn a_reply_goes_to_the_sender_with_the_original_quoted() {
        let message = message();
        let labels = QuoteLabels::default();
        let original = Original {
            message: &message,
            html: "<p>Here is the <b>plan</b>.</p>",
            date: "Monday, December 14, 2026 10:17",
            labels: &labels,
        };
        let draft = Draft::reply(&original, "ada@example.com", false);
        assert_eq!(draft.kind, ComposeKind::Reply);
        assert_eq!(addresses(&draft.to), ["grace@example.com"]);
        assert!(draft.cc.is_empty());
        assert_eq!(draft.subject, "RE: Release plan");
        assert_eq!(draft.reference.as_deref(), Some("remote-7"));
        assert!(draft.is_blank(), "nothing was typed yet");

        let mut draft = draft;
        draft.body = "Thanks!".into();
        assert_eq!(
            draft.html(),
            "<p>Thanks!</p><hr><p><b>From:</b> Grace Hopper &lt;grace@example.com&gt;<br>\
             <b>Sent:</b> Monday, December 14, 2026 10:17<br>\
             <b>To:</b> Ada Lovelace &lt;ada@example.com&gt;; Alan Turing &lt;alan@example.com&gt;<br>\
             <b>Cc:</b> Team &lt;team@example.com&gt;; Ada again &lt;ADA@example.com&gt;<br>\
             <b>Subject:</b> Release plan</p>\
             <blockquote><p>Here is the <b>plan</b>.</p></blockquote>"
        );
        assert_eq!(draft.preview(), "Thanks!");
        assert!(!draft.is_blank());
    }

    #[test]
    fn a_reply_to_all_writes_to_everyone_once_and_never_to_oneself() {
        let message = message();
        let labels = QuoteLabels::default();
        let original = Original {
            message: &message,
            html: "",
            date: "",
            labels: &labels,
        };
        let draft = Draft::reply(&original, "Ada@Example.com", true);
        assert_eq!(draft.kind, ComposeKind::ReplyAll);
        assert_eq!(addresses(&draft.to), ["grace@example.com"]);
        assert_eq!(
            addresses(&draft.cc),
            ["alan@example.com", "team@example.com"]
        );
    }

    #[test]
    fn a_reply_to_a_message_one_sent_goes_to_its_recipients() {
        let mut message = message();
        message.sender = Recipient::new("Ada Lovelace", "ada@example.com");
        message.to = vec![Recipient::new("Grace Hopper", "grace@example.com")];
        message.cc = vec![Recipient::new("Team", "team@example.com")];
        let labels = QuoteLabels::default();
        let original = Original {
            message: &message,
            html: "",
            date: "",
            labels: &labels,
        };
        let reply = Draft::reply(&original, "ada@example.com", false);
        assert_eq!(addresses(&reply.to), ["grace@example.com"]);
        let all = Draft::reply(&original, "ada@example.com", true);
        assert_eq!(addresses(&all.to), ["grace@example.com"]);
        assert_eq!(addresses(&all.cc), ["team@example.com"]);
    }

    #[test]
    fn recipients_known_by_name_only_are_left_for_the_user_to_fill_in() {
        let mut message = message();
        // The message list of Outlook Web has the names of the recipients, not the addresses.
        message.to = vec![
            Recipient::new("Ada Lovelace", ""),
            Recipient::new("Alan Turing", ""),
        ];
        message.cc.clear();
        let labels = QuoteLabels::default();
        let original = Original {
            message: &message,
            html: "",
            date: "",
            labels: &labels,
        };
        let draft = Draft::reply(&original, "ada@example.com", true);
        assert_eq!(addresses(&draft.to), ["grace@example.com"]);
        assert!(draft.cc.is_empty());
    }

    #[test]
    fn a_forward_has_no_recipient_and_carries_the_whole_message() {
        let message = message();
        let labels = QuoteLabels {
            forwarded: "Message transféré".into(),
            from: "De".into(),
            ..QuoteLabels::default()
        };
        let original = Original {
            message: &message,
            html: "<p>Body</p>",
            date: "",
            labels: &labels,
        };
        let draft = Draft::forward(&original);
        assert_eq!(draft.kind, ComposeKind::Forward);
        assert_eq!(draft.recipient_count(), 0);
        assert_eq!(draft.subject, "FW: Release plan");
        let html = draft.html();
        assert!(
            html.starts_with("<hr><p><b>Message transféré</b></p><p><b>De:</b> Grace Hopper"),
            "{html}"
        );
        assert!(
            html.ends_with("<b>Subject:</b> Release plan</p><p>Body</p>"),
            "{html}"
        );
        assert!(!html.contains("<blockquote>"));
        assert_eq!(draft.problems()[0], Problem::NoRecipient);
        assert!(
            draft.preview().starts_with("Message transféré"),
            "{}",
            draft.preview()
        );
    }

    #[test]
    fn a_hostile_subject_or_name_cannot_inject_markup_in_the_quote() {
        let mut message = message();
        message.subject = "<img src=x onerror=alert(1)>".into();
        message.sender.name = "<script>x</script>".into();
        let labels = QuoteLabels::default();
        let original = Original {
            message: &message,
            html: "",
            date: "<b>now</b>",
            labels: &labels,
        };
        let html = Draft::reply(&original, "", false).html();
        assert!(
            !html.contains("<img") && !html.contains("<script>") && !html.contains("<b>now"),
            "{html}"
        );
    }

    #[test]
    fn problems_tell_what_blocks_from_what_only_deserves_a_look() {
        let mut draft = Draft::new();
        assert!(draft.is_blank());
        assert_eq!(
            draft.problems(),
            [
                Problem::NoRecipient,
                Problem::EmptySubject,
                Problem::EmptyBody
            ]
        );
        draft.to = vec![
            Recipient::new("", "ada@example.com"),
            Recipient::new("Bob", "bob"),
        ];
        draft.body = "Hi".into();
        assert_eq!(
            draft.problems(),
            [Problem::InvalidAddress("Bob".into()), Problem::EmptySubject]
        );
        assert!(Problem::InvalidAddress("Bob".into()).is_blocking());
        assert!(!Problem::EmptySubject.is_blocking() && !Problem::EmptyBody.is_blocking());
        draft.to.pop();
        draft.subject = "Hello".into();
        assert!(draft.problems().is_empty());
        assert!(!draft.is_blank());
    }

    #[test]
    fn attachments_are_described_weighed_and_limited() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Report Q4.PDF");
        std::fs::write(&path, vec![0u8; 2048]).unwrap();
        let file = DraftAttachment::from_path(&path).unwrap();
        assert_eq!(
            (file.name.as_str(), file.size, file.mime_type.as_str()),
            ("Report Q4.PDF", 2048, "application/pdf")
        );
        assert!(
            DraftAttachment::from_path(folder.path()).is_err(),
            "a folder is not a file"
        );
        assert!(DraftAttachment::from_path(&folder.path().join("nothing")).is_err());

        let mut draft = Draft::new();
        draft.to = vec![Recipient::new("", "ada@example.com")];
        draft.subject = "Files".into();
        draft.attachments = vec![file.clone()];
        assert!(
            draft.problems().is_empty(),
            "a message with only a file has a body"
        );
        assert_eq!(draft.attachments_size(), 2048);

        let mut huge = file.clone();
        huge.size = ATTACHMENTS_LIMIT;
        draft.attachments.push(huge);
        assert_eq!(
            draft.problems(),
            [Problem::AttachmentsTooLarge {
                total: ATTACHMENTS_LIMIT + 2048,
                limit: ATTACHMENTS_LIMIT
            }]
        );

        std::fs::remove_file(&path).unwrap();
        draft.attachments.truncate(1);
        assert_eq!(
            draft.problems(),
            [Problem::MissingAttachment("Report Q4.PDF".into())]
        );
    }

    #[test]
    fn sizes_and_types_read_well() {
        assert_eq!(format_size(300), "300 B");
        assert_eq!(format_size(12 * 1024), "12 KB");
        assert_eq!(format_size(1_500_000), "1.4 MB");
        assert_eq!(format_size(3 * 1024 * 1024 * 1024), "3.0 GB");
        assert_eq!(mime_type_of("photo.JPG"), "image/jpeg");
        assert_eq!(mime_type_of("archive.tar.gz"), "application/octet-stream");
        assert_eq!(mime_type_of("README"), "application/octet-stream");
    }

    #[test]
    fn the_outgoing_message_is_what_was_written() {
        let mut draft = Draft::new();
        draft.to = vec![Recipient::new("Ada", "ada@example.com")];
        draft.subject = "  Hello  ".into();
        draft.body = "# Title\n\nSome *text* with `code`.\n\n- one\n- two".into();
        draft.remote_id = Some("draft-1".into());
        let outgoing = draft.outgoing(42);
        assert_eq!(outgoing.subject, "Hello");
        assert_eq!(outgoing.remote_id.as_deref(), Some("draft-1"));
        assert_eq!(outgoing.composed_at, 42);
        assert!(outgoing.html.starts_with("<h1>Title</h1>"));
        assert_eq!(outgoing.preview, "Title Some text with code. one two");
    }

    #[test]
    fn a_draft_survives_being_stored() {
        let mut draft = Draft::new();
        draft.kind = ComposeKind::ReplyAll;
        draft.to = vec![Recipient::new("Ada", "ada@example.com")];
        draft.body = "Hi".into();
        draft.quote = Some("<blockquote>x</blockquote>".into());
        let stored = serde_json::to_string(&draft).unwrap();
        assert_eq!(serde_json::from_str::<Draft>(&stored).unwrap(), draft);
        // A draft stored by an older version, with fewer fields, still opens.
        assert_eq!(
            serde_json::from_str::<Draft>(r#"{"subject":"x"}"#)
                .unwrap()
                .subject,
            "x"
        );
    }
}
