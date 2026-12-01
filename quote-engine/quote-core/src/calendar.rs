//! Substrate, time: dates, spans, and the day orders start (`StartingDate`): from it on every schedule has a value, so a day an order may use is an `OrderDate`, which only `StartingDate::admit` makes. The pickup and promised dates are `booking`'s. No text: the wire format lives in `quote_service::edge::text`.

use std::fmt;

use time::{Date, Duration};

use super::Days;
use super::hub::CapacitySchedule;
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

// ---- The day orders start

/// The first day every schedule has a value for: the date of the first fuel prices (before it, NO_PRICE_BOARD), by which capacity is in force too (spec 2.1). Only `new` makes one, from the two schedules that start on a date of their own.
#[derive(Debug)]
pub struct StartingDate(Date);

/// Capacity starts after the fuel prices: on `0`, the starting date, an order would be priced but have no room anywhere (spec 2.1: the first capacity board is no later than the first fuel board).
#[derive(PartialEq, Eq, Debug)]
pub struct NoCapacityOn(pub Date);

impl StartingDate {
    /// The first fuel prices' date, once capacity is known to be in force by then.
    pub fn new(fuel: &FuelSchedule, capacity: &CapacitySchedule) -> Result<StartingDate, NoCapacityOn> {
        let start = fuel.start();
        if capacity.start() > start {
            return Err(NoCapacityOn(start));
        }
        Ok(StartingDate(start))
    }

    /// `day` as an order date: on or after the start; `None` before it, so NO_PRICE_BOARD.
    pub fn admit(&self, day: Date) -> Option<OrderDate> {
        let StartingDate(start) = self;
        (day >= *start).then_some(OrderDate(day))
    }
}

/// The day an order was placed (`created_at`), on or after the starting date: it picks the fuel prices, the routing and the addressing, and the walk for room starts on it. Only `StartingDate::admit` makes one, so every schedule has a value on it and on every later day.
#[derive(PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct OrderDate(Date);

impl OrderDate {
    /// An order date with no starting date to pass: the core's tests, where schedules are built by hand.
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

/// The day after `day`.
pub fn next(day: Date) -> Result<Date, OutOfCalendarError> {
    day.next_day().ok_or(OutOfCalendarError)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn an_order_before_the_starting_date_is_not_admitted() {
        let start = StartingDate(date!(2025 - 06 - 26));
        assert_eq!(start.admit(date!(2025 - 06 - 25)), None);
        assert_eq!(start.admit(date!(2025 - 06 - 26)).map(Date::from), Some(date!(2025 - 06 - 26)));
    }
}
