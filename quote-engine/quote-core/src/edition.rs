/*! Containers, space: one edition per drawing of the map (spec 2.4). An edition groups depots into provinces and regions, and says what its addresses are made of.

Substrate (`geo`: depots and roads; `calendar`: days) never changes. An edition wraps it and makes new facts on it: the province and region of every depot. Lanes, capacity and fees refer only to those facts. Editions follow each other in a `Schedule<Edition>`, like any dated fact: the order date reads one for the addresses and the price, the pickup day one for the room. So an order dated before a redraw that slips past it is priced by the old edition and picked up by the new (spec 2.4 rule 6).

Every edition is named in code. A redraw is a new struct and a new `Edition` variant: the compiler then flags every `match` on `Edition`. The loader must also put it on the schedule; that is the one step it cannot check.
*/

use std::fmt::Debug;
use std::num::TryFromIntError;

use super::geo::Depot;

/// A province: a container of depots, inside one edition. `ProvinceId(i)` is the `i`-th name of provinces.json; each edition says which of them it uses.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ProvinceId(u16);

/// A region, numbered in order of first appearance as regions.json is read in provinces.json order. It keys truck capacity.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct RegionId(u8);

impl ProvinceId {
    /// Fails past the last id a `u16` holds: the loader stops there.
    pub fn new(i: usize) -> Result<Self, TryFromIntError> {
        u16::try_from(i).map(ProvinceId)
    }
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

impl RegionId {
    /// Fails past the last id a `u8` holds: the loader stops there.
    pub fn new(i: usize) -> Result<Self, TryFromIntError> {
        u8::try_from(i).map(RegionId)
    }
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

// ---- The editions

/// One drawing of the map. Matching on it is how code says what differs between editions; the facts every edition has are its `Grouping`.
#[derive(Clone, Debug)]
pub enum Edition {
    Legacy(Legacy),
    Wards2025(Wards2025),
}

/// Where a depot sits in one edition: its province, and that province's region. Both always: a province without a region is not data an edition can hold.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Place {
    pub province: ProvinceId,
    pub region: RegionId,
}

/// 63 provinces, addressed by province and district. Every depot is its own province; the loader builds the places that way.
#[derive(Clone, Debug)]
pub struct Legacy {
    places: Vec<Place>, // entry `i` is the place of `Depot(i)`
}

/// 34 provinces, addressed by province and ward (mapping.csv).
#[derive(Clone, Debug)]
pub struct Wards2025 {
    places: Vec<Place>, // entry `i` is the place of `Depot(i)`
}

impl Legacy {
    pub fn new(places: Vec<Place>) -> Self {
        Legacy { places }
    }
}

impl Wards2025 {
    pub fn new(places: Vec<Place>) -> Self {
        Wards2025 { places }
    }
}

impl Edition {
    /// Every depot it places, in id order.
    pub(crate) fn depots(&self) -> impl Iterator<Item = Depot> + use<> {
        let places = match self {
            Edition::Legacy(e) => &e.places,
            Edition::Wards2025(e) => &e.places,
        };
        Depot::first(places.len())
    }
}

/// What every edition says about depots: where each sits. Crate-private plumbing: the lane and the capacity lookup ask it.
pub(crate) trait Grouping {
    /// Total: the loader builds every edition over every depot. A depot of another data folder panics: a bug, not data.
    fn place(&self, d: Depot) -> Place;
}

impl Grouping for Legacy {
    fn place(&self, d: Depot) -> Place {
        self.places[d.index()]
    }
}

impl Grouping for Wards2025 {
    fn place(&self, d: Depot) -> Place {
        self.places[d.index()]
    }
}

impl Grouping for Edition {
    fn place(&self, d: Depot) -> Place {
        match self {
            Edition::Legacy(e) => e.place(d),
            Edition::Wards2025(e) => e.place(d),
        }
    }
}

// ---- Address schemes: what an edition's addresses are made of. One order uses one scheme for both ends; its edition picks it.

/// Both schemes store the depot an address is in: where road distance starts and ends, and the origin whose province or region gives the room. Its province is the edition's to say, not the address's.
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
    /// Fails past the last id a `u32` holds: the loader stops there.
    pub fn new(i: usize) -> Result<Self, TryFromIntError> {
        u32::try_from(i).map(WardId)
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
    fn an_edition_says_where_a_depot_sits() {
        let place = |p, r| Place { province: ProvinceId::new(p).unwrap(), region: RegionId::new(r).unwrap() };
        let legacy = Edition::Legacy(Legacy::new(vec![place(0, 0), place(1, 0)]));
        let wards = Edition::Wards2025(Wards2025::new(vec![place(1, 0); 2])); // Bình Dương joins Hồ Chí Minh
        let bd = Depot::new(0).unwrap();
        assert_eq!(legacy.place(bd), place(0, 0));
        assert_eq!(wards.place(bd), place(1, 0));
    }

    #[test]
    fn an_id_past_its_width_is_none() {
        assert_eq!(RegionId::new(255), Ok(RegionId(255)));
        assert!(RegionId::new(256).is_err());
        assert!(ProvinceId::new(65_536).is_err());
    }
}
