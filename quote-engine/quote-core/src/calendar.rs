//! Substrate, time: dates and spans, and `Timeline`, the effective periods of a dated fact (spec 2.1). No text: the wire format lives in `edge::text`. What is in force on a day is `rules` and `edition`.

use std::fmt;

use nonempty::NonEmpty;
use time::{Date, Duration};

use super::Days;

// ---- Days: dates are `time::Date`; a span of days is `Days`

/// A date past the end of the calendar (`time::Date` ends at year 9999). Not a rejection: no real order gets there, so the run stops and says so.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OutOfCalendar;

impl fmt::Display for OutOfCalendar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("date past the end of the calendar (year 9999)")
    }
}

impl std::error::Error for OutOfCalendar {}

impl Days {
    /// `day` plus this span.
    pub fn after(self, day: Date) -> Result<Date, OutOfCalendar> {
        day.checked_add(Duration::days(i64::from(self.0))).ok_or(OutOfCalendar)
    }
}

/// The day after `day`.
pub fn next(day: Date) -> Result<Date, OutOfCalendar> {
    day.next_day().ok_or(OutOfCalendar)
}

/// Boards keyed by start day: the effective periods of a fact. A board applies from its day until the next board. Never empty, by its type.
#[derive(Debug)]
pub struct Timeline<T>(NonEmpty<(Date, T)>); // days strictly increasing

impl<T> Timeline<T> {
    /// Sorts the boards; fails if there are none or two share a day.
    pub fn new(mut boards: Vec<(Date, T)>) -> Option<Self> {
        boards.sort_by_key(|(d, _)| *d);
        let increasing = boards.windows(2).all(|w| matches!(w, [(a, _), (b, _)] if a < b));
        increasing.then(|| NonEmpty::from_vec(boards).map(Timeline)).flatten()
    }

    /// The start day of every board, in order.
    pub fn days(&self) -> impl Iterator<Item = Date> + '_ {
        self.0.iter().map(|(d, _)| *d)
    }

    /// The latest board on or before `day`; `None` before the first. Fuel: no board, no price; roads: no board, no distance rule.
    pub fn at(&self, day: Date) -> Option<&T> {
        (day >= self.0.first().0).then(|| self.at_or_first(day))
    }

    /// Like `at`, but the first board also covers every earlier day. Capacity: the spec promises a board for every priced day, so there is no gap to check or fall into. Editions: the first one has no start.
    pub fn at_or_first(&self, day: Date) -> &T {
        let i = match self.0.binary_search_by_key(&day, |(d, _)| *d) {
            Ok(i) => i,                            // a board starts that day
            Err(after) => after.saturating_sub(1), // the one before; before the first: the first
        };
        &self.0.get(i).unwrap_or(self.0.first()).1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn timeline_takes_latest_board_on_or_before() {
        let t = Timeline::new(vec![(date!(2025 - 07 - 03), 'b'), (date!(2025 - 06 - 26), 'a')]).unwrap();
        assert_eq!(t.at(date!(2025 - 06 - 25)), None);
        assert_eq!(t.at(date!(2025 - 06 - 26)), Some(&'a'));
        assert_eq!(t.at(date!(2025 - 07 - 02)), Some(&'a'));
        assert_eq!(t.at(date!(2025 - 07 - 03)), Some(&'b'));
        assert!(Timeline::<()>::new(vec![]).is_none());
        assert!(Timeline::new(vec![(date!(2025 - 07 - 03), 1), (date!(2025 - 07 - 03), 2)]).is_none());
        assert_eq!(t.at_or_first(date!(2025 - 06 - 25)), &'a');
    }
}
