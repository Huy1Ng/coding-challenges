/*! The functional core: no IO. The data's own tables live here (`geo::Geo`), kept as the files spell them; names are looked up as `NormalizedName`s (spec 2.2, `quote_utils::name`), and every value owns what it holds. Every function completes from its arguments alone: no files, stdin, network or clock. Mutation is fine (`dispatch(&mut Hubs, ..)`): the caller owns the state and lends it; reaching outside the arguments is not.

The data comes in three layers, each built on the ones before. Substrate never changes: depots, their names, the places they sit in before and after the merger, the wards of the mapping, and roads (`geo`), days (`calendar`). Beneath them, the core's own data structures, which know nothing of the spec (`collections`). Facts are what is true on a day; each dated one has a schedule, read with `on(day)`: fees per lane (`fees`, the same every day), fuel prices (`vehicle::FuelSchedule`), and each hub's daily capacity (`hub::CapacitySchedule`), kept apart from what this run has used of it (`hub::Hubs`). The address scheme has no schedule: it changes once, on the merger date (`merger::MergerDate`), a marker the stages split on. The distance rule has none either: it starts once (`routing::DistanceRule`), a layer over the lane that replaces its vehicle for orders dated from then on. No order is dated before the first fuel board (`vehicle::FuelSchedule::check`), and spec 2.1 puts the first capacity board no later, so on an order's day no schedule is missing.

Each stage is a verb, and its function is named after it: `pricing::check` (`Order → Checked`), `routing::route` (`Checked → Routed`), `fit::fit` (`Routed → Fitted`), `pricing::price` (`Fitted → Priced`), `dispatch::dispatch` (`Priced → Quote`). A stage fails with an error named after it (`CheckError`, `FitError`, `DispatchError`) or after its one cause (`NoRouteError`, `MoneyOverflowError`). This file is the entry point: it re-exports the stages and chains them in `quote`, so the story reads in one place.
*/
pub mod calendar;
pub mod collections;
pub mod dispatch;
pub mod fees;
pub mod fit;
pub mod geo;
pub mod hub;
pub mod merger;
pub mod pricing;
pub mod routing;
pub mod vehicle;

pub use dispatch::{Quote, dispatch};
pub use fit::fit;
pub use pricing::{check, price};
pub use routing::route;
pub use vehicle::Vehicle;

use calendar::OutOfCalendarError;
use dispatch::DispatchError;
use fees::Fees;
use fit::FitError;
use geo::Geo;
use hub::{CapacitySchedule, Hubs, UnlistedHubError};
use merger::MergerDate;
use pricing::{CheckError, MoneyOverflowError, Order, WeightOverflowError};
use routing::{DistanceRule, NoRouteError};
use vehicle::FuelSchedule;

/* The shared vocabulary. Each unit is its own type, so a signature that takes `Grams` rejects `Dong`. The field is public: any number is a valid amount, and a body that mixes units unpacks them on purpose (`let Grams(g) = ..`).
Arithmetic stays on the unpacked numbers, and the types add no operators. Where input or data can push a value past its type, the step checks it and says what that means (a rejection or an error), or saturates where the bound is the spec's own answer (a floor of zero, a cap); elsewhere plain operators, which panic on overflow in every build (`overflow-checks`), so only a bug reaches one.
*/
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct Grams(pub u64);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct Dong(pub u64);

/// Road distance; whole kilometres, as in roads.json.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct Km(pub u32);

/// A span of whole days: transit, extra days for distance. `Days::after(date)` adds it to a date.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct Days(pub u32);

/// A ratio, not a unit.
pub type Percent = u32;

/// How an order's two addresses relate (spec 2.2 step 1). `pricing::check` works it out, in the provinces and by the locality (district or ward) of the order date's address scheme; the fees, the vehicle before the distance rule, and the transit time follow from it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lane {
    Local,
    SameProvince,
    SameRegion,
    CrossRegion,
}

/// Why an order is rejected: all nine reasons, in spec check order, grouped by the stage that raises them. A business answer, not a failure: it becomes an output line. Each stage's error holds only its own: the input seven (`check`), NO_ROUTE (`route`), TOO_HEAVY (`fit`, beside the capacity it reads).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rejection {
    Input(InputRejection),
    NoRoute,
    TooHeavy,
}

/// The seven input reasons, in spec check order (2.2 step 5): the ones `check` raises.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InputRejection {
    NoPriceBoard,
    UnknownProvince,
    MissingDistrict,
    BadWeight,
    BadDimensions,
    UnknownWard,
    UnknownNewAddress,
}

// ---- The flow: Order → Checked → Routed → Fitted → Priced → Quote, one stage per step

/// Why `quote` made no quote: a business answer (a rejection: an output line) or no answer at all (unanswerable). The variants keep the two apart, so neither is taken for the other. Either way nothing changed: `dispatch` takes room only for a quote. What to do next is the caller's: the core says what happened, not whether to stop.
#[derive(PartialEq, Eq, Debug)]
pub enum QuoteError {
    Rejected(Rejection),
    Unanswerable(UnanswerableError),
}

/// No output line would be right: a mechanical limit (a volume weight or price past `u64`, a day past the calendar) or a broken assumption (spec 2.1: an order's hub is in capacity.json). Not a rejection, which is an answer. Each kind keeps its own type; this only gathers them.
#[derive(PartialEq, Eq, Debug)]
pub enum UnanswerableError {
    OutOfCalendar(OutOfCalendarError),
    UnlistedHub(UnlistedHubError),
    WeightOverflow(WeightOverflowError),
    MoneyOverflow(MoneyOverflowError),
}

impl From<CheckError> for QuoteError {
    fn from(e: CheckError) -> QuoteError {
        match e {
            CheckError::Rejected(r) => QuoteError::Rejected(Rejection::Input(r)),
            CheckError::WeightOverflow(e) => QuoteError::Unanswerable(UnanswerableError::WeightOverflow(e)),
        }
    }
}

/// NO_ROUTE.
impl From<NoRouteError> for QuoteError {
    fn from(_none: NoRouteError) -> QuoteError {
        QuoteError::Rejected(Rejection::NoRoute)
    }
}

impl From<FitError> for QuoteError {
    fn from(e: FitError) -> QuoteError {
        match e {
            FitError::TooHeavy => QuoteError::Rejected(Rejection::TooHeavy),
            FitError::UnlistedHub(e) => QuoteError::Unanswerable(UnanswerableError::UnlistedHub(e)),
        }
    }
}

impl From<MoneyOverflowError> for QuoteError {
    fn from(e: MoneyOverflowError) -> QuoteError {
        QuoteError::Unanswerable(UnanswerableError::MoneyOverflow(e))
    }
}

impl From<DispatchError> for QuoteError {
    fn from(e: DispatchError) -> QuoteError {
        match e {
            DispatchError::UnlistedHub(e) => QuoteError::Unanswerable(UnanswerableError::UnlistedHub(e)),
            DispatchError::OutOfCalendar(e) => QuoteError::Unanswerable(UnanswerableError::OutOfCalendar(e)),
        }
    }
}

/// The whole flow for one order; each step raises its own reasons, in spec order. `check` checks the order's day against the first fuel board, and the day travels inside the order from stage to stage; the schedules are borrowed, so each stage looks up what is in force on that day itself, and no stage can be handed another day's value. Only `dispatch` takes `hubs`: every step before it is pure.
#[expect(
    clippy::too_many_arguments,
    reason = "each schedule is its own argument, so the signature lists what the flow reads"
)]
pub fn quote(
    fees: &Fees,
    fuel: &FuelSchedule,
    merger: &MergerDate,
    distance_rule: &DistanceRule,
    capacity: &CapacitySchedule,
    geo: &Geo,
    hubs: &mut Hubs,
    order: Order,
) -> Result<Quote, QuoteError> {
    let checked = check(fuel, merger, geo, order)?; // NO_PRICE_BOARD … UNKNOWN_NEW_ADDRESS
    let routed = route(fees, distance_rule, geo, checked)?; // NO_ROUTE
    let fitted = fit(capacity, merger, routed)?; // TOO_HEAVY
    let priced = price(fees, fuel, fitted)?;
    Ok(dispatch(hubs, capacity, merger, priced)?)
}

/// A name as a test's literal, normalised: what the edge hands over for an input name.
#[cfg(test)]
pub(crate) fn normalized(name: &str) -> quote_utils::name::NormalizedName {
    quote_utils::name::NormalizedName::from(name)
}

#[cfg(test)]
mod tests {
    use std::num::{NonZeroU32, NonZeroU64};

    use time::Date;
    use time::macros::date;

    use super::*;
    use collections::NonEmpty;
    use fees::{LaneFees, Lanes};
    use geo::Address;
    use geo::build::{MappingRow, ProvinceRow};
    use hub::CapacityBoard;
    use pricing::Field;
    use vehicle::{FuelBoard, FuelPrices};

    /** The whole flow on order-0001 of the worked examples: 1,500 g from Bình Dương to Hồ Chí Minh on 2025-06-30. A tutorial: it builds every input from public constructors, the way `load` and the edge do.

    The world: two provinces, each its own depot, in one region, Bình Dương joining Hồ Chí Minh at the merger, the real `fees.json` and first fuel board, merger on 07-01 and roads from 09-01, so this order reads old addresses and picks its vehicle by lane. The spec's answer: SAME_REGION, base 35,000, surcharge 1,050, total 36,000, pickup 06-30, promised 07-02.
    */
    #[test]
    fn quote_checks_prices_and_dispatches_order_0001() {
        // The tables, built once per run, from rows as the files spell them.
        let provinces =
            [ProvinceRow { name: "Bình Dương", region: "Nam" }, ProvinceRow { name: "Hồ Chí Minh", region: "Nam" }];
        let mapping = [
            ("Bình Dương", "Thủ Dầu Một", "Phú Cường", "Thủ Dầu Một"),
            ("Hồ Chí Minh", "Quận 1", "Bến Nghé", "Sài Gòn"),
        ]
        .map(|(old_province, old_district, old_ward, new_ward)| MappingRow {
            old_province,
            old_district,
            old_ward,
            new_province: "Hồ Chí Minh",
            new_ward,
        });
        let geo = Geo::build(&provinces, &mapping, &[]).unwrap(); // Bình Dương joins Hồ Chí Minh; no roads
        let (binh_duong, ho_chi_minh) = (
            geo.provinces.query_province(&normalized("Bình Dương")).unwrap(),
            geo.provinces.query_province(&normalized("Hồ Chí Minh")).unwrap(),
        );
        let prices = FuelPrices { petrol: Dong(21_507), diesel: Dong(19_707) };
        let fuel =
            FuelSchedule::collect(NonEmpty::new(FuelBoard { effective_from: date!(2025 - 06 - 26), prices })).unwrap();
        let distance_rule = DistanceRule::new(date!(2025 - 09 - 01), Km(100), NonZeroU32::new(200).unwrap());
        let merger = MergerDate::new(date!(2025 - 07 - 01));
        let [local, same_province, same_region, cross_region] = [
            (15_000, 3_000, Vehicle::Motorbike, 0),
            (22_000, 4_000, Vehicle::Motorbike, 1),
            (30_000, 5_000, Vehicle::Truck, 2),
            (38_000, 6_000, Vehicle::Truck, 3),
        ]
        .map(|(first_block, per_extra_block, vehicle, transit)| LaneFees {
            first_block: Dong(first_block),
            per_extra_block: Dong(per_extra_block),
            vehicle,
            transit_days: Days(transit),
        });
        let fees = Fees {
            first_block_g: Grams(1000),
            extra_block_g: NonZeroU64::new(500).unwrap(),
            lanes: Lanes { local, same_province, same_region, cross_region },
            reference_price: FuelPrices { petrol: Dong(20_000), diesel: Dong(18_000) },
            surcharge_percent_per_step: 3,
            cap_percent: 15,
        };
        let mut board = CapacityBoard::builder(date!(2025 - 06 - 01)); // in force from before the first fuel board
        board.motorbike(binh_duong, Grams(60_000)).unwrap();
        board.motorbike(ho_chi_minh, Grams(60_000)).unwrap();
        board.truck(binh_duong.region(), Grams(500_000)).unwrap();
        let capacity = CapacitySchedule::collect(NonEmpty::new(board.finish())).unwrap();
        let mut hubs = Hubs::default();

        // The order, as the edge builds it from JSON: names normalised, nothing looked up. Before the merger no check reads the wards.
        let order = Order {
            created_at: date!(2025 - 06 - 30),
            from: Address::Old {
                province: normalized("Bình Dương"),
                district: normalized("Thủ Dầu Một"),
                ward: Some(normalized("Phú Cường")),
            },
            to: Address::Old {
                province: normalized("TP Hồ Chí Minh"),
                district: normalized("Q.1"), // another district
                ward: Some(normalized("Bến Nghé")),
            },
            weight: Field::Positive(NonZeroU64::new(1500).unwrap()),
            dims: [Field::Absent, Field::Absent, Field::Absent],
        };

        let quote = quote(&fees, &fuel, &merger, &distance_rule, &capacity, &geo, &mut hubs, order).unwrap();
        assert_eq!(quote.lane, Lane::SameRegion, "two provinces, one region");
        assert_eq!(
            quote.price,
            pricing::Price::new(Dong(35_000), Dong(1_050)).unwrap(),
            "30,000 + one extra block; diesel 19,707: one step of 3%"
        );
        assert_eq!(Dong::from(quote.price.total()), Dong(36_000));
        assert_eq!(
            (Date::from(quote.pickup), Date::from(quote.promised)),
            (date!(2025 - 06 - 30), date!(2025 - 07 - 02)),
            "SAME_REGION: 2 days",
        );
    }
}
