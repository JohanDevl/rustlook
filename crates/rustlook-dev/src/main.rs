//! Developer tools for Rustlook. Nothing here ships to users.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, bail};
use clap::{Parser, Subcommand, ValueEnum};
use rustlook_bridge::engine::{self, EngineConfig, EngineKind};
use rustlook_bridge::{LiveBridge, LiveOptions, SessionState};
use rustlook_core::logging;
use rustlook_core::paths::AppPaths;

mod call;
mod discover;
mod engine_check;
mod eval;
mod meeting_trial;
mod read_check;
mod settings_check;
mod settings_trial;
mod shape;
mod write_check;

#[derive(Parser)]
#[command(name = "rustlook-dev", version, about = "Developer tools for Rustlook")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum EngineChoice {
    /// WebView2 on Windows, an installed Chromium browser elsewhere.
    Auto,
    /// An installed Chromium browser, on any OS.
    Chromium,
}

impl From<EngineChoice> for EngineKind {
    fn from(choice: EngineChoice) -> Self {
        match choice {
            EngineChoice::Auto => EngineKind::Auto,
            EngineChoice::Chromium => EngineKind::Chromium,
        }
    }
}

#[derive(Subcommand)]
enum Command {
    /// Prints the folders Rustlook uses on this machine.
    Paths,
    /// Checks the web engine against a local test page. Needs no Microsoft account.
    EngineCheck {
        #[arg(long, value_enum, default_value = "auto")]
        engine: EngineChoice,
        /// The Chromium browser to use instead of searching for one.
        #[arg(long)]
        browser: Option<PathBuf>,
        /// Seconds to keep the window open before stopping.
        #[arg(long, default_value_t = 0)]
        linger: u64,
    },
    /// Opens the sign-in window if there is no session, and waits until Outlook Web is there.
    Signin {
        #[command(flatten)]
        session: SessionArgs,
    },
    /// Signs in if needed, then prints the name and address of the mailbox owner.
    Whoami {
        #[command(flatten)]
        session: SessionArgs,
    },
    /// Opens Outlook Web and logs the shape of its API calls: URLs, actions, header names and
    /// payload structure. Credentials are redacted and values are never written.
    Discover {
        #[command(flatten)]
        session: SessionArgs,
        /// Where the log goes. The default folder is ignored by git.
        #[arg(long, default_value = "discover-output")]
        output: PathBuf,
        /// Stops after this many seconds instead of waiting for Ctrl-C or the window to close.
        #[arg(long)]
        duration: Option<u64>,
        /// Does not reload Outlook Web when the log starts (skips the start-up calls).
        #[arg(long)]
        no_reload: bool,
        /// Starts the log without waiting for a session, to test the tool without an account.
        #[arg(long, hide = true)]
        without_session: bool,
    },
    /// Reads the signed-in mailbox the way the app does and reports what worked, in numbers
    /// only. Changes nothing in the mailbox.
    ReadCheck {
        #[command(flatten)]
        session: SessionArgs,
        /// How many messages of the inbox to read.
        #[arg(long, default_value_t = 25)]
        messages: usize,
        /// Gives up when there is no session, instead of showing the sign-in window.
        #[arg(long)]
        no_sign_in: bool,
    },
    /// Reads the settings of the signed-in mailbox and reports which ones Rustlook
    /// understands: names and types only. Changes nothing in the mailbox.
    SettingsCheck {
        #[command(flatten)]
        session: SessionArgs,
        /// Gives up when there is no session, instead of showing the sign-in window.
        #[arg(long)]
        no_sign_in: bool,
    },
    /// Tries the requests that change a mailbox, on a draft the check creates itself and
    /// addressed to you, and verifies each effect. Each kind of write needs its own flag:
    /// that flag is your consent for it.
    WriteCheck {
        #[command(flatten)]
        session: SessionArgs,
        /// Creates a draft, edits it, and throws it away at the end.
        #[arg(long)]
        drafts: bool,
        /// Marks that draft unread and read, flags and unflags it.
        #[arg(long)]
        marks: bool,
        /// Moves that draft to the archive and back; deletes what the check left behind
        /// (to the deleted items).
        #[arg(long)]
        moves: bool,
        /// Sends that draft, to yourself only.
        #[arg(long)]
        send_to_self: bool,
        /// Adds a small text file the check writes to that draft, twice (the second time
        /// must add nothing); with --send-to-self it goes with the message.
        #[arg(long)]
        attachments: bool,
        /// With --send-to-self: replies to the message that arrived, to its sender and to
        /// all, and forwards it, to yourself only. Sends the reply, throws the others away.
        #[arg(long)]
        replies: bool,
        /// Changes one harmless setting of Outlook in each area, and puts it back.
        #[arg(long)]
        settings: bool,
        /// The same for the automatic replies, which have to be off and stay so.
        #[arg(long)]
        automatic_replies: bool,
        /// Answers invitations another account sent you for this, called "Rustlook write
        /// check" and what to try: accept, tentative, follow, decline, propose, silent,
        /// remove. The answers go to that account, and the calendar changes.
        #[arg(long)]
        meetings: bool,
        /// Only counts what earlier checks left in the mailbox. Changes nothing.
        #[arg(long)]
        leftovers: bool,
        /// With --moves: moves what earlier checks left to the deleted items, and nothing
        /// else.
        #[arg(long)]
        clean: bool,
        /// Gives up when there is no session, instead of showing the sign-in window.
        #[arg(long)]
        no_sign_in: bool,
    },
    /// Writes the page Rustlook's mail view would show for an HTML file: sanitized, with the
    /// policy that allows no script and no network. Open the result in a browser to look.
    RenderPage {
        /// The HTML of a message.
        input: PathBuf,
        /// Where to write the page.
        #[arg(long, short)]
        output: PathBuf,
        /// As in a dark window.
        #[arg(long)]
        dark: bool,
    },
    /// Sends read-only calls to Outlook Web and prints the shape of each answer.
    Call {
        #[command(flatten)]
        session: SessionArgs,
        /// A JSON array of `{"action": "...", "payload": {...}}` or `{"get": "/path"}`.
        #[arg(long)]
        script: PathBuf,
        /// Leaves the browser running for the next run to take over.
        #[arg(long)]
        keep_browser: bool,
    },
    /// Evaluates JavaScript in the signed-in page and prints the shape of the result: key
    /// names and value types, never the values.
    Eval {
        #[command(flatten)]
        session: SessionArgs,
        /// An expression; a promise is awaited. May be given several times.
        #[arg(long = "expr")]
        expressions: Vec<String>,
        /// Files holding one expression each.
        #[arg(long = "file")]
        files: Vec<PathBuf>,
        /// Seconds each expression may take.
        #[arg(long, default_value_t = 60)]
        timeout: u64,
    },
}

/// How to reach the signed-in page.
#[derive(clap::Args)]
struct SessionArgs {
    #[arg(long, value_enum, default_value = "auto")]
    engine: EngineChoice,
    /// The Chromium browser to use instead of searching for one.
    #[arg(long)]
    browser: Option<PathBuf>,
    /// The browser profile to use instead of Rustlook's own.
    #[arg(long)]
    profile: Option<PathBuf>,
    /// Minutes to wait for the user to sign in.
    #[arg(long, default_value_t = 15)]
    sign_in_minutes: u64,
}

impl SessionArgs {
    fn profile_dir(&self) -> anyhow::Result<PathBuf> {
        match &self.profile {
            Some(profile) => Ok(profile.clone()),
            None => Ok(AppPaths::detect()
                .context("the OS gives no home folder")?
                .browser_profile()),
        }
    }

    fn sign_in_timeout(&self) -> Duration {
        Duration::from_secs(self.sign_in_minutes * 60)
    }
}

fn main() -> anyhow::Result<()> {
    logging::init("info");
    let runtime = tokio::runtime::Runtime::new().context("no async runtime")?;
    match Cli::parse().command {
        Command::Paths => paths(),
        Command::EngineCheck {
            engine,
            browser,
            linger,
        } => runtime.block_on(engine_check::run(engine_check::Options {
            kind: engine.into(),
            browser_path: browser,
            linger: Duration::from_secs(linger),
        })),
        Command::Signin { session } => runtime.block_on(signin(session)),
        Command::Whoami { session } => runtime.block_on(whoami(session)),
        Command::Discover {
            session,
            output,
            duration,
            no_reload,
            without_session,
        } => runtime.block_on(discover::run(discover::Options {
            kind: session.engine.into(),
            browser_path: session.browser.clone(),
            profile_dir: session.profile_dir()?,
            output_dir: output,
            duration: duration.map(Duration::from_secs),
            sign_in_timeout: session.sign_in_timeout(),
            reload: !no_reload,
            without_session,
        })),
        Command::ReadCheck {
            session,
            messages,
            no_sign_in,
        } => runtime.block_on(read_check::run(read_check::Options {
            kind: session.engine.into(),
            browser_path: session.browser.clone(),
            profile_dir: session.profile_dir()?,
            sign_in_timeout: session.sign_in_timeout(),
            messages: messages.clamp(1, 200),
            sign_in: !no_sign_in,
        })),
        Command::SettingsCheck {
            session,
            no_sign_in,
        } => runtime.block_on(settings_check::run(settings_check::Options {
            kind: session.engine.into(),
            browser_path: session.browser.clone(),
            profile_dir: session.profile_dir()?,
            sign_in_timeout: session.sign_in_timeout(),
            sign_in: !no_sign_in,
        })),
        Command::WriteCheck {
            session,
            drafts,
            marks,
            moves,
            send_to_self,
            attachments,
            settings,
            replies,
            automatic_replies,
            meetings,
            leftovers,
            clean,
            no_sign_in,
        } => runtime.block_on(write_check::run(write_check::Options {
            kind: session.engine.into(),
            browser_path: session.browser.clone(),
            profile_dir: session.profile_dir()?,
            sign_in_timeout: session.sign_in_timeout(),
            sign_in: !no_sign_in,
            threaded_replies: replies,
            leftovers,
            clean,
            writes: rustlook_core::owa_source::Writes {
                marks,
                moves,
                drafts,
                send: send_to_self,
                attachments,
                settings,
                replies: automatic_replies,
                meetings,
            },
        })),
        Command::RenderPage {
            input,
            output,
            dark,
        } => {
            use rustlook_core::html::{PageOptions, sanitize_rich, web_page};
            let html = std::fs::read_to_string(&input)
                .with_context(|| format!("cannot read {}", input.display()))?;
            let page = web_page(
                &sanitize_rich(&html),
                &PageOptions {
                    dark,
                    font_size: 14.0,
                    picture: &|_| None,
                    marks: &[],
                },
            );
            std::fs::write(&output, &page.html)
                .with_context(|| format!("cannot write {}", output.display()))?;
            println!(
                "{} written; {} picture(s) from the web left out",
                output.display(),
                page.missing_pictures.len()
            );
            Ok(())
        }
        Command::Call {
            session,
            script,
            keep_browser,
        } => runtime.block_on(call::run(call::Options {
            kind: session.engine.into(),
            browser_path: session.browser.clone(),
            profile_dir: session.profile_dir()?,
            script,
            keep_browser,
            sign_in_timeout: session.sign_in_timeout(),
        })),
        Command::Eval {
            session,
            mut expressions,
            files,
            timeout,
        } => {
            for file in files {
                let source = std::fs::read_to_string(&file)
                    .with_context(|| format!("cannot read {}", file.display()))?;
                expressions.push(source);
            }
            if expressions.is_empty() {
                bail!("give at least one --expr or --file");
            }
            runtime.block_on(eval::run(eval::Options {
                kind: session.engine.into(),
                browser_path: session.browser.clone(),
                profile_dir: session.profile_dir()?,
                expressions,
                timeout: Duration::from_secs(timeout),
            }))
        }
    }
}

/// The first real call: who does the mailbox belong to?
async fn whoami(session: SessionArgs) -> anyhow::Result<()> {
    let mut config = EngineConfig::new(session.profile_dir()?);
    config.kind = session.engine.into();
    config.browser_path = session.browser.clone();
    let options = LiveOptions {
        expect_session: true,
        ..LiveOptions::default()
    };
    let bridge = LiveBridge::new(engine::create(config), options);
    let outcome = async {
        if bridge.start().await? != SessionState::SignedIn {
            println!("Sign in to Microsoft 365 in the browser window that just opened.");
            bridge.sign_in(session.sign_in_timeout()).await?;
        }
        let mailbox = rustlook_bridge::owa::whoami(&bridge).await?;
        if mailbox.address.is_empty() {
            println!(
                "{} (Outlook Web did not give the address)",
                mailbox.display_name
            );
        } else {
            println!("{} <{}>", mailbox.display_name, mailbox.address);
        }
        anyhow::Ok(())
    }
    .await;
    bridge.shutdown().await?;
    outcome
}

async fn signin(session: SessionArgs) -> anyhow::Result<()> {
    let mut config = EngineConfig::new(session.profile_dir()?);
    config.kind = session.engine.into();
    config.browser_path = session.browser.clone();
    let bridge = LiveBridge::new(engine::create(config), LiveOptions::default());
    let outcome = async {
        if bridge.start().await? == SessionState::SignedIn {
            println!("Already signed in.");
        } else {
            println!("Sign in to Microsoft 365 in the browser window that just opened.");
            bridge.sign_in(session.sign_in_timeout()).await?;
            println!("Signed in. The session stays in Rustlook's browser profile.");
        }
        anyhow::Ok(())
    }
    .await;
    bridge.shutdown().await?;
    outcome
}

fn paths() -> anyhow::Result<()> {
    let paths = AppPaths::detect().context("the OS gives no home folder")?;
    println!("data:            {}", paths.data_dir().display());
    println!("config:          {}", paths.config_file().display());
    println!("cache:           {}", paths.database().display());
    println!("browser profile: {}", paths.browser_profile().display());
    println!("logs:            {}", paths.log_dir().display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn the_command_line_is_well_formed() {
        Cli::command().debug_assert();
    }
}
