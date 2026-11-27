//! Spec 2.2: lane, chargeable weight, base fee, surcharge and total, each its own step.

use std::fmt;
use std::num::NonZeroU128;

use time::Date;

use super::geo::Depot;
use super::leg::{Lane, Leg};
use super::rules::{Blocks, Fees, FuelRule, Routing, Service, SurchargeRule, Terms};
use super::{Days, Dong, Grams, Km, Rejection, Vehicle};

// Nothing here saturates or wraps: every value is exact, or the step says why it is not. A parcel past every hub's room is `Chargeable::BeyondAnyHub`, so TOO_HEAVY; a price past `u64::MAX` dong is `MoneyOverflowError`, fatal once `quote` finds the parcel fits its hub.

/// cm³ per gram of volume weight (spec 2.2 step 2).
const VOLUMETRIC_DIVISOR: u128 = 5;
/// Spec 2.2 step 3: a step is each full 1,000 VND above the reference price.
const FUEL_STEP: u64 = 1_000;
/// Spec 2.2 step 4: the total is rounded to the nearest 1,000 VND, half up.
const TOTAL_STEP: u64 = 1_000;

// ---- The parcel: a positive weight, and all three dimensions or none

/// A positive whole number of the input (spec 2.7), kept exact: up to `u128`, or above it. Above is not an error: it is a real size, only one no hub can take.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Whole {
    Exact(NonZeroU128),
    AboveU128,
}

/// Grams in the input, positive.
#[derive(Clone, Copy, Debug)]
pub enum Parcel {
    WeightOnly(Whole),
    Measured { weight: Whole, dims: Dims },
}

/// Length, width and height in cm, all positive.
#[derive(Clone, Copy, Debug)]
pub struct Dims([Whole; 3]);

/// The weight the spec charges. The field is private and only `Parcel::chargeable` makes one, so code that takes a `ChargeableGrams` cannot be handed a raw weight. It converts into `Grams`, never the other way.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct ChargeableGrams(Grams);

impl From<ChargeableGrams> for Grams {
    fn from(g: ChargeableGrams) -> Grams {
        g.0
    }
}

/// What the spec charges by: grams, or more than `u64::MAX` grams. Every hub's room is a `u64` of grams, so the second is too heavy for any hub: TOO_HEAVY, not an error. Ordered as weights are: `BeyondAnyHub` is heavier than any grams.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Chargeable {
    Grams(ChargeableGrams),
    BeyondAnyHub,
}

impl Chargeable {
    /// Exact grams: within `u64`, or past every room.
    fn of(grams: u128) -> Chargeable {
        match u64::try_from(grams) {
            Ok(g) => Chargeable::Grams(ChargeableGrams(Grams(g))),
            Err(_) => Chargeable::BeyondAnyHub,
        }
    }
}

impl From<Whole> for Chargeable {
    /// An input weight in grams.
    fn from(weight: Whole) -> Chargeable {
        match weight {
            Whole::Exact(g) => Chargeable::of(g.get()),
            Whole::AboveU128 => Chargeable::BeyondAnyHub,
        }
    }
}

impl Parcel {
    /// The larger of actual and volume weight (l × w × h / 5, rounded up), exact.
    pub fn chargeable(&self) -> Chargeable {
        match *self {
            Parcel::WeightOnly(weight) => weight.into(),
            Parcel::Measured { weight, dims } => Chargeable::from(weight).max(dims.volume_weight()),
        }
    }
}

impl Dims {
    pub fn new(l: Whole, w: Whole, h: Whole) -> Self {
        Dims([l, w, h])
    }

    /// Grams, rounded up. A side past `u128` cm, or a volume past `u128` cm³, is past every room.
    fn volume_weight(self) -> Chargeable {
        let Dims([Whole::Exact(l), Whole::Exact(w), Whole::Exact(h)]) = self else {
            return Chargeable::BeyondAnyHub;
        };
        match l.get().checked_mul(w.get()).and_then(|lw| lw.checked_mul(h.get())) {
            Some(cm3) => Chargeable::of(cm3.div_ceil(VOLUMETRIC_DIVISOR)),
            None => Chargeable::BeyondAnyHub,
        }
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

// ---- Routing (spec 2.5): by lane before the distance rule starts, by road distance from then

/// The distance a quote went by: none before the distance rule starts, the road distance between the two depots from then.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Distance {
    ByLane,
    ByRoad(Km),
}

/// How the order travels. Private, fields too: only `route` builds one and only `price` reads it, so no other code can pick the vehicle by lane for an order dated once the distance rule has started. Vehicle, extra days and distance come from one branch, so they cannot disagree.
struct Route {
    distance: Distance,
    vehicle: Vehicle,
    extra_days: Days,
}

/// Before the distance rule starts, by lane: the lane's vehicle, no extra days. From then, by road distance between the two depots (NO_ROUTE if none).
fn route(terms: &Terms, leg: &Leg, by_lane: Vehicle) -> Result<Route, Rejection> {
    match terms.routing() {
        Routing::ByLane => Ok(Route { distance: Distance::ByLane, vehicle: by_lane, extra_days: Days(0) }),
        Routing::ByRoad(rule) => {
            let km = leg.km().ok_or(Rejection::NoRoute)?;
            Ok(Route { distance: Distance::ByRoad(km), vehicle: rule.vehicle(km), extra_days: rule.extra_days(km) })
        }
    }
}

// ---- The steps

/// A price past `u64::MAX` dong: no output line could print it. Fatal, but only for an order that fits its hub: a heavier one is TOO_HEAVY whatever its price.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MoneyOverflowError;

impl fmt::Display for MoneyOverflowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the price is past 18,446,744,073,709,551,615 dong")
    }
}

impl std::error::Error for MoneyOverflowError {}

/// First block, plus one `per_extra_block_fee` for every started extra block.
pub fn base_fee(service: &Service, blocks: &Blocks, g: ChargeableGrams) -> Result<Dong, MoneyOverflowError> {
    let Grams(g) = g.into();
    let over = g.saturating_sub(blocks.first.0);
    let extra_blocks = over / blocks.extra + u64::from(over % blocks.extra != 0); // started blocks; cannot overflow
    let (Dong(first), Dong(per_extra)) = (service.first_block_fee, service.per_extra_block_fee);
    let extra = per_extra.checked_mul(extra_blocks).ok_or(MoneyOverflowError)?;
    first.checked_add(extra).map(Dong).ok_or(MoneyOverflowError)
}

/// `per_step` percent of the base per full step above the reference, capped, rounded down. Past `u64::MAX` only when the cap is above 100%.
pub fn surcharge(
    Dong(base): Dong,
    Dong(price): Dong,
    rule: &FuelRule,
    s: &SurchargeRule,
) -> Result<Dong, MoneyOverflowError> {
    let steps = price.saturating_sub(rule.reference.0) / FUEL_STEP;
    let percent = steps.saturating_mul(u64::from(s.per_step)).min(u64::from(s.cap));
    let (hundreds, rest) = (base / 100, base % 100); // base × percent / 100, exactly, without a wider type
    let share = hundreds.checked_mul(percent).ok_or(MoneyOverflowError)?;
    share.checked_add(rest * percent / 100).map(Dong).ok_or(MoneyOverflowError) // rest < 100 and percent ≤ cap, a `u32`: cannot overflow
}

/// What an order costs. The fields are private and `new` checks the rounded total fits, so the total is derived, cannot disagree with its parts, and cannot overflow.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Price {
    base: Dong,
    surcharge: Dong,
}

impl Price {
    pub fn new(base: Dong, surcharge: Dong) -> Result<Self, MoneyOverflowError> {
        let (Dong(b), Dong(s)) = (base, surcharge);
        b.checked_add(s).and_then(|sum| sum.checked_add(TOTAL_STEP / 2)).ok_or(MoneyOverflowError)?;
        Ok(Price { base, surcharge })
    }

    pub fn base(&self) -> Dong {
        self.base
    }

    pub fn surcharge(&self) -> Dong {
        self.surcharge
    }

    /// Base plus surcharge, to the nearest 1,000 dong, half up. Fits: `new` checked it.
    pub fn total(&self) -> RoundedTotal {
        let (Dong(base), Dong(surcharge)) = (self.base, self.surcharge);
        RoundedTotal(Dong((base + surcharge + TOTAL_STEP / 2) / TOTAL_STEP * TOTAL_STEP))
    }
}

/// A rounded amount. The field is private and only `Price::total` makes one, so code that takes a `RoundedTotal` cannot be handed an unrounded value. It converts into `Dong`, never the other way.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RoundedTotal(Dong);

impl From<RoundedTotal> for Dong {
    fn from(t: RoundedTotal) -> Dong {
        t.0
    }
}

/// What the parcel weighs and costs, as far as `price` can tell before TOO_HEAVY. A price that overflows is kept as the error: it matters only if `quote` finds the parcel fits its hub.
#[derive(Debug)]
pub(crate) enum Load {
    Charged { chargeable: ChargeableGrams, price: Result<Price, MoneyOverflowError> },
    BeyondAnyHub,
}

/// Everything worked out from the order, before TOO_HEAVY. Opaque outside the core: only `price` builds one, and `dispatch::quote` turns it into a `Quote`. Not `Clone`: one shipment, one priced, one quote.
#[derive(Debug)]
pub struct Priced {
    pub(super) lane: Lane,
    pub(super) distance: Distance,
    pub(super) vehicle: Vehicle,
    pub(super) origin: Depot, // the hub follows it
    pub(super) day: Date,
    pub(super) load: Load,
    pub(super) transit: Days,    // the lane's
    pub(super) extra_days: Days, // for distance, added after `transit`
}

/// Stage `Shipment → Priced`: spec 2.2 and 2.5, one line per step. Pure. Rejects with NO_ROUTE.
pub fn price(terms: &Terms, fees: &Fees, s: Shipment) -> Result<Priced, Rejection> {
    let Shipment { leg, parcel } = s;
    let lane = leg.lane();
    let service = fees.lanes.get(lane);
    let Route { distance, vehicle, extra_days } = route(terms, &leg, service.vehicle)?;
    let load = match parcel.chargeable() {
        Chargeable::BeyondAnyHub => Load::BeyondAnyHub,
        Chargeable::Grams(g) => Load::Charged { chargeable: g, price: cost(terms, fees, service, vehicle, g) },
    };
    Ok(Priced {
        lane,
        distance,
        vehicle,
        origin: leg.origin(),
        day: terms.day(),
        load,
        transit: service.transit_days,
        extra_days,
    })
}

/// Base fee, then surcharge on it (spec 2.2 steps 3 and 4).
fn cost(
    terms: &Terms,
    fees: &Fees,
    service: &Service,
    vehicle: Vehicle,
    g: ChargeableGrams,
) -> Result<Price, MoneyOverflowError> {
    let base = base_fee(service, &fees.blocks, g)?;
    let fuel = fees.fuel.get(vehicle);
    let surcharge = surcharge(base, terms.fuel().price(fuel.fuel), fuel, &fees.surcharge)?;
    Price::new(base, surcharge)
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU64;

    use super::*;
    use crate::rules::Fuel;

    fn n(x: u64) -> NonZeroU64 {
        NonZeroU64::new(x).unwrap()
    }

    fn whole(x: u64) -> Whole {
        Whole::Exact(n(x).into())
    }

    fn grams(g: u64) -> Chargeable {
        Chargeable::Grams(ChargeableGrams(Grams(g)))
    }

    fn rate(first: u64, extra: u64) -> Service {
        let (first_block_fee, per_extra_block_fee) = (Dong(first), Dong(extra));
        Service { first_block_fee, per_extra_block_fee, vehicle: Vehicle::Motorbike, transit_days: Days(0) }
    }

    #[test]
    fn chargeable_is_the_larger_weight() {
        let measured = |weight, l, w, h| Parcel::Measured { weight, dims: Dims::new(l, w, h) };
        let m = |weight, l, w, h| measured(whole(weight), whole(l), whole(w), whole(h)).chargeable();
        assert_eq!(m(800, 30, 20, 20), grams(2400));
        assert_eq!(m(800, 1, 1, 6), grams(800));
        assert_eq!(m(1, 1, 1, 6), grams(2)); // 6 / 5 rounds up
        assert_eq!(Parcel::WeightOnly(whole(1500)).chargeable(), grams(1500));
        assert_eq!(Parcel::WeightOnly(whole(u64::MAX)).chargeable(), grams(u64::MAX)); // exact, not a sentinel
        assert_eq!(m(1, u64::MAX, u64::MAX, u64::MAX), Chargeable::BeyondAnyHub); // past `u128` cm³
        assert_eq!(m(1, u64::MAX, 6, 1), Chargeable::BeyondAnyHub); // fits `u128`, past `u64` grams
        assert_eq!(Parcel::WeightOnly(Whole::AboveU128).chargeable(), Chargeable::BeyondAnyHub);
    }

    #[test]
    fn base_fee_counts_started_blocks() {
        let blocks = Blocks::new(Grams(1000), n(500));
        let f = rate(30_000, 5_000);
        let fee = |f: &Service, g| base_fee(f, &blocks, ChargeableGrams(Grams(g)));
        assert_eq!(fee(&f, 800), Ok(Dong(30_000)));
        assert_eq!(fee(&f, 1000), Ok(Dong(30_000)));
        assert_eq!(fee(&f, 1001), Ok(Dong(35_000)));
        assert_eq!(fee(&f, 1500), Ok(Dong(35_000)));
        assert_eq!(fee(&rate(22_000, 4_000), 2200), Ok(Dong(34_000))); // spec 2.2: three started blocks
        assert_eq!(fee(&f, u64::MAX), Err(MoneyOverflowError)); // 3.7 × 10¹⁶ blocks of 5,000 dong
    }

    #[test]
    fn surcharge_counts_full_steps_rounds_down_and_caps() {
        let diesel = FuelRule { fuel: Fuel::Diesel, reference: Dong(18_000) };
        let s = SurchargeRule { per_step: 3, cap: 15 };
        assert_eq!(surcharge(Dong(35_000), Dong(19_707), &diesel, &s), Ok(Dong(1_050))); // order-0001
        assert_eq!(surcharge(Dong(35_000), Dong(17_000), &diesel, &s), Ok(Dong(0))); // below the reference
        assert_eq!(surcharge(Dong(35_000), Dong(18_999), &diesel, &s), Ok(Dong(0))); // no full step
        assert_eq!(surcharge(Dong(35_000), Dong(99_000), &diesel, &s), Ok(Dong(5_250))); // capped at 15%
        assert_eq!(surcharge(Dong(33_333), Dong(19_000), &diesel, &s), Ok(Dong(999))); // 999.99 rounds down
        assert_eq!(surcharge(Dong(u64::MAX), Dong(99_000), &diesel, &s), Ok(Dong(u64::MAX / 100 * 15 + 15 * 15 / 100))); // exact at the top
        let doubling = SurchargeRule { per_step: 100, cap: 200 };
        assert_eq!(surcharge(Dong(u64::MAX), Dong(99_000), &diesel, &doubling), Err(MoneyOverflowError));
    }

    #[test]
    fn total_rounds_half_up_to_1000() {
        let total = |base, surcharge| Dong::from(Price::new(Dong(base), Dong(surcharge)).unwrap().total());
        assert_eq!(total(35_000, 1_050), Dong(36_000));
        assert_eq!(total(15_000, 450), Dong(15_000));
        assert_eq!(total(15_000, 500), Dong(16_000));
        assert_eq!(total(15_000, 499), Dong(15_000));
        assert_eq!(Price::new(Dong(u64::MAX - 499), Dong(0)), Err(MoneyOverflowError)); // rounding up would pass `u64::MAX`
    }
}
