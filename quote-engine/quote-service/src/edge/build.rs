//! `RawOrder` → `Request`: the line parsed and its names normalised. Looks nothing up and judges nothing: what a name means, which miss is a rejection, and in which order, is `quote_core::pricing::Shipment::new`'s; `tests/check_order.rs` shows which reason each gives.

use super::raw::{NumberTooLargeError, RawAddress, RawOrder, field};
use quote_core::calendar::OrderDate;
use quote_core::geo::Address;
use quote_core::pricing::Request;
use quote_utils::name::NormalizedName;

/// Every number parsed and every name normalised, whatever the order's date. A number past `u64` stops the run here, so it is never hidden behind a reason.
pub fn request(raw: &RawOrder) -> Result<Request, NumberTooLargeError> {
    let [weight, l, w, h] = [&raw.weight_g, &raw.length_cm, &raw.width_cm, &raw.height_cm].map(|v| field(v.as_ref()));
    Ok(Request {
        day: OrderDate(raw.created_at),
        from: address(&raw.from),
        to: address(&raw.to),
        weight: weight?,
        dims: [l?, w?, h?],
    })
}

/// One end, its names normalised (spec 2.2). Absent and empty are both `None` (`RawAddress`).
fn address(raw: &RawAddress) -> Address {
    Address {
        province: NormalizedName::from(&*raw.province),
        district: raw.district().map(NormalizedName::from),
        ward: raw.ward().map(NormalizedName::from),
    }
}
