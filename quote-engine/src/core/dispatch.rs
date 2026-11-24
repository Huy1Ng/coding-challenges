//! Spec 2.3: which hub, whether the parcel fits it, and the first day it has room.

use std::collections::HashMap;

use super::Rejection;
use super::calendar::{Day, Timeline};
use super::geo::Km;
use super::geo::{Lane, ProvinceId, RegionId};
use super::pricing::{Dong, Grams};
use super::pricing::{Priced, Total, Vehicle};

/// A motorbike hub is a province, a truck hub is a region.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Hub {
    Province(ProvinceId),
    Region(RegionId),
}

/// One capacity board. `None`: the hub is not on this board (retired by the merger).
pub struct HubRoom {
    pub motorbike: Vec<Option<Grams>>, // by ProvinceId
    pub truck: Vec<Option<Grams>>,     // by RegionId
}

/// The hubs that serve one origin province.
#[derive(Clone, Copy)]
struct Served {
    motorbike_before: Hub, // before the merger: its own province
    motorbike_after: Hub,  // from the merger: its new province
    truck: Hub,
}

/// Capacity boards, and which hub serves each province on each day.
pub struct Hubs {
    boards: Timeline<HubRoom>,
    merger: Day,
    served: Vec<Served>, // by ProvinceId
}

impl Hubs {
    /// Hubs follow provinces: from the merger a motorbike order uses the hub of
    /// its new province (`successor`), even when the order itself is older.
    /// Truck hubs never change.
    ///
    /// Checks the spec's promise that a hub never gets smaller on a later day
    /// (2.1), along the hubs that serve each province: whenever a board or the
    /// merger changes what serves it, the room does not shrink. `Ledger::book`
    /// relies on it to end.
    pub(crate) fn new(
        boards: Timeline<HubRoom>,
        merger: Day,
        successor: &[ProvinceId],
        region_of: &[RegionId],
    ) -> Result<Self, String> {
        let served = successor
            .iter()
            .zip(region_of)
            .enumerate()
            .map(|(p, (&next, &region))| Served {
                motorbike_before: Hub::Province(ProvinceId::new(p)),
                motorbike_after: Hub::Province(next),
                truck: Hub::Region(region),
            })
            .collect();
        let hubs = Hubs { boards, merger, served };
        hubs.check_never_shrinks()?;
        Ok(hubs)
    }

    pub fn first_day(&self) -> Option<Day> {
        self.boards.first_day()
    }

    fn hub_on(&self, vehicle: Vehicle, origin: ProvinceId, day: Day) -> Option<Hub> {
        let s = self.served.get(origin.index())?;
        Some(match vehicle {
            Vehicle::Motorbike if day >= self.merger => s.motorbike_after,
            Vehicle::Motorbike => s.motorbike_before,
            Vehicle::Truck => s.truck,
        })
    }

    /// Daily room of `hub` on `day`. `None` when the hub is not on the board.
    fn room(&self, hub: Hub, day: Day) -> Option<Grams> {
        let board = self.boards.at(day)?;
        match hub {
            Hub::Province(p) => board.motorbike.get(p.index()).copied().flatten(),
            Hub::Region(r) => board.truck.get(r.index()).copied().flatten(),
        }
    }

    /// Room of the hub that serves `origin` by `vehicle` on `day`. A hub that is
    /// not on the board has no room.
    fn room_for(&self, vehicle: Vehicle, origin: ProvinceId, day: Day) -> Grams {
        self.hub_on(vehicle, origin, day).and_then(|hub| self.room(hub, day)).unwrap_or(0)
    }

    fn check_never_shrinks(&self) -> Result<(), String> {
        let mut changes: Vec<Day> = self.boards.days().chain([self.merger]).collect();
        changes.sort();
        changes.dedup();
        for p in (0..self.served.len()).map(ProvinceId::new) {
            for vehicle in [Vehicle::Motorbike, Vehicle::Truck] {
                let rooms: Vec<Grams> = changes.iter().map(|&d| self.room_for(vehicle, p, d)).collect();
                if rooms.windows(2).any(|w| matches!(w, [a, b] if b < a)) {
                    return Err(format!("capacity.json: the {vehicle:?} hub of province #{} shrinks", p.index()));
                }
            }
        }
        Ok(())
    }

    /// TOO_HEAVY, the last check: heavier than the daily room of its hub on the order day.
    pub fn fits(&self, p: Priced) -> Result<Fits, Rejection> {
        if p.chargeable > self.room_for(p.vehicle, p.origin, p.day) { Err(Rejection::TooHeavy) } else { Ok(Fits(p)) }
    }
}

/// A priced order that fits its hub on the order day. Only `Hubs::fits` makes one.
#[derive(Clone, Copy, Debug)]
pub struct Fits(Priced);

/// Room taken per hub and day. Naive first-fit scan for now; the segment tree
/// of DESIGN §9 replaces it behind the same `book`.
#[derive(Default)]
pub struct Ledger {
    taken: HashMap<(Hub, Day), Grams>,
}

impl Ledger {
    /// Cannot fail. `Fits` proves the parcel fits its hub on the order day, and
    /// `Hubs::new` proved the room never shrinks on later days, so some day
    /// ahead has room. The only way to make a `Quote`, so every quote has taken
    /// capacity.
    pub fn book(&mut self, hubs: &Hubs, f: &Fits) -> Quote {
        let p = &f.0;
        let mut day = p.day;
        loop {
            if let Some(hub) = hubs.hub_on(p.vehicle, p.origin, day) {
                let taken = self.taken.entry((hub, day)).or_default();
                if taken.saturating_add(p.chargeable) <= hubs.room_for(p.vehicle, p.origin, day) {
                    *taken = taken.saturating_add(p.chargeable);
                    return Quote::new(p, day);
                }
            }
            day = day.next();
        }
    }
}

/// The answer for a quoted order.
#[derive(Clone, Copy, Debug)]
pub struct Quote {
    lane: Lane,
    chargeable: Grams,
    base: Dong,
    surcharge: Dong,
    total: Total,
    distance: Option<Km>,
    pickup: Day,
    promised: Day,
}

impl Quote {
    fn new(p: &Priced, pickup: Day) -> Quote {
        Quote {
            lane: p.lane,
            chargeable: p.chargeable,
            base: p.base,
            surcharge: p.surcharge,
            total: p.total,
            distance: p.routing.km(),
            pickup,
            promised: pickup.plus(p.transit),
        }
    }

    pub fn lane(&self) -> Lane {
        self.lane
    }
    pub fn chargeable(&self) -> Grams {
        self.chargeable
    }
    pub fn base(&self) -> Dong {
        self.base
    }
    pub fn surcharge(&self) -> Dong {
        self.surcharge
    }
    pub fn total(&self) -> Total {
        self.total
    }
    pub fn distance(&self) -> Option<Km> {
        self.distance
    }
    pub fn pickup(&self) -> Day {
        self.pickup
    }
    pub fn promised(&self) -> Day {
        self.promised
    }
}
