//! Name → id tables built from the data folder. The core never sees these names.

use std::collections::HashMap;

use super::name::normalise;
use crate::core::ref_data::ProvinceId;
use crate::core::scheme::Merged;

/// Keys are normalised names. Nested maps let a lookup borrow `&str` keys.
#[derive(Default)]
pub struct Gazetteer {
    pub(crate) provinces: HashMap<String, ProvinceId>,
    /// old province → district → ward → merged address (mapping rows, old side)
    pub(crate) old_wards: HashMap<ProvinceId, HashMap<String, HashMap<String, Merged>>>,
    /// new province → new ward → merged address (mapping rows, new side)
    pub(crate) new_wards: HashMap<ProvinceId, HashMap<String, Merged>>,
}

impl Gazetteer {
    pub fn province(&self, name: &str) -> Option<ProvinceId> {
        self.provinces.get(normalise(name)).copied()
    }

    /// An old-format address that is a row of the mapping.
    pub fn old_address(&self, province: ProvinceId, district: &str, ward: &str) -> Option<Merged> {
        self.old_wards.get(&province)?.get(normalise(district))?.get(normalise(ward)).copied()
    }

    /// A new-format address that is a new address of the mapping.
    pub fn new_address(&self, province: ProvinceId, ward: &str) -> Option<Merged> {
        self.new_wards.get(&province)?.get(normalise(ward)).copied()
    }
}
