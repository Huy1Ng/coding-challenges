//! Substrate, time: dates and spans, and `Schedule`, the effective periods of a dated fact (spec 2.1). The pickup and promised dates are `dispatch`'s, the stage that makes them. No text: the wire format lives in `quote_service::edge::text`. What is in force on a day is `rules`.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::fmt;
use std::ops::Bound::{Excluded, Unbounded};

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
        let Days(n) = self;
        day.checked_add(Duration::days(i64::from(n))).ok_or(OutOfCalendarError)
    }
}

/// The day an order was placed (`created_at`): it picks the fuel board, the routing and the address edition, and TOO_HEAVY reads the room on it. Any date is one, so the field is public, like `Grams`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct OrderDate(pub Date);

impl From<OrderDate> for Date {
    fn from(order: OrderDate) -> Date {
        let OrderDate(day) = order;
        day
    }
}

/// The day after `day`.
pub fn next(day: Date) -> Result<Date, OutOfCalendarError> {
    day.next_day().ok_or(OutOfCalendarError)
}

/// The values of a dated fact (fuel boards, capacity boards, routing): one in force from the beginning of time, then one per change, by the day it takes effect. Never empty, sorted, and one change per day, all by its type. Built by `ScheduleBuilder`, which refuses a second change on a day.
#[derive(Debug)]
pub struct Schedule<T> {
    first: T,
    later: BTreeMap<Date, T>,
}

/// Two changes take effect on one day: neither may replace the other, so the load stops.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DayTwice(pub Date);

/// Takes a schedule's changes, each on its day, in any order, and nothing else. Becomes a `Schedule` by `finish`, which names the value in force before the earliest change.
#[derive(Debug)]
pub struct ScheduleBuilder<T> {
    changes: BTreeMap<Date, T>,
}

impl<T> ScheduleBuilder<T> {
    /// The value that takes effect on `day`. A second one on that day is refused.
    pub fn insert(&mut self, day: Date, value: T) -> Result<(), DayTwice> {
        match self.changes.entry(day) {
            Entry::Occupied(_) => Err(DayTwice(day)),
            Entry::Vacant(e) => {
                e.insert(value);
                Ok(())
            }
        }
    }

    /// `first` is in force before the earliest change: a state of its own, not in the data (legacy addressing, by-lane routing, no fuel board yet, no capacity board yet).
    pub fn finish(self, first: T) -> Schedule<T> {
        Schedule { first, later: self.changes }
    }
}

impl<T> Schedule<T> {
    pub fn builder() -> ScheduleBuilder<T> {
        ScheduleBuilder { changes: BTreeMap::new() }
    }

    /// From changes already one per day (a `BTreeMap` holds one value per key): inside the core, where no file is read.
    pub(crate) fn new(first: T, later: BTreeMap<Date, T>) -> Self {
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

    /// The first change after `day`; `None`: the value in force on `day` never changes again.
    pub fn change_after(&self, day: Date) -> Option<Date> {
        self.later.range((Excluded(day), Unbounded)).next().map(|(&change, _)| change)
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
    fn the_next_change_is_strictly_after_the_day() {
        let s = Schedule::new('a', BTreeMap::from([(date!(2025 - 07 - 01), 'b'), (date!(2025 - 09 - 01), 'c')]));
        assert_eq!(s.change_after(date!(2025 - 06 - 30)), Some(date!(2025 - 07 - 01)));
        assert_eq!(s.change_after(date!(2025 - 07 - 01)), Some(date!(2025 - 09 - 01))); // on a change day: the next one
        assert_eq!(s.change_after(date!(2025 - 09 - 01)), None);
    }

    #[test]
    fn a_second_change_on_a_day_is_refused() {
        let mut fuel = Schedule::builder();
        fuel.insert(date!(2025 - 06 - 26), 'a').unwrap();
        assert_eq!(fuel.insert(date!(2025 - 06 - 26), 'b'), Err(DayTwice(date!(2025 - 06 - 26))));
        assert_eq!(fuel.finish('-').on(date!(2025 - 06 - 26)), &'a'); // the first stays
    }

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
