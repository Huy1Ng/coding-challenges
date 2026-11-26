/*! Facts, dated: fuel price boards and the distance rule, each in force for an effective period (spec 2.2 step 3, 2.5). `Rules::terms` reads them on an order date.

Both are a `Timeline`, so both dated rule changes are looked up the same way: the latest board on or before the order date. The distance rule is a timeline of one board; before it there is no board, and so no rule.
*/

use std::num::NonZeroU32;

use time::Date;

use super::calendar::Timeline;
use super::{Days, Dong, Km, Rejection, Vehicle};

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

/// The dated pricing rules: fuel boards (fuel-prices.json) and the distance rule (roads.json).
pub struct Rules {
    fuel: Timeline<FuelBoard>,
    roads: Timeline<RoadRules>,
}

impl Rules {
    pub fn new(fuel: Timeline<FuelBoard>, roads: Timeline<RoadRules>) -> Self {
        Rules { fuel, roads }
    }

    /// The only way to obtain `Terms`. NO_PRICE_BOARD when no fuel board is in force yet.
    pub fn terms(&self, day: Date) -> Result<Terms, Rejection> {
        let fuel = *self.fuel.at(day).ok_or(Rejection::NoPriceBoard)?;
        Ok(Terms { day, fuel, by_road: self.roads.at(day).copied() })
    }
}

/// The pricing rules in force on one order day. The fields are private and only `Rules::terms` builds one.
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
