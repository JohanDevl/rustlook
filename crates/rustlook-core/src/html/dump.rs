//! A readable dump of a [`Document`], for the rendering regression tests.
//!
//! One element per line, children indented. The expected dumps of the sample mails live in
//! `fixtures/html/*.tree`.

use std::fmt::Write;

use super::model::{Block, Document, Image, ImageSource, Inline};

impl Document {
    /// The element tree as text.
    pub fn dump(&self) -> String {
        let mut text = String::new();
        dump_blocks(&self.blocks, 0, &mut text);
        text
    }
}

fn line(depth: usize, content: &str, text: &mut String) {
    let _ = writeln!(text, "{}{content}", "  ".repeat(depth));
}

fn image(image: &Image) -> String {
    let source = match &image.source {
        ImageSource::Attachment(id) => format!("attachment {id}"),
        // The bytes do not belong in a dump: the type and the length tell enough.
        ImageSource::Embedded(url) => format!(
            "embedded {} ({} bytes of URL)",
            url.split([';', ',']).next().unwrap_or_default(),
            url.len()
        ),
        ImageSource::Remote(url) => format!("remote {url}"),
    };
    let mut described = format!("image {source}");
    if !image.alt.is_empty() {
        let _ = write!(described, " alt={:?}", image.alt);
    }
    if let (Some(width), Some(height)) = (image.width, image.height) {
        let _ = write!(described, " {width}x{height}");
    } else if let Some(width) = image.width {
        let _ = write!(described, " width={width}");
    } else if let Some(height) = image.height {
        let _ = write!(described, " height={height}");
    }
    if let Some(link) = &image.link {
        let _ = write!(described, " -> {link}");
    }
    described
}

fn dump_inlines(content: &[Inline], depth: usize, text: &mut String) {
    for inline in content {
        match inline {
            Inline::LineBreak => line(depth, "break", text),
            Inline::Image(picture) => line(depth, &image(picture), text),
            Inline::Text(run) => {
                let mut described = format!("text {:?}", run.text);
                let style = run.style;
                let flags: Vec<&str> = [
                    (style.bold, "bold"),
                    (style.italic, "italic"),
                    (style.underline, "underline"),
                    (style.strikethrough, "strikethrough"),
                    (style.code, "code"),
                    (style.highlight, "highlight"),
                ]
                .iter()
                .filter_map(|(set, name)| set.then_some(*name))
                .collect();
                if !flags.is_empty() {
                    let _ = write!(described, " [{}]", flags.join(" "));
                }
                if let Some(link) = &run.link {
                    let _ = write!(described, " -> {link}");
                }
                line(depth, &described, text);
            }
        }
    }
}

fn dump_blocks(blocks: &[Block], depth: usize, text: &mut String) {
    for block in blocks {
        match block {
            Block::Paragraph(content) => {
                line(depth, "paragraph", text);
                dump_inlines(content, depth + 1, text);
            }
            Block::Heading { level, content } => {
                line(depth, &format!("heading {level}"), text);
                dump_inlines(content, depth + 1, text);
            }
            Block::List {
                ordered,
                start,
                items,
            } => {
                let kind = if *ordered {
                    format!("list ordered from {start}")
                } else {
                    "list".to_owned()
                };
                line(depth, &kind, text);
                for item in items {
                    line(depth + 1, "item", text);
                    dump_blocks(item, depth + 2, text);
                }
            }
            Block::Quote(quoted) => {
                line(depth, "quote", text);
                dump_blocks(quoted, depth + 1, text);
            }
            Block::Preformatted(code) => {
                line(depth, "preformatted", text);
                for code_line in code.lines() {
                    line(depth + 1, &format!("| {code_line}"), text);
                }
            }
            Block::Table(table) => {
                line(depth, "table", text);
                for row in &table.rows {
                    line(depth + 1, "row", text);
                    for cell in row {
                        line(
                            depth + 2,
                            if cell.header { "header cell" } else { "cell" },
                            text,
                        );
                        dump_inlines(&cell.content, depth + 3, text);
                    }
                }
            }
            Block::Image(picture) => line(depth, &image(picture), text),
            Block::Rule => line(depth, "rule", text),
        }
    }
}
