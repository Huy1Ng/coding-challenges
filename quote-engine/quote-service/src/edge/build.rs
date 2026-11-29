//! `RawOrder` → `Request`: the line parsed and its names looked up. Judges nothing: which miss is a rejection, and in which order, is `quote_core::pricing::Shipment::new`'s; `tests/check_order.rs` shows which reason each gives.

use super::name::Scratch;
use super::places::Places;
use super::raw::{NumberTooLargeError, RawAddress, RawOrder, field};
use quote_core::calendar::OrderDate;
use quote_core::geo::DistrictId;
use quote_core::geo::{End, Ward};
use quote_core::pricing::Request;

/// Every number parsed and every name looked up, whatever the order's date. A number past `u64` stops the run here, so it is never hidden behind a reason.
pub fn request(places: &Places, names: &mut Scratch, raw: &RawOrder) -> Result<Request, NumberTooLargeError> {
    let [weight, l, w, h] = [&raw.weight_g, &raw.length_cm, &raw.width_cm, &raw.height_cm].map(|v| field(v.as_ref()));
    Ok(Request {
        day: OrderDate(raw.created_at),
        from: end(places, names, &raw.from),
        to: end(places, names, &raw.to),
        districts: districts(names, raw.from.district(), raw.to.district()),
        weight: weight?,
        dims: [l?, w?, h?],
    })
}

/// With a district: old format, the province name is a depot and the address names a mapping row. Without: new format, the name is a province and the address names a new address of the mapping.
fn end(places: &Places, names: &mut Scratch, a: &RawAddress) -> End {
    let named = places.province(&a.province, names);
    let ward = match a.district() {
        Some(d) => Ward::OldFormat(named.zip(a.ward()).and_then(|(n, w)| places.old_address(n.depot(), d, w, names))),
        None => Ward::NewFormat(named.zip(a.ward()).and_then(|(n, w)| places.new_address(n.province(), w, names))),
    };
    End { province: named.map(|n| places.depot(n.depot())), ward }
}

/// Both districts, or `None` when either end has none. Equal names get equal ids; ids mean nothing outside this order.
fn districts(names: &mut Scratch, from: Option<&str>, to: Option<&str>) -> Option<(DistrictId, DistrictId)> {
    let (from, to) = (from?, to?);
    Some((DistrictId::new(0), DistrictId::new(if names.same(from, to) { 0 } else { 1 })))
}
