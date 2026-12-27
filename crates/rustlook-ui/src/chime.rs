//! The sound of new mail: one the OS has. The notifications of GPUI are silent.

/// Plays it, without waiting for its end. Nothing happens where the OS has none.
#[cfg(target_os = "macos")]
pub fn play() {
    use objc2_app_kit::NSSound;
    use objc2_foundation::NSString;

    match NSSound::soundNamed(&NSString::from_str("Glass")) {
        Some(sound) => _ = sound.play(),
        None => tracing::debug!("macOS has no such sound"),
    }
}

/// Plays it, without waiting for its end. Nothing happens where the OS has none.
#[cfg(windows)]
pub fn play() {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
    use windows::core::w;

    // The one the user chose for new mail in the sounds of Windows.
    // SAFETY: the name is a constant that ends with a zero, and no module is needed for an
    // alias.
    let played = unsafe { PlaySoundW(w!("MailBeep"), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT) };
    if !played.as_bool() {
        tracing::debug!("Windows has no sound for new mail");
    }
}

/// Plays it, without waiting for its end. Nothing happens where the OS has none.
#[cfg(target_os = "linux")]
pub fn play() {
    use std::process::{Command, Stdio};

    /// From the sound theme of the desktop, else the usual file of freedesktop.
    const PLAYERS: [(&str, &[&str]); 3] = [
        ("canberra-gtk-play", &["--id=message-new-email"]),
        ("pw-play", &[FILE]),
        ("paplay", &[FILE]),
    ];
    const FILE: &str = "/usr/share/sounds/freedesktop/stereo/message-new-instant.oga";

    let played = std::thread::Builder::new().name("chime".into()).spawn(|| {
        let found = PLAYERS.iter().any(|(program, arguments)| {
            Command::new(program)
                .args(*arguments)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        });
        if !found {
            tracing::debug!("nothing here can play the sound of new mail");
        }
    });
    if let Err(error) = played {
        tracing::debug!(%error, "the sound of new mail could not be played");
    }
}
