/*! Containers, space: one edition per drawing of the map (spec 2.4). An edition groups depots into provinces and regions, and says what its addresses are made of.

Substrate (`geo`: depots and roads; `calendar`: days) never changes. An edition wraps it and makes new facts on it: the province and region of every depot. Lanes, hubs and fees refer only to those facts. Editions follow each other in a `Schedule<Edition>`, like any dated fact: the order date reads one for the addresses and the price, the pickup day one for the hub. So an order dated before a redraw that slips past it is priced by the old edition and picked up by the new (spec 2.4 rule 6).

Every edition is named in code. A redraw is a new struct and a new `Edition` variant: the compiler then flags every `match` on `Edition`. The loader must also put it on the schedule; that is the one step it cannot check.
*/

use std::fmt::Debug;

use super::geo::Depot;

/// A province: a container of depots, inside one edition. `ProvinceId(i)` is the `i`-th name of provinces.json; each edition says which of them it uses.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ProvinceId(u16);

/// A region, numbered in order of first appearance as regions.json is read in provinces.json order. It keys a truck hub.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct RegionId(u8);

impl ProvinceId {
    pub fn new(i: usize) -> Self {
        ProvinceId(i as u16)
    }
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

impl RegionId {
    pub fn new(i: usize) -> Self {
        RegionId(i as u8)
    }
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

// ---- The editions

/// One drawing of the map. Matching on it is how code says what differs between editions; the facts every edition has are its `Grouping`.
#[derive(Debug)]
pub enum Edition {
    Legacy(Legacy),
    Wards2025(Wards2025),
}

/// 63 provinces, addressed by province and district. Every depot is its own province.
#[derive(Debug)]
pub struct Legacy {
    region_of: Vec<RegionId>, // entry `i` is the region of `ProvinceId(i)`
}

/// 34 provinces, addressed by province and ward (mapping.csv).
#[derive(Debug)]
pub struct Wards2025 {
    province_of: Vec<ProvinceId>, // entry `i` is the province of `Depot(i)`
    region_of: Vec<RegionId>,     // entry `i` is the region of `ProvinceId(i)`
}

impl Legacy {
    pub fn new(region_of: Vec<RegionId>) -> Self {
        Legacy { region_of }
    }
}

impl Wards2025 {
    pub fn new(province_of: Vec<ProvinceId>, region_of: Vec<RegionId>) -> Self {
        Wards2025 { province_of, region_of }
    }
}

/// What every edition says about depots: which province each is in, and which region each province is in. Crate-private plumbing: the lane and the hub ask it.
pub(crate) trait Grouping {
    /// A depot from another data folder stays where it is.
    fn province(&self, d: Depot) -> ProvinceId;
    /// `None` only for an id from another data folder.
    fn region(&self, p: ProvinceId) -> Option<RegionId>;
}

impl Grouping for Legacy {
    fn province(&self, d: Depot) -> ProvinceId {
        ProvinceId::new(d.index())
    }
    fn region(&self, p: ProvinceId) -> Option<RegionId> {
        self.region_of.get(p.index()).copied()
    }
}

impl Grouping for Wards2025 {
    fn province(&self, d: Depot) -> ProvinceId {
        self.province_of.get(d.index()).copied().unwrap_or(ProvinceId::new(d.index()))
    }
    fn region(&self, p: ProvinceId) -> Option<RegionId> {
        self.region_of.get(p.index()).copied()
    }
}

impl Grouping for Edition {
    fn province(&self, d: Depot) -> ProvinceId {
        match self {
            Edition::Legacy(e) => e.province(d),
            Edition::Wards2025(e) => e.province(d),
        }
    }
    fn region(&self, p: ProvinceId) -> Option<RegionId> {
        match self {
            Edition::Legacy(e) => e.region(p),
            Edition::Wards2025(e) => e.region(p),
        }
    }
}

// ---- Address schemes: what an edition's addresses are made of. One order uses one scheme for both ends; its edition picks it.

/// Both schemes store the depot an address is in: where road distance starts and ends, and the origin its hub follows. Its province is the edition's to say, not the address's.
pub trait Scheme: Copy + Debug {
    /// What LOCAL compares: a district in `Legacy`, a ward in `Wards2025`.
    type Locality: Eq + Copy;
    fn depot(&self) -> Depot;
    fn locality(&self) -> Self::Locality;
}

/// A district, meaningful only inside one order: the edge numbers the two districts of `from` and `to` so that equal names get equal ids. Districts are not in the data (only presence is checked before the merger), so there is no global table to intern them in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DistrictId(u8);

/// A ward of `Wards2025` (mapping.csv).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WardId(u32);

impl DistrictId {
    pub fn new(i: u8) -> Self {
        DistrictId(i)
    }
}

impl WardId {
    pub fn new(i: usize) -> Self {
        WardId(i as u32)
    }
}

/// An address of `Legacy`: depot and district. No ward field, so code for this edition cannot read one.
#[derive(Clone, Copy, Debug)]
pub struct LegacyAddress {
    depot: Depot,
    district: DistrictId,
}

/// An address of `Wards2025`: a ward, and the depot its wards came from (spec 2.5). Both input formats resolve to it, so a mixed order prices like an unmixed one.
#[derive(Clone, Copy, Debug)]
pub struct Wards2025Address {
    depot: Depot,
    ward: WardId,
}

impl LegacyAddress {
    pub fn new(depot: Depot, district: DistrictId) -> Self {
        LegacyAddress { depot, district }
    }
}

impl Wards2025Address {
    pub fn new(depot: Depot, ward: WardId) -> Self {
        Wards2025Address { depot, ward }
    }
}

impl Scheme for LegacyAddress {
    type Locality = DistrictId;
    fn depot(&self) -> Depot {
        self.depot
    }
    fn locality(&self) -> DistrictId {
        self.district
    }
}

impl Scheme for Wards2025Address {
    type Locality = WardId;
    fn depot(&self) -> Depot {
        self.depot
    }
    fn locality(&self) -> WardId {
        self.ward
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edition_says_which_province_a_depot_is_in() {
        let regions = vec![RegionId::new(0); 2];
        let legacy = Edition::Legacy(Legacy::new(regions.clone()));
        let wards = Edition::Wards2025(Wards2025::new(vec![ProvinceId::new(1); 2], regions));
        let bd = Depot::new(0);
        assert_eq!(legacy.province(bd), ProvinceId::new(0));
        assert_eq!(wards.province(bd), ProvinceId::new(1)); // Bình Dương joins Hồ Chí Minh
        assert_eq!(wards.region(ProvinceId::new(1)), Some(RegionId::new(0)));
    }
}
