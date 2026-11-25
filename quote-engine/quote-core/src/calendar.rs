//! Time: dates and spans, dated boards, and what applies on an order date (spec 2.4, 2.5). No text: the wire format lives in `edge::text`.

use std::fmt;
use std::num::NonZeroU32;

use time::{Date, Duration};

use super::{Days, Dong, Km, Rejection, Vehicle};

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

/// Boards keyed by start day. A board applies from its day until the next board.
#[derive(Debug)]
pub struct Timeline<T> {
    boards: Vec<(Date, T)>, // non-empty, days strictly increasing
}

impl<T> Timeline<T> {
    /// Sorts the boards; fails if there are none or two share a day.
    pub fn new(mut boards: Vec<(Date, T)>) -> Option<Self> {
        boards.sort_by_key(|(d, _)| *d);
        let increasing = boards.windows(2).all(|w| matches!(w, [(a, _), (b, _)] if a < b));
        (!boards.is_empty() && increasing).then_some(Timeline { boards })
    }

    pub fn first_day(&self) -> Option<Date> {
        self.boards.first().map(|(d, _)| *d)
    }

    /// The start day of every board, in order.
    pub fn days(&self) -> impl Iterator<Item = Date> + '_ {
        self.boards.iter().map(|(d, _)| *d)
    }

    /// The latest board on or before `day`. The one lookup behind fuel and capacity.
    pub fn at(&self, day: Date) -> Option<&T> {
        let after = self.boards.partition_point(|(d, _)| *d <= day);
        after.checked_sub(1).and_then(|i| self.boards.get(i)).map(|(_, t)| t)
    }
}

// ---- Rule changes

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fuel {
    Petrol,
    Diesel,
}

/// One fuel price board.
#[derive(Clone, Copy, Debug)]
pub struct FuelBoard {
    pub petrol: Dong,
    pub diesel: Dong,
}

impl FuelBoard {
    pub fn price(&self, f: Fuel) -> Dong {
        match f {
            Fuel::Petrol => self.petrol,
            Fuel::Diesel => self.diesel,
        }
    }
}

/// The settings of the distance rule.
#[derive(Clone, Copy, Debug)]
pub struct RoadRules {
    motorbike_max: Km,
    extra_day: NonZeroU32, // km; it divides
}

impl RoadRules {
    pub fn new(motorbike_max: Km, extra_day: Km) -> Option<Self> {
        Some(RoadRules { motorbike_max, extra_day: NonZeroU32::new(extra_day.0)? })
    }

    /// A motorbike up to `motorbike_max_km`, a truck beyond.
    pub fn vehicle(&self, km: Km) -> Vehicle {
        if km <= self.motorbike_max { Vehicle::Motorbike } else { Vehicle::Truck }
    }

    /// One day per full `extra_day_km`.
    pub fn extra_days(&self, Km(km): Km) -> Days {
        Days(km / self.extra_day) // by a non-zero: cannot fail
    }
}

/// Every dated rule change, each with its date from the data: fuel boards, the merger, the distance rule.
pub struct Calendar {
    fuel: Timeline<FuelBoard>,
    merger: Date,
    roads: Date,
    road_rules: RoadRules,
}

/// Which address form an order date reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AddressForm {
    Old, // before the merger: province and district
    New, // from the merger: province and ward
}

impl Calendar {
    pub fn new(fuel: Timeline<FuelBoard>, merger: Date, roads: Date, road_rules: RoadRules) -> Self {
        Calendar { fuel, merger, roads, road_rules }
    }

    /// The only way to obtain `Terms`. NO_PRICE_BOARD when no fuel board is in force yet.
    pub fn terms(&self, day: Date) -> Result<Terms, Rejection> {
        let fuel = *self.fuel.at(day).ok_or(Rejection::NoPriceBoard)?;
        let by_road = (day >= self.roads).then_some(self.road_rules);
        Ok(Terms { day, fuel, by_road })
    }

    pub fn address_form(&self, day: Date) -> AddressForm {
        if day < self.merger { AddressForm::Old } else { AddressForm::New }
    }
}

/// The pricing rules in force on one order day. The fields are private and only `Calendar::terms` builds one.
#[derive(Clone, Copy)]
pub struct Terms {
    day: Date,
    fuel: FuelBoard,
    by_road: Option<RoadRules>, // Some from the roads date
}

impl Terms {
    pub fn day(&self) -> Date {
        self.day
    }

    pub fn fuel(&self) -> FuelBoard {
        self.fuel
    }

    /// The distance rule, from its start date; `None` before it.
    pub fn by_road(&self) -> Option<RoadRules> {
        self.by_road
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn arithmetic_crosses_months_and_years() {
        assert_eq!(next(date!(2025 - 06 - 30)), Ok(date!(2025 - 07 - 01)));
        assert_eq!(next(date!(2025 - 12 - 31)), Ok(date!(2026 - 01 - 01)));
        assert_eq!(Days(6).after(date!(2025 - 09 - 08)), Ok(date!(2025 - 09 - 14)));
        assert_eq!(Days(1).after(date!(2024 - 02 - 28)), Ok(date!(2024 - 02 - 29)));
    }

    #[test]
    fn past_the_calendar_is_an_error() {
        assert_eq!(next(date!(9999 - 12 - 31)), Err(OutOfCalendar));
        assert_eq!(Days(2).after(date!(9999 - 12 - 30)), Err(OutOfCalendar));
    }

    #[test]
    fn timeline_takes_latest_board_on_or_before() {
        let t = Timeline::new(vec![(date!(2025 - 07 - 03), 'b'), (date!(2025 - 06 - 26), 'a')]).unwrap();
        assert_eq!(t.at(date!(2025 - 06 - 25)), None);
        assert_eq!(t.at(date!(2025 - 06 - 26)), Some(&'a'));
        assert_eq!(t.at(date!(2025 - 07 - 02)), Some(&'a'));
        assert_eq!(t.at(date!(2025 - 07 - 03)), Some(&'b'));
        assert!(Timeline::<()>::new(vec![]).is_none());
        assert!(Timeline::new(vec![(date!(2025 - 07 - 03), 1), (date!(2025 - 07 - 03), 2)]).is_none());
    }
}
