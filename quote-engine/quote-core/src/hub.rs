/*! Hubs (spec 2.3): where an order is picked up. A hub is a province's, for motorbikes, or a region's, for trucks: its daily capacity from capacity.json, by date (`CapacitySchedule`, a fact), and the room left of it, what this run has not yet used (`Hubs`, the state a run changes). The spec's words: capacity is the daily kg; room is what is still free.

A hub is looked up by `CapacitySchedule::query`, which says `None` when capacity.json does not list it; spec 2.1 promises orders only use hubs that are in the file, so a miss is `UnlistedHubError`, raised by whoever asked: `fit` for the order day's hub, the walk for a later one.

The merger moves depots between hubs: from its date a depot's hub is the one of its current province. The walk for room asks `AddressSchemeSchedule` which of the order's hubs applies, period by period, so an order that slips past the merger takes room in its current hub (spec 2.4 rule 6) with no special case.
*/

use std::collections::{BTreeMap, HashMap, btree_map, hash_map};
use std::num::NonZeroU64;

use segtree::MaxTree;
use time::Date;

use crate::calendar::{OrderDate, OutOfCalendarError};
use crate::dispatch::{DispatchError, PickupDate};
use crate::geo::{AddressSchemeSchedule, Depot, Geo, Province, Region};
use crate::pricing::ChargeableGrams;
use crate::{Grams, Vehicle};

/// A hub (spec 2.1): a province's, for motorbikes, or a region's, for trucks. Named by the place it serves, so no id leaks. Whether capacity.json lists it is `CapacitySchedule::query`'s to say.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Hub {
    Motorbike(Province),
    Truck(Region),
}

impl Hub {
    /// The hub `vehicle` leaves from when its depot sits in `province`.
    pub(crate) fn of(vehicle: Vehicle, province: Province) -> Hub {
        match vehicle {
            Vehicle::Motorbike => Hub::Motorbike(province),
            Vehicle::Truck => Hub::Truck(province.region()),
        }
    }

    /// As the data spells it: its province (motorbike) or region (truck), and its vehicle.
    pub fn name(&self, geo: &Geo) -> String {
        match self {
            Hub::Motorbike(p) => format!("the motorbike hub of {}", geo.provinces.name(*p)),
            Hub::Truck(r) => format!("the truck hub of {}", geo.regions.name(*r)),
        }
    }
}

// ---- Capacity, as capacity.json has it

/// The daily capacity of each hub, as one board of capacity.json lists it. `CapacitySchedule::collect` reads every board into each hub's daily capacity by date.
#[derive(Debug)]
pub struct Capacity {
    motorbike: HashMap<Province, Grams>,
    truck: HashMap<Region, Grams>,
}

/// A hub listed twice on one board: two capacities for one, and neither may replace the other, so the load stops. Names normalise, so two spellings of one province are twice.
#[derive(PartialEq, Eq, Debug)]
pub struct DuplicatedHubError(pub Hub);

/// Takes one board's capacities, each hub once, and nothing else. Becomes a `Capacity` by `finish`.
#[derive(Default, Debug)]
pub struct CapacityBuilder {
    motorbike: HashMap<Province, Grams>,
    truck: HashMap<Region, Grams>,
}

impl CapacityBuilder {
    /// A province's daily motorbike capacity.
    pub fn motorbike(&mut self, province: Province, capacity: Grams) -> Result<(), DuplicatedHubError> {
        match self.motorbike.entry(province) {
            hash_map::Entry::Occupied(_) => Err(DuplicatedHubError(Hub::Motorbike(province))),
            hash_map::Entry::Vacant(e) => {
                e.insert(capacity);
                Ok(())
            }
        }
    }

    /// A region's daily truck capacity.
    pub fn truck(&mut self, region: Region, capacity: Grams) -> Result<(), DuplicatedHubError> {
        match self.truck.entry(region) {
            hash_map::Entry::Occupied(_) => Err(DuplicatedHubError(Hub::Truck(region))),
            hash_map::Entry::Vacant(e) => {
                e.insert(capacity);
                Ok(())
            }
        }
    }

    pub fn finish(self) -> Capacity {
        let CapacityBuilder { motorbike, truck } = self;
        Capacity { motorbike, truck }
    }
}

impl Capacity {
    pub fn builder() -> CapacityBuilder {
        CapacityBuilder::default()
    }
}

// ---- CapacitySchedule: each hub's daily capacity by date

/// Two capacities take effect on one day: neither may replace the other, so the load stops.
#[derive(PartialEq, Eq, Debug)]
pub struct DuplicatedCapacityError(pub Date);

/// An order's origin has no hub in capacity.json for its vehicle. Not a rejection: the order breaks a promise of spec 2.1 (orders only use hubs that are in the file), so no answer would be right. Holds the hub, not its name: whoever shows it spells it (`Hub::name`).
#[derive(PartialEq, Eq, Debug)]
pub struct UnlistedHubError {
    pub hub: Hub,
}

/// One hub's daily capacity by date: each value from the board that lists it, the first in force from the beginning of time. Spec 2.1: every board lists every hub but the ones the merger retires from its date, and the walk asks a retired hub only for days before the merger, so each value is the board's on every day it is asked.
#[derive(Debug)]
pub(crate) struct DailyCapacity {
    start: Date, // the first board that lists the hub
    first: Grams,
    later: BTreeMap<Date, Grams>,
}

impl DailyCapacity {
    /// The capacity in force on `day`: the latest on or before it; before every later one, the first.
    pub(crate) fn on(&self, day: Date) -> Grams {
        self.later.range(..=day).next_back().map_or(self.first, |(_, capacity)| *capacity)
    }
}

/// Every hub of capacity.json, each with its daily capacity by date. Fixed once `collect` builds it.
#[derive(Debug)]
pub struct CapacitySchedule {
    hubs: HashMap<Hub, DailyCapacity>,
}

impl CapacitySchedule {
    /// Each row is a board and the day it takes effect, in any order. `first` is any one of them: a schedule has at least one.
    pub fn collect(
        first: (Date, Capacity),
        rest: impl IntoIterator<Item = (Date, Capacity)>,
    ) -> Result<CapacitySchedule, DuplicatedCapacityError> {
        let (day, capacity) = first;
        let mut boards = BTreeMap::from([(day, capacity)]);
        for (day, capacity) in rest {
            match boards.entry(day) {
                btree_map::Entry::Occupied(_) => return Err(DuplicatedCapacityError(day)),
                btree_map::Entry::Vacant(e) => {
                    e.insert(capacity);
                }
            }
        }
        let mut hubs = HashMap::<Hub, DailyCapacity>::new();
        for (day, capacity) in boards {
            let Capacity { motorbike, truck } = capacity;
            let listed = motorbike.into_iter().map(|(p, g)| (Hub::Motorbike(p), g));
            for (hub, g) in listed.chain(truck.into_iter().map(|(r, g)| (Hub::Truck(r), g))) {
                match hubs.entry(hub) {
                    hash_map::Entry::Occupied(mut e) => {
                        e.get_mut().later.insert(day, g); // boards come in date order: a later day
                    }
                    hash_map::Entry::Vacant(e) => {
                        e.insert(DailyCapacity { start: day, first: g, later: BTreeMap::new() });
                    }
                }
            }
        }
        Ok(CapacitySchedule { hubs })
    }

    /// The daily capacity of `hub` by date; `None` when capacity.json does not list it. The caller says what a miss means: `fit` and the walk both stop the order with `UnlistedHubError`.
    pub(crate) fn query(&self, hub: Hub) -> Option<&DailyCapacity> {
        self.hubs.get(&hub)
    }
}

// ---- Hubs: what the run has used

/// What this run has used of each hub: the one piece of state a run changes. A hub enters the first time an order takes room there.
#[derive(Default, Debug)]
pub struct Hubs(HashMap<Hub, Used>);

impl Hubs {
    /** Finds room for `chargeable` on the first day from `order_day` on that has it left, in the hub `vehicle` leaves `origin` from on that day, and takes none: the `Slot` holds the day, and `Slot::take` takes it. A slot dropped takes nothing, so a step between the two that fails (the promise, in `dispatch`) leaves the hubs as they were. The search may add days to a hub, each with its full capacity: no room is used.

    The walk goes period by period, in the hub the address scheme gives, until a day has room. A hub capacity.json does not list stops it with `UnlistedHubError`, before any room is taken: only the merged hub of an order that slips past the merger can be one, against spec 2.1. `fit` checked the parcel against the order day's capacity, and the spec promises capacity never gets smaller (2.1), so the walk finds a day; on data that breaks the promise it may run to the end of the calendar, `OutOfCalendarError`, never a wrong day.
    */
    pub(crate) fn find(
        &mut self,
        capacity: &CapacitySchedule,
        schemes: &AddressSchemeSchedule,
        vehicle: Vehicle,
        origin: Depot,
        chargeable: &ChargeableGrams,
        order_day: OrderDate,
    ) -> Result<Slot<'_>, DispatchError> {
        let Hubs(hubs) = self;
        let g = chargeable.positive();
        let mut from = Date::from(order_day);
        let (hub, i, pickup) = loop {
            let hub = Hub::of(vehicle, schemes.on(from).province(origin));
            let daily = capacity.query(hub).ok_or(UnlistedHubError { hub })?; // before any room is taken
            let used = hubs.entry(hub).or_insert_with(|| Used { first: from, left: MaxTree::default() });
            let end = schemes.change_after(from);
            match (used.find_before(daily, g, from, end)?, end) {
                (Some((i, pickup)), _) => break (hub, i, pickup),
                (None, Some(end)) => from = end, // no room before the hub changes: on in the next one
                (None, None) => return Err(OutOfCalendarError.into()), // every day to the end of the calendar is full
            }
        };
        // The slot borrows the hub again: today's borrow checker refuses a borrow returned from inside the loop. The search just put the hub in, so nothing is inserted here.
        let used = hubs.entry(hub).or_insert_with(|| Used { first: from, left: MaxTree::default() });
        Ok(Slot { used, i, g: g.get(), pickup })
    }
}

/// The grams left on each day of a hub, from `first` on, in a max segment tree, so "the first day from `d` with `g` left" is O(log days) (DESIGN §9). A day enters with its full capacity the first time a search reaches it, so days nobody asked for cost nothing.
#[derive(Debug)]
struct Used {
    first: Date,
    left: MaxTree, // index `i`: the day `i` days after `first`
}

impl Used {
    fn index(&self, day: Date) -> usize {
        (day.to_julian_day() - self.first.to_julian_day()) as usize // `day` is never before `first`: `reach` moves it back first
    }

    fn day(&self, i: usize) -> Result<Date, OutOfCalendarError> {
        let julian = i32::try_from(i).ok().and_then(|i| self.first.to_julian_day().checked_add(i));
        julian.and_then(|j| Date::from_julian_day(j).ok()).ok_or(OutOfCalendarError)
    }

    /// Makes `day` one of its days: back to it if it is before `first` (doubling the days, so moves back are rare, but never before the hub's first board), and on to it.
    fn reach(&mut self, capacity: &DailyCapacity, day: Date) -> Result<(), OutOfCalendarError> {
        if day < self.first {
            let doubled = (self.first.to_julian_day() - self.left.len() as i32).max(capacity.start.to_julian_day()); // the day itself is kept below
            let first = Date::from_julian_day(day.to_julian_day().min(doubled)).map_err(|_| OutOfCalendarError)?;
            let mut left = MaxTree::default();
            let mut d = first;
            while d < self.first {
                let Grams(g) = capacity.on(d);
                left.push(g);
                d = d.next_day().ok_or(OutOfCalendarError)?;
            }
            for i in 0..self.left.len() {
                left.push(self.left.get(i));
            }
            *self = Used { first, left };
        }
        self.fill(capacity, self.index(day) + 1)
    }

    /// Adds days at the end, each with its full capacity, until there are `n`.
    fn fill(&mut self, capacity: &DailyCapacity, n: usize) -> Result<(), OutOfCalendarError> {
        while self.left.len() < n {
            let Grams(g) = capacity.on(self.day(self.left.len())?);
            self.left.push(g);
        }
        Ok(())
    }

    /// The first day from `from` with `g` left, before `end` (`None`: to the end of the calendar): its index and its date; `None` when no such day has it. Takes nothing. Days enter as the search needs them, doubling, never past `end`.
    fn find_before(
        &mut self,
        capacity: &DailyCapacity,
        g: NonZeroU64,
        from: Date,
        end: Option<Date>,
    ) -> Result<Option<(usize, PickupDate)>, OutOfCalendarError> {
        self.reach(capacity, from)?;
        let start = self.index(from);
        let stop = end.map_or(self.index(Date::MAX) + 1, |end| self.index(end)); // the days searched: before `stop`
        loop {
            if let Some(i) = self.left.first_at_least(start, g).filter(|&i| i < stop) {
                return Ok(Some((i, PickupDate::new(self.day(i)?))));
            }
            if self.left.len() >= stop {
                return Ok(None);
            }
            self.fill(capacity, (2 * self.left.len()).min(stop))?;
        }
    }
}

/** Room found for one parcel and not yet taken (`Hubs::find`). Dropping it takes nothing.

It borrows the hubs, so nothing changes them while it lives: day `i` still has `g` left and its index still names it when `take` runs, and `take` cannot fail. `take` consumes it, so one find takes room once.
*/
pub struct Slot<'a> {
    used: &'a mut Used,
    i: usize,
    g: u64,
    pickup: PickupDate, // day `i`, worked out by the search
}

impl Slot<'_> {
    /// The day the parcel would be picked up, lent: an owned `PickupDate` comes only from `take`, once the room is taken.
    pub fn pickup(&self) -> &PickupDate {
        &self.pickup
    }

    /// Takes the room: the pickup.
    pub fn take(self) -> PickupDate {
        let Slot { used, i, g, pickup } = self;
        used.left.set(i, used.left.get(i) - g); // the search found at least `g`, and nothing has changed since
        pickup
    }
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;
    use crate::Days;
    use crate::Lane;
    use crate::fit::{FitError, Fitted, fit};
    use crate::geo::Geo;
    use crate::geo::build::{MappingRow, ProvinceRow};
    use crate::pricing::Parcel;
    use crate::routing::{Distance, Routed};
    use quote_utils::name::NormalizedName;

    fn grams(g: u64) -> ChargeableGrams {
        Parcel::WeightOnly(NonZeroU64::new(g).unwrap()).chargeable().unwrap()
    }

    /// Why `World::take` took no room: `fit` refused the parcel, or the walk did.
    #[derive(PartialEq, Eq, Debug)]
    enum Refused {
        Fit(FitError),
        Dispatch(DispatchError),
    }

    /// The schedules a walk reads, and the hubs it changes.
    struct World {
        capacity: CapacitySchedule,
        schemes: AddressSchemeSchedule,
        hubs: Hubs,
    }

    impl World {
        fn new(first: (Date, Capacity), rest: Vec<(Date, Capacity)>, merge_date: Date) -> World {
            let capacity = CapacitySchedule::collect(first, rest).unwrap();
            World { capacity, schemes: AddressSchemeSchedule::new(merge_date), hubs: Hubs::default() }
        }

        /// The stage `fit`, then `find` and `take`: what `dispatch` does with the hubs.
        fn take(&mut self, vehicle: Vehicle, origin: Depot, g: u64, day: Date) -> Result<Date, Refused> {
            let World { capacity, schemes, hubs } = self;
            let Fitted { day, chargeable, vehicle, origin, .. } =
                fit(capacity, schemes, routed(vehicle, origin, g, day)).map_err(Refused::Fit)?;
            let slot = hubs.find(capacity, schemes, vehicle, origin, &chargeable, day);
            slot.map(|slot| Date::from(slot.take())).map_err(Refused::Dispatch)
        }
    }

    /// A routed order by hand, as `route` would make it: only the vehicle, the origin, the weight and the day matter here.
    fn routed(vehicle: Vehicle, origin: Depot, g: u64, day: Date) -> Routed {
        Routed {
            day: OrderDate::any(day),
            lane: Lane::Local,
            origin,
            chargeable: grams(g),
            distance: Distance::ByLane,
            vehicle,
            extra_days: Days(0),
        }
    }

    // ---- One depot, alone in its province and region; the merger far off

    const FAR_OFF: Date = date!(2030 - 01 - 01);
    const JUNE: Date = date!(2025 - 06 - 01);

    fn ha_noi() -> (Geo, Depot) {
        let geo = Geo::build(&[ProvinceRow { name: "Hà Nội", region: "Bắc" }], &[], &[]).unwrap();
        let depot = geo.provinces.query(&NormalizedName::from("Hà Nội")).unwrap();
        (geo, depot)
    }

    /// A board with Hà Nội's motorbike capacity (none: not listed) and its region's truck capacity, in grams.
    fn capacity(province_g: Option<u64>, region_g: u64) -> Capacity {
        let (_, depot) = ha_noi();
        let mut capacity = Capacity::builder();
        if let Some(g) = province_g {
            capacity.motorbike(depot.legacy, Grams(g)).unwrap();
        }
        capacity.truck(depot.legacy.region(), Grams(region_g)).unwrap();
        capacity.finish()
    }

    /// Hà Nội has 60 kg a day, then only 10 kg from 06-28: data that breaks the spec's promise that capacity never gets smaller.
    fn shrinking() -> (World, Depot) {
        let (_, depot) = ha_noi();
        let world = World::new(
            (JUNE, capacity(Some(60_000), 0)),
            vec![(date!(2025 - 06 - 28), capacity(Some(10_000), 0))],
            FAR_OFF,
        );
        (world, depot)
    }

    #[test]
    fn a_walk_ends_even_when_the_capacity_shrinks() {
        let (mut world, depot) = shrinking();
        let pickups: Vec<Date> =
            (0..14).map(|_| world.take(Vehicle::Motorbike, depot, 10_000, date!(2025 - 06 - 26)).unwrap()).collect();
        let on = |day| pickups.iter().filter(|&&d| d == day).count();
        assert_eq!((on(date!(2025 - 06 - 26)), on(date!(2025 - 06 - 27))), (6, 6)); // 60 kg a day
        assert_eq!((on(date!(2025 - 06 - 28)), on(date!(2025 - 06 - 29))), (1, 1)); // then 10 kg a day
    }

    #[test]
    fn a_slot_dropped_takes_nothing() {
        let (mut world, depot) = shrinking();
        let day = date!(2025 - 06 - 26);
        {
            let World { capacity, schemes, hubs } = &mut world;
            let Fitted { day: order_day, chargeable, .. } =
                fit(capacity, schemes, routed(Vehicle::Motorbike, depot, 60_000, day)).unwrap();
            let slot = hubs.find(capacity, schemes, Vehicle::Motorbike, depot, &chargeable, order_day).unwrap();
            assert_eq!(slot.pickup(), &PickupDate::new(day));
        } // the slot is dropped untaken, as in `dispatch` when the promise fails
        assert_eq!(world.take(Vehicle::Motorbike, depot, 60_000, day), Ok(day)); // the whole day was still there
        assert_eq!(world.take(Vehicle::Motorbike, depot, 60_000, day), Ok(date!(2025 - 06 - 27))); // and now it is taken
    }

    #[test]
    fn a_parcel_heavier_than_the_capacity_on_its_order_day_is_too_heavy() {
        let (mut world, depot) = shrinking();
        let mut take = |g, day| world.take(Vehicle::Motorbike, depot, g, day);
        assert_eq!(take(60_001, date!(2025 - 06 - 26)), Err(Refused::Fit(FitError::TooHeavy))); // 60 kg that day
        assert_eq!(take(11_000, date!(2025 - 06 - 28)), Err(Refused::Fit(FitError::TooHeavy))); // 10 kg that day
        assert_eq!(take(60_000, date!(2025 - 06 - 26)), Ok(date!(2025 - 06 - 26))); // the rejected parcels took no room
    }

    #[test]
    fn an_order_from_a_hub_not_in_the_file_is_fatal_not_too_heavy() {
        let (_, depot) = ha_noi();
        let mut world = World::new((JUNE, capacity(None, 500_000)), vec![], FAR_OFF); // only trucks
        let none = UnlistedHubError { hub: Hub::Motorbike(depot.legacy) };
        let take = world.take(Vehicle::Motorbike, depot, 100_000_000, date!(2025 - 06 - 26));
        assert_eq!(take, Err(Refused::Fit(FitError::UnlistedHub(none))));
    }

    #[test]
    fn a_hub_is_named_by_its_vehicle_and_place() {
        let (geo, depot) = ha_noi();
        assert_eq!(Hub::Motorbike(depot.legacy).name(&geo), "the motorbike hub of Hà Nội");
        assert_eq!(Hub::Truck(depot.legacy.region()).name(&geo), "the truck hub of Bắc");
    }

    #[test]
    fn a_sum_past_u64_does_not_fit_even_a_capacity_of_u64_max() {
        let (_, depot) = ha_noi();
        let mut world = World::new((JUNE, capacity(Some(u64::MAX), 0)), vec![], FAR_OFF);
        let day = date!(2025 - 06 - 26);
        let mut pickup = || world.take(Vehicle::Motorbike, depot, u64::MAX - 1, day).unwrap();
        assert_eq!(pickup(), day);
        assert_eq!(pickup(), date!(2025 - 06 - 27)); // saturating would have put both on 06-26
    }

    /// "Hà Nội" and "TP. Hà Nội" in one entry are one province twice: refused, not one quietly replacing the other.
    #[test]
    fn a_province_twice_in_one_entry_is_refused() {
        let (geo, _) = ha_noi();
        let ha_noi = |spelled| geo.provinces.query(&NormalizedName::from(spelled)).unwrap().legacy;
        let mut capacity = Capacity::builder();
        capacity.motorbike(ha_noi("Hà Nội"), Grams(60_000)).unwrap();
        let twice = capacity.motorbike(ha_noi("TP. Hà Nội"), Grams(40_000));
        assert_eq!(twice, Err(DuplicatedHubError(Hub::Motorbike(ha_noi("Hà Nội")))));
    }

    #[test]
    fn two_capacities_on_one_day_are_refused() {
        let twice = CapacitySchedule::collect(
            (date!(2025 - 07 - 01), capacity(Some(1), 1)),
            [(JUNE, capacity(Some(2), 2)), (JUNE, capacity(Some(3), 3))],
        );
        assert_eq!(twice.err(), Some(DuplicatedCapacityError(JUNE)));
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
        let depot = |name| geo.provinces.query(&NormalizedName::from(name)).unwrap();
        let depots = [depot("Bình Dương"), depot("Hồ Chí Minh")];
        let (bd, hcm) = (depots[0].legacy, depots[1].legacy);
        let capacity = |hubs: &[(Province, u64)]| {
            let mut capacity = Capacity::builder();
            for &(p, g) in hubs {
                capacity.motorbike(p, Grams(g)).unwrap();
            }
            capacity.truck(bd.region(), Grams(20_000)).unwrap();
            capacity.finish()
        };
        let world = World::new(
            (JUNE, capacity(&[(bd, 10_000), (hcm, 12_000)])),
            vec![(MERGER, capacity(&[(hcm, 25_000)]))],
            MERGER,
        );
        (world, depots)
    }

    /// Spec 2.4 rule 6: a Bình Dương order that slips to 1 July takes room in the Hồ Chí Minh hub, so a Hồ Chí Minh order that day finds less.
    #[test]
    fn a_legacy_order_that_slips_past_the_merger_takes_room_in_its_current_hub() {
        let (mut world, [bd, hcm]) = merging();
        let mut take = |origin, g, day| world.take(Vehicle::Motorbike, origin, g, day);
        assert_eq!(take(bd, 10_000, date!(2025 - 06 - 30)), Ok(date!(2025 - 06 - 30))); // Bình Dương's 10 kg, full
        assert_eq!(take(bd, 10_000, date!(2025 - 06 - 30)), Ok(MERGER)); // slips into Hồ Chí Minh
        assert_eq!(take(hcm, 20_000, MERGER), Ok(date!(2025 - 07 - 02))); // 25 kg there, 10 taken
    }

    /// Spec 2.3 (order-0015): 20 kg is heavier than Bình Dương's 10 kg on the order date, so TOO_HEAVY, though Hồ Chí Minh's 25 kg would take it from the merger.
    #[test]
    fn too_heavy_reads_the_hub_of_the_order_date_not_the_one_it_merges_into() {
        let (mut world, [bd, _]) = merging();
        let too_heavy = Err(Refused::Fit(FitError::TooHeavy));
        assert_eq!(world.take(Vehicle::Motorbike, bd, 20_000, date!(2025 - 06 - 30)), too_heavy);
        assert_eq!(world.take(Vehicle::Motorbike, bd, 20_000, MERGER), Ok(MERGER)); // from the merger, its hub is Hồ Chí Minh's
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
            let hub = Hub::of(vehicle, if day < MERGER { origin.legacy } else { origin.current });
            let Grams(daily) = capacity.query(hub).unwrap().on(day);
            let t = taken.entry((hub, day)).or_default();
            if *t + g <= daily {
                *t += g;
                return day;
            }
            day = day.next_day().unwrap();
        }
    }

    /// Motorbike parcels from Hồ Chí Minh as heavy as its daily capacity, each ordered on `from`, one per day: the pickup of each, in arrival order.
    fn whole_days(from: Date, orders: usize) -> Vec<Result<Date, Refused>> {
        let (mut world, [_, hcm]) = merging();
        (0..orders).map(|_| world.take(Vehicle::Motorbike, hcm, 25_000, from)).collect() // Hồ Chí Minh's capacity from the merger on
    }

    /// The last 12 days of the calendar each take a parcel, though the tree, doubling, would pass the calendar's end after the 8th.
    #[test]
    fn the_last_days_of_the_calendar_take_orders() {
        let from = date!(9999 - 12 - 20);
        let days: Vec<Date> = (0..12).map(|i| from + time::Duration::days(i)).collect();
        assert_eq!(whole_days(from, 12), days.into_iter().map(Ok).collect::<Vec<_>>());
    }

    /// With every day to the end of the calendar full, the next parcel has no pickup: `OutOfCalendarError`.
    #[test]
    fn a_parcel_with_no_room_before_the_calendar_ends_is_out_of_calendar() {
        let pickups = whole_days(date!(9999 - 12 - 20), 13);
        assert_eq!(pickups[11], Ok(date!(9999 - 12 - 31)));
        assert_eq!(pickups[12], Err(Refused::Dispatch(DispatchError::OutOfCalendar(OutOfCalendarError))));
    }

    proptest::proptest! {
        /// Through the merger, both vehicles, and order days in any order (some before every day taken so far): the hubs dispatch every order on the day a day-by-day scan would.
        #[test]
        fn hubs_dispatch_as_a_day_by_day_scan(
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
