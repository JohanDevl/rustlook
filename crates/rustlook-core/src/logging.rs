//! Logging for every Rustlook binary: `tracing` on stderr, with credentials scrubbed.
//!
//! Each line passes through [`rustlook_bridge::redact`] before it is written, whatever logged
//! it. The filter is the last line of defence: code must not log tokens in the first place.

use std::io::{self, Write};

use rustlook_bridge::redact::redact_cow;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::MakeWriter;

/// Sets the log filter, with the syntax of `tracing_subscriber::EnvFilter` (e.g. `debug` or
/// `rustlook_bridge=trace,info`).
pub const LOG_VARIABLE: &str = "RUSTLOOK_LOG";

/// Starts logging to stderr at `default_filter` unless `RUSTLOOK_LOG` says otherwise.
/// A second call does nothing.
pub fn init(default_filter: &str) {
    let filter = std::env::var(LOG_VARIABLE)
        .ok()
        .and_then(|value| EnvFilter::try_new(value).ok())
        .unwrap_or_else(|| EnvFilter::new(default_filter));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(RedactingMakeWriter::new(io::stderr))
        .try_init();
}

/// Wraps the writers of a `tracing` formatter so that every line is scrubbed.
#[derive(Debug, Clone)]
pub struct RedactingMakeWriter<M> {
    inner: M,
}

impl<M> RedactingMakeWriter<M> {
    pub fn new(inner: M) -> Self {
        RedactingMakeWriter { inner }
    }
}

impl<'a, M: MakeWriter<'a>> MakeWriter<'a> for RedactingMakeWriter<M> {
    type Writer = RedactingWriter<M::Writer>;

    fn make_writer(&'a self) -> Self::Writer {
        RedactingWriter::new(self.inner.make_writer())
    }
}

/// Scrubs whole lines, so a credential split over two `write` calls is still caught.
#[derive(Debug)]
pub struct RedactingWriter<W: Write> {
    inner: W,
    pending: Vec<u8>,
}

impl<W: Write> RedactingWriter<W> {
    pub fn new(inner: W) -> Self {
        RedactingWriter {
            inner,
            pending: Vec::new(),
        }
    }

    fn write_scrubbed(&mut self, upto: usize) -> io::Result<()> {
        let text = String::from_utf8_lossy(&self.pending[..upto]);
        self.inner.write_all(redact_cow(&text).as_bytes())?;
        self.pending.drain(..upto);
        Ok(())
    }
}

impl<W: Write> Write for RedactingWriter<W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.pending.extend_from_slice(buffer);
        if let Some(last_newline) = self.pending.iter().rposition(|byte| *byte == b'\n') {
            self.write_scrubbed(last_newline + 1)?;
        }
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.write_scrubbed(self.pending.len())?;
        self.inner.flush()
    }
}

impl<W: Write> Drop for RedactingWriter<W> {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    const JWT: &str =
        "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.c2lnbmF0dXJl";

    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl Captured {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    impl Write for Captured {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buffer);
            Ok(buffer.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for Captured {
        type Writer = Captured;

        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    fn logged(emit: impl FnOnce()) -> String {
        let captured = Captured::default();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(RedactingMakeWriter::new(captured.clone()))
            .finish();
        tracing::subscriber::with_default(subscriber, emit);
        captured.text()
    }

    #[test]
    fn log_lines_never_carry_credentials() {
        let output = logged(|| {
            tracing::info!("request sent with Authorization: Bearer abc.def.ghi");
            tracing::warn!(header = %format!("Cookie: OutlookSession={JWT}"), "page answered 401");
            tracing::error!(token = JWT, "refresh failed");
            tracing::info!(
                url = "https://example.invalid/?access_token=SECRETVALUE&x=1",
                "socket"
            );
        });
        for secret in ["abc.def.ghi", "eyJ", "OutlookSession", "SECRETVALUE"] {
            assert!(!output.contains(secret), "{secret} leaked in:\n{output}");
        }
        assert!(output.contains("[REDACTED]"), "{output}");
        assert!(output.contains("page answered 401"), "{output}");
        assert_eq!(output.lines().count(), 4, "{output}");
    }

    #[test]
    fn ordinary_log_lines_are_unchanged() {
        let output = logged(|| tracing::info!(folder = "inbox", count = 50, "synced"));
        assert!(output.contains("synced"), "{output}");
        assert!(output.contains("folder=\"inbox\""), "{output}");
        assert!(output.contains("count=50"), "{output}");
        assert!(!output.contains("[REDACTED]"), "{output}");
    }

    #[test]
    fn a_credential_split_over_two_writes_is_still_scrubbed() {
        let captured = Captured::default();
        {
            let mut writer = RedactingWriter::new(captured.clone());
            writer.write_all(b"Authorization: Bea").unwrap();
            writer.write_all(b"rer abc.def.ghi\nnext ").unwrap();
            writer.write_all(b"line without newline").unwrap();
        }
        assert_eq!(
            captured.text(),
            "Authorization: [REDACTED]\nnext line without newline"
        );
    }
}
