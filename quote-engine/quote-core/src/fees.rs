//! Facts, undated: the fees (fees.json, spec 2.4): blocks, the price and service of each lane, the fuel price above which each vehicle's surcharge starts, and the fuel surcharge. fees.json has no effective period, so a fee change is a relaunch with another file.

use std::num::NonZeroU64;

use super::leg::Lane;
use super::vehicle::FuelPrices;
use super::{Days, Dong, Grams, Percent, Vehicle};

pub struct Fees {
    pub blocks: Blocks,
    pub lanes: Lanes,
    /// fees.json `fuel.*.reference_price` (spec: the reference price): the fuel price above which the surcharge starts.
    pub surcharge_from: FuelPrices,
    pub surcharge: SurchargeRate,
}

/// The first block and the size of every extra block.
pub struct Blocks {
    pub(crate) first: Grams,
    pub(crate) extra: NonZeroU64, // grams; it divides
}

impl Blocks {
    /// `extra` in grams.
    pub fn new(first: Grams, extra: NonZeroU64) -> Self {
        Blocks { first, extra }
    }
}

/// fees.json `lanes`: one `Service` per lane.
pub struct Lanes {
    pub local: Service,
    pub same_province: Service,
    pub same_region: Service,
    pub cross_region: Service,
}

impl Lanes {
    pub fn get(&self, lane: Lane) -> &Service {
        match lane {
            Lane::Local => &self.local,
            Lane::SameProvince => &self.same_province,
            Lane::SameRegion => &self.same_region,
            Lane::CrossRegion => &self.cross_region,
        }
    }
}

/// One row of fees.json `lanes`: what the lane costs, its vehicle before the distance rule starts, and its transit time.
pub struct Service {
    pub first_block_fee: Dong,
    pub per_extra_block_fee: Dong,
    pub vehicle: Vehicle,
    pub transit_days: Days,
}

/// fees.json `surcharge_percent_per_step` and `cap_percent`: how the fuel surcharge grows with the price above `surcharge_from` (spec 2.2 step 3).
pub struct SurchargeRate {
    pub per_step: Percent,
    pub cap: Percent,
}
