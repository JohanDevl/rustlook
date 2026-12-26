//! The part of `rustlook-dev write-check` that tries to change settings: one harmless setting
//! of each area is changed, read again, and put back as it was.
//!
//! Only names are printed, never what the settings of the mailbox are set to.

use anyhow::{Context, bail, ensure};
use rustlook_bridge::Bridge;
use rustlook_bridge::owa::settings::fields;
use rustlook_core::source::{Area, Key, Kind, MailSource, Settings, Value};

/// What is changed in each area: nothing that files, sends or refuses mail.
const TRIALS: [Key; 5] = [
    Key::AttachmentPreviews,
    Key::Density,
    Key::DateHeaders,
    Key::WeekNumbers,
    Key::TrustContacts,
];
/// The same for automatic replies, which stay off: who outside would get one.
const REPLIES_TRIAL: Key = Key::ReplyAudience;

/// The keys to try for the kinds of writes the owner agreed to.
pub fn keys(settings: bool, replies: bool) -> Vec<Key> {
    let settings = TRIALS.into_iter().filter(|_| settings);
    settings.chain(replies.then_some(REPLIES_TRIAL)).collect()
}

/// Tries every key, and says which other fields of the mailbox are not as they were.
pub async fn run(bridge: &dyn Bridge, source: &dyn MailSource, keys: &[Key]) -> anyhow::Result<()> {
    for key in keys {
        let area = key.area();
        let before = fields(bridge, area).await.context("reading the settings")?;
        try_key(source, *key).await?;
        println!(
            "  ok    {}: {} is changed, then put back",
            area.name(),
            key.name()
        );
        let after = fields(bridge, area).await.context("reading the settings")?;
        let names = before
            .keys()
            .chain(after.keys().filter(|name| !before.contains_key(*name)));
        let moved: Vec<&str> = names
            .filter(|name| before.get(*name) != after.get(*name))
            .map(String::as_str)
            .collect();
        if !moved.is_empty() {
            println!("        written differently now: {}", moved.join(", "));
        }
    }
    Ok(())
}

/// Another value the setting may have.
fn another(key: Key, current: &Value) -> Option<Value> {
    match (key.kind(), current) {
        (Kind::Toggle, Value::Toggle(on)) => Some(Value::Toggle(!on)),
        (Kind::Choice(words), Value::Choice(current)) => words
            .iter()
            .find(|word| *word != current)
            .map(|word| Value::Choice(word)),
        _ => None,
    }
}

/// Changes a setting, checks that it alone changed, and puts it back whatever happened.
async fn try_key(source: &dyn MailSource, key: Key) -> anyhow::Result<()> {
    let area = key.area();
    let before = source.settings(area).await?;
    if area == Area::Replies {
        ensure!(
            before.get(&Key::ReplyState) == Some(&Value::Choice("off")),
            "automatic replies are on: turn them off before this check"
        );
    }
    let current = before
        .get(&key)
        .with_context(|| format!("the mailbox has no {}", key.name()))?;
    let changed =
        another(key, current).with_context(|| format!("{} cannot be tried", key.name()))?;

    let mut expected = before.clone();
    expected.insert(key, changed.clone());
    let trial = async {
        source
            .change_settings(area, &Settings::from([(key, changed)]))
            .await
            .with_context(|| format!("changing {}", key.name()))?;
        same(&expected, &source.settings(area).await?)
    }
    .await;
    let restored = async {
        source
            .change_settings(area, &Settings::from([(key, current.clone())]))
            .await?;
        same(&before, &source.settings(area).await?)
    }
    .await;
    if let Err(error) = restored {
        bail!(
            "{} could not be put back ({error:#}): check it in Outlook, in the {} settings",
            key.name(),
            area.name()
        );
    }
    trial
}

fn same(expected: &Settings, found: &Settings) -> anyhow::Result<()> {
    let different: Vec<&str> = Key::ALL
        .iter()
        .filter(|key| expected.get(key) != found.get(key))
        .map(|key| key.name())
        .collect();
    ensure!(
        different.is_empty(),
        "not as expected in the mailbox: {}",
        different.join(", ")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustlook_core::demo::DemoSource;

    fn wait<T>(work: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(work)
    }

    #[test]
    fn each_area_is_tried_once_and_ends_as_it_was() {
        let source = DemoSource::sample(0, 0);
        let before = source.server_settings();
        let tried = keys(true, true);
        let mut areas: Vec<Area> = tried.iter().map(|key| key.area()).collect();
        areas.sort_unstable();
        areas.dedup();
        assert_eq!(areas.len(), Area::ALL.len());
        for key in tried {
            wait(try_key(&source, key)).unwrap();
        }
        assert_eq!(source.server_settings(), before);
        let writes = source
            .calls()
            .iter()
            .filter(|call| call.starts_with("change_settings"))
            .count();
        assert_eq!(writes, 2 * Area::ALL.len());
    }

    #[test]
    fn automatic_replies_that_are_on_are_left_alone() {
        let source = DemoSource::sample(0, 0);
        source.set_settings([(Key::ReplyState, Value::Choice("on"))]);
        assert!(wait(try_key(&source, REPLIES_TRIAL)).is_err());
        let calls = source.calls();
        assert!(!calls.iter().any(|call| call.starts_with("change_settings")));
    }

    #[test]
    fn nothing_is_tried_without_consent() {
        assert!(keys(false, false).is_empty());
        assert_eq!(keys(false, true), [REPLIES_TRIAL]);
        assert!(!keys(true, false).contains(&REPLIES_TRIAL));
    }
}
