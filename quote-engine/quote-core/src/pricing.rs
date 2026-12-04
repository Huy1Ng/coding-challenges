/*! Spec 2.2, in two stages: `check` (`Order → Checked`: the input checks, the lane, the chargeable weight) and `price` (`Fitted → Priced`: base fee, surcharge and total), each step its own function. Between the two, `route` and `fit` raise NO_ROUTE and TOO_HEAVY, so `price` meets only parcels that fit a hub.

The edge parses a line into an `Order` and judges nothing. `check` raises the input reasons in the spec's order (2.2 step 5, 2.3 step 5), each from the type that owns it: the order date from `FuelSchedule`, the side of the merger from `AddressScheme`, a name from `Geo`, the parcel from `Parcel::new`. Each name is looked up when its check comes, so a pre-merger order never reads the mapping. Only the first failing check is printed, so the order is part of the answer.
*/

use std::fmt;
use std::num::NonZeroU64;

use time::Date;

use super::fees::{Fees, LaneFees};
use super::fit::Fitted;
use super::fuel::EffectiveOrderDate;
use super::fuel::{FuelSchedule, NoPriceBoardError};
use super::geo::{Address, Depot, Geo};
use super::merger::{AddressScheme, MergerDate};
use super::{Days, Dong, Grams, InputRejection, Km, Lane, Vehicle};

// Every value is exact, or the step says why it is not. The few saturating steps are exact too: each bound is the spec's own answer (nothing over the first block, no step below the reference, the cap). A volume weight past `u64::MAX` grams is `WeightOverflowError`, and a price past `u64::MAX` dong is `MoneyOverflowError`: both fatal, and both raised where they arise.

/// cm³ per gram of volume weight (spec 2.2 step 2).
const VOLUMETRIC_DIVISOR: u128 = 5;
/// Spec 2.2 step 3: a step is each full 1,000 VND above the reference price.
const FUEL_STEP: u64 = 1_000;
/// Spec 2.2 step 4: the total is rounded to the nearest 1,000 VND, half up.
const TOTAL_STEP: u64 = 1_000;

// ---- The parcel: a positive weight, and all three dimensions or none

/// Grams in the input, positive.
#[derive(Debug)]
pub enum Parcel {
    WeightOnly(NonZeroU64),
    Measured { weight: NonZeroU64, dims: Dims },
}

/// Length, width and height in cm, all positive.
#[derive(Debug)]
pub struct Dims([NonZeroU64; 3]);

/// A number of the input (spec 2.7), as parsed.
#[derive(PartialEq, Eq, Debug)]
pub enum Field {
    /// Missing or `null`.
    Absent,
    /// Given, but not a positive whole number: `0`, `-5`, `1.5`, `"1500"`, `true`.
    Invalid,
    Positive(NonZeroU64),
}

/// The weight the spec charges: at least 1 g, since the weight is positive. The field is private and only `Parcel::chargeable` makes one, so code that takes a `ChargeableGrams` cannot be handed a raw weight. It converts into `Grams`, never the other way.
#[derive(PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct ChargeableGrams(NonZeroU64);

impl ChargeableGrams {
    /// The grams, positive: what a hub searches a day's room for.
    pub(crate) fn positive(&self) -> NonZeroU64 {
        let ChargeableGrams(g) = self;
        *g
    }
}

impl From<&ChargeableGrams> for Grams {
    fn from(g: &ChargeableGrams) -> Grams {
        Grams(g.positive().get())
    }
}

impl From<ChargeableGrams> for Grams {
    fn from(g: ChargeableGrams) -> Grams {
        let ChargeableGrams(grams) = g;
        Grams(grams.get())
    }
}

/// A volume weight past `u64::MAX` grams. Not a rejection: no real parcel gets there, so the run stops.
#[derive(PartialEq, Eq, Debug)]
pub struct WeightOverflowError;

impl fmt::Display for WeightOverflowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the volume weight is past 18,446,744,073,709,551,615 g")
    }
}

impl std::error::Error for WeightOverflowError {}

impl Parcel {
    /// BAD_WEIGHT, then BAD_DIMENSIONS: a positive weight, and all three dimensions or none.
    pub fn new(weight: Field, dims: [Field; 3]) -> Result<Self, InputRejection> {
        let Field::Positive(weight) = weight else {
            return Err(InputRejection::BadWeight);
        };
        match dims {
            [Field::Absent, Field::Absent, Field::Absent] => Ok(Parcel::WeightOnly(weight)),
            [Field::Positive(l), Field::Positive(w), Field::Positive(h)] => {
                Ok(Parcel::Measured { weight, dims: Dims::new(l, w, h) })
            }
            _ => Err(InputRejection::BadDimensions),
        }
    }

    /// The larger of actual and volume weight (l × w × h / 5, rounded up).
    pub fn chargeable(&self) -> Result<ChargeableGrams, WeightOverflowError> {
        let grams = match self {
            Parcel::WeightOnly(weight) => *weight,
            Parcel::Measured { weight, dims } => {
                NonZeroU64::new(dims.volume_weight()?).map_or(*weight, |v| (*weight).max(v))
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
    fn volume_weight(&self) -> Result<u64, WeightOverflowError> {
        let Dims(sides) = self;
        let [l, w, h] = sides.map(|x| u128::from(x.get()));
        let cm3 = l.checked_mul(w).and_then(|lw| lw.checked_mul(h)).ok_or(WeightOverflowError)?;
        u64::try_from(cm3.div_ceil(VOLUMETRIC_DIVISOR)).map_err(|_| WeightOverflowError)
    }
}

// ---- Checking an order

/// One input line, parsed and its names normalised by the edge, without its `order_id`. Plain data: nothing trusts it until `check` does.
#[derive(Debug)]
pub struct Order {
    pub created_at: Date,
    pub from: Address,
    pub to: Address,
    pub weight: Field,
    pub dims: [Field; 3], // length, width, height
}

/// An order that passed every input check for its date: the order date, the lane, the depots of its two addresses (the road distance runs between them; the origin's gives the hub), and the weight it is charged by. Only `check` makes one. Not `Clone`: `route` consumes it.
pub struct Checked {
    pub(super) day: EffectiveOrderDate,
    pub(super) lane: Lane,
    pub(super) origin: Depot,
    pub(super) destination: Depot,
    pub(super) chargeable: ChargeableGrams,
}

/// Why `check` made no `Checked`: a rejection (an output line; the run goes on) or a volume weight past `u64` grams (the run stops). Match it with no wildcard, so neither is taken for the other.
#[derive(PartialEq, Eq, Debug)]
pub enum CheckError {
    Rejected(InputRejection),
    WeightOverflow(WeightOverflowError),
}

impl From<InputRejection> for CheckError {
    fn from(r: InputRejection) -> CheckError {
        CheckError::Rejected(r)
    }
}

/// NO_PRICE_BOARD.
impl From<NoPriceBoardError> for CheckError {
    fn from(_before: NoPriceBoardError) -> CheckError {
        CheckError::Rejected(InputRejection::NoPriceBoard)
    }
}

/** Stage `Order → Checked`: the input checks, in spec order (2.2 step 5): NO_PRICE_BOARD; UNKNOWN_PROVINCE; MISSING_DISTRICT (before the merger only); BAD_WEIGHT; BAD_DIMENSIONS; UNKNOWN_WARD or UNKNOWN_NEW_ADDRESS (from the merger on, `from` first). Each check looks at both ends before the next starts.

The order date is checked first (`FuelSchedule::check`), and the address scheme is the one in force on it, read here, so a missing district matters before the merger and an unknown ward from it on. Each scheme's arm runs its checks in its own spec order: the parcel comes after the district before the merger, and before the ward from it on.
*/
pub fn check(fuel: &FuelSchedule, merger: &MergerDate, geo: &Geo, order: Order) -> Result<Checked, CheckError> {
    let Order { created_at, from, to, weight, dims } = order;
    let day = fuel.check(created_at)?; // NO_PRICE_BOARD
    let from_depot = geo.provinces.query_depot(from.province()).ok_or(InputRejection::UnknownProvince)?;
    let to_depot = geo.provinces.query_depot(to.province()).ok_or(InputRejection::UnknownProvince)?;
    // BAD_WEIGHT, BAD_DIMENSIONS: worked out here, raised where each scheme checks them. Pure, so only the place of its `?` is part of the order.
    let chargeable = Parcel::new(weight, dims)
        .map_err(CheckError::Rejected)
        .and_then(|parcel| parcel.chargeable().map_err(CheckError::WeightOverflow));
    // What differs by scheme: how each address resolves, which of its depot's provinces it is in, and what LOCAL compares.
    let (from_depot, to_depot, from_province, to_province, same_locality, chargeable) = match merger.scheme(&day) {
        AddressScheme::Old => match (&from, &to) {
            // Before the merger: both old-format; LOCAL compares districts, by name. The ward is not read.
            (Address::Old { district: from_district, .. }, Address::Old { district: to_district, .. }) => {
                (from_depot, to_depot, from_depot.old, to_depot.old, from_district == to_district, chargeable?) // after the district
            }
            _ => return Err(InputRejection::MissingDistrict.into()), // either one new-format
        },
        AddressScheme::New => {
            // From the merger: each address to its new ward, `from` first. An old-format one keeps its province's depot and converts its ward by the mapping (UNKNOWN_WARD); a new-format one names a new province, and its new ward leads to the depot it came from (UNKNOWN_NEW_ADDRESS). A missing ward is unknown either way. LOCAL compares wards.
            let chargeable = chargeable?; // before the ward
            let (unknown_ward, unknown_new) = (InputRejection::UnknownWard, InputRejection::UnknownNewAddress);
            let (from_depot, from_ward, to_depot, to_ward) = match from {
                Address::Old { district, ward, .. } => {
                    let from_ward =
                        geo.wards.convert(from_depot, district, ward.ok_or(unknown_ward)?).ok_or(unknown_ward)?;
                    match to {
                        Address::Old { district, ward, .. } => {
                            let to_ward =
                                geo.wards.convert(to_depot, district, ward.ok_or(unknown_ward)?).ok_or(unknown_ward)?;
                            (from_depot, from_ward, to_depot, to_ward)
                        }
                        Address::New { ward, .. } => {
                            let (to_depot, to_ward) =
                                geo.wards.query(to_depot, ward.ok_or(unknown_new)?).ok_or(unknown_new)?;
                            (from_depot, from_ward, to_depot, to_ward)
                        }
                    }
                }
                Address::New { ward, .. } => {
                    let (from_depot, from_ward) =
                        geo.wards.query(from_depot, ward.ok_or(unknown_new)?).ok_or(unknown_new)?;
                    match to {
                        Address::Old { district, ward, .. } => {
                            let to_ward =
                                geo.wards.convert(to_depot, district, ward.ok_or(unknown_ward)?).ok_or(unknown_ward)?;
                            (from_depot, from_ward, to_depot, to_ward)
                        }
                        Address::New { ward, .. } => {
                            let (to_depot, to_ward) =
                                geo.wards.query(to_depot, ward.ok_or(unknown_new)?).ok_or(unknown_new)?;
                            (from_depot, from_ward, to_depot, to_ward)
                        }
                    }
                }
            };
            (from_depot, to_depot, from_depot.new, to_depot.new, from_ward == to_ward, chargeable)
        }
    };

    // The lane (spec 2.2 step 1), the same tree in both schemes, on the provinces each arm gave.
    let same_province = from_province == to_province;
    let same_region = from_province.region() == to_province.region();
    let lane = match (same_province, same_locality, same_region) {
        (true, true, _) => Lane::Local,
        (true, false, _) => Lane::SameProvince,
        (false, _, true) => Lane::SameRegion,
        (false, _, false) => Lane::CrossRegion,
    };
    Ok(Checked { day, lane, origin: from_depot, destination: to_depot, chargeable })
}

// ---- The steps

/// A price past `u64::MAX` dong: no output line could print it. Not a rejection, and no order's fault: `fit` lets no parcel heavier than a hub's daily capacity reach `price`, so only fees.json and capacity.json together can get here, and the run stops. Each step checks its own arithmetic, so the check follows any change to the formula.
#[derive(PartialEq, Eq, Debug)]
pub struct MoneyOverflowError;

impl fmt::Display for MoneyOverflowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("fees.json prices this parcel past 18,446,744,073,709,551,615 dong")
    }
}

impl std::error::Error for MoneyOverflowError {}

/// `first_block` for the first `first_block_g`, plus one `per_extra_block` for every started `extra_block_g`.
pub fn base_fee(fees: &Fees, lane: &LaneFees, g: &ChargeableGrams) -> Result<Dong, MoneyOverflowError> {
    let g = g.positive().get();
    let Grams(first_block_g) = fees.first_block_g;
    let extra_block_g = fees.extra_block_g;
    let over = g.saturating_sub(first_block_g); // nothing over the first block: none started
    let extra_blocks = over / extra_block_g + u64::from(over % extra_block_g != 0); // started blocks; cannot overflow
    let (Dong(first), Dong(per_extra)) = (lane.first_block, lane.per_extra_block);
    let extra = per_extra.checked_mul(extra_blocks).ok_or(MoneyOverflowError)?;
    first.checked_add(extra).map(Dong).ok_or(MoneyOverflowError)
}

/// `surcharge_percent_per_step` of the base per full 1,000 VND that `price` is above `reference`, up to `cap_percent`, rounded down. Past `u64::MAX` only when the cap is above 100%.
pub fn surcharge(fees: &Fees, base: Dong, price: Dong, reference: Dong) -> Result<Dong, MoneyOverflowError> {
    let (Dong(base), Dong(price), Dong(reference)) = (base, price, reference);
    let steps = price.saturating_sub(reference) / FUEL_STEP; // below the reference: no step
    let percent = steps.saturating_mul(u64::from(fees.surcharge_percent_per_step)).min(u64::from(fees.cap_percent)); // the cap is the answer past it
    let (hundreds, rest) = (base / 100, base % 100); // base × percent / 100, exactly, without a wider type
    let share = hundreds.checked_mul(percent).ok_or(MoneyOverflowError)?;
    share.checked_add(rest * percent / 100).map(Dong).ok_or(MoneyOverflowError) // rest < 100 and percent ≤ cap, a `u32`: cannot overflow
}

/// What an order costs. The fields are private and `new` checks the rounded total fits, so the total is derived, cannot disagree with its parts, and cannot overflow.
#[derive(PartialEq, Eq, Debug)]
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
#[derive(PartialEq, Eq, Debug)]
pub struct RoundedTotal(Dong);

impl From<RoundedTotal> for Dong {
    fn from(t: RoundedTotal) -> Dong {
        let RoundedTotal(total) = t;
        total
    }
}

/// A fitted order with its price and its days to add. Opaque outside the core: only `price` builds one, and `dispatch::dispatch` consumes it. Not `Clone`: one checked, one priced, one quote.
#[derive(Debug)]
pub struct Priced {
    pub(super) day: EffectiveOrderDate,
    pub(super) lane: Lane,
    pub(super) chargeable: ChargeableGrams,
    pub(super) distance: Option<Km>,
    pub(super) price: Price,
    pub(super) transit: Days,    // the lane's
    pub(super) extra_days: Days, // for distance, added after `transit`
    pub(super) vehicle: Vehicle,
    pub(super) origin: Depot, // its province or region gives the hub
}

/// Stage `Fitted → Priced`: spec 2.2 steps 2 to 4, one line per step. Pure. Raises no reason: every reason comes before it. A price past `u64::MAX` dong stops the run. Reads the fuel prices in force on the order's own day.
pub fn price(fees: &Fees, fuel: &FuelSchedule, fitted: Fitted) -> Result<Priced, MoneyOverflowError> {
    let Fitted { day, lane, chargeable, distance, vehicle, extra_days, origin } = fitted;
    let lane_fees = fees.lanes.get(lane);
    let base = base_fee(fees, lane_fees, &chargeable)?; // step 2
    let surcharge = surcharge(fees, base, fuel.on(&day).of(vehicle), fees.reference_price.of(vehicle))?; // step 3
    let price = Price::new(base, surcharge)?; // step 4
    Ok(Priced { day, lane, chargeable, distance, price, transit: lane_fees.transit_days, extra_days, vehicle, origin })
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::Vehicle;
    use crate::fees::Lanes;
    use crate::fuel::FuelPrices;

    fn n(x: u64) -> NonZeroU64 {
        NonZeroU64::new(x).unwrap()
    }

    fn grams(g: u64) -> Result<ChargeableGrams, WeightOverflowError> {
        Ok(ChargeableGrams(n(g)))
    }

    fn lane_fees(first_block: u64, per_extra_block: u64) -> LaneFees {
        let (first_block, per_extra_block) = (Dong(first_block), Dong(per_extra_block));
        LaneFees { first_block, per_extra_block, vehicle: Vehicle::Motorbike, transit_days: Days(0) }
    }

    /// The real fees.json.
    fn fees() -> Fees {
        Fees {
            first_block_g: Grams(1000),
            extra_block_g: n(500),
            lanes: Lanes {
                local: lane_fees(15_000, 3_000),
                same_province: lane_fees(22_000, 4_000),
                same_region: lane_fees(30_000, 5_000),
                cross_region: lane_fees(38_000, 6_000),
            },
            reference_price: FuelPrices { petrol: Dong(20_000), diesel: Dong(18_000) },
            surcharge_percent_per_step: 3,
            cap_percent: 15,
        }
    }

    #[test]
    fn chargeable_is_the_larger_weight() {
        for (case, weight, [l, w, h], chargeable) in [
            ("the volume weight is larger", 800, [30, 20, 20], grams(2400)),
            ("the actual weight is larger", 800, [1, 1, 6], grams(800)),
            ("6 cm³ / 5 rounds up to 2 g", 1, [1, 1, 6], grams(2)),
            ("cm³ past u128", 1, [u64::MAX, u64::MAX, u64::MAX], Err(WeightOverflowError)),
            ("cm³ fit u128, grams past u64", 1, [u64::MAX, 6, 1], Err(WeightOverflowError)),
        ] {
            let parcel = Parcel::Measured { weight: n(weight), dims: Dims::new(n(l), n(w), n(h)) };
            assert_eq!(parcel.chargeable(), chargeable, "{case}");
        }
        assert_eq!(Parcel::WeightOnly(n(1500)).chargeable(), grams(1500));
        assert_eq!(Parcel::WeightOnly(n(u64::MAX)).chargeable(), grams(u64::MAX));
    }

    #[test]
    fn base_fee_counts_started_blocks() {
        let fees = fees();
        let f = lane_fees(30_000, 5_000);
        for (case, g, base) in [
            ("under the first block", 800, Ok(Dong(30_000))),
            ("exactly the first block", 1000, Ok(Dong(30_000))),
            ("1 g over starts a block", 1001, Ok(Dong(35_000))),
            ("exactly one extra block", 1500, Ok(Dong(35_000))),
            ("3.7 × 10¹⁶ blocks of 5,000 dong", u64::MAX, Err(MoneyOverflowError)),
        ] {
            assert_eq!(base_fee(&fees, &f, &ChargeableGrams(n(g))), base, "{case}");
        }
        let spec = base_fee(&fees, &lane_fees(22_000, 4_000), &ChargeableGrams(n(2200)));
        assert_eq!(spec, Ok(Dong(34_000)), "spec 2.2: 2,200 g is three started blocks");
    }

    #[test]
    fn surcharge_counts_full_steps_rounds_down_and_caps() {
        let diesel = Dong(18_000); // the truck's surcharge starts above it
        let s = fees();
        assert_eq!(surcharge(&s, Dong(35_000), Dong(19_707), diesel), Ok(Dong(1_050)), "order-0001");
        assert_eq!(surcharge(&s, Dong(35_000), Dong(17_000), diesel), Ok(Dong(0)), "below the reference");
        assert_eq!(surcharge(&s, Dong(35_000), Dong(18_999), diesel), Ok(Dong(0)), "no full step");
        assert_eq!(surcharge(&s, Dong(35_000), Dong(99_000), diesel), Ok(Dong(5_250)), "capped at 15%");
        assert_eq!(surcharge(&s, Dong(33_333), Dong(19_000), diesel), Ok(Dong(999)), "999.99 rounds down");
        assert_eq!(
            surcharge(&s, Dong(u64::MAX), Dong(99_000), diesel),
            Ok(Dong(u64::MAX / 100 * 15 + 15 * 15 / 100)),
            "exact at the top"
        );
        let doubling = Fees { surcharge_percent_per_step: 100, cap_percent: 200, ..fees() };
        assert_eq!(surcharge(&doubling, Dong(u64::MAX), Dong(99_000), diesel), Err(MoneyOverflowError));
    }

    #[test]
    fn a_weight_and_all_three_dimensions_or_none() {
        let p = |x| Field::Positive(n(x));
        assert!(matches!(Parcel::new(p(1), [Field::Absent, Field::Absent, Field::Absent]), Ok(Parcel::WeightOnly(_))));
        assert!(matches!(Parcel::new(p(1), [p(1), p(2), p(3)]), Ok(Parcel::Measured { .. })));
        assert_eq!(Parcel::new(p(1), [p(1), Field::Absent, Field::Absent]).err(), Some(InputRejection::BadDimensions));
        assert_eq!(Parcel::new(p(1), [p(1), p(2), Field::Invalid]).err(), Some(InputRejection::BadDimensions));
        assert_eq!(
            Parcel::new(Field::Invalid, [p(1), Field::Absent, Field::Absent]).err(),
            Some(InputRejection::BadWeight),
            "the weight first",
        );
        assert_eq!(
            Parcel::new(Field::Absent, [Field::Absent, Field::Absent, Field::Absent]).err(),
            Some(InputRejection::BadWeight)
        );
    }

    #[test]
    fn total_rounds_half_up_to_1000() {
        for (case, base, surcharge, rounded) in [
            ("order-0001", 35_000, 1_050, 36_000),
            ("450 rounds down", 15_000, 450, 15_000),
            ("500 rounds up", 15_000, 500, 16_000),
            ("499 rounds down", 15_000, 499, 15_000),
        ] {
            let total = Price::new(Dong(base), Dong(surcharge)).unwrap().total();
            assert_eq!(Dong::from(total), Dong(rounded), "{case}");
        }
        assert_eq!(
            Price::new(Dong(u64::MAX - 499), Dong(0)),
            Err(MoneyOverflowError),
            "rounding up would pass `u64::MAX`"
        );
    }
}
