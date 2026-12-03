//! Spec 2.5: how an order travels. `RoutingSchedule` is routing by date, read on the order date with `RoutingSchedule::on`: by lane until the distance rule starts, by road distance from then. The stage `route` (`Checked → Routed`) picks the vehicle, the distance and the extra days, and raises NO_ROUTE.

use std::num::NonZeroU32;

use time::Date;

use super::calendar::OrderDate;
use super::fees::Fees;
use super::geo::{Depot, Geo};
use super::pricing::{ChargeableGrams, Checked};
use super::{Days, Km, Lane, Vehicle};

/// How orders travel by road (spec 2.5, the settings of the distance rule): the vehicle by distance, and extra days for long routes.
#[derive(Clone, Debug)]
pub struct ByRoad {
    motorbike_max: Km,
    extra_day: NonZeroU32, // km; it divides
}

impl ByRoad {
    /// `extra_day` in km.
    pub fn new(motorbike_max: Km, extra_day: NonZeroU32) -> Self {
        ByRoad { motorbike_max, extra_day }
    }

    /// A motorbike up to `motorbike_max`, a truck beyond.
    pub fn vehicle(&self, km: Km) -> Vehicle {
        if km <= self.motorbike_max { Vehicle::Motorbike } else { Vehicle::Truck }
    }

    /// One day per full `extra_day` km.
    pub fn extra_days(&self, distance: Km) -> Days {
        let Km(km) = distance;
        Days(km / self.extra_day) // by a non-zero: cannot fail
    }
}

/// How orders travel on a day (spec 2.5): by lane until the distance rule starts, by road distance from then.
#[derive(Debug)]
pub enum Routing {
    ByLane,
    ByRoad(ByRoad),
}

/// Routing by date: by lane until `from`, by road distance (`by_road`) from it on.
#[derive(Debug)]
pub struct RoutingSchedule {
    from: Date,
    by_road: ByRoad,
}

impl RoutingSchedule {
    pub fn new(from: Date, by_road: ByRoad) -> Self {
        RoutingSchedule { from, by_road }
    }

    /// The routing in force on `day`: a new value.
    pub fn on(&self, day: Date) -> Routing {
        let RoutingSchedule { from, by_road } = self;
        if day < *from { Routing::ByLane } else { Routing::ByRoad(by_road.clone()) }
    }
}

// ---- The stage

/// No route joins the two depots: NO_ROUTE, once the distance rule starts. A depot not in roads.json has no route to any other.
#[derive(PartialEq, Eq, Debug)]
pub struct NoRouteError;

/// The distance a quote went by: none before the distance rule starts, the road distance between the two depots from then.
#[derive(PartialEq, Eq, Debug)]
pub enum Distance {
    ByLane,
    ByRoad(Km),
}

/// A checked order with how it travels: the vehicle, the distance and the extra days come from one branch of `route`, so they cannot disagree. Only `route` makes one. Not `Clone`: `fit` consumes it.
#[derive(Debug)]
pub struct Routed {
    pub(super) day: OrderDate,
    pub(super) lane: Lane,
    pub(super) origin: Depot,
    pub(super) chargeable: ChargeableGrams,
    pub(super) distance: Distance,
    pub(super) vehicle: Vehicle,
    pub(super) extra_days: Days,
}

/// Stage `Checked → Routed`. Before the distance rule starts, by lane: the lane's vehicle (fees.json), no extra days, and the roads are not read. From then, by road distance between the two depots: NO_ROUTE if none joins them.
pub fn route(fees: &Fees, routing: &RoutingSchedule, geo: &Geo, checked: Checked) -> Result<Routed, NoRouteError> {
    let Checked { day, lane, origin, destination, chargeable } = checked;
    let (distance, vehicle, extra_days) = match routing.on(Date::from(&day)) {
        Routing::ByLane => (Distance::ByLane, fees.lanes.get(lane).vehicle, Days(0)),
        Routing::ByRoad(by_road) => {
            let km = geo.roads.km(origin, destination).ok_or(NoRouteError)?;
            (Distance::ByRoad(km), by_road.vehicle(km), by_road.extra_days(km))
        }
    };
    Ok(Routed { day, lane, origin, chargeable, distance, vehicle, extra_days })
}
