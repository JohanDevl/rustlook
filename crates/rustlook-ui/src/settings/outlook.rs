//! The pages of the settings Rustlook shares with Outlook on the web, drawn from the
//! [`catalogue`].

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::setting::{
    NumberFieldOptions, SettingField, SettingGroup, SettingItem, SettingPage, SettingSection,
};
use gpui_kit::component::{Disableable as _, Icon, Selectable as _, Sizable as _, h_flex};
use gpui_kit::{App, Axis, Entity, IntoElement, ParentElement as _, SharedString, Styled as _};
use rustlook_core::source::{Area, Key, Kind, Value};

use super::catalogue::{self, Group, Line, Page};
use super::fields::{self, TextField};
use crate::i18n::{Pair, Text, t};
use crate::state::AppState;

const OPTIONS: &str = "https://outlook.office.com/mail/options/";

pub fn sections(state: &Entity<AppState>, cx: &App) -> Vec<SettingSection> {
    catalogue::SECTIONS
        .iter()
        .map(|section| {
            SettingSection::new(section.title.t())
                .pages(section.pages.iter().map(|it| page(it, state, cx)))
        })
        .collect()
}

/// The areas the settings of a page are kept in.
fn areas(page: &Page) -> Vec<Area> {
    let mut areas: Vec<Area> = page
        .groups
        .iter()
        .flat_map(|group| group.lines)
        .filter_map(|line| match line {
            Line::Setting { key, .. } => Some(key.area()),
            Line::Days { .. } => Some(Area::Calendar),
            Line::Link { .. } => None,
        })
        .collect();
    areas.sort_unstable();
    areas.dedup();
    areas
}

fn open_button(id: SharedString, path: &'static str) -> Button {
    Button::new(id)
        .small()
        .icon(Icon::new(IconName::ExternalLink))
        .on_click(move |_, _, cx| cx.open_url(&format!("{OPTIONS}{path}")))
}

fn page(page: &'static Page, state: &Entity<AppState>, cx: &App) -> SettingPage {
    let areas = areas(page);
    let app = state.read(cx);
    let description = if areas.is_empty() {
        t(Text::SettingsLinksHelp)
    } else if areas.iter().all(|area| app.may_change_settings(*area)) {
        t(Text::SettingsShared)
    } else {
        t(Text::SettingsClosed)
    };
    let mut groups: Vec<SettingGroup> = areas
        .iter()
        .filter(|area| !app.outlook().is_known(**area))
        .map(|area| missing(*area, state, cx))
        .collect();
    groups.extend(
        page.groups
            .iter()
            .filter_map(|it| group(page, it, state, cx)),
    );
    SettingPage::new(page.title.t())
        .icon(Icon::new(page.icon))
        .description(description)
        .resettable(false)
        .title_suffix(move |_, _| {
            open_button(SharedString::from(format!("open-{}", page.path)), page.path)
                .ghost()
                .tooltip(t(Text::SettingsOpenOutlook))
        })
        .groups(groups)
}

/// What stands for the settings of an area that is not known: they are being read, or why
/// they could not be.
fn missing(area: Area, state: &Entity<AppState>, cx: &App) -> SettingGroup {
    let text: SharedString = match state.read(cx).outlook().failure(area) {
        Some(reason) => format!("{}: {reason}", t(Text::SettingsNotRead)).into(),
        None => t(Text::SettingsLoading).into(),
    };
    let failed = state.read(cx).outlook().failure(area).is_some();
    let state = state.clone();
    SettingGroup::new().item(SettingItem::new(
        text,
        SettingField::render(move |_, _, cx| {
            let reading = state.read(cx).outlook().is_reading();
            let state = state.clone();
            h_flex().children(failed.then(|| {
                Button::new(("read-settings", area as usize))
                    .small()
                    .label(t(Text::Retry))
                    .disabled(reading)
                    .on_click(move |_, _, cx| {
                        state.update(cx, |state, cx| state.read_settings(cx));
                    })
            }))
        }),
    ))
}

fn group(
    page: &'static Page,
    group: &'static Group,
    state: &Entity<AppState>,
    cx: &App,
) -> Option<SettingGroup> {
    let names = [Some(page.title), group.title].into_iter().flatten();
    let items: Vec<SettingItem> = group
        .lines
        .iter()
        .filter_map(|line| item(line, state, cx))
        .map(|item| super::also_named(item, names.clone().flat_map(both)))
        .collect();
    if items.is_empty() {
        return None;
    }
    let mut shown = SettingGroup::new().items(items);
    if let Some(title) = group.title {
        shown = shown.title(title.t());
    }
    Some(shown)
}

/// The two languages of a text, to find a setting under its other name too.
fn both(pair: Pair) -> [SharedString; 2] {
    [pair.0.into(), pair.1.into()]
}

/// A line of the page, or `None` when the server has no such setting.
fn item(line: &'static Line, state: &Entity<AppState>, cx: &App) -> Option<SettingItem> {
    match *line {
        Line::Link { title, help, path } => Some(
            SettingItem::new(
                title.t(),
                SettingField::render(move |_, _, _| {
                    open_button(SharedString::from(format!("link-{path}")), path)
                        .label(t(Text::SettingsOpenOutlook))
                }),
            )
            .description(help.t())
            .keywords(both(title)),
        ),
        Line::Days { title } => {
            state.read(cx).outlook().kept(Key::WorksMonday)?;
            let editable = state.read(cx).may_change_settings(Area::Calendar);
            let state = state.clone();
            Some(
                SettingItem::new(
                    title.t(),
                    SettingField::render(move |options, _, cx| {
                        days(&state, options.is_disabled(), cx)
                    }),
                )
                .disabled(!editable)
                .keywords(both(title)),
            )
        }
        Line::Setting {
            key,
            title,
            help,
            web_only,
        } => {
            let app = state.read(cx);
            app.outlook().kept(key)?;
            let mut description: Vec<&str> = help.iter().map(|help| help.t()).collect();
            if web_only {
                description.push(t(Text::SettingsWebOnly));
            }
            let editable = app.may_change_settings(key.area());
            let mut item = field(key, title, state, cx)
                .disabled(!editable)
                .keywords(both(title));
            if !description.is_empty() {
                item = item.description(SharedString::from(description.join(" ")));
            }
            Some(item)
        }
    }
}

/// The setting as text, for the fields that show one.
fn text_of(state: &Entity<AppState>, key: Key, cx: &App) -> String {
    match state.read(cx).outlook().shown(key) {
        Some(Value::Text(text)) => text.clone(),
        Some(Value::List(entries)) => entries.join("\n"),
        Some(Value::Moment(at)) => fields::moment_text(*at),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Choice(word)) => (*word).to_owned(),
        Some(Value::Toggle(on)) => on.to_string(),
        None => String::new(),
    }
}

fn edit(state: &Entity<AppState>, key: Key, value: Value, cx: &mut App) {
    state.update(cx, |state, cx| state.edit_setting(key, value, cx));
}

fn field(key: Key, title: Pair, state: &Entity<AppState>, cx: &App) -> SettingItem {
    let (read, write) = (state.clone(), state.clone());
    match key.kind() {
        Kind::Toggle => SettingItem::new(
            title.t(),
            SettingField::switch(
                move |cx| read.read(cx).outlook().shown(key) == Some(&Value::Toggle(true)),
                move |on, cx| edit(&write, key, Value::Toggle(on), cx),
            ),
        ),
        Kind::Choice(words) => SettingItem::new(
            title.t(),
            SettingField::<SharedString>::dropdown(
                words
                    .iter()
                    .map(|word| ((*word).into(), catalogue::word(key, word).t().into()))
                    .collect(),
                move |cx| text_of(&read, key, cx).into(),
                move |chosen, cx| {
                    if let Some(word) = words.iter().find(|word| **word == chosen.as_ref()) {
                        edit(&write, key, Value::Choice(word), cx);
                    }
                },
            ),
        ),
        Kind::Number { min, max } => match steps(key) {
            Some(steps) => {
                let current = match state.read(cx).outlook().shown(key) {
                    Some(Value::Number(number)) => Some(*number),
                    _ => None,
                };
                SettingItem::new(
                    title.t(),
                    SettingField::<SharedString>::scrollable_dropdown(
                        with(steps, current)
                            .into_iter()
                            .map(|number| {
                                (number.to_string().into(), number_label(key, number).into())
                            })
                            .collect(),
                        move |cx| text_of(&read, key, cx).into(),
                        move |chosen, cx| {
                            if let Ok(number) = chosen.parse() {
                                edit(&write, key, Value::Number(number), cx);
                            }
                        },
                    ),
                )
            }
            None => SettingItem::new(
                title.t(),
                SettingField::number_input(
                    NumberFieldOptions {
                        min: min as f64,
                        max: max as f64,
                        step: 1.,
                    },
                    move |cx| match read.read(cx).outlook().shown(key) {
                        Some(Value::Number(number)) => *number as f64,
                        _ => min as f64,
                    },
                    move |number, cx| {
                        edit(&write, key, Value::Number(number.round() as i64), cx);
                    },
                ),
            ),
        },
        Kind::Text | Kind::List => SettingItem::new(
            title.t(),
            SettingField::render(move |options, window, cx| {
                let write = write.clone();
                fields::area(
                    TextField {
                        id: key.name().into(),
                        title: title.t().into(),
                        value: text_of(&read, key, cx),
                        placeholder: SharedString::default(),
                        problem: SharedString::default(),
                        disabled: options.is_disabled(),
                        accept: Rc::new(move |text, cx| {
                            let value = match key.kind() {
                                Kind::List => Value::List(fields::entries(text)),
                                _ => Value::Text(text.to_owned()),
                            };
                            edit(&write, key, value, cx);
                            Some(text_of(&write, key, cx))
                        }),
                    },
                    window,
                    cx,
                )
            }),
        )
        .layout(Axis::Vertical),
        Kind::Moment => SettingItem::new(
            title.t(),
            SettingField::render(move |options, window, cx| {
                let write = write.clone();
                fields::line(
                    TextField {
                        id: key.name().into(),
                        title: title.t().into(),
                        value: text_of(&read, key, cx),
                        placeholder: "2026-12-24 18:00".into(),
                        problem: t(Text::SettingsBadMoment).into(),
                        disabled: options.is_disabled(),
                        accept: Rc::new(move |text, cx| {
                            edit(&write, key, Value::Moment(fields::moment(text)?), cx);
                            Some(text_of(&write, key, cx))
                        }),
                    },
                    window,
                    cx,
                )
            }),
        ),
    }
}

/// The days of work, as buttons that are pressed or not.
fn days(state: &Entity<AppState>, disabled: bool, cx: &App) -> impl IntoElement + use<> {
    let settings = state.read(cx).outlook();
    h_flex()
        .gap_1()
        .children(catalogue::DAYS.iter().map(|(key, day)| {
            let on = settings.shown(*key) == Some(&Value::Toggle(true));
            let state = state.clone();
            Button::new(key.name())
                .small()
                .outline()
                .label(day.t())
                .selected(on)
                .disabled(disabled)
                .on_click(move |_, _, cx| edit(&state, *key, Value::Toggle(!on), cx))
        }))
}

/// The numbers offered for a setting. `None` for one that is typed.
fn steps(key: Key) -> Option<Vec<i64>> {
    Some(match key {
        Key::UndoSend => vec![0, 5, 10],
        Key::WorkStarts | Key::WorkEnds => (0..48).map(|half_hour| half_hour * 30).collect(),
        Key::DefaultReminder => vec![
            0, 5, 10, 15, 30, 60, 120, 180, 240, 480, 720, 1440, 2880, 10080,
        ],
        Key::DefaultDuration => vec![15, 30, 45, 60, 90, 120],
        _ => return None,
    })
}

/// The choices, with the one the server has even when it is not a usual one.
fn with(mut steps: Vec<i64>, current: Option<i64>) -> Vec<i64> {
    steps.extend(current);
    steps.sort_unstable();
    steps.dedup();
    steps
}

fn number_label(key: Key, number: i64) -> String {
    match key {
        Key::WorkStarts | Key::WorkEnds => format!("{:02}:{:02}", number / 60, number % 60),
        Key::UndoSend if number == 0 => Pair("No", "Aucun").t().to_owned(),
        Key::UndoSend => format!("{number} s"),
        Key::DefaultReminder if number == 0 => Pair("At the start", "Au début").t().to_owned(),
        _ => duration(number),
    }
}

/// A number of minutes in the largest unit that counts them whole.
fn duration(minutes: i64) -> String {
    let (count, one, many) = match minutes {
        weeks if weeks > 0 && weeks % 10080 == 0 => (
            weeks / 10080,
            Pair("week", "semaine"),
            Pair("weeks", "semaines"),
        ),
        days if days > 0 && days % 1440 == 0 => {
            (days / 1440, Pair("day", "jour"), Pair("days", "jours"))
        }
        hours if hours > 0 && hours % 60 == 0 => {
            (hours / 60, Pair("hour", "heure"), Pair("hours", "heures"))
        }
        minutes => (
            minutes,
            Pair("minute", "minute"),
            Pair("minutes", "minutes"),
        ),
    };
    let unit = if count.abs() <= 1 { one } else { many };
    format!("{count} {}", unit.t())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_offered_number_is_one_the_setting_accepts() {
        for key in Key::ALL {
            for number in steps(*key).unwrap_or_default() {
                assert!(
                    key.kind().accepts(&Value::Number(number)),
                    "{key:?} {number}"
                );
            }
        }
        assert_eq!(with(vec![0, 5, 10], Some(7)), [0, 5, 7, 10]);
        assert_eq!(with(vec![0, 5, 10], Some(5)), [0, 5, 10]);
    }

    #[test]
    fn minutes_are_told_in_the_largest_whole_unit() {
        let told: Vec<String> = [1, 45, 60, 90, 120, 1440, 2880, 10080]
            .into_iter()
            .map(duration)
            .collect();
        assert_eq!(
            told,
            [
                "1 minute",
                "45 minutes",
                "1 hour",
                "90 minutes",
                "2 hours",
                "1 day",
                "2 days",
                "1 week"
            ]
        );
    }
}
