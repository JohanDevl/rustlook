//! A [`Document`] back to HTML: what a plain text body is cached as, and what a reply quotes.

use super::model::{Block, Document, Image, ImageSource, Inline};

impl Document {
    /// Simple, clean HTML for the document. Parsing it again gives the same document.
    pub fn to_html(&self) -> String {
        let mut html = String::new();
        write_blocks(&self.blocks, &mut html);
        html
    }
}

/// Escapes text for an element or a double-quoted attribute.
pub fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            other => escaped.push(other),
        }
    }
    escaped
}

fn write_image(image: &Image, html: &mut String) {
    let source = match &image.source {
        ImageSource::Attachment(id) => format!("cid:{id}"),
        ImageSource::Embedded(url) | ImageSource::Remote(url) => url.clone(),
    };
    let mut tag = format!(
        "<img src=\"{}\" alt=\"{}\"",
        escape(&source),
        escape(&image.alt)
    );
    if let Some(width) = image.width {
        tag.push_str(&format!(" width=\"{width}\""));
    }
    if let Some(height) = image.height {
        tag.push_str(&format!(" height=\"{height}\""));
    }
    tag.push('>');
    match &image.link {
        Some(link) => html.push_str(&format!("<a href=\"{}\">{tag}</a>", escape(link))),
        None => html.push_str(&tag),
    }
}

fn write_inlines(content: &[Inline], html: &mut String) {
    for inline in content {
        match inline {
            Inline::LineBreak => html.push_str("<br>"),
            Inline::Image(image) => write_image(image, html),
            Inline::Text(run) => {
                let style = run.style;
                let tags: Vec<&str> = [
                    (style.bold, "b"),
                    (style.italic, "i"),
                    (style.underline, "u"),
                    (style.strikethrough, "s"),
                    (style.code, "code"),
                    (style.highlight, "mark"),
                ]
                .iter()
                .filter_map(|(set, tag)| set.then_some(*tag))
                .collect();
                if let Some(link) = &run.link {
                    html.push_str(&format!("<a href=\"{}\">", escape(link)));
                }
                for tag in &tags {
                    html.push_str(&format!("<{tag}>"));
                }
                html.push_str(&escape(&run.text));
                for tag in tags.iter().rev() {
                    html.push_str(&format!("</{tag}>"));
                }
                if run.link.is_some() {
                    html.push_str("</a>");
                }
            }
        }
    }
}

fn write_blocks(blocks: &[Block], html: &mut String) {
    for block in blocks {
        match block {
            Block::Paragraph(content) => {
                html.push_str("<p>");
                write_inlines(content, html);
                html.push_str("</p>");
            }
            Block::Heading { level, content } => {
                let level = (*level).clamp(1, 6);
                html.push_str(&format!("<h{level}>"));
                write_inlines(content, html);
                html.push_str(&format!("</h{level}>"));
            }
            Block::List {
                ordered,
                start,
                items,
            } => {
                let tag = if *ordered { "ol" } else { "ul" };
                if *ordered && *start != 1 {
                    html.push_str(&format!("<ol start=\"{start}\">"));
                } else {
                    html.push_str(&format!("<{tag}>"));
                }
                for item in items {
                    html.push_str("<li>");
                    // A single paragraph needs no wrapper inside its item.
                    match item.as_slice() {
                        [Block::Paragraph(content)] => write_inlines(content, html),
                        blocks => write_blocks(blocks, html),
                    }
                    html.push_str("</li>");
                }
                html.push_str(&format!("</{tag}>"));
            }
            Block::Quote(quoted) => {
                html.push_str("<blockquote>");
                write_blocks(quoted, html);
                html.push_str("</blockquote>");
            }
            Block::Preformatted(code) => {
                html.push_str("<pre>");
                html.push_str(&escape(code));
                html.push_str("</pre>");
            }
            Block::Table(table) => {
                html.push_str("<table border=\"1\">");
                for row in &table.rows {
                    html.push_str("<tr>");
                    for cell in row {
                        let tag = if cell.header { "th" } else { "td" };
                        html.push_str(&format!("<{tag}>"));
                        write_inlines(&cell.content, html);
                        html.push_str(&format!("</{tag}>"));
                    }
                    html.push_str("</tr>");
                }
                html.push_str("</table>");
            }
            Block::Image(image) => write_image(image, html),
            Block::Rule => html.push_str("<hr>"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_escaped() {
        let document = Document::from_plain_text("1 < 2 && \"x\" > y");
        assert_eq!(
            document.to_html(),
            "<p>1 &lt; 2 &amp;&amp; &quot;x&quot; &gt; y</p>"
        );
    }

    #[test]
    fn plain_text_becomes_paragraphs_quotes_and_links() {
        let document =
            Document::from_plain_text("Hi,\nsee https://example.com/a?b=1&c=2\n\n> quoted");
        assert_eq!(
            document.to_html(),
            "<p>Hi,<br>see <a href=\"https://example.com/a?b=1&amp;c=2\">https://example.com/a?b=1&amp;c=2</a></p><blockquote><p>quoted</p></blockquote>"
        );
    }

    /// Serializing and parsing again must not change a document: checked on every sample.
    #[test]
    fn html_round_trips_through_the_parser() {
        let samples = [
            "<h2>Title</h2><p>Hello <b>bold <i>both</i></b> and <code>code</code> <s>gone</s></p>",
            "<ul><li>one</li><li><p>two</p><ol start=\"4\"><li>four</li></ol></li></ul>",
            "<blockquote><p>a</p><blockquote><p>b<br>c</p></blockquote></blockquote><hr>",
            "<pre>fn main() {\n    x < y;\n}</pre>",
            "<table border=\"1\"><tr><th>A</th><th>B</th></tr><tr><td>1</td><td><a href=\"https://example.com/\">2</a></td></tr></table>",
            "<p>icon <img src=\"cid:icon@x\" alt=\"i\" width=\"16\" height=\"16\"> text</p><img src=\"https://example.com/big.png\" alt=\"Big &amp; wide\" width=\"600\" height=\"200\">",
            "<p><a href=\"https://example.com/x\"><img src=\"https://example.com/banner.png\" alt=\"Banner\" width=\"300\" height=\"100\"></a></p>",
        ];
        for sample in samples {
            let document = Document::from_html(sample);
            let again = Document::from_html(&document.to_html());
            assert_eq!(again, document, "{sample}\n{}", document.to_html());
        }
    }
}
