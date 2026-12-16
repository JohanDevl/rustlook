//! Marking the words the user searched for, in a line of the list and in an opened message.

use std::ops::Range;

use rustlook_store::fold_char;

use super::model::{Block, Document, Inline, TextRun};

/// Where `terms` are found in `text`, as byte ranges in reading order, without overlap.
///
/// A term matches as the search does: at the start of a word, whatever the case and the
/// accents. `liv` marks the first three letters of `Livraison`, and `helene` marks `Hélène`.
pub fn find_matches(text: &str, terms: &[&str]) -> Vec<Range<usize>> {
    let folded: Vec<(usize, char)> = text
        .char_indices()
        .map(|(index, character)| (index, fold_char(character)))
        .collect();
    let end_of = |position: usize| folded.get(position).map_or(text.len(), |(index, _)| *index);
    let mut found: Vec<Range<usize>> = Vec::new();
    for term in terms {
        let term: Vec<char> = term.trim().chars().map(fold_char).collect();
        if term.is_empty() {
            continue;
        }
        for start in 0..folded.len() {
            let at_word_start = start == 0 || !folded[start - 1].1.is_alphanumeric();
            let matches = at_word_start
                && folded.len() - start >= term.len()
                && folded[start..start + term.len()]
                    .iter()
                    .map(|(_, character)| character)
                    .eq(term.iter());
            if matches {
                found.push(folded[start].0..end_of(start + term.len()));
            }
        }
    }
    found.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in found {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

fn in_inlines(content: &[Inline], terms: &[&str]) -> Vec<Inline> {
    let mut marked = Vec::with_capacity(content.len());
    for inline in content {
        let Inline::Text(run) = inline else {
            marked.push(inline.clone());
            continue;
        };
        let matches = find_matches(&run.text, terms);
        if matches.is_empty() {
            marked.push(inline.clone());
            continue;
        }
        let mut piece = |range: Range<usize>, highlight: bool| {
            if range.is_empty() {
                return;
            }
            let mut style = run.style;
            style.highlight = highlight;
            marked.push(Inline::Text(TextRun {
                text: run.text[range].to_owned(),
                style,
                link: run.link.clone(),
            }));
        };
        let mut position = 0;
        for range in matches {
            piece(position..range.start, false);
            position = range.end;
            piece(range, true);
        }
        piece(position..run.text.len(), false);
    }
    marked
}

fn in_blocks(blocks: &[Block], terms: &[&str]) -> Vec<Block> {
    blocks
        .iter()
        .map(|block| match block {
            Block::Paragraph(content) => Block::Paragraph(in_inlines(content, terms)),
            Block::Heading { level, content } => Block::Heading {
                level: *level,
                content: in_inlines(content, terms),
            },
            Block::List {
                ordered,
                start,
                items,
            } => Block::List {
                ordered: *ordered,
                start: *start,
                items: items.iter().map(|item| in_blocks(item, terms)).collect(),
            },
            Block::Quote(blocks) => Block::Quote(in_blocks(blocks, terms)),
            Block::Table(table) => {
                let mut table = table.clone();
                for cell in table.rows.iter_mut().flatten() {
                    cell.content = in_inlines(&cell.content, terms);
                }
                Block::Table(table)
            }
            Block::Preformatted(_) | Block::Image(_) | Block::Rule => block.clone(),
        })
        .collect()
}

impl Document {
    /// The document with the words of `terms` marked wherever its text has them. A word cut
    /// in two by a change of style is not marked.
    pub fn highlighted(&self, terms: &[&str]) -> Document {
        if terms.iter().all(|term| term.trim().is_empty()) {
            return self.clone();
        }
        Document {
            blocks: in_blocks(&self.blocks, terms),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked<'a>(text: &'a str, terms: &[&str]) -> Vec<&'a str> {
        find_matches(text, terms)
            .into_iter()
            .map(|range| &text[range])
            .collect()
    }

    #[test]
    fn words_match_at_their_start_without_case_or_accents() {
        assert_eq!(marked("Plan de Livraison livré", &["liv"]), ["Liv", "liv"]);
        assert_eq!(
            marked("Hélène et HELENE", &["helene"]),
            ["Hélène", "HELENE"]
        );
        assert_eq!(marked("Hélène", &["Hélè"]), ["Hélè"]);
        assert_eq!(
            marked("delivery", &["liv"]),
            Vec::<&str>::new(),
            "not inside a word"
        );
        assert_eq!(marked("re: plan (plan-b)", &["plan"]), ["plan", "plan"]);
        assert_eq!(marked("", &["x"]), Vec::<&str>::new());
        assert_eq!(marked("text", &["", "  "]), Vec::<&str>::new());
    }

    #[test]
    fn several_terms_and_phrases_are_marked_once_each_in_order() {
        assert_eq!(
            marked("release plan for the release", &["plan", "release"]),
            ["release", "plan", "release"]
        );
        assert_eq!(
            marked("the release plan", &["release plan"]),
            ["release plan"]
        );
        // Overlapping matches become one mark.
        assert_eq!(marked("release", &["rel", "release"]), ["release"]);
    }

    #[test]
    fn matches_in_a_document_keep_the_style_and_the_link_around_them() {
        let document = Document::from_html(
            r#"<p>The <b>release plan</b> is <a href="https://example.com">planned</a>.</p><pre>plan</pre>"#,
        );
        let html = document.highlighted(&["plan"]).to_html();
        assert_eq!(
            html,
            "<p>The <b>release </b><b><mark>plan</mark></b> is <a href=\"https://example.com\"><mark>plan</mark></a><a href=\"https://example.com\">ned</a>.</p><pre>plan</pre>"
        );
        assert_eq!(document.highlighted(&[]), document);
        assert_eq!(document.highlighted(&["absent"]), document);
    }

    #[test]
    fn quotes_lists_and_tables_are_searched_too() {
        let document = Document::from_html(
            "<blockquote><p>old plan</p></blockquote><ul><li>plan A</li></ul><table><tr><th>Plan</th><td>x</td></tr><tr><td>1</td><td>2</td></tr></table>",
        );
        let html = document.highlighted(&["plan"]).to_html();
        assert_eq!(html.matches("<mark>").count(), 3, "{html}");
    }
}
