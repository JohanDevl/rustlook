//! A [`Document`] as plain text: what the search indexes and what a reply quotes.

use super::model::{Block, Document, Inline};

impl Document {
    /// The text of the document. Paragraphs are separated by blank lines, list items start
    /// with `-` or their number, and quotes with `>`. Pictures leave their description.
    pub fn to_text(&self) -> String {
        let mut text = String::new();
        write_blocks(&self.blocks, "", &mut text);
        text.trim_end().to_owned()
    }
}

fn inline_text(content: &[Inline]) -> String {
    let mut text = String::new();
    for inline in content {
        match inline {
            Inline::Text(run) => text.push_str(&run.text),
            Inline::LineBreak => text.push('\n'),
            Inline::Image(image) => text.push_str(&image.alt),
        }
    }
    text
}

/// Writes `paragraph`, every line behind `prefix`, then a blank line.
fn write_paragraph(paragraph: &str, prefix: &str, text: &mut String) {
    if paragraph.trim().is_empty() {
        return;
    }
    for line in paragraph.lines() {
        text.push_str(prefix);
        text.push_str(line);
        text.push('\n');
    }
    text.push_str(prefix.trim_end());
    text.push('\n');
}

fn write_blocks(blocks: &[Block], prefix: &str, text: &mut String) {
    for block in blocks {
        match block {
            Block::Paragraph(content) | Block::Heading { content, .. } => {
                write_paragraph(&inline_text(content), prefix, text)
            }
            Block::Preformatted(code) => write_paragraph(code, prefix, text),
            Block::Quote(quoted) => write_blocks(quoted, &format!("{prefix}> "), text),
            Block::List {
                ordered,
                start,
                items,
            } => {
                for (index, item) in items.iter().enumerate() {
                    let marker = if *ordered {
                        format!("{}. ", *start as usize + index)
                    } else {
                        "- ".to_owned()
                    };
                    let mut item_text = String::new();
                    write_blocks(item, "", &mut item_text);
                    let indent = " ".repeat(marker.len());
                    for (line_index, line) in item_text.trim_end().lines().enumerate() {
                        text.push_str(prefix);
                        text.push_str(if line_index == 0 { &marker } else { &indent });
                        text.push_str(line);
                        text.push('\n');
                    }
                }
                text.push_str(prefix.trim_end());
                text.push('\n');
            }
            Block::Table(table) => {
                let rows: Vec<String> = table
                    .rows
                    .iter()
                    .map(|row| {
                        row.iter()
                            .map(|cell| inline_text(&cell.content).replace('\n', " "))
                            .collect::<Vec<_>>()
                            .join(" | ")
                    })
                    .collect();
                write_paragraph(&rows.join("\n"), prefix, text);
            }
            Block::Image(image) => write_paragraph(&image.alt, prefix, text),
            Block::Rule => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structure_survives_as_plain_text() {
        let document = Document::from_html(
            "<h1>Plan</h1><p>Hello <b>Ada</b>,<br>see below.</p>\
             <ul><li>one</li><li>two<br>lines</li></ul><ol start=\"3\"><li>three</li></ol>\
             <blockquote><p>quoted</p><blockquote>deeper</blockquote></blockquote>\
             <pre>fn main() {\n    run();\n}</pre>\
             <table border=\"1\"><tr><th>Name</th><th>Qty</th></tr><tr><td>Tea</td><td>2</td></tr></table>\
             <img src=\"https://example.com/chart.png\" alt=\"Sales chart\" width=\"600\">",
        );
        assert_eq!(
            document.to_text(),
            "Plan\n\nHello Ada,\nsee below.\n\n- one\n- two\n  lines\n\n3. three\n\n> quoted\n>\n> > deeper\n> >\nfn main() {\n    run();\n}\n\nName | Qty\nTea | 2\n\nSales chart"
        );
    }

    #[test]
    fn plain_text_round_trips() {
        let text = "Hello,\nworld\n\n> quoted\n> more\n\nBye";
        assert_eq!(
            Document::from_plain_text(text).to_text(),
            "Hello,\nworld\n\n> quoted\n> more\n>\nBye"
        );
    }

    #[test]
    fn an_empty_document_is_empty_text() {
        assert_eq!(Document::default().to_text(), "");
        assert_eq!(
            Document::from_html("<p>&nbsp;</p><div><br></div>").to_text(),
            ""
        );
    }
}
