//! `rustlook-dev settings-check`: reads the settings of the real mailbox, and says which ones
//! Rustlook understands.
//!
//! Only reads are made. What the settings are set to is never printed: the names of the
//! fields and the types of their values.

use std::path::PathBuf;
use std::time::Duration;

use rustlook_bridge::bridge::Bridge;
use rustlook_bridge::engine::{self, EngineConfig, EngineKind};
use rustlook_bridge::owa::settings;
use rustlook_bridge::settings::{Area, Key};
use rustlook_bridge::{LiveBridge, LiveOptions, SessionState};

use crate::shape::shape;

pub struct Options {
    pub kind: EngineKind,
    pub browser_path: Option<PathBuf>,
    pub profile_dir: PathBuf,
    pub sign_in_timeout: Duration,
    /// Whether to show the sign-in window when there is no session, or to give up.
    pub sign_in: bool,
}

pub async fn run(options: Options) -> anyhow::Result<()> {
    let mut config = EngineConfig::new(options.profile_dir);
    config.kind = options.kind;
    config.browser_path = options.browser_path;
    let live = LiveOptions {
        expect_session: true,
        ..LiveOptions::default()
    };
    let bridge = LiveBridge::new(engine::create(config), live);
    let outcome = async {
        if bridge.start().await? != SessionState::SignedIn {
            anyhow::ensure!(
                options.sign_in,
                "there is no session: run again without --no-sign-in and sign in"
            );
            println!("Sign in to Microsoft 365 in the browser window that just opened.");
            bridge.sign_in(options.sign_in_timeout).await?;
        }
        anyhow::Ok(checks(&bridge).await)
    }
    .await;
    bridge.shutdown().await?;
    match outcome? {
        0 => {
            println!("settings check passed");
            Ok(())
        }
        failures => anyhow::bail!("{failures} area(s) could not be read"),
    }
}

async fn checks(bridge: &dyn Bridge) -> usize {
    let mut failures = 0;
    for area in Area::ALL {
        let fields = match settings::fields(bridge, area).await {
            Ok(fields) => fields,
            Err(error) => {
                println!("  FAIL  {}: {error}", area.name());
                failures += 1;
                continue;
            }
        };
        let known = settings::settings_of(area, &fields);
        let missing: Vec<&str> = Key::ALL
            .iter()
            .filter(|key| key.area() == area && !known.contains_key(key))
            .map(|key| key.name())
            .collect();
        println!("  ok    {}: {} setting(s) read", area.name(), known.len());
        if !missing.is_empty() {
            println!("        not read: {}", missing.join(", "));
        }
        for (name, value) in fields {
            println!("        {name}: {}", shape(&value));
        }
    }
    failures
}

#[cfg(test)]
mod tests {
    use rustlook_bridge::MockBridge;
    use rustlook_bridge::request::Response;
    use serde_json::json;

    use super::*;

    #[tokio::test]
    async fn an_area_that_cannot_be_read_does_not_stop_the_others() {
        let bridge = MockBridge::new(|request| {
            Ok(Response::ok(match request.headers["Action"].as_str() {
                "GetMailboxJunkEmailConfiguration" => json!({"Options": {}}),
                _ => json!(null),
            }))
        });
        assert_eq!(checks(&bridge).await, Area::ALL.len() - 1);
        assert_eq!(bridge.requests().len(), Area::ALL.len());
        assert!(bridge.requests().iter().all(|request| request.idempotent));
    }
}
