//! Keeping the Microsoft session across restarts of the engine.
//!
//! Many organizations do not let a sign-in persist ("Stay signed in?" is off or forbidden),
//! so the session lives in session cookies. Chromium writes those to disk, but only reads
//! them back when it believes its last run ended in a crash or when it restores its last
//! session, and restoring the last session replaces the app window Rustlook asks for with a
//! regular browser window.
//!
//! So, before each start, Rustlook marks the last run of its own profile as crashed in the
//! profile's `Preferences` file. Chromium then restores the session cookies, and
//! `--hide-crash-restore-bubble` keeps it from offering to restore pages. No cookie is read
//! or written by Rustlook: the engine does it all.
//!
//! This holds for a Chromium browser on every OS (checked by `engine-check` in CI). WebView2
//! drops its session cookies at exit whatever its profile says, so it is not marked.

use std::path::Path;

use serde_json::{Value, json};

/// The exit type Chromium records for a run that did not end cleanly.
const CRASHED: &str = "Crashed";

/// `preferences` with the last run marked as crashed. `None` when nothing has to change or
/// the content is not what Chromium writes.
fn marked(preferences: &str) -> Option<String> {
    let mut root: Value = serde_json::from_str(preferences).ok()?;
    let fields = root.as_object_mut()?;
    let profile = fields.entry("profile").or_insert_with(|| json!({}));
    let profile = profile.as_object_mut()?;
    if profile.get("exit_type").and_then(Value::as_str) == Some(CRASHED) {
        return None;
    }
    profile.insert("exit_type".to_owned(), json!(CRASHED));
    serde_json::to_string(&root).ok()
}

/// Marks the profile whose `Preferences` file is at `path`, so that the next start of the
/// engine restores its session cookies. Does nothing for a profile that never ran: there is
/// no session to keep yet. Only call this while the engine is stopped.
pub fn keep_session(path: &Path) -> std::io::Result<()> {
    let preferences = match std::fs::read_to_string(path) {
        Ok(preferences) => preferences,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let Some(marked) = marked(&preferences) else {
        return Ok(());
    };
    // Written beside the file and renamed over it, so a crash never leaves half a file.
    let temporary = path.with_extension("rustlook-tmp");
    std::fs::write(&temporary, marked)?;
    std::fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clean_exit_is_marked_and_everything_else_is_kept() {
        let marked =
            marked(r#"{"profile":{"exit_type":"Normal","name":"Rustlook"},"session":{"x":1}}"#)
                .unwrap();
        let value: Value = serde_json::from_str(&marked).unwrap();
        assert_eq!(value["profile"]["exit_type"], "Crashed");
        assert_eq!(value["profile"]["name"], "Rustlook");
        assert_eq!(value["session"]["x"], 1);
    }

    #[test]
    fn a_profile_section_is_added_when_missing() {
        let marked = marked(r#"{"browser":{}}"#).unwrap();
        let value: Value = serde_json::from_str(&marked).unwrap();
        assert_eq!(value["profile"]["exit_type"], "Crashed");
    }

    #[test]
    fn nothing_is_rewritten_when_already_marked_or_not_preferences() {
        assert_eq!(marked(r#"{"profile":{"exit_type":"Crashed"}}"#), None);
        assert_eq!(marked("not json"), None);
        assert_eq!(marked("[1, 2]"), None);
        assert_eq!(marked(r#"{"profile": 3}"#), None);
    }

    #[test]
    fn the_file_is_updated_in_place_and_a_missing_one_is_fine() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Preferences");
        keep_session(&path).unwrap();
        assert!(!path.exists(), "a profile that never ran is left alone");

        std::fs::write(&path, r#"{"profile":{"exit_type":"Normal"}}"#).unwrap();
        keep_session(&path).unwrap();
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["profile"]["exit_type"], "Crashed");
        assert_eq!(
            std::fs::read_dir(directory.path()).unwrap().count(),
            1,
            "no temporary file left"
        );

        std::fs::write(&path, "garbage").unwrap();
        keep_session(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "garbage");
    }
}
