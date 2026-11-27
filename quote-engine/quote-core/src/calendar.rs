//! Substrate, time: dates and spans, and `Schedule`, the effective periods of a dated fact (spec 2.1). No text: the wire format lives in `edge::text`. What is in force on a day is `rules` and `edition`.

use std::collections::BTreeMap;
use std::fmt;

use time::{Date, Duration};

use super::Days;

// ---- Days: dates are `time::Date`; a span of days is `Days`

/// A date past the end of the calendar (`time::Date` ends at year 9999). Not a rejection: no real order gets there, so the run stops and says so.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OutOfCalendarError;

impl fmt::Display for OutOfCalendarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("date past the end of the calendar (year 9999)")
    }
}

impl std::error::Error for OutOfCalendarError {}

impl Days {
    /// `day` plus this span.
    pub fn after(self, day: Date) -> Result<Date, OutOfCalendarError> {
        day.checked_add(Duration::days(i64::from(self.0))).ok_or(OutOfCalendarError)
    }
}

/// The day after `day`.
pub fn next(day: Date) -> Result<Date, OutOfCalendarError> {
    day.next_day().ok_or(OutOfCalendarError)
}

/// The values of a dated fact (fuel boards, capacity boards, routing, editions): one in force from the beginning of time, then one per change, by the day it takes effect. Never empty, sorted, and one change per day, all by its type.
#[derive(Debug)]
pub struct Schedule<T> {
    first: T,
    later: BTreeMap<Date, T>,
}

impl<T> Schedule<T> {
    pub fn new(first: T, later: BTreeMap<Date, T>) -> Self {
        Schedule { first, later }
    }

    /// The value in force on `day`: the latest change on or before it, else `first`.
    pub fn on(&self, day: Date) -> &T {
        self.later.range(..=day).next_back().map_or(&self.first, |(_, value)| value)
    }

    /// The days the value in force can change: the beginning of time, then each change.
    pub fn starts(&self) -> impl Iterator<Item = Date> + '_ {
        std::iter::once(Date::MIN).chain(self.later.keys().copied())
    }

    /// The day of the last change: from it on, the value in force never changes. `Date::MIN` when nothing changes.
    pub fn last_start(&self) -> Date {
        self.later.last_key_value().map_or(Date::MIN, |(&day, _)| day)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn a_schedule_gives_the_latest_value_in_force() {
        let t = Schedule::new('-', BTreeMap::from([(date!(2025 - 07 - 03), 'b'), (date!(2025 - 06 - 26), 'a')]));
        assert_eq!(t.on(date!(2025 - 06 - 25)), &'-');
        assert_eq!(t.on(date!(2025 - 06 - 26)), &'a');
        assert_eq!(t.on(date!(2025 - 07 - 02)), &'a');
        assert_eq!(t.on(date!(2025 - 07 - 03)), &'b');
        assert_eq!(t.last_start(), date!(2025 - 07 - 03));
        assert_eq!(Schedule::new('-', BTreeMap::new()).last_start(), Date::MIN);
    }
}
