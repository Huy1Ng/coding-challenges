//! Spec 2.3: which hub, whether the parcel fits it, and the first day it has room.

use std::collections::{BTreeSet, HashMap};
use std::fmt;

use time::Date;

use super::calendar::{self, OutOfCalendarError, Schedule};
use super::edition::{Edition, Grouping, ProvinceId, RegionId};
use super::geo::Depot;
use super::leg::Lane;
use super::pricing::{ChargeableGrams, Distance, Load, MoneyOverflowError, Price, Priced};
use super::{Days, Grams, Rejection, Vehicle};

/// A motorbike hub is a province, a truck hub is a region.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Hub {
    Province(ProvinceId),
    Region(RegionId),
}

/// One capacity board: the daily room of every hub on it. A hub not on it is not in the file on that day: retired by the merger, or a province that has no hub. No order may use it (spec 2.1).
#[derive(Default)]
pub struct CapacityBoard {
    room: HashMap<Hub, Grams>,
}

impl CapacityBoard {
    /// Puts `hub` on the board, or changes its room.
    pub fn set(&mut self, hub: Hub, room: Grams) {
        self.room.insert(hub, room);
    }

    fn has(&self, hub: Hub) -> bool {
        self.room.contains_key(&hub)
    }
}

/// An order whose hub is not on the board in force on `day`: the data folder breaks the spec's promise that orders only use hubs in the file (2.1). Not a rejection: no answer would be right, so the run stops.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HubNotOnBoardError {
    pub hub: Hub,
    pub day: Date,
}

impl fmt::Display for HubNotOnBoardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "hub {:?} is not on the capacity board on {} (spec 2.1: orders only use hubs in the file)",
            self.hub, self.day
        )
    }
}

impl std::error::Error for HubNotOnBoardError {}

/// From `day`, `depot` leaves the board: its hub was on the board the day before, and its hub from `day` (`hub`, the same or another after a redraw) is not. The boards break the spec's promise that each is complete (2.1).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BoardIncompleteError {
    pub depot: Depot,
    pub hub: Hub,
    pub day: Date,
}

impl fmt::Display for BoardIncompleteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { depot, hub, day } = self;
        write!(
            f,
            "from {day}, {depot:?} has no hub on the capacity board: {hub:?} is missing (spec 2.1: each board is complete)"
        )
    }
}

impl std::error::Error for BoardIncompleteError {}

/// Capacity boards: the room of every hub, by effective period. Which province or region a hub stands for on a day is the edition's; this holds only the room.
pub struct Hubs {
    boards: Schedule<CapacityBoard>,
    settled: Date, // the last day anything changes: from it, every hub's room is constant
}

impl Hubs {
    /** Checks the one promise `book` relies on: a depot whose hub is on the board stays on it, on every later day and by both vehicles, whatever hub a redraw moves it to. Only the days something changes need a look: the boards' and the editions'.

    So an order whose hub is on the board on its order day (checked by `quote`) finds its hub on the board on every day `book` scans.
    */
    pub fn new(
        boards: Schedule<CapacityBoard>,
        editions: &Schedule<Edition>,
        depots: impl Iterator<Item = Depot> + Clone,
    ) -> Result<Self, BoardIncompleteError> {
        let settled = boards.last_start().max(editions.last_start());
        let hubs = Hubs { boards, settled };
        let days: BTreeSet<Date> = hubs.boards.starts().chain(editions.starts()).collect();
        for (&before, &day) in days.iter().zip(days.iter().skip(1)) {
            for depot in depots.clone() {
                for vehicle in [Vehicle::Motorbike, Vehicle::Truck] {
                    let was_on = hubs.boards.on(before).has(hubs.hub_on(editions, vehicle, depot, before));
                    let hub = hubs.hub_on(editions, vehicle, depot, day);
                    if was_on && !hubs.boards.on(day).has(hub) {
                        return Err(BoardIncompleteError { depot, hub, day });
                    }
                }
            }
        }
        Ok(hubs)
    }

    /// Hubs follow provinces: the hub is the province, or its region, that the origin depot is in on `day`. So from a redraw an order uses the new province's hub, even when the order itself is older.
    fn hub_on(&self, editions: &Schedule<Edition>, vehicle: Vehicle, origin: Depot, day: Date) -> Hub {
        let place = editions.on(day).place(origin);
        match vehicle {
            Vehicle::Motorbike => Hub::Province(place.province),
            Vehicle::Truck => Hub::Region(place.region),
        }
    }

    /// Daily room of `hub` on `day`. Indexes the board: only for the hub of an order `quote` found on the board, which `new` keeps on it on every later day. A miss is a bug, and panics.
    fn room(&self, hub: Hub, day: Date) -> Grams {
        self.boards.on(day).room[&hub]
    }

    /// The heaviest parcel that can be quoted on `day`: the room of its hub on that day, or the room it settles at if smaller. Fails when the hub is not on the board on `day`.
    fn ceiling(
        &self,
        editions: &Schedule<Edition>,
        vehicle: Vehicle,
        origin: Depot,
        day: Date,
    ) -> Result<Grams, HubNotOnBoardError> {
        let hub = self.hub_on(editions, vehicle, origin, day);
        let Some(&room) = self.boards.on(day).room.get(&hub) else {
            return Err(HubNotOnBoardError { hub, day });
        };
        let settled = self.settled.max(day); // the board in force from `settled` on, and on `day` if that is later
        Ok(room.min(self.room(self.hub_on(editions, vehicle, origin, settled), settled)))
    }
}

/// Why `quote` made no quote: TOO_HEAVY (an output line), or a hub not on the board or a price past `u64::MAX` (the run stops).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotQuoted {
    Rejected(Rejection),
    HubNotOnBoard(HubNotOnBoardError),
    MoneyOverflow(MoneyOverflowError),
}

/** Stage `Priced → Quote`: TOO_HEAVY, the last check. Pure and independent of bookings, so quotes can be made in parallel and never go stale.

In this order, so a fatal error is never hidden behind a rejection and a rejection never behind an error that would not matter: the hub must be on the board (else the run stops); a parcel past every room, or heavier than the daily room of its hub on the order day or than the room it settles at, is TOO_HEAVY; only a parcel that fits needs its price, and a price that overflowed stops the run. The settled bound is what lets `book` end for any data. From `settled` on, the room is constant forever, so a parcel that fits it finds an empty day. The spec promises a hub never gets smaller (2.1), so on real data the settled room is never the smaller one and the answer is the spec's; on data that breaks the promise it is still an answer, not a hang.
*/
pub fn quote(hubs: &Hubs, editions: &Schedule<Edition>, priced: Priced) -> Result<Quote, NotQuoted> {
    let Priced { lane, distance, vehicle, origin, day, load, transit, extra_days } = priced;
    let ceiling = hubs.ceiling(editions, vehicle, origin, day).map_err(NotQuoted::HubNotOnBoard)?;
    let Load::Charged { chargeable, price } = load else {
        return Err(NotQuoted::Rejected(Rejection::TooHeavy)); // past every room
    };
    if Grams::from(chargeable) > ceiling {
        return Err(NotQuoted::Rejected(Rejection::TooHeavy));
    }
    let price = price.map_err(NotQuoted::MoneyOverflow)?;
    Ok(Quote { lane, distance, vehicle, origin, day, chargeable, price, transit, extra_days })
}

/** A priced order that fits its hub on the order day: valid, priced, and ready to send on the earliest day with room. Only `quote` makes one, and it depends on no booking, so quotes can be made in parallel and never go stale.

Opaque: private fields, no methods. It goes into `book` and comes out as a `Booking`, so nothing can change the weight `book` takes capacity by. Not `Clone`: `book` consumes it, so one quote books at most once.
*/
#[derive(Debug)]
pub struct Quote {
    lane: Lane,
    distance: Distance,
    vehicle: Vehicle,
    origin: Depot,
    day: Date,
    chargeable: ChargeableGrams,
    price: Price,
    transit: Days,
    extra_days: Days,
}

/// Room taken per hub and day. Naive first-fit scan for now; the segment tree of DESIGN §9 replaces it behind the same `book`.
#[derive(Default)]
pub struct Ledger {
    taken: HashMap<(Hub, Date), Grams>,
}

/** Stage `Quote → Booking`: takes room on the first day the hub has it, in arrival order. Rejects nothing. Finds room for sure: the quote fits the room its hub settles at (`quote`), and from `settled` on there are endless days with that room.

Fails only with `OutOfCalendarError`, a machine error, not a rejection: the pickup or promised day lies past year 9999. Both days are worked out before capacity is taken, so a failure leaves the ledger as it was.
*/
pub fn book(
    ledger: &mut Ledger,
    hubs: &Hubs,
    editions: &Schedule<Edition>,
    quote: Quote,
) -> Result<Booking, OutOfCalendarError> {
    let Quote { lane, distance, vehicle, origin, day: order_day, chargeable, price, transit, extra_days } = quote;
    let Grams(g) = chargeable.into();
    let mut day = order_day;
    loop {
        let hub = hubs.hub_on(editions, vehicle, origin, day);
        let Grams(taken) = ledger.taken.get(&(hub, day)).copied().unwrap_or_default(); // nothing taken yet: 0
        let Grams(room) = hubs.room(hub, day);
        // A sum past `u64::MAX` is past every room: that day has no room for it, exactly.
        if let Some(after) = taken.checked_add(g).filter(|&after| after <= room) {
            let promised = extra_days.after(transit.after(day)?)?;
            ledger.taken.insert((hub, day), Grams(after));
            return Ok(Booking { lane, chargeable, price, distance, pickup: day, promised });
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
    use std::collections::BTreeMap;
    use std::num::NonZeroU128;

    use time::macros::date;

    use super::*;
    use crate::edition::{Legacy, Place, Wards2025};
    use crate::pricing::{Chargeable, Parcel, Whole};
    use crate::{Days, Dong};

    fn province() -> ProvinceId {
        ProvinceId::new(0).unwrap()
    }

    fn region() -> RegionId {
        RegionId::new(0).unwrap()
    }

    /// The one depot, its own province, alone in its region. The redraw is far off, so it never moves the hub.
    fn alone() -> Schedule<Edition> {
        let places = || vec![Place { province: province(), region: region() }];
        let wards = Edition::Wards2025(Wards2025::new(places()));
        Schedule::new(Edition::Legacy(Legacy::new(places())), BTreeMap::from([(date!(2030 - 01 - 01), wards)]))
    }

    fn depot() -> Depot {
        Depot::new(0).unwrap()
    }

    /// A board with these hubs on it.
    fn board(hubs: &[(Hub, u64)]) -> CapacityBoard {
        let mut room = CapacityBoard::default();
        hubs.iter().for_each(|&(hub, kg)| room.set(hub, Grams(kg * 1000)));
        room
    }

    /// Its motorbike hub has 60 kg a day, then only 10 kg from 06-28: data that breaks the spec's promise that a hub never gets smaller.
    fn shrinking(editions: &Schedule<Edition>) -> Hubs {
        let truck = (Hub::Region(region()), 0);
        let (wide, narrow) =
            (board(&[(Hub::Province(province()), 60), truck]), board(&[(Hub::Province(province()), 10), truck]));
        let boards = Schedule::new(wide, BTreeMap::from([(date!(2025 - 06 - 28), narrow)])); // the first board also covers the days before it
        Hubs::new(boards, editions, std::iter::once(depot())).unwrap()
    }

    fn priced_as(load: Load, day: Date) -> Priced {
        let (lane, distance, vehicle, origin) = (Lane::Local, Distance::ByLane, Vehicle::Motorbike, depot());
        Priced { lane, distance, vehicle, origin, day, load, transit: Days(1), extra_days: Days(0) }
    }

    fn charged(grams: u64) -> ChargeableGrams {
        let Chargeable::Grams(g) =
            Parcel::WeightOnly(Whole::Exact(NonZeroU128::new(grams.into()).unwrap())).chargeable()
        else {
            panic!("{grams} g fits")
        };
        g
    }

    fn priced(kg: u64, day: Date) -> Priced {
        let price = Price::new(Dong(0), Dong(0));
        priced_as(Load::Charged { chargeable: charged(kg * 1000), price }, day)
    }

    fn quoted(grams: u64, day: Date) -> Quote {
        let (lane, distance, vehicle, origin, price) =
            (Lane::Local, Distance::ByLane, Vehicle::Motorbike, depot(), Price::new(Dong(0), Dong(0)).unwrap());
        let (chargeable, transit, extra_days) = (charged(grams), Days(1), Days(0));
        Quote { lane, distance, vehicle, origin, day, chargeable, price, transit, extra_days }
    }

    #[test]
    fn the_ceiling_is_the_room_it_settles_at_when_that_is_smaller() {
        let editions = alone();
        let hubs = shrinking(&editions);
        let ceiling = |day| hubs.ceiling(&editions, Vehicle::Motorbike, depot(), day);
        assert_eq!(ceiling(date!(2025 - 06 - 26)), Ok(Grams(10_000))); // 60 kg that day, but it settles at 10
        assert_eq!(ceiling(date!(2025 - 06 - 20)), Ok(Grams(10_000))); // before the first board: the first board covers it
    }

    #[test]
    fn booking_ends_even_when_the_room_shrinks() {
        let editions = alone();
        let (hubs, mut ledger) = (shrinking(&editions), Ledger::default());
        let pickups: Vec<Date> = (0..14)
            .map(|_| book(&mut ledger, &hubs, &editions, quoted(10_000, date!(2025 - 06 - 26))).unwrap().pickup)
            .collect();
        let on = |day| pickups.iter().filter(|&&d| d == day).count();
        assert_eq!((on(date!(2025 - 06 - 26)), on(date!(2025 - 06 - 27))), (6, 6)); // 60 kg a day
        assert_eq!((on(date!(2025 - 06 - 28)), on(date!(2025 - 06 - 29))), (1, 1)); // then 10 kg a day
    }

    #[test]
    fn an_order_from_a_hub_not_on_the_board_is_fatal_not_too_heavy() {
        let editions = alone();
        let only_trucks = Schedule::new(board(&[(Hub::Region(region()), 500)]), BTreeMap::new());
        let hubs = Hubs::new(only_trucks, &editions, std::iter::once(depot())).unwrap(); // never on the board, so never leaves it
        let day = date!(2025 - 06 - 26);
        let not_on_board = HubNotOnBoardError { hub: Hub::Province(province()), day };
        assert_eq!(quote(&hubs, &editions, priced(1, day)).err(), Some(NotQuoted::HubNotOnBoard(not_on_board)));
    }

    #[test]
    fn past_every_room_is_too_heavy_and_an_overflowing_price_is_fatal_only_if_it_fits() {
        let editions = alone();
        let hubs = shrinking(&editions);
        let day = date!(2025 - 06 - 26);
        let too_heavy = Some(NotQuoted::Rejected(Rejection::TooHeavy));
        assert_eq!(quote(&hubs, &editions, priced_as(Load::BeyondAnyHub, day)).err(), too_heavy);
        let overflowing = |g| Load::Charged { chargeable: charged(g), price: Err(MoneyOverflowError) };
        assert_eq!(quote(&hubs, &editions, priced_as(overflowing(20_000), day)).err(), too_heavy); // heavier than 10 kg: the price does not matter
        let fatal = Some(NotQuoted::MoneyOverflow(MoneyOverflowError));
        assert_eq!(quote(&hubs, &editions, priced_as(overflowing(5_000), day)).err(), fatal);
    }

    #[test]
    fn a_sum_past_u64_does_not_fit_even_a_room_of_u64_max() {
        let editions = alone();
        let full = (Hub::Province(province()), u64::MAX);
        let mut endless = CapacityBoard::default();
        endless.set(full.0, Grams(full.1));
        endless.set(Hub::Region(region()), Grams(0));
        let hubs = Hubs::new(Schedule::new(endless, BTreeMap::new()), &editions, std::iter::once(depot())).unwrap();
        let mut ledger = Ledger::default();
        let day = date!(2025 - 06 - 26);
        let pickup = |ledger: &mut Ledger| book(ledger, &hubs, &editions, quoted(u64::MAX - 1, day)).unwrap().pickup;
        assert_eq!(pickup(&mut ledger), day);
        assert_eq!(pickup(&mut ledger), date!(2025 - 06 - 27)); // saturating would have put both on 06-26
    }

    #[test]
    fn a_hub_that_leaves_a_later_board_stops_the_load() {
        let editions = alone();
        let truck = (Hub::Region(region()), 500);
        let first = board(&[(Hub::Province(province()), 60), truck]);
        let boards = Schedule::new(first, BTreeMap::from([(date!(2025 - 06 - 28), board(&[truck]))]));
        let leaves =
            BoardIncompleteError { depot: depot(), hub: Hub::Province(province()), day: date!(2025 - 06 - 28) };
        assert_eq!(Hubs::new(boards, &editions, std::iter::once(depot())).err(), Some(leaves));
    }
}
