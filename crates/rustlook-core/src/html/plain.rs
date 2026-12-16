//! Plain text mail to a [`Document`]: paragraphs, `>` quotes and clickable URLs.

use super::model::{Block, Document, Inline, TextRun, TextStyle};

impl Document {
    /// A plain text body. Blank lines separate paragraphs, line breaks are kept, lines that
    /// start with `>` become quotes (nested as deep as they are marked), and URLs become
    /// links.
    pub fn from_plain_text(text: &str) -> Document {
        let lines: Vec<&str> = text.lines().map(|line| line.trim_end()).collect();
        Document {
            blocks: blocks_of(&lines),
        }
    }
}

fn blocks_of(lines: &[&str]) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        if line.trim().is_empty() {
            index += 1;
        } else if line.starts_with('>') {
            let end = index
                + lines[index..]
                    .iter()
                    .take_while(|line| line.starts_with('>'))
                    .count();
            let inner: Vec<&str> = lines[index..end]
                .iter()
                .map(|line| line[1..].strip_prefix(' ').unwrap_or(&line[1..]))
                .collect();
            let quoted = blocks_of(&inner);
            if !quoted.is_empty() {
                blocks.push(Block::Quote(quoted));
            }
            index = end;
        } else {
            let end = index
                + lines[index..]
                    .iter()
                    .take_while(|line| !line.trim().is_empty() && !line.starts_with('>'))
                    .count();
            let mut content = Vec::new();
            for (position, line) in lines[index..end].iter().enumerate() {
                if position > 0 {
                    content.push(Inline::LineBreak);
                }
                linkify(line, &mut content);
            }
            blocks.push(Block::Paragraph(content));
            index = end;
        }
    }
    blocks
}

const SCHEMES: [&str; 3] = ["https://", "http://", "mailto:"];

/// Punctuation that ends a sentence rather than a URL.
fn trim_url(candidate: &str) -> &str {
    let mut url = candidate.trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', '"', '>']);
    // A closing bracket belongs to the URL only when it has its opening one.
    while let Some(stripped) = url.strip_suffix(')') {
        if url.matches('(').count() >= url.matches(')').count() {
            break;
        }
        url = stripped;
    }
    url
}

/// Splits `line` into text and links.
fn linkify(line: &str, content: &mut Vec<Inline>) {
    let plain = |text: &str, content: &mut Vec<Inline>| {
        if !text.is_empty() {
            content.push(Inline::Text(TextRun {
                text: text.to_owned(),
                ..TextRun::default()
            }));
        }
    };
    let mut rest = line;
    loop {
        let found = SCHEMES
            .iter()
            .filter_map(|scheme| rest.find(scheme).map(|at| (at, scheme.len())))
            .min();
        let Some((start, scheme_length)) = found else {
            plain(rest, content);
            return;
        };
        let candidate_end = rest[start..]
            .find(|character: char| character.is_whitespace() || character == '<')
            .map_or(rest.len(), |offset| start + offset);
        let url = trim_url(&rest[start..candidate_end]);
        if url.len() <= scheme_length {
            // A bare scheme with nothing after it is just text.
            plain(&rest[..start + scheme_length], content);
            rest = &rest[start + scheme_length..];
            continue;
        }
        plain(&rest[..start], content);
        content.push(Inline::Text(TextRun {
            text: url.to_owned(),
            style: TextStyle {
                underline: true,
                ..TextStyle::default()
            },
            link: Some(url.to_owned()),
        }));
        rest = &rest[start + url.len()..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Inline {
        Inline::Text(TextRun {
            text: value.to_owned(),
            ..TextRun::default()
        })
    }

    fn link(url: &str) -> Inline {
        Inline::Text(TextRun {
            text: url.to_owned(),
            style: TextStyle {
                underline: true,
                ..TextStyle::default()
            },
            link: Some(url.to_owned()),
        })
    }

    #[test]
    fn blank_lines_separate_paragraphs_and_line_breaks_stay() {
        let document = Document::from_plain_text("Hello Ada,\r\nhow are you?\n\n\nBye  \n");
        assert_eq!(
            document.blocks,
            vec![
                Block::Paragraph(vec![
                    text("Hello Ada,"),
                    Inline::LineBreak,
                    text("how are you?")
                ]),
                Block::Paragraph(vec![text("Bye")]),
            ]
        );
    }

    #[test]
    fn quoted_lines_nest() {
        let document = Document::from_plain_text("Sure.\n> Can you?\n>> Original\n> Thanks\nBye");
        assert_eq!(
            document.blocks,
            vec![
                Block::Paragraph(vec![text("Sure.")]),
                Block::Quote(vec![
                    Block::Paragraph(vec![text("Can you?")]),
                    Block::Quote(vec![Block::Paragraph(vec![text("Original")])]),
                    Block::Paragraph(vec![text("Thanks")]),
                ]),
                Block::Paragraph(vec![text("Bye")]),
            ]
        );
    }

    #[test]
    fn urls_become_links_without_the_punctuation_around_them() {
        let document = Document::from_plain_text(
            "See https://example.com/a?b=1. Or (http://example.org/x_(y)) and <mailto:ada@example.com>!",
        );
        assert_eq!(
            document.blocks,
            vec![Block::Paragraph(vec![
                text("See "),
                link("https://example.com/a?b=1"),
                text(". Or ("),
                link("http://example.org/x_(y)"),
                text(") and <"),
                link("mailto:ada@example.com"),
                text(">!"),
            ])]
        );
    }

    #[test]
    fn a_scheme_alone_is_not_a_link() {
        let document = Document::from_plain_text("Type https:// then the host");
        assert_eq!(
            document.blocks,
            vec![Block::Paragraph(vec![
                text("Type https://"),
                text(" then the host")
            ])]
        );
    }

    #[test]
    fn empty_text_is_an_empty_document() {
        assert!(Document::from_plain_text("").is_empty());
        assert!(Document::from_plain_text(" \n\n  \n").is_empty());
        assert!(Document::from_plain_text(">\n> \n").is_empty());
    }
}
