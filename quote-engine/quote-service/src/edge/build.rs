//! `RawOrder` → the order's `Terms` and `Shipment`. The input checks run in the spec's order because each one takes the previous one's result (`checks`); `tests/check_order.rs` shows which reason each gives.

use super::checks::{dated, located, measured, resolved};
use super::gazetteer::Gazetteer;
use super::raw::RawOrder;
use quote_core::calendar::{Calendar, Terms};
use quote_core::geo::Geo;
use quote_core::outcome::Reason;
use quote_core::pricing::Shipment;

pub fn shipment(calendar: &Calendar, gaz: &Gazetteer, geo: &Geo, raw: &RawOrder) -> Result<(Terms, Shipment), Reason> {
    let dated = dated(calendar, raw)?;
    let located = located(gaz, dated)?;
    let measured = measured(located)?;
    resolved(gaz, geo, measured)
}
