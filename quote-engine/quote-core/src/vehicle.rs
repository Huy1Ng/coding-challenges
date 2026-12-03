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

/// A price for each fuel: petrol, which motorbikes burn, and diesel, which trucks burn. The prices of a fuel board (`FuelBoard`), or the price above which the surcharge starts (`Fees::surcharge_from`).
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Dong;
    use time::macros::date;

    fn board(effective_from: Date, petrol: u64) -> FuelBoard {
        FuelBoard { effective_from, prices: FuelPrices { petrol: Dong(petrol), diesel: Dong(0) } }
    }

    #[test]
    fn the_prices_in_force_are_the_latest_on_or_before_the_day() {
        let schedule = FuelSchedule::collect(NonEmpty {
            first: board(date!(2025 - 07 - 03), 2),
            rest: vec![board(date!(2025 - 06 - 26), 1)],
        })
        .unwrap();
        let petrol = |day| schedule.on(&OrderDate::any(day)).petrol;
        assert_eq!(schedule.start(), date!(2025 - 06 - 26)); // the earlier board starts, whichever came first
        assert_eq!(petrol(date!(2025 - 06 - 26)), Dong(1));
        assert_eq!(petrol(date!(2025 - 07 - 02)), Dong(1));
        assert_eq!(petrol(date!(2025 - 07 - 03)), Dong(2));
    }

    #[test]
    fn two_boards_on_one_day_are_refused() {
        let day = date!(2025 - 06 - 26);
        let once_more = NonEmpty { first: board(day, 1), rest: vec![board(day, 2)] };
        assert_eq!(FuelSchedule::collect(once_more).err(), Some(DuplicatedKeyError(day)));
        let later_twice = NonEmpty { first: board(date!(2025 - 07 - 03), 1), rest: vec![board(day, 2), board(day, 3)] };
        assert_eq!(FuelSchedule::collect(later_twice).err(), Some(DuplicatedKeyError(day)));
    }
}
