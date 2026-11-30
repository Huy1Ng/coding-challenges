/*! Spec 2.3: whose room an order takes, whether the parcel fits it, and the first day it has room.

An order takes the room of its origin's province (motorbike) or of its region (truck), as spec 2.1 defines it: the depot's legacy province before the merger, its current one from it on.
*/

use time::Date;

use super::calendar::OutOfCalendarError;
use super::capacity::{Capacity, NoCapacityError};
use super::leg::Lane;
use super::pricing::{ChargeableGrams, Distance, Price, Priced};
use super::{Days, Grams, Rejection};

/// Why `book` made no `Booking`: TOO_HEAVY (an output line), or the run stops: no capacity on the board, or a pickup or promised day past the calendar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotDispatched {
    Rejected(Rejection),
    NoCapacity(NoCapacityError),
    OutOfCalendar(OutOfCalendarError),
}

/** Stage `Priced → Booking`: TOO_HEAVY, the last check, then takes room on the first day the origin's province (motorbike) or region (truck) has it, in arrival order. Across the merger the origin's province or region may change; capacity says which it is on each day.

The check comes first and reads only the boards, so a fatal error is never hidden behind a rejection, and no room is taken for a parcel that is rejected: the origin must have capacity on the board (else the run stops); a parcel heavier than its daily room on the order day or than the room it settles at, is TOO_HEAVY. The settled bound is what lets the search end for any data. From the last period on, the room is constant forever, so a parcel that fits it finds an empty day. The spec promises room never gets smaller (2.1), so on real data the settled room is never the smaller one and the answer is the spec's; on data that breaks the promise it is still an answer, not a hang.

`OutOfCalendarError` is a machine error, not a rejection: the pickup or promised day lies past year 9999. The run stops on it, so a promise that fails after capacity is taken leaves nothing anyone reads.
*/
pub fn book(capacity: &mut Capacity, priced: Priced) -> Result<Booking, NotDispatched> {
    let Priced { lane, distance, vehicle, origin, day, chargeable, price, transit, extra_days } = priced;
    let ceiling = capacity.ceiling(vehicle, origin, day).map_err(NotDispatched::NoCapacity)?;
    if Grams::from(chargeable) > ceiling {
        return Err(NotDispatched::Rejected(Rejection::TooHeavy));
    }
    let pickup = capacity.take(vehicle, origin, chargeable.positive(), day).map_err(NotDispatched::OutOfCalendar)?;
    let promised = pickup.promise(transit, extra_days).map_err(NotDispatched::OutOfCalendar)?;
    Ok(Booking { lane, chargeable, price, distance, pickup, promised })
}

/// A quote with its days: what the spec calls a quote (`"status": "quoted"`). Plain data to read: only the core makes one, since only the core makes its two dates.
#[derive(Clone, Copy, Debug)]
pub struct Booking {
    pub lane: Lane,
    pub chargeable: ChargeableGrams,
    pub price: Price,
    pub distance: Distance,
    pub pickup: PickupDate,
    pub promised: PromisedDeliveryDate,
}

/// The day an order is picked up: the first day from its order date on with room. The return type of `Capacity::take`, which took that room: `capacity` makes one (`new`, crate-visible); it reads as a `Date` (`From`), never the other way.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct PickupDate(Date);

/// The day a parcel is promised to arrive: its pickup, plus transit, plus any extra days for distance. Only `PickupDate::promise` makes one; it reads as a `Date` (`From`), never the other way.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct PromisedDeliveryDate(Date);

impl PickupDate {
    /// For `Capacity::take` only: `day` is the day its room was taken.
    pub(crate) fn new(day: Date) -> PickupDate {
        PickupDate(day)
    }

    /// The pickup plus transit, then plus the extra days for distance.
    fn promise(self, transit: Days, extra_days: Days) -> Result<PromisedDeliveryDate, OutOfCalendarError> {
        let PickupDate(day) = self;
        Ok(PromisedDeliveryDate(extra_days.after(transit.after(day)?)?))
    }
}

impl From<PickupDate> for Date {
    fn from(pickup: PickupDate) -> Date {
        let PickupDate(day) = pickup;
        day
    }
}

impl From<PromisedDeliveryDate> for Date {
    fn from(promised: PromisedDeliveryDate) -> Date {
        let PromisedDeliveryDate(day) = promised;
        day
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};
    use std::num::NonZeroU64;

    use time::macros::date;

    use super::*;
    use crate::calendar::{OrderDate, Schedule};
    use crate::capacity::{Capacity, CapacityBoard};
    use crate::geo::Depot;
    use crate::geo::build::tests::rows;
    use crate::geo::{Addressing, Geo, Province, Region};
    use crate::pricing::Parcel;
    use crate::{Dong, Vehicle};

    fn province() -> Province {
        depot().legacy
    }

    fn region() -> Region {
        province().region()
    }

    /// The merger is far off; it would not move the depot anyway.
    fn merger() -> Schedule<Addressing> {
        Schedule::new(Addressing::Legacy, BTreeMap::from([(date!(2030 - 01 - 01), Addressing::Current)]))
    }

    /// The one depot, its own province, alone in its region, before and after the merger.
    fn depot() -> Depot {
        let geo = Geo::build(&rows(&["Hà Nội"], "Bắc"), &[], &[]).unwrap();
        geo.depots.get(geo.provinces.query(&crate::normalized("Hà Nội")).unwrap())
    }

    /// A board with the province's room (none: not on it) and the region's, in grams.
    fn board(province_g: Option<u64>, region_g: u64) -> CapacityBoard {
        let motorbike = province_g.map(|g| (province(), Grams(g))).into_iter().collect();
        CapacityBoard::new(motorbike, HashMap::from([(region(), Grams(region_g))]))
    }

    /// Its province has 60 kg a day, then only 10 kg from 06-28: data that breaks the spec's promise that room never gets smaller.
    fn shrinking() -> Capacity {
        let (wide, narrow) = (board(Some(60_000), 0), board(Some(10_000), 0));
        let boards = Schedule::new(wide, BTreeMap::from([(date!(2025 - 06 - 28), narrow)])); // the wide board is in force from the beginning
        Capacity::new(boards, &merger(), [depot()]).unwrap()
    }

    fn priced(grams: u64, day: Date) -> Priced {
        let (lane, distance, vehicle, origin, chargeable, price) =
            (Lane::Local, Distance::ByLane, Vehicle::Motorbike, depot(), charged(grams), free());
        Priced {
            lane,
            distance,
            vehicle,
            origin,
            day: OrderDate(day),
            chargeable,
            price,
            transit: Days(1),
            extra_days: Days(0),
        }
    }

    fn charged(grams: u64) -> ChargeableGrams {
        Parcel::WeightOnly(NonZeroU64::new(grams).unwrap()).chargeable().unwrap()
    }

    fn free() -> Price {
        Price::new(Dong(0), Dong(0)).unwrap()
    }

    #[test]
    fn the_ceiling_is_the_room_it_settles_at_when_that_is_smaller() {
        let capacity = shrinking();
        let ceiling = |day| capacity.ceiling(Vehicle::Motorbike, depot(), OrderDate(day));
        assert_eq!(ceiling(date!(2025 - 06 - 26)), Ok(Grams(10_000))); // 60 kg that day, but it settles at 10
        assert_eq!(ceiling(date!(2025 - 06 - 20)), Ok(Grams(10_000))); // earlier still: the same bound
    }

    #[test]
    fn booking_ends_even_when_the_room_shrinks() {
        let mut capacity = shrinking();
        let pickups: Vec<Date> = (0..14)
            .map(|_| book(&mut capacity, priced(10_000, date!(2025 - 06 - 26))).unwrap().pickup.into())
            .collect();
        let on = |day| pickups.iter().filter(|&&d| d == day).count();
        assert_eq!((on(date!(2025 - 06 - 26)), on(date!(2025 - 06 - 27))), (6, 6)); // 60 kg a day
        assert_eq!((on(date!(2025 - 06 - 28)), on(date!(2025 - 06 - 29))), (1, 1)); // then 10 kg a day
    }

    #[test]
    fn an_order_from_a_province_not_on_the_board_is_fatal_not_too_heavy() {
        let only_trucks = Schedule::new(board(None, 500_000), BTreeMap::new());
        let mut capacity = Capacity::new(only_trucks, &merger(), [depot()]).unwrap(); // never on the board, so never leaves it
        let day = date!(2025 - 06 - 26);
        let none = NoCapacityError { depot: depot(), province: province(), vehicle: Vehicle::Motorbike, day };
        assert_eq!(book(&mut capacity, priced(1_000, day)).err(), Some(NotDispatched::NoCapacity(none)));
    }

    /// Before capacity.json's first board no province has room: an order there stops the run rather than borrowing a later board's room.
    #[test]
    fn before_the_first_board_there_is_no_room() {
        let mut boards = Schedule::builder();
        boards.insert(date!(2025 - 06 - 01), board(Some(60_000), 500_000)).unwrap();
        let mut capacity = Capacity::new(boards.finish(CapacityBoard::empty()), &merger(), [depot()]).unwrap(); // gaining room is fine
        let day = date!(2025 - 05 - 31);
        let none = NoCapacityError { depot: depot(), province: province(), vehicle: Vehicle::Motorbike, day };
        assert_eq!(book(&mut capacity, priced(1_000, day)).err(), Some(NotDispatched::NoCapacity(none)));
        assert!(book(&mut capacity, priced(1_000, date!(2025 - 06 - 01))).is_ok());
    }

    #[test]
    fn a_parcel_heavier_than_the_room_it_settles_at_is_too_heavy() {
        let (mut capacity, day) = (shrinking(), date!(2025 - 06 - 26));
        let too_heavy = Some(NotDispatched::Rejected(Rejection::TooHeavy));
        assert_eq!(book(&mut capacity, priced(11_000, day)).err(), too_heavy); // 60 kg that day, but it settles at 10
        assert_eq!(Date::from(book(&mut capacity, priced(10_000, day)).unwrap().pickup), day); // the rejected parcel took no room
    }

    #[test]
    fn a_sum_past_u64_does_not_fit_even_a_room_of_u64_max() {
        let endless = Schedule::new(board(Some(u64::MAX), 0), BTreeMap::new());
        let mut capacity = Capacity::new(endless, &merger(), [depot()]).unwrap();
        let day = date!(2025 - 06 - 26);
        let mut pickup = || Date::from(book(&mut capacity, priced(u64::MAX - 1, day)).unwrap().pickup);
        assert_eq!(pickup(), day);
        assert_eq!(pickup(), date!(2025 - 06 - 27)); // saturating would have put both on 06-26
    }

    #[test]
    fn a_province_that_leaves_a_later_board_stops_the_load() {
        let boards = Schedule::new(
            board(Some(60_000), 500_000),
            BTreeMap::from([(date!(2025 - 06 - 28), board(None, 500_000))]),
        );
        let leaves = NoCapacityError {
            depot: depot(),
            province: province(),
            vehicle: Vehicle::Motorbike,
            day: date!(2025 - 06 - 28),
        };
        assert_eq!(Capacity::new(boards, &merger(), [depot()]).err(), Some(leaves));
    }
}
