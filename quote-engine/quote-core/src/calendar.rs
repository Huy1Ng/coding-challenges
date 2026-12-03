//! Substrate, time: dates and spans. Each refined date lives with its one maker: the order date with `FuelSchedule::check` (`fuel`), the pickup date with the hub that finds room (`hub`), the promised date with `dispatch`. No text: the wire format lives in `quote_service::edge::text`.

use std::fmt;

use time::{Date, Duration};

use super::Days;

// ---- Days: dates are `time::Date`; a span of days is `Days`

/// A date past the end of the calendar (`time::Date` ends at year 9999). Not a rejection: no real order gets there, so the run stops and says so.
#[derive(PartialEq, Eq, Debug)]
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
