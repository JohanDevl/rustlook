//! The files attached to messages: downloading them, keeping them, and what is safe to open.

use std::path::{Path, PathBuf};

use base64::Engine as _;
use rustlook_store::Attachment;

use crate::engine::{EngineError, EngineResult, MailEngine};

/// The longest file name kept, in characters. Longer names are cut before their extension.
const MAX_NAME: usize = 120;

/// File types the OS runs rather than shows. Rustlook never opens these: it shows them in
/// the file manager, and what happens next is the user's decision.
const RUNS_CODE: [&str; 46] = [
    "app", "appimage", "apk", "bat", "bin", "cmd", "com", "command", "cpl", "deb", "desktop",
    "dmg", "exe", "gadget", "hta", "inf", "iso", "jar", "js", "jse", "lnk", "msc", "msi", "msp",
    "pif", "pkg", "ps1", "psm1", "py", "rb", "reg", "rpm", "run", "scf", "scpt", "scr", "sh",
    "url", "vb", "vbe", "vbs", "workflow", "ws", "wsf", "wsh", "xbap",
];

/// Names Windows reserves for devices, whatever their extension.
const RESERVED: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

fn extension(name: &str) -> Option<String> {
    let name = name.trim().trim_end_matches(['.', ' ']);
    name.rsplit_once('.')
        .map(|(_, extension)| extension.to_lowercase())
        .filter(|extension| !extension.is_empty())
}

/// Whether the OS may be asked to open the file. `false` for anything it would run, and for
/// a file without extension, whose type nobody can tell.
pub fn opens_safely(name: &str) -> bool {
    extension(name).is_some_and(|extension| !RUNS_CODE.contains(&extension.as_str()))
}

/// The name of an attachment as a file name: no folder, no control character, nothing the
/// file systems of the three OS refuse, and never empty. The name comes from the sender of
/// the mail, so it is not trusted.
pub fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|character| match character {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            character if character.is_control() => '_',
            // Characters that reorder the text hide the real extension of a file.
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}' => '_',
            character => character,
        })
        .collect();
    let cleaned = cleaned
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' ']);
    let (stem, extension) = match cleaned.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && extension.chars().count() <= 16 => {
            (stem, Some(extension))
        }
        _ => (cleaned, None),
    };
    let mut stem: String = stem.chars().take(MAX_NAME).collect();
    if stem.is_empty() {
        stem = "attachment".to_owned();
    }
    if RESERVED.contains(&stem.to_lowercase().as_str()) {
        stem.push('_');
    }
    match extension {
        Some(extension) => format!("{stem}.{extension}"),
        None => stem,
    }
}

/// A `data:` URL carrying `bytes`, for a picture shown inside a message.
pub fn data_url(mime_type: &str, bytes: &[u8]) -> String {
    // Only a plain media type goes in: the value comes from the mail.
    let plain = mime_type
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || "/+.-".contains(character));
    let mime_type = if plain && mime_type.contains('/') {
        mime_type
    } else {
        "application/octet-stream"
    };
    format!(
        "data:{mime_type};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

impl MailEngine {
    fn attachment_folder(&self) -> PathBuf {
        match &self.attachment_dir {
            Some(folder) => folder.as_ref().clone(),
            None => std::env::temp_dir().join("rustlook-attachments"),
        }
    }

    fn known_attachment(&self, attachment_id: i64) -> EngineResult<Attachment> {
        self.store
            .attachment(attachment_id)?
            .ok_or(EngineError::UnknownAttachment(attachment_id))
    }

    /// The content of an attachment: from the file kept on disk when it is there, else
    /// downloaded.
    pub async fn attachment_bytes(&self, attachment_id: i64) -> EngineResult<Vec<u8>> {
        let attachment = self.known_attachment(attachment_id)?;
        if let Some(bytes) = attachment
            .local_path
            .as_deref()
            .and_then(|path| std::fs::read(path).ok())
        {
            return Ok(bytes);
        }
        let message = self
            .store
            .message(attachment.message_id)?
            .ok_or(EngineError::UnknownMessage(attachment.message_id))?;
        Ok(self
            .source
            .attachment(&message.remote_id, &attachment.remote_id)
            .await?)
    }

    /// The attachment as a file on disk, downloaded on the first call. Each attachment has a
    /// folder of its own, so two files with the same name never overwrite each other.
    pub async fn attachment_file(&self, attachment_id: i64) -> EngineResult<PathBuf> {
        let attachment = self.known_attachment(attachment_id)?;
        if let Some(path) = attachment.local_path.as_deref().map(Path::new)
            && path.is_file()
        {
            return Ok(path.to_owned());
        }
        let bytes = self.attachment_bytes(attachment_id).await?;
        let folder = self
            .attachment_folder()
            .join(attachment.message_id.to_string())
            .join(attachment.id.to_string());
        let path = folder.join(safe_file_name(&attachment.name));
        let written = std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&path, bytes));
        if let Err(error) = written {
            return Err(EngineError::AttachmentFile(error.to_string()));
        }
        self.store
            .set_attachment_path(attachment_id, Some(&path.to_string_lossy()))?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_from_a_mail_cannot_leave_its_folder_or_break_a_file_system() {
        for (given, expected) in [
            ("report.pdf", "report.pdf"),
            ("Rapport d'été 2026.PDF", "Rapport d'été 2026.PDF"),
            ("../../etc/passwd", "_.._etc_passwd"),
            (
                "..\\..\\Windows\\System32\\x.dll",
                "_.._Windows_System32_x.dll",
            ),
            ("/absolute/path.txt", "_absolute_path.txt"),
            ("C:\\Users\\me\\file.txt", "C__Users_me_file.txt"),
            (".bashrc", "bashrc"),
            ("...", "attachment"),
            ("", "attachment"),
            ("   ", "attachment"),
            ("a\u{0}b\nc.txt", "a_b_c.txt"),
            ("what?*<>|\".txt", "what______.txt"),
            ("trailing. ", "trailing"),
            ("CON", "CON_"),
            ("nul.txt", "nul_.txt"),
            ("invoice\u{202e}fdp.exe", "invoice_fdp.exe"),
        ] {
            assert_eq!(safe_file_name(given), expected, "{given:?}");
        }
        let long = format!("{}.pdf", "x".repeat(400));
        let safe = safe_file_name(&long);
        assert_eq!(safe.chars().count(), MAX_NAME + 4);
        assert!(safe.ends_with(".pdf"));
        for name in ["../../etc/passwd", "a/b", "a\\b", "..", "."] {
            let safe = safe_file_name(name);
            assert!(
                !safe.contains('/') && !safe.contains('\\') && safe != ".." && safe != ".",
                "{safe}"
            );
        }
    }

    #[test]
    fn what_the_os_would_run_is_never_opened() {
        for name in [
            "report.pdf",
            "photo.JPG",
            "notes.txt",
            "sheet.xlsx",
            "archive.zip",
            "page.html",
        ] {
            assert!(opens_safely(name), "{name}");
        }
        for name in [
            "setup.exe",
            "Setup.EXE",
            "run.bat",
            "script.ps1",
            "macro.vbs",
            "tool.jar",
            "x.js",
            "Installer.pkg",
            "App.dmg",
            "link.lnk",
            "a.desktop",
            "run.sh",
            "invoice.pdf.exe",
            "trailing.exe.",
            "space.exe ",
            "README",
            "",
            "noext.",
        ] {
            assert!(!opens_safely(name), "{name}");
        }
    }

    #[test]
    fn a_data_url_carries_the_bytes_and_a_plain_type_only() {
        assert_eq!(data_url("image/png", b"abc"), "data:image/png;base64,YWJj");
        assert_eq!(data_url("image/svg+xml", b""), "data:image/svg+xml;base64,");
        assert_eq!(
            data_url("image/png\" onerror=\"x", b"abc"),
            "data:application/octet-stream;base64,YWJj"
        );
        assert_eq!(
            data_url("png", b"abc"),
            "data:application/octet-stream;base64,YWJj"
        );
    }
}
