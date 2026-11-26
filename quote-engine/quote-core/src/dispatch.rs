//! Spec 2.3: which hub, whether the parcel fits it, and the first day it has room.

use std::collections::HashMap;

use time::Date;

use super::calendar::{self, OutOfCalendar, Schedule};
use super::edition::{Edition, Grouping, ProvinceId, RegionId};
use super::geo::Depot;
use super::leg::Lane;
use super::pricing::{ChargeableGrams, Distance, Price, Priced};
use super::{Grams, Rejection, Vehicle};

/// A motorbike hub is a province, a truck hub is a region.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Hub {
    Province(ProvinceId),
    Region(RegionId),
}

/// One capacity board: the daily room of every hub. `None`: the hub is not on this board (retired by the merger).
pub struct CapacityBoard {
    motorbike: Vec<Option<Grams>>, // entry `i` is `Hub::Province(ProvinceId(i))`
    truck: Vec<Option<Grams>>,     // entry `i` is `Hub::Region(RegionId(i))`
}

impl CapacityBoard {
    /// A board with no hub on it yet, for `provinces` motorbike hubs and `regions` truck hubs.
    pub fn new(provinces: usize, regions: usize) -> Self {
        CapacityBoard { motorbike: vec![None; provinces], truck: vec![None; regions] }
    }

    /// Puts `hub` on the board. `None` when the board has no such hub.
    pub fn set(&mut self, hub: Hub, room: Grams) -> Option<()> {
        *self.entry(hub)? = Some(room);
        Some(())
    }

    /// Daily room of `hub`. `None` when it is not on the board.
    fn get(&self, hub: Hub) -> Option<Grams> {
        match hub {
            Hub::Province(p) => self.motorbike.get(p.index()),
            Hub::Region(r) => self.truck.get(r.index()),
        }
        .copied()
        .flatten()
    }

    fn entry(&mut self, hub: Hub) -> Option<&mut Option<Grams>> {
        match hub {
            Hub::Province(p) => self.motorbike.get_mut(p.index()),
            Hub::Region(r) => self.truck.get_mut(r.index()),
        }
    }
}

/// Capacity boards: the room of every hub, by effective period. Which province or region a hub stands for on a day is the edition's; this holds only the room.
pub struct Hubs {
    boards: Schedule<CapacityBoard>,
    settled: Date, // the last day anything changes: from it, every hub's room is constant
}

impl Hubs {
    /// Cannot fail: nothing about the boards is checked here (see `quote`). The editions are asked only for their start days: besides the boards, the only days a hub can change.
    pub fn new(boards: Schedule<CapacityBoard>, editions: &Schedule<Edition>) -> Self {
        let settled = boards.starts().chain(editions.starts()).max().unwrap_or(Date::MIN); // never empty
        Hubs { boards, settled }
    }

    /// Hubs follow provinces: the hub is the province, or its region, that the origin depot is in on `day`. So from a redraw an order uses the new province's hub, even when the order itself is older.
    fn hub_on(&self, editions: &Schedule<Edition>, vehicle: Vehicle, origin: Depot, day: Date) -> Option<Hub> {
        let edition = editions.in_force_or_first(day);
        let province = edition.province(origin);
        match vehicle {
            Vehicle::Motorbike => Some(Hub::Province(province)),
            Vehicle::Truck => edition.region(province).map(Hub::Region),
        }
    }

    /// Daily room of `hub` on `day`. `None` when the hub is not on the board.
    fn room(&self, hub: Hub, day: Date) -> Option<Grams> {
        self.boards.in_force_or_first(day).get(hub)
    }

    /// Room of the hub that serves `origin` by `vehicle` on `day`. A hub that is not on the board has no room.
    fn room_for(&self, editions: &Schedule<Edition>, vehicle: Vehicle, origin: Depot, day: Date) -> Grams {
        self.hub_on(editions, vehicle, origin, day).and_then(|hub| self.room(hub, day)).unwrap_or_default()
    }

    /// The heaviest parcel that can be quoted on `day`: the room on that day, or the room it settles at if smaller.
    fn ceiling(&self, editions: &Schedule<Edition>, vehicle: Vehicle, origin: Depot, day: Date) -> Grams {
        self.room_for(editions, vehicle, origin, day).min(self.room_for(editions, vehicle, origin, self.settled))
    }
}

/** Stage `Priced → Quote`: TOO_HEAVY, the last check. Pure and independent of bookings, so quotes can be made in parallel and never go stale.

Heavier than the daily room of its hub on the order day, or than the room it settles at, is TOO_HEAVY. The second bound is what lets `book` end for any data. From `settled` on, the room is constant forever, so a parcel that fits it finds an empty day. The spec promises a hub never gets smaller (2.1), so on real data the settled room is never the smaller one and the answer is the spec's; on data that breaks the promise it is still an answer, not a hang.
*/
pub fn quote(hubs: &Hubs, editions: &Schedule<Edition>, priced: Priced) -> Result<Quote, Rejection> {
    if Grams::from(priced.chargeable) > hubs.ceiling(editions, priced.vehicle, priced.origin, priced.day) {
        return Err(Rejection::TooHeavy);
    }
    Ok(Quote(priced))
}

/** A priced order that fits its hub on the order day: valid, and ready to send on the earliest day with room. Only `quote` makes one, and it depends on no booking, so quotes can be made in parallel and never go stale.

Opaque: a private field, no methods. It goes into `book` and comes out as a `Booking`, so nothing can change the weight `book` takes capacity by. Not `Clone`: `book` consumes it, so one quote books at most once.
*/
#[derive(Debug)]
pub struct Quote(Priced);

/// Room taken per hub and day. Naive first-fit scan for now; the segment tree of DESIGN §9 replaces it behind the same `book`.
#[derive(Default)]
pub struct Ledger {
    taken: HashMap<(Hub, Date), Grams>,
}

/** Stage `Quote → Booking`: takes room on the first day the hub has it, in arrival order. Rejects nothing. Finds room for sure: the quote fits the room its hub settles at (`quote`), and from `settled` on there are endless days with that room.

Fails only with `OutOfCalendar`, a machine error, not a rejection: the pickup or promised day lies past year 9999. Both days are worked out before capacity is taken, so a failure leaves the ledger as it was.
*/
pub fn book(
    ledger: &mut Ledger,
    hubs: &Hubs,
    editions: &Schedule<Edition>,
    quote: Quote,
) -> Result<Booking, OutOfCalendar> {
    let Quote(Priced { lane, distance, vehicle, origin, day: order_day, chargeable, price, transit }) = quote;
    let Grams(g) = chargeable.into();
    let mut day = order_day;
    loop {
        if let Some(hub) = hubs.hub_on(editions, vehicle, origin, day) {
            let after = Grams(ledger.taken.get(&(hub, day)).map_or(0, |t| t.0).saturating_add(g));
            if after <= hubs.room_for(editions, vehicle, origin, day) {
                let promised = transit.after(day)?;
                ledger.taken.insert((hub, day), after);
                return Ok(Booking { lane, chargeable, price, distance, pickup: day, promised });
            }
        }
        day = calendar::next(day)?;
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

#[cfg(test)]
mod tests {
    use std::num::NonZeroU64;

    use time::macros::date;

    use super::*;
    use crate::calendar::Effective;
    use crate::edition::{Legacy, Wards2025};
    use crate::pricing::Parcel;
    use crate::{Days, Dong};

    /// The one depot, its own province, alone in its region. The redraw is far off, so it never moves the hub.
    fn alone() -> Schedule<Edition> {
        let regions = vec![RegionId::new(0)];
        let wards = Wards2025::new(vec![ProvinceId::new(0)], regions.clone());
        let editions = vec![
            Effective { from: Date::MIN, value: Edition::Legacy(Legacy::new(regions)) },
            Effective { from: date!(2030 - 01 - 01), value: Edition::Wards2025(wards) },
        ];
        Schedule::new(editions).unwrap()
    }

    /// Its motorbike hub has 60 kg a day from 06-26, then only 10 kg from 06-28: data that breaks the spec's promise that a hub never gets smaller.
    fn shrinking(editions: &Schedule<Edition>) -> Hubs {
        let board = |kg: u64| {
            let mut room = CapacityBoard::new(1, 1);
            room.set(Hub::Province(ProvinceId::new(0)), Grams(kg * 1000)).unwrap();
            room.set(Hub::Region(RegionId::new(0)), Grams(0)).unwrap();
            room
        };
        let boards = Schedule::new(vec![
            Effective { from: date!(2025 - 06 - 26), value: board(60) },
            Effective { from: date!(2025 - 06 - 28), value: board(10) },
        ])
        .unwrap();
        Hubs::new(boards, editions)
    }

    fn quoted(kg: u64, day: Date) -> Quote {
        Quote(Priced {
            lane: Lane::Local,
            distance: Distance::ByLane,
            vehicle: Vehicle::Motorbike,
            origin: Depot::new(0),
            day,
            chargeable: Parcel::WeightOnly(NonZeroU64::new(kg * 1000).unwrap()).chargeable(),
            price: Price { base: Dong(0), surcharge: Dong(0) },
            transit: Days(1),
        })
    }

    #[test]
    fn the_ceiling_is_the_room_it_settles_at_when_that_is_smaller() {
        let editions = alone();
        let hubs = shrinking(&editions);
        let ceiling = |day| hubs.ceiling(&editions, Vehicle::Motorbike, Depot::new(0), day);
        assert_eq!(ceiling(date!(2025 - 06 - 26)), Grams(10_000)); // 60 kg that day, but it settles at 10
        assert_eq!(ceiling(date!(2025 - 06 - 20)), Grams(10_000)); // before the first board: the first board covers it
    }

    #[test]
    fn booking_ends_even_when_the_room_shrinks() {
        let editions = alone();
        let (hubs, mut ledger) = (shrinking(&editions), Ledger::default());
        let pickups: Vec<Date> = (0..14)
            .map(|_| book(&mut ledger, &hubs, &editions, quoted(10, date!(2025 - 06 - 26))).unwrap().pickup)
            .collect();
        let on = |day| pickups.iter().filter(|&&d| d == day).count();
        assert_eq!((on(date!(2025 - 06 - 26)), on(date!(2025 - 06 - 27))), (6, 6)); // 60 kg a day
        assert_eq!((on(date!(2025 - 06 - 28)), on(date!(2025 - 06 - 29))), (1, 1)); // then 10 kg a day
    }
}
