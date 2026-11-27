//! Spec 2.3: whose room an order takes, whether the parcel fits it, and the first day it has room.
//!
//! There is no hub type. The spec defines a motorbike hub as a province and a truck hub as a region (2.1), so an order takes the room of its origin's province, or of its region, in the edition in force on the day.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::hash::Hash;

use time::Date;

use super::calendar::{self, OutOfCalendarError, Schedule};
use super::edition::{Edition, Grouping, Place, ProvinceId, RegionId};
use super::geo::Depot;
use super::leg::Lane;
use super::pricing::{ChargeableGrams, Distance, MoneyOverflowError, Price, Priced};
use super::{Days, Grams, Rejection, Vehicle};

/// One capacity board, as capacity.json has it: the daily room of each province on it (motorbike) and of each region on it (truck). One not on it is not in the file on that day: retired by the merger, or a province with no hub. No order may use it (spec 2.1).
#[derive(Clone, Debug)]
pub struct CapacityBoard {
    motorbike: HashMap<ProvinceId, Grams>,
    truck: HashMap<RegionId, Grams>,
}

impl CapacityBoard {
    pub fn new(motorbike: HashMap<ProvinceId, Grams>, truck: HashMap<RegionId, Grams>) -> Self {
        CapacityBoard { motorbike, truck }
    }
}

/// An id a board keeps room under: a province for motorbikes, a region for trucks.
trait RoomKey: Copy + Eq + Hash {
    /// The one a depot at `place` takes room from.
    fn of(place: Place) -> Self;
    /// The board's column for it.
    fn rooms(board: &CapacityBoard) -> &HashMap<Self, Grams>;
}

impl RoomKey for ProvinceId {
    fn of(place: Place) -> Self {
        place.province
    }
    fn rooms(board: &CapacityBoard) -> &HashMap<Self, Grams> {
        &board.motorbike
    }
}

impl RoomKey for RegionId {
    fn of(place: Place) -> Self {
        place.region
    }
    fn rooms(board: &CapacityBoard) -> &HashMap<Self, Grams> {
        &board.truck
    }
}

/** On `day`, the board in force has no room for the province (motorbike) or region (truck) that `depot` takes room from: the one `place` names. Not a rejection: the data folder breaks a promise of spec 2.1, so no answer would be right.

At load (`Capacity::new`), the depot had room the period before, so the board is not complete. In a run (`quote`), an order uses it, but orders only use hubs in the file.
*/
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OffBoardError {
    pub depot: Depot,
    pub place: Place,
    pub vehicle: Vehicle,
    pub day: Date,
}

impl fmt::Display for OffBoardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { depot, place, vehicle, day } = self;
        write!(f, "on {day}, {depot:?} has no {vehicle:?} room on the capacity board ({place:?}; spec 2.1)")
    }
}

impl std::error::Error for OffBoardError {}

/// A span in which neither the edition nor the board changes.
#[derive(Debug)]
struct Period {
    edition: Edition,
    board: CapacityBoard,
}

impl Period {
    fn key<K: RoomKey>(&self, origin: Depot) -> K {
        K::of(self.edition.place(origin))
    }

    /// The room `origin` takes from, if it is on the board.
    fn get<K: RoomKey>(&self, origin: Depot) -> Option<Grams> {
        K::rooms(&self.board).get(&self.key::<K>(origin)).copied()
    }

    /// Indexes the board: only for an origin `Capacity::new` keeps on it. A miss is a bug, and panics.
    fn room<K: RoomKey>(&self, origin: Depot) -> Grams {
        K::rooms(&self.board)[&self.key::<K>(origin)]
    }

    fn has(&self, vehicle: Vehicle, origin: Depot) -> bool {
        match vehicle {
            Vehicle::Motorbike => self.get::<ProvinceId>(origin).is_some(),
            Vehicle::Truck => self.get::<RegionId>(origin).is_some(),
        }
    }
}

/// Where each depot sits and how much room it has, by period: the editions and the capacity boards, merged once. So no lookup asks for an edition the boards were not checked against.
pub struct Capacity {
    periods: Schedule<Period>, // from its last start on, nothing changes: every room is constant
}

impl Capacity {
    /** One period per day a board or an edition changes. Then checks the one promise `book` relies on: a depot with room keeps it, on every later day and by both vehicles, whatever province or region a redraw moves it to.

    So an order with room on its order day (checked by `quote`) has room on every day `book` scans.
    */
    pub fn new(boards: Schedule<CapacityBoard>, editions: &Schedule<Edition>) -> Result<Self, OffBoardError> {
        let days: BTreeSet<Date> = boards.starts().chain(editions.starts()).collect();
        let period = |day| Period { edition: editions.on(day).clone(), board: boards.on(day).clone() };
        let later = days.iter().filter(|&&day| day != Date::MIN).map(|&day| (day, period(day))).collect();
        let periods = Schedule::new(period(Date::MIN), later); // `starts` begins at `Date::MIN`: the first period
        for (&before, &day) in days.iter().zip(days.iter().skip(1)) {
            let (was, now) = (periods.on(before), periods.on(day));
            for depot in now.edition.depots() {
                for vehicle in [Vehicle::Motorbike, Vehicle::Truck] {
                    if was.has(vehicle, depot) && !now.has(vehicle, depot) {
                        return Err(OffBoardError { depot, place: now.edition.place(depot), vehicle, day });
                    }
                }
            }
        }
        Ok(Capacity { periods })
    }

    /// The heaviest parcel `vehicle` can carry from `origin` on `day`: its room that day, or the room it settles at if smaller. Fails when it has no room on the board that day.
    fn ceiling(&self, vehicle: Vehicle, origin: Depot, day: Date) -> Result<Grams, OffBoardError> {
        let ceiling = match vehicle {
            Vehicle::Motorbike => self.ceiling_of::<ProvinceId>(origin, day),
            Vehicle::Truck => self.ceiling_of::<RegionId>(origin, day),
        };
        ceiling.ok_or_else(|| OffBoardError {
            depot: origin,
            place: self.periods.on(day).edition.place(origin),
            vehicle,
            day,
        })
    }

    fn ceiling_of<K: RoomKey>(&self, origin: Depot, day: Date) -> Option<Grams> {
        let room = self.periods.on(day).get::<K>(origin)?;
        let settled = self.periods.on(self.periods.last_start()); // the last period: in force from its start on, so on `day` too if that is later
        Some(room.min(settled.room::<K>(origin)))
    }
}

/// Why `quote` made no quote: TOO_HEAVY (an output line), or no room on the board or a price past `u64::MAX` (the run stops).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotQuoted {
    Rejected(Rejection),
    OffBoard(OffBoardError),
    MoneyOverflow(MoneyOverflowError),
}

/** Stage `Priced → Quote`: TOO_HEAVY, the last check. Pure and independent of bookings, so quotes can be made in parallel and never go stale.

In this order, so a fatal error is never hidden behind a rejection and a rejection never behind an error that would not matter: the origin must have room on the board (else the run stops); a parcel heavier than its daily room on the order day or than the room it settles at, is TOO_HEAVY; only a parcel that fits needs its price, and a price that overflowed stops the run. The settled bound is what lets `book` end for any data. From the last period on, the room is constant forever, so a parcel that fits it finds an empty day. The spec promises a hub never gets smaller (2.1), so on real data the settled room is never the smaller one and the answer is the spec's; on data that breaks the promise it is still an answer, not a hang.
*/
pub fn quote(capacity: &Capacity, priced: Priced) -> Result<Quote, NotQuoted> {
    let Priced { lane, distance, vehicle, origin, day, chargeable, price, transit, extra_days } = priced;
    let ceiling = capacity.ceiling(vehicle, origin, day).map_err(NotQuoted::OffBoard)?;
    if Grams::from(chargeable) > ceiling {
        return Err(NotQuoted::Rejected(Rejection::TooHeavy));
    }
    let price = price.map_err(NotQuoted::MoneyOverflow)?;
    Ok(Quote { lane, distance, vehicle, origin, day, chargeable, price, transit, extra_days })
}

/** A priced order that fits its room on the order day: valid, priced, and ready to send on the earliest day with room. Only `quote` makes one, and it depends on no booking, so quotes can be made in parallel and never go stale.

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

/// Room taken per province and day (motorbike) and per region and day (truck). Naive first-fit scan for now; the segment tree of DESIGN §9 replaces it behind the same `book`.
#[derive(Default)]
pub struct Ledger {
    motorbike: Taken<ProvinceId>,
    truck: Taken<RegionId>,
}

struct Taken<K>(HashMap<(K, Date), Grams>);

impl<K> Default for Taken<K> {
    fn default() -> Self {
        Taken(HashMap::new())
    }
}

impl<K: RoomKey> Taken<K> {
    /// Takes `g` on the first day from `from` on whose room has it left, once `promise` has given that day's promised day: a failure takes nothing. Returns the pickup and the promised day.
    fn take(
        &mut self,
        capacity: &Capacity,
        origin: Depot,
        Grams(g): Grams,
        from: Date,
        promise: impl Fn(Date) -> Result<Date, OutOfCalendarError>,
    ) -> Result<(Date, Date), OutOfCalendarError> {
        let mut day = from;
        loop {
            let period = capacity.periods.on(day);
            let at = (period.key::<K>(origin), day);
            let Grams(taken) = self.0.get(&at).copied().unwrap_or_default(); // nothing taken yet: 0
            let Grams(room) = period.room::<K>(origin);
            // A sum past `u64::MAX` is past every room: that day has no room for it, exactly.
            if let Some(after) = taken.checked_add(g).filter(|&after| after <= room) {
                let promised = promise(day)?;
                self.0.insert(at, Grams(after));
                return Ok((day, promised));
            }
            day = calendar::next(day)?;
        }
    }
}

/** Stage `Quote → Booking`: takes room on the first day the origin's province (motorbike) or region (truck) has it, in arrival order. Rejects nothing. Finds room for sure: the quote fits the room it settles at (`quote`), and from the last period on there are endless days with that room.

Fails only with `OutOfCalendarError`, a machine error, not a rejection: the pickup or promised day lies past year 9999. Both days are worked out before capacity is taken, so a failure leaves the ledger as it was.
*/
pub fn book(ledger: &mut Ledger, capacity: &Capacity, quote: Quote) -> Result<Booking, OutOfCalendarError> {
    let Quote { lane, distance, vehicle, origin, day, chargeable, price, transit, extra_days } = quote;
    let promise = |pickup| extra_days.after(transit.after(pickup)?);
    let g = chargeable.into();
    let (pickup, promised) = match vehicle {
        Vehicle::Motorbike => ledger.motorbike.take(capacity, origin, g, day, promise)?,
        Vehicle::Truck => ledger.truck.take(capacity, origin, g, day, promise)?,
    };
    Ok(Booking { lane, chargeable, price, distance, pickup, promised })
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
    use std::num::NonZeroU64;

    use time::macros::date;

    use super::*;
    use crate::edition::{Legacy, Place, Wards2025};
    use crate::pricing::Parcel;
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

    /// A board with the province's room (none: not on it) and the region's, in grams.
    fn board(province_g: Option<u64>, region_g: u64) -> CapacityBoard {
        let motorbike = province_g.map(|g| (province(), Grams(g))).into_iter().collect();
        CapacityBoard::new(motorbike, HashMap::from([(region(), Grams(region_g))]))
    }

    /// Its province has 60 kg a day, then only 10 kg from 06-28: data that breaks the spec's promise that a hub never gets smaller.
    fn shrinking() -> Capacity {
        let (wide, narrow) = (board(Some(60_000), 0), board(Some(10_000), 0));
        let boards = Schedule::new(wide, BTreeMap::from([(date!(2025 - 06 - 28), narrow)])); // the first board also covers the days before it
        Capacity::new(boards, &alone()).unwrap()
    }

    fn priced_as(grams: u64, price: Result<Price, MoneyOverflowError>, day: Date) -> Priced {
        let (lane, distance, vehicle, origin, chargeable) =
            (Lane::Local, Distance::ByLane, Vehicle::Motorbike, depot(), charged(grams));
        Priced { lane, distance, vehicle, origin, day, chargeable, price, transit: Days(1), extra_days: Days(0) }
    }

    fn charged(grams: u64) -> ChargeableGrams {
        Parcel::WeightOnly(NonZeroU64::new(grams).unwrap()).chargeable().unwrap()
    }

    fn priced(kg: u64, day: Date) -> Priced {
        priced_as(kg * 1000, Price::new(Dong(0), Dong(0)), day)
    }

    fn quoted(grams: u64, day: Date) -> Quote {
        let (lane, distance, vehicle, origin, price) =
            (Lane::Local, Distance::ByLane, Vehicle::Motorbike, depot(), Price::new(Dong(0), Dong(0)).unwrap());
        let (chargeable, transit, extra_days) = (charged(grams), Days(1), Days(0));
        Quote { lane, distance, vehicle, origin, day, chargeable, price, transit, extra_days }
    }

    #[test]
    fn the_ceiling_is_the_room_it_settles_at_when_that_is_smaller() {
        let capacity = shrinking();
        let ceiling = |day| capacity.ceiling(Vehicle::Motorbike, depot(), day);
        assert_eq!(ceiling(date!(2025 - 06 - 26)), Ok(Grams(10_000))); // 60 kg that day, but it settles at 10
        assert_eq!(ceiling(date!(2025 - 06 - 20)), Ok(Grams(10_000))); // before the first board: the first board covers it
    }

    #[test]
    fn booking_ends_even_when_the_room_shrinks() {
        let (capacity, mut ledger) = (shrinking(), Ledger::default());
        let pickups: Vec<Date> = (0..14)
            .map(|_| book(&mut ledger, &capacity, quoted(10_000, date!(2025 - 06 - 26))).unwrap().pickup)
            .collect();
        let on = |day| pickups.iter().filter(|&&d| d == day).count();
        assert_eq!((on(date!(2025 - 06 - 26)), on(date!(2025 - 06 - 27))), (6, 6)); // 60 kg a day
        assert_eq!((on(date!(2025 - 06 - 28)), on(date!(2025 - 06 - 29))), (1, 1)); // then 10 kg a day
    }

    #[test]
    fn an_order_from_a_province_not_on_the_board_is_fatal_not_too_heavy() {
        let only_trucks = Schedule::new(board(None, 500_000), BTreeMap::new());
        let capacity = Capacity::new(only_trucks, &alone()).unwrap(); // never on the board, so never leaves it
        let day = date!(2025 - 06 - 26);
        let place = Place { province: province(), region: region() };
        let off = OffBoardError { depot: depot(), place, vehicle: Vehicle::Motorbike, day };
        assert_eq!(quote(&capacity, priced(1, day)).err(), Some(NotQuoted::OffBoard(off)));
    }

    #[test]
    fn an_overflowing_price_is_fatal_only_if_it_fits() {
        let capacity = shrinking();
        let day = date!(2025 - 06 - 26);
        let too_heavy = Some(NotQuoted::Rejected(Rejection::TooHeavy));
        let overflowing = |g| priced_as(g, Err(MoneyOverflowError), day);
        assert_eq!(quote(&capacity, overflowing(20_000)).err(), too_heavy); // heavier than 10 kg: the price does not matter
        let fatal = Some(NotQuoted::MoneyOverflow(MoneyOverflowError));
        assert_eq!(quote(&capacity, overflowing(5_000)).err(), fatal);
    }

    #[test]
    fn a_sum_past_u64_does_not_fit_even_a_room_of_u64_max() {
        let endless = Schedule::new(board(Some(u64::MAX), 0), BTreeMap::new());
        let capacity = Capacity::new(endless, &alone()).unwrap();
        let mut ledger = Ledger::default();
        let day = date!(2025 - 06 - 26);
        let pickup = |ledger: &mut Ledger| book(ledger, &capacity, quoted(u64::MAX - 1, day)).unwrap().pickup;
        assert_eq!(pickup(&mut ledger), day);
        assert_eq!(pickup(&mut ledger), date!(2025 - 06 - 27)); // saturating would have put both on 06-26
    }

    #[test]
    fn a_province_that_leaves_a_later_board_stops_the_load() {
        let boards = Schedule::new(
            board(Some(60_000), 500_000),
            BTreeMap::from([(date!(2025 - 06 - 28), board(None, 500_000))]),
        );
        let place = Place { province: province(), region: region() };
        let leaves = OffBoardError { depot: depot(), place, vehicle: Vehicle::Motorbike, day: date!(2025 - 06 - 28) };
        assert_eq!(Capacity::new(boards, &alone()).err(), Some(leaves));
    }
}
