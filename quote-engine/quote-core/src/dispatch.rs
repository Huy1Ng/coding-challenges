/*! Spec 2.3, dispatch: the last stage, `Priced → Quote`: the first day the parcel fits in its hubs (`hub`), the promise, and only then is the room taken. TOO_HEAVY, the check before it, is `fit`'s.

The hubs are the one piece of state a run changes. The core keeps none of its own: the caller owns the `Hubs` and lends them, `&mut`, to `dispatch` alone, so the signature says which step changes state and every other stage is plainly pure.
*/

use time::Date;

use super::calendar::OutOfCalendarError;
use super::hub::{CapacitySchedule, Hub, Hubs, PickupDate, UnlistedHubError};
use super::merger::{AddressScheme, MergerDate};
use super::pricing::{ChargeableGrams, Price, Priced};
use super::{Days, Km, Lane};

/// Why `dispatch` made no `Quote`; either way the run stops. A hub the walk reaches that capacity.json does not list (spec 2.1 broken), or a pickup or promised day past the calendar.
#[derive(PartialEq, Eq, Debug)]
pub enum DispatchError {
    UnlistedHub(UnlistedHubError),
    OutOfCalendar(OutOfCalendarError),
}

impl From<UnlistedHubError> for DispatchError {
    fn from(e: UnlistedHubError) -> Self {
        DispatchError::UnlistedHub(e)
    }
}

impl From<OutOfCalendarError> for DispatchError {
    fn from(e: OutOfCalendarError) -> Self {
        DispatchError::OutOfCalendar(e)
    }
}

/** Stage `Priced → Quote`: finds room in the order's hubs, in arrival order, adds the promise (the pickup plus transit, plus any extra days for distance), then takes the room.

The search goes period by period, in the hub the merger gives (`MergerDate::pickup_period`), until a day has room (`hub::Hubs::find`), so an order that slips past the merger takes room in its new hub (spec 2.4 rule 6). `fit` checked the parcel against the order day's capacity, and the spec promises capacity never gets smaller (2.1), so the search finds a day; on data that breaks the promise it may run to the end of the calendar, `OutOfCalendarError`, never a wrong day.

All or nothing: every way it fails comes before `PickupSlot::confirm`, so an error leaves the hubs as they were. Neither error is a rejection: an unlisted hub breaks spec 2.1, and a pickup or promised day past year 9999 is a machine limit.
*/
pub fn dispatch(
    hubs: &mut Hubs,
    capacity: &CapacitySchedule,
    merger: &MergerDate,
    priced: Priced,
) -> Result<Quote, DispatchError> {
    let Priced { day, lane, chargeable, distance, price, transit, extra_days, vehicle, origin } = priced;
    let mut from = Date::from(day);
    let pickup_slot = loop {
        let (scheme, next_start) = merger.pickup_period(from);
        let hub = match scheme {
            AddressScheme::Old => Hub::of(vehicle, origin.old),
            AddressScheme::New => Hub::of(vehicle, origin.new),
        };
        let found = hubs.find(capacity, hub, &chargeable, from, next_start)?;
        match (found, next_start) {
            (Some(pickup_slot), _) => break pickup_slot,           // takes nothing
            (None, Some(next_start)) => from = next_start,         // no room before the hub changes: on in the next one
            (None, None) => return Err(OutOfCalendarError.into()), // every day to the end of the calendar is full
        }
    };
    let promised_date = promise(pickup_slot.pickup(), transit, extra_days)?; // a failure drops the slot: still nothing taken
    let pickup_date = pickup_slot.confirm();
    Ok(Quote { lane, chargeable, price, distance, pickup: pickup_date, promised: promised_date })
}

/// The promise: the pickup plus transit, then plus the extra days for distance.
fn promise(pickup: &PickupDate, transit: Days, extra_days: Days) -> Result<PromisedDate, OutOfCalendarError> {
    Ok(PromisedDate(extra_days.after(transit.after(Date::from(pickup))?)?))
}

/// The spec's quote: the price and its days, printed as `"status": "quoted"`. Plain data to read: only `dispatch` makes one, since only the core makes its two dates.
#[derive(Debug)]
pub struct Quote {
    pub lane: Lane,
    pub chargeable: ChargeableGrams,
    pub price: Price,
    pub distance: Option<Km>, // spec 2.7 `distance_km`: null before the distance rule starts
    pub pickup: PickupDate,
    pub promised: PromisedDate,
}

/// The day a parcel is promised to arrive: its pickup, plus transit, plus any extra days for distance. Only `promise` makes one, from a pickup; it reads as a `Date` (`From`), never the other way.
#[derive(PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct PromisedDate(Date);

impl From<PromisedDate> for Date {
    fn from(promised: PromisedDate) -> Date {
        let PromisedDate(day) = promised;
        day
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use time::macros::date;

    use super::*;
    use crate::collections::NonEmpty;
    use crate::fit::{FitError, Fitted, fit};
    use crate::fuel::{EffectiveOrderDate, FuelBoard, FuelPrices, FuelSchedule};
    use crate::geo::build::{MappingRow, ProvinceRow};
    use crate::geo::{Depot, Geo};
    use crate::hub::tests::{JUNE, grams, shrinking};
    use crate::hub::{CapacityBoard, CapacitySchedule};
    use crate::routing::Routed;
    use crate::{Dong, Grams, Vehicle};
    use quote_utils::name::NormalizedName;

    #[test]
    fn a_promise_past_the_calendar_is_out_of_calendar() {
        let capacity = CapacitySchedule::collect(shrinking()).unwrap();
        let mut hubs = Hubs::default();
        let hub = Hub::of(Vehicle::Motorbike, ha_noi().old);
        let pickup_slot = hubs.find(&capacity, hub, &grams(1), date!(9999 - 12 - 31), None).unwrap().unwrap();
        assert_eq!(promise(pickup_slot.pickup(), Days(1), Days(0)), Err(OutOfCalendarError));
    }

    // ---- The stages that read the hubs: `fit`, then `dispatch`

    /// Why `World::take` took no room: `fit` refused the parcel, or `dispatch` did.
    #[derive(PartialEq, Eq, Debug)]
    enum Refused {
        Fit(FitError),
        Dispatch(DispatchError),
    }

    /// The capacity and the merger the stages read, and the hubs `dispatch` changes.
    struct World {
        capacity: CapacitySchedule,
        merger: MergerDate,
        hubs: Hubs,
    }

    impl World {
        fn new(boards: NonEmpty<CapacityBoard>, merger_date: Date) -> World {
            let capacity = CapacitySchedule::collect(boards).unwrap();
            World { capacity, merger: MergerDate::new(merger_date), hubs: Hubs::default() }
        }

        /// The stage `fit`, then `dispatch`, with no price and no transit: the pickup.
        fn take(&mut self, vehicle: Vehicle, origin: Depot, g: u64, day: Date) -> Result<Date, Refused> {
            let World { capacity, merger, hubs } = self;
            let Fitted { day, lane, chargeable, distance, vehicle, extra_days, origin } =
                fit(capacity, merger, routed(vehicle, origin, g, day)).map_err(Refused::Fit)?;
            let price = Price::new(Dong(0), Dong(0)).unwrap();
            let priced =
                Priced { day, lane, chargeable, distance, price, transit: Days(0), extra_days, vehicle, origin };
            let Quote { pickup, .. } = dispatch(hubs, capacity, merger, priced).map_err(Refused::Dispatch)?;
            Ok(Date::from(pickup))
        }
    }

    /// A routed order by hand, as `route` would make it: only the vehicle, the origin, the weight and the day matter here.
    fn routed(vehicle: Vehicle, origin: Depot, g: u64, day: Date) -> Routed {
        Routed {
            day: order_date(day),
            lane: Lane::Local,
            origin,
            chargeable: grams(g),
            distance: None,
            vehicle,
            extra_days: Days(0),
        }
    }

    /// `day` as an order date, the real way: a fuel board in force since the start of the calendar.
    fn order_date(day: Date) -> EffectiveOrderDate {
        let prices = FuelPrices { petrol: Dong(0), diesel: Dong(0) };
        let fuel = FuelSchedule::collect(NonEmpty::new(FuelBoard { effective_from: Date::MIN, prices })).unwrap();
        fuel.check(day).unwrap()
    }

    // ---- One depot, alone in its province and region; the merger far off

    const FAR_OFF: Date = date!(2030 - 01 - 01);

    fn ha_noi() -> Depot {
        let geo = Geo::build(&[ProvinceRow { name: "Hà Nội", region: "Bắc" }], &[], &[]).unwrap();
        geo.provinces.query_depot(&NormalizedName::from("Hà Nội")).unwrap()
    }

    #[test]
    fn a_parcel_heavier_than_the_capacity_on_its_order_day_is_too_heavy() {
        let mut world = World::new(shrinking(), FAR_OFF);
        let mut take = |g, day| world.take(Vehicle::Motorbike, ha_noi(), g, day);
        assert_eq!(take(60_001, date!(2025 - 06 - 26)), Err(Refused::Fit(FitError::TooHeavy)), "60 kg that day");
        assert_eq!(take(11_000, date!(2025 - 06 - 28)), Err(Refused::Fit(FitError::TooHeavy)), "10 kg that day");
    }

    // ---- The merger: Bình Dương joins Hồ Chí Minh on 07-01

    const MERGER: Date = date!(2025 - 07 - 01);

    /// Bình Dương joins Hồ Chí Minh on 07-01; one region. The merged hub is larger, so no capacity gets smaller (spec 2.1).
    fn merging() -> (World, [Depot; 2]) {
        let provinces =
            [ProvinceRow { name: "Bình Dương", region: "Nam" }, ProvinceRow { name: "Hồ Chí Minh", region: "Nam" }];
        let mapping = [MappingRow {
            old_province: "Bình Dương",
            old_district: "Thủ Dầu Một",
            old_ward: "Phú Cường",
            new_province: "Hồ Chí Minh",
            new_ward: "Thủ Dầu Một",
        }];
        let geo = Geo::build(&provinces, &mapping, &[]).unwrap();
        let depots =
            ["Bình Dương", "Hồ Chí Minh"].map(|name| geo.provinces.query_depot(&NormalizedName::from(name)).unwrap());
        let [bd, hcm] = ["Bình Dương", "Hồ Chí Minh"]
            .map(|name| geo.provinces.query_province(&NormalizedName::from(name)).unwrap());
        let mut june = CapacityBoard::builder(JUNE);
        june.motorbike(bd, Grams(10_000)).unwrap();
        june.motorbike(hcm, Grams(12_000)).unwrap();
        june.truck(bd.region(), Grams(20_000)).unwrap();
        let mut merged = CapacityBoard::builder(MERGER);
        merged.motorbike(hcm, Grams(25_000)).unwrap();
        merged.truck(bd.region(), Grams(20_000)).unwrap();
        let world = World::new(NonEmpty { first: june.finish(), rest: vec![merged.finish()] }, MERGER);
        (world, depots)
    }

    /// Spec 2.4 rule 6: a Bình Dương order that slips to 1 July takes room in the Hồ Chí Minh hub, so a Hồ Chí Minh order that day finds less.
    #[test]
    fn an_old_order_that_slips_past_the_merger_takes_room_in_its_new_hub() {
        let (mut world, [bd, hcm]) = merging();
        let mut take = |origin, g, day| world.take(Vehicle::Motorbike, origin, g, day);
        assert_eq!(take(bd, 10_000, date!(2025 - 06 - 30)), Ok(date!(2025 - 06 - 30)), "Bình Dương's 10 kg, full");
        assert_eq!(take(bd, 10_000, date!(2025 - 06 - 30)), Ok(MERGER), "slips into Hồ Chí Minh");
        assert_eq!(take(hcm, 20_000, MERGER), Ok(date!(2025 - 07 - 02)), "25 kg there, 10 taken");
    }

    /// Spec 2.3 (order-0015): 20 kg is heavier than Bình Dương's 10 kg on the order date, so TOO_HEAVY, though Hồ Chí Minh's 25 kg would take it from the merger.
    #[test]
    fn too_heavy_reads_the_hub_of_the_order_date_not_the_one_it_merges_into() {
        let (mut world, [bd, _]) = merging();
        let too_heavy = Err(Refused::Fit(FitError::TooHeavy));
        assert_eq!(world.take(Vehicle::Motorbike, bd, 20_000, date!(2025 - 06 - 30)), too_heavy);
        assert_eq!(
            world.take(Vehicle::Motorbike, bd, 20_000, MERGER),
            Ok(MERGER),
            "from the merger, its hub is Hồ Chí Minh's"
        );
    }

    /// The spec's definition, one day at a time: the hub of each day by the side of the merger it is on, its capacity from that day's board.
    fn naive(
        capacity: &CapacitySchedule,
        taken: &mut HashMap<(Hub, Date), u64>,
        vehicle: Vehicle,
        origin: Depot,
        g: u64,
        from: Date,
    ) -> Date {
        let mut day = from;
        loop {
            let hub = if day < MERGER { Hub::of(vehicle, origin.old) } else { Hub::of(vehicle, origin.new) };
            let &Grams(daily) = capacity.query(hub).unwrap().at(day);
            let t = taken.entry((hub, day)).or_default();
            if *t + g <= daily {
                *t += g;
                return day;
            }
            day = day.next_day().unwrap();
        }
    }

    proptest::proptest! {
        /// Through the merger, both vehicles, and order days in any order (some before every day taken so far): `dispatch` picks every order up on the day a day-by-day scan would.
        #[test]
        fn dispatch_picks_up_as_a_day_by_day_scan(
            orders in proptest::collection::vec((0..2usize, proptest::bool::ANY, 0..24i64, 1..=10u64), 1..200)
        ) {
            let (mut world, depots) = merging();
            let mut taken = HashMap::new();
            for (depot, by_truck, offset, kg) in orders {
                let (origin, day) = (depots[depot], date!(2025 - 06 - 19) + time::Duration::days(offset));
                let vehicle = if by_truck { Vehicle::Truck } else { Vehicle::Motorbike };
                let pickup = world.take(vehicle, origin, kg * 1000, day).unwrap();
                proptest::prop_assert_eq!(pickup, naive(&world.capacity, &mut taken, vehicle, origin, kg * 1000, day));
            }
        }
    }
}
