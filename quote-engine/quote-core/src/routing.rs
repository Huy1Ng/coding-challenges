//! Spec 2.5: the distance rule, a layer over the lane. Until it starts, an order keeps its lane's vehicle (spec 2.2); from `effective_from` on, the road distance between the two depots replaces the vehicle, adds extra days and is printed. The stage `route` (`Checked → Routed`) applies it and raises NO_ROUTE.

use std::num::NonZeroU32;

use time::Date;

use super::fees::Fees;
use super::fuel::EffectiveOrderDate;
use super::geo::{Depot, Geo};
use super::pricing::{ChargeableGrams, Checked};
use super::{Days, Km, Lane, Vehicle};

/// The distance rule (spec 2.5), as roads.json gives it: the day it starts and its settings. Not a schedule: it starts once, and an order is under it or not by its order date.
#[derive(Debug)]
pub struct DistanceRule {
    effective_from: Date,
    motorbike_max_km: Km,
    extra_day_km: NonZeroU32, // it divides
}

impl DistanceRule {
    pub fn new(effective_from: Date, motorbike_max_km: Km, extra_day_km: NonZeroU32) -> Self {
        DistanceRule { effective_from, motorbike_max_km, extra_day_km }
    }

    /// Whether the rule applies to an order: by its order date, whenever it is picked up (rule 6).
    pub fn has_started(&self, day: &EffectiveOrderDate) -> bool {
        let DistanceRule { effective_from, .. } = self;
        &Date::from(day) >= effective_from
    }

    /// A motorbike up to `motorbike_max_km`, a truck beyond (rule 4).
    pub fn vehicle(&self, km: &Km) -> Vehicle {
        if km <= &self.motorbike_max_km { Vehicle::Motorbike } else { Vehicle::Truck }
    }

    /// One day per full `extra_day_km` (rule 5).
    pub fn extra_days(&self, distance: &Km) -> Days {
        let &Km(km) = distance;
        Days(km / self.extra_day_km) // by a non-zero: cannot fail
    }
}

// ---- The stage

/// No route joins the two depots: NO_ROUTE, once the distance rule starts. A depot not in roads.json has no route to any other.
#[derive(PartialEq, Eq, Debug)]
pub struct NoRouteError;

/// A checked order with how it travels: the vehicle, the extra days and the distance come from one branch of `route`, so they cannot disagree. Only `route` makes one. Not `Clone`: `fit` consumes it.
#[derive(Debug)]
pub struct Routed {
    pub(super) day: EffectiveOrderDate,
    pub(super) lane: Lane,
    pub(super) origin: Depot,
    pub(super) chargeable: ChargeableGrams,
    pub(super) vehicle: Vehicle,
    pub(super) extra_days: Days,
    pub(super) distance: Option<Km>, // spec 2.7 `distance_km`: null before the rule starts
}

/// Stage `Checked → Routed`. The lane's vehicle (fees.json), no extra days and no distance, until the distance rule starts; from then the road distance between the two depots replaces them, or NO_ROUTE if none joins them. Before it the roads are not read.
pub fn route(fees: &Fees, rule: &DistanceRule, geo: &Geo, checked: Checked) -> Result<Routed, NoRouteError> {
    let Checked { day, lane, origin, destination, chargeable } = checked;
    let (vehicle, extra_days, distance) = if rule.has_started(&day) {
        let km = geo.query_road_distance(origin, destination).ok_or(NoRouteError)?;
        (rule.vehicle(&km), rule.extra_days(&km), Some(km))
    } else {
        (fees.lanes.get(lane).vehicle, Days(0), None)
    };
    Ok(Routed { day, lane, origin, chargeable, vehicle, extra_days, distance })
}
