/*! Facts: the fees (fees.json), fuel price boards and the distance rule (spec 2.2, 2.5). `Rulebook::terms` reads the dated ones on an order date.

Fuel and the distance rule are each a `Schedule`, so both dated rule changes are looked up the same way: the latest board on or before the order date. The distance rule is a schedule of one entry; before it there is none, and so no rule. Fees are not dated: fees.json has no effective period, and a fee change is a relaunch with another file.
*/

use std::num::{NonZeroU32, NonZeroU64};

use time::Date;

use super::calendar::Schedule;
use super::leg::Lane;
use super::{Days, Dong, Grams, Km, Percent, Rejection, Vehicle};

// ---- Fees (fees.json)

pub struct Fees {
    pub blocks: Blocks,
    pub lanes: Lanes,
    pub fuel: FuelRules,
    pub surcharge: SurchargeRule,
}

/// The first block and the size of every extra block.
pub struct Blocks {
    pub(crate) first: Grams,
    pub(crate) extra: NonZeroU64, // grams; it divides
}

impl Blocks {
    pub fn new(first: Grams, extra: Grams) -> Option<Self> {
        Some(Blocks { first, extra: NonZeroU64::new(extra.0)? })
    }
}

/// fees.json `lanes`: one `Service` per lane.
pub struct Lanes {
    pub local: Service,
    pub same_province: Service,
    pub same_region: Service,
    pub cross_region: Service,
}

impl Lanes {
    pub fn get(&self, lane: Lane) -> &Service {
        match lane {
            Lane::Local => &self.local,
            Lane::SameProvince => &self.same_province,
            Lane::SameRegion => &self.same_region,
            Lane::CrossRegion => &self.cross_region,
        }
    }
}

/// One row of fees.json `lanes`: what the lane costs, its vehicle before the distance rule starts, and its transit time.
pub struct Service {
    pub first_block_fee: Dong,
    pub per_extra_block_fee: Dong,
    pub vehicle: Vehicle,
    pub transit_days: Days,
}

/// fees.json `fuel`: one `FuelRule` per vehicle.
pub struct FuelRules {
    pub motorbike: FuelRule,
    pub truck: FuelRule,
}

impl FuelRules {
    pub fn get(&self, v: Vehicle) -> &FuelRule {
        match v {
            Vehicle::Motorbike => &self.motorbike,
            Vehicle::Truck => &self.truck,
        }
    }
}

/// What a vehicle burns, and the fuel price above which its surcharge starts.
pub struct FuelRule {
    pub fuel: Fuel,
    pub reference: Dong,
}

pub struct SurchargeRule {
    pub per_step: Percent,
    pub cap: Percent,
}

// ---- Dated facts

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
pub struct DistanceRule {
    motorbike_max: Km,
    extra_day: NonZeroU32, // km; it divides
}

impl DistanceRule {
    pub fn new(motorbike_max: Km, extra_day: Km) -> Option<Self> {
        Some(DistanceRule { motorbike_max, extra_day: NonZeroU32::new(extra_day.0)? })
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

/// Every pricing fact: the fees (fees.json), fuel boards (fuel-prices.json) and the distance rule (roads.json).
pub struct Rulebook {
    fees: Fees,
    fuel: Schedule<FuelBoard>,
    distance: Schedule<DistanceRule>,
}

impl Rulebook {
    pub fn new(fees: Fees, fuel: Schedule<FuelBoard>, distance: Schedule<DistanceRule>) -> Self {
        Rulebook { fees, fuel, distance }
    }

    /// Not dated: the same on every day.
    pub fn fees(&self) -> &Fees {
        &self.fees
    }

    /// The only way to obtain `Terms`. NO_PRICE_BOARD when no fuel board is in force yet.
    pub fn terms(&self, day: Date) -> Result<Terms, Rejection> {
        let fuel = *self.fuel.in_force(day).ok_or(Rejection::NoPriceBoard)?;
        Ok(Terms { day, fuel, distance_rule: self.distance.in_force(day).copied() })
    }
}

/// The pricing rules in force on one order day. The fields are private and only `Rulebook::terms` builds one.
#[derive(Clone, Copy)]
pub struct Terms {
    day: Date,
    fuel: FuelBoard,
    distance_rule: Option<DistanceRule>, // Some once the distance rule starts
}

impl Terms {
    pub fn day(&self) -> Date {
        self.day
    }

    pub fn fuel(&self) -> FuelBoard {
        self.fuel
    }

    /// The distance rule, once it starts; `None` before it.
    pub fn distance_rule(&self) -> Option<DistanceRule> {
        self.distance_rule
    }
}
