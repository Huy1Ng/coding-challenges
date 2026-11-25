//! Time: days, dated boards, and what applies on an order date (spec 2.4, 2.5). No text: the wire format lives in `edge::text`.

use std::marker::PhantomData;
use std::num::NonZeroU32;

use time::Date;

use super::geo::{Legacy, Merged, Scheme};
use super::{Dong, Km, Rejection, Vehicle};

// ---- Days

/* A civil date: no time of day, no time zone. Made from a `Date` or by arithmetic; nothing here can ask what day it is today.
Stored as a Julian day number in an `i64`, so arithmetic cannot fail: a `Date` ends at year 9999, a `Day` does not. Only printing needs a `Date`.
*/
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Day(i64);

impl From<Date> for Day {
    fn from(d: Date) -> Day {
        Day(i64::from(d.to_julian_day()))
    }
}

impl Day {
    /// Year, month and day, for whoever prints it. `None` past year 9999.
    pub fn date(self) -> Option<Date> {
        Date::from_julian_day(i32::try_from(self.0).ok()?).ok()
    }

    pub fn next(self) -> Day {
        self.plus(1)
    }

    pub fn plus(self, days: u32) -> Day {
        Day(self.0.saturating_add(i64::from(days)))
    }
}

/// Boards keyed by start day. A board applies from its day until the next board.
#[derive(Debug)]
pub struct Timeline<T> {
    boards: Vec<(Day, T)>, // non-empty, days strictly increasing
}

impl<T> Timeline<T> {
    /// Sorts the boards; fails if there are none or two share a day.
    pub fn new(mut boards: Vec<(Day, T)>) -> Option<Self> {
        boards.sort_by_key(|(d, _)| *d);
        let increasing = boards.windows(2).all(|w| matches!(w, [(a, _), (b, _)] if a < b));
        (!boards.is_empty() && increasing).then_some(Timeline { boards })
    }

    pub fn first_day(&self) -> Option<Day> {
        self.boards.first().map(|(d, _)| *d)
    }

    /// The start day of every board, in order.
    pub fn days(&self) -> impl Iterator<Item = Day> + '_ {
        self.boards.iter().map(|(d, _)| *d)
    }

    /// The latest board on or before `day`. The one lookup behind fuel and capacity.
    pub fn at(&self, day: Day) -> Option<&T> {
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
        Some(RoadRules { motorbike_max, extra_day: NonZeroU32::new(extra_day)? })
    }

    /// A motorbike up to `motorbike_max_km`, a truck beyond.
    pub fn vehicle(&self, km: Km) -> Vehicle {
        if km <= self.motorbike_max { Vehicle::Motorbike } else { Vehicle::Truck }
    }

    /// One day per full `extra_day_km`.
    pub fn extra_days(&self, km: Km) -> u32 {
        km / self.extra_day // by a non-zero: cannot fail
    }
}

/// Every dated rule change, each with its date from the data: fuel boards, the merger, the distance rule.
pub struct Calendar {
    fuel: Timeline<FuelBoard>,
    merger: Day,
    roads: Day,
    road_rules: RoadRules,
}

/// The rules in effect on one day. The variant is the scheme.
pub enum InEffect {
    Legacy(Era<Legacy>), // day < merger
    Merged(Era<Merged>), // day >= merger
}

impl Calendar {
    pub fn new(fuel: Timeline<FuelBoard>, merger: Day, roads: Day, road_rules: RoadRules) -> Self {
        Calendar { fuel, merger, roads, road_rules }
    }

    /// The only way to obtain an `Era`, so its scheme always matches its date.
    pub fn in_effect(&self, day: Day) -> Result<InEffect, Rejection> {
        let fuel = *self.fuel.at(day).ok_or(Rejection::NoPriceBoard)?;
        let by_road = (day >= self.roads).then_some(self.road_rules);
        Ok(if day < self.merger {
            InEffect::Legacy(Era::new(day, fuel, by_road))
        } else {
            InEffect::Merged(Era::new(day, fuel, by_road))
        })
    }
}

/** One day and what applies on it. `L` is a label only.

The fields are private and only `Calendar::in_effect` builds an era, choosing `L` from the date. So an `Era<Legacy>` dated after the merger cannot exist.
*/
#[derive(Clone, Copy)]
pub struct Era<L: Scheme> {
    day: Day,
    fuel: FuelBoard,
    by_road: Option<RoadRules>, // Some from the roads date
    scheme: PhantomData<L>,
}

impl<L: Scheme> Era<L> {
    fn new(day: Day, fuel: FuelBoard, by_road: Option<RoadRules>) -> Self {
        Era { day, fuel, by_road, scheme: PhantomData }
    }

    pub fn day(&self) -> Day {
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
        assert_eq!(Day::from(date!(2025 - 06 - 30)).next(), Day::from(date!(2025 - 07 - 01)));
        assert_eq!(Day::from(date!(2025 - 12 - 31)).next(), Day::from(date!(2026 - 01 - 01)));
        assert_eq!(Day::from(date!(2025 - 09 - 08)).plus(6), Day::from(date!(2025 - 09 - 14)));
        assert_eq!(Day::from(date!(2024 - 02 - 28)).plus(1), Day::from(date!(2024 - 02 - 29)));
    }

    #[test]
    fn timeline_takes_latest_board_on_or_before() {
        let d = |date: Date| Day::from(date);
        let t = Timeline::new(vec![(d(date!(2025 - 07 - 03)), 'b'), (d(date!(2025 - 06 - 26)), 'a')]).unwrap();
        assert_eq!(t.at(d(date!(2025 - 06 - 25))), None);
        assert_eq!(t.at(d(date!(2025 - 06 - 26))), Some(&'a'));
        assert_eq!(t.at(d(date!(2025 - 07 - 02))), Some(&'a'));
        assert_eq!(t.at(d(date!(2025 - 07 - 03))), Some(&'b'));
        assert!(Timeline::<()>::new(vec![]).is_none());
        assert!(Timeline::new(vec![(d(date!(2025 - 07 - 03)), 1), (d(date!(2025 - 07 - 03)), 2)]).is_none());
    }
}
