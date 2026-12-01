//! Facts, dated: how orders travel (spec 2.5). `RoutingSchedule` is routing by date, read on the order date with `RoutingSchedule::on`: by lane until the distance rule starts, by road distance from then.

use std::num::NonZeroU32;

use time::Date;

use super::{Days, Km, Vehicle};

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
