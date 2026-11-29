//! Name → id tables built from the data folder. The core never sees these names.

use std::collections::HashMap;
use std::num::TryFromIntError;

use super::name::Scratch;
use quote_core::Vehicle;
use quote_core::capacity::NoCapacityError;
use quote_core::geo::{CurrentAddress, Depot, DepotId, ProvinceId, WardId};

/// A name of provinces.json: row `i`. The file names the depots, and the provinces before and after the merger are among those names, so a name is either the depot of that name or the province of that name. Which one is the caller's to say.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Named {
    depot: DepotId,
    province: ProvinceId,
}

impl Named {
    /// Fails past the last row the ids can number.
    pub fn new(row: usize) -> Result<Self, TryFromIntError> {
        Ok(Named { depot: DepotId::new(row)?, province: ProvinceId::new(row)? })
    }
    pub fn depot(self) -> DepotId {
        self.depot
    }
    pub fn province(self) -> ProvinceId {
        self.province
    }
}

/// A ward of mapping.csv and the depot its row came from. Becomes a `CurrentAddress` once the depot table is built.
#[derive(Clone, Copy, Debug)]
pub struct Ward {
    pub depot: DepotId,
    pub id: WardId,
}

/// Keys are normalised names. Nested maps let a lookup borrow `&str` keys.
pub struct Places {
    pub(crate) provinces: HashMap<String, Named>,
    /// Every depot, by id: entry `i` is `DepotId(i)`.
    pub(crate) depots: Vec<Depot>,
    /// depot → district → ward → the ward and the depot it came from (mapping rows, old side)
    pub(crate) old_wards: HashMap<DepotId, HashMap<String, HashMap<String, Ward>>>,
    /// current province → ward → the ward and the depot it came from (mapping rows, new side)
    pub(crate) new_wards: HashMap<ProvinceId, HashMap<String, Ward>>,
    /// Names as the files spell them, by id: provinces.json for depots and provinces, regions.json for regions. Only for messages.
    pub(crate) province_names: Vec<String>,
    pub(crate) region_names: Vec<String>,
}

impl Places {
    pub fn depot(&self, id: DepotId) -> Depot {
        self.depots[id.index()]
    }

    pub fn depot_name(&self, id: DepotId) -> &str {
        &self.province_names[id.index()]
    }

    fn address(&self, w: &Ward) -> CurrentAddress {
        CurrentAddress { depot: self.depot(w.depot), locality: w.id }
    }

    /// The province (motorbike) or region (truck) with no capacity: the one the error's place names.
    pub fn room_name(&self, e: &NoCapacityError) -> &str {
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
        depot: DepotId,
        district: &str,
        ward: &str,
        names: &mut Scratch,
    ) -> Option<CurrentAddress> {
        self.old_wards.get(&depot)?.get(names.one(district))?.get(names.one(ward)).map(|a| self.address(a))
    }

    /// A new-format address that is a new address of the mapping.
    pub fn new_address(&self, province: ProvinceId, ward: &str, names: &mut Scratch) -> Option<CurrentAddress> {
        self.new_wards.get(&province)?.get(names.one(ward)).map(|a| self.address(a))
    }
}
