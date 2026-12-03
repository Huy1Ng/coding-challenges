//! Vehicles (spec 2.2 step 3, 2.5): a motorbike or a truck, and the fuel each burns. A motorbike burns petrol and a truck diesel, always, so a fuel price is read by vehicle. `FuelSchedule` is fuel prices by date (spec 2.4), read on the order date with `FuelSchedule::on`. Its first board's date is the calendar start date: an order before it is NO_PRICE_BOARD.

use time::Date;

use super::Dong;
use super::calendar::OrderDate;
use super::collections::{DuplicatedKeyError, NonEmpty, StepFunction};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vehicle {
    Motorbike,
    Truck,
}

/// A price for each fuel: petrol, which motorbikes burn, and diesel, which trucks burn. The prices of a fuel board (`FuelBoard`), or the reference price above which the surcharge starts (`Fees::reference_price`).
#[derive(Clone, Debug)]
pub struct FuelPrices {
    pub petrol: Dong,
    pub diesel: Dong,
}

impl FuelPrices {
    /// The price of what `v` burns.
    pub fn of(&self, v: Vehicle) -> Dong {
        match v {
            Vehicle::Motorbike => self.petrol,
            Vehicle::Truck => self.diesel,
        }
    }
}

/// A fuel board (spec 2.1): the prices in force from `effective_from` until the next board.
#[derive(Debug)]
pub struct FuelBoard {
    pub effective_from: Date,
    pub prices: FuelPrices,
}

/// Fuel prices by date: each board's from its date until the next. The first board's date is the calendar start date (`calendar::CalendarStartDate`): no order is admitted before it, so on an order date there are always prices.
#[derive(Debug)]
pub struct FuelSchedule {
    prices: StepFunction<Date, FuelPrices>,
}

impl FuelSchedule {
    /// The boards in any order; two on one day are refused, since neither may replace the other.
    pub fn collect(boards: NonEmpty<FuelBoard>) -> Result<FuelSchedule, DuplicatedKeyError<Date>> {
        let NonEmpty { first, rest } = boards;
        let FuelBoard { effective_from, prices } = first;
        let mut by_day = StepFunction::new(effective_from, prices);
        for board in rest {
            let FuelBoard { effective_from, prices } = board;
            by_day.insert(effective_from, prices)?;
        }
        Ok(FuelSchedule { prices: by_day })
    }

    /// The first board's date: the calendar start date.
    pub(crate) fn start(&self) -> Date {
        self.prices.first_key()
    }

    /// The prices in force on `day`: the latest board's on or before it. A new value, cloned from the schedule.
    pub fn on(&self, day: &OrderDate) -> FuelPrices {
        self.prices.at(Date::from(day)).clone()
    }
}
