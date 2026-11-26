//! Substrate, time: dates and spans, and `Schedule`, the effective periods of a dated fact (spec 2.1). No text: the wire format lives in `edge::text`. What is in force on a day is `rules` and `edition`.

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

/// A value in force from `from` until the next one in its `Schedule`.
#[derive(Debug)]
pub struct Effective<T> {
    pub from: Date,
    pub value: T,
}

/// Values by the day they take effect: the effective periods of a fact (fuel boards, capacity boards, the distance rule, editions). One entry per change, not per day. Never empty, by its type.
#[derive(Debug)]
pub struct Schedule<T>(NonEmpty<Effective<T>>); // `from` strictly increasing

impl<T> Schedule<T> {
    /// Sorts the entries; fails if there are none or two take effect on one day.
    pub fn new(mut entries: Vec<Effective<T>>) -> Option<Self> {
        entries.sort_by_key(|e| e.from);
        let increasing = entries.windows(2).all(|w| matches!(w, [a, b] if a.from < b.from));
        increasing.then(|| NonEmpty::from_vec(entries).map(Schedule)).flatten()
    }

    /// The day every entry takes effect, in order.
    pub fn starts(&self) -> impl Iterator<Item = Date> + '_ {
        self.0.iter().map(|e| e.from)
    }

    /// The value in force on `day`: the latest that took effect on or before it; `None` before the first. Fuel: no board, no price; distance: no rule.
    pub fn in_force(&self, day: Date) -> Option<&T> {
        (day >= self.0.first().from).then(|| self.in_force_or_first(day))
    }

    /// Like `in_force`, but the first entry also covers every earlier day. Capacity: the spec promises a board for every priced day, so there is no gap to check or fall into. Editions: the first one has no start.
    pub fn in_force_or_first(&self, day: Date) -> &T {
        let i = match self.0.binary_search_by_key(&day, |e| e.from) {
            Ok(i) => i,                            // one takes effect that day
            Err(after) => after.saturating_sub(1), // the one before; before the first: the first
        };
        &self.0.get(i).unwrap_or(self.0.first()).value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn a_schedule_gives_the_latest_value_in_force() {
        let on = |from, value| Effective { from, value };
        let t = Schedule::new(vec![on(date!(2025 - 07 - 03), 'b'), on(date!(2025 - 06 - 26), 'a')]).unwrap();
        assert_eq!(t.in_force(date!(2025 - 06 - 25)), None);
        assert_eq!(t.in_force(date!(2025 - 06 - 26)), Some(&'a'));
        assert_eq!(t.in_force(date!(2025 - 07 - 02)), Some(&'a'));
        assert_eq!(t.in_force(date!(2025 - 07 - 03)), Some(&'b'));
        assert!(Schedule::<()>::new(vec![]).is_none());
        assert!(Schedule::new(vec![on(date!(2025 - 07 - 03), 'x'), on(date!(2025 - 07 - 03), 'y')]).is_none());
        assert_eq!(t.in_force_or_first(date!(2025 - 06 - 25)), &'a');
    }
}
