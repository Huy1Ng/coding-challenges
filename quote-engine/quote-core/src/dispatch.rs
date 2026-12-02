/*! Spec 2.3, dispatch: the last stage, `Priced → Quote`: the order's hub checks TOO_HEAVY and finds the first day the parcel fits (`hub`), the promise is added, and only then is the room taken.

The hubs are the one piece of state a run changes. The core keeps none of its own: the caller owns the `Hubs` and lends them, `&mut`, to this one stage, so the signature says which step changes state and every other stage is plainly pure.
*/

use time::Date;

use super::Days;
use super::calendar::OutOfCalendarError;
use super::geo::AddressingSchedule;
use super::hub::{CapacitySchedule, Hubs, UnlistedHubError};
use super::leg::Lane;
use super::pricing::{ChargeableGrams, Distance, Price, Priced};

/// Why `dispatch` made no `Quote`: TOO_HEAVY (an output line), or the run stops: a hub with no room listed in capacity.json, or a pickup or promised day past the calendar.
#[derive(PartialEq, Eq, Debug)]
pub enum DispatchError {
    TooHeavy,
    UnlistedHub(UnlistedHubError),
    OutOfCalendar(OutOfCalendarError),
}

impl From<UnlistedHubError> for DispatchError {
    fn from(e: UnlistedHubError) -> Self {
        DispatchError::UnlistedHub(e)
    }
}

impl From<OutOfCalendarError> for DispatchError {
    fn from(e: OutOfCalendarError) -> Self {
        DispatchError::OutOfCalendar(e)
    }
}

/** Stage `Priced → Quote`: finds room in the order's hub, in arrival order (`hub::Hubs::find`, which rejects TOO_HEAVY first; `capacity` gives the rooms and `addressing` the hub of each day), adds the promise (the pickup plus transit, plus any extra days for distance), then takes the room.

All or nothing: every way it fails comes before the take, so a `DispatchError` leaves the hubs as they were. `OutOfCalendarError` is a machine error, not a rejection: the pickup or promised day lies past year 9999.
*/
pub fn dispatch(
    hubs: &mut Hubs,
    capacity: &CapacitySchedule,
    addressing: &AddressingSchedule,
    priced: Priced,
) -> Result<Quote, DispatchError> {
    let Priced { lane, distance, vehicle, origin, day, chargeable, price, transit, extra_days } = priced;
    let slot = hubs.find(capacity, addressing, vehicle, origin, &chargeable, day)?; // takes nothing
    let promised = slot.pickup().promise(transit, extra_days)?; // a failure drops the slot: still nothing taken
    let pickup = slot.take();
    Ok(Quote { lane, chargeable, price, distance, pickup, promised })
}

/// The spec's quote: the price and its days, printed as `"status": "quoted"`. Plain data to read: only `dispatch` makes one, since only the core makes its two dates.
#[derive(Debug)]
pub struct Quote {
    pub lane: Lane,
    pub chargeable: ChargeableGrams,
    pub price: Price,
    pub distance: Distance,
    pub pickup: PickupDate,
    pub promised: PromisedDeliveryDate,
}

/// The day an order is picked up: the first day from its order date on with room in its hub. A hub makes one (`new`) on the day it took that room; it reads as a `Date` (`From`), never the other way.
#[derive(PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct PickupDate(Date);

/// The day a parcel is promised to arrive: its pickup, plus transit, plus any extra days for distance. Only `PickupDate::promise` makes one; it reads as a `Date` (`From`), never the other way.
#[derive(PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct PromisedDeliveryDate(Date);

impl PickupDate {
    /// For a hub only: `day` is the day its room was taken.
    pub(crate) fn new(day: Date) -> PickupDate {
        PickupDate(day)
    }

    /// The pickup plus transit, then plus the extra days for distance.
    fn promise(&self, transit: Days, extra_days: Days) -> Result<PromisedDeliveryDate, OutOfCalendarError> {
        let PickupDate(day) = self;
        Ok(PromisedDeliveryDate(extra_days.after(transit.after(*day)?)?))
    }
}

impl From<PickupDate> for Date {
    fn from(pickup: PickupDate) -> Date {
        let PickupDate(day) = pickup;
        day
    }
}

impl From<PromisedDeliveryDate> for Date {
    fn from(promised: PromisedDeliveryDate) -> Date {
        let PromisedDeliveryDate(day) = promised;
        day
    }
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;

    #[test]
    fn the_promise_adds_transit_then_extra_days() {
        let promised = PickupDate::new(date!(2025 - 06 - 30)).promise(Days(2), Days(1)).unwrap();
        assert_eq!(Date::from(promised), date!(2025 - 07 - 03));
    }

    #[test]
    fn a_promise_past_the_calendar_is_out_of_calendar() {
        let last = PickupDate::new(date!(9999 - 12 - 31));
        assert_eq!(last.promise(Days(1), Days(0)), Err(OutOfCalendarError));
    }
}
