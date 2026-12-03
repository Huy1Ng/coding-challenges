//! Facts, undated: the fees (fees.json, spec 2.4), named as the file names them: the block sizes, the fees and service of each lane, each vehicle's reference price, and the fuel surcharge. fees.json has no effective period, so a fee change is a relaunch with another file.

use std::num::NonZeroU64;

use super::vehicle::FuelPrices;
use super::{Days, Dong, Grams, Lane, Percent, Vehicle};

/// fees.json, one field per key.
pub struct Fees {
    pub first_block_g: Grams,
    /// Grams; it divides.
    pub extra_block_g: NonZeroU64,
    pub lanes: Lanes,
    /// fees.json `fuel.*.reference_price`: the fuel price above which the surcharge starts.
    pub reference_price: FuelPrices,
    pub surcharge_percent_per_step: Percent,
    pub cap_percent: Percent,
}

/// fees.json `lanes`: one `LaneFees` per lane.
pub struct Lanes {
    pub local: LaneFees,
    pub same_province: LaneFees,
    pub same_region: LaneFees,
    pub cross_region: LaneFees,
}

impl Lanes {
    pub fn get(&self, lane: Lane) -> &LaneFees {
        match lane {
            Lane::Local => &self.local,
            Lane::SameProvince => &self.same_province,
            Lane::SameRegion => &self.same_region,
            Lane::CrossRegion => &self.cross_region,
        }
    }
}

/// One row of fees.json `lanes`: what the lane costs, its vehicle before the distance rule starts, and its transit time.
pub struct LaneFees {
    pub first_block: Dong,
    pub per_extra_block: Dong,
    pub vehicle: Vehicle,
    pub transit_days: Days,
}
