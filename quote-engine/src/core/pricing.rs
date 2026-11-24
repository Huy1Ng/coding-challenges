//! Spec 2.2: lane, chargeable weight, base fee, surcharge and total, each its own step.

use std::num::NonZeroU64;

use super::Rejection;
use super::calendar::Day;
use super::calendar::{Days, Routing, Shipment};
use super::geo::{Geo, Lane, ProvinceId, Scheme, lane};
use super::units::{Dong, Grams, Percent, Rounded};

/// cm³ per gram of volume weight (spec 2.2 step 2).
const VOLUMETRIC_DIVISOR: u128 = 5;
/// Spec 2.2 step 3: a step is each full 1,000 VND above the reference price.
const FUEL_STEP: Dong = Dong(1_000);
/// Spec 2.2 step 4: the total is rounded to the nearest 1,000 VND, half up.
const TOTAL_STEP: Dong = Dong(1_000);

// ---- Fees (fees.json) and fuel prices (fuel-prices.json)

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vehicle {
    Motorbike,
    Truck,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fuel {
    Petrol,
    Diesel,
}

pub struct Fees {
    pub blocks: Blocks,
    pub lanes: [LaneFee; 4], // by `Lane`
    pub fuel: [FuelRule; 2], // by `Vehicle`
    pub surcharge: SurchargeRule,
}

impl Fees {
    pub fn lane(&self, l: Lane) -> &LaneFee {
        &self.lanes[l as usize]
    }
    pub fn fuel(&self, v: Vehicle) -> &FuelRule {
        &self.fuel[v as usize]
    }
}

/// The first block and the size of every extra block.
pub struct Blocks {
    first: Grams,
    extra: Grams, // positive: it divides
}

impl Blocks {
    pub fn new(first: Grams, extra: Grams) -> Option<Self> {
        (extra.0 > 0).then_some(Blocks { first, extra })
    }
}

pub struct LaneFee {
    pub first_block: Dong,
    pub per_extra_block: Dong,
    pub vehicle: Vehicle,
    pub transit: Days,
}

pub struct FuelRule {
    pub fuel: Fuel,
    pub reference: Dong,
}

pub struct SurchargeRule {
    pub per_step: Percent,
    pub cap: Percent,
}

/// One fuel price board.
#[derive(Clone, Copy, Debug)]
pub struct FuelBoard {
    pub petrol: Dong,
    pub diesel: Dong,
}

impl FuelBoard {
    pub fn price(&self, f: Fuel) -> Dong {
        match f {
            Fuel::Petrol => self.petrol,
            Fuel::Diesel => self.diesel,
        }
    }
}

// ---- The parcel: a positive weight, and all three dimensions or none

#[derive(Clone, Copy, Debug)]
pub struct Parcel {
    weight: NonZeroU64,
    dims: Option<Dims>,
}

/// Length, width and height in cm, all positive.
#[derive(Clone, Copy, Debug)]
pub struct Dims([NonZeroU64; 3]);

impl Parcel {
    pub fn new(weight: NonZeroU64, dims: Option<Dims>) -> Self {
        Parcel { weight, dims }
    }
}

impl Dims {
    pub fn new(l: NonZeroU64, w: NonZeroU64, h: NonZeroU64) -> Self {
        Dims([l, w, h])
    }
}

// ---- The steps

/// The larger of actual and volume weight (l × w × h / 5, rounded up).
/// Saturates instead of overflowing, so an absurd parcel is simply too heavy.
pub fn chargeable(p: &Parcel) -> Grams {
    let weight = Grams(p.weight.get());
    let Some(Dims(dims)) = p.dims else { return weight };
    let [l, w, h] = dims.map(|x| u128::from(x.get()));
    let cm3 = l.checked_mul(w).and_then(|lw| lw.checked_mul(h)).unwrap_or(u128::MAX);
    weight.max(Grams(u64::try_from(cm3.div_ceil(VOLUMETRIC_DIVISOR)).unwrap_or(u64::MAX)))
}

/// First block, plus one `per_extra_block` for every started extra block.
pub fn base_fee(fee: &LaneFee, blocks: &Blocks, g: Grams) -> Dong {
    let extra_blocks = g.0.saturating_sub(blocks.first.0).div_ceil(blocks.extra.0);
    fee.first_block + fee.per_extra_block * extra_blocks
}

/// `per_step` percent of the base per full step above the reference, capped, rounded down.
pub fn surcharge(base: Dong, price: Dong, rule: &FuelRule, s: &SurchargeRule) -> Dong {
    let steps = price.0.saturating_sub(rule.reference.0) / FUEL_STEP.0;
    let percent = steps.saturating_mul(u64::from(s.per_step.0)).min(u64::from(s.cap.0));
    base * Percent(percent as u32)
}

pub type Total = Rounded<Dong>;

pub fn total(base: Dong, surcharge: Dong) -> Total {
    (base + surcharge).round_half_up(TOTAL_STEP)
}

/// Everything an order needs before it takes capacity. Only `price` builds one.
#[derive(Clone, Copy, Debug)]
pub struct Priced {
    pub(super) lane: Lane,
    pub(super) routing: Routing,
    pub(super) vehicle: Vehicle,
    pub(super) origin: ProvinceId, // the hub follows it
    pub(super) day: Day,
    pub(super) chargeable: Grams,
    pub(super) base: Dong,
    pub(super) surcharge: Dong,
    pub(super) total: Total,
    pub(super) transit: Days, // lane transit plus extra days for distance
}

/// Pure: reads only `Fees` and `Geo`. Rejects with NO_ROUTE; TOO_HEAVY is the
/// next step (`Hubs::fits`).
pub fn price<L: Scheme>(fees: &Fees, geo: &Geo, s: &Shipment<L>) -> Result<Priced, Rejection> {
    let (era, from, to) = (s.era(), s.from(), s.to());
    let lane = lane(geo, from, to);
    let fee = fees.lane(lane);
    let routing = era.route(geo, from, to)?;
    let vehicle = routing.vehicle(fee.vehicle);
    let g = chargeable(s.parcel());
    let base = base_fee(fee, &fees.blocks, g);
    let fuel = fees.fuel(vehicle);
    let surcharge = surcharge(base, era.fuel().price(fuel.fuel), fuel, &fees.surcharge);
    Ok(Priced {
        lane,
        routing,
        vehicle,
        origin: from.province(),
        day: era.day(),
        chargeable: g,
        base,
        surcharge,
        total: total(base, surcharge),
        transit: fee.transit + routing.extra_days(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(x: u64) -> NonZeroU64 {
        NonZeroU64::new(x).unwrap()
    }

    fn fee(first: u64, extra: u64) -> LaneFee {
        LaneFee { first_block: Dong(first), per_extra_block: Dong(extra), vehicle: Vehicle::Truck, transit: Days(2) }
    }

    #[test]
    fn chargeable_is_the_larger_weight() {
        assert_eq!(chargeable(&Parcel::new(n(800), Some(Dims::new(n(30), n(20), n(20))))), Grams(2400));
        assert_eq!(chargeable(&Parcel::new(n(800), Some(Dims::new(n(1), n(1), n(6))))), Grams(800));
        assert_eq!(chargeable(&Parcel::new(n(1), Some(Dims::new(n(1), n(1), n(6))))), Grams(2)); // 6 / 5 rounds up
        assert_eq!(chargeable(&Parcel::new(n(1500), None)), Grams(1500));
        let huge = n(u64::MAX);
        assert_eq!(chargeable(&Parcel::new(n(1), Some(Dims::new(huge, huge, huge)))), Grams(u64::MAX));
    }

    #[test]
    fn base_fee_counts_started_blocks() {
        let blocks = Blocks::new(Grams(1000), Grams(500)).unwrap();
        let f = fee(30_000, 5_000);
        assert_eq!(base_fee(&f, &blocks, Grams(800)), Dong(30_000));
        assert_eq!(base_fee(&f, &blocks, Grams(1000)), Dong(30_000));
        assert_eq!(base_fee(&f, &blocks, Grams(1001)), Dong(35_000));
        assert_eq!(base_fee(&f, &blocks, Grams(1500)), Dong(35_000));
        assert_eq!(base_fee(&fee(22_000, 4_000), &blocks, Grams(2200)), Dong(34_000)); // spec 2.2: three started blocks
        assert_eq!(base_fee(&f, &blocks, Grams(u64::MAX)), Dong(u64::MAX)); // saturates; TOO_HEAVY follows
    }

    #[test]
    fn surcharge_counts_full_steps_rounds_down_and_caps() {
        let diesel = FuelRule { fuel: Fuel::Diesel, reference: Dong(18_000) };
        let s = SurchargeRule { per_step: Percent(3), cap: Percent(15) };
        assert_eq!(surcharge(Dong(35_000), Dong(19_707), &diesel, &s), Dong(1_050)); // order-0001
        assert_eq!(surcharge(Dong(35_000), Dong(17_000), &diesel, &s), Dong(0)); // below the reference
        assert_eq!(surcharge(Dong(35_000), Dong(18_999), &diesel, &s), Dong(0)); // no full step
        assert_eq!(surcharge(Dong(35_000), Dong(99_000), &diesel, &s), Dong(5_250)); // capped at 15%
        assert_eq!(surcharge(Dong(33_333), Dong(19_000), &diesel, &s), Dong(999)); // 999.99 rounds down
    }

    #[test]
    fn total_rounds_half_up_to_1000() {
        assert_eq!(total(Dong(35_000), Dong(1_050)).get(), Dong(36_000));
        assert_eq!(total(Dong(15_000), Dong(450)).get(), Dong(15_000));
        assert_eq!(total(Dong(15_000), Dong(500)).get(), Dong(16_000));
        assert_eq!(total(Dong(15_000), Dong(499)).get(), Dong(15_000));
    }
}
