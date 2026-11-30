/*! The functional core: no IO. The data's own tables live here (`geo::Geo`), kept as the files spell them; names are looked up as `NormalizedName`s (spec 2.2, `quote_utils::name`), and every value owns what it holds. Every function completes from its arguments alone: no files, stdin, network or clock. Mutation is fine (`book(&mut Capacity, ..)`); reaching outside the arguments is not.

The data comes in three layers, each built on the ones before. Substrate never changes: depots, their names, the places they sit in before and after the merger, the wards of the mapping, and roads (`geo`), days (`calendar`). Containers group it in time: effective periods (`calendar::Schedule`). Facts live inside the containers: fees per lane and dated rules (`rules`), capacity per province or region and day, and what this run has used of it (`capacity`).

Each module owns a stage: its vocabulary and the one function from the previous stage's type to its own (`Shipment::new`: `Request → Shipment`; `pricing::price`: `Shipment → Priced`; `dispatch::fit`: `Priced → Fitted`; `dispatch::book`: `Fitted → Booking`). This file is the entry point: it re-exports the stages and chains them in `process`, so the story reads in one place.
*/
#![forbid(unsafe_code)]

pub mod calendar;
pub mod capacity;
pub mod dispatch;
pub mod geo;
pub mod leg;
pub mod pricing;
pub mod rules;

pub use dispatch::{book, fit};
pub use pricing::price;

use calendar::{OutOfCalendarError, Schedule};
use capacity::NoCapacityError;
use dispatch::{Booking, CheckCapacity, NotFitted, TakeCapacity};
use geo::{Addressing, Geo};
use pricing::{MoneyOverflowError, NotPriced, NotShippable, Request, Shipment, WeightOverflowError};
use rules::{Fees, Posted, Routing, fuel_board};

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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vehicle {
    Motorbike,
    Truck,
}

/// Why an order is rejected: all nine reasons, in spec check order. A business answer, not a failure: it becomes an output line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rejection {
    NoPriceBoard,
    UnknownProvince,
    MissingDistrict,
    BadWeight,
    BadDimensions,
    UnknownWard,
    UnknownNewAddress,
    NoRoute,
    TooHeavy,
}

// ---- The flow: Request → Shipment → Priced → Fitted → Booking, one stage per step

/// Why `process` made no booking: a business answer (an output line; the run goes on) or a fatal error (the run stops). Match it with no wildcard, so neither is taken for the other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotBooked {
    Rejected(Rejection),
    OutOfCalendar(OutOfCalendarError),
    NoCapacity(NoCapacityError),
    WeightOverflow(WeightOverflowError),
    MoneyOverflow(MoneyOverflowError),
}

impl From<NotShippable> for NotBooked {
    fn from(n: NotShippable) -> NotBooked {
        match n {
            NotShippable::Rejected(r) => NotBooked::Rejected(r),
            NotShippable::WeightOverflow(e) => NotBooked::WeightOverflow(e),
        }
    }
}

impl From<NotPriced> for NotBooked {
    fn from(n: NotPriced) -> NotBooked {
        match n {
            NotPriced::Rejected(r) => NotBooked::Rejected(r),
            NotPriced::MoneyOverflow(m) => NotBooked::MoneyOverflow(m),
        }
    }
}

impl From<NotFitted> for NotBooked {
    fn from(n: NotFitted) -> NotBooked {
        match n {
            NotFitted::Rejected(r) => NotBooked::Rejected(r),
            NotFitted::NoCapacity(e) => NotBooked::NoCapacity(e),
        }
    }
}

impl From<OutOfCalendarError> for NotBooked {
    fn from(e: OutOfCalendarError) -> NotBooked {
        NotBooked::OutOfCalendar(e)
    }
}

/// The whole flow for one order, in one process; each step raises its own reasons, in spec order. Each step takes the value in force on `request.day`, looked up here, side by side. Across machines, call the steps instead: `fuel_board`, `Shipment::new`, `price` and `fit` anywhere (`fit` needs only `CheckCapacity`: the boards), `book` where what is used lives (`TakeCapacity`).
pub fn process(
    fees: &Fees,
    fuel: &Schedule<Posted>,
    addressing: &Schedule<Addressing>,
    routing: &Schedule<Routing>,
    geo: &Geo,
    capacity: &mut (impl CheckCapacity + TakeCapacity),
    request: Request,
) -> Result<Booking, NotBooked> {
    let day = request.day;
    let board = fuel_board(fuel, day).map_err(NotBooked::Rejected)?; // NO_PRICE_BOARD
    let shipment = Shipment::new(*addressing.on(day.into()), geo, request)?; // UNKNOWN_PROVINCE … UNKNOWN_NEW_ADDRESS
    let priced = price(fees, board, *routing.on(day.into()), shipment)?; // NO_ROUTE
    let fitted = fit(capacity, priced)?; // TOO_HEAVY
    Ok(book(capacity, fitted)?)
}

/// A name as a test's literal, normalised: what the edge hands over for an input name.
#[cfg(test)]
pub(crate) fn normalized(name: &str) -> quote_utils::name::NormalizedName {
    quote_utils::name::NormalizedName::from(name)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};
    use std::num::{NonZeroU32, NonZeroU64};

    use time::Date;
    use time::macros::date;

    use super::*;
    use calendar::OrderDate;
    use capacity::{Capacity, CapacityBoard};
    use geo::Address;
    use geo::build::{MappingRow, ProvinceRow};
    use pricing::Field;
    use rules::{Blocks, DistanceRule, Fuel, FuelBoard, FuelRule, FuelRules, Lanes, Service, SurchargeRule};

    /** The whole flow on order-0001 of the worked examples: 1,500 g from Bình Dương to Hồ Chí Minh on 2025-06-30. A tutorial: it builds every input from public constructors, the way `load` and the edge do.

    The world: two provinces, each its own depot, in one region, Bình Dương joining Hồ Chí Minh at the merger, the real `fees.json` and first fuel board, merger on 07-01 and roads from 09-01, so this order reads old addresses and picks its vehicle by lane. The spec's answer: SAME_REGION, base 35,000, surcharge 1,050, total 36,000, pickup 06-30, promised 07-02.
    */
    #[test]
    fn process_prices_quotes_and_books_order_0001() {
        // The tables, built once per run, from rows as the files spell them.
        let provinces =
            [ProvinceRow { name: "Bình Dương", region: "Nam" }, ProvinceRow { name: "Hồ Chí Minh", region: "Nam" }];
        let row = |old_province, old_district, old_ward, new_ward| MappingRow {
            old_province,
            old_district,
            old_ward,
            new_province: "Hồ Chí Minh",
            new_ward,
        };
        let mapping = [
            row("Bình Dương", "Thủ Dầu Một", "Phú Cường", "Thủ Dầu Một"),
            row("Hồ Chí Minh", "Quận 1", "Bến Nghé", "Sài Gòn"),
        ];
        let geo = Geo::build(&provinces, &mapping, &[]).unwrap(); // Bình Dương joins Hồ Chí Minh; no roads
        let (binh_duong, ho_chi_minh) = (
            geo.provinces.query(&normalized("Bình Dương")).unwrap(),
            geo.provinces.query(&normalized("Hồ Chí Minh")).unwrap(),
        );
        let south = geo.regions.query("Nam").unwrap();
        let posted = Posted::Board(FuelBoard { petrol: Dong(21_507), diesel: Dong(19_707) });
        let fuel = Schedule::new(Posted::NotYet, BTreeMap::from([(date!(2025 - 06 - 26), posted)]));
        let rule = DistanceRule::new(Km(100), NonZeroU32::new(200).unwrap());
        let routing = Schedule::new(Routing::ByLane, BTreeMap::from([(date!(2025 - 09 - 01), Routing::ByRoad(rule))]));
        let addressing =
            Schedule::new(Addressing::Legacy, BTreeMap::from([(date!(2025 - 07 - 01), Addressing::Current)]));
        let service = |first, extra, vehicle, transit| Service {
            first_block_fee: Dong(first),
            per_extra_block_fee: Dong(extra),
            vehicle,
            transit_days: Days(transit),
        };
        let fees = Fees {
            blocks: Blocks::new(Grams(1000), NonZeroU64::new(500).unwrap()),
            lanes: Lanes {
                local: service(15_000, 3_000, Vehicle::Motorbike, 0),
                same_province: service(22_000, 4_000, Vehicle::Motorbike, 1),
                same_region: service(30_000, 5_000, Vehicle::Truck, 2),
                cross_region: service(38_000, 6_000, Vehicle::Truck, 3),
            },
            fuel: FuelRules {
                motorbike: FuelRule { fuel: Fuel::Petrol, reference: Dong(20_000) },
                truck: FuelRule { fuel: Fuel::Diesel, reference: Dong(18_000) },
            },
            surcharge: SurchargeRule { per_step: 3, cap: 15 },
        };
        let motorbike = HashMap::from([(binh_duong, Grams(60_000)), (ho_chi_minh, Grams(60_000))]);
        let board = CapacityBoard::new(motorbike, HashMap::from([(south, Grams(500_000))]));
        let boards = Schedule::new(board, BTreeMap::new()); // one board, so it covers every day
        let mut capacity = Capacity::new(boards, &addressing, geo.depots.all()).unwrap();

        // The order, as the edge builds it from JSON: names normalised, nothing looked up. Before the merger no check reads the wards.
        let end = |province, district, ward| Address {
            province: normalized(province),
            district: Some(normalized(district)),
            ward: Some(normalized(ward)),
        };
        let request = Request {
            day: OrderDate(date!(2025 - 06 - 30)),
            from: end("Bình Dương", "Thủ Dầu Một", "Phú Cường"),
            to: end("TP Hồ Chí Minh", "Q.1", "Bến Nghé"), // another district
            weight: Field::Positive(NonZeroU64::new(1500).unwrap()),
            dims: [Field::Absent; 3],
        };

        let booking = process(&fees, &fuel, &addressing, &routing, &geo, &mut capacity, request).unwrap();
        assert_eq!(booking.lane, leg::Lane::SameRegion); // two provinces, one region
        assert_eq!(booking.price, pricing::Price::new(Dong(35_000), Dong(1_050)).unwrap()); // 30,000 + one extra block; diesel 19,707: one step of 3%
        assert_eq!(Dong::from(booking.price.total()), Dong(36_000));
        assert_eq!(
            (Date::from(booking.pickup), Date::from(booking.promised)),
            (date!(2025 - 06 - 30), date!(2025 - 07 - 02))
        ); // SAME_REGION: 2 days
    }
}
