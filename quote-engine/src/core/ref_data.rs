//! `RefData`: the compiled, read-only view of the data folder. Ids, not names.

use super::day::{Day, Days, Timeline};
use super::lane::Lane;
use super::route::Roads;
use super::units::{Dong, Grams, Percent};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ProvinceId(u16);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct RegionId(u8);

impl ProvinceId {
    pub(crate) fn new(i: usize) -> Self {
        ProvinceId(i as u16)
    }
    pub(crate) fn index(self) -> usize {
        self.0 as usize
    }
}

impl RegionId {
    pub(crate) fn new(i: usize) -> Self {
        RegionId(i as u8)
    }
    pub(crate) fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vehicle {
    Motorbike,
    Truck,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fuel {
    Petrol,
    Diesel,
}

pub struct RefData {
    pub fees: Fees,
    pub geo: Geo,
    pub fuel: Timeline<FuelBoard>,
    pub capacity: Capacity,
    pub merger: Day,
    pub roads: Roads,
}

pub struct Fees {
    pub blocks: Blocks,
    pub lanes: [LaneFee; 4],   // by `Lane`
    pub fuel: [FuelRule; 2],   // by `Vehicle`
    pub surcharge: SurchargeRule,
}

impl Fees {
    pub fn lane(&self, l: Lane) -> &LaneFee {
        &self.lanes[l as usize]
    }
    pub fn fuel(&self, v: Vehicle) -> &FuelRule {
        &self.fuel[v as usize]
    }
}

/// The first block and the size of every extra block.
pub struct Blocks {
    first: Grams,
    extra: Grams, // positive: it divides
}

impl Blocks {
    pub fn new(first: Grams, extra: Grams) -> Option<Self> {
        (extra.0 > 0).then_some(Blocks { first, extra })
    }
    pub fn first(&self) -> Grams {
        self.first
    }
    pub fn extra(&self) -> Grams {
        self.extra
    }
}

pub struct LaneFee {
    pub first_block: Dong,
    pub per_extra_block: Dong,
    pub vehicle: Vehicle,
    pub transit: Days,
}

pub struct FuelRule {
    pub fuel: Fuel,
    pub reference: Dong,
}

pub struct SurchargeRule {
    pub per_step: Percent,
    pub cap: Percent,
}

#[derive(Clone, Copy, Debug)]
pub struct FuelBoard {
    pub petrol: Dong,
    pub diesel: Dong,
}

impl FuelBoard {
    pub fn price(&self, f: Fuel) -> Dong {
        match f {
            Fuel::Petrol => self.petrol,
            Fuel::Diesel => self.diesel,
        }
    }
}

/// Regions and the merger's province successor, both indexed by `ProvinceId`.
pub struct Geo {
    region_of: Vec<RegionId>,
    successor: Vec<ProvinceId>, // old → new province; identity for survivors
}

impl Geo {
    pub(crate) fn new(region_of: Vec<RegionId>, successor: Vec<ProvinceId>) -> Self {
        assert_eq!(region_of.len(), successor.len());
        Geo { region_of, successor }
    }
    pub fn region(&self, p: ProvinceId) -> RegionId {
        self.region_of[p.index()]
    }
    pub fn successor(&self, p: ProvinceId) -> ProvinceId {
        self.successor[p.index()]
    }
}

/// A motorbike hub is a province, a truck hub is a region.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Hub {
    Province(ProvinceId),
    Region(RegionId),
}

/// One capacity board. `None`: the hub is not on this board (retired by the merger).
pub struct HubRoom {
    pub motorbike: Vec<Option<Grams>>, // by ProvinceId
    pub truck: Vec<Option<Grams>>,     // by RegionId
}

pub struct Capacity {
    boards: Timeline<HubRoom>,
}

impl Capacity {
    pub fn new(boards: Timeline<HubRoom>) -> Self {
        Capacity { boards }
    }

    pub fn first_day(&self) -> Day {
        self.boards.first_day()
    }

    /// Daily room of `hub` on `day`.
    ///
    /// Panics if the data breaks its promises (spec 2.1): the first capacity
    /// board is no later than the first fuel board, and orders only use hubs
    /// that are on the board.
    pub fn at(&self, hub: Hub, day: Day) -> Grams {
        let board = self.boards.at(day).expect("data promise: a capacity board covers every priced day");
        let room = match hub {
            Hub::Province(p) => board.motorbike[p.index()],
            Hub::Region(r) => board.truck[r.index()],
        };
        room.expect("data promise: orders only use hubs that are on the board")
    }
}
