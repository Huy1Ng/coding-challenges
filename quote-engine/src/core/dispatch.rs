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
    motorbike: [Hub; 2], // before the merger, from the merger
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
    pub(crate) fn new(
        boards: Timeline<HubRoom>,
        merger: Day,
        successor: &[ProvinceId],
        region_of: &[RegionId],
    ) -> Self {
        let served = (0..successor.len())
            .map(|i| Served {
                motorbike: [Hub::Province(ProvinceId::new(i)), Hub::Province(successor[i])],
                truck: Hub::Region(region_of[i]),
            })
            .collect();
        Hubs { boards, merger, served }
    }

    pub fn first_day(&self) -> Day {
        self.boards.first_day()
    }

    fn hub_on(&self, vehicle: Vehicle, origin: ProvinceId, day: Day) -> Hub {
        let s = self.served[origin.index()];
        match vehicle {
            Vehicle::Motorbike => s.motorbike[usize::from(day >= self.merger)],
            Vehicle::Truck => s.truck,
        }
    }

    /// Daily room of `hub` on `day`.
    ///
    /// Panics if the data breaks its promises (spec 2.1): the first capacity
    /// board is no later than the first fuel board, and orders only use hubs
    /// that are on the board.
    fn room(&self, hub: Hub, day: Day) -> Grams {
        let board = self.boards.at(day).expect("data promise: a capacity board covers every priced day");
        let room = match hub {
            Hub::Province(p) => board.motorbike[p.index()],
            Hub::Region(r) => board.truck[r.index()],
        };
        room.expect("data promise: orders only use hubs that are on the board")
    }

    /// TOO_HEAVY, the last check: heavier than the daily room of its hub on the order day.
    pub fn fits(&self, p: Priced) -> Result<Fits, Rejection> {
        let room = self.room(self.hub_on(p.vehicle, p.origin, p.day), p.day);
        if p.chargeable > room { Err(Rejection::TooHeavy) } else { Ok(Fits(p)) }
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
    /// a hub never gets smaller on a later day (spec 2.1), so some day ahead has
    /// room. The only way to make a `Quote`, so every quote has taken capacity.
    pub fn book(&mut self, hubs: &Hubs, f: &Fits) -> Quote {
        let p = &f.0;
        let mut day = p.day;
        loop {
            let hub = hubs.hub_on(p.vehicle, p.origin, day);
            let taken = self.taken.entry((hub, day)).or_default();
            if *taken + p.chargeable <= hubs.room(hub, day) {
                *taken += p.chargeable;
                return Quote::new(p, day);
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
