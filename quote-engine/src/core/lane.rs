//! Step 1 of spec 2.2: how the two addresses relate.

use super::ref_data::Geo;
use super::scheme::Scheme;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lane {
    Local,
    SameProvince,
    SameRegion,
    CrossRegion,
}

impl Lane {
    pub const ALL: [Lane; 4] = [Lane::Local, Lane::SameProvince, Lane::SameRegion, Lane::CrossRegion];

    pub fn as_str(self) -> &'static str {
        match self {
            Lane::Local => "LOCAL",
            Lane::SameProvince => "SAME_PROVINCE",
            Lane::SameRegion => "SAME_REGION",
            Lane::CrossRegion => "CROSS_REGION",
        }
    }
}

/// Written once for both schemes: `L::Locality` is a district or a ward.
pub fn lane<L: Scheme>(geo: &Geo, a: &L, b: &L) -> Lane {
    if a.province() != b.province() {
        return if geo.region(a.province()) == geo.region(b.province()) { Lane::SameRegion } else { Lane::CrossRegion };
    }
    if a.locality() == b.locality() { Lane::Local } else { Lane::SameProvince }
}
