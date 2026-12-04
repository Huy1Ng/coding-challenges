/*! Substrate, space: the provinces, regions, depots and wards of the data, their names, and the roads between the depots. All fixed at load, with no dates: the merger's date is `merger::MergerDate`'s, and `Geo` answers for both sides of it.

One list of names, provinces.json, gives both the provinces and the depots: each row is a province, and the depot named after it. Before the merger every depot is its own province (63); from it on, it sits in the province mapping.csv moves it to (34, among the same names). Every depot so sits in two provinces, `old` and `new` (spec 2.4). Code that knows which applies reads that one. The order date picks the checks and the lane (`pricing::check`), the pickup day the hub (`hub`). So an order dated before the merger that slips past it is priced by its old places and picked up by its new ones (spec 2.4 rule 6).

The values (`Province`, `Region`, `Ward`, `Depot`) are small and `Copy`, and carry their identity: a private id that only `Geo` reads, to index its tables. Callers never hold a raw id: `Geo` answers either by name (`query_<what>`; an `Option`: a miss is a normal answer, and the caller says what it means, such as UNKNOWN_PROVINCE in `pricing::check` or a load error in the loader) or by values it gave out (cannot miss, but for the road distance: no route is a normal answer). A province's name answers with the depot named after it (`query_depot`, for an order's address), or with the province itself (`query_province`, for a name from the data). Ids are minted only by `Geo::build` (`geo::build`), each with its row.

The data is kept as the files spell it. Normalised names (spec 2.2, `quote_utils::name`) only index it: a query takes a `NormalizedName`, finds the row, and the row still reads as the file has it.
*/

use std::collections::HashMap;

use quote_utils::name::NormalizedName;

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

/// A province of provinces.json, with its region: a province without one is not data. Old places use all 63; new places the 34 the merger keeps.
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

/** A depot (spec 2.5): where it sits before and after the merger. Its identity is its own row of provinces.json, which is its old province: every depot is its own province before the merger. The lane, the road distance and the hub all start from one, and it travels with the order.

Code on one side of the merger reads that side's field: `check`, `fit` and the walk for room match the `AddressScheme` and take `old` or `new` in the arm. Code on no side reads neither: a name from the data gives its `Province` through `Provinces::query_province`, and inside `geo` the old province is the depot's identity, the row roads and wards are keyed by.
*/
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Depot {
    /// Where it sits before the merger: its own row.
    pub old: Province,
    /// Where it sits from the merger on: the province mapping.csv moves it to, or its own row if no row of the mapping names it.
    pub new: Province,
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

// ---- The map: one table per kind of thing, every lookup on `Geo`

/// A row of a table with a name: its value, and its name as the file spells it.
struct Named<T> {
    value: T,
    name: String,
}

/** The geography of the data folder, built once and borrowed for the whole run. Every lookup is a method of `Geo`. One that can miss is `query_<what>`, and its `None` is a normal answer the caller names: by name (no such row), or `query_road_distance` by two depots (no route). By values it gave out, the rest cannot miss.

provinces.json gives the provinces and their depots, regions.json the regions, the mapping the new wards and the old wards they convert from, roads.json the road distance between every two depots: all by the private position of the values `Geo` gave out.

Not held: districts as things. Before the merger only a district's presence is checked and LOCAL compares two districts' names, listed or not, so the old pairs in `conversions` are only the mapping's keys.
*/
pub struct Geo {
    provinces: Table<NormalizedName, ProvinceId, Named<Province>>,
    depots: Vec<Depot>, // by the province of the same row
    regions: Table<String, RegionId, Named<Region>>,
    wards: Table<(Province, NormalizedName), WardId, (Ward, Depot)>, // a new ward by its new province, with the depot its old wards came from
    conversions: HashMap<(Depot, NormalizedName, NormalizedName), Ward>, // old district and ward of a depot → its new ward
    roads: Vec<Vec<Option<Km>>>,                                         // by the depots' own rows; `None`: no route
}

impl Geo {
    /// The depot named after the province of `name` (spec 2.5 rule 1: an old-format address's province is its depot); its old province is that province. `None` when provinces.json has no province of the name.
    pub fn query_depot(&self, name: &NormalizedName) -> Option<Depot> {
        self.provinces.get(name).map(|row| self.depots[row.value.id.index()])
    }

    /// The province of `name`, for names the data gives (capacity.json's hubs): a name, on no side of the merger. `None` when provinces.json has no province of the name.
    pub fn query_province(&self, name: &NormalizedName) -> Option<Province> {
        self.provinces.get(name).map(|row| row.value)
    }

    /// The region of `name`, spelled as regions.json spells it: no input names a region, so only data queries one, and data to data is an exact match. `None` when regions.json has no region of the name.
    pub fn query_region(&self, name: &str) -> Option<Region> {
        self.regions.get(name).map(|row| row.value)
    }

    /// A new-format end's new ward, and the depot its old wards came from: the end's depot (spec 2.5 rule 1). `depot` is the one named after the end's new province. `None` when that province has no such ward. Takes the name: it becomes the key.
    pub fn query_ward(&self, depot: Depot, ward: NormalizedName) -> Option<(Depot, Ward)> {
        self.wards.get(&(depot.old, ward)).map(|&(found, came_from)| (came_from, found))
    }

    /// The new ward an old-format end's district and ward became: the mapping row of its depot. `None` when the mapping has none. Takes the names: they become the key.
    pub fn convert_ward(&self, depot: Depot, district: NormalizedName, ward: NormalizedName) -> Option<Ward> {
        self.conversions.get(&(depot, district, ward)).copied()
    }

    /// The length of the shortest route between two depots (spec 2.5); `None` when no route joins them.
    pub fn query_road_distance(&self, from: Depot, to: Depot) -> Option<Km> {
        self.roads[row(from)][row(to)]
    }

    /// As provinces.json spells it. A depot's own name is its old province's.
    pub fn province_name(&self, province: Province) -> &str {
        &self.provinces[province.id].name
    }

    /// As regions.json spells it.
    pub fn region_name(&self, region: Region) -> &str {
        &self.regions[region.id].name
    }
}

/// A depot's own row: its old province's, the row roads are kept by.
fn row(depot: Depot) -> usize {
    let Depot { old, .. } = depot;
    old.id.index()
}
