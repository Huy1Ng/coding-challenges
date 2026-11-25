//! Spec 2.2: lane, chargeable weight, base fee, surcharge and total, each its own step.

use std::num::NonZeroU64;

use super::calendar::{Day, Era, Fuel, RoadRules};
use super::geo::{Geo, Lane, Legacy, Merged, ProvinceId, Scheme, lane};
use super::{Dong, Grams, Km, Percent, Rejection, Vehicle};

// Money stays in whole dong and saturates instead of overflowing: only an absurd parcel gets near `u64::MAX`, and TOO_HEAVY rejects it right after pricing, so a saturated amount is never printed.

/// cm³ per gram of volume weight (spec 2.2 step 2).
const VOLUMETRIC_DIVISOR: u128 = 5;
/// Spec 2.2 step 3: a step is each full 1,000 VND above the reference price.
const FUEL_STEP: Dong = 1_000;
/// Spec 2.2 step 4: the total is rounded to the nearest 1,000 VND, half up.
const TOTAL_STEP: Dong = 1_000;

// ---- Fees (fees.json) and fuel prices (fuel-prices.json)

pub struct Fees {
    pub blocks: Blocks,
    pub lanes: [LaneFee; 4], // Local, SameProvince, SameRegion, CrossRegion
    pub fuel: [FuelRule; 2], // Motorbike, Truck
    pub surcharge: SurchargeRule,
}

impl Fees {
    pub fn lane(&self, l: Lane) -> &LaneFee {
        let [local, same_province, same_region, cross_region] = &self.lanes;
        match l {
            Lane::Local => local,
            Lane::SameProvince => same_province,
            Lane::SameRegion => same_region,
            Lane::CrossRegion => cross_region,
        }
    }
    pub fn fuel(&self, v: Vehicle) -> &FuelRule {
        let [motorbike, truck] = &self.fuel;
        match v {
            Vehicle::Motorbike => motorbike,
            Vehicle::Truck => truck,
        }
    }
}

/// The first block and the size of every extra block.
pub struct Blocks {
    first: Grams,
    extra: NonZeroU64, // grams; it divides
}

impl Blocks {
    pub fn new(first: Grams, extra: Grams) -> Option<Self> {
        Some(Blocks { first, extra: NonZeroU64::new(extra)? })
    }
}

pub struct LaneFee {
    pub first_block: Dong,
    pub per_extra_block: Dong,
    pub vehicle: Vehicle,
    pub transit: u32, // days
}

pub struct FuelRule {
    pub fuel: Fuel,
    pub reference: Dong,
}

pub struct SurchargeRule {
    pub per_step: Percent,
    pub cap: Percent,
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

// ---- Shipments

/// An order the core can price. Its scheme always matches its date: both addresses are an `L`, and an `Era<L>` only comes from `Calendar::in_effect`.
pub struct Shipment<L: Scheme> {
    era: Era<L>,
    from: L,
    to: L,
    parcel: Parcel,
}

impl<L: Scheme> Shipment<L> {
    pub fn new(era: Era<L>, from: L, to: L, parcel: Parcel) -> Self {
        Shipment { era, from, to, parcel }
    }

    pub fn era(&self) -> &Era<L> {
        &self.era
    }
    pub fn from(&self) -> &L {
        &self.from
    }
    pub fn to(&self) -> &L {
        &self.to
    }
    pub fn parcel(&self) -> &Parcel {
        &self.parcel
    }
}

pub enum AnyShipment {
    Legacy(Shipment<Legacy>),
    Merged(Shipment<Merged>),
}

impl AnyShipment {
    /// The only place the era is matched. Everything below is generic over `L`.
    pub fn price(self, fees: &Fees, geo: &Geo) -> Result<Priced, Rejection> {
        match self {
            AnyShipment::Legacy(s) => price(fees, geo, &s),
            AnyShipment::Merged(s) => price(fees, geo, &s),
        }
    }
}

// ---- Routing (spec 2.5): by lane before the roads date, by road distance from it

/// By lane before the roads date; by road distance between the depots from it (NO_ROUTE if none).
pub fn route<L: Scheme>(era: &Era<L>, geo: &Geo, from: &L, to: &L) -> Result<Routing, Rejection> {
    let Some(rules) = era.by_road() else { return Ok(Routing(Mode::ByLane)) };
    let km = geo.km(from.depot(), to.depot()).ok_or(Rejection::NoRoute)?;
    Ok(Routing(Mode::ByRoad { km, rules }))
}

/// How the vehicle is chosen. The field is private, so only `route` can make one, and it picks the mode from the era. Code outside this file cannot write "by lane" for an order dated after the roads date.
#[derive(Clone, Copy, Debug)]
pub struct Routing(Mode);

#[derive(Clone, Copy, Debug)]
enum Mode {
    ByLane,
    ByRoad { km: Km, rules: RoadRules },
}

impl Routing {
    /// `distance_km` in the output.
    pub fn km(&self) -> Option<Km> {
        match self.0 {
            Mode::ByLane => None,
            Mode::ByRoad { km, .. } => Some(km),
        }
    }

    pub fn vehicle(&self, by_lane: Vehicle) -> Vehicle {
        match self.0 {
            Mode::ByLane => by_lane,
            Mode::ByRoad { km, rules } => rules.vehicle(km),
        }
    }

    pub fn extra_days(&self) -> u32 {
        match self.0 {
            Mode::ByLane => 0,
            Mode::ByRoad { km, rules } => rules.extra_days(km),
        }
    }
}

// ---- The steps

/// The larger of actual and volume weight (l × w × h / 5, rounded up). Saturates instead of overflowing, so an absurd parcel is simply too heavy.
pub fn chargeable(p: &Parcel) -> Grams {
    let weight = p.weight.get();
    let Some(Dims(dims)) = p.dims else { return weight };
    let [l, w, h] = dims.map(|x| u128::from(x.get()));
    let cm3 = l.checked_mul(w).and_then(|lw| lw.checked_mul(h)).unwrap_or(u128::MAX);
    weight.max(u64::try_from(cm3.div_ceil(VOLUMETRIC_DIVISOR)).unwrap_or(u64::MAX))
}

/// First block, plus one `per_extra_block` for every started extra block.
pub fn base_fee(fee: &LaneFee, blocks: &Blocks, g: Grams) -> Dong {
    let over = g.saturating_sub(blocks.first);
    let extra_blocks = over / blocks.extra + u64::from(over % blocks.extra != 0); // started blocks; cannot overflow
    fee.first_block.saturating_add(fee.per_extra_block.saturating_mul(extra_blocks))
}

/// `per_step` percent of the base per full step above the reference, capped, rounded down.
pub fn surcharge(base: Dong, price: Dong, rule: &FuelRule, s: &SurchargeRule) -> Dong {
    let steps = price.saturating_sub(rule.reference) / FUEL_STEP;
    let percent = steps.saturating_mul(u64::from(s.per_step)).min(u64::from(s.cap));
    let share = u128::from(base) * u128::from(percent) / 100;
    u64::try_from(share).unwrap_or(u64::MAX)
}

/// An amount that went through rounding. The field is private and only `total` makes one, so code that takes a `Rounded<M>` cannot be handed an unrounded value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rounded<M>(M);

impl<M: Copy> Rounded<M> {
    pub fn get(self) -> M {
        self.0
    }
}

pub type Total = Rounded<Dong>;

/// Base plus surcharge, to the nearest 1,000 dong, half up.
pub fn total(base: Dong, surcharge: Dong) -> Total {
    let sum = base.saturating_add(surcharge);
    Rounded(sum.saturating_add(TOTAL_STEP / 2) / TOTAL_STEP * TOTAL_STEP)
}

/// Everything an order needs before it takes capacity. Only `price` builds one. Not `Clone`, like `Plan`: one shipment, one priced, one plan.
#[derive(Debug)]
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
    pub(super) transit: u32, // days: lane transit plus extra days for distance
}

/// Pure: reads only `Fees` and `Geo`. Rejects with NO_ROUTE; TOO_HEAVY is the next step (`Hubs::fits`).
pub fn price<L: Scheme>(fees: &Fees, geo: &Geo, s: &Shipment<L>) -> Result<Priced, Rejection> {
    let (era, from, to) = (s.era(), s.from(), s.to());
    let lane = lane(geo, from, to);
    let fee = fees.lane(lane);
    let routing = route(era, geo, from, to)?;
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
        transit: fee.transit.saturating_add(routing.extra_days()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(x: u64) -> NonZeroU64 {
        NonZeroU64::new(x).unwrap()
    }

    fn fee(first: u64, extra: u64) -> LaneFee {
        LaneFee { first_block: first, per_extra_block: extra, vehicle: Vehicle::Truck, transit: 2 }
    }

    #[test]
    fn chargeable_is_the_larger_weight() {
        assert_eq!(chargeable(&Parcel::new(n(800), Some(Dims::new(n(30), n(20), n(20))))), 2400);
        assert_eq!(chargeable(&Parcel::new(n(800), Some(Dims::new(n(1), n(1), n(6))))), 800);
        assert_eq!(chargeable(&Parcel::new(n(1), Some(Dims::new(n(1), n(1), n(6))))), 2); // 6 / 5 rounds up
        assert_eq!(chargeable(&Parcel::new(n(1500), None)), 1500);
        let huge = n(u64::MAX);
        assert_eq!(chargeable(&Parcel::new(n(1), Some(Dims::new(huge, huge, huge)))), u64::MAX);
    }

    #[test]
    fn base_fee_counts_started_blocks() {
        let blocks = Blocks::new(1000, 500).unwrap();
        let f = fee(30_000, 5_000);
        assert_eq!(base_fee(&f, &blocks, 800), 30_000);
        assert_eq!(base_fee(&f, &blocks, 1000), 30_000);
        assert_eq!(base_fee(&f, &blocks, 1001), 35_000);
        assert_eq!(base_fee(&f, &blocks, 1500), 35_000);
        assert_eq!(base_fee(&fee(22_000, 4_000), &blocks, 2200), 34_000); // spec 2.2: three started blocks
        assert_eq!(base_fee(&f, &blocks, u64::MAX), u64::MAX); // saturates; TOO_HEAVY follows
    }

    #[test]
    fn surcharge_counts_full_steps_rounds_down_and_caps() {
        let diesel = FuelRule { fuel: Fuel::Diesel, reference: 18_000 };
        let s = SurchargeRule { per_step: 3, cap: 15 };
        assert_eq!(surcharge(35_000, 19_707, &diesel, &s), 1_050); // order-0001
        assert_eq!(surcharge(35_000, 17_000, &diesel, &s), 0); // below the reference
        assert_eq!(surcharge(35_000, 18_999, &diesel, &s), 0); // no full step
        assert_eq!(surcharge(35_000, 99_000, &diesel, &s), 5_250); // capped at 15%
        assert_eq!(surcharge(33_333, 19_000, &diesel, &s), 999); // 999.99 rounds down
    }

    #[test]
    fn total_rounds_half_up_to_1000() {
        assert_eq!(total(35_000, 1_050).get(), 36_000);
        assert_eq!(total(15_000, 450).get(), 15_000);
        assert_eq!(total(15_000, 500).get(), 16_000);
        assert_eq!(total(15_000, 499).get(), 15_000);
    }
}
