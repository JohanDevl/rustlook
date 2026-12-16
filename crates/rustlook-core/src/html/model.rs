//! The element tree a message body is turned into.
//!
//! GPUI has no web engine, so mail HTML is not displayed as HTML: it is reduced to these few
//! elements, which the UI draws with native widgets. Anything outside this model (scripts,
//! styles, forms, positioning) simply does not exist once a body is a [`Document`].

/// A message body, ready to draw.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Document {
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Paragraph(Vec<Inline>),
    Heading {
        /// 1 to 6.
        level: u8,
        content: Vec<Inline>,
    },
    List {
        ordered: bool,
        /// The number of the first item of an ordered list.
        start: u32,
        items: Vec<Vec<Block>>,
    },
    /// Quoted text, drawn indented: `blockquote`, or `>` lines in a plain text mail.
    Quote(Vec<Block>),
    /// `pre`: text with its line breaks and spaces kept, in a fixed-width font.
    Preformatted(String),
    /// A table of data. Tables that only lay a mail out are flattened into their content.
    Table(Table),
    Image(Image),
    /// `hr`.
    Rule,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    pub rows: Vec<Vec<Cell>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cell {
    /// A `th` cell.
    pub header: bool,
    pub content: Vec<Inline>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inline {
    Text(TextRun),
    /// A small picture inside a line of text, such as an emoji or an icon.
    Image(Image),
    LineBreak,
}

/// Text with one style, and the link it belongs to if any.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextRun {
    pub text: String,
    pub style: TextStyle,
    /// The real target, shown on hover before the link opens in the default browser.
    pub link: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    /// `code`, `kbd`, `tt`: fixed-width.
    pub code: bool,
    /// A word the user searched for, marked in the opened message.
    pub highlight: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub source: ImageSource,
    pub alt: String,
    /// The size the mail asks for, in CSS pixels.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Where a click on the picture leads.
    pub link: Option<String>,
}

/// Where the bytes of a picture come from. This decides whether it may load by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageSource {
    /// `cid:`: an inline attachment of the message. Always shown.
    Attachment(String),
    /// A `data:` URL carried in the body itself. Always shown.
    Embedded(String),
    /// A picture on a web server. Loading it tells the server that the mail was opened, so
    /// it stays blocked until the user asks for the pictures or trusts the sender.
    Remote(String),
}

impl ImageSource {
    pub fn is_remote(&self) -> bool {
        matches!(self, ImageSource::Remote(_))
    }
}

impl Document {
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// Calls `visit` for every picture of the document, in reading order.
    pub fn for_each_image<'a>(&'a self, visit: &mut dyn FnMut(&'a Image)) {
        fn in_inlines<'a>(inlines: &'a [Inline], visit: &mut dyn FnMut(&'a Image)) {
            for inline in inlines {
                if let Inline::Image(image) = inline {
                    visit(image);
                }
            }
        }
        fn in_blocks<'a>(blocks: &'a [Block], visit: &mut dyn FnMut(&'a Image)) {
            for block in blocks {
                match block {
                    Block::Paragraph(content) | Block::Heading { content, .. } => {
                        in_inlines(content, visit)
                    }
                    Block::List { items, .. } => {
                        items.iter().for_each(|item| in_blocks(item, visit))
                    }
                    Block::Quote(blocks) => in_blocks(blocks, visit),
                    Block::Table(table) => table
                        .rows
                        .iter()
                        .flatten()
                        .for_each(|cell| in_inlines(&cell.content, visit)),
                    Block::Image(image) => visit(image),
                    Block::Preformatted(_) | Block::Rule => {}
                }
            }
        }
        in_blocks(&self.blocks, visit);
    }

    /// How many pictures would be fetched from the web if the user allowed them.
    pub fn remote_image_count(&self) -> usize {
        let mut count = 0;
        self.for_each_image(&mut |image| count += usize::from(image.source.is_remote()));
        count
    }

    /// The `cid:` ids of the inline attachments the body shows.
    pub fn attachment_ids(&self) -> Vec<&str> {
        let mut ids = Vec::new();
        self.for_each_image(&mut |image| {
            if let ImageSource::Attachment(id) = &image.source {
                ids.push(id.as_str());
            }
        });
        ids
    }
}
