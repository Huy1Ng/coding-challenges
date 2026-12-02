//! `RawOrder` → `Order`: the order without its id, its numbers' errors raised. Looks nothing up and judges nothing: what a name means, which miss is a rejection, and in which order, is `quote_core::pricing::check`'s; `tests/check_order.rs` shows which reason each gives.

use crate::raw::{NumberTooLargeError, RawOrder};
use quote_core::pricing::Order;

/// A number past `u64` stops the run here, so it is never hidden behind a reason.
pub fn order(raw: RawOrder) -> Result<Order, NumberTooLargeError> {
    let RawOrder { created_at, from, to, weight_g, length_cm, width_cm, height_cm, .. } = raw;
    Ok(Order { created_at, from, to, weight: weight_g?, dims: [length_cm?, width_cm?, height_cm?] })
}
