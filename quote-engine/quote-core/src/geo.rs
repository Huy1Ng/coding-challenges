/*! Substrate, space: the provinces, regions, depots and wards of the data, their names, and the roads between the depots. All fixed at load, with no dates: the merger's date is `AddressingSchedule`'s, and `Geo` answers for both sides of it.

One list of names, provinces.json, gives both the provinces and the depots: each row is a province, and the depot named after it. Before the merger every depot is its own province (63); from it on, it sits in the province mapping.csv moves it to (34, among the same names). Every depot so sits in two provinces, `legacy` and `current` (spec 2.4). Code that knows which applies reads that one. The order date picks the checks and the lane (`pricing::check`, `Leg::legacy` or `Leg::current`), the pickup day the hub (`hub`). So an order dated before the merger that slips past it is priced by its legacy places and picked up by its current ones (spec 2.4 rule 6).

The values (`Province`, `Region`, `Ward`, `Depot`) are small and `Copy`, and carry their identity: a private id that only `Geo` reads, to index its tables. Callers never hold a raw id: each part of `Geo` answers either by name (`query`: the lookups that can miss, and those misses are the input's: UNKNOWN_PROVINCE, UNKNOWN_WARD, UNKNOWN_NEW_ADDRESS) or by a value it gave out (cannot miss). Ids are minted only by `Geo::build` (`geo::build`), each with its row.

The data is kept as the files spell it. Normalised names (spec 2.2, `quote_utils::name`) only index it: a query takes a `NormalizedName`, finds the row, and the row still reads as the file has it.
*/

use std::collections::HashMap;
use std::num::{NonZeroU8, NonZeroU16, NonZeroU32, TryFromIntError};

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

/** A depot (spec 2.5): where it sits before and after the merger. Its identity is its own row of provinces.json, which is its legacy province: every depot is its own province before the merger. The lane, the road distance and the room all start from one, and it travels with the order.

Lanes and room read one of its provinces; which one is the caller's to say.
*/
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Depot {
    /// Where it sits before the merger: its own row.
    pub legacy: Province,
    /// Where it sits from the merger on: the province mapping.csv moves it to, or its own row if no row of the mapping names it.
    pub current: Province,
}

/// A side of the merger (spec 2.4): which of a depot's two provinces applies on a day. `AddressingSchedule` gives it by day: the order day picks the checks (`pricing::check`), each pickup day the hub (`hub`).
#[derive(PartialEq, Eq, Debug)]
pub enum Addressing {
    Legacy,
    Current,
}

impl Addressing {
    /// Where `d` sits on this side of the merger.
    pub fn province(self, d: Depot) -> Province {
        match self {
            Addressing::Legacy => d.legacy,
            Addressing::Current => d.current,
        }
    }
}

/// Addressing by date: legacy until the merge date, current from it on.
#[derive(Debug)]
pub struct AddressingSchedule {
    merge_date: Date,
}

impl AddressingSchedule {
    pub fn new(merge_date: Date) -> Self {
        AddressingSchedule { merge_date }
    }

    /// The addressing in force on `day`.
    pub fn on(&self, day: Date) -> Addressing {
        let AddressingSchedule { merge_date } = self;
        if day < *merge_date { Addressing::Legacy } else { Addressing::Current }
    }

    /// The first day after `day` the addressing changes; `None`: it never changes again. The walk for room asks it when a depot's hub may change.
    pub fn change_after(&self, day: Date) -> Option<Date> {
        let AddressingSchedule { merge_date } = self;
        (day < *merge_date).then_some(*merge_date)
    }
}

// ---- Ids: private to geo, each indexing one table; minted only by `TableBuilder::insert`. 1-based, so an `Option` of a value costs nothing.

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct ProvinceId(NonZeroU16);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct RegionId(NonZeroU8);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct WardId(NonZeroU32);

impl Id for ProvinceId {
    fn new(i: usize) -> Result<Self, TryFromIntError> {
        NonZeroU16::try_from(u16::try_from(i + 1)?).map(ProvinceId)
    }
    fn index(self) -> usize {
        let ProvinceId(n) = self;
        usize::from(n.get() - 1)
    }
}

impl Id for RegionId {
    fn new(i: usize) -> Result<Self, TryFromIntError> {
        NonZeroU8::try_from(u8::try_from(i + 1)?).map(RegionId)
    }
    fn index(self) -> usize {
        let RegionId(n) = self;
        usize::from(n.get() - 1)
    }
}

impl Id for WardId {
    fn new(i: usize) -> Result<Self, TryFromIntError> {
        NonZeroU32::try_from(u32::try_from(i + 1)?).map(WardId)
    }
    fn index(self) -> usize {
        let WardId(n) = self;
        (n.get() - 1) as usize
    }
}

// ---- Addresses: names as the input gives them, normalised by the edge (spec 2.2); looked up here, each when its check needs it

/// One end of an order: its province and the rest of its names in their format, normalised and owned. Plain data: nothing is looked up yet.
#[derive(Debug)]
pub struct Address {
    pub province: NormalizedName,
    pub format: Format,
}

/** The format of an address (spec 2.4), decided by the edge as it parses: with a district (not absent, not empty) it is the old format, without it the new one.

A ward may be missing in either. Whether that matters is a check's to say, in its turn: before the merger the ward is not read; from it, a missing ward is UNKNOWN_WARD (old) or UNKNOWN_NEW_ADDRESS (new).
*/
#[derive(Debug)]
pub enum Format {
    Old { district: NormalizedName, ward: Option<NormalizedName> },
    New { ward: Option<NormalizedName> },
}

/// provinces.json has no province of the name. UNKNOWN_PROVINCE on every date, the first check after the fuel board.
#[derive(PartialEq, Eq, Debug)]
pub struct UnknownProvinceError;

/// The mapping converts no old ward of the depot's district and ward. UNKNOWN_WARD from the merger on; before it, wards are not read.
#[derive(PartialEq, Eq, Debug)]
pub struct UnknownWardError;

/// The province has no new ward of the name. UNKNOWN_NEW_ADDRESS from the merger on; before it, the missing district rejects it first.
#[derive(PartialEq, Eq, Debug)]
pub struct UnknownNewAddressError;

/// No region of the name: only the loader asks, for capacity.json's truck keys.
#[derive(PartialEq, Eq, Debug)]
pub struct UnknownRegionError;

// ---- The map: one part per kind of thing

/// A row of a table with a name: its value, and its name as the file spells it.
struct Named<T> {
    value: T,
    name: String,
}

/** The geography of the data folder, built once and borrowed for the whole run, in five parts, one per kind of thing. Each part answers by name (`query`, can miss) or by a value it gave out (cannot miss).

Not held: districts as things. Before the merger only a district's presence is checked and LOCAL compares two districts' names, listed or not, so the old pairs in `wards` are only the mapping's keys.
*/
pub struct Geo {
    pub provinces: Provinces,
    pub regions: Regions,
    pub depots: Depots,
    pub wards: Wards,
    pub roads: Roads,
}

/// provinces.json: every province, by normalised name.
pub struct Provinces {
    table: Table<NormalizedName, ProvinceId, Named<Province>>,
}

impl Provinces {
    /// UNKNOWN_PROVINCE when provinces.json has no province of the name.
    pub fn query(&self, name: &NormalizedName) -> Result<Province, UnknownProvinceError> {
        self.table.get(name).map(|row| row.value).ok_or(UnknownProvinceError)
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
    pub fn query(&self, name: &str) -> Result<Region, UnknownRegionError> {
        self.table.get(name).map(|row| row.value).ok_or(UnknownRegionError)
    }

    /// As regions.json spells it.
    pub fn name(&self, region: Region) -> &str {
        &self.table[region.id].name
    }
}

/// Every depot: each province's row, read as a depot, in the provinces' order.
pub struct Depots {
    rows: Vec<Depot>, // by the province of the same row
}

impl Depots {
    /// The depot of a province's row: an old-format address's province is its depot (spec 2.5 rule 1).
    pub fn get(&self, province: Province) -> Depot {
        self.rows[province.id.index()]
    }

    pub fn all(&self) -> impl Iterator<Item = Depot> + '_ {
        self.rows.iter().copied()
    }
}

/// The mapping's wards: every new ward by its province and name, with the depot its old wards came from (spec 2.1: one old province per new ward), and the old wards each depot's district and ward convert to.
pub struct Wards {
    table: Table<(Province, NormalizedName), WardId, (Ward, Depot)>,
    conversions: HashMap<(Depot, NormalizedName, NormalizedName), Ward>, // old district and ward of a depot → its new ward
}

impl Wards {
    /// A new-format end's new ward, and the depot its old wards came from: the end's depot (spec 2.5 rule 1). UNKNOWN_NEW_ADDRESS when the province has no such ward, or the end has no ward. Takes the name: it becomes the key.
    pub fn query(
        &self,
        province: Province,
        ward: Option<NormalizedName>,
    ) -> Result<(Depot, Ward), UnknownNewAddressError> {
        let Some(ward) = ward else { return Err(UnknownNewAddressError) };
        let &(found, depot) = self.table.get(&(province, ward)).ok_or(UnknownNewAddressError)?;
        Ok((depot, found))
    }

    /// The new ward an old-format end's district and ward became: the mapping row of its depot. UNKNOWN_WARD when the mapping has none, or the end has no ward. Takes the names: they become the key.
    pub fn convert(
        &self,
        depot: Depot,
        district: NormalizedName,
        ward: Option<NormalizedName>,
    ) -> Result<Ward, UnknownWardError> {
        let Some(ward) = ward else { return Err(UnknownWardError) };
        self.conversions.get(&(depot, district, ward)).copied().ok_or(UnknownWardError)
    }
}

/// roads.json: the road distance between every two depots, Dijkstra once per depot at load.
pub struct Roads {
    km: Vec<Vec<Option<Km>>>, // by the depots' own rows
}

impl Roads {
    /// `None` when no route joins them: NO_ROUTE once routing is by road.
    pub fn km(&self, from: Depot, to: Depot) -> Option<Km> {
        self.km[from.legacy.id.index()][to.legacy.id.index()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use table::{InsertError, OnDuplicate, TableBuilder};

    #[test]
    fn a_table_past_its_id_width_is_an_error() {
        let mut regions: TableBuilder<usize, RegionId, ()> = TableBuilder::new("regions", OnDuplicate::Refuse);
        for i in 0..255 {
            regions.insert(i, |_| ()).unwrap();
        }
        assert_eq!(regions.insert(255, |_| ()), Err(InsertError::TooManyRows("regions"))); // a `NonZeroU8` numbers 255 regions
    }
}
