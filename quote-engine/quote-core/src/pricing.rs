/*! Spec 2.2: the input checks, lane, chargeable weight, base fee, surcharge and total, each its own step.

The edge parses a line into a `Request` and judges nothing. `Shipment::new` raises the input reasons in the spec's order (2.2 step 5, 2.3 step 5), each from the type that owns it: the side of the merger from `Addressing`, a name from `Geo`, the parcel from `Parcel::new`. Each name is looked up when its check comes, so a pre-merger order never reads the mapping. Only the first failing check is printed, so the order is part of the answer.
*/

use std::fmt;
use std::num::NonZeroU64;

use quote_utils::name::NormalizedName;

use super::calendar::OrderDate;
use super::geo::{Address, Addressing, Depot, Geo, Province, UnknownNewAddress, UnknownProvince, UnknownWard, Ward};
use super::leg::{Lane, Leg};
use super::rules::{Blocks, Fees, FuelBoard, FuelRule, Routing, Service, SurchargeRule};
use super::{Days, Dong, Grams, Km, Rejection, Vehicle};

// Every value is exact, or the step says why it is not. The few saturating steps are exact too: each bound is the spec's own answer (nothing over the first block, no step below the reference, the cap). A volume weight past `u64::MAX` grams is `WeightOverflowError`, and a price past `u64::MAX` dong is `MoneyOverflowError`: both fatal, and both raised where they arise.

/// cm³ per gram of volume weight (spec 2.2 step 2).
const VOLUMETRIC_DIVISOR: u128 = 5;
/// Spec 2.2 step 3: a step is each full 1,000 VND above the reference price.
const FUEL_STEP: u64 = 1_000;
/// Spec 2.2 step 4: the total is rounded to the nearest 1,000 VND, half up.
const TOTAL_STEP: u64 = 1_000;

// ---- The parcel: a positive weight, and all three dimensions or none

/// Grams in the input, positive.
#[derive(Clone, Copy, Debug)]
pub enum Parcel {
    WeightOnly(NonZeroU64),
    Measured { weight: NonZeroU64, dims: Dims },
}

/// Length, width and height in cm, all positive.
#[derive(Clone, Copy, Debug)]
pub struct Dims([NonZeroU64; 3]);

/// A number of the input (spec 2.7), as parsed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    /// Missing or `null`.
    Absent,
    /// Given, but not a positive whole number: `0`, `-5`, `1.5`, `"1500"`, `true`.
    Invalid,
    Positive(NonZeroU64),
}

/// The weight the spec charges: at least 1 g, since the weight is positive. The field is private and only `Parcel::chargeable` makes one, so code that takes a `ChargeableGrams` cannot be handed a raw weight. It converts into `Grams`, never the other way.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct ChargeableGrams(NonZeroU64);

impl ChargeableGrams {
    /// The grams, positive: what `TakeCapacity::take` searches a day's room for.
    pub(crate) fn positive(self) -> NonZeroU64 {
        let ChargeableGrams(g) = self;
        g
    }
}

impl From<ChargeableGrams> for Grams {
    fn from(g: ChargeableGrams) -> Grams {
        let ChargeableGrams(grams) = g;
        Grams(grams.get())
    }
}

/// A volume weight past `u64::MAX` grams. Not a rejection: no real parcel gets there, so the run stops.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WeightOverflowError;

impl fmt::Display for WeightOverflowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the volume weight is past 18,446,744,073,709,551,615 g")
    }
}

impl std::error::Error for WeightOverflowError {}

impl Parcel {
    /// BAD_WEIGHT, then BAD_DIMENSIONS: a positive weight, and all three dimensions or none.
    pub fn new(weight: Field, dims: [Field; 3]) -> Result<Self, Rejection> {
        let Field::Positive(weight) = weight else {
            return Err(Rejection::BadWeight);
        };
        match dims {
            [Field::Absent, Field::Absent, Field::Absent] => Ok(Parcel::WeightOnly(weight)),
            [Field::Positive(l), Field::Positive(w), Field::Positive(h)] => {
                Ok(Parcel::Measured { weight, dims: Dims::new(l, w, h) })
            }
            _ => Err(Rejection::BadDimensions),
        }
    }

    /// The larger of actual and volume weight (l × w × h / 5, rounded up).
    pub fn chargeable(&self) -> Result<ChargeableGrams, WeightOverflowError> {
        let grams = match *self {
            Parcel::WeightOnly(weight) => weight,
            Parcel::Measured { weight, dims } => {
                NonZeroU64::new(dims.volume_weight()?).map_or(weight, |v| weight.max(v))
            } // three positive sides: never 0
        };
        Ok(ChargeableGrams(grams))
    }
}

impl Dims {
    pub fn new(l: NonZeroU64, w: NonZeroU64, h: NonZeroU64) -> Self {
        Dims([l, w, h])
    }

    /// Grams, rounded up. Three `u64` sides multiply past `u128`, so both the volume and the grams are checked.
    fn volume_weight(self) -> Result<u64, WeightOverflowError> {
        let Dims(sides) = self;
        let [l, w, h] = sides.map(|x| u128::from(x.get()));
        let cm3 = l.checked_mul(w).and_then(|lw| lw.checked_mul(h)).ok_or(WeightOverflowError)?;
        u64::try_from(cm3.div_ceil(VOLUMETRIC_DIVISOR)).map_err(|_| WeightOverflowError)
    }
}

// ---- Shipments

/// One input line, parsed and its names normalised by the edge. Plain data: nothing trusts it until `Shipment::new` accepts it.
#[derive(Clone, Debug)]
pub struct Request {
    pub day: OrderDate,
    pub from: Address,
    pub to: Address,
    pub weight: Field,
    pub dims: [Field; 3], // length, width, height
}

/// What is sent, when and how far: the order date, the leg and the weight it is charged by. Only `Shipment::new` makes one, so a shipment passed every input check for its date. Not `Clone`: `price` consumes it.
pub struct Shipment {
    day: OrderDate,
    leg: Leg,
    chargeable: ChargeableGrams,
}

/// Why `Shipment::new` made no shipment: a rejection (an output line; the run goes on) or a volume weight past `u64` grams (the run stops). Match it with no wildcard, so neither is taken for the other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotShippable {
    Rejected(Rejection),
    WeightOverflow(WeightOverflowError),
}

impl From<Rejection> for NotShippable {
    fn from(r: Rejection) -> NotShippable {
        NotShippable::Rejected(r)
    }
}

impl From<UnknownWard> for Rejection {
    fn from(_unknown: UnknownWard) -> Rejection {
        Rejection::UnknownWard
    }
}

impl From<UnknownNewAddress> for Rejection {
    fn from(_unknown: UnknownNewAddress) -> Rejection {
        Rejection::UnknownNewAddress
    }
}

/// UNKNOWN_PROVINCE.
impl From<UnknownProvince> for NotShippable {
    fn from(_unknown: UnknownProvince) -> NotShippable {
        NotShippable::Rejected(Rejection::UnknownProvince)
    }
}

/// The two ends, once the side of the merger is known: the legacy leg is complete here; current ends are looked up last.
enum Pending {
    Legacy(Leg),
    Current,
}

impl Shipment {
    /** In spec order: UNKNOWN_PROVINCE; MISSING_DISTRICT (legacy only); BAD_WEIGHT; BAD_DIMENSIONS; UNKNOWN_WARD or UNKNOWN_NEW_ADDRESS (current only, `from` first). Each check looks at both ends before the next starts. NO_PRICE_BOARD comes before all of them, from `rules::fuel_board`.

    `addressing` is the side of the merger on `request.day`, so a missing district matters before the merger and an unknown ward from it on.
    */
    pub fn new(addressing: Addressing, geo: &Geo, request: Request) -> Result<Self, NotShippable> {
        let Request { day, from, to, weight, dims } = request;
        let (from, to) = ((geo.provinces.query(&from.province)?, from), (geo.provinces.query(&to.province)?, to));
        let pending = match addressing {
            Addressing::Legacy => Pending::Legacy(Leg::legacy(geo, legacy(geo, &from)?, legacy(geo, &to)?)),
            Addressing::Current => Pending::Current,
        };
        let chargeable = Parcel::new(weight, dims)?.chargeable().map_err(NotShippable::WeightOverflow)?;
        let leg = match pending {
            Pending::Legacy(leg) => leg,
            Pending::Current => Leg::current(geo, current(geo, from)?, current(geo, to)?),
        };
        Ok(Shipment { day, leg, chargeable })
    }
}

/// Before the merger: the depot and district; the ward is not read. MISSING_DISTRICT for a new-format address, known or not.
fn legacy<'a>(geo: &Geo, end: &'a (Province, Address)) -> Result<(Depot, &'a NormalizedName), Rejection> {
    let (province, address) = end;
    let district = address.district.as_ref().ok_or(Rejection::MissingDistrict)?;
    Ok((geo.depots.get(*province), district))
}

/// From the merger on: the depot and the new ward. With a district, the province is the depot and the mapping converts the old ward (UNKNOWN_WARD); without, the province's new ward leads to the depot it came from (UNKNOWN_NEW_ADDRESS). The last check, so it takes the end: its names become the lookup keys.
fn current(geo: &Geo, end: (Province, Address)) -> Result<(Depot, Ward), Rejection> {
    let (province, Address { district, ward, .. }) = end;
    match district {
        Some(district) => {
            let depot = geo.depots.get(province);
            Ok((depot, geo.wards.convert(depot, district, ward)?))
        }
        None => Ok(geo.wards.query(province, ward)?),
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
fn route(routing: Routing, leg: &Leg, by_lane: Vehicle) -> Result<Route, Rejection> {
    match routing {
        Routing::ByLane => Ok(Route { distance: Distance::ByLane, vehicle: by_lane, extra_days: Days(0) }),
        Routing::ByRoad(rule) => {
            let km = leg.km().ok_or(Rejection::NoRoute)?;
            Ok(Route { distance: Distance::ByRoad(km), vehicle: rule.vehicle(km), extra_days: rule.extra_days(km) })
        }
    }
}

// ---- The steps

/// A price past `u64::MAX` dong: no output line could print it. Not a rejection: only broken fees get there, so the run stops, whatever the parcel weighs.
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
    let Grams(first) = blocks.first;
    let over = g.saturating_sub(first);
    let extra_blocks = over / blocks.extra + u64::from(over % blocks.extra != 0); // started blocks; cannot overflow
    let (Dong(first), Dong(per_extra)) = (service.first_block_fee, service.per_extra_block_fee);
    let extra = per_extra.checked_mul(extra_blocks).ok_or(MoneyOverflowError)?;
    first.checked_add(extra).map(Dong).ok_or(MoneyOverflowError)
}

/// `per_step` percent of the base per full step above the reference, capped, rounded down. Past `u64::MAX` only when the cap is above 100%.
pub fn surcharge(base: Dong, price: Dong, rule: &FuelRule, s: &SurchargeRule) -> Result<Dong, MoneyOverflowError> {
    let (Dong(base), Dong(price)) = (base, price);
    let Dong(reference) = rule.reference;
    let steps = price.saturating_sub(reference) / FUEL_STEP;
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
        let RoundedTotal(total) = t;
        total
    }
}

/// Everything worked out from the order, before TOO_HEAVY. Opaque outside the core: only `price` builds one, and `dispatch::fit` turns it into a `Fitted`. Not `Clone`: one shipment, one priced, one fitted.
#[derive(Debug)]
pub struct Priced {
    pub(super) lane: Lane,
    pub(super) distance: Distance,
    pub(super) vehicle: Vehicle,
    pub(super) origin: Depot, // its province or region gives the room
    pub(super) day: OrderDate,
    pub(super) chargeable: ChargeableGrams,
    pub(super) price: Price,
    pub(super) transit: Days,    // the lane's
    pub(super) extra_days: Days, // for distance, added after `transit`
}

/// Why `price` made no `Priced`: NO_ROUTE (an output line), or a price past `u64::MAX` (the run stops).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotPriced {
    Rejected(Rejection),
    MoneyOverflow(MoneyOverflowError),
}

/// Stage `Shipment → Priced`: spec 2.2 and 2.5, one line per step. Pure. `fuel` and `routing` are those in force on the shipment's date. Rejects with NO_ROUTE; a price past `u64::MAX` stops the run.
pub fn price(fees: &Fees, fuel: FuelBoard, routing: Routing, s: Shipment) -> Result<Priced, NotPriced> {
    let Shipment { day, leg, chargeable } = s;
    let lane = leg.lane();
    let service = fees.lanes.get(lane);
    let Route { distance, vehicle, extra_days } = route(routing, &leg, service.vehicle).map_err(NotPriced::Rejected)?;
    let price = cost(fees, fuel, service, vehicle, chargeable).map_err(NotPriced::MoneyOverflow)?;
    Ok(Priced {
        lane,
        distance,
        vehicle,
        origin: leg.origin(),
        day,
        chargeable,
        price,
        transit: service.transit_days,
        extra_days,
    })
}

/// Base fee, then surcharge on it (spec 2.2 steps 3 and 4).
fn cost(
    fees: &Fees,
    board: FuelBoard,
    service: &Service,
    vehicle: Vehicle,
    g: ChargeableGrams,
) -> Result<Price, MoneyOverflowError> {
    let base = base_fee(service, &fees.blocks, g)?;
    let rule = fees.fuel.get(vehicle);
    let surcharge = surcharge(base, board.price(rule.fuel), rule, &fees.surcharge)?;
    Price::new(base, surcharge)
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;
    use crate::geo::build::tests::rows;
    use crate::rules::{Fuel, FuelRules, Lanes};

    fn n(x: u64) -> NonZeroU64 {
        NonZeroU64::new(x).unwrap()
    }

    fn grams(g: u64) -> Result<ChargeableGrams, WeightOverflowError> {
        Ok(ChargeableGrams(n(g)))
    }

    fn rate(first: u64, extra: u64) -> Service {
        let (first_block_fee, per_extra_block_fee) = (Dong(first), Dong(extra));
        Service { first_block_fee, per_extra_block_fee, vehicle: Vehicle::Motorbike, transit_days: Days(0) }
    }

    #[test]
    fn chargeable_is_the_larger_weight() {
        let m =
            |weight, l, w, h| Parcel::Measured { weight: n(weight), dims: Dims::new(n(l), n(w), n(h)) }.chargeable();
        assert_eq!(m(800, 30, 20, 20), grams(2400));
        assert_eq!(m(800, 1, 1, 6), grams(800));
        assert_eq!(m(1, 1, 1, 6), grams(2)); // 6 / 5 rounds up
        assert_eq!(Parcel::WeightOnly(n(1500)).chargeable(), grams(1500));
        assert_eq!(Parcel::WeightOnly(n(u64::MAX)).chargeable(), grams(u64::MAX));
        assert_eq!(m(1, u64::MAX, u64::MAX, u64::MAX), Err(WeightOverflowError)); // past `u128` cm³
        assert_eq!(m(1, u64::MAX, 6, 1), Err(WeightOverflowError)); // fits `u128`, past `u64` grams
    }

    #[test]
    fn base_fee_counts_started_blocks() {
        let blocks = Blocks::new(Grams(1000), n(500));
        let f = rate(30_000, 5_000);
        let fee = |f: &Service, g| base_fee(f, &blocks, ChargeableGrams(n(g)));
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
    fn an_overflowing_price_stops_the_run_at_price() {
        let lanes = Lanes {
            local: rate(u64::MAX, 0),
            same_province: rate(0, 0),
            same_region: rate(0, 0),
            cross_region: rate(0, 0),
        };
        let petrol = || FuelRule { fuel: Fuel::Petrol, reference: Dong(0) };
        let fuel = FuelRules { motorbike: petrol(), truck: petrol() };
        let surcharge = SurchargeRule { per_step: 0, cap: 0 };
        let fees = Fees { blocks: Blocks::new(Grams(1000), n(500)), lanes, fuel, surcharge };
        let board = FuelBoard { petrol: Dong(0), diesel: Dong(0) };
        let geo = Geo::build(&rows(&["hồ chí minh"], "nam"), &[], &[]).unwrap();
        let district = crate::normalized("Quận 1");
        let here = (geo.depots.get(geo.provinces.query(&crate::normalized("hồ chí minh")).unwrap()), &district);
        let day = OrderDate(date!(2025 - 06 - 30));
        let shipment = Shipment { day, leg: Leg::legacy(&geo, here, here), chargeable: ChargeableGrams(n(1)) }; // LOCAL
        assert_eq!(
            price(&fees, board, Routing::ByLane, shipment).err(),
            Some(NotPriced::MoneyOverflow(MoneyOverflowError))
        ); // rounding up passes `u64::MAX`, however light the parcel
    }

    #[test]
    fn a_weight_and_all_three_dimensions_or_none() {
        let p = |x| Field::Positive(n(x));
        assert!(matches!(Parcel::new(p(1), [Field::Absent; 3]), Ok(Parcel::WeightOnly(_))));
        assert!(matches!(Parcel::new(p(1), [p(1), p(2), p(3)]), Ok(Parcel::Measured { .. })));
        assert_eq!(Parcel::new(p(1), [p(1), Field::Absent, Field::Absent]).err(), Some(Rejection::BadDimensions));
        assert_eq!(Parcel::new(p(1), [p(1), p(2), Field::Invalid]).err(), Some(Rejection::BadDimensions));
        assert_eq!(Parcel::new(Field::Invalid, [p(1), Field::Absent, Field::Absent]).err(), Some(Rejection::BadWeight)); // the weight first
        assert_eq!(Parcel::new(Field::Absent, [Field::Absent; 3]).err(), Some(Rejection::BadWeight));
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
