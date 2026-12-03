/*! Substrate, space: the provinces, regions, depots and wards of the data, their names, and the roads between the depots. All fixed at load, with no dates: the merger's date is `AddressSchemeSchedule`'s, and `Geo` answers for both sides of it.

One list of names, provinces.json, gives both the provinces and the depots: each row is a province, and the depot named after it. Before the merger every depot is its own province (63); from it on, it sits in the province mapping.csv moves it to (34, among the same names). Every depot so sits in two provinces, `legacy` and `current` (spec 2.4). Code that knows which applies reads that one. The order date picks the checks and the lane (`pricing::check`), the pickup day the hub (`hub`). So an order dated before the merger that slips past it is priced by its legacy places and picked up by its current ones (spec 2.4 rule 6).

The values (`Province`, `Region`, `Ward`, `Depot`) are small and `Copy`, and carry their identity: a private id that only `Geo` reads, to index its tables. Callers never hold a raw id: each part of `Geo` answers either by name (`query`, an `Option`: a miss is a normal answer, and the caller says what it means, such as UNKNOWN_PROVINCE in `pricing::check` or a load error in the loader) or by a value it gave out (cannot miss). A province's name answers with the depot named after it, so a caller gets the depot and the province in one lookup. Ids are minted only by `Geo::build` (`geo::build`), each with its row.

The data is kept as the files spell it. Normalised names (spec 2.2, `quote_utils::name`) only index it: a query takes a `NormalizedName`, finds the row, and the row still reads as the file has it.
*/

use std::collections::HashMap;

use quote_utils::name::NormalizedName;
use time::Date;

use table::{Id, Table};

use super::Km;

pub mod build;
mod table;

// ---- The values: small, Copy, each with its identity inside

/// A region of regions.json. It keys a truck hub.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Region {
    id: RegionId,
}

/// A province of provinces.json, with its region: a province without one is not data. Legacy places use all 63; current places the 34 the merger keeps.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Province {
    id: ProvinceId,
    region: Region,
}

impl Province {
    pub fn region(self) -> Region {
        self.region
    }
}

/// A ward of the mapping's new side.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Ward {
    id: WardId,
}

/** A depot (spec 2.5): where it sits before and after the merger. Its identity is its own row of provinces.json, which is its legacy province: every depot is its own province before the merger. The lane, the road distance and the hub all start from one, and it travels with the order.

Lanes and hubs read one of its provinces; which one is the caller's to say.
*/
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Depot {
    /// Where it sits before the merger: its own row.
    pub legacy: Province,
    /// Where it sits from the merger on: the province mapping.csv moves it to, or its own row if no row of the mapping names it.
    pub current: Province,
}

/// The address scheme in force on a day (spec 2.4): the legacy one (63 provinces, with districts) before the merger, the current one (34 provinces, wards of the mapping) from it on. It says which of a depot's two provinces applies. `AddressSchemeSchedule` gives it by day: the order day picks the checks (`pricing::check`), each pickup day the hub (`hub`).
#[derive(PartialEq, Eq, Debug)]
pub enum AddressScheme {
    Legacy,
    Current,
}

impl AddressScheme {
    /// Where `d` sits on this side of the merger.
    pub fn province(&self, d: Depot) -> Province {
        match self {
            AddressScheme::Legacy => d.legacy,
            AddressScheme::Current => d.current,
        }
    }
}

/// The address scheme by date: legacy until the merge date, current from it on.
#[derive(Debug)]
pub struct AddressSchemeSchedule {
    merge_date: Date,
}

impl AddressSchemeSchedule {
    pub fn new(merge_date: Date) -> Self {
        AddressSchemeSchedule { merge_date }
    }

    /// The address scheme in force on `day`.
    pub fn on(&self, day: Date) -> AddressScheme {
        let AddressSchemeSchedule { merge_date } = self;
        if day < *merge_date { AddressScheme::Legacy } else { AddressScheme::Current }
    }

    /// The first day after `day` the address scheme changes; `None`: it never changes again. The walk for room asks it when a depot's hub may change.
    pub fn change_after(&self, day: Date) -> Option<Date> {
        let AddressSchemeSchedule { merge_date } = self;
        (day < *merge_date).then_some(*merge_date)
    }
}

// ---- Ids: private to geo, each indexing one table; minted only by `TableBuilder`. A row's position, so minting cannot fail: a `Vec` never holds more rows than `usize` counts.

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct ProvinceId(usize);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct RegionId(usize);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct WardId(usize);

impl Id for ProvinceId {
    fn new(i: usize) -> Self {
        ProvinceId(i)
    }
    fn index(self) -> usize {
        let ProvinceId(i) = self;
        i
    }
}

impl Id for RegionId {
    fn new(i: usize) -> Self {
        RegionId(i)
    }
    fn index(self) -> usize {
        let RegionId(i) = self;
        i
    }
}

impl Id for WardId {
    fn new(i: usize) -> Self {
        WardId(i)
    }
    fn index(self) -> usize {
        let WardId(i) = self;
        i
    }
}

// ---- Addresses: names as the input gives them, normalised by the edge (spec 2.2); looked up here, each when its check needs it

/** One address of an order, as the input gives it, names normalised and owned. Plain data: nothing is looked up yet. Its format (spec 2.4) is decided by the edge as it parses: with a district (not absent, not empty) it is the old format, without it the new one.

A ward may be missing in either. Whether that matters is a check's to say, in its turn: before the merger the ward is not read; from it, a missing ward is UNKNOWN_WARD (old) or UNKNOWN_NEW_ADDRESS (new).
*/
#[derive(Debug)]
pub enum Address {
    Old { province: NormalizedName, district: NormalizedName, ward: Option<NormalizedName> },
    New { province: NormalizedName, ward: Option<NormalizedName> },
}

impl Address {
    /// Both formats name a province: UNKNOWN_PROVINCE reads it first.
    pub fn province(&self) -> &NormalizedName {
        match self {
            Address::Old { province, .. } | Address::New { province, .. } => province,
        }
    }
}

// ---- The map: one part per kind of thing

/// A row of a table with a name: its value, and its name as the file spells it.
struct Named<T> {
    value: T,
    name: String,
}

/** The geography of the data folder, built once and borrowed for the whole run, in four parts, one per kind of thing. Each part answers by name (`query`, `None` on a miss) or by a value it gave out (cannot miss).

Not held: districts as things. Before the merger only a district's presence is checked and LOCAL compares two districts' names, listed or not, so the old pairs in `wards` are only the mapping's keys.
*/
pub struct Geo {
    pub provinces: Provinces,
    pub regions: Regions,
    pub wards: Wards,
    pub roads: Roads,
}

/// provinces.json: every province by normalised name, each with the depot named after it.
pub struct Provinces {
    table: Table<NormalizedName, ProvinceId, Named<Province>>,
    depots: Vec<Depot>, // by the province of the same row
}

impl Provinces {
    /// The depot named after the province of `name` (spec 2.5 rule 1: an old-format address's province is its depot); its `legacy` is that province. `None` when provinces.json has no province of the name.
    pub fn query(&self, name: &NormalizedName) -> Option<Depot> {
        self.table.get(name).map(|row| self.depots[row.value.id.index()])
    }

    /// As provinces.json spells it. A depot's own name is its legacy province's.
    pub fn name(&self, province: Province) -> &str {
        &self.table[province.id].name
    }
}

/// regions.json: every region, by its name as spelled. No input names a region, so only data queries one, and data to data is an exact match.
pub struct Regions {
    table: Table<String, RegionId, Named<Region>>,
}

impl Regions {
    /// `None` when regions.json has no region of the name.
    pub fn query(&self, name: &str) -> Option<Region> {
        self.table.get(name).map(|row| row.value)
    }

    /// As regions.json spells it.
    pub fn name(&self, region: Region) -> &str {
        &self.table[region.id].name
    }
}

/// The mapping's wards: every new ward by its province and name, with the depot its old wards came from (spec 2.1: one old province per new ward), and the old wards each depot's district and ward convert to.
pub struct Wards {
    table: Table<(Province, NormalizedName), WardId, (Ward, Depot)>,
    conversions: HashMap<(Depot, NormalizedName, NormalizedName), Ward>, // old district and ward of a depot → its new ward
}

impl Wards {
    /// A new-format end's new ward, and the depot its old wards came from: the end's depot (spec 2.5 rule 1). `None` when the province has no such ward. Takes the name: it becomes the key.
    pub fn query(&self, province: Province, ward: NormalizedName) -> Option<(Depot, Ward)> {
        self.table.get(&(province, ward)).map(|&(found, depot)| (depot, found))
    }

    /// The new ward an old-format end's district and ward became: the mapping row of its depot. `None` when the mapping has none. Takes the names: they become the key.
    pub fn convert(&self, depot: Depot, district: NormalizedName, ward: NormalizedName) -> Option<Ward> {
        self.conversions.get(&(depot, district, ward)).copied()
    }
}

/// roads.json: the road distance between every two depots, Dijkstra once per depot at load.
pub struct Roads {
    km: Vec<Vec<Option<Km>>>, // by the depots' own rows
}

impl Roads {
    /// The length of the shortest route between two depots (spec 2.5); `None` when no route joins them.
    pub fn km(&self, from: Depot, to: Depot) -> Option<Km> {
        self.km[from.legacy.id.index()][to.legacy.id.index()]
    }
}
