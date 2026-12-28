//! Where each event goes in the columns of the calendar. Nothing here draws.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use rustlook_core::store::Event;

use crate::dates;

pub const MINUTES_PER_DAY: i32 = 24 * 60;
/// The shortest an event is drawn, in minutes: its title has to fit.
const SHORTEST: i32 = 28;
const ONE_DAY: i64 = 86_400_000;

/// An event, or the part of it that is on one day, in the column of that day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    /// Its place in the list of events.
    pub event: usize,
    pub column: usize,
    /// Minutes after midnight, and how many it takes.
    pub top: i32,
    pub height: i32,
    /// Events at the same time share the width of the column.
    pub lane: usize,
    pub lanes: usize,
}

/// An event that lasts whole days, above the hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Banner {
    pub event: usize,
    /// The first and the last column it covers.
    pub first: usize,
    pub last: usize,
    pub row: usize,
}

/// Whether an event goes above the hours: whole days, or hours that would fill them.
pub fn is_banner(event: &Event) -> bool {
    event.all_day || event.end - event.start >= ONE_DAY
}

/// The first and the last day an event is on.
pub fn days_of(event: &Event, zone: &TimeZone) -> Option<(Date, Date)> {
    if event.all_day {
        return dates::whole_days(event.start, event.end, zone);
    }
    let first = dates::local_date(event.start, zone)?;
    // An event that ends at midnight is not on the day that starts then.
    let last = dates::local_date(event.end.saturating_sub(1).max(event.start), zone)?;
    Some((first, last))
}

/// The banners of the days shown, those that start first above the others.
pub fn banners(events: &[&Event], days: &[Date], zone: &TimeZone) -> Vec<Banner> {
    let mut banners: Vec<Banner> = events
        .iter()
        .enumerate()
        .filter(|(_, event)| is_banner(event))
        .filter_map(|(index, event)| {
            let (start, end) = days_of(event, zone)?;
            // The days shown may leave some out, as a work week does.
            let covered = |day: &Date| (start..=end).contains(day);
            Some(Banner {
                event: index,
                first: days.iter().position(covered)?,
                last: days.iter().rposition(covered)?,
                row: 0,
            })
        })
        .collect();
    banners.sort_by_key(|banner| (banner.first, std::cmp::Reverse(banner.last), banner.event));
    // The last column taken in each row so far.
    let mut rows: Vec<usize> = Vec::new();
    for banner in &mut banners {
        banner.row = match rows.iter().position(|taken| *taken < banner.first) {
            Some(row) => row,
            None => {
                rows.push(0);
                rows.len() - 1
            }
        };
        rows[banner.row] = banner.last;
    }
    banners
}

/// The blocks of the days shown, column by column.
pub fn blocks(events: &[&Event], days: &[Date], zone: &TimeZone) -> Vec<Block> {
    let mut all = Vec::new();
    for (column, day) in days.iter().enumerate() {
        let mut blocks: Vec<Block> = events
            .iter()
            .enumerate()
            .filter(|(_, event)| !is_banner(event))
            .filter_map(|(index, event)| {
                let (top, height) = part_of(event, *day, zone)?;
                Some(Block {
                    event: index,
                    column,
                    top,
                    height,
                    lane: 0,
                    lanes: 1,
                })
            })
            .collect();
        blocks.sort_by_key(|block| (block.top, -block.height, block.event));
        share_width(&mut blocks);
        all.extend(blocks);
    }
    all
}

/// Where an event is on `day`, as the clock on the wall says: from which minute, for how many.
fn part_of(event: &Event, day: Date, zone: &TimeZone) -> Option<(i32, i32)> {
    let (first, last) = days_of(event, zone)?;
    if day < first || day > last {
        return None;
    }
    let minute = |millis: i64| {
        let time = dates::local(millis, zone)?.time();
        Some(i32::from(time.hour()) * 60 + i32::from(time.minute()))
    };
    let start = if day == first {
        minute(event.start)?
    } else {
        0
    };
    let end = match (day == last, minute(event.end)?) {
        (true, 0) if event.end > event.start => MINUTES_PER_DAY,
        (true, end) => end,
        (false, _) => MINUTES_PER_DAY,
    };
    let height = (end - start).max(SHORTEST);
    Some((start.min(MINUTES_PER_DAY - height), height))
}

/// Puts the blocks of a day, sorted by start, side by side where they overlap.
fn share_width(blocks: &mut [Block]) {
    let mut from = 0;
    while from < blocks.len() {
        // A group is made of events that overlap one after the other: they share the width.
        let mut bottom = blocks[from].top + blocks[from].height;
        let mut to = from + 1;
        while to < blocks.len() && blocks[to].top < bottom {
            bottom = bottom.max(blocks[to].top + blocks[to].height);
            to += 1;
        }
        // Where the last event of each lane ends.
        let mut lanes: Vec<i32> = Vec::new();
        for block in &mut blocks[from..to] {
            block.lane = match lanes.iter().position(|end| *end <= block.top) {
                Some(lane) => lane,
                None => {
                    lanes.push(0);
                    lanes.len() - 1
                }
            };
            lanes[block.lane] = block.top + block.height;
        }
        for block in &mut blocks[from..to] {
            block.lanes = lanes.len();
        }
        from = to;
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn paris() -> TimeZone {
        TimeZone::get("Europe/Paris").unwrap()
    }

    /// The days from Monday 11 January 2027.
    fn week(days: i64) -> Vec<Date> {
        (0..days)
            .map(|day| dates::add_days(date(2027, 1, 11), day))
            .collect()
    }

    /// An event of January 2027, by the clock of Paris.
    fn event((day, hour, minute): (i8, i8, i8), minutes: i64) -> Event {
        let start = date(2027, 1, day)
            .at(hour, minute, 0, 0)
            .to_zoned_datetime(paris())
            .unwrap()
            .timestamp()
            .as_millisecond();
        Event {
            start,
            end: start + minutes * 60_000,
            ..Event::default()
        }
    }

    fn blocks_of(events: &[Event]) -> Vec<Block> {
        let events: Vec<&Event> = events.iter().collect();
        blocks(&events, &week(5), &paris())
    }

    fn lanes_of(events: &[Event]) -> Vec<(usize, usize)> {
        let mut blocks = blocks_of(events);
        blocks.sort_by_key(|block| block.event);
        blocks.iter().map(|it| (it.lane, it.lanes)).collect()
    }

    #[test]
    fn an_event_is_at_its_hour_in_the_column_of_its_day() {
        let blocks = blocks_of(&[event((13, 14, 30), 90), event((16, 9, 0), 60)]);
        assert_eq!(blocks.len(), 1, "Saturday is not shown");
        let block = blocks[0];
        assert_eq!((block.column, block.top, block.height), (2, 870, 90));
    }

    #[test]
    fn events_at_the_same_time_are_side_by_side_and_the_others_are_wide() {
        let events = [
            event((11, 9, 0), 60),
            event((11, 9, 30), 60),
            event((11, 10, 0), 60),
            event((11, 14, 0), 60),
        ];
        assert_eq!(lanes_of(&events), [(0, 2), (1, 2), (0, 2), (0, 1)]);
        let one_after_the_other = [event((11, 9, 0), 60), event((11, 10, 0), 60)];
        assert_eq!(lanes_of(&one_after_the_other), [(0, 1), (0, 1)]);
    }

    #[test]
    fn a_short_event_keeps_room_for_its_title() {
        let blocks = blocks_of(&[event((11, 9, 0), 5), event((11, 23, 55), 0)]);
        assert!(blocks.iter().all(|block| block.height == SHORTEST));
        assert!(
            blocks[1].top + blocks[1].height <= MINUTES_PER_DAY,
            "nor does it leave the day"
        );
        let next = [event((11, 9, 0), 5), event((11, 9, 10), 30)];
        assert_eq!(
            lanes_of(&next),
            [(0, 2), (1, 2)],
            "neither covers the other"
        );
    }

    #[test]
    fn a_night_event_is_on_both_days_and_midnight_ends_the_first() {
        let night = blocks_of(&[event((12, 22, 0), 4 * 60)]);
        let parts: Vec<(usize, i32, i32)> = night
            .iter()
            .map(|it| (it.column, it.top, it.height))
            .collect();
        assert_eq!(parts, [(1, 1320, 120), (2, 0, 120)]);
        let evening = blocks_of(&[event((12, 22, 0), 2 * 60)]);
        assert_eq!(evening.len(), 1);
        assert_eq!((evening[0].top, evening[0].height), (1320, 120));
    }

    #[test]
    fn whole_days_go_above_the_hours_in_as_few_rows_as_they_can() {
        let whole = |day, days: i64| Event {
            all_day: true,
            ..event((day, 0, 0), days * 24 * 60)
        };
        let events = [
            whole(9, 4),
            whole(12, 1),
            whole(13, 9),
            whole(16, 1),
            event((14, 12, 0), 30 * 60),
        ];
        let events: Vec<&Event> = events.iter().collect();
        let mut banners = banners(&events, &week(5), &paris());
        banners.sort_by_key(|banner| banner.event);
        let places: Vec<(usize, usize, usize, usize)> = banners
            .iter()
            .map(|it| (it.event, it.first, it.last, it.row))
            .collect();
        assert_eq!(
            places,
            [(0, 0, 1, 0), (1, 1, 1, 1), (2, 2, 4, 0), (4, 3, 4, 1)],
            "cut to the days shown, and Saturday is not one"
        );
        assert!(blocks(&events, &week(5), &paris()).is_empty());
    }

    #[test]
    fn a_whole_day_in_utc_is_on_its_day_only() {
        let start = 1_799_712_000_000; // 2027-01-12T00:00:00Z
        let holiday = Event {
            all_day: true,
            start,
            end: start + ONE_DAY,
            ..Event::default()
        };
        for zone in ["Europe/Paris", "America/New_York"] {
            let zone = TimeZone::get(zone).unwrap();
            let banner = banners(&[&holiday], &week(5), &zone)[0];
            assert_eq!((banner.first, banner.last), (1, 1));
        }
    }

    #[test]
    fn the_day_the_clocks_change_keeps_the_hours_of_the_wall() {
        // 28 March 2027: 2:00 becomes 3:00 in Paris.
        let day = date(2027, 3, 28);
        let start = day
            .at(9, 0, 0, 0)
            .to_zoned_datetime(paris())
            .unwrap()
            .timestamp()
            .as_millisecond();
        let event = Event {
            start,
            end: start + 3_600_000,
            ..Event::default()
        };
        let block = blocks(&[&event], &[day], &paris())[0];
        assert_eq!((block.top, block.height), (540, 60));
    }
}
