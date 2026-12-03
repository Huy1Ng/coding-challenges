//! Fuel (spec 2.4): fuel prices by date (`FuelSchedule`), read on the order date with `FuelSchedule::on`, and the order date itself: an order dated before the first board is NO_PRICE_BOARD, and one on or after it becomes an `EffectiveOrderDate` (`FuelSchedule::check`), the day every later stage reads. Prices are read by vehicle (spec 2.2 step 3, 2.5): a motorbike burns petrol and a truck diesel, always.

use time::Date;

use super::Dong;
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

/// Fuel prices by date: each board's from its date until the next. `check` passes no order dated before the first board, so on an order date there are always prices.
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

    /// `created_at` as an order date: on or after the first fuel board; before it, NO_PRICE_BOARD.
    pub fn check(&self, created_at: Date) -> Result<EffectiveOrderDate, NoPriceBoardError> {
        if created_at < self.prices.first_key() {
            return Err(NoPriceBoardError);
        }
        Ok(EffectiveOrderDate(created_at))
    }

    /// The prices in force on `day`: the latest board's on or before it. A new value, cloned from the schedule.
    pub fn on(&self, day: &EffectiveOrderDate) -> FuelPrices {
        self.prices.at(Date::from(day)).clone()
    }
}

/// The day an order was placed (`created_at`), known to be on or after the first fuel board, so every schedule is in effect on it. A domain type every stage downstream of `check` reads: it picks the fuel prices, the address scheme and whether the distance rule applies, and the walk for room starts on it. Only `FuelSchedule::check` makes one, so fuel has prices on it and on every later day, and so does capacity: spec 2.1 promises the first capacity board is no later than the first fuel board. It reads as a `Date` (`From`), never the other way.
#[derive(PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct EffectiveOrderDate(Date);

impl From<&EffectiveOrderDate> for Date {
    fn from(order: &EffectiveOrderDate) -> Date {
        let &EffectiveOrderDate(day) = order;
        day
    }
}

impl From<EffectiveOrderDate> for Date {
    fn from(order: EffectiveOrderDate) -> Date {
        let EffectiveOrderDate(day) = order;
        day
    }
}

/// The order is dated before the first fuel board: NO_PRICE_BOARD.
#[derive(PartialEq, Eq, Debug)]
pub struct NoPriceBoardError;

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn an_order_before_the_first_fuel_board_is_no_price_board() {
        let prices = FuelPrices { petrol: Dong(20_000), diesel: Dong(18_000) };
        let fuel =
            FuelSchedule::collect(NonEmpty::new(FuelBoard { effective_from: date!(2025 - 06 - 26), prices })).unwrap();
        assert_eq!(fuel.check(date!(2025 - 06 - 25)), Err(NoPriceBoardError));
        assert_eq!(fuel.check(date!(2025 - 06 - 26)).map(Date::from), Ok(date!(2025 - 06 - 26)));
    }
}
