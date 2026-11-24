//! The two address schemes. One order uses one scheme for both ends; its date picks it.

use super::ref_data::ProvinceId;
use std::fmt::Debug;

pub trait Scheme: Copy + Debug {
    /// What LOCAL compares: a district before the merger, a ward after.
    type Locality: Eq + Copy;
    fn province(&self) -> ProvinceId;
    fn locality(&self) -> Self::Locality;
    /// Always an old province: where routing starts and ends.
    fn depot(&self) -> ProvinceId;
}

/// A district, meaningful only inside one order: the edge numbers the two
/// districts of `from` and `to` so that equal names get equal ids. Districts are
/// not in the data (only presence is checked before the merger), so there is no
/// global table to intern them in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DistrictId(u8);

/// A new ward of the mapping.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WardId(u32);

impl DistrictId {
    pub(crate) fn new(i: u8) -> Self {
        DistrictId(i)
    }
}

impl WardId {
    pub(crate) fn new(i: usize) -> Self {
        WardId(i as u32)
    }
}

/// Before the merger: old province and district. No ward field, so pre-merger
/// code cannot read one.
#[derive(Clone, Copy, Debug)]
pub struct Legacy {
    province: ProvinceId,
    district: DistrictId,
}

/// From the merger: new province and ward, plus the old province it came from.
#[derive(Clone, Copy, Debug)]
pub struct Merged {
    province: ProvinceId,
    ward: WardId,
    depot: ProvinceId,
}

impl Legacy {
    pub fn new(province: ProvinceId, district: DistrictId) -> Self {
        Legacy { province, district }
    }
}

impl Merged {
    pub fn new(province: ProvinceId, ward: WardId, depot: ProvinceId) -> Self {
        Merged { province, ward, depot }
    }
}

impl Scheme for Legacy {
    type Locality = DistrictId;
    fn province(&self) -> ProvinceId {
        self.province
    }
    fn locality(&self) -> DistrictId {
        self.district
    }
    fn depot(&self) -> ProvinceId {
        self.province
    }
}

impl Scheme for Merged {
    type Locality = WardId;
    fn province(&self) -> ProvinceId {
        self.province
    }
    fn locality(&self) -> WardId {
        self.ward
    }
    fn depot(&self) -> ProvinceId {
        self.depot
    }
}
