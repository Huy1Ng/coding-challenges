//! The spelling of each reason (spec 2.7). Which reason an order gets is the core's (`quote_core::Rejection`).

use quote_core::{InputRejection, Rejection};

pub fn as_str(r: Rejection) -> &'static str {
    match r {
        Rejection::NoPriceBoard => "NO_PRICE_BOARD",
        Rejection::Input(InputRejection::UnknownProvince) => "UNKNOWN_PROVINCE",
        Rejection::Input(InputRejection::MissingDistrict) => "MISSING_DISTRICT",
        Rejection::Input(InputRejection::BadWeight) => "BAD_WEIGHT",
        Rejection::Input(InputRejection::BadDimensions) => "BAD_DIMENSIONS",
        Rejection::Input(InputRejection::UnknownWard) => "UNKNOWN_WARD",
        Rejection::Input(InputRejection::UnknownNewAddress) => "UNKNOWN_NEW_ADDRESS",
        Rejection::NoRoute => "NO_ROUTE",
        Rejection::TooHeavy => "TOO_HEAVY",
    }
}
