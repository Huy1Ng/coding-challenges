//! Spec 2.2: lane, chargeable weight, base fee, surcharge and total, each its own step.

use std::num::NonZeroU64;

use time::Date;

use super::calendar::{Fuel, RoadRules, Terms};
use super::geo::{Geo, Lane, Leg, ProvinceId};
use super::{Days, Dong, Grams, Km, Percent, Rejection, Vehicle};

// Money stays in whole dong and saturates instead of overflowing: only an absurd parcel gets near `u64::MAX`, and TOO_HEAVY rejects it right after pricing, so a saturated amount is never printed.

/// cm³ per gram of volume weight (spec 2.2 step 2).
const VOLUMETRIC_DIVISOR: u128 = 5;
/// Spec 2.2 step 3: a step is each full 1,000 VND above the reference price.
const FUEL_STEP: u64 = 1_000;
/// Spec 2.2 step 4: the total is rounded to the nearest 1,000 VND, half up.
const TOTAL_STEP: u64 = 1_000;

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
        Some(Blocks { first, extra: NonZeroU64::new(extra.0)? })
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

// ---- The parcel: a positive weight, and all three dimensions or none

/// Grams in the input, positive.
#[derive(Clone, Copy, Debug)]
pub enum Parcel {
    Weighed(NonZeroU64),
    Measured { weight: NonZeroU64, dims: Dims },
}

/// Length, width and height in cm, all positive.
#[derive(Clone, Copy, Debug)]
pub struct Dims([NonZeroU64; 3]);

/// The weight the spec charges. The field is private and only `Parcel::chargeable` makes one, so code that takes a `ChargeableGrams` cannot be handed a raw weight. It converts into `Grams`, never the other way.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct ChargeableGrams(Grams);

impl From<ChargeableGrams> for Grams {
    fn from(g: ChargeableGrams) -> Grams {
        g.0
    }
}

impl Parcel {
    /// The larger of actual and volume weight (l × w × h / 5, rounded up). Saturates instead of overflowing, so an absurd parcel is simply too heavy.
    pub fn chargeable(&self) -> ChargeableGrams {
        match *self {
            Parcel::Weighed(weight) => ChargeableGrams(Grams(weight.get())),
            Parcel::Measured { weight, dims: Dims(dims) } => {
                let [l, w, h] = dims.map(|x| u128::from(x.get()));
                let cm3 = l.checked_mul(w).and_then(|lw| lw.checked_mul(h)).unwrap_or(u128::MAX);
                ChargeableGrams(Grams(
                    weight.get().max(u64::try_from(cm3.div_ceil(VOLUMETRIC_DIVISOR)).unwrap_or(u64::MAX)),
                ))
            }
        }
    }
}

impl Dims {
    pub fn new(l: NonZeroU64, w: NonZeroU64, h: NonZeroU64) -> Self {
        Dims([l, w, h])
    }
}

// ---- Shipments

/// What is sent and how far: the leg and the parcel. Not `Clone`: `price` consumes it.
pub struct Shipment {
    leg: Leg,
    parcel: Parcel,
}

impl Shipment {
    pub fn new(leg: Leg, parcel: Parcel) -> Self {
        Shipment { leg, parcel }
    }
}

// ---- Routing (spec 2.5): by lane before the roads date, by road distance from it

/// By lane before the roads date; by road distance between the depots from it (NO_ROUTE if none).
pub fn route(terms: &Terms, geo: &Geo, leg: &Leg) -> Result<Routing, Rejection> {
    let Some(rules) = terms.by_road() else { return Ok(Routing(Mode::ByLane)) };
    let km = leg.km(geo).ok_or(Rejection::NoRoute)?;
    Ok(Routing(Mode::ByRoad { km, rules }))
}

/// The distance a quote went by: none before the roads date, the road distance between the depots from it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Distance {
    ByLane,
    ByRoad(Km),
}

/// How the vehicle is chosen. The field is private, so only `route` can make one, and it picks the mode from the terms. Code outside this file cannot write "by lane" for an order dated after the roads date.
#[derive(Clone, Copy, Debug)]
pub struct Routing(Mode);

#[derive(Clone, Copy, Debug)]
enum Mode {
    ByLane,
    ByRoad { km: Km, rules: RoadRules },
}

impl Routing {
    /// `distance_km` in the output.
    pub fn distance(&self) -> Distance {
        match self.0 {
            Mode::ByLane => Distance::ByLane,
            Mode::ByRoad { km, .. } => Distance::ByRoad(km),
        }
    }

    pub fn vehicle(&self, by_lane: Vehicle) -> Vehicle {
        match self.0 {
            Mode::ByLane => by_lane,
            Mode::ByRoad { km, rules } => rules.vehicle(km),
        }
    }

    pub fn extra_days(&self) -> Days {
        match self.0 {
            Mode::ByLane => Days(0),
            Mode::ByRoad { km, rules } => rules.extra_days(km),
        }
    }
}

// ---- The steps

/// First block, plus one `per_extra_block` for every started extra block.
pub fn base_fee(fee: &LaneFee, blocks: &Blocks, g: ChargeableGrams) -> Dong {
    let Grams(g) = g.into();
    let over = g.saturating_sub(blocks.first.0);
    let extra_blocks = over / blocks.extra + u64::from(over % blocks.extra != 0); // started blocks; cannot overflow
    Dong(fee.first_block.0.saturating_add(fee.per_extra_block.0.saturating_mul(extra_blocks)))
}

/// `per_step` percent of the base per full step above the reference, capped, rounded down.
pub fn surcharge(Dong(base): Dong, Dong(price): Dong, rule: &FuelRule, s: &SurchargeRule) -> Dong {
    let steps = price.saturating_sub(rule.reference.0) / FUEL_STEP;
    let percent = steps.saturating_mul(u64::from(s.per_step)).min(u64::from(s.cap));
    let share = u128::from(base) * u128::from(percent) / 100;
    Dong(u64::try_from(share).unwrap_or(u64::MAX))
}

/// What an order costs. The total is derived, so it cannot disagree with its parts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Price {
    pub base: Dong,
    pub surcharge: Dong,
}

impl Price {
    /// Base plus surcharge, to the nearest 1,000 dong, half up.
    pub fn total(&self) -> Total {
        let (Dong(base), Dong(surcharge)) = (self.base, self.surcharge);
        let sum = base.saturating_add(surcharge);
        Total(Dong(sum.saturating_add(TOTAL_STEP / 2) / TOTAL_STEP * TOTAL_STEP))
    }
}

/// A rounded amount. The field is private and only `Price::total` makes one, so code that takes a `Total` cannot be handed an unrounded value. It converts into `Dong`, never the other way.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Total(Dong);

impl From<Total> for Dong {
    fn from(t: Total) -> Dong {
        t.0
    }
}

/// Everything worked out from the order, before TOO_HEAVY. Opaque outside the core: only `price` builds one, and `dispatch::quote` takes it apart, every field, into a `Quote`. Not `Clone`: one shipment, one priced, one quote.
#[derive(Debug)]
pub struct Priced {
    pub(super) lane: Lane,
    pub(super) routing: Routing,
    pub(super) vehicle: Vehicle,
    pub(super) origin: ProvinceId, // the hub follows it
    pub(super) day: Date,
    pub(super) chargeable: ChargeableGrams,
    pub(super) price: Price,
    pub(super) transit: Days, // lane transit plus extra days for distance
}

/// Stage `Shipment → Priced`: spec 2.2 and 2.5, one line per step. Pure. Rejects with NO_ROUTE.
pub fn price(terms: &Terms, fees: &Fees, geo: &Geo, s: Shipment) -> Result<Priced, Rejection> {
    let Shipment { leg, parcel } = s;
    let lane = leg.lane();
    let fee = fees.lane(lane);
    let routing = route(terms, geo, &leg)?;
    let vehicle = routing.vehicle(fee.vehicle);
    let g = parcel.chargeable();
    let base = base_fee(fee, &fees.blocks, g);
    let fuel = fees.fuel(vehicle);
    let surcharge = surcharge(base, terms.fuel().price(fuel.fuel), fuel, &fees.surcharge);
    Ok(Priced {
        lane,
        routing,
        vehicle,
        origin: leg.origin(),
        day: terms.day(),
        chargeable: g,
        price: Price { base, surcharge },
        transit: Days(fee.transit.0.saturating_add(routing.extra_days().0)),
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
        let measured = |weight, l, w, h| Parcel::Measured { weight: n(weight), dims: Dims::new(n(l), n(w), n(h)) };
        assert_eq!(Grams::from(measured(800, 30, 20, 20).chargeable()), Grams(2400));
        assert_eq!(Grams::from(measured(800, 1, 1, 6).chargeable()), Grams(800));
        assert_eq!(Grams::from(measured(1, 1, 1, 6).chargeable()), Grams(2)); // 6 / 5 rounds up
        assert_eq!(Grams::from(Parcel::Weighed(n(1500)).chargeable()), Grams(1500));
        assert_eq!(Grams::from(measured(1, u64::MAX, u64::MAX, u64::MAX).chargeable()), Grams(u64::MAX));
    }

    #[test]
    fn base_fee_counts_started_blocks() {
        let blocks = Blocks::new(Grams(1000), Grams(500)).unwrap();
        let f = fee(30_000, 5_000);
        assert_eq!(base_fee(&f, &blocks, ChargeableGrams(Grams(800))), Dong(30_000));
        assert_eq!(base_fee(&f, &blocks, ChargeableGrams(Grams(1000))), Dong(30_000));
        assert_eq!(base_fee(&f, &blocks, ChargeableGrams(Grams(1001))), Dong(35_000));
        assert_eq!(base_fee(&f, &blocks, ChargeableGrams(Grams(1500))), Dong(35_000));
        assert_eq!(base_fee(&fee(22_000, 4_000), &blocks, ChargeableGrams(Grams(2200))), Dong(34_000)); // spec 2.2: three started blocks
        assert_eq!(base_fee(&f, &blocks, ChargeableGrams(Grams(u64::MAX))), Dong(u64::MAX)); // saturates; TOO_HEAVY follows
    }

    #[test]
    fn surcharge_counts_full_steps_rounds_down_and_caps() {
        let diesel = FuelRule { fuel: Fuel::Diesel, reference: Dong(18_000) };
        let s = SurchargeRule { per_step: 3, cap: 15 };
        assert_eq!(surcharge(Dong(35_000), Dong(19_707), &diesel, &s), Dong(1_050)); // order-0001
        assert_eq!(surcharge(Dong(35_000), Dong(17_000), &diesel, &s), Dong(0)); // below the reference
        assert_eq!(surcharge(Dong(35_000), Dong(18_999), &diesel, &s), Dong(0)); // no full step
        assert_eq!(surcharge(Dong(35_000), Dong(99_000), &diesel, &s), Dong(5_250)); // capped at 15%
        assert_eq!(surcharge(Dong(33_333), Dong(19_000), &diesel, &s), Dong(999)); // 999.99 rounds down
    }

    #[test]
    fn total_rounds_half_up_to_1000() {
        let total = |base, surcharge| Dong::from(Price { base: Dong(base), surcharge: Dong(surcharge) }.total());
        assert_eq!(total(35_000, 1_050), Dong(36_000));
        assert_eq!(total(15_000, 450), Dong(15_000));
        assert_eq!(total(15_000, 500), Dong(16_000));
        assert_eq!(total(15_000, 499), Dong(15_000));
    }
}
