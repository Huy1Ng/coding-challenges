//! Spec 2.3: whose room an order takes, whether the parcel fits it, and the first day it has room.
//!
//! There is no hub type. The spec defines a motorbike hub as a province and a truck hub as a region (2.1), so an order takes the room of its origin's province, or of its region: the depot's legacy place before the merger, its current place from it on.

use std::collections::{BTreeSet, HashMap};
use std::fmt;

use time::Date;

use super::calendar::{self, OutOfCalendarError, Schedule};
use super::geo::{Addressing, Depot, Place, ProvinceId, RegionId};
use super::leg::Lane;
use super::pricing::{ChargeableGrams, Distance, Price, Priced};
use super::{Days, Grams, Rejection, Vehicle};

/// One capacity board, as capacity.json has it: the daily room of each province on it (motorbike) and of each region on it (truck). One not on it is not in the file on that day: retired by the merger, or a province with no motorbike capacity. No order may use it (spec 2.1).
#[derive(Clone, Debug)]
pub struct CapacityBoard {
    motorbike: HashMap<ProvinceId, Grams>,
    truck: HashMap<RegionId, Grams>,
}

impl CapacityBoard {
    pub fn new(motorbike: HashMap<ProvinceId, Grams>, truck: HashMap<RegionId, Grams>) -> Self {
        CapacityBoard { motorbike, truck }
    }

    /// The daily room of `of`; `None` when it is not on this board.
    fn get(&self, of: CapacityOf) -> Option<Grams> {
        match of {
            CapacityOf::Province(p) => self.motorbike.get(&p),
            CapacityOf::Region(r) => self.truck.get(&r),
        }
        .copied()
    }

    /// Indexes the board: only for one `Capacity::new` keeps on it. A miss is a bug, and panics.
    fn room(&self, of: CapacityOf) -> Grams {
        match of {
            CapacityOf::Province(p) => self.motorbike[&p],
            CapacityOf::Region(r) => self.truck[&r],
        }
    }
}

/// Whose capacity an order takes: its origin's province (motorbike) or region (truck). The same value on both sides of the merger, so the ledger runs straight across it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CapacityOf {
    Province(ProvinceId),
    Region(RegionId),
}

/** On `day`, the board in force has no room for the province (motorbike) or region (truck) that `depot` takes room from: the one `place` names. Not a rejection: the data folder breaks a promise of spec 2.1, so no answer would be right.

At load (`Capacity::new`), the depot had room the period before, so the board is not complete. In a run (`fit`), an order comes from it, but orders only come from provinces and regions in the file.
*/
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NoCapacityError {
    pub depot: Depot,
    pub place: Place,
    pub vehicle: Vehicle,
    pub day: Date,
}

impl fmt::Display for NoCapacityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { depot, place, vehicle, day } = self;
        write!(f, "on {day}, {depot:?} has no {vehicle:?} room on the capacity board ({place:?}; spec 2.1)")
    }
}

impl std::error::Error for NoCapacityError {}

/// A span in which neither the board nor the side of the merger changes.
#[derive(Debug)]
struct Period {
    addressing: Addressing,
    board: CapacityBoard,
}

impl Period {
    fn place(&self, origin: Depot) -> Place {
        self.addressing.place(origin)
    }

    /// Whose capacity `vehicle` takes from `origin` in this period, and its daily room (`None`: not on the board).
    fn on(&self, vehicle: Vehicle, origin: Depot) -> (CapacityOf, Option<Grams>) {
        let place = self.place(origin);
        let of = match vehicle {
            Vehicle::Motorbike => CapacityOf::Province(place.province),
            Vehicle::Truck => CapacityOf::Region(place.region),
        };
        (of, self.board.get(of))
    }

    /// Like `on`, for an origin `Capacity::new` keeps on the board. A miss is a bug, and panics.
    fn room(&self, vehicle: Vehicle, origin: Depot) -> (CapacityOf, Grams) {
        let (of, _) = self.on(vehicle, origin);
        (of, self.board.room(of))
    }
}

/// How much room each province and region has, by period: the capacity boards and the merger, merged once. So no lookup asks for a place the boards were not checked against.
pub struct Capacity {
    periods: Schedule<Period>, // from its last start on, nothing changes: every room is constant
}

impl Capacity {
    /** One period per day a board changes, and one from the merger. Then checks the one promise `book` relies on: each of `depots` with room keeps it, on every later day and by both vehicles, whatever province or region the merger moves it to.

    So an order with room on its order day (checked by `fit`) has room on every day `book` scans.
    */
    pub fn new(
        boards: Schedule<CapacityBoard>,
        addressing: &Schedule<Addressing>,
        depots: &[Depot],
    ) -> Result<Self, NoCapacityError> {
        let days: BTreeSet<Date> = boards.starts().chain(addressing.starts()).collect();
        let period = |day| Period { addressing: *addressing.on(day), board: boards.on(day).clone() };
        let later = days.iter().filter(|&&day| day != Date::MIN).map(|&day| (day, period(day))).collect();
        let periods = Schedule::new(period(Date::MIN), later); // `starts` begins at `Date::MIN`: the first period
        for (&before, &day) in days.iter().zip(days.iter().skip(1)) {
            let (was, now) = (periods.on(before), periods.on(day));
            for &depot in depots {
                for vehicle in [Vehicle::Motorbike, Vehicle::Truck] {
                    if was.on(vehicle, depot).1.is_some() && now.on(vehicle, depot).1.is_none() {
                        return Err(NoCapacityError { depot, place: now.place(depot), vehicle, day });
                    }
                }
            }
        }
        Ok(Capacity { periods })
    }

    /// On `day`: whose capacity `vehicle` takes from `origin`, and its daily room (`None`: not on the board). The one question `fit` and `book` ask; the merger is only a period boundary to it.
    fn on(&self, vehicle: Vehicle, origin: Depot, day: Date) -> (CapacityOf, Option<Grams>) {
        self.periods.on(day).on(vehicle, origin)
    }

    /// Like `on`, for an origin `new` keeps on the board from `day` on: one with room on an earlier day. A miss is a bug, and panics.
    fn room(&self, vehicle: Vehicle, origin: Depot, day: Date) -> (CapacityOf, Grams) {
        self.periods.on(day).room(vehicle, origin)
    }

    /// The heaviest parcel `vehicle` can carry from `origin` on `day`: its room that day, or the room it settles at if smaller. Fails when it has no room on the board that day.
    fn ceiling(&self, vehicle: Vehicle, origin: Depot, day: Date) -> Result<Grams, NoCapacityError> {
        let (_, room) = self.on(vehicle, origin, day);
        let room = room.ok_or_else(|| NoCapacityError {
            depot: origin,
            place: self.periods.on(day).place(origin),
            vehicle,
            day,
        })?;
        let (_, settled) = self.room(vehicle, origin, self.periods.last_start()); // the last period: in force from its start on, so on `day` too if that is later; `new` keeps room the origin has on `day`
        Ok(room.min(settled))
    }
}

/// Why `fit` made no `Fitted`: TOO_HEAVY (an output line), or no capacity on the board (the run stops).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotFitted {
    Rejected(Rejection),
    NoCapacity(NoCapacityError),
}

/** Stage `Priced → Fitted`: TOO_HEAVY, the last check. Pure and independent of bookings, so fits can be worked out in parallel and never go stale.

In this order, so a fatal error is never hidden behind a rejection: the origin must have capacity on the board (else the run stops); a parcel heavier than its daily room on the order day or than the room it settles at, is TOO_HEAVY. The settled bound is what lets `book` end for any data. From the last period on, the room is constant forever, so a parcel that fits it finds an empty day. The spec promises room never gets smaller (2.1), so on real data the settled room is never the smaller one and the answer is the spec's; on data that breaks the promise it is still an answer, not a hang.
*/
pub fn fit(capacity: &Capacity, priced: Priced) -> Result<Fitted, NotFitted> {
    let Priced { lane, distance, vehicle, origin, day, chargeable, price, transit, extra_days } = priced;
    let ceiling = capacity.ceiling(vehicle, origin, day).map_err(NotFitted::NoCapacity)?;
    if Grams::from(chargeable) > ceiling {
        return Err(NotFitted::Rejected(Rejection::TooHeavy));
    }
    Ok(Fitted { lane, distance, vehicle, origin, day, chargeable, price, transit, extra_days })
}

/** A priced order that fits its room on the order day: valid, priced, and ready to send on the earliest day with room. Only `fit` makes one, and it depends on no booking, so fits can be worked out in parallel and never go stale.

Opaque: private fields, no methods. It goes into `book` and comes out as a `Booking`, so nothing can change the weight `book` takes capacity by. Not `Clone`: `book` consumes it, so one fitted order books at most once.
*/
#[derive(Debug)]
pub struct Fitted {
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

/// Capacity taken so far in this run, by province or region and day: the only state that depends on arrival order. Naive first-fit scan for now; the segment tree of DESIGN §9 replaces it behind the same `book`.
#[derive(Default)]
pub struct Ledger(HashMap<(CapacityOf, Date), Grams>);

impl Ledger {
    /// Walks the days from `from` on and takes `g` on the first whose room has it left, once `promise` has given that day's promised day: a failure takes nothing. Returns the pickup and the promised day.
    fn take(
        &mut self,
        capacity: &Capacity,
        vehicle: Vehicle,
        origin: Depot,
        Grams(g): Grams,
        from: Date,
        promise: impl Fn(Date) -> Result<Date, OutOfCalendarError>,
    ) -> Result<(Date, Date), OutOfCalendarError> {
        let mut day = from;
        loop {
            let (of, Grams(room)) = capacity.room(vehicle, origin, day); // `fit` saw room on the order day, and `Capacity::new` keeps it on every later day
            let at = (of, day);
            let Grams(taken) = self.0.get(&at).copied().unwrap_or_default(); // nothing taken yet: 0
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

/** Stage `Fitted → Booking`: takes room on the first day the origin's province (motorbike) or region (truck) has it, in arrival order. One walk over the days: across the merger the origin's province or region may change, and `Capacity` says which it is on each day. Rejects nothing. Finds room for sure: the parcel fits the room it settles at (`fit`), and from the last period on there are endless days with that room.

Fails only with `OutOfCalendarError`, a machine error, not a rejection: the pickup or promised day lies past year 9999. Both days are worked out before capacity is taken, so a failure leaves the ledger as it was.
*/
pub fn book(ledger: &mut Ledger, capacity: &Capacity, fitted: Fitted) -> Result<Booking, OutOfCalendarError> {
    let Fitted { lane, distance, vehicle, origin, day, chargeable, price, transit, extra_days } = fitted;
    let promise = |pickup| extra_days.after(transit.after(pickup)?);
    let g = chargeable.into();
    let (pickup, promised) = ledger.take(capacity, vehicle, origin, g, day, promise)?;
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
    use crate::geo::DepotId;
    use crate::pricing::Parcel;
    use crate::{Days, Dong};

    fn province() -> ProvinceId {
        ProvinceId::new(0).unwrap()
    }

    fn region() -> RegionId {
        RegionId::new(0).unwrap()
    }

    /// The merger is far off; it would not move the depot anyway.
    fn merger() -> Schedule<Addressing> {
        Schedule::new(Addressing::Legacy, BTreeMap::from([(date!(2030 - 01 - 01), Addressing::Current)]))
    }

    /// The one depot, its own province, alone in its region, before and after the merger.
    fn depot() -> Depot {
        let place = Place { province: province(), region: region() };
        Depot { id: DepotId::new(0).unwrap(), legacy: place, current: place }
    }

    /// A board with the province's room (none: not on it) and the region's, in grams.
    fn board(province_g: Option<u64>, region_g: u64) -> CapacityBoard {
        let motorbike = province_g.map(|g| (province(), Grams(g))).into_iter().collect();
        CapacityBoard::new(motorbike, HashMap::from([(region(), Grams(region_g))]))
    }

    /// Its province has 60 kg a day, then only 10 kg from 06-28: data that breaks the spec's promise that room never gets smaller.
    fn shrinking() -> Capacity {
        let (wide, narrow) = (board(Some(60_000), 0), board(Some(10_000), 0));
        let boards = Schedule::new(wide, BTreeMap::from([(date!(2025 - 06 - 28), narrow)])); // the first board also covers the days before it
        Capacity::new(boards, &merger(), &[depot()]).unwrap()
    }

    fn priced(kg: u64, day: Date) -> Priced {
        let (lane, distance, vehicle, origin, chargeable, price) =
            (Lane::Local, Distance::ByLane, Vehicle::Motorbike, depot(), charged(kg * 1000), free());
        Priced { lane, distance, vehicle, origin, day, chargeable, price, transit: Days(1), extra_days: Days(0) }
    }

    fn charged(grams: u64) -> ChargeableGrams {
        Parcel::WeightOnly(NonZeroU64::new(grams).unwrap()).chargeable().unwrap()
    }

    fn free() -> Price {
        Price::new(Dong(0), Dong(0)).unwrap()
    }

    fn fitted(grams: u64, day: Date) -> Fitted {
        let (lane, distance, vehicle, origin, price) =
            (Lane::Local, Distance::ByLane, Vehicle::Motorbike, depot(), free());
        let (chargeable, transit, extra_days) = (charged(grams), Days(1), Days(0));
        Fitted { lane, distance, vehicle, origin, day, chargeable, price, transit, extra_days }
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
            .map(|_| book(&mut ledger, &capacity, fitted(10_000, date!(2025 - 06 - 26))).unwrap().pickup)
            .collect();
        let on = |day| pickups.iter().filter(|&&d| d == day).count();
        assert_eq!((on(date!(2025 - 06 - 26)), on(date!(2025 - 06 - 27))), (6, 6)); // 60 kg a day
        assert_eq!((on(date!(2025 - 06 - 28)), on(date!(2025 - 06 - 29))), (1, 1)); // then 10 kg a day
    }

    #[test]
    fn an_order_from_a_province_not_on_the_board_is_fatal_not_too_heavy() {
        let only_trucks = Schedule::new(board(None, 500_000), BTreeMap::new());
        let capacity = Capacity::new(only_trucks, &merger(), &[depot()]).unwrap(); // never on the board, so never leaves it
        let day = date!(2025 - 06 - 26);
        let place = Place { province: province(), region: region() };
        let none = NoCapacityError { depot: depot(), place, vehicle: Vehicle::Motorbike, day };
        assert_eq!(fit(&capacity, priced(1, day)).err(), Some(NotFitted::NoCapacity(none)));
    }

    #[test]
    fn a_parcel_heavier_than_the_room_it_settles_at_is_too_heavy() {
        let (capacity, day) = (shrinking(), date!(2025 - 06 - 26));
        assert_eq!(fit(&capacity, priced(11, day)).err(), Some(NotFitted::Rejected(Rejection::TooHeavy))); // 60 kg that day, but it settles at 10
        assert!(fit(&capacity, priced(10, day)).is_ok());
    }

    #[test]
    fn a_sum_past_u64_does_not_fit_even_a_room_of_u64_max() {
        let endless = Schedule::new(board(Some(u64::MAX), 0), BTreeMap::new());
        let capacity = Capacity::new(endless, &merger(), &[depot()]).unwrap();
        let mut ledger = Ledger::default();
        let day = date!(2025 - 06 - 26);
        let pickup = |ledger: &mut Ledger| book(ledger, &capacity, fitted(u64::MAX - 1, day)).unwrap().pickup;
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
        let leaves = NoCapacityError { depot: depot(), place, vehicle: Vehicle::Motorbike, day: date!(2025 - 06 - 28) };
        assert_eq!(Capacity::new(boards, &merger(), &[depot()]).err(), Some(leaves));
    }
}
