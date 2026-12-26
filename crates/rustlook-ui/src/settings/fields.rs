//! Text fields of the settings whose text is not the value itself: a list with one entry
//! per line, a date, keys. What cannot be read as a value is marked and changes nothing.

use std::rc::Rc;

use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Entity, IntoElement, ParentElement as _, SharedString, Styled as _,
    Subscription, Window, div, px,
};

/// Takes what was typed: the text of the value it stands for, or `None` when it stands for
/// none. The value itself is kept by whoever gives this.
pub type Accept = Rc<dyn Fn(&str, &mut App) -> Option<String>>;

/// What a field is made of.
pub struct TextField {
    pub id: SharedString,
    pub title: SharedString,
    /// The text of the value now.
    pub value: String,
    pub placeholder: SharedString,
    /// What to say when the text stands for no value.
    pub problem: SharedString,
    pub disabled: bool,
    pub accept: Accept,
}

struct Typed<S: 'static> {
    input: Entity<S>,
    /// The text of the value the field was last in step with.
    known: String,
    wrong: bool,
    _subscription: Subscription,
}

/// One line.
pub fn line(field: TextField, window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
    let typed = window.use_keyed_state(field.id.clone(), cx, |window, cx| {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(field.placeholder.clone())
                .default_value(field.value.clone())
        });
        let accept = field.accept.clone();
        let subscription = cx.subscribe(
            &input,
            move |typed: &mut Typed<InputState>, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value();
                    typed.take(accept(&text, cx));
                    cx.notify();
                }
            },
        );
        Typed::new(input, field.value.clone(), subscription)
    });
    typed.update(cx, |typed, cx| {
        if typed.catch_up(&field.value) {
            typed.input.update(cx, |input, cx| {
                input.set_value(field.value.clone(), window, cx)
            });
        }
    });
    let (input, wrong) = (typed.read(cx).input.clone(), typed.read(cx).wrong);
    v_flex()
        .gap_1()
        .w(px(220.))
        .child(
            Input::new(&input)
                .aria_label(field.title)
                .small()
                .disabled(field.disabled),
        )
        .when(wrong, |column| column.child(problem(field.problem, cx)))
}

/// A few lines.
pub fn area(field: TextField, window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
    let typed = window.use_keyed_state(field.id.clone(), cx, |window, cx| {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(5)
                .placeholder(field.placeholder.clone())
                .default_value(field.value.clone())
        });
        let accept = field.accept.clone();
        let subscription = cx.subscribe(
            &input,
            move |typed: &mut Typed<TextareaState>, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value();
                    typed.take(accept(&text, cx));
                    cx.notify();
                }
            },
        );
        Typed::new(input, field.value.clone(), subscription)
    });
    typed.update(cx, |typed, cx| {
        if typed.catch_up(&field.value) {
            typed.input.update(cx, |input, cx| {
                input.set_value(field.value.clone(), window, cx)
            });
        }
    });
    let (input, wrong) = (typed.read(cx).input.clone(), typed.read(cx).wrong);
    v_flex()
        .gap_1()
        .w_full()
        .child(
            Textarea::new(&input)
                .aria_label(field.title)
                .small()
                .disabled(field.disabled),
        )
        .when(wrong, |column| column.child(problem(field.problem, cx)))
}

fn problem(text: SharedString, cx: &App) -> impl IntoElement {
    div().text_xs().text_color(cx.theme().danger).child(text)
}

impl<S> Typed<S> {
    fn new(input: Entity<S>, known: String, subscription: Subscription) -> Self {
        Typed {
            input,
            known,
            wrong: false,
            _subscription: subscription,
        }
    }

    fn take(&mut self, accepted: Option<String>) {
        self.wrong = accepted.is_none();
        if let Some(known) = accepted {
            self.known = known;
        }
    }

    /// Whether the value changed elsewhere, so that the text has to follow.
    fn catch_up(&mut self, value: &str) -> bool {
        let behind = self.known != value;
        if behind {
            self.known = value.to_owned();
            self.wrong = false;
        }
        behind
    }
}

/// The entries of a text with one per line.
pub fn entries(text: &str) -> Vec<String> {
    let mut entries: Vec<String> = Vec::new();
    for entry in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if !entries.iter().any(|known| known == entry) {
            entries.push(entry.to_owned());
        }
    }
    entries
}

const MOMENT: &str = "%Y-%m-%d %H:%M";

/// A time in Unix milliseconds as the user reads and types it, in the local time zone.
pub fn moment_text(at: i64) -> String {
    jiff::Timestamp::from_millisecond(at)
        .map(|at| {
            at.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime(MOMENT)
                .to_string()
        })
        .unwrap_or_default()
}

pub fn moment(text: &str) -> Option<i64> {
    let at = jiff::civil::DateTime::strptime(MOMENT, text.trim()).ok()?;
    let at = at.to_zoned_datetime(jiff::tz::TimeZone::system()).ok()?;
    Some(at.timestamp().as_millisecond())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_has_one_entry_per_line() {
        assert_eq!(
            entries(" a@example.com \n\n@example.org\r\na@example.com"),
            ["a@example.com", "@example.org"]
        );
        assert!(entries(" \n").is_empty());
    }

    #[test]
    fn a_moment_reads_back_to_the_minute() {
        let at = moment("2027-01-15 08:30").unwrap();
        assert_eq!(moment_text(at), "2027-01-15 08:30");
        assert_eq!(moment("  2027-01-15 08:30 "), Some(at));
        for wrong in ["", "2027-01-15", "15/01/2027 08:30", "2027-02-30 08:30"] {
            assert_eq!(moment(wrong), None, "{wrong}");
        }
    }
}
