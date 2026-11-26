//! `RawOrder` → the order's `Terms` and `Shipment`. The input checks run in the spec's order because each one takes the previous one's result (`checks`); `tests/check_order.rs` shows which reason each gives.

use super::checks::{dated, located, measured, resolved};
use super::name::Scratch;
use super::places::Places;
use super::raw::RawOrder;
use super::reason::Reason;
use quote_core::calendar::Timeline;
use quote_core::edition::Edition;
use quote_core::geo::Geo;
use quote_core::pricing::Shipment;
use quote_core::rules::{Rules, Terms};

pub fn shipment(
    rules: &Rules,
    editions: &Timeline<Edition>,
    places: &Places,
    names: &mut Scratch,
    geo: &Geo,
    raw: &RawOrder,
) -> Result<(Terms, Shipment), Reason> {
    let dated = dated(rules, editions, raw)?;
    let located = located(places, names, dated)?;
    let measured = measured(located)?;
    resolved(places, names, geo, measured)
}
