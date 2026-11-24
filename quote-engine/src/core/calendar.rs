//! Time: days, dated boards, and what applies on an order date (spec 2.4, 2.5).
//! No text: the wire format lives in `edge::text`.

use std::marker::PhantomData;
use std::num::NonZeroU32;

use time::Date;

use super::Rejection;
use super::geo::{Geo, Km, Legacy, Merged, Scheme};
use super::pricing::{Fees, FuelBoard, Parcel, Priced, Vehicle, price};

// ---- Days

/// A civil date: no time of day, no time zone. Made from a `Date` or by
/// arithmetic; nothing here can ask what day it is today.
///
/// Stored as a Julian day number in an `i64`, so arithmetic cannot fail: a
/// `Date` ends at year 9999, a `Day` does not. Only printing needs a `Date`.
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
}

/// Every dated rule change, each with its date from the data: fuel boards, the
/// merger, the distance rule.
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

/// One day and what applies on it. `L` is a label only.
///
/// The fields are private and only `Calendar::in_effect` builds an era, choosing
/// `L` from the date. So an `Era<Legacy>` dated after the merger cannot exist.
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

    /// Both addresses must be in the era's scheme.
    pub fn shipment(self, from: L, to: L, parcel: Parcel) -> Shipment<L> {
        Shipment { era: self, from, to, parcel }
    }

    /// By lane before the roads date; by road distance from it (NO_ROUTE if none).
    pub fn route(&self, geo: &Geo, from: &L, to: &L) -> Result<Routing, Rejection> {
        let Some(rules) = self.by_road else { return Ok(Routing(Mode::ByLane)) };
        let km = geo.km(from.depot(), to.depot()).ok_or(Rejection::NoRoute)?;
        Ok(Routing(Mode::ByRoad { km, rules }))
    }
}

/// How the vehicle is chosen. The field is private, so only `Era::route` can
/// make one, and it picks the mode from the era. Code outside this file cannot
/// write "by lane" for an order dated after the roads date.
#[derive(Clone, Copy, Debug)]
pub struct Routing(Mode);

#[derive(Clone, Copy, Debug)]
enum Mode {
    ByLane,
    ByRoad { km: Km, rules: RoadRules },
}

impl Routing {
    /// `distance_km` in the output.
    pub fn km(&self) -> Option<Km> {
        match self.0 {
            Mode::ByLane => None,
            Mode::ByRoad { km, .. } => Some(km),
        }
    }

    pub fn vehicle(&self, by_lane: Vehicle) -> Vehicle {
        match self.0 {
            Mode::ByLane => by_lane,
            Mode::ByRoad { km, rules } if km <= rules.motorbike_max => Vehicle::Motorbike,
            Mode::ByRoad { .. } => Vehicle::Truck,
        }
    }

    /// One day per full `extra_day_km`.
    pub fn extra_days(&self) -> u32 {
        match self.0 {
            Mode::ByLane => 0,
            Mode::ByRoad { km, rules } => km / rules.extra_day, // by a non-zero: cannot fail
        }
    }
}

// ---- Shipments

/// An order the core can price. Only `Era::shipment` builds one.
pub struct Shipment<L: Scheme> {
    era: Era<L>,
    from: L,
    to: L,
    parcel: Parcel,
}

impl<L: Scheme> Shipment<L> {
    pub fn era(&self) -> &Era<L> {
        &self.era
    }
    pub fn from(&self) -> &L {
        &self.from
    }
    pub fn to(&self) -> &L {
        &self.to
    }
    pub fn parcel(&self) -> &Parcel {
        &self.parcel
    }
}

pub enum AnyShipment {
    Legacy(Shipment<Legacy>),
    Merged(Shipment<Merged>),
}

impl AnyShipment {
    /// The only place the era is matched. Everything below is generic over `L`.
    pub fn price(&self, fees: &Fees, geo: &Geo) -> Result<Priced, Rejection> {
        match self {
            AnyShipment::Legacy(s) => price(fees, geo, s),
            AnyShipment::Merged(s) => price(fees, geo, s),
        }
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
