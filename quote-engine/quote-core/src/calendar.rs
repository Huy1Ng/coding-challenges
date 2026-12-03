//! Substrate, time: dates, spans, and the order date (`OrderDate`), a day on which every schedule has a value, which only `FuelSchedule::check` makes. The pickup and promised dates are `dispatch`'s. No text: the wire format lives in `quote_service::edge::text`.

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

// ---- The order date

/// The day an order was placed (`created_at`), on or after the first fuel board: it picks the fuel prices, the address scheme and whether the distance rule applies, and the walk for room starts on it. Only `FuelSchedule::check` makes one (outside the core's tests), so fuel has prices on it and on every later day, and so does capacity: spec 2.1 promises the first capacity board is no later than the first fuel board.
#[derive(PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct OrderDate(Date);

impl OrderDate {
    /// For `FuelSchedule::check`, and the core's tests, where schedules are built by hand.
    pub(crate) fn new(day: Date) -> OrderDate {
        OrderDate(day)
    }
}

impl From<&OrderDate> for Date {
    fn from(order: &OrderDate) -> Date {
        let OrderDate(day) = order;
        *day
    }
}

impl From<OrderDate> for Date {
    fn from(order: OrderDate) -> Date {
        let OrderDate(day) = order;
        day
    }
}
