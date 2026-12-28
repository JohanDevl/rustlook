//! Dates as the message list shows them: grouped by how recent they are, and written short.

use jiff::Timestamp;
use jiff::civil::{Date, DateTime, Time};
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

/// What time it is, and where. Only the tests have another clock than the one of the OS.
#[derive(Debug, Clone, Default)]
pub enum Clock {
    #[default]
    System,
    /// Stopped at a moment, in Unix milliseconds.
    Stopped(i64, TimeZone),
}

impl Clock {
    pub fn now(&self) -> i64 {
        match self {
            Clock::System => Timestamp::now().as_millisecond(),
            Clock::Stopped(now, _) => *now,
        }
    }

    /// Asked each time: a laptop travels.
    pub fn zone(&self) -> TimeZone {
        match self {
            Clock::System => TimeZone::system(),
            Clock::Stopped(_, zone) => zone.clone(),
        }
    }

    pub fn today(&self) -> Date {
        local_date(self.now(), &self.zone()).unwrap_or_default()
    }
}

/// The first moment of a day, in Unix milliseconds.
pub fn midnight(date: Date, zone: &TimeZone) -> i64 {
    date.to_zoned_datetime(zone.clone())
        .map(|zoned| zoned.timestamp().as_millisecond())
        .unwrap_or_default()
}

/// `date`, some days later or earlier.
pub fn add_days(date: Date, days: i64) -> Date {
    date.saturating_add(jiff::Span::new().days(days))
}

/// The local date and time of a Unix millisecond timestamp.
pub fn local(millis: i64, zone: &TimeZone) -> Option<DateTime> {
    let timestamp = Timestamp::from_millisecond(millis).ok()?;
    Some(timestamp.to_zoned_datetime(zone.clone()).datetime())
}

/// The local calendar date of a Unix millisecond timestamp.
pub fn local_date(millis: i64, zone: &TimeZone) -> Option<Date> {
    let timestamp = Timestamp::from_millisecond(millis).ok()?;
    Some(timestamp.to_zoned_datetime(zone.clone()).date())
}

/// Monday of the week `date` is in.
pub fn week_start(date: Date) -> Date {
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

const LONG_MONTHS_EN: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const LONG_MONTHS_FR: [&str; 12] = [
    "janvier",
    "février",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
];

/// The month of a day, in full: `January 2027`, `janvier 2027`.
pub fn month_and_year(date: Date, lang: Lang) -> String {
    let index = (date.month() as usize).saturating_sub(1).min(11);
    let month = match lang {
        Lang::En => LONG_MONTHS_EN[index],
        Lang::Fr => LONG_MONTHS_FR[index],
    };
    format!("{month} {}", date.year())
}

/// The day of the week, short: `Mon`, `lun.`.
pub fn weekday(date: Date, lang: Lang) -> &'static str {
    let index = date.weekday().to_monday_zero_offset() as usize;
    match lang {
        Lang::En => DAYS_EN[index],
        Lang::Fr => DAYS_FR[index],
    }
}

/// The days from `first` to `last`: `Jan 11 – 15, 2027`, `11 – 15 janv. 2027`.
pub fn period(first: Date, last: Date, lang: Lang) -> String {
    if first == last {
        return day(first, lang);
    }
    let (from, to) = (first.day(), last.day());
    let (starts, ends) = (month(first, lang), month(last, lang));
    let year = last.year();
    let same_year = first.year() == year;
    let same_month = same_year && first.month() == last.month();
    match lang {
        Lang::En if same_month => format!("{starts} {from} – {to}, {year}"),
        Lang::Fr if same_month => format!("{from} – {to} {ends} {year}"),
        Lang::En if same_year => format!("{starts} {from} – {ends} {to}, {year}"),
        Lang::Fr if same_year => format!("{from} {starts} – {to} {ends} {year}"),
        Lang::En => format!("{starts} {from}, {} – {ends} {to}, {year}", first.year()),
        Lang::Fr => format!("{from} {starts} {} – {to} {ends} {year}", first.year()),
    }
}

/// An hour of the day, as short as it gets: `2 PM`, `14:00`.
pub fn hour(hour: i8, lang: Lang) -> String {
    match lang {
        Lang::Fr => format!("{hour:02}:00"),
        Lang::En => match hour {
            0 => "12 AM".into(),
            1..=11 => format!("{hour} AM"),
            12 => "12 PM".into(),
            _ => format!("{} PM", hour - 12),
        },
    }
}

/// The hours of an event: `2:00 PM – 3:00 PM`.
pub fn hours(start: i64, end: i64, zone: &TimeZone, lang: Lang) -> String {
    match (local(start, zone), local(end, zone)) {
        (Some(from), Some(to)) => {
            format!("{} – {}", time(from.time(), lang), time(to.time(), lang))
        }
        _ => String::new(),
    }
}

/// When something to come starts: `2:00 PM` today, `Tue 2:00 PM` another day.
pub fn upcoming(start: i64, now: i64, zone: &TimeZone, lang: Lang) -> String {
    let Some(at) = local(start, zone) else {
        return String::new();
    };
    let time = time(at.time(), lang);
    if local_date(now, zone) == Some(at.date()) {
        time
    } else {
        format!("{} {time}", weekday(at.date(), lang))
    }
}

/// The first and the last day of something that lasts whole days. The server gives them from
/// midnight to midnight: in UTC, where the user is, or where its organizer is.
pub fn whole_days(start: i64, end: i64, zone: &TimeZone) -> Option<(Date, Date)> {
    const HALF_A_DAY: i64 = 43_200_000;
    let day_of = |millis: i64| {
        let here = local(millis, zone)?;
        if millis % (2 * HALF_A_DAY) != 0 && here.time() == Time::midnight() {
            Some(here.date())
        } else {
            // A midnight anywhere is less than half a day away from the one of UTC.
            local_date(millis + HALF_A_DAY, &TimeZone::UTC)
        }
    };
    let (first, after) = (day_of(start)?, day_of(end)?);
    Some((first, after.yesterday().unwrap_or(after).max(first)))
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
    if all_day {
        return match whole_days(start, end, zone) {
            Some((first, last)) if first == last => day(first, lang),
            Some((first, last)) => format!("{} – {}", day(first, lang), day(last, lang)),
            None => String::new(),
        };
    }
    let (Some(from), Some(to)) = (local(start, zone), local(end, zone)) else {
        return String::new();
    };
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
    fn whole_days_counted_somewhere_else_are_still_the_same_days() {
        let paris = TimeZone::get("Europe/Paris").unwrap();
        let days = |start, end| whole_days(start, end, &paris).unwrap();
        let expected = (date(2026, 12, 17), date(2026, 12, 18));
        // From Tokyo, from New York, from Paris.
        for (day, hour) in [(16, 15), (17, 5), (16, 23)] {
            assert_eq!(
                days(at(2026, 12, day, hour, 0), at(2026, 12, day + 2, hour, 0)),
                expected
            );
        }
        let point = at(2026, 12, 17, 0, 0);
        assert_eq!(days(point, point), (date(2026, 12, 17), date(2026, 12, 17)));
    }

    #[test]
    fn a_period_says_its_month_and_its_year_once() {
        let (monday, friday) = (date(2027, 1, 11), date(2027, 1, 15));
        assert_eq!(period(monday, friday, Lang::En), "Jan 11 – 15, 2027");
        assert_eq!(period(monday, friday, Lang::Fr), "11 – 15 janv. 2027");
        let (before, after) = (date(2026, 12, 28), date(2027, 1, 3));
        assert_eq!(
            period(before, after, Lang::En),
            "Dec 28, 2026 – Jan 3, 2027"
        );
        assert_eq!(
            period(date(2027, 1, 25), date(2027, 2, 1), Lang::Fr),
            "25 janv. – 1 févr. 2027"
        );
        assert_eq!(period(monday, monday, Lang::En), "Mon, Jan 11, 2027");
        assert_eq!(month_and_year(monday, Lang::Fr), "janvier 2027");
    }

    #[test]
    fn what_comes_next_says_its_day_unless_it_is_today() {
        let zone = TimeZone::UTC;
        let next = |start, lang| upcoming(start, now(), &zone, lang);
        assert_eq!(next(at(2026, 12, 16, 16, 30), Lang::En), "4:30 PM");
        assert_eq!(next(at(2026, 12, 17, 9, 0), Lang::Fr), "jeu. 09:00");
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
