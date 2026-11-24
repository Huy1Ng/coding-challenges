//! Spec 2.3: which hub, and the first day it has room.

use std::collections::HashMap;

use super::day::Day;
use super::price::Priced;
use super::ref_data::{Hub, ProvinceId, RefData, Vehicle};
use super::units::Grams;

/// Hubs follow provinces: from the merger a motorbike order uses the hub of the
/// new province, even when the order itself is older. Truck hubs never change.
pub fn hub_on(rd: &RefData, vehicle: Vehicle, origin: ProvinceId, day: Day) -> Hub {
    match vehicle {
        Vehicle::Motorbike if day >= rd.merger => Hub::Province(rd.geo.successor(origin)),
        Vehicle::Motorbike => Hub::Province(origin),
        Vehicle::Truck => Hub::Region(rd.geo.region(origin)),
    }
}

/// Room taken per hub and day. Naive first-fit scan for now; the segment tree
/// of DESIGN §9 replaces it behind the same `book`.
#[derive(Default)]
pub struct Ledger {
    taken: HashMap<(Hub, Day), Grams>,
}

/// Proof that capacity was found and taken. Only `Ledger::book` makes one.
#[derive(Clone, Copy, Debug)]
pub struct Booking {
    pub(super) pickup: Day,
}

impl Ledger {
    /// Cannot fail. `Priced` proves the parcel fits its hub on the order day,
    /// and a hub never gets smaller on a later day (spec 2.1), so some day ahead
    /// has room.
    pub fn book(&mut self, rd: &RefData, p: &Priced) -> Booking {
        let mut day = p.day;
        loop {
            let hub = hub_on(rd, p.vehicle, p.origin, day);
            let taken = self.taken.entry((hub, day)).or_default();
            if *taken + p.chargeable <= rd.capacity.at(hub, day) {
                *taken = *taken + p.chargeable;
                return Booking { pickup: day };
            }
            day = day.next();
        }
    }
}
