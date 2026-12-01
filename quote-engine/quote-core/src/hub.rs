/*! Hubs (spec 2.3): where an order is picked up. A hub is a province's room for motorbikes, or a region's for trucks, day by day: its daily room from capacity.json (`CapacitySchedule`, a fact) and what this run has used of it (`Hubs`, the state a run changes).

The merger moves depots between hubs: from its date a depot's hub is the one of its current province. The walk for room asks `AddressingSchedule` which hub applies, period by period, so an order that slips past the merger takes room in its current hub (spec 2.4 rule 6) with no special case.
*/

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, btree_map, hash_map};
use std::fmt;
use std::mem;
use std::num::NonZeroU64;

use segtree::MaxTree;
use time::Date;

use crate::booking::{NotBooked, PickupDate};
use crate::calendar::{OrderDate, OutOfCalendarError};
use crate::geo::{AddressingSchedule, Depot, Geo, Province, Region};
use crate::pricing::ChargeableGrams;
use crate::{Grams, Vehicle};

/// Which hub: a province's, for motorbikes, or a region's, for trucks. Named by the place it serves, so no id leaks.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum HubOf {
    Motorbike(Province),
    Truck(Region),
}

impl HubOf {
    /// The hub `vehicle` leaves from when its depot sits in `province`.
    fn of(vehicle: Vehicle, province: Province) -> HubOf {
        match vehicle {
            Vehicle::Motorbike => HubOf::Motorbike(province),
            Vehicle::Truck => HubOf::Truck(province.region()),
        }
    }

    /// As the data spells it: its province (motorbike) or region (truck), and its vehicle.
    pub fn name(&self, geo: &Geo) -> String {
        match self {
            HubOf::Motorbike(p) => format!("the motorbike hub of {}", geo.provinces.name(*p)),
            HubOf::Truck(r) => format!("the truck hub of {}", geo.regions.name(*r)),
        }
    }
}

// ---- Capacity, as capacity.json has it

/// The daily room of each hub, as one entry of capacity.json lists it. A hub not on it is not in the file that day: retired by the merger, or a province with no motorbike hub. No order may use it (spec 2.1).
#[derive(Debug)]
pub struct Capacity {
    motorbike: HashMap<Province, Grams>,
    truck: HashMap<Region, Grams>,
}

/// A hub listed twice in one entry: two rooms for one, and neither may replace the other, so the load stops. Names normalise, so two spellings of one province are twice.
#[derive(PartialEq, Eq, Debug)]
pub struct DuplicatedHub(pub HubOf);

/// Takes one entry's rooms, each hub once, and nothing else. Becomes a `Capacity` by `finish`.
#[derive(Default, Debug)]
pub struct CapacityBuilder {
    motorbike: HashMap<Province, Grams>,
    truck: HashMap<Region, Grams>,
}

impl CapacityBuilder {
    /// A province's daily motorbike room.
    pub fn motorbike(&mut self, province: Province, room: Grams) -> Result<(), DuplicatedHub> {
        match self.motorbike.entry(province) {
            hash_map::Entry::Occupied(_) => Err(DuplicatedHub(HubOf::Motorbike(province))),
            hash_map::Entry::Vacant(e) => {
                e.insert(room);
                Ok(())
            }
        }
    }

    /// A region's daily truck room.
    pub fn truck(&mut self, region: Region, room: Grams) -> Result<(), DuplicatedHub> {
        match self.truck.entry(region) {
            hash_map::Entry::Occupied(_) => Err(DuplicatedHub(HubOf::Truck(region))),
            hash_map::Entry::Vacant(e) => {
                e.insert(room);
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

    /// The daily room of `hub`; `None` when it is not listed.
    fn get(&self, hub: HubOf) -> Option<Grams> {
        match hub {
            HubOf::Motorbike(p) => self.motorbike.get(&p),
            HubOf::Truck(r) => self.truck.get(&r),
        }
        .copied()
    }
}

// ---- CapacitySchedule: capacity by date

/// Capacity by date: each `Capacity` from the date it takes effect until the next, and the first from the beginning of time: spec 2.1 promises it is posted no later than the first fuel prices (`calendar::CalendarStartDate`), so this is its own room on every order date.
#[derive(Debug)]
pub struct CapacitySchedule {
    start: Date,
    first: Capacity,
    later: BTreeMap<Date, Capacity>,
}

/// Two capacities take effect on one day: neither may replace the other, so the load stops.
#[derive(PartialEq, Eq, Debug)]
pub struct DuplicatedCapacity(pub Date);

/// On `day`, capacity.json lists no room for `hub`, though an order takes room there: the walk's refusal, in ids. Not a rejection: the orders or the data folder break a promise of spec 2.1 (orders only use hubs that are in the file; each board is complete), so no answer would be right. `NoHubError::new` names it, where the names are at hand.
#[derive(PartialEq, Eq, Debug)]
pub struct NoHub {
    pub hub: HubOf,
    pub day: Date,
}

/// `NoHub`, named: the run stops and says which hub, on which day.
#[derive(PartialEq, Eq, Debug)]
pub struct NoHubError {
    hub: String,
    day: Date,
}

impl NoHubError {
    pub fn new(geo: &Geo, refused: NoHub) -> NoHubError {
        let NoHub { hub, day } = refused;
        NoHubError { hub: hub.name(geo), day }
    }
}

impl fmt::Display for NoHubError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let NoHubError { hub, day } = self;
        write!(
            f,
            "{hub} has no capacity in capacity.json on {day} (spec 2.1: orders only use hubs that are in the file)"
        )
    }
}

impl std::error::Error for NoHubError {}

impl CapacitySchedule {
    /// Each row is a capacity and the day it takes effect, in any order. `first` is any one of them: a schedule has at least one.
    pub fn collect(
        first: (Date, Capacity),
        rest: impl IntoIterator<Item = (Date, Capacity)>,
    ) -> Result<CapacitySchedule, DuplicatedCapacity> {
        let (mut start, mut first) = first;
        let mut later = BTreeMap::new();
        for (day, capacity) in rest {
            let (day, capacity) = match day.cmp(&start) {
                Ordering::Equal => return Err(DuplicatedCapacity(day)),
                Ordering::Less => (mem::replace(&mut start, day), mem::replace(&mut first, capacity)), // the earlier one starts; the other is a change
                Ordering::Greater => (day, capacity),
            };
            match later.entry(day) {
                btree_map::Entry::Occupied(_) => return Err(DuplicatedCapacity(day)),
                btree_map::Entry::Vacant(e) => {
                    e.insert(capacity);
                }
            }
        }
        Ok(CapacitySchedule { start, first, later })
    }

    /// The date of the first capacity: the walk grows no further back than it, nor than the day it looks for.
    pub(crate) fn start(&self) -> Date {
        self.start
    }

    /// The capacity in force on `day`: the latest on or before it; before every later one, the first.
    fn on(&self, day: Date) -> &Capacity {
        let CapacitySchedule { first, later, .. } = self;
        later.range(..=day).next_back().map_or(first, |(_, capacity)| capacity)
    }

    /// The daily room of `hub` on `day`. Fails when it is not listed that day.
    fn room(&self, hub: HubOf, day: Date) -> Result<Grams, NoHub> {
        self.on(day).get(hub).ok_or(NoHub { hub, day })
    }
}

// ---- Hubs: what the run has used

/// What this run has used of each hub: the one piece of state a run changes. A hub enters the first time an order takes room there.
#[derive(Default, Debug)]
pub struct Hubs(HashMap<HubOf, Used>);

impl Hubs {
    /** Finds room for `chargeable` on the first day from `order_day` on that has it left, in the hub of that day, and takes none: the `Slot` holds the day, and `Slot::take` takes it. A slot dropped takes nothing, so a step between the two that fails (the promise, in `book`) leaves the hubs as they were. The search may add days to a hub, each with its full room: no room is used.

    TOO_HEAVY first, the last check of spec 2.3: heavier than the daily room of its hub on the order date, even if a later hub, after the merger, is larger. It reads the room alone, never what is used, so a rejected parcel takes no room. A hub not listed on the order date is `NoHub`, before TOO_HEAVY, so a fatal error is never hidden behind a rejection.

    Then the walk: period by period, in the hub the addressing gives, until a day has room. The spec promises room never gets smaller (2.1), so a parcel within the order day's room finds a day; on data that breaks the promise the walk may run to the end of the calendar, `OutOfCalendarError`, never a wrong day.
    */
    pub fn find(
        &mut self,
        capacity: &CapacitySchedule,
        addressing: &AddressingSchedule,
        vehicle: Vehicle,
        origin: Depot,
        chargeable: &ChargeableGrams,
        order_day: OrderDate,
    ) -> Result<Slot<'_>, NotBooked> {
        let Hubs(hubs) = self;
        let day = Date::from(order_day);
        let g = chargeable.positive();
        let hub_on = |d: Date| HubOf::of(vehicle, addressing.on(d).province(origin));

        if Grams(g.get()) > capacity.room(hub_on(day), day)? {
            return Err(NotBooked::TooHeavy);
        }

        let mut from = day;
        let (hub, i, pickup) = loop {
            let rooms = Rooms { capacity, hub: hub_on(from) };
            let used = hubs.entry(rooms.hub).or_insert_with(|| Used { first: from, left: MaxTree::default() });
            let end = addressing.change_after(from);
            match (used.find_before(&rooms, g, from, end)?, end) {
                (Some((i, pickup)), _) => break (rooms.hub, i, pickup),
                (None, Some(end)) => from = end, // no room before the hub changes: on in the next one
                (None, None) => return Err(OutOfCalendarError.into()), // every day to the end of the calendar is full
            }
        };
        // The slot borrows the hub again: today's borrow checker refuses a borrow returned from inside the loop. The search just put the hub in, so nothing is inserted here.
        let used = hubs.entry(hub).or_insert_with(|| Used { first: from, left: MaxTree::default() });
        Ok(Slot { used, i, g: g.get(), pickup })
    }
}

/// One hub's rooms, read from the schedule as the walk reaches each day.
struct Rooms<'a> {
    capacity: &'a CapacitySchedule,
    hub: HubOf,
}

impl Rooms<'_> {
    /// A day's full room. Not listed that day: `NoHub`, never an empty day, so a broken promise stops the run rather than moving a pickup.
    fn full(&self, day: Date) -> Result<u64, NoHub> {
        let Grams(room) = self.capacity.room(self.hub, day)?;
        Ok(room)
    }
}

/// The grams left on each day of a hub, from `first` on, in a max segment tree, so "the first day from `d` with `g` left" is O(log days) (DESIGN §9). A day enters with its full room the first time a search reaches it, so days nobody asked for cost nothing.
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

    /// Makes `day` one of its days: back to it if it is before `first` (doubling the days, so moves back are rare, but never before capacity starts), and on to it.
    fn reach(&mut self, rooms: &Rooms, day: Date) -> Result<(), NotBooked> {
        if day < self.first {
            let doubled =
                (self.first.to_julian_day() - self.left.len() as i32).max(rooms.capacity.start().to_julian_day()); // the day itself is kept below
            let first = Date::from_julian_day(day.to_julian_day().min(doubled)).map_err(|_| OutOfCalendarError)?;
            let mut left = MaxTree::default();
            let mut d = first;
            while d < self.first {
                left.push(rooms.full(d)?);
                d = d.next_day().ok_or(OutOfCalendarError)?;
            }
            for i in 0..self.left.len() {
                left.push(self.left.get(i));
            }
            *self = Used { first, left };
        }
        self.fill(rooms, self.index(day) + 1)
    }

    /// Adds days at the end until there are `n`.
    fn fill(&mut self, rooms: &Rooms, n: usize) -> Result<(), NotBooked> {
        while self.left.len() < n {
            let day = self.day(self.left.len())?;
            self.left.push(rooms.full(day)?);
        }
        Ok(())
    }

    /// The first day from `from` with `g` left, before `end` (`None`: to the end of the calendar): its index and its date; `None` when no such day has it. Takes nothing. Days enter as the search needs them, doubling, never past `end`.
    fn find_before(
        &mut self,
        rooms: &Rooms,
        g: NonZeroU64,
        from: Date,
        end: Option<Date>,
    ) -> Result<Option<(usize, PickupDate)>, NotBooked> {
        self.reach(rooms, from)?;
        let start = self.index(from);
        let stop = end.map_or(self.index(Date::MAX) + 1, |end| self.index(end)); // the days searched: before `stop`
        loop {
            if let Some(i) = self.left.first_at_least(start, g).filter(|&i| i < stop) {
                return Ok(Some((i, PickupDate::new(self.day(i)?))));
            }
            if self.left.len() >= stop {
                return Ok(None);
            }
            self.fill(rooms, (2 * self.left.len()).min(stop))?;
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
    use crate::geo::Geo;
    use crate::geo::build::{MappingRow, ProvinceRow};
    use crate::pricing::Parcel;
    use quote_utils::name::NormalizedName;

    fn grams(g: u64) -> ChargeableGrams {
        Parcel::WeightOnly(NonZeroU64::new(g).unwrap()).chargeable().unwrap()
    }

    /// The schedules a walk reads, and the hubs it changes.
    struct World {
        capacity: CapacitySchedule,
        addressing: AddressingSchedule,
        hubs: Hubs,
    }

    impl World {
        fn new(first: (Date, Capacity), rest: Vec<(Date, Capacity)>, merge_date: Date) -> World {
            let capacity = CapacitySchedule::collect(first, rest).unwrap();
            World { capacity, addressing: AddressingSchedule::new(merge_date), hubs: Hubs::default() }
        }

        fn take(&mut self, vehicle: Vehicle, origin: Depot, g: u64, day: Date) -> Result<Date, NotBooked> {
            let World { capacity, addressing, hubs } = self;
            hubs.find(capacity, addressing, vehicle, origin, &grams(g), OrderDate::any(day))
                .map(|slot| Date::from(slot.take()))
        }
    }

    // ---- One depot, alone in its province and region; the merger far off

    const FAR_OFF: Date = date!(2030 - 01 - 01);
    const JUNE: Date = date!(2025 - 06 - 01);

    fn ha_noi() -> (Geo, Depot) {
        let geo = Geo::build(&[ProvinceRow { name: "Hà Nội", region: "Bắc" }], &[], &[]).unwrap();
        let depot = geo.depots.get(geo.provinces.query(&NormalizedName::from("Hà Nội")).unwrap());
        (geo, depot)
    }

    /// Hà Nội's motorbike room (none: not listed) and its region's truck room, in grams.
    fn capacity(province_g: Option<u64>, region_g: u64) -> Capacity {
        let (_, depot) = ha_noi();
        let mut capacity = Capacity::builder();
        if let Some(g) = province_g {
            capacity.motorbike(depot.legacy, Grams(g)).unwrap();
        }
        capacity.truck(depot.legacy.region(), Grams(region_g)).unwrap();
        capacity.finish()
    }

    /// Hà Nội has 60 kg a day, then only 10 kg from 06-28: data that breaks the spec's promise that room never gets smaller.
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
    fn a_walk_ends_even_when_the_room_shrinks() {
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
            let World { capacity, addressing, hubs } = &mut world;
            let slot = hubs
                .find(capacity, addressing, Vehicle::Motorbike, depot, &grams(60_000), OrderDate::any(day))
                .unwrap();
            assert_eq!(slot.pickup(), &PickupDate::new(day));
        } // the slot is dropped untaken, as in `book` when the promise fails
        assert_eq!(world.take(Vehicle::Motorbike, depot, 60_000, day), Ok(day)); // the whole day was still there
        assert_eq!(world.take(Vehicle::Motorbike, depot, 60_000, day), Ok(date!(2025 - 06 - 27))); // and now it is taken
    }

    #[test]
    fn a_parcel_heavier_than_the_room_on_its_order_day_is_too_heavy() {
        let (mut world, depot) = shrinking();
        let mut take = |g, day| world.take(Vehicle::Motorbike, depot, g, day);
        assert_eq!(take(60_001, date!(2025 - 06 - 26)), Err(NotBooked::TooHeavy)); // 60 kg that day
        assert_eq!(take(11_000, date!(2025 - 06 - 28)), Err(NotBooked::TooHeavy)); // 10 kg that day
        assert_eq!(take(60_000, date!(2025 - 06 - 26)), Ok(date!(2025 - 06 - 26))); // the rejected parcels took no room
    }

    #[test]
    fn an_order_from_a_hub_not_in_the_file_is_fatal_not_too_heavy() {
        let (_, depot) = ha_noi();
        let mut world = World::new((JUNE, capacity(None, 500_000)), vec![], FAR_OFF); // only trucks
        let day = date!(2025 - 06 - 26);
        let none = NoHub { hub: HubOf::Motorbike(depot.legacy), day };
        assert_eq!(world.take(Vehicle::Motorbike, depot, 100_000_000, day), Err(NotBooked::NoHub(none)));
    }

    #[test]
    fn no_hub_names_the_hub_and_the_day() {
        let (geo, depot) = ha_noi();
        let none = NoHub { hub: HubOf::Motorbike(depot.legacy), day: date!(2025 - 06 - 26) };
        assert_eq!(
            NoHubError::new(&geo, none).to_string(),
            "the motorbike hub of Hà Nội has no capacity in capacity.json on 2025-06-26 (spec 2.1: orders only use hubs that are in the file)"
        );
    }

    /// Hà Nội is left out from 06-28 though it is not retired: an order whose walk reaches that day stops the run, rather than finding the day empty.
    #[test]
    fn a_walk_that_reaches_a_day_its_hub_is_not_listed_is_fatal() {
        let (_, depot) = ha_noi();
        let mut world = World::new(
            (JUNE, capacity(Some(10_000), 500_000)),
            vec![(date!(2025 - 06 - 28), capacity(None, 500_000))],
            FAR_OFF,
        );
        let day = date!(2025 - 06 - 26);
        assert_eq!(world.take(Vehicle::Motorbike, depot, 10_000, day), Ok(day));
        assert_eq!(world.take(Vehicle::Motorbike, depot, 10_000, day), Ok(date!(2025 - 06 - 27)));
        let none = NoHub { hub: HubOf::Motorbike(depot.legacy), day: date!(2025 - 06 - 28) };
        assert_eq!(world.take(Vehicle::Motorbike, depot, 10_000, day), Err(NotBooked::NoHub(none)));
    }

    #[test]
    fn a_sum_past_u64_does_not_fit_even_a_room_of_u64_max() {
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
        let ha_noi = |spelled| geo.provinces.query(&NormalizedName::from(spelled)).unwrap();
        let mut capacity = Capacity::builder();
        capacity.motorbike(ha_noi("Hà Nội"), Grams(60_000)).unwrap();
        let twice = capacity.motorbike(ha_noi("TP. Hà Nội"), Grams(40_000));
        assert_eq!(twice, Err(DuplicatedHub(HubOf::Motorbike(ha_noi("Hà Nội")))));
    }

    #[test]
    fn two_capacities_on_one_day_are_refused() {
        let twice = CapacitySchedule::collect(
            (date!(2025 - 07 - 01), capacity(Some(1), 1)),
            [(JUNE, capacity(Some(2), 2)), (JUNE, capacity(Some(3), 3))],
        );
        assert_eq!(twice.err(), Some(DuplicatedCapacity(JUNE)));
    }

    // ---- The merger: Bình Dương joins Hồ Chí Minh on 07-01

    const MERGER: Date = date!(2025 - 07 - 01);

    /// Bình Dương joins Hồ Chí Minh on 07-01; one region. The merged province is larger, so every hub keeps room (spec 2.1).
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
        let province = |name| geo.provinces.query(&NormalizedName::from(name)).unwrap();
        let (bd, hcm) = (province("Bình Dương"), province("Hồ Chí Minh"));
        let depots = [geo.depots.get(bd), geo.depots.get(hcm)];
        let capacity = |rooms: &[(Province, u64)]| {
            let mut capacity = Capacity::builder();
            for &(p, g) in rooms {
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
        let too_heavy = Err(NotBooked::TooHeavy);
        assert_eq!(world.take(Vehicle::Motorbike, bd, 20_000, date!(2025 - 06 - 30)), too_heavy);
        assert_eq!(world.take(Vehicle::Motorbike, bd, 20_000, MERGER), Ok(MERGER)); // from the merger, its hub is Hồ Chí Minh's
    }

    /// The spec's definition, one day at a time: the hub of each day by the side of the merger it is on, its room from that day's capacity.
    fn naive(
        capacity: &CapacitySchedule,
        taken: &mut HashMap<(HubOf, Date), u64>,
        vehicle: Vehicle,
        origin: Depot,
        g: u64,
        from: Date,
    ) -> Date {
        let mut day = from;
        loop {
            let hub = HubOf::of(vehicle, if day < MERGER { origin.legacy } else { origin.current });
            let Grams(room) = capacity.room(hub, day).unwrap();
            let t = taken.entry((hub, day)).or_default();
            if *t + g <= room {
                *t += g;
                return day;
            }
            day = day.next_day().unwrap();
        }
    }

    /// Whole-room motorbike parcels from Hồ Chí Minh, each ordered on `from`, one per day: the pickup of each, in arrival order.
    fn whole_days(from: Date, orders: usize) -> Vec<Result<Date, NotBooked>> {
        let (mut world, [_, hcm]) = merging();
        (0..orders).map(|_| world.take(Vehicle::Motorbike, hcm, 25_000, from)).collect() // Hồ Chí Minh's room from the merger on
    }

    /// The last 12 days of the calendar each take a parcel, though the tree, doubling, would pass the calendar's end after the 8th.
    #[test]
    fn the_last_days_of_the_calendar_take_bookings() {
        let from = date!(9999 - 12 - 20);
        let days: Vec<Date> = (0..12).map(|i| from + time::Duration::days(i)).collect();
        assert_eq!(whole_days(from, 12), days.into_iter().map(Ok).collect::<Vec<_>>());
    }

    /// With every day to the end of the calendar full, the next parcel has no pickup: `OutOfCalendarError`.
    #[test]
    fn a_parcel_with_no_room_before_the_calendar_ends_is_out_of_calendar() {
        let pickups = whole_days(date!(9999 - 12 - 20), 13);
        assert_eq!(pickups[11], Ok(date!(9999 - 12 - 31)));
        assert_eq!(pickups[12], Err(NotBooked::OutOfCalendar(OutOfCalendarError)));
    }

    proptest::proptest! {
        /// Through the merger, both vehicles, and order days in any order (some before every day booked so far): the hubs book every order on the day a day-by-day scan would.
        #[test]
        fn hubs_book_as_a_day_by_day_scan(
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
