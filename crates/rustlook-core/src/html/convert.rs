//! Second step of the reading pipeline: sanitized HTML to a [`Document`].

use html5ever::tendril::TendrilSink;
use html5ever::{ParseOpts, parse_document};
use markup5ever_rcdom::{Handle, NodeData, RcDom};

use super::model::{Block, Cell, Document, Image, ImageSource, Inline, Table, TextRun, TextStyle};
use super::sanitize::sanitize;

/// Pictures up to this size sit in the line of text; larger ones are blocks of their own.
const INLINE_IMAGE_MAX: u32 = 48;
/// Data tables wider than this are treated as layout.
const MAX_DATA_COLUMNS: usize = 12;

impl Document {
    /// Sanitizes `html` and turns it into elements. Never fails: broken markup is repaired
    /// the way a browser would, and what the model cannot express is dropped.
    pub fn from_html(html: &str) -> Document {
        Document::from_sanitized_html(&sanitize(html))
    }

    /// Like [`Document::from_html`] for HTML that already went through [`sanitize`].
    pub fn from_sanitized_html(html: &str) -> Document {
        let dom = parse_document(RcDom::default(), ParseOpts::default()).one(html);
        let mut sink = Sink::default();
        walk_children(&dom.document, &Context::default(), &mut sink);
        Document {
            blocks: sink.finish(),
        }
    }
}

/// What an element inherits from its ancestors.
#[derive(Debug, Clone, Default)]
struct Context {
    style: TextStyle,
    link: Option<String>,
    /// Inside text of no size (`font-size: 0`): its text is not shown, its pictures are.
    /// Signatures set it around rows of icons to get rid of the spaces between them.
    no_text: bool,
}

/// Collects blocks, and the inline content of the paragraph being built.
#[derive(Default)]
struct Sink {
    blocks: Vec<Block>,
    pending: Vec<Inline>,
}

fn is_blank(text: &str) -> bool {
    text.chars().all(char::is_whitespace)
}

impl Sink {
    /// Adds text, collapsing whitespace the way HTML does.
    fn push_text(&mut self, raw: &str, context: &Context) {
        let mut text = String::with_capacity(raw.len());
        let mut last_was_space = match self.pending.last() {
            None | Some(Inline::LineBreak) => true,
            Some(Inline::Text(run)) => run.text.ends_with(' '),
            Some(Inline::Image(_)) => false,
        };
        for character in raw.chars() {
            if matches!(character, ' ' | '\t' | '\n' | '\r' | '\x0c') {
                if !last_was_space {
                    text.push(' ');
                }
                last_was_space = true;
            } else {
                // A non-breaking space does not collapse, but is drawn as a space.
                text.push(if character == '\u{a0}' {
                    ' '
                } else {
                    character
                });
                last_was_space = false;
            }
        }
        if text.is_empty() {
            return;
        }
        if let Some(Inline::Text(run)) = self.pending.last_mut()
            && run.style == context.style
            && run.link == context.link
        {
            run.text.push_str(&text);
            return;
        }
        self.pending.push(Inline::Text(TextRun {
            text,
            style: context.style,
            link: context.link.clone(),
        }));
    }

    fn trim_trailing_space(&mut self) {
        if let Some(Inline::Text(run)) = self.pending.last_mut() {
            let trimmed = run.text.trim_end().len();
            run.text.truncate(trimmed);
            if run.text.is_empty() {
                self.pending.pop();
            }
        }
    }

    /// `br`. Two in a row end the paragraph.
    fn push_break(&mut self) {
        self.trim_trailing_space();
        match self.pending.last() {
            None => {}
            Some(Inline::LineBreak) => {
                self.pending.pop();
                self.flush();
            }
            Some(_) => self.pending.push(Inline::LineBreak),
        }
    }

    /// Ends the paragraph being built. Paragraphs without anything visible are dropped.
    fn flush(&mut self) {
        self.trim_trailing_space();
        while matches!(self.pending.last(), Some(Inline::LineBreak)) {
            self.pending.pop();
            self.trim_trailing_space();
        }
        let content = std::mem::take(&mut self.pending);
        let visible = content.iter().any(|inline| match inline {
            Inline::Text(run) => !is_blank(&run.text),
            Inline::Image(_) => true,
            Inline::LineBreak => false,
        });
        if visible {
            self.blocks.push(Block::Paragraph(content));
        }
    }

    fn push_block(&mut self, block: Block) {
        self.flush();
        self.blocks.push(block);
    }

    fn finish(mut self) -> Vec<Block> {
        self.flush();
        self.blocks
    }
}

fn tag_of(node: &Handle) -> Option<&str> {
    match &node.data {
        NodeData::Element { name, .. } => Some(&name.local),
        _ => None,
    }
}

fn attribute(node: &Handle, wanted: &str) -> Option<String> {
    match &node.data {
        NodeData::Element { attrs, .. } => attrs
            .borrow()
            .iter()
            .find(|attribute| &*attribute.name.local == wanted)
            .map(|attribute| attribute.value.to_string()),
        _ => None,
    }
}

/// The value of one property of the `style` attribute, in lower case.
fn style_property(node: &Handle, wanted: &str) -> Option<String> {
    let style = attribute(node, "style")?;
    style.split(';').find_map(|declaration| {
        let (name, value) = declaration.split_once(':')?;
        (name.trim().eq_ignore_ascii_case(wanted)).then(|| value.trim().to_ascii_lowercase())
    })
}

/// The leading number of a length such as `600`, `600px` or `12.5pt`.
fn leading_number(text: &str) -> Option<f32> {
    let digits: String = text
        .trim()
        .chars()
        .take_while(|character| character.is_ascii_digit() || *character == '.')
        .collect();
    digits.parse().ok()
}

/// Hidden by the mail itself: the preheader of a newsletter, mobile-only blocks and so on.
fn is_hidden(node: &Handle) -> bool {
    let zero = |property: &str, limit: f32| {
        style_property(node, property)
            .and_then(|value| leading_number(&value))
            .is_some_and(|number| number <= limit)
    };
    attribute(node, "hidden").is_some()
        || style_property(node, "display").is_some_and(|value| value.starts_with("none"))
        || style_property(node, "visibility").is_some_and(|value| value.starts_with("hidden"))
        || style_property(node, "mso-hide").is_some_and(|value| value.starts_with("all"))
        || zero("max-height", 0.0)
        || zero("opacity", 0.0)
}

/// Whether the text of `node` has no size: hidden, unlike its pictures.
fn has_no_text_size(node: &Handle) -> bool {
    style_property(node, "font-size")
        .and_then(|value| leading_number(&value))
        .is_some_and(|number| number <= 1.0)
}

fn styled(node: &Handle, tag: &str, context: &Context) -> Context {
    let mut context = context.clone();
    context.no_text |= has_no_text_size(node);
    let style = &mut context.style;
    match tag {
        "b" | "strong" => style.bold = true,
        "i" | "em" | "cite" => style.italic = true,
        "u" | "ins" => style.underline = true,
        "s" | "strike" | "del" => style.strikethrough = true,
        "code" | "kbd" | "samp" | "tt" => style.code = true,
        _ => {}
    }
    if let Some(weight) = style_property(node, "font-weight") {
        style.bold =
            weight.starts_with("bold") || weight.parse::<u32>().is_ok_and(|weight| weight >= 600);
    }
    if let Some(slant) = style_property(node, "font-style") {
        style.italic = slant.starts_with("italic") || slant.starts_with("oblique");
    }
    let decoration = style_property(node, "text-decoration")
        .or_else(|| style_property(node, "text-decoration-line"));
    if let Some(decoration) = decoration {
        // A link without underline is still a link: only additions are taken from here.
        style.underline |= decoration.contains("underline");
        style.strikethrough |= decoration.contains("line-through");
    }
    context
}

fn walk_children(node: &Handle, context: &Context, sink: &mut Sink) {
    for child in node.children.borrow().iter() {
        walk(child, context, sink);
    }
}

/// The blocks of the children of `node`, collected apart.
fn blocks_of(node: &Handle, context: &Context) -> Vec<Block> {
    let mut sink = Sink::default();
    walk_children(node, context, &mut sink);
    sink.finish()
}

fn walk(node: &Handle, context: &Context, sink: &mut Sink) {
    let tag = match &node.data {
        NodeData::Text { contents } => {
            if !context.no_text {
                sink.push_text(&contents.borrow(), context);
            }
            return;
        }
        NodeData::Element { name, .. } => &*name.local,
        NodeData::Document => {
            walk_children(node, context, sink);
            return;
        }
        _ => return,
    };
    if is_hidden(node) {
        return;
    }
    let quiet;
    let context = if has_no_text_size(node) && !context.no_text {
        quiet = Context {
            no_text: true,
            ..context.clone()
        };
        &quiet
    } else {
        context
    };
    match tag {
        "head" | "title" | "style" | "script" | "colgroup" | "col" => {}
        "br" => sink.push_break(),
        "hr" => sink.push_block(Block::Rule),
        "img" => push_image(node, context, sink),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let content = inlines_of(blocks_of(node, &styled(node, tag, context)));
            sink.flush();
            if !content.is_empty() {
                let level = tag.as_bytes()[1] - b'0';
                sink.blocks.push(Block::Heading { level, content });
            }
        }
        "blockquote" => {
            let quoted = blocks_of(node, context);
            sink.flush();
            if !quoted.is_empty() {
                sink.blocks.push(Block::Quote(quoted));
            }
        }
        "ul" | "ol" => push_list(node, tag == "ol", context, sink),
        "pre" => {
            let mut text = String::new();
            collect_text(node, &mut text);
            let text = text.trim_matches(['\n', '\r']).to_owned();
            sink.flush();
            if !is_blank(&text) {
                sink.blocks.push(Block::Preformatted(text));
            }
        }
        "table" => push_table(node, context, sink),
        "a" => {
            let mut inner = styled(node, tag, context);
            if let Some(target) = attribute(node, "href").filter(|target| is_link(target)) {
                inner.link = Some(target);
            }
            walk_children(node, &inner, sink);
        }
        // Containers that start and end a paragraph.
        "p" | "div" | "section" | "address" | "center" | "figure" | "figcaption" | "dl" | "dt"
        | "dd" | "li" | "tr" | "td" | "th" | "caption" | "body" | "html" | "thead" | "tbody"
        | "tfoot" => {
            sink.flush();
            walk_children(node, &styled(node, tag, context), sink);
            sink.flush();
        }
        // Everything else is inline: its text flows in the current paragraph.
        _ => walk_children(node, &styled(node, tag, context), sink),
    }
}

fn is_link(target: &str) -> bool {
    let target = target.trim().to_ascii_lowercase();
    ["http://", "https://", "mailto:", "tel:"]
        .iter()
        .any(|scheme| target.starts_with(scheme))
}

fn collect_text(node: &Handle, text: &mut String) {
    match &node.data {
        NodeData::Text { contents } => text.push_str(&contents.borrow()),
        NodeData::Element { name, .. } if &*name.local == "br" => text.push('\n'),
        _ => {}
    }
    for child in node.children.borrow().iter() {
        collect_text(child, text);
    }
}

/// Flattens blocks into one run of inline content, with line breaks between them.
fn inlines_of(blocks: Vec<Block>) -> Vec<Inline> {
    let mut inlines: Vec<Inline> = Vec::new();
    let add = |content: Vec<Inline>, inlines: &mut Vec<Inline>| {
        if content.is_empty() {
            return;
        }
        if !inlines.is_empty() {
            inlines.push(Inline::LineBreak);
        }
        inlines.extend(content);
    };
    for block in blocks {
        match block {
            Block::Paragraph(content) | Block::Heading { content, .. } => {
                add(content, &mut inlines)
            }
            Block::Quote(blocks) => add(inlines_of(blocks), &mut inlines),
            Block::List { items, .. } => {
                for item in items {
                    add(inlines_of(item), &mut inlines);
                }
            }
            Block::Preformatted(text) => add(
                vec![Inline::Text(TextRun {
                    text,
                    style: TextStyle {
                        code: true,
                        ..TextStyle::default()
                    },
                    link: None,
                })],
                &mut inlines,
            ),
            Block::Table(table) => {
                for cell in table.rows.into_iter().flatten() {
                    add(cell.content, &mut inlines);
                }
            }
            Block::Image(image) => add(vec![Inline::Image(image)], &mut inlines),
            Block::Rule => {}
        }
    }
    inlines
}

fn dimension(node: &Handle, name: &str) -> Option<u32> {
    let from_attribute = attribute(node, name).filter(|value| !value.contains('%'));
    let from_style = style_property(node, name).filter(|value| value.ends_with("px"));
    from_attribute
        .or(from_style)
        .and_then(|value| leading_number(&value))
        .map(|number| number.round() as u32)
}

fn image_of(node: &Handle, context: &Context) -> Option<Image> {
    let source = attribute(node, "src")?;
    let source = source.trim();
    let lower = source.to_ascii_lowercase();
    let source = if lower.starts_with("cid:") {
        ImageSource::Attachment(source[4..].trim_matches(['<', '>']).to_owned())
    } else if lower.starts_with("data:image/") {
        ImageSource::Embedded(source.to_owned())
    } else if lower.starts_with("http://") || lower.starts_with("https://") {
        ImageSource::Remote(source.to_owned())
    } else {
        return None;
    };
    let width = dimension(node, "width");
    let height = dimension(node, "height");
    // Tracking pixels and spacers: nothing to see, and nothing to fetch.
    if width.is_some_and(|width| width <= 1) || height.is_some_and(|height| height <= 1) {
        return None;
    }
    Some(Image {
        source,
        alt: attribute(node, "alt").unwrap_or_default().trim().to_owned(),
        width,
        height,
        link: context.link.clone(),
    })
}

fn push_image(node: &Handle, context: &Context, sink: &mut Sink) {
    let Some(image) = image_of(node, context) else {
        return;
    };
    let small = |size: Option<u32>| size.is_some_and(|size| size <= INLINE_IMAGE_MAX);
    if small(image.width) && small(image.height) {
        sink.pending.push(Inline::Image(image));
    } else {
        sink.push_block(Block::Image(image));
    }
}

fn push_list(node: &Handle, ordered: bool, context: &Context, sink: &mut Sink) {
    let mut items = Vec::new();
    for child in node.children.borrow().iter() {
        let blocks = match tag_of(child) {
            Some("li") if !is_hidden(child) => blocks_of(child, &styled(child, "li", context)),
            Some("li") => continue,
            // Content outside an item: browsers show it, so it becomes an item of its own.
            _ => {
                let mut stray = Sink::default();
                walk(child, context, &mut stray);
                stray.finish()
            }
        };
        if !blocks.is_empty() {
            items.push(blocks);
        }
    }
    sink.flush();
    if !items.is_empty() {
        let start = attribute(node, "start")
            .and_then(|start| start.trim().parse().ok())
            .unwrap_or(1);
        sink.blocks.push(Block::List {
            ordered,
            start,
            items,
        });
    }
}

/// The rows of a table as lists of cells, not descending into nested tables.
fn table_rows(table: &Handle) -> Vec<Vec<Handle>> {
    fn rows_in(node: &Handle, rows: &mut Vec<Vec<Handle>>) {
        for child in node.children.borrow().iter() {
            match tag_of(child) {
                Some("tr") => rows.push(
                    child
                        .children
                        .borrow()
                        .iter()
                        .filter(|cell| matches!(tag_of(cell), Some("td" | "th")))
                        .cloned()
                        .collect(),
                ),
                Some("thead" | "tbody" | "tfoot") => rows_in(child, rows),
                _ => {}
            }
        }
    }
    let mut rows = Vec::new();
    rows_in(table, &mut rows);
    rows
}

fn has_descendant(node: &Handle, tags: &[&str]) -> bool {
    node.children.borrow().iter().any(|child| {
        tag_of(child).is_some_and(|tag| tags.contains(&tag)) || has_descendant(child, tags)
    })
}

/// Most tables in mail only place things on the page. Those are flattened; only tables that
/// look like rows of data are kept as tables.
fn is_layout_table(table: &Handle, rows: &[Vec<Handle>]) -> bool {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    if attribute(table, "role").is_some_and(|role| role.eq_ignore_ascii_case("presentation"))
        || columns <= 1
        || columns > MAX_DATA_COLUMNS
        || has_descendant(table, &["table"])
    {
        return true;
    }
    let cells = || rows.iter().flatten();
    let structured = cells().any(|cell| {
        has_descendant(
            cell,
            &[
                "img",
                "ul",
                "ol",
                "h1",
                "h2",
                "h3",
                "h4",
                "h5",
                "h6",
                "blockquote",
                "pre",
                "hr",
            ],
        )
    });
    if structured {
        return true;
    }
    let bordered = attribute(table, "border")
        .and_then(|border| leading_number(&border))
        .is_some_and(|border| border > 0.0);
    let has_header = cells().any(|cell| tag_of(cell) == Some("th"));
    !(bordered || has_header || rows.len() >= 2)
}

fn push_table(node: &Handle, context: &Context, sink: &mut Sink) {
    let rows = table_rows(node);
    if is_layout_table(node, &rows) {
        // Rows that are not in a `tr` (captions, stray content) come along too.
        sink.flush();
        walk_children(node, context, sink);
        sink.flush();
        return;
    }
    let mut table = Table::default();
    for row in rows {
        let cells: Vec<Cell> = row
            .iter()
            .filter(|cell| !is_hidden(cell))
            .map(|cell| {
                let header = tag_of(cell) == Some("th");
                let mut inner = styled(cell, "td", context);
                inner.style.bold |= header;
                Cell {
                    header,
                    content: inlines_of(blocks_of(cell, &inner)),
                }
            })
            .collect();
        if cells.iter().any(|cell| !cell.content.is_empty()) {
            table.rows.push(cells);
        }
    }
    sink.flush();
    if !table.rows.is_empty() {
        sink.blocks.push(Block::Table(table));
    }
}
