//! Regression tests of the mail rendering: each sample mail in `fixtures/html` must give the
//! element tree stored next to it.
//!
//! After a deliberate change of the conversion, run the tests with `RUSTLOOK_BLESS=1` to
//! rewrite the expected trees, and review the diff.

use std::path::{Path, PathBuf};

use rustlook_core::html::{Document, sanitize};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/html")
}

fn source(name: &str) -> String {
    let path = fixtures().join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn document(name: &str) -> Document {
    let text = source(name);
    if name.ends_with(".txt") {
        Document::from_plain_text(&text)
    } else {
        Document::from_html(&text)
    }
}

/// Compares the tree of `name` with its `.tree` file.
fn check(name: &str) -> Document {
    let document = document(name);
    // Whatever the source, the document survives being written as HTML and read again.
    let again = Document::from_html(&document.to_html());
    assert!(
        again == document,
        "{name} does not round-trip.\n--- first\n{}\n--- again\n{}",
        document.dump(),
        again.dump()
    );
    let dump = document.dump();
    let expected_path = fixtures().join(name).with_extension("tree");
    if std::env::var_os("RUSTLOOK_BLESS").is_some() {
        std::fs::write(&expected_path, &dump).unwrap();
        return document;
    }
    let expected = std::fs::read_to_string(&expected_path)
        .unwrap_or_else(|error| panic!("{}: {error}", expected_path.display()))
        .replace("\r\n", "\n");
    assert!(
        dump == expected,
        "the tree of {name} changed.\n--- expected\n{expected}\n--- actual\n{dump}"
    );
    document
}

#[test]
fn plain_text() {
    let document = check("plain-text.txt");
    assert_eq!(document.remote_image_count(), 0);
    assert!(document.to_text().contains("> > Livraison prévue le 12"));
}

#[test]
fn simple_html() {
    let document = check("simple.html");
    let text = document.to_text();
    assert!(text.contains("The release plan is almost ready."), "{text}");
    assert!(text.contains("2. hardware\n"), "{text}");
    assert!(
        !text.contains("margin"),
        "style sheets are not text: {text}"
    );
}

#[test]
fn newsletter() {
    let document = check("newsletter.html");
    let dump = document.dump();
    // Logo, hero and two feature pictures; the two tracking pixels are gone.
    assert_eq!(document.remote_image_count(), 4);
    assert!(
        !dump.contains("open.gif") && !dump.contains("pixel2.gif"),
        "{dump}"
    );
    assert!(
        !dump.contains("early birds"),
        "the hidden preheader is not shown: {dump}"
    );
    assert!(
        !dump.contains("table"),
        "layout tables are flattened: {dump}"
    );
    assert!(
        dump.contains("-> https://click.example.net/unsubscribe?u=42"),
        "{dump}"
    );
}

#[test]
fn nested_reply() {
    let document = check("nested-reply.html");
    let dump = document.dump();
    // The quote of the quote is nested one level deeper.
    assert!(dump.contains("\nquote\n"), "{dump}");
    assert!(dump.contains("\n  quote\n"), "{dump}");
    assert!(!dump.contains("o:p"), "{dump}");
    assert!(
        document
            .to_text()
            .contains("> > Le client demande une démo")
    );
}

#[test]
fn inline_attachments() {
    let document = check("inline-attachments.html");
    assert_eq!(
        document.attachment_ids(),
        [
            "emoji-warning@example",
            "image001.png@01DB1234.5678ABCD",
            "logo-signature@example"
        ]
    );
    assert_eq!(document.remote_image_count(), 1);
    let dump = document.dump();
    assert!(dump.contains("image embedded data:image/png"), "{dump}");
    assert!(
        !dump.contains("spacer") && !dump.contains("local.png"),
        "{dump}"
    );
    assert!(
        !dump.contains("iVBOR"),
        "picture bytes do not belong in a dump: {dump}"
    );
}

#[test]
fn office_table() {
    let document = check("office-table.html");
    let dump = document.dump();
    assert!(dump.contains("table\n  row\n    header cell\n"), "{dump}");
    assert_eq!(dump.matches("table\n").count(), 2, "{dump}");
    assert!(
        dump.contains("preformatted\n  | total = the_vert + cafe\n  |       = 2220\n"),
        "{dump}"
    );
}

#[test]
fn hostile() {
    let document = check("hostile.html");
    let dump = document.dump();
    let clean = sanitize(&source("hostile.html"));
    for text in [&dump, &clean] {
        let lower = text.to_lowercase();
        for gone in [
            "javascript",
            "vbscript",
            "steal",
            "<script",
            "onload",
            "onerror",
            "onclick",
            "<iframe",
            "<form",
            "<input",
            "<object",
            "<embed",
            "<svg",
            "<video",
            "expression(",
            "behavior",
            "data:text/html",
            "@import",
            "http-equiv",
            "<base",
        ] {
            assert!(!lower.contains(gone), "{gone} survived:\n{text}");
        }
    }
    // The one remote picture left is blocked like any other until the user allows pictures.
    assert_eq!(document.remote_image_count(), 1);
    // A link shows its real target, whatever its text and title claim.
    assert!(
        dump.contains("text \"https://login.example.com/reset\" -> https://login.example.com.evil.example/reset"),
        "{dump}"
    );
    assert!(!dump.contains("not-so-"), "{dump}");
    // Form controls go with their content: no fake "Sign in" button text, no prefilled field.
    assert!(
        !dump.contains("Sign in") && !dump.contains("hidden default"),
        "{dump}"
    );
}

#[test]
fn signature() {
    let document = check("signature.html");
    let dump = document.dump();
    assert_eq!(
        document.attachment_ids(),
        [
            "logo.png@sig",
            "linkedin.png@sig",
            "x.png@sig",
            "youtube.png@sig"
        ],
        "every picture of the signature, even in text of no size: {dump}"
    );
    assert!(
        !dump.contains("aperçu caché"),
        "text of no size is still not shown: {dump}"
    );
    assert!(dump.contains("Grace Hopper"), "{dump}");
}

#[test]
fn every_sample_has_its_expected_tree() {
    let mut samples = 0;
    for entry in std::fs::read_dir(fixtures()).unwrap() {
        let path = entry.unwrap().path();
        let extension = path.extension().and_then(|extension| extension.to_str());
        if matches!(extension, Some("html" | "txt")) {
            samples += 1;
            assert!(
                path.with_extension("tree").exists(),
                "{} has no .tree",
                path.display()
            );
        }
    }
    assert!(samples >= 7, "only {samples} samples");
}
