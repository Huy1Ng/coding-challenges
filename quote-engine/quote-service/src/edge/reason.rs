//! The spelling of each reason (spec 2.7). Which reason an order gets is the core's (`quote_core::Rejection`).

use quote_core::Rejection;

pub fn as_str(r: Rejection) -> &'static str {
    match r {
        Rejection::NoPriceBoard => "NO_PRICE_BOARD",
        Rejection::UnknownProvince => "UNKNOWN_PROVINCE",
        Rejection::MissingDistrict => "MISSING_DISTRICT",
        Rejection::BadWeight => "BAD_WEIGHT",
        Rejection::BadDimensions => "BAD_DIMENSIONS",
        Rejection::UnknownWard => "UNKNOWN_WARD",
        Rejection::UnknownNewAddress => "UNKNOWN_NEW_ADDRESS",
        Rejection::NoRoute => "NO_ROUTE",
        Rejection::TooHeavy => "TOO_HEAVY",
    }
}
