//! First step of the reading pipeline: strip everything active or dangerous from mail HTML.
//!
//! The conversion to a [`super::Document`] only keeps a handful of elements anyway, but the
//! sanitized HTML is also what gets cached and what the search text is derived from, so
//! nothing harmful is ever stored.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::LazyLock;

use ammonia::Builder;

/// Elements whose content is dropped with them.
const DROPPED_WITH_CONTENT: [&str; 16] = [
    "script", "style", "head", "title", "iframe", "object", "embed", "noscript", "template", "svg",
    "math", "select", "textarea", "button", "video", "audio",
];

/// Structure and text elements that survive. Forms, frames, media and scripting do not.
const TAGS: [&str; 59] = [
    "a",
    "abbr",
    "address",
    "b",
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
    "div",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "font",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "html",
    "i",
    "img",
    "ins",
    "kbd",
    "li",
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
    "sub",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "tt",
    "u",
    "ul",
];

/// Style properties the conversion reads. No positioning, no backgrounds, no `behavior`.
const STYLE_PROPERTIES: [&str; 12] = [
    "display",
    "visibility",
    "max-height",
    "opacity",
    "font-size",
    "mso-hide",
    "font-weight",
    "font-style",
    "text-decoration",
    "text-decoration-line",
    "width",
    "height",
];

static BUILDER: LazyLock<Builder<'static>> = LazyLock::new(|| {
    let mut builder = Builder::empty();
    builder
        .tags(HashSet::from(TAGS))
        .clean_content_tags(HashSet::from(DROPPED_WITH_CONTENT))
        .generic_attributes(HashSet::from(["style", "hidden", "dir", "lang", "title"]))
        .add_tag_attributes("a", ["href", "name"])
        .add_tag_attributes("img", ["src", "alt", "width", "height"])
        .add_tag_attributes("table", ["border", "role", "width"])
        .add_tag_attributes("td", ["colspan", "rowspan", "width"])
        .add_tag_attributes("th", ["colspan", "rowspan", "width"])
        .add_tag_attributes("ol", ["start", "type"])
        .add_tag_attributes("blockquote", ["type", "class"])
        .add_tag_attributes("div", ["id", "class"])
        .add_tag_attributes("font", ["face"])
        .url_schemes(HashSet::from([
            "http", "https", "mailto", "tel", "cid", "data",
        ]))
        .url_relative(ammonia::UrlRelative::Deny)
        .attribute_filter(filter_attribute)
        .link_rel(None)
        .strip_comments(true);
    builder
});

/// A second look at the attributes that carry URLs or CSS.
fn filter_attribute<'value>(
    element: &str,
    attribute: &str,
    value: &'value str,
) -> Option<Cow<'value, str>> {
    match (element, attribute) {
        (_, "style") => {
            let style = safe_style(value);
            (!style.is_empty()).then_some(Cow::Owned(style))
        }
        ("a", "href") => is_safe_link(value).then_some(Cow::Borrowed(value)),
        ("img", "src") => is_safe_image(value).then_some(Cow::Borrowed(value)),
        _ => Some(Cow::Borrowed(value)),
    }
}

/// The declarations of a `style` attribute that are on the list and whose value is a plain
/// keyword, number or colour. Anything with a function (`url()`, `expression()`), a quote or
/// an escape is dropped.
fn safe_style(style: &str) -> String {
    let plain = |value: &str| {
        value.len() <= 64
            && value
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || " .,%#!-".contains(character))
    };
    style
        .split(';')
        .filter_map(|declaration| {
            let (name, value) = declaration.split_once(':')?;
            let (name, value) = (name.trim().to_ascii_lowercase(), value.trim());
            (STYLE_PROPERTIES.contains(&name.as_str()) && !value.is_empty() && plain(value))
                .then(|| format!("{name}:{value}"))
        })
        .collect::<Vec<_>>()
        .join(";")
}

fn has_scheme(url: &str, schemes: &[&str]) -> bool {
    let url = url.trim_start().to_ascii_lowercase();
    schemes.iter().any(|scheme| url.starts_with(scheme))
}

/// Links lead to the web, a mail address or a phone number. Nothing else.
fn is_safe_link(url: &str) -> bool {
    has_scheme(url, &["http://", "https://", "mailto:", "tel:"])
}

/// Pictures come from the web, from an attachment, or from the body itself as a bitmap.
fn is_safe_image(url: &str) -> bool {
    has_scheme(
        url,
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
}

/// `html` without scripts, frames, forms, event handlers, dangerous URLs or dangerous CSS.
pub fn sanitize(html: &str) -> String {
    BUILDER.clean(html).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_frames_forms_and_handlers_are_gone() {
        let clean = sanitize(
            r#"<p onclick="steal()">Hello <script>alert(1)</script><b onmouseover="x()">world</b></p>
               <iframe src="https://evil.example/"></iframe>
               <form action="https://evil.example/"><input name="password"><button>Go</button></form>
               <object data="x.swf"></object><embed src="x.swf">
               <img src="https://example.com/a.png" onerror="steal()">"#,
        );
        for gone in [
            "script",
            "alert",
            "onclick",
            "onmouseover",
            "onerror",
            "iframe",
            "<form",
            "<input",
            "<button",
            "object",
            "embed",
            "steal",
            "evil.example",
        ] {
            assert!(!clean.contains(gone), "{gone} survived in {clean}");
        }
        assert!(clean.contains("<b>world</b>"), "{clean}");
        assert!(
            clean.contains(r#"src="https://example.com/a.png""#),
            "{clean}"
        );
    }

    #[test]
    fn dangerous_urls_are_dropped_and_safe_ones_stay() {
        let clean = sanitize(
            r#"<a href="javascript:alert(1)">a</a><a href="vbscript:x">b</a>
               <a href="file:///etc/passwd">c</a><a href="/relative">d</a>
               <a href="https://example.com/">e</a><a href="mailto:ada@example.com">f</a>
               <img src="cid:logo@example"><img src="javascript:alert(1)">"#,
        );
        for gone in ["javascript", "vbscript", "file:", "/relative"] {
            assert!(!clean.contains(gone), "{gone} survived in {clean}");
        }
        assert!(clean.contains(r#"href="https://example.com/""#), "{clean}");
        assert!(
            clean.contains(r#"href="mailto:ada@example.com""#),
            "{clean}"
        );
        assert!(clean.contains(r#"src="cid:logo@example""#), "{clean}");
    }

    #[test]
    fn style_sheets_go_and_inline_styles_keep_only_harmless_properties() {
        let clean = sanitize(
            r#"<style>body { background: url(https://evil.example/track) }</style>
               <span style="font-weight: bold; background-image: url(https://evil.example/t.png); position: fixed; behavior: url(x.htc); display: none">x</span>"#,
        );
        for gone in [
            "evil.example",
            "background",
            "position",
            "behavior",
            "<style",
        ] {
            assert!(!clean.contains(gone), "{gone} survived in {clean}");
        }
        assert!(
            clean.contains(r#"style="font-weight:bold;display:none""#),
            "{clean}"
        );
    }

    #[test]
    fn style_values_with_functions_quotes_or_escapes_are_dropped() {
        assert_eq!(
            safe_style(
                "width: expression(steal()); height: 10px; display: n\\6fne; font-weight: 'bold'; opacity: 0"
            ),
            "height:10px;opacity:0"
        );
        assert_eq!(
            safe_style("WIDTH: 100% !important; color: red"),
            "width:100% !important"
        );
        assert_eq!(
            sanitize(r#"<p style="position:absolute">x</p>"#),
            "<p>x</p>"
        );
    }

    #[test]
    fn data_urls_are_only_bitmaps_in_pictures() {
        let clean = sanitize(
            r#"<a href="data:text/html;base64,PHNjcmlwdD4=">a</a>
               <img src="data:image/png;base64,iVBORw0KGgo=">
               <img src="data:image/svg+xml;base64,PHN2Zz4="><img src="data:text/html,x">"#,
        );
        assert!(
            clean.contains("data:image/png;base64,iVBORw0KGgo="),
            "{clean}"
        );
        for gone in ["data:text/html", "svg"] {
            assert!(!clean.contains(gone), "{gone} survived in {clean}");
        }
    }

    #[test]
    fn comments_and_conditional_blocks_are_stripped() {
        let clean = sanitize("<p>a<!-- secret --><!--[if mso]><b>mso only</b><![endif]-->b</p>");
        assert_eq!(clean, "<p>ab</p>");
    }

    #[test]
    fn plain_text_passes_through_escaped() {
        assert_eq!(sanitize("1 < 2 & 3"), "1 &lt; 2 &amp; 3");
    }
}
