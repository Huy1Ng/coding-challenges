//! Name → id tables built from the data folder. The core never sees these names.

use std::collections::HashMap;

use super::name::Scratch;
use quote_core::boundary::Current;
use quote_core::geo::ProvinceId;

/// Keys are normalised names. Nested maps let a lookup borrow `&str` keys.
#[derive(Default)]
pub struct Places {
    pub(crate) provinces: HashMap<String, ProvinceId>,
    /// old province → district → ward → merged address (mapping rows, old side)
    pub(crate) old_wards: HashMap<ProvinceId, HashMap<String, HashMap<String, Current>>>,
    /// new province → new ward → merged address (mapping rows, new side)
    pub(crate) new_wards: HashMap<ProvinceId, HashMap<String, Current>>,
}

impl Places {
    pub fn province(&self, name: &str, names: &mut Scratch) -> Option<ProvinceId> {
        self.provinces.get(names.one(name)).copied()
    }

    /// An old-format address that is a row of the mapping.
    pub fn old_address(
        &self,
        province: ProvinceId,
        district: &str,
        ward: &str,
        names: &mut Scratch,
    ) -> Option<Current> {
        self.old_wards.get(&province)?.get(names.one(district))?.get(names.one(ward)).copied()
    }

    /// A new-format address that is a new address of the mapping.
    pub fn new_address(&self, province: ProvinceId, ward: &str, names: &mut Scratch) -> Option<Current> {
        self.new_wards.get(&province)?.get(names.one(ward)).copied()
    }
}
