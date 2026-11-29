/*! Facts: the fees (fees.json), fuel price boards, the merger (mapping.csv) and the distance rule (spec 2.2, 2.4, 2.5). `Rulebook::terms` reads the dated ones on an order date.

Fuel, addressing and routing are each a `Schedule`, so every dated rule change is looked up the same way: the latest change on or before the day. Each holds a value from the beginning of time: addresses are legacy until the merger, routing is by lane until the distance rule starts, and fuel is `Posted::NotYet` until the first board, so no price (NO_PRICE_BOARD). Fees are not dated: fees.json has no effective period, and a fee change is a relaunch with another file.
*/

use std::num::{NonZeroU32, NonZeroU64};

use time::Date;

use super::calendar::{OrderDate, Schedule};
use super::geo::Addressing;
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
    /// `extra` in grams.
    pub fn new(first: Grams, extra: NonZeroU64) -> Self {
        Blocks { first, extra }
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

/// The fuel board in force on a day: none before the first is posted, so no price (NO_PRICE_BOARD).
#[derive(Clone, Copy, Debug)]
pub enum Posted {
    NotYet,
    Board(FuelBoard),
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
    /// `extra_day` in km.
    pub fn new(motorbike_max: Km, extra_day: NonZeroU32) -> Self {
        DistanceRule { motorbike_max, extra_day }
    }

    /// A motorbike up to `motorbike_max_km`, a truck beyond.
    pub fn vehicle(&self, km: Km) -> Vehicle {
        if km <= self.motorbike_max { Vehicle::Motorbike } else { Vehicle::Truck }
    }

    /// One day per full `extra_day_km`.
    pub fn extra_days(&self, distance: Km) -> Days {
        let Km(km) = distance;
        Days(km / self.extra_day) // by a non-zero: cannot fail
    }
}

/// How orders travel on a day (spec 2.5): by lane until the distance rule starts, by road distance from then.
#[derive(Clone, Copy, Debug)]
pub enum Routing {
    ByLane,
    ByRoad(DistanceRule),
}

/// Every dated fact an order reads: the fees (fees.json), fuel boards (fuel-prices.json), addressing (mapping.csv) and routing (roads.json).
pub struct Rulebook {
    fees: Fees,
    fuel: Schedule<Posted>,
    addressing: Schedule<Addressing>,
    routing: Schedule<Routing>,
}

impl Rulebook {
    pub fn new(
        fees: Fees,
        fuel: Schedule<Posted>,
        addressing: Schedule<Addressing>,
        routing: Schedule<Routing>,
    ) -> Self {
        Rulebook { fees, fuel, addressing, routing }
    }

    /// The side of the merger by day: what `Capacity` takes room by on each pickup day.
    pub fn addressing(&self) -> &Schedule<Addressing> {
        &self.addressing
    }

    /// Not dated: the same on every day.
    pub fn fees(&self) -> &Fees {
        &self.fees
    }

    /// The only way to obtain `Terms`. NO_PRICE_BOARD when no fuel board is in force yet.
    pub fn terms(&self, day: OrderDate) -> Result<Terms, Rejection> {
        let on = Date::from(day);
        let Posted::Board(fuel) = *self.fuel.on(on) else {
            return Err(Rejection::NoPriceBoard);
        };
        Ok(Terms { day, fuel, addressing: *self.addressing.on(on), routing: *self.routing.on(on) })
    }
}

/// The rules in force on one order day. The fields are private and only `Rulebook::terms` builds one.
#[derive(Clone, Copy)]
pub struct Terms {
    day: OrderDate,
    fuel: FuelBoard,
    addressing: Addressing,
    routing: Routing,
}

impl Terms {
    pub fn day(&self) -> OrderDate {
        self.day
    }

    pub fn fuel(&self) -> FuelBoard {
        self.fuel
    }

    pub fn addressing(&self) -> Addressing {
        self.addressing
    }

    pub fn routing(&self) -> Routing {
        self.routing
    }
}
