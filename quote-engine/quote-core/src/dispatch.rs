//! Spec 2.3: which hub, whether the parcel fits it, and the first day it has room.

use std::collections::HashMap;

use time::Date;

use super::calendar::{self, OutOfCalendar, Timeline};
use super::geo::{Lane, ProvinceId, RegionId};
use super::pricing::{ChargeableGrams, Distance, Price, Priced};
use super::{Days, Grams, Rejection, Vehicle};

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
    merger: Date,
    served: Vec<Served>, // by ProvinceId
}

impl Hubs {
    /** Hubs follow provinces: from the merger a motorbike order uses the hub of its new province (`successor`), even when the order itself is older. Truck hubs never change.

    Checks the spec's promise that a hub never gets smaller on a later day (2.1), along the hubs that serve each province: whenever a board or the merger changes what serves it, the room does not shrink. `Ledger::book` relies on it to end.
    */
    pub fn new(
        boards: Timeline<HubRoom>,
        merger: Date,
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

    pub fn first_day(&self) -> Option<Date> {
        self.boards.first_day()
    }

    fn hub_on(&self, vehicle: Vehicle, origin: ProvinceId, day: Date) -> Option<Hub> {
        let s = self.served.get(origin.index())?;
        Some(match vehicle {
            Vehicle::Motorbike if day >= self.merger => s.motorbike_after,
            Vehicle::Motorbike => s.motorbike_before,
            Vehicle::Truck => s.truck,
        })
    }

    /// Daily room of `hub` on `day`. `None` when the hub is not on the board.
    fn room(&self, hub: Hub, day: Date) -> Option<Grams> {
        let board = self.boards.at(day)?;
        match hub {
            Hub::Province(p) => board.motorbike.get(p.index()).copied().flatten(),
            Hub::Region(r) => board.truck.get(r.index()).copied().flatten(),
        }
    }

    /// Room of the hub that serves `origin` by `vehicle` on `day`. A hub that is not on the board has no room.
    fn room_for(&self, vehicle: Vehicle, origin: ProvinceId, day: Date) -> Grams {
        self.hub_on(vehicle, origin, day).and_then(|hub| self.room(hub, day)).unwrap_or_default()
    }

    fn check_never_shrinks(&self) -> Result<(), String> {
        let mut changes: Vec<Date> = self.boards.days().chain([self.merger]).collect();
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
    /// Takes `Priced` apart with no `..`, so a field added to it must be placed in the `Quote` or dropped here on purpose.
    pub(super) fn fits(&self, p: Priced) -> Result<Quote, Rejection> {
        let Priced { lane, routing, vehicle, origin, day, chargeable, price, transit } = p;
        if Grams::from(chargeable) > self.room_for(vehicle, origin, day) {
            return Err(Rejection::TooHeavy);
        }
        Ok(Quote { lane, distance: routing.distance(), vehicle, origin, day, chargeable, price, transit })
    }
}

/** A priced order that fits its hub on the order day: valid, and ready to send on the earliest day with room. Only `Hubs::fits` makes one, and it depends on no booking, so quotes can be made in parallel and never go stale.

Opaque: private fields, no methods. It goes into `book` and comes out as a `Booking`, so nothing can change the weight `book` takes capacity by. Not `Clone`: `book` consumes it, so one quote books at most once.
*/
#[derive(Debug)]
pub struct Quote {
    lane: Lane,
    distance: Distance,
    vehicle: Vehicle,
    origin: ProvinceId, // the hub follows it
    day: Date,          // the order day: the pickup search starts here
    chargeable: ChargeableGrams,
    price: Price,
    transit: Days, // lane transit plus extra days for distance
}

/// Room taken per hub and day. Naive first-fit scan for now; the segment tree of DESIGN §9 replaces it behind the same `book`.
#[derive(Default)]
pub struct Ledger {
    taken: HashMap<(Hub, Date), Grams>,
}

impl Ledger {
    /** Finds room for sure: the quote fits its hub on the order day, and `Hubs::new` proved the room never shrinks on later days.

    Fails only with `OutOfCalendar`, a machine error, not a rejection: the pickup or promised day lies past year 9999. Both days are worked out before capacity is taken, so a failure leaves the ledger as it was.
    */
    pub(super) fn book(&mut self, hubs: &Hubs, quote: Quote) -> Result<Booking, OutOfCalendar> {
        let Quote { lane, distance, vehicle, origin, day: order_day, chargeable, price, transit } = quote;
        let Grams(g) = chargeable.into();
        let mut day = order_day;
        loop {
            if let Some(hub) = hubs.hub_on(vehicle, origin, day) {
                let after = Grams(self.taken.get(&(hub, day)).map_or(0, |t| t.0).saturating_add(g));
                if after <= hubs.room_for(vehicle, origin, day) {
                    let promised = transit.after(day)?;
                    self.taken.insert((hub, day), after);
                    return Ok(Booking { lane, chargeable, price, distance, pickup: day, promised });
                }
            }
            day = calendar::next(day)?;
        }
    }
}

/// A quote with its days: what the spec calls a quote (`"status": "quoted"`). Plain data, the result of `core::book`; building one by hand takes no capacity, so it cannot corrupt the ledger.
#[derive(Clone, Copy, Debug)]
pub struct Booking {
    pub lane: Lane,
    pub chargeable: ChargeableGrams,
    pub price: Price,
    pub distance: Distance,
    pub pickup: Date,
    pub promised: Date,
}
