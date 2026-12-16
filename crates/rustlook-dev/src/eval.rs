//! `rustlook-dev eval`: runs a JavaScript expression in the signed-in page and prints the
//! *shape* of its result: key names and value types, never the values.
//!
//! It exists to map how Outlook Web works (which globals exist, which calls answer) without
//! mail content, names or credentials ever leaving the page.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, bail};
use rustlook_bridge::engine::{self, EngineConfig, EngineKind};
use rustlook_bridge::{LiveBridge, LiveOptions, SessionState};

use crate::shape::shape;

pub struct Options {
    pub kind: EngineKind,
    pub browser_path: Option<PathBuf>,
    pub profile_dir: PathBuf,
    /// Expressions, evaluated in order. A promise is awaited.
    pub expressions: Vec<String>,
    pub timeout: Duration,
}

pub async fn run(options: Options) -> anyhow::Result<()> {
    let mut config = EngineConfig::new(&options.profile_dir);
    config.kind = options.kind;
    config.browser_path = options.browser_path.clone();
    let live = LiveOptions {
        expect_session: true,
        ..LiveOptions::default()
    };
    let bridge = LiveBridge::new(engine::create(config), live);
    let outcome = evaluate(&bridge, &options).await;
    let stopped = bridge.shutdown().await;
    outcome?;
    stopped.context("the engine did not stop")?;
    Ok(())
}

async fn evaluate(bridge: &LiveBridge, options: &Options) -> anyhow::Result<()> {
    let state = bridge.start().await?;
    if state != SessionState::SignedIn {
        bail!("no session ({state:?}): run `rustlook-dev signin` first");
    }
    let (page, _events) = bridge.open_events().await?;
    for expression in &options.expressions {
        let value = page
            .channel()
            .evaluate_within(expression, options.timeout)
            .await;
        match value {
            Ok(value) => println!("{}", serde_json::to_string_pretty(&shape(&value))?),
            // Error texts are scrubbed of credentials by the bridge.
            Err(error) => println!("error: {error}"),
        }
    }
    Ok(())
}
