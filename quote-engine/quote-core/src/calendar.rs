//! Substrate, time: dates, spans, and the day the calendar starts for the whole run (`CalendarStartDate`): from it on every schedule has a value, so a day an order may use is an `OrderDate`, which only `CalendarStartDate::admit` makes. The pickup and promised dates are `dispatch`'s. No text: the wire format lives in `quote_service::edge::text`.

use std::fmt;

use time::{Date, Duration};

use super::Days;
use super::vehicle::FuelSchedule;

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

// ---- The calendar start date

/// The day the calendar starts, for the whole run: the date of the first fuel board (before it, NO_PRICE_BOARD). Every schedule has a value from it on: capacity's first board is in force from the beginning of time (spec 2.1 promises it is posted by then), the address scheme and the distance rule are decided on every day. Only `new` makes one.
#[derive(Debug)]
pub struct CalendarStartDate(Date);

impl CalendarStartDate {
    /// The first fuel board's date.
    pub fn new(fuel: &FuelSchedule) -> CalendarStartDate {
        CalendarStartDate(fuel.start())
    }

    /// `day` as an order date: on or after the start; before it, `NoPriceBoardError`.
    pub fn admit(&self, day: Date) -> Result<OrderDate, NoPriceBoardError> {
        let CalendarStartDate(start) = self;
        if day < *start {
            return Err(NoPriceBoardError);
        }
        Ok(OrderDate(day))
    }
}

/// The day is before the first fuel board: NO_PRICE_BOARD.
#[derive(PartialEq, Eq, Debug)]
pub struct NoPriceBoardError;

/// The day an order was placed (`created_at`), on or after the calendar start date: it picks the fuel prices, the address scheme and whether the distance rule applies, and the walk for room starts on it. Only `CalendarStartDate::admit` makes one, so every schedule has a value on it and on every later day.
#[derive(PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct OrderDate(Date);

impl OrderDate {
    /// An order date with no calendar start date to pass: the core's tests, where schedules are built by hand.
    #[cfg(test)]
    pub(crate) fn any(day: Date) -> OrderDate {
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

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn an_order_before_the_starting_date_is_not_admitted() {
        let start = CalendarStartDate(date!(2025 - 06 - 26));
        assert_eq!(start.admit(date!(2025 - 06 - 25)), Err(NoPriceBoardError));
        assert_eq!(start.admit(date!(2025 - 06 - 26)).map(Date::from), Ok(date!(2025 - 06 - 26)));
    }
}
