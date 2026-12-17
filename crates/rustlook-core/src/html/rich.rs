//! A message as its sender styled it, for a view that can draw HTML.
//!
//! The native rendering of [`super::Document`] drops colours, fonts and layout. Where the
//! OS has a web view, Rustlook shows the message in it instead, the way Outlook does. Two
//! things keep that as safe as the native rendering:
//!
//! - [`sanitize_rich`] removes everything that runs or submits (scripts, frames, forms,
//!   event handlers, dangerous URLs), and keeps the styling;
//! - [`web_page`] wraps the result in a page whose content security policy allows no script
//!   and no network at all. Pictures only come from `data:` URLs, which Rustlook builds
//!   itself: attachments of the message always, pictures from the web when the user asked.
//!   CSS that tries to fetch something (`url()`, `@import`) is neutralized, and would be
//!   stopped by the policy anyway.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::LazyLock;

use ammonia::Builder;
use html5ever::serialize::{SerializeOpts, TraversalScope, serialize};
use html5ever::tendril::TendrilSink;
use html5ever::{Attribute, LocalName, ParseOpts, QualName, ns, parse_document};
use std::cell::RefCell;

use markup5ever_rcdom::{Handle, Node, NodeData, RcDom, SerializableHandle};

use super::serialize::escape;

/// Elements whose content is dropped with them. Unlike the plain sanitizer, `style` stays.
const DROPPED_WITH_CONTENT: [&str; 15] = [
    "script", "head", "title", "iframe", "object", "embed", "noscript", "template", "svg", "math",
    "select", "textarea", "button", "video", "audio",
];

const TAGS: [&str; 72] = [
    "a",
    "abbr",
    "address",
    "article",
    "aside",
    "b",
    "bdo",
    "big",
    "blockquote",
    "body",
    "br",
    "caption",
    "center",
    "cite",
    "code",
    "col",
    "colgroup",
    "dd",
    "del",
    "dfn",
    "div",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "font",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "html",
    "i",
    "img",
    "ins",
    "kbd",
    "li",
    "main",
    "mark",
    "nav",
    "ol",
    "p",
    "pre",
    "q",
    "s",
    "samp",
    "section",
    "small",
    "span",
    "strike",
    "strong",
    "style",
    "sub",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "time",
    "tr",
    "tt",
    "u",
    "ul",
    "var",
    "wbr",
];

/// What in a piece of CSS reaches outside the message, runs something, or takes the page
/// over. A declaration or a rule with any of these is dropped.
const CSS_FORBIDDEN: [&str; 8] = [
    "url(",
    "expression(",
    "javascript:",
    "behavior",
    "-moz-binding",
    "@import",
    "@font-face",
    "\\",
];

static BUILDER: LazyLock<Builder<'static>> = LazyLock::new(|| {
    let mut builder = Builder::empty();
    builder
        .tags(HashSet::from(TAGS))
        .clean_content_tags(HashSet::from(DROPPED_WITH_CONTENT))
        .generic_attributes(HashSet::from([
            "style", "class", "id", "dir", "lang", "title", "hidden", "align", "valign", "bgcolor",
            "width", "height", "color",
        ]))
        .add_tag_attributes("a", ["href", "name"])
        .add_tag_attributes("img", ["src", "alt", "border", "hspace", "vspace"])
        .add_tag_attributes("table", ["border", "cellpadding", "cellspacing", "role"])
        .add_tag_attributes("td", ["colspan", "rowspan", "nowrap"])
        .add_tag_attributes("th", ["colspan", "rowspan", "nowrap"])
        .add_tag_attributes("ol", ["start", "type"])
        .add_tag_attributes("ul", ["type"])
        .add_tag_attributes("font", ["face", "size"])
        .add_tag_attributes("blockquote", ["type"])
        .add_tag_attributes("style", ["type", "media"])
        .url_schemes(HashSet::from([
            "http", "https", "mailto", "tel", "cid", "data",
        ]))
        .url_relative(ammonia::UrlRelative::Deny)
        .attribute_filter(filter_attribute)
        .link_rel(None)
        .strip_comments(true);
    builder
});

fn has_scheme(url: &str, schemes: &[&str]) -> bool {
    let url = url.trim_start().to_ascii_lowercase();
    schemes.iter().any(|scheme| url.starts_with(scheme))
}

fn filter_attribute<'value>(
    element: &str,
    attribute: &str,
    value: &'value str,
) -> Option<Cow<'value, str>> {
    match (element, attribute) {
        (_, "style") => {
            let style = safe_declarations(value);
            (!style.is_empty()).then_some(Cow::Owned(style))
        }
        ("a", "href") => has_scheme(value, &["http://", "https://", "mailto:", "tel:"])
            .then_some(Cow::Borrowed(value)),
        ("img", "src") => has_scheme(
            value,
            &[
                "http://",
                "https://",
                "cid:",
                "data:image/png",
                "data:image/jpeg",
                "data:image/gif",
                "data:image/webp",
                "data:image/bmp",
            ],
        )
        .then_some(Cow::Borrowed(value)),
        _ => Some(Cow::Borrowed(value)),
    }
}

fn forbidden(css: &str) -> bool {
    let css = css.to_ascii_lowercase();
    CSS_FORBIDDEN.iter().any(|word| css.contains(word))
}

/// The declarations of a `style` attribute that stay inside the message: no fetching, no
/// scripting, and nothing pinned over the page.
fn safe_declarations(style: &str) -> String {
    style
        .split(';')
        .filter_map(|declaration| {
            let (name, value) = declaration.split_once(':')?;
            let (name, value) = (name.trim().to_ascii_lowercase(), value.trim());
            let pinned = name == "position"
                && ["fixed", "sticky"].contains(&value.to_ascii_lowercase().as_str());
            let plain_name = !name.is_empty()
                && name
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '-');
            (plain_name && !value.is_empty() && !pinned && !forbidden(value))
                .then(|| format!("{name}:{value}"))
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// The rules of a style sheet that stay inside the message. A rule that reaches outside is
/// dropped whole, braces and all.
fn safe_stylesheet(css: &str) -> String {
    let mut safe = String::with_capacity(css.len());
    let mut rule = String::new();
    let mut depth = 0usize;
    for character in css.chars() {
        rule.push(character);
        match character {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if !forbidden(&rule) && !rule.to_ascii_lowercase().contains("position:fixed") {
                        safe.push_str(&rule);
                    }
                    rule.clear();
                }
            }
            // A statement without braces, such as `@import "x";` or `@charset`.
            ';' if depth == 0 => rule.clear(),
            _ => {}
        }
    }
    safe
}

/// `html` without anything that runs, submits or frames, with its styling kept. The result
/// is only ever shown through [`web_page`].
pub fn sanitize_rich(html: &str) -> String {
    BUILDER.clean(html).to_string()
}

/// How a page is built for the view.
pub struct PageOptions<'a> {
    /// Whether the window is dark. A message that sets no colours of its own is then drawn
    /// light on dark; one that does is drawn as designed, on its own background.
    pub dark: bool,
    /// The size of the text of a message that sets none, in CSS pixels.
    pub font_size: f32,
    /// The `data:` URL to show for a picture, by its `cid:` or web address. `None` leaves
    /// the picture out: the view never fetches anything itself.
    pub picture: &'a dyn Fn(&str) -> Option<String>,
    /// Words to mark in the text, as the search found them.
    pub marks: &'a [&'a str],
}

/// A message ready for the web view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebPage {
    /// The whole document, policy included.
    pub html: String,
    /// The pictures from the web that were left out, by address, each once.
    pub missing_pictures: Vec<String>,
}

fn attribute(name: &str, value: &str) -> Attribute {
    Attribute {
        name: QualName::new(None, ns!(), LocalName::from(name)),
        value: value.into(),
    }
}

/// The text of `node` split around the words of the search, the words in `<mark>`.
fn marked_text(text: &str, marks: &[&str]) -> Option<Vec<Handle>> {
    let found = super::highlight::find_matches(text, marks);
    if found.is_empty() {
        return None;
    }
    let plain = |part: &str| {
        Node::new(NodeData::Text {
            contents: RefCell::new(part.into()),
        })
    };
    let mut nodes = Vec::new();
    let mut position = 0;
    for range in found {
        if range.start > position {
            nodes.push(plain(&text[position..range.start]));
        }
        let mark = Node::new(NodeData::Element {
            name: QualName::new(None, ns!(html), LocalName::from("mark")),
            attrs: RefCell::new(Vec::new()),
            template_contents: RefCell::new(None),
            mathml_annotation_xml_integration_point: false,
        });
        mark.children.borrow_mut().push(plain(&text[range.clone()]));
        nodes.push(mark);
        position = range.end;
    }
    if position < text.len() {
        nodes.push(plain(&text[position..]));
    }
    Some(nodes)
}

/// Rewrites the tree in place: pictures become `data:` URLs or lose their source, links say
/// where they lead, style sheets lose what reaches outside, the words searched for are
/// marked.
fn rewrite(node: &Handle, options: &PageOptions<'_>, missing: &mut Vec<String>) {
    if let NodeData::Element { name, attrs, .. } = &node.data {
        let mut attributes = attrs.borrow_mut();
        match &name.local[..] {
            "img" => {
                attributes.retain(|attribute| &attribute.name.local[..] != "srcset");
                let source = attributes
                    .iter()
                    .find(|attribute| &attribute.name.local[..] == "src")
                    .map(|attribute| attribute.value.to_string());
                if let Some(source) = source.filter(|source| !source.starts_with("data:")) {
                    attributes.retain(|attribute| &attribute.name.local[..] != "src");
                    match (options.picture)(&source) {
                        Some(data) if data.starts_with("data:image/") => {
                            attributes.push(attribute("src", &data));
                        }
                        _ => {
                            if !source.starts_with("cid:") && !missing.contains(&source) {
                                missing.push(source);
                            }
                            attributes.push(attribute("data-rustlook-missing", ""));
                        }
                    }
                }
            }
            "a" => {
                let target = attributes
                    .iter()
                    .find(|attribute| &attribute.name.local[..] == "href")
                    .map(|attribute| attribute.value.to_string());
                if let Some(target) = target {
                    // The real address shows on hover, whatever the text of the link says.
                    attributes.retain(|attribute| &attribute.name.local[..] != "title");
                    attributes.push(attribute("title", &target));
                }
            }
            "style" => {
                drop(attributes);
                for child in node.children.borrow().iter() {
                    if let NodeData::Text { contents } = &child.data {
                        let safe = safe_stylesheet(&contents.borrow());
                        *contents.borrow_mut() = safe.into();
                    }
                }
                return;
            }
            _ => {}
        }
    }
    let children: Vec<Handle> = node.children.borrow().clone();
    let mut rebuilt = Vec::with_capacity(children.len());
    let mut changed = false;
    for child in children {
        if let NodeData::Text { contents } = &child.data
            && !options.marks.is_empty()
            && let Some(parts) = marked_text(&contents.borrow(), options.marks)
        {
            rebuilt.extend(parts);
            changed = true;
            continue;
        }
        rewrite(&child, options, missing);
        rebuilt.push(child);
    }
    if changed {
        *node.children.borrow_mut() = rebuilt;
    }
}

/// The style sheets outside the body: the parser moves those written before the text of the
/// message into `<head>`.
fn head_style_sheets(node: &Handle, sheets: &mut Vec<Handle>) {
    if let NodeData::Element { name, .. } = &node.data {
        match &name.local[..] {
            "style" => {
                sheets.push(node.clone());
                return;
            }
            "body" => return,
            _ => {}
        }
    }
    for child in node.children.borrow().iter() {
        head_style_sheets(child, sheets);
    }
}

fn find_body(node: &Handle) -> Option<Handle> {
    if let NodeData::Element { name, .. } = &node.data
        && &name.local[..] == "body"
    {
        return Some(node.clone());
    }
    node.children.borrow().iter().find_map(find_body)
}

/// Whether the message chooses its own background or text colours somewhere.
fn sets_colours(rich: &str) -> bool {
    let rich = rich.to_ascii_lowercase();
    ["bgcolor", "background", "color:", "color=", "<style"]
        .iter()
        .any(|sign| rich.contains(sign))
}

/// The policy of the page: nothing runs, nothing is fetched. Pictures and fonts can only be
/// `data:` URLs, and styles only what is written in the page.
pub const CONTENT_SECURITY_POLICY: &str =
    "default-src 'none'; img-src data:; style-src 'unsafe-inline'; font-src data:";

/// Builds the page the web view shows for a message sanitized by [`sanitize_rich`].
/// The `cid:` ids of the pictures the message shows from its own attachments, in reading
/// order and each once. Signatures nest tables deeply: every picture counts, wherever it is.
pub fn attachment_ids(rich: &str) -> Vec<String> {
    fn walk(node: &Handle, ids: &mut Vec<String>) {
        if let NodeData::Element { name, attrs, .. } = &node.data
            && &name.local[..] == "img"
        {
            for attr in attrs.borrow().iter() {
                if &attr.name.local[..] == "src"
                    && let Some(id) = attr.value.trim().strip_prefix("cid:")
                    && !id.is_empty()
                    && !ids.iter().any(|known| known == id)
                {
                    ids.push(id.to_owned());
                }
            }
        }
        for child in node.children.borrow().iter() {
            walk(child, ids);
        }
    }
    let dom = parse_document(RcDom::default(), ParseOpts::default()).one(rich);
    let mut ids = Vec::new();
    walk(&dom.document, &mut ids);
    ids
}

pub fn web_page(rich: &str, options: &PageOptions<'_>) -> WebPage {
    let dom = parse_document(RcDom::default(), ParseOpts::default()).one(rich);
    let mut missing = Vec::new();
    rewrite(&dom.document, options, &mut missing);
    let mut body = Vec::new();
    let mut sheets = Vec::new();
    head_style_sheets(&dom.document, &mut sheets);
    for sheet in sheets {
        let serializable = SerializableHandle::from(sheet);
        let opts = SerializeOpts {
            traversal_scope: TraversalScope::IncludeNode,
            ..SerializeOpts::default()
        };
        // Writing to a vector cannot fail.
        let _ = serialize(&mut body, &serializable, opts);
    }
    if let Some(node) = find_body(&dom.document) {
        let serializable = SerializableHandle::from(node);
        let opts = SerializeOpts {
            traversal_scope: TraversalScope::ChildrenOnly(None),
            ..SerializeOpts::default()
        };
        // Writing to a vector cannot fail.
        let _ = serialize(&mut body, &serializable, opts);
    }
    let body = String::from_utf8_lossy(&body);
    let dark = options.dark && !sets_colours(rich);
    let (paper, ink, link, quote, rule) = if dark {
        ("#292929", "#ffffff", "#479ef5", "#adadad", "#525252")
    } else {
        ("#ffffff", "#242424", "#0f6cbd", "#616161", "#c8c8c8")
    };
    let size = options.font_size.clamp(8.0, 40.0);
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"{policy}\">\
         <meta name=\"referrer\" content=\"no-referrer\">\
         <meta name=\"color-scheme\" content=\"{scheme}\">\
         <style>\
         html{{background:{paper};}}\
         body{{margin:0;padding:16px 20px;background:{paper};color:{ink};\
         font:{size}px/1.45 -apple-system,BlinkMacSystemFont,\"Segoe UI\",Roboto,Helvetica,Arial,sans-serif;\
         overflow-wrap:anywhere;}}\
         a{{color:{link};}}\
         img{{max-width:100%;height:auto;}}\
         img[data-rustlook-missing]{{display:inline-block;min-width:16px;min-height:16px;\
         outline:1px dashed {rule};color:{quote};font-size:12px;}}\
         table{{max-width:100%;}}\
         pre{{white-space:pre-wrap;}}\
         blockquote{{margin:8px 0 8px 4px;padding-left:12px;border-left:2px solid {rule};}}\
         mark{{background:#fff3a3;color:#242424;}}\
         </style></head><body>{body}</body></html>",
        policy = escape(CONTENT_SECURITY_POLICY),
        scheme = if dark { "dark" } else { "light" },
    );
    WebPage {
        html,
        missing_pictures: missing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(rich: &str) -> WebPage {
        web_page(
            rich,
            &PageOptions {
                dark: false,
                font_size: 14.0,
                picture: &|_| None,
                marks: &[],
            },
        )
    }

    #[test]
    fn the_styling_of_a_message_is_kept() {
        let clean = sanitize_rich(
            r##"<table bgcolor="#0f6cbd" cellpadding="12" width="600" align="center"><tr>
                 <td style="color:#ffffff; font-family: Georgia, serif; font-size:22px; text-align:center; background-color:#0f6cbd; padding:24px">
                 <font color="#ffcc00" face="Arial" size="4">Sale</font></td></tr></table>
                 <p style="margin:0 0 12px; line-height:1.6; border-left:4px solid #ccc">x</p>"##,
        );
        for kept in [
            r##"bgcolor="#0f6cbd""##,
            r#"cellpadding="12""#,
            r#"align="center""#,
            "color:#ffffff",
            "font-family:Georgia, serif",
            "text-align:center",
            "background-color:#0f6cbd",
            "padding:24px",
            r##"color="#ffcc00""##,
            r#"face="Arial""#,
            "line-height:1.6",
            "border-left:4px solid #ccc",
        ] {
            assert!(clean.contains(kept), "{kept} is missing from {clean}");
        }
    }

    #[test]
    fn nothing_that_runs_submits_or_frames_survives() {
        let clean = sanitize_rich(
            r#"<script>alert(1)</script><p onclick="x()" onmouseover="y()">text</p>
               <iframe src="https://evil.example"></iframe><form action="https://evil.example"><input name="a"><button>go</button></form>
               <a href="javascript:alert(1)">bad</a><a href="vbscript:x">bad2</a><a href="https://example.com/ok">good</a>
               <img src="javascript:alert(1)"><img src="data:text/html,<script>1</script>"><img src="x" onerror="alert(1)">
               <object data="x"></object><embed src="x"><svg onload="alert(1)"><circle/></svg>
               <link rel="stylesheet" href="https://evil.example/x.css"><meta http-equiv="refresh" content="0;url=https://evil.example">
               <base href="https://evil.example/"><video src="x"></video>"#,
        );
        let lower = clean.to_lowercase();
        for gone in [
            "<script",
            "alert",
            "onclick",
            "onmouseover",
            "onerror",
            "onload",
            "<iframe",
            "<form",
            "<input",
            "<button",
            "javascript:",
            "vbscript:",
            "<object",
            "<embed",
            "<svg",
            "<link",
            "<meta",
            "<base",
            "<video",
            "evil.example",
            "data:text/html",
        ] {
            assert!(!lower.contains(gone), "{gone} survived in {clean}");
        }
        assert!(clean.contains(r#"href="https://example.com/ok""#));
        assert!(clean.contains("text"));
    }

    #[test]
    fn css_that_reaches_outside_or_pins_itself_is_dropped() {
        let clean = sanitize_rich(
            r#"<p style="color:red; background:url(https://track.example/p.gif); width:expression(alert(1)); behavior:url(x.htc); position:fixed; top:0; -moz-binding:url(x); font-size:12px; co\6c or:blue">x</p>"#,
        );
        assert!(
            clean.contains("color:red") && clean.contains("font-size:12px"),
            "{clean}"
        );
        for gone in [
            "url(",
            "expression",
            "behavior",
            "position:fixed",
            "binding",
            "track.example",
            "\\",
        ] {
            assert!(!clean.contains(gone), "{gone} survived in {clean}");
        }

        let sheet = safe_stylesheet(
            "@import url(https://evil.example/a.css);\n.a{color:red}\n.b{background:url(https://track.example/b.gif)}\n@font-face{font-family:x;src:url(https://evil.example/f.woff)}\n@media (max-width:600px){.c{display:none}.d{background:URL(x)}}\n.e{position:fixed;top:0}\n.f{font-weight:bold}",
        );
        assert!(
            sheet.contains(".a{color:red}") && sheet.contains(".f{font-weight:bold}"),
            "{sheet}"
        );
        for gone in [
            "@import",
            "url(",
            "URL(",
            "@font-face",
            "evil.example",
            "track.example",
            "position:fixed",
        ] {
            assert!(!sheet.contains(gone), "{gone} survived in {sheet}");
        }
    }

    #[test]
    fn the_page_allows_no_script_and_no_network() {
        let page = page(&sanitize_rich("<p>Hello</p>"));
        assert!(page.html.starts_with("<!doctype html>"));
        assert!(page.html.contains(
            r#"<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; font-src data:">"#
        ));
        assert!(
            page.html
                .contains(r#"<meta name="referrer" content="no-referrer">"#)
        );
        assert!(page.html.contains("<body><p>Hello</p></body>"));
        assert!(page.missing_pictures.is_empty());
    }

    #[test]
    fn pictures_are_only_ever_data_urls_built_by_rustlook() {
        let rich = sanitize_rich(
            r#"<p><img src="https://cdn.example.net/hero.jpg" srcset="https://cdn.example.net/hero@2x.jpg 2x" alt="Hero" width="600">
               <img src="cid:logo@example"><img src="https://cdn.example.net/hero.jpg"><img src="https://track.example.net/open.gif" width="1" height="1">
               <img src="data:image/png;base64,AAAA" alt="kept"></p>"#,
        );
        // Nothing allowed: no picture has a source the view could fetch.
        let blocked = page(&rich);
        assert!(
            !blocked.html.contains("cdn.example.net")
                && !blocked.html.contains("track.example.net")
        );
        assert!(!blocked.html.contains("cid:") && !blocked.html.contains("srcset"));
        assert!(
            blocked.html.contains(r#"alt="Hero""#),
            "the description stays"
        );
        assert!(
            blocked.html.contains("data:image/png;base64,AAAA"),
            "a picture of the body stays"
        );
        assert_eq!(
            blocked.missing_pictures,
            [
                "https://cdn.example.net/hero.jpg",
                "https://track.example.net/open.gif"
            ],
            "each web picture once; the attachment is not a web picture"
        );

        // The attachment and one web picture were fetched by Rustlook.
        let shown = web_page(
            &rich,
            &PageOptions {
                dark: false,
                font_size: 14.0,
                picture: &|source| match source {
                    "cid:logo@example" => Some("data:image/png;base64,LOGO".into()),
                    "https://cdn.example.net/hero.jpg" => {
                        Some("data:image/jpeg;base64,HERO".into())
                    }
                    // Something that is not a picture is never put in the page.
                    "https://track.example.net/open.gif" => {
                        Some("data:text/html;base64,PHA+".into())
                    }
                    _ => None,
                },
                marks: &[],
            },
        );
        assert_eq!(shown.html.matches("data:image/jpeg;base64,HERO").count(), 2);
        assert!(shown.html.contains("data:image/png;base64,LOGO"));
        assert!(!shown.html.contains("data:text/html"));
        assert_eq!(
            shown.missing_pictures,
            ["https://track.example.net/open.gif"]
        );
    }

    #[test]
    fn the_words_searched_for_are_marked_but_never_inside_a_style_sheet() {
        let page = web_page(
            &sanitize_rich(
                "<style>.plan{color:red}</style><p class=\"plan\">The release <b>plan</b> is planned.</p>",
            ),
            &PageOptions {
                dark: false,
                font_size: 14.0,
                picture: &|_| None,
                marks: &["plan"],
            },
        );
        assert!(
            page.html.contains("<b><mark>plan</mark></b>"),
            "{}",
            page.html
        );
        assert!(page.html.contains("<mark>plan</mark>ned"), "{}", page.html);
        assert!(
            page.html.contains("<body><style>.plan{color:red}</style>"),
            "the style sheet is left alone, and stays a style sheet: {}",
            page.html
        );
        assert!(
            page.html.contains(r#"class="plan""#),
            "attributes are left alone"
        );
    }

    #[test]
    fn every_picture_of_a_signature_is_found_however_deep_its_tables() {
        let signature = r#"<table><tr><td><table><tr><td><img src="cid:logo@x"></td></tr>
            <tr><td><a href="https://example.com"><img src="cid:in@x"></a><img src="cid:tw@x">
            <img src="cid:logo@x"><img src="https://example.com/web.png"></td></tr></table>
            </td></tr></table>"#;
        assert_eq!(
            attachment_ids(&sanitize_rich(signature)),
            ["logo@x", "in@x", "tw@x"]
        );
    }

    #[test]
    fn a_link_says_where_it_really_leads() {
        let page = page(&sanitize_rich(
            r#"<a href="https://phish.example/login" title="https://bank.example">https://bank.example</a>"#,
        ));
        assert!(
            page.html.contains(r#"title="https://phish.example/login""#),
            "{}",
            page.html
        );
        assert!(!page.html.contains(r#"title="https://bank.example""#));
    }

    #[test]
    fn a_plain_message_follows_the_dark_window_and_a_designed_one_keeps_its_paper() {
        let dark = |rich: &str| {
            web_page(
                rich,
                &PageOptions {
                    dark: true,
                    font_size: 14.0,
                    picture: &|_| None,
                    marks: &[],
                },
            )
            .html
        };
        let plain = dark(&sanitize_rich("<p>Hello <b>there</b></p>"));
        assert!(
            plain.contains("background:#292929") && plain.contains("color:#ffffff"),
            "{plain}"
        );
        let designed = dark(&sanitize_rich(
            r##"<table bgcolor="#ffffff"><tr><td>Sale</td></tr></table>"##,
        ));
        assert!(designed.contains("background:#ffffff") && designed.contains("color:#242424"));
        // The style sheet of a mail cannot close the page's own and smuggle markup in.
        let sneaky = dark(&sanitize_rich(
            "<style>p{color:red}</style><p>x</p><style></style><script>alert(1)</script>",
        ));
        assert!(
            !sneaky.contains("<script") && !sneaky.contains("alert"),
            "{sneaky}"
        );
    }
}
