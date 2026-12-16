//! Deciding, picture by picture, what a document shows.
//!
//! The conversion keeps every picture in the tree. Before a body is drawn, the UI runs it
//! through [`Document::with_images`]: remote pictures the user did not allow become a short
//! text placeholder, so nothing is fetched and no tracking server learns that the mail was
//! opened.

use super::model::{Block, Cell, Document, Image, ImageSource, Inline, Table, TextRun, TextStyle};

/// What to do with one picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageDecision {
    /// Draw it from its own source.
    Show,
    /// Draw it from another place, e.g. the cached file of an inline attachment.
    ShowFrom(ImageSource),
    /// Do not load it: show its description instead.
    Placeholder,
}

fn placeholder(image: &Image) -> TextRun {
    let label = if image.alt.is_empty() {
        "[image]".to_owned()
    } else {
        format!("[image: {}]", image.alt)
    };
    TextRun {
        text: label,
        style: TextStyle {
            italic: true,
            ..TextStyle::default()
        },
        link: None,
    }
}

type Decide<'a> = &'a dyn Fn(&Image) -> ImageDecision;

fn decided(image: &Image, decide: Decide<'_>) -> Result<Image, TextRun> {
    match decide(image) {
        ImageDecision::Show => Ok(image.clone()),
        ImageDecision::ShowFrom(source) => Ok(Image {
            source,
            ..image.clone()
        }),
        ImageDecision::Placeholder => Err(placeholder(image)),
    }
}

fn inlines(content: &[Inline], decide: Decide<'_>) -> Vec<Inline> {
    content
        .iter()
        .map(|inline| match inline {
            Inline::Image(image) => match decided(image, decide) {
                Ok(image) => Inline::Image(image),
                Err(text) => Inline::Text(text),
            },
            other => other.clone(),
        })
        .collect()
}

fn blocks(content: &[Block], decide: Decide<'_>) -> Vec<Block> {
    content
        .iter()
        .map(|block| match block {
            Block::Paragraph(content) => Block::Paragraph(inlines(content, decide)),
            Block::Heading { level, content } => Block::Heading {
                level: *level,
                content: inlines(content, decide),
            },
            Block::List {
                ordered,
                start,
                items,
            } => Block::List {
                ordered: *ordered,
                start: *start,
                items: items.iter().map(|item| blocks(item, decide)).collect(),
            },
            Block::Quote(quoted) => Block::Quote(blocks(quoted, decide)),
            Block::Table(table) => Block::Table(Table {
                rows: table
                    .rows
                    .iter()
                    .map(|row| {
                        row.iter()
                            .map(|cell| Cell {
                                header: cell.header,
                                content: inlines(&cell.content, decide),
                            })
                            .collect()
                    })
                    .collect(),
            }),
            Block::Image(image) => match decided(image, decide) {
                Ok(image) => Block::Image(image),
                Err(text) => Block::Paragraph(vec![Inline::Text(text)]),
            },
            Block::Preformatted(_) | Block::Rule => block.clone(),
        })
        .collect()
}

impl Document {
    /// The same document with `decide` applied to each picture.
    pub fn with_images(&self, decide: &dyn Fn(&Image) -> ImageDecision) -> Document {
        Document {
            blocks: blocks(&self.blocks, decide),
        }
    }

    /// The document as it may be drawn: remote pictures only when `allow_remote`, pictures
    /// carried by the body always, and inline attachments where `attachment` finds them.
    pub fn for_display(
        &self,
        allow_remote: bool,
        attachment: &dyn Fn(&str) -> Option<ImageSource>,
    ) -> Document {
        self.with_images(&|image| match &image.source {
            ImageSource::Embedded(_) => ImageDecision::Show,
            ImageSource::Remote(_) if allow_remote => ImageDecision::Show,
            ImageSource::Remote(_) => ImageDecision::Placeholder,
            ImageSource::Attachment(id) => match attachment(id) {
                Some(source) => ImageDecision::ShowFrom(source),
                None => ImageDecision::Placeholder,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIL: &str = "<p>Logo <img src=\"cid:logo@x\" alt=\"Logo\" width=\"16\" height=\"16\"> here</p>\
        <img src=\"https://cdn.example.net/hero.jpg\" alt=\"Hero\" width=\"600\" height=\"200\">\
        <img src=\"data:image/png;base64,iVBORw0KGgo=\" alt=\"Chart\">\
        <table border=\"1\"><tr><td>a</td><td><img src=\"https://cdn.example.net/i.png\" width=\"20\" height=\"20\"></td></tr><tr><td>b</td><td>c</td></tr></table>";

    #[test]
    fn remote_pictures_are_placeholders_until_allowed() {
        let document = Document::from_html(MAIL);
        assert_eq!(document.remote_image_count(), 2);

        let blocked = document.for_display(false, &|_| None);
        assert_eq!(blocked.remote_image_count(), 0, "nothing left to fetch");
        let html = blocked.to_html();
        assert!(!html.contains("cdn.example.net"), "{html}");
        assert!(html.contains("<i>[image: Hero]</i>"), "{html}");
        assert!(html.contains("<i>[image]</i>"), "{html}");
        assert!(
            html.contains("data:image/png"),
            "a picture in the body always shows: {html}"
        );

        let allowed = document.for_display(true, &|_| None);
        assert_eq!(allowed.remote_image_count(), 2);
    }

    #[test]
    fn inline_attachments_show_from_where_they_are_cached() {
        let document = Document::from_html(MAIL);
        let missing = document.for_display(false, &|_| None).to_html();
        assert!(missing.contains("<i>[image: Logo]</i>"), "{missing}");
        assert!(!missing.contains("cid:"), "{missing}");

        let cached = document.for_display(false, &|id| {
            (id == "logo@x").then(|| ImageSource::Embedded("data:image/png;base64,AAAA".into()))
        });
        assert_eq!(cached.attachment_ids(), Vec::<&str>::new());
        assert!(cached.to_html().contains("data:image/png;base64,AAAA"));
    }

    #[test]
    fn the_original_document_is_untouched() {
        let document = Document::from_html(MAIL);
        let before = document.clone();
        let _ = document.for_display(false, &|_| None);
        assert_eq!(document, before);
    }
}
