//! `RawOrder` → the order's `Terms` and `Shipment`. The input checks run in the spec's order because each one takes the previous one's result (`checks`); `tests/check_order.rs` shows which reason each gives.

pub use super::checks::NotBuilt;
use super::checks::{dated, located, measured, resolved};
use super::name::Scratch;
use super::places::Places;
use super::raw::RawOrder;
use quote_core::calendar::Schedule;
use quote_core::edition::Edition;
use quote_core::geo::Geo;
use quote_core::pricing::Shipment;
use quote_core::rules::{Rulebook, Terms};

pub fn shipment(
    rulebook: &Rulebook,
    editions: &Schedule<Edition>,
    places: &Places,
    names: &mut Scratch,
    geo: &Geo,
    raw: &RawOrder,
) -> Result<(Terms, Shipment), NotBuilt> {
    let dated = dated(rulebook, editions, raw)?;
    let located = located(places, names, dated)?;
    let measured = measured(located)?;
    Ok(resolved(places, names, geo, measured)?)
}
