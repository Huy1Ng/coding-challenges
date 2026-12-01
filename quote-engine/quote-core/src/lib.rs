/*! The functional core: no IO. The data's own tables live here (`geo::Geo`), kept as the files spell them; names are looked up as `NormalizedName`s (spec 2.2, `quote_utils::name`), and every value owns what it holds. Every function completes from its arguments alone: no files, stdin, network or clock. Mutation is fine (`book(&mut Hubs, ..)`): the caller owns the state and lends it; reaching outside the arguments is not.

The data comes in three layers, each built on the ones before. Substrate never changes: depots, their names, the places they sit in before and after the merger, the wards of the mapping, and roads (`geo`), days (`calendar`). Facts are what is true on a day; each dated one has a schedule, read with `on(day)`: fees per lane (`fees`, the same every day), fuel prices (`vehicle::FuelSchedule`), addressing (`geo::AddressingSchedule`), routing (`routing::RoutingSchedule`), and each hub's daily room (`hub::CapacitySchedule`), kept apart from what this run has used of it (`hub::Hubs`). Orders start on a day every schedule covers (`calendar::CalendarStartDate`), so on an order's day none is missing.

Each module owns a stage: its vocabulary and the one function from the previous stage's type to its own (`Shipment::new`: `Request → Shipment`; `pricing::price`: `Shipment → Priced`; `booking::book`: `Priced → Booking`). This file is the entry point: it re-exports the stages and chains them in `process`, so the story reads in one place.
*/
#![forbid(unsafe_code)]

use std::fmt;

pub mod booking;
pub mod calendar;
pub mod fees;
pub mod geo;
pub mod hub;
pub mod leg;
pub mod pricing;
pub mod routing;
pub mod vehicle;

pub use booking::book;
pub use pricing::price;
pub use vehicle::Vehicle;

use booking::{Booking, NotBooked};
use calendar::{CalendarStartDate, OutOfCalendarError};
use fees::Fees;
use geo::{AddressingSchedule, Geo};
use hub::{CapacitySchedule, Hubs, NoHubError};
use pricing::{MoneyOverflowError, NotPriced, NotShippable, Request, Shipment, WeightOverflowError};
use routing::RoutingSchedule;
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

/// Why an order is rejected: all nine reasons, in spec check order, grouped by the stage that raises them. A business answer, not a failure: it becomes an output line. Each stage's error holds only its own: the input six (`Shipment::new`), NO_ROUTE (`price`), TOO_HEAVY (`book`, beside the rooms it reads); NO_PRICE_BOARD is `process`'s, when `CalendarStartDate::admit` refuses the day.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rejection {
    NoPriceBoard,
    Input(InputRejection),
    NoRoute,
    TooHeavy,
}

/// The six input reasons, in spec check order: the ones `Shipment::new` raises.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InputRejection {
    UnknownProvince,
    MissingDistrict,
    BadWeight,
    BadDimensions,
    UnknownWard,
    UnknownNewAddress,
}

// ---- The flow: Request → Shipment → Priced → Booking, one stage per step

/// Why `process` made no booking: a business answer (a rejection: an output line) or no answer at all (unanswerable). The type keeps the two apart, so neither is taken for the other. Either way nothing changed: `book` takes room only for a booking. What to do next is the caller's: the core says what happened, not whether to stop.
#[derive(PartialEq, Eq, Debug)]
pub enum NotProcessed {
    Rejected(Rejection),
    Unanswerable(UnanswerableError),
}

/// No output line would be right: a mechanical limit (a weight or price past `u64`, a day past the calendar) or a broken assumption (spec 2.1: an order's hub is in capacity.json). Not a rejection, which is an answer. Each kind keeps its own type and message; this only gathers them, so a front end shows one without matching it.
#[derive(PartialEq, Eq, Debug)]
pub enum UnanswerableError {
    OutOfCalendar(OutOfCalendarError),
    NoHub(NoHubError),
    WeightOverflow(WeightOverflowError),
    MoneyOverflow(MoneyOverflowError),
}

impl fmt::Display for UnanswerableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UnanswerableError::OutOfCalendar(e) => e.fmt(f),
            UnanswerableError::NoHub(e) => e.fmt(f),
            UnanswerableError::WeightOverflow(e) => e.fmt(f),
            UnanswerableError::MoneyOverflow(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for UnanswerableError {}

impl From<Rejection> for NotProcessed {
    fn from(r: Rejection) -> NotProcessed {
        NotProcessed::Rejected(r)
    }
}

impl From<NotShippable> for NotProcessed {
    fn from(n: NotShippable) -> NotProcessed {
        match n {
            NotShippable::Rejected(r) => NotProcessed::Rejected(Rejection::Input(r)),
            NotShippable::WeightOverflow(e) => NotProcessed::Unanswerable(UnanswerableError::WeightOverflow(e)),
        }
    }
}

impl From<NotPriced> for NotProcessed {
    fn from(n: NotPriced) -> NotProcessed {
        match n {
            NotPriced::NoRoute => NotProcessed::Rejected(Rejection::NoRoute),
            NotPriced::MoneyOverflow(m) => NotProcessed::Unanswerable(UnanswerableError::MoneyOverflow(m)),
        }
    }
}

/// The whole flow for one order; each step raises its own reasons, in spec order. The order's day is admitted once, here, and travels inside the order (`Shipment`, then `Priced`); the schedules are borrowed, so each stage looks up what is in force on that day itself, and no stage can be handed another day's value. Only `book` takes `hubs`: every step before it is pure.
#[expect(
    clippy::too_many_arguments,
    reason = "each schedule is its own argument, so the signature lists what the flow reads"
)]
pub fn process(
    fees: &Fees,
    start: &CalendarStartDate,
    fuel: &FuelSchedule,
    addressing: &AddressingSchedule,
    routing: &RoutingSchedule,
    capacity: &CapacitySchedule,
    geo: &Geo,
    hubs: &mut Hubs,
    request: Request,
) -> Result<Booking, NotProcessed> {
    let Request { day, order } = request;
    let day = start.admit(day).ok_or(Rejection::NoPriceBoard)?; // NO_PRICE_BOARD
    let shipment = Shipment::new(day, addressing, geo, order)?; // UNKNOWN_PROVINCE … UNKNOWN_NEW_ADDRESS
    let priced = price(fees, fuel, routing, shipment)?; // NO_ROUTE
    book(hubs, capacity, addressing, priced).map_err(|n| match n {
        NotBooked::TooHeavy => NotProcessed::Rejected(Rejection::TooHeavy),
        NotBooked::NoHub(refused) => {
            NotProcessed::Unanswerable(UnanswerableError::NoHub(NoHubError::new(geo, refused)))
        } // named here: `geo` is at hand
        NotBooked::OutOfCalendar(e) => NotProcessed::Unanswerable(UnanswerableError::OutOfCalendar(e)),
    })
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
    use fees::{Blocks, Lanes, Service, SurchargeRate};
    use geo::build::{MappingRow, ProvinceRow};
    use geo::{Address, Format};
    use hub::Capacity;
    use pricing::{Field, Order};
    use routing::ByRoad;
    use vehicle::FuelPrices;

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
        let prices = FuelPrices { petrol: Dong(21_507), diesel: Dong(19_707) };
        let fuel = FuelSchedule::collect((date!(2025 - 06 - 26), prices), []).unwrap();
        let by_road = ByRoad::new(Km(100), NonZeroU32::new(200).unwrap());
        let routing = RoutingSchedule::new(date!(2025 - 09 - 01), by_road);
        let addressing = AddressingSchedule::new(date!(2025 - 07 - 01));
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
            surcharge_from: FuelPrices { petrol: Dong(20_000), diesel: Dong(18_000) },
            surcharge: SurchargeRate { per_step: 3, cap: 15 },
        };
        let mut rooms = Capacity::builder();
        rooms.motorbike(binh_duong, Grams(60_000)).unwrap();
        rooms.motorbike(ho_chi_minh, Grams(60_000)).unwrap();
        rooms.truck(binh_duong.region(), Grams(500_000)).unwrap();
        let capacity = CapacitySchedule::collect((date!(2025 - 06 - 01), rooms.finish()), []).unwrap(); // one entry, in force from before the fuel prices
        let start = CalendarStartDate::new(&fuel); // 06-26: the first fuel prices
        let mut hubs = Hubs::default();

        // The order, as the edge builds it from JSON: names normalised, nothing looked up. Before the merger no check reads the wards.
        let end = |province, district, ward| Address {
            province: normalized(province),
            format: Format::Old { district: normalized(district), ward: Some(normalized(ward)) },
        };
        let order = Order {
            from: end("Bình Dương", "Thủ Dầu Một", "Phú Cường"),
            to: end("TP Hồ Chí Minh", "Q.1", "Bến Nghé"), // another district
            weight: Field::Positive(NonZeroU64::new(1500).unwrap()),
            dims: [Field::Absent, Field::Absent, Field::Absent],
        };
        let request = Request { day: date!(2025 - 06 - 30), order };

        let booking =
            process(&fees, &start, &fuel, &addressing, &routing, &capacity, &geo, &mut hubs, request).unwrap();
        assert_eq!(booking.lane, leg::Lane::SameRegion); // two provinces, one region
        assert_eq!(booking.price, pricing::Price::new(Dong(35_000), Dong(1_050)).unwrap()); // 30,000 + one extra block; diesel 19,707: one step of 3%
        assert_eq!(Dong::from(booking.price.total()), Dong(36_000));
        assert_eq!(
            (Date::from(booking.pickup), Date::from(booking.promised)),
            (date!(2025 - 06 - 30), date!(2025 - 07 - 02))
        ); // SAME_REGION: 2 days
    }
}
