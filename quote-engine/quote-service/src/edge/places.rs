//! Name → id tables built from the data folder. The core never sees these names.

use std::collections::HashMap;
use std::num::TryFromIntError;

use super::name::Scratch;
use quote_core::Vehicle;
use quote_core::dispatch::OffBoardError;
use quote_core::edition::{ProvinceId, Wards2025Address};
use quote_core::geo::Depot;

/// A name of provinces.json: row `i`. The file names the depots, and the provinces of every edition are among those names, so a name is either the depot of that name or the province of that name. Which one is the caller's to say.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Named {
    depot: Depot,
    province: ProvinceId,
}

impl Named {
    /// Fails past the last row the ids can number.
    pub fn new(row: usize) -> Result<Self, TryFromIntError> {
        Ok(Named { depot: Depot::new(row)?, province: ProvinceId::new(row)? })
    }
    pub fn depot(self) -> Depot {
        self.depot
    }
    pub fn province(self) -> ProvinceId {
        self.province
    }
}

/// Keys are normalised names. Nested maps let a lookup borrow `&str` keys.
pub struct Places {
    pub(crate) provinces: HashMap<String, Named>,
    /// depot → district → ward → `Wards2025` address (mapping rows, old side)
    pub(crate) old_wards: HashMap<Depot, HashMap<String, HashMap<String, Wards2025Address>>>,
    /// `Wards2025` province → ward → address (mapping rows, new side)
    pub(crate) new_wards: HashMap<ProvinceId, HashMap<String, Wards2025Address>>,
    /// Names as the files spell them, by id: provinces.json for depots and provinces, regions.json for regions. Only for messages.
    pub(crate) province_names: Vec<String>,
    pub(crate) region_names: Vec<String>,
}

impl Places {
    pub fn depot_name(&self, depot: Depot) -> &str {
        &self.province_names[depot.index()]
    }

    /// The spec's hub that is missing: the province (motorbike) or region (truck) the error's place names.
    pub fn hub_name(&self, e: &OffBoardError) -> &str {
        match e.vehicle {
            Vehicle::Motorbike => &self.province_names[e.place.province.index()],
            Vehicle::Truck => &self.region_names[e.place.region.index()],
        }
    }

    pub fn province(&self, name: &str, names: &mut Scratch) -> Option<Named> {
        self.provinces.get(names.one(name)).copied()
    }

    /// An old-format address that is a row of the mapping.
    pub fn old_address(
        &self,
        depot: Depot,
        district: &str,
        ward: &str,
        names: &mut Scratch,
    ) -> Option<Wards2025Address> {
        self.old_wards.get(&depot)?.get(names.one(district))?.get(names.one(ward)).copied()
    }

    /// A new-format address that is a new address of the mapping.
    pub fn new_address(&self, province: ProvinceId, ward: &str, names: &mut Scratch) -> Option<Wards2025Address> {
        self.new_wards.get(&province)?.get(names.one(ward)).copied()
    }
}
