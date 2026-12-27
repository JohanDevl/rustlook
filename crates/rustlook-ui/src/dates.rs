//! Dates as the message list shows them: grouped by how recent they are, and written short.

use jiff::Timestamp;
use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;

use crate::i18n::{Lang, Text};

/// The group a message falls in, newest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DateGroup {
    Today,
    Yesterday,
    ThisWeek,
    LastWeek,
    ThisMonth,
    Older,
    NoDate,
}

impl DateGroup {
    pub fn title(self) -> Text {
        match self {
            DateGroup::Today => Text::Today,
            DateGroup::Yesterday => Text::Yesterday,
            DateGroup::ThisWeek => Text::ThisWeek,
            DateGroup::LastWeek => Text::LastWeek,
            DateGroup::ThisMonth => Text::ThisMonth,
            DateGroup::Older => Text::Older,
            DateGroup::NoDate => Text::NoDate,
        }
    }
}

/// The local calendar date of a Unix millisecond timestamp.
fn local_date(millis: i64, zone: &TimeZone) -> Option<Date> {
    let timestamp = Timestamp::from_millisecond(millis).ok()?;
    Some(timestamp.to_zoned_datetime(zone.clone()).date())
}

/// Monday of the week `date` is in.
fn week_start(date: Date) -> Date {
    let days_from_monday = date.weekday().to_monday_zero_offset();
    date.checked_sub(jiff::Span::new().days(i64::from(days_from_monday)))
        .unwrap_or(date)
}

/// Which group a message received at `received` belongs to, seen from `now`.
pub fn group(received: Option<i64>, now: i64, zone: &TimeZone) -> DateGroup {
    let (Some(received), Some(today)) = (
        received.and_then(|millis| local_date(millis, zone)),
        local_date(now, zone),
    ) else {
        return DateGroup::NoDate;
    };
    let days = |from: Date| (today - from).get_days();
    let this_week = week_start(today);
    if received >= today {
        DateGroup::Today
    } else if days(received) == 1 {
        DateGroup::Yesterday
    } else if received >= this_week {
        DateGroup::ThisWeek
    } else if days(received) <= days(this_week) + 7 {
        DateGroup::LastWeek
    } else if received.year() == today.year() && received.month() == today.month() {
        DateGroup::ThisMonth
    } else {
        DateGroup::Older
    }
}

const MONTHS_EN: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const MONTHS_FR: [&str; 12] = [
    "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.",
    "déc.",
];
const DAYS_EN: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const DAYS_FR: [&str; 7] = ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."];

fn month(date: Date, lang: Lang) -> &'static str {
    let index = (date.month() as usize).saturating_sub(1).min(11);
    match lang {
        Lang::En => MONTHS_EN[index],
        Lang::Fr => MONTHS_FR[index],
    }
}

fn time(time: Time, lang: Lang) -> String {
    match lang {
        Lang::Fr => format!("{:02}:{:02}", time.hour(), time.minute()),
        Lang::En => {
            let (hour, suffix) = match time.hour() {
                0 => (12, "AM"),
                hour @ 1..=11 => (hour, "AM"),
                12 => (12, "PM"),
                hour => (hour - 12, "PM"),
            };
            format!("{hour}:{:02} {suffix}", time.minute())
        }
    }
}

/// A day in full: `Thu, Dec 17, 2026`, `jeu. 17 déc. 2026`.
fn day(date: Date, lang: Lang) -> String {
    let index = date.weekday().to_monday_zero_offset() as usize;
    let (month, day, year) = (month(date, lang), date.day(), date.year());
    match lang {
        Lang::En => format!("{}, {month} {day}, {year}", DAYS_EN[index]),
        Lang::Fr => format!("{} {day} {month} {year}", DAYS_FR[index]),
    }
}

/// When a meeting takes place: `Thu, Dec 17, 2026, 2:00 PM – 3:00 PM`. A meeting that lasts
/// whole days has no times, and its last day is the one before it ends.
pub fn span(start: i64, end: i64, all_day: bool, zone: &TimeZone, lang: Lang) -> String {
    // The server gives whole days from midnight to midnight, in UTC or where the user is.
    let utc_days = [start, end].iter().all(|at| at % 86_400_000 == 0);
    let zone = if all_day && utc_days {
        &TimeZone::UTC
    } else {
        zone
    };
    let local = |millis| {
        let timestamp = Timestamp::from_millisecond(millis).ok()?;
        Some(timestamp.to_zoned_datetime(zone.clone()).datetime())
    };
    let (Some(from), Some(to)) = (local(start), local(end)) else {
        return String::new();
    };
    if all_day {
        let last = to.date().yesterday().unwrap_or(to.date());
        return if last <= from.date() {
            day(from.date(), lang)
        } else {
            format!("{} – {}", day(from.date(), lang), day(last, lang))
        };
    }
    let begins = format!("{}, {}", day(from.date(), lang), time(from.time(), lang));
    if from.date() == to.date() {
        format!("{begins} – {}", time(to.time(), lang))
    } else {
        format!(
            "{begins} – {}, {}",
            day(to.date(), lang),
            time(to.time(), lang)
        )
    }
}

/// The date in the list: the time today, the weekday this week, then the day and month, and
/// the year too once it is not this year.
pub fn short(received: Option<i64>, now: i64, zone: &TimeZone, lang: Lang) -> String {
    let Some(received) = received else {
        return String::new();
    };
    let (Ok(timestamp), Some(today)) =
        (Timestamp::from_millisecond(received), local_date(now, zone))
    else {
        return String::new();
    };
    let local = timestamp.to_zoned_datetime(zone.clone());
    let date = local.date();
    if date == today {
        return time(local.time(), lang);
    }
    if date < today && date >= week_start(today) {
        let index = date.weekday().to_monday_zero_offset() as usize;
        return match lang {
            Lang::En => DAYS_EN[index].to_owned(),
            Lang::Fr => DAYS_FR[index].to_owned(),
        };
    }
    let year = if date.year() == today.year() {
        String::new()
    } else {
        format!(" {}", date.year())
    };
    match lang {
        Lang::En => format!("{} {}{year}", month(date, lang), date.day()),
        Lang::Fr => format!("{} {}{year}", date.day(), month(date, lang)),
    }
}

/// The full date and time, for the header of an opened message.
pub fn long(received: Option<i64>, zone: &TimeZone, lang: Lang) -> String {
    let Some(Ok(timestamp)) = received.map(Timestamp::from_millisecond) else {
        return String::new();
    };
    let local = timestamp.to_zoned_datetime(zone.clone());
    let date = local.date();
    match lang {
        Lang::En => format!(
            "{} {}, {} {:02}:{:02}",
            month(date, lang),
            date.day(),
            date.year(),
            local.hour(),
            local.minute()
        ),
        Lang::Fr => format!(
            "{} {} {} {:02}:{:02}",
            date.day(),
            month(date, lang),
            date.year(),
            local.hour(),
            local.minute()
        ),
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn at(year: i16, month: i8, day: i8, hour: i8, minute: i8) -> i64 {
        date(year, month, day)
            .at(hour, minute, 0, 0)
            .to_zoned_datetime(TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_millisecond()
    }

    /// Wednesday 16 December 2026, 15:00 UTC.
    fn now() -> i64 {
        at(2026, 12, 16, 15, 0)
    }

    fn group_of(year: i16, month: i8, day: i8) -> DateGroup {
        group(Some(at(year, month, day, 9, 30)), now(), &TimeZone::UTC)
    }

    #[test]
    fn messages_fall_into_groups_by_age() {
        assert_eq!(group_of(2026, 12, 16), DateGroup::Today);
        assert_eq!(group_of(2026, 12, 15), DateGroup::Yesterday);
        assert_eq!(
            group_of(2026, 12, 14),
            DateGroup::ThisWeek,
            "Monday of this week"
        );
        assert_eq!(group_of(2026, 12, 13), DateGroup::LastWeek, "Sunday before");
        assert_eq!(
            group_of(2026, 12, 7),
            DateGroup::LastWeek,
            "Monday of last week"
        );
        assert_eq!(group_of(2026, 12, 6), DateGroup::ThisMonth);
        assert_eq!(group_of(2026, 12, 1), DateGroup::ThisMonth);
        assert_eq!(group_of(2026, 11, 30), DateGroup::Older);
        assert_eq!(group_of(2025, 12, 16), DateGroup::Older);
        assert_eq!(group(None, now(), &TimeZone::UTC), DateGroup::NoDate);
    }

    #[test]
    fn a_date_in_the_future_counts_as_today() {
        assert_eq!(group_of(2026, 12, 17), DateGroup::Today);
    }

    #[test]
    fn on_a_monday_yesterday_is_last_week_but_still_yesterday() {
        let monday = at(2026, 12, 14, 10, 0);
        let sunday = at(2026, 12, 13, 10, 0);
        assert_eq!(
            group(Some(sunday), monday, &TimeZone::UTC),
            DateGroup::Yesterday
        );
    }

    #[test]
    fn the_time_zone_decides_what_today_is() {
        // 23:30 UTC on the 15th is already the 16th in Paris.
        let late = at(2026, 12, 15, 23, 30);
        let paris = TimeZone::get("Europe/Paris").unwrap();
        assert_eq!(
            group(Some(late), now(), &TimeZone::UTC),
            DateGroup::Yesterday
        );
        assert_eq!(group(Some(late), now(), &paris), DateGroup::Today);
    }

    #[test]
    fn short_dates_get_longer_with_age() {
        let zone = TimeZone::UTC;
        let short_en = |millis| short(Some(millis), now(), &zone, Lang::En);
        let short_fr = |millis| short(Some(millis), now(), &zone, Lang::Fr);
        assert_eq!(short_fr(at(2026, 12, 16, 9, 5)), "09:05");
        assert_eq!(short_en(at(2026, 12, 16, 9, 5)), "9:05 AM");
        assert_eq!(short_en(at(2026, 12, 16, 0, 30)), "12:30 AM");
        assert_eq!(short_en(at(2026, 12, 16, 13, 0)), "1:00 PM");
        assert_eq!(short_fr(at(2026, 12, 14, 9, 5)), "lun.");
        assert_eq!(short_en(at(2026, 12, 15, 9, 5)), "Tue");
        assert_eq!(short_fr(at(2026, 12, 6, 9, 5)), "6 déc.");
        assert_eq!(short_en(at(2026, 12, 6, 9, 5)), "Dec 6");
        assert_eq!(short_fr(at(2025, 3, 1, 9, 5)), "1 mars 2025");
        assert_eq!(short_en(at(2025, 3, 1, 9, 5)), "Mar 1 2025");
        assert_eq!(short(None, now(), &zone, Lang::En), "");
    }

    #[test]
    fn a_meeting_says_when_it_starts_and_ends() {
        let paris = TimeZone::get("Europe/Paris").unwrap();
        let (start, end) = (at(2026, 12, 17, 13, 0), at(2026, 12, 17, 14, 30));
        assert_eq!(
            span(start, end, false, &paris, Lang::Fr),
            "jeu. 17 déc. 2026, 14:00 – 15:30"
        );
        assert_eq!(
            span(start, end, false, &TimeZone::UTC, Lang::En),
            "Thu, Dec 17, 2026, 1:00 PM – 2:30 PM"
        );
        assert_eq!(
            span(start, at(2026, 12, 18, 9, 0), false, &paris, Lang::Fr),
            "jeu. 17 déc. 2026, 14:00 – ven. 18 déc. 2026, 10:00"
        );
    }

    #[test]
    fn whole_days_are_the_same_days_wherever_midnight_was_counted() {
        let new_york = TimeZone::get("America/New_York").unwrap();
        let utc = (at(2026, 12, 17, 0, 0), at(2026, 12, 18, 0, 0));
        let local = (at(2026, 12, 17, 5, 0), at(2026, 12, 18, 5, 0));
        for (start, end) in [utc, local] {
            assert_eq!(
                span(start, end, true, &new_york, Lang::En),
                "Thu, Dec 17, 2026"
            );
        }
        assert_eq!(
            span(utc.0, at(2026, 12, 19, 0, 0), true, &new_york, Lang::Fr),
            "jeu. 17 déc. 2026 – ven. 18 déc. 2026"
        );
    }

    #[test]
    fn long_dates_say_everything() {
        let zone = TimeZone::UTC;
        assert_eq!(
            long(Some(at(2026, 12, 6, 9, 5)), &zone, Lang::Fr),
            "6 déc. 2026 09:05"
        );
        assert_eq!(
            long(Some(at(2026, 12, 6, 9, 5)), &zone, Lang::En),
            "Dec 6, 2026 09:05"
        );
        assert_eq!(long(None, &zone, Lang::En), "");
    }
}
