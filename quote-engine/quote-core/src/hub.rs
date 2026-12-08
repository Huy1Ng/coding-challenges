/*! Hubs (spec 2.3): where an order is picked up. A hub is a province's, for motorbikes, or a region's, for trucks: its daily capacity from capacity.json, by date (`CapacitySchedule`, a fact), and the room left of it, what this run has not yet used (`Hubs`, the state a run changes). The spec's words: capacity is the daily kg; room is what is still free.

A hub is looked up by `CapacitySchedule::query`, which says `None` when capacity.json does not list it; spec 2.1 promises orders only use hubs that are in the file, so a miss is `UnlistedHubError`, raised by whoever asked: `fit` for the order day's hub, `Hubs::find` for a later one.

A hub knows nothing of the merger. Which hub serves an order on which day is `dispatch`'s: it asks `MergerDate::pickup_period`, period by period, and each hub only for its own days.
*/

use std::collections::{HashMap, hash_map};
use std::num::NonZeroU64;

use time::Date;

use crate::calendar::OutOfCalendarError;
use crate::collections::{DuplicatedKeyError, MaxTree, NonEmpty, StepFunction};
use crate::dispatch::DispatchError;
use crate::geo::{Geo, Province, Region};
use crate::pricing::ChargeableGrams;
use crate::{Days, Grams, Vehicle};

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
            Hub::Motorbike(p) => format!("the motorbike hub of {}", geo.province_name(*p)),
            Hub::Truck(r) => format!("the truck hub of {}", geo.region_name(*r)),
        }
    }
}

// ---- CapacityBoard, as capacity.json has it

/// A capacity board (spec 2.1): the daily capacity of each hub it lists, in force from `effective_from` until the next board. `CapacitySchedule::collect` reads every board into each hub's daily capacity by date.
#[derive(Debug)]
pub struct CapacityBoard {
    effective_from: Date,
    motorbike: HashMap<Province, Grams>,
    truck: HashMap<Region, Grams>,
}

/// A hub listed twice on one board: two capacities for one, and neither may replace the other, so the load stops. Names normalise, so two spellings of one province are twice.
#[derive(PartialEq, Eq, Debug)]
pub struct DuplicatedHubError(pub Hub);

/// Takes one board's capacities, each hub once, and nothing else. Becomes a `CapacityBoard` by `finish`.
#[derive(Debug)]
pub struct CapacityBoardBuilder {
    effective_from: Date,
    motorbike: HashMap<Province, Grams>,
    truck: HashMap<Region, Grams>,
}

impl CapacityBoardBuilder {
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

    pub fn finish(self) -> CapacityBoard {
        let CapacityBoardBuilder { effective_from, motorbike, truck } = self;
        CapacityBoard { effective_from, motorbike, truck }
    }
}

impl CapacityBoard {
    /// A board in force from `effective_from`, with no hub yet.
    pub fn builder(effective_from: Date) -> CapacityBoardBuilder {
        CapacityBoardBuilder { effective_from, motorbike: HashMap::new(), truck: HashMap::new() }
    }
}

// ---- CapacitySchedule: each hub's daily capacity by date

/// An order's origin has no hub in capacity.json for its vehicle. Not a rejection: the order breaks a promise of spec 2.1 (orders only use hubs that are in the file), so no answer would be right. Holds the hub, not its name: whoever shows it spells it (`Hub::name`).
#[derive(PartialEq, Eq, Debug)]
pub struct UnlistedHubError {
    pub hub: Hub,
}

/** Every hub of capacity.json, each with its daily capacity by date: each value from the board that lists it, the first in force from the beginning of time. Fixed once `collect` builds it.

Spec 2.1: every board lists every hub but the ones the merger retires from its date, and `dispatch` asks a retired hub only for days before the merger, so each value is the board's on every day it is asked.
*/
#[derive(Debug)]
pub struct CapacitySchedule {
    hubs: HashMap<Hub, StepFunction<Date, Grams>>,
}

impl CapacitySchedule {
    /// The boards in any order; two on one day are refused, since neither may replace the other. They are caught at the first hub both list: spec 2.1 promises each board lists every hub, so two boards on one day share one.
    pub fn collect(boards: NonEmpty<CapacityBoard>) -> Result<CapacitySchedule, DuplicatedKeyError<Date>> {
        let NonEmpty { first, rest } = boards;
        let mut hubs = HashMap::<Hub, StepFunction<Date, Grams>>::new();
        for board in [first].into_iter().chain(rest) {
            let CapacityBoard { effective_from: day, motorbike, truck } = board;
            let listed = motorbike.into_iter().map(|(p, g)| (Hub::Motorbike(p), g));
            for (hub, g) in listed.chain(truck.into_iter().map(|(r, g)| (Hub::Truck(r), g))) {
                match hubs.entry(hub) {
                    hash_map::Entry::Occupied(mut e) => e.get_mut().insert(day, g)?,
                    hash_map::Entry::Vacant(e) => {
                        e.insert(StepFunction::new(day, g));
                    }
                }
            }
        }
        Ok(CapacitySchedule { hubs })
    }

    /// The daily capacity of `hub` by date; `None` when capacity.json does not list it. The caller says what a miss means: `fit` and the walk both stop the order with `UnlistedHubError`.
    pub(crate) fn query(&self, hub: Hub) -> Option<&StepFunction<Date, Grams>> {
        self.hubs.get(&hub)
    }
}

// ---- Hubs: what the run has used

/// What this run has used of each hub: the one piece of state a run changes. A hub enters the first time an order takes room there.
#[derive(Default, Debug)]
pub struct Hubs(HashMap<Hub, Used>);

impl Hubs {
    /** Finds room for `chargeable` in `hub`: the first day from `from` on, before `next_start` (`None`: to the end of the calendar), that has it left; `None` when no such day has it. Takes none: the `PickupSlot` holds the day, and `PickupSlot::book` takes it, after the promise. A slot dropped, or a promise that fails, takes nothing, so the hubs stay as they were. The search may add days to the hub, each with its full capacity: no room is used.

    A hub capacity.json does not list stops it with `UnlistedHubError`, before any room is taken. Why the days end before `next_start` is not the hub's to know: which hub serves which days is the caller's (`dispatch`).
    */
    pub(crate) fn find(
        &mut self,
        capacity: &CapacitySchedule,
        hub: Hub,
        chargeable: &ChargeableGrams,
        from: Date,
        next_start: Option<Date>,
    ) -> Result<Option<PickupSlot<'_>>, DispatchError> {
        let Hubs(hubs) = self;
        let g = chargeable.positive();
        let daily = capacity.query(hub).ok_or(UnlistedHubError { hub })?; // before any room is taken
        let used = hubs.entry(hub).or_insert_with(|| Used { first: from, left: MaxTree::default() });
        let found = used.find_before(daily, g, from, next_start)?;
        Ok(found.map(|(i, pickup)| PickupSlot { used, i, g: g.get(), pickup }))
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
    fn reach(&mut self, capacity: &StepFunction<Date, Grams>, day: Date) -> Result<(), OutOfCalendarError> {
        if day < self.first {
            let doubled =
                (self.first.to_julian_day() - self.left.len() as i32).max(capacity.first_key().to_julian_day()); // the day itself is kept below
            let first = Date::from_julian_day(day.to_julian_day().min(doubled)).map_err(|_| OutOfCalendarError)?;
            let mut left = MaxTree::default();
            let mut d = first;
            while d < self.first {
                let &Grams(g) = capacity.at(d);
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
    fn fill(&mut self, capacity: &StepFunction<Date, Grams>, n: usize) -> Result<(), OutOfCalendarError> {
        while self.left.len() < n {
            let &Grams(g) = capacity.at(self.day(self.left.len())?);
            self.left.push(g);
        }
        Ok(())
    }

    /// The first day from `from` with `g` left, before `end` (`None`: to the end of the calendar): its index and its date; `None` when no such day has it. Takes nothing. Days enter as the search needs them, doubling, never past `end`.
    fn find_before(
        &mut self,
        capacity: &StepFunction<Date, Grams>,
        g: NonZeroU64,
        from: Date,
        next_start: Option<Date>,
    ) -> Result<Option<(usize, PickupDate)>, OutOfCalendarError> {
        self.reach(capacity, from)?;
        let start = self.index(from);
        let stop = next_start.map_or(self.index(Date::MAX) + 1, |next_start| self.index(next_start)); // the days searched: before `stop`
        loop {
            let found = self.left.first_at_least(start, g).filter(|&i| i < stop);
            let searched_all = self.left.len() >= stop;
            match (found, searched_all) {
                (Some(i), _) => return Ok(Some((i, PickupDate(self.day(i)?)))),
                (None, true) => return Ok(None),
                (None, false) => self.fill(capacity, (2 * self.left.len()).min(stop))?,
            }
        }
    }
}

/// The day an order is picked up: the first day from its order date on with room in its hub. Only a hub makes one, for the day it finds room, and the slot hands it over only on `PickupSlot::book`, once the room is taken. It reads as a `Date` (`From`), never the other way.
#[derive(PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct PickupDate(Date);

impl From<&PickupDate> for Date {
    fn from(pickup: &PickupDate) -> Date {
        let &PickupDate(day) = pickup;
        day
    }
}

impl From<PickupDate> for Date {
    fn from(pickup: PickupDate) -> Date {
        let PickupDate(day) = pickup;
        day
    }
}

/** Room found for one parcel and not yet taken (`Hubs::find`). Dropping it takes nothing.

It borrows the hubs, so nothing changes them while it lives: day `i` still has `g` left and its index still names it when `book` runs. `book` consumes it, so one find takes room once.
*/
pub struct PickupSlot<'a> {
    used: &'a mut Used,
    i: usize,
    g: u64,
    pickup: PickupDate, // day `i`, worked out by the search
}

impl PickupSlot<'_> {
    /// Works out the promise (the pickup plus transit, then plus the extra days for distance), then takes the room. The one call that takes room, and the promise comes first, so a promise past the calendar takes nothing.
    pub fn book(self, transit: Days, extra_days: Days) -> Result<Booking, OutOfCalendarError> {
        let PickupSlot { used, i, g, pickup } = self;
        let promised = PromisedDate(extra_days.after(transit.after(Date::from(&pickup))?)?); // before the write
        used.left.set(i, used.left.get(i) - g); // the search found at least `g`, and nothing has changed since
        Ok(Booking { pickup, promised })
    }
}

/// Room taken: the day the parcel is picked up and the day it is promised. Only `PickupSlot::book` makes one.
pub struct Booking {
    pub pickup: PickupDate,
    pub promised: PromisedDate,
}

/// The day a parcel is promised to arrive: its pickup, plus transit, plus any extra days for distance. Only `PickupSlot::book` makes one, from a pickup; it reads as a `Date` (`From`), never the other way.
#[derive(PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct PromisedDate(Date);

impl From<PromisedDate> for Date {
    fn from(promised: PromisedDate) -> Date {
        let PromisedDate(day) = promised;
        day
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use time::macros::date;

    use super::*;
    use crate::geo::Geo;
    use crate::geo::build::ProvinceRow;
    use crate::pricing::Parcel;
    use quote_utils::name::NormalizedName;

    pub(crate) fn grams(g: u64) -> ChargeableGrams {
        Parcel::WeightOnly(NonZeroU64::new(g).unwrap()).chargeable().unwrap()
    }

    /// The capacity a search reads, and the hubs it changes.
    struct World {
        capacity: CapacitySchedule,
        hubs: Hubs,
    }

    impl World {
        fn new(boards: NonEmpty<CapacityBoard>) -> World {
            World { capacity: CapacitySchedule::collect(boards).unwrap(), hubs: Hubs::default() }
        }

        /// `find` to the end of the calendar, then `book` with no days to add: the pickup, or `None` when no day is left.
        fn take(&mut self, hub: Hub, g: u64, day: Date) -> Result<Option<Date>, DispatchError> {
            let World { capacity, hubs } = self;
            let Some(pickup_slot) = hubs.find(capacity, hub, &grams(g), day, None)? else {
                return Ok(None);
            };
            let Booking { pickup, .. } = pickup_slot.book(Days(0), Days(0))?;
            Ok(Some(Date::from(pickup)))
        }
    }

    // ---- One hub: Hà Nội's

    pub(crate) const JUNE: Date = date!(2025 - 06 - 01);

    fn ha_noi() -> (Geo, Province) {
        let geo = Geo::build(&[ProvinceRow { name: "Hà Nội", region: "Bắc" }], &[], &[]).unwrap();
        let province = geo.query_province(&NormalizedName::from("Hà Nội")).unwrap();
        (geo, province)
    }

    /// A board from `effective_from` with Hà Nội's motorbike capacity (none: not listed) and its region's truck capacity, in grams.
    fn board(effective_from: Date, province_g: Option<u64>, region_g: u64) -> CapacityBoard {
        let (_, province) = ha_noi();
        let mut board = CapacityBoard::builder(effective_from);
        if let Some(g) = province_g {
            board.motorbike(province, Grams(g)).unwrap();
        }
        board.truck(province.region(), Grams(region_g)).unwrap();
        board.finish()
    }

    /// Hà Nội has 60 kg a day, then only 10 kg from 06-28: data that breaks the spec's promise that capacity never gets smaller.
    pub(crate) fn shrinking() -> NonEmpty<CapacityBoard> {
        NonEmpty { first: board(JUNE, Some(60_000), 0), rest: vec![board(date!(2025 - 06 - 28), Some(10_000), 0)] }
    }

    fn motorbike() -> Hub {
        let (_, province) = ha_noi();
        Hub::Motorbike(province)
    }

    #[test]
    fn a_promise_past_the_calendar_takes_nothing() {
        let mut world = World::new(shrinking());
        let day = date!(2025 - 06 - 26);
        {
            let World { capacity, hubs } = &mut world;
            let pickup_slot = hubs.find(capacity, motorbike(), &grams(60_000), day, None).unwrap().unwrap();
            assert!(matches!(pickup_slot.book(Days(u32::MAX), Days(0)), Err(OutOfCalendarError)));
        }
        assert_eq!(world.take(motorbike(), 60_000, day), Ok(Some(day)), "the whole day was still there");
        assert_eq!(world.take(motorbike(), 60_000, day), Ok(Some(date!(2025 - 06 - 27))), "and now it is taken");
    }

    #[test]
    fn a_search_stops_before_its_end() {
        let mut world = World::new(shrinking());
        let (day, next_start) = (date!(2025 - 06 - 26), date!(2025 - 06 - 27));
        let World { capacity, hubs } = &mut world;
        let first = hubs.find(capacity, motorbike(), &grams(60_000), day, Some(next_start)).unwrap().unwrap();
        let Booking { pickup, .. } = first.book(Days(0), Days(0)).unwrap();
        assert_eq!(Date::from(pickup), day);
        assert!(
            hubs.find(capacity, motorbike(), &grams(1), day, Some(next_start)).unwrap().is_none(),
            "06-27 has room, but is not searched"
        );
    }

    #[test]
    fn a_sum_past_u64_does_not_fit_even_a_capacity_of_u64_max() {
        let mut world = World::new(NonEmpty::new(board(JUNE, Some(u64::MAX), 0)));
        let day = date!(2025 - 06 - 26);
        let mut pickup = || world.take(motorbike(), u64::MAX - 1, day).unwrap().unwrap();
        assert_eq!(pickup(), day);
        assert_eq!(pickup(), date!(2025 - 06 - 27), "saturating would have put both on 06-26");
    }

    /// "Hà Nội" and "TP. Hà Nội" on one board are one province twice: refused, not one quietly replacing the other.
    #[test]
    fn a_province_twice_on_one_board_is_refused() {
        let (geo, _) = ha_noi();
        let ha_noi = |spelled| geo.query_province(&NormalizedName::from(spelled)).unwrap();
        let mut board = CapacityBoard::builder(JUNE);
        board.motorbike(ha_noi("Hà Nội"), Grams(60_000)).unwrap();
        let twice = board.motorbike(ha_noi("TP. Hà Nội"), Grams(40_000));
        assert_eq!(twice, Err(DuplicatedHubError(Hub::Motorbike(ha_noi("Hà Nội")))));
    }

    /// Parcels as heavy as Hà Nội's 25 kg daily capacity, each ordered on `from`, one per day: the pickup of each, in arrival order.
    fn whole_days(from: Date, orders: usize) -> Vec<Option<Date>> {
        let mut world = World::new(NonEmpty::new(board(JUNE, Some(25_000), 0)));
        (0..orders).map(|_| world.take(motorbike(), 25_000, from).unwrap()).collect()
    }

    /// The last 12 days of the calendar each take a parcel, though the tree, doubling, would pass the calendar's end after the 8th.
    #[test]
    fn the_last_days_of_the_calendar_take_orders() {
        let from = date!(9999 - 12 - 20);
        let days: Vec<Date> = (0..12).map(|i| from + time::Duration::days(i)).collect();
        assert_eq!(whole_days(from, 12), days.into_iter().map(Some).collect::<Vec<_>>());
    }

    /// With every day to the end of the calendar full, a search to the end finds none.
    #[test]
    fn a_full_calendar_has_no_day() {
        let pickups = whole_days(date!(9999 - 12 - 20), 13);
        assert_eq!(pickups[11], Some(date!(9999 - 12 - 31)));
        assert_eq!(pickups[12], None);
    }
}
