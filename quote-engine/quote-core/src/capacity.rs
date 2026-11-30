/*! `Capacity`: room per province or region and day, and what this run's orders have used of it. The only code that sees either: `book` reaches it through `ceiling` and `take`, visible to the crate only.

Two parts. `Boards` is the boards and the merger, fixed at load: what `ceiling` reads. `left` is the grams left per day, one `CapacityLeft` per province or region: what `take` changes, and nothing else reads. So TOO_HEAVY depends on no booking.
*/

use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::num::NonZeroU64;

use segtree::MaxTree;
use time::Date;

use crate::calendar::{OrderDate, OutOfCalendarError, Schedule};
use crate::dispatch::PickupDate;
use crate::geo::{Addressing, Depot, Province, Region};
use crate::{Grams, Vehicle};

/// One capacity board, as capacity.json has it: the daily room of each province on it (motorbike) and of each region on it (truck). One not on it is not in the file on that day: retired by the merger, or a province with no motorbike capacity. No order may use it (spec 2.1).
#[derive(Clone, Debug)]
pub struct CapacityBoard {
    motorbike: HashMap<Province, Grams>,
    truck: HashMap<Region, Grams>,
}

/// A province or region named twice on one board: two rooms for one, and neither may replace the other, so the load stops. Names normalise, so two spellings of one province are twice.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TwiceOnBoard(pub CapacityOf);

/// Takes one board's rooms, each province or region once, and nothing else. Becomes a `CapacityBoard` by `finish`.
#[derive(Default, Debug)]
pub struct CapacityBoardBuilder {
    motorbike: HashMap<Province, Grams>,
    truck: HashMap<Region, Grams>,
}

impl CapacityBoardBuilder {
    /// A province's daily motorbike room.
    pub fn motorbike(&mut self, province: Province, room: Grams) -> Result<(), TwiceOnBoard> {
        match self.motorbike.entry(province) {
            Entry::Occupied(_) => Err(TwiceOnBoard(CapacityOf::Province(province))),
            Entry::Vacant(e) => {
                e.insert(room);
                Ok(())
            }
        }
    }

    /// A region's daily truck room.
    pub fn truck(&mut self, region: Region, room: Grams) -> Result<(), TwiceOnBoard> {
        match self.truck.entry(region) {
            Entry::Occupied(_) => Err(TwiceOnBoard(CapacityOf::Region(region))),
            Entry::Vacant(e) => {
                e.insert(room);
                Ok(())
            }
        }
    }

    pub fn finish(self) -> CapacityBoard {
        let CapacityBoardBuilder { motorbike, truck } = self;
        CapacityBoard { motorbike, truck }
    }
}

impl CapacityBoard {
    pub fn builder() -> CapacityBoardBuilder {
        CapacityBoardBuilder::default()
    }

    /// No province or region has room: what is in force before capacity.json's first board. On valid data no order reaches those days (spec 2.1: the first capacity board is no later than the first fuel board, and an order before that is NO_PRICE_BOARD); one that does stops the run (`NoCapacityError`).
    pub fn empty() -> CapacityBoard {
        CapacityBoard { motorbike: HashMap::new(), truck: HashMap::new() }
    }

    /// From maps already one room per key: tests, where no file is read.
    #[cfg(test)]
    pub(crate) fn new(motorbike: HashMap<Province, Grams>, truck: HashMap<Region, Grams>) -> Self {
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

/// Whose capacity an order takes: its origin's province (motorbike) or region (truck). The same value on both sides of the merger, so its capacity left runs straight across it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CapacityOf {
    Province(Province),
    Region(Region),
}

/** On `day`, the board in force has no room for the province (motorbike) or region (truck) that `depot` takes room from: the one `province` names, or its region. Not a rejection: the data folder breaks a promise of spec 2.1, so no answer would be right.

At load (`Capacity::new`), the depot had room the period before, so the board is not complete. In a run (`book`), an order comes from it, but orders only come from provinces and regions in the file.
*/
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NoCapacityError {
    pub depot: Depot,
    pub province: Province,
    pub vehicle: Vehicle,
    pub day: Date,
}

impl fmt::Display for NoCapacityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { depot, province, vehicle, day } = self;
        write!(f, "on {day}, {depot:?} has no {vehicle:?} room on the capacity board ({province:?}; spec 2.1)")
    }
}

impl std::error::Error for NoCapacityError {}

/// Room per province or region and day, and what this run's orders have used of it. Built at load with nothing used.
pub struct Capacity {
    boards: Boards,
    left: HashMap<CapacityOf, CapacityLeft>, // only `take` reaches it
}

impl Capacity {
    /** One period per day a board changes, and one from the merger. Then checks the one promise `take` relies on: each of `depots` with room keeps it, on every later day and by both vehicles, whatever province or region the merger moves it to.

    So an order with room on its order day (checked by `book` before it searches) has room on every day it searches.
    */
    pub fn new(
        boards: Schedule<CapacityBoard>,
        addressing: &Schedule<Addressing>,
        depots: impl IntoIterator<Item = Depot>,
    ) -> Result<Self, NoCapacityError> {
        let depots: Vec<Depot> = depots.into_iter().collect();
        Ok(Capacity { boards: Boards::new(boards, addressing, &depots)?, left: HashMap::new() })
    }

    /// The heaviest parcel `vehicle` can carry from `origin` on the order date `day`: its room that day, or the room it settles at if smaller. Fails when it has no room on the board that day. Reads the boards, never what is used, so TOO_HEAVY depends on no booking.
    pub(crate) fn ceiling(&self, vehicle: Vehicle, origin: Depot, day: OrderDate) -> Result<Grams, NoCapacityError> {
        self.boards.ceiling(vehicle, origin, day.into())
    }

    /** Takes `g` on the first day from the order date `from` on whose room has it left, in arrival order, and returns that day: the pickup. The one writer of what is used. Its caller must have checked the parcel against `ceiling`, so a day with room comes.

    Span by span, from one change of the boards or the merger to the next (`Boards::change_after`): each searches its province's or region's capacity left over its days. The last span runs to the end of the calendar; its capacity left grows, doubling but never past that end, until the search succeeds, which it does unless every day to year 9999 is full, since from the last span on every day has the room the parcel fits (`book` checked the ceiling). Then `OutOfCalendarError`.
    */
    pub(crate) fn take(
        &mut self,
        vehicle: Vehicle,
        origin: Depot,
        g: NonZeroU64,
        from: OrderDate,
    ) -> Result<PickupDate, OutOfCalendarError> {
        let Capacity { boards, left } = self;
        let mut first = Date::from(from);
        loop {
            let of = boards.of(vehicle, origin, first);
            let capacity_left = CapacityLeft::of(left, boards, of, first)?;
            match boards.change_after(first) {
                Some(end) => {
                    capacity_left.reach(boards, of, end.previous_day().ok_or(OutOfCalendarError)?)?;
                    let i = capacity_left.by_day.first_at_least(capacity_left.index(first), g);
                    if let Some(i) = i.filter(|&i| i < capacity_left.index(end)) {
                        return capacity_left.take(i, g);
                    }
                    first = end;
                }
                None => loop {
                    if let Some(i) = capacity_left.by_day.first_at_least(capacity_left.index(first), g) {
                        return capacity_left.take(i, g);
                    }
                    let calendar = capacity_left.index(Date::MAX) + 1; // its days up to the end of the calendar
                    if capacity_left.by_day.len() == calendar {
                        return Err(OutOfCalendarError); // every day to the end of the calendar searched: no room on any
                    }
                    let more = (2 * capacity_left.by_day.len()).max(capacity_left.index(first) + 1).min(calendar);
                    capacity_left.fill(boards, of, more)?;
                },
            }
        }
    }
}

// ---- The boards: fixed at load

/// A span in which neither the board nor the side of the merger changes.
#[derive(Debug)]
struct Period {
    addressing: Addressing,
    board: CapacityBoard,
}

impl Period {
    fn province(&self, origin: Depot) -> Province {
        self.addressing.province(origin)
    }

    /// Whose capacity `vehicle` takes from `origin` in this period, and its daily room (`None`: not on the board).
    fn on(&self, vehicle: Vehicle, origin: Depot) -> (CapacityOf, Option<Grams>) {
        let province = self.province(origin);
        let of = match vehicle {
            Vehicle::Motorbike => CapacityOf::Province(province),
            Vehicle::Truck => CapacityOf::Region(province.region()),
        };
        (of, self.board.get(of))
    }

    /// Like `on`, for an origin `Boards::new` keeps on the board. A miss is a bug, and panics.
    fn room(&self, vehicle: Vehicle, origin: Depot) -> (CapacityOf, Grams) {
        let (of, _) = self.on(vehicle, origin);
        (of, self.board.room(of))
    }
}

/// The capacity boards and the merger, merged once into periods. So no lookup asks for a province the boards were not checked against.
struct Boards {
    periods: Schedule<Period>, // from its last start on, nothing changes: every room is constant
}

impl Boards {
    fn new(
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
                        return Err(NoCapacityError { depot, province: now.province(depot), vehicle, day });
                    }
                }
            }
        }
        Ok(Boards { periods })
    }

    /// Like `Period::room`, on `day`: for an origin `new` keeps on the board from `day` on, one with room on an earlier day. A miss is a bug, and panics.
    fn room(&self, vehicle: Vehicle, origin: Depot, day: Date) -> (CapacityOf, Grams) {
        self.periods.on(day).room(vehicle, origin)
    }

    /// The daily room of `of` on `day`; `None` when it is not on that day's board.
    fn room_of(&self, of: CapacityOf, day: Date) -> Option<Grams> {
        self.periods.on(day).board.get(of)
    }

    /// Whose capacity `vehicle` takes from `origin` on `day`. Across the merger it may change.
    fn of(&self, vehicle: Vehicle, origin: Depot, day: Date) -> CapacityOf {
        self.periods.on(day).on(vehicle, origin).0
    }

    /// The first day after `day` the board or the merger changes; `None`: from `day` on, nothing changes.
    fn change_after(&self, day: Date) -> Option<Date> {
        self.periods.change_after(day)
    }

    /// The heaviest parcel `vehicle` can carry from `origin` on `day`: its room that day, or the room it settles at if smaller. Fails when it has no room on the board that day.
    fn ceiling(&self, vehicle: Vehicle, origin: Depot, day: Date) -> Result<Grams, NoCapacityError> {
        let period = self.periods.on(day);
        let (_, room) = period.on(vehicle, origin);
        let room = room.ok_or(NoCapacityError { depot: origin, province: period.province(origin), vehicle, day })?;
        let (_, settled) = self.room(vehicle, origin, self.periods.last_start()); // the last period: in force from its start on, so on `day` too if that is later; `new` keeps room the origin has on `day`
        Ok(room.min(settled))
    }
}

// ---- What is left: one `CapacityLeft` per province or region

/// The grams left on each day of one province or region, from `first` on, in a max segment tree, so "the first day from `d` with `g` left" is O(log days) (DESIGN §9). A day enters with its full room from the boards the first time a search reaches it, so days nobody asked for cost nothing.
struct CapacityLeft {
    first: Date,
    by_day: MaxTree, // index `i`: the day `i` days after `first`
}

impl CapacityLeft {
    /// The capacity left of `of`, reaching `day`; opened on `day` if it has none yet.
    fn of<'a>(
        left: &'a mut HashMap<CapacityOf, CapacityLeft>,
        boards: &Boards,
        of: CapacityOf,
        day: Date,
    ) -> Result<&'a mut CapacityLeft, OutOfCalendarError> {
        let capacity_left = left.entry(of).or_insert_with(|| CapacityLeft { first: day, by_day: MaxTree::default() });
        capacity_left.reach(boards, of, day)?;
        Ok(capacity_left)
    }

    fn index(&self, day: Date) -> usize {
        (day.to_julian_day() - self.first.to_julian_day()) as usize // `day` is never before `first`: `reach` moves it back first
    }

    fn day(&self, i: usize) -> Result<Date, OutOfCalendarError> {
        let julian = i32::try_from(i).ok().and_then(|i| self.first.to_julian_day().checked_add(i));
        julian.and_then(|j| Date::from_julian_day(j).ok()).ok_or(OutOfCalendarError)
    }

    /// A day's full room. Not on that day's board: no order may take room there (spec 2.1), so none is left.
    fn full(boards: &Boards, of: CapacityOf, day: Date) -> u64 {
        match boards.room_of(of, day) {
            Some(Grams(room)) => room,
            None => 0,
        }
    }

    /// Makes `day` one of its days: back to it if it is before `first` (doubling the days, so moves back are rare), and on to it.
    fn reach(&mut self, boards: &Boards, of: CapacityOf, day: Date) -> Result<(), OutOfCalendarError> {
        if day < self.first {
            let doubled = (self.first.to_julian_day() - self.by_day.len() as i32).max(Date::MIN.to_julian_day()); // the calendar starts there
            let first = Date::from_julian_day(day.to_julian_day().min(doubled)).map_err(|_| OutOfCalendarError)?;
            let mut by_day = MaxTree::default();
            let mut d = first;
            while d < self.first {
                by_day.push(CapacityLeft::full(boards, of, d));
                d = d.next_day().ok_or(OutOfCalendarError)?;
            }
            for i in 0..self.by_day.len() {
                by_day.push(self.by_day.get(i));
            }
            *self = CapacityLeft { first, by_day };
        }
        self.fill(boards, of, self.index(day) + 1)
    }

    /// Adds days at the end until there are `n`.
    fn fill(&mut self, boards: &Boards, of: CapacityOf, n: usize) -> Result<(), OutOfCalendarError> {
        while self.by_day.len() < n {
            let day = self.day(self.by_day.len())?;
            self.by_day.push(CapacityLeft::full(boards, of, day));
        }
        Ok(())
    }

    /// Takes `g` on day `i`, which has it left: the pickup. Its date is worked out first, so a failure takes nothing.
    fn take(&mut self, i: usize, g: NonZeroU64) -> Result<PickupDate, OutOfCalendarError> {
        let day = self.day(i)?;
        self.by_day.set(i, self.by_day.get(i) - g.get()); // the search found at least `g`
        Ok(PickupDate::new(day))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use time::macros::date;

    use super::*;
    use crate::geo::Geo;
    use crate::geo::build::tests::{row, rows};

    /// Bình Dương joins Hồ Chí Minh on 07-01; one region. The merged province is larger, so every room keeps room (spec 2.1).
    fn merging() -> (Capacity, [Depot; 2]) {
        let mapping = [row(["Bình Dương", "Thủ Dầu Một", "Phú Cường"], ["Hồ Chí Minh", "Thủ Dầu Một"])];
        let geo = Geo::build(&rows(&["Bình Dương", "Hồ Chí Minh"], "Nam"), &mapping, &[]).unwrap();
        let province = |name| geo.provinces.query(&crate::normalized(name)).unwrap();
        let (bd, hcm) = (province("Bình Dương"), province("Hồ Chí Minh"));
        let depots = [geo.depots.get(bd), geo.depots.get(hcm)];
        let region = bd.region();
        let before = CapacityBoard::new(
            HashMap::from([(bd, Grams(10_000)), (hcm, Grams(12_000))]),
            HashMap::from([(region, Grams(20_000))]),
        );
        let after = CapacityBoard::new(HashMap::from([(hcm, Grams(25_000))]), HashMap::from([(region, Grams(20_000))]));
        let merger = date!(2025 - 07 - 01);
        let boards = Schedule::new(before, BTreeMap::from([(merger, after)]));
        let addressing = Schedule::new(Addressing::Legacy, BTreeMap::from([(merger, Addressing::Current)]));
        (Capacity::new(boards, &addressing, depots).unwrap(), depots)
    }

    /// "Hà Nội" and "TP. Hà Nội" on one board are one province twice: refused, not one quietly replacing the other.
    #[test]
    fn a_province_twice_on_a_board_is_refused() {
        let geo = Geo::build(&rows(&["Hà Nội"], "Bắc"), &[], &[]).unwrap();
        let ha_noi = |spelled| geo.provinces.query(&crate::normalized(spelled)).unwrap();
        let mut board = CapacityBoard::builder();
        board.motorbike(ha_noi("Hà Nội"), Grams(60_000)).unwrap();
        let twice = board.motorbike(ha_noi("TP. Hà Nội"), Grams(40_000));
        assert_eq!(twice, Err(TwiceOnBoard(CapacityOf::Province(ha_noi("Hà Nội")))));
    }

    /// Before the segment tree: walk the days, take on the first with room left. The reference `take` must agree with.
    fn naive(
        boards: &Boards,
        taken: &mut HashMap<(CapacityOf, Date), u64>,
        vehicle: Vehicle,
        origin: Depot,
        g: u64,
        from: Date,
    ) -> Date {
        let mut day = from;
        loop {
            let (of, Grams(room)) = boards.room(vehicle, origin, day);
            let t = taken.entry((of, day)).or_default();
            if *t + g <= room {
                *t += g;
                return day;
            }
            day = day.next_day().unwrap();
        }
    }

    /// Whole-room motorbike parcels from Hồ Chí Minh, each ordered on `from`, one per day: the pickup of each, in arrival order.
    fn whole_days(from: Date, orders: usize) -> Vec<Result<Date, OutOfCalendarError>> {
        let (mut capacity, [_, hcm]) = merging();
        let room = NonZeroU64::new(25_000).unwrap(); // Hồ Chí Minh's room from the merger on
        (0..orders).map(|_| capacity.take(Vehicle::Motorbike, hcm, room, OrderDate(from)).map(Date::from)).collect()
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
        assert_eq!(pickups[12], Err(OutOfCalendarError));
    }

    proptest::proptest! {
        /// Through the merger, both vehicles, and order days in any order (some before every day booked so far): `take` books every order on the day a day-by-day scan would.
        #[test]
        fn take_books_as_a_day_by_day_scan(
            orders in proptest::collection::vec((0..2usize, proptest::bool::ANY, 0..24i64, 1..=10u64), 1..200)
        ) {
            let (mut capacity, depots) = merging();
            let mut taken = HashMap::new();
            for (depot, by_truck, offset, kg) in orders {
                let (origin, day) = (depots[depot], date!(2025 - 06 - 19) + time::Duration::days(offset));
                let vehicle = if by_truck { Vehicle::Truck } else { Vehicle::Motorbike };
                let g = NonZeroU64::new(kg * 1000).unwrap();
                let pickup = Date::from(capacity.take(vehicle, origin, g, OrderDate(day)).unwrap());
                proptest::prop_assert_eq!(pickup, naive(&capacity.boards, &mut taken, vehicle, origin, g.get(), day));
            }
        }
    }
}
