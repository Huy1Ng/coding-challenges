//! Why an order is rejected: all nine reasons. The core produces three (`Rejection`), the edge checks the other six. What an order gets is `Result<Booking, Reason>`: a rejection is a business answer in the `Err` slot, so `?` short-circuits the checks.

use quote_core::Rejection;

/// All nine reasons, in spec check order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reason {
    NoPriceBoard,
    UnknownProvince,
    MissingDistrict,
    BadWeight,
    BadDimensions,
    UnknownWard,
    UnknownNewAddress,
    NoRoute,
    TooHeavy,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Reason::NoPriceBoard => "NO_PRICE_BOARD",
            Reason::UnknownProvince => "UNKNOWN_PROVINCE",
            Reason::MissingDistrict => "MISSING_DISTRICT",
            Reason::BadWeight => "BAD_WEIGHT",
            Reason::BadDimensions => "BAD_DIMENSIONS",
            Reason::UnknownWard => "UNKNOWN_WARD",
            Reason::UnknownNewAddress => "UNKNOWN_NEW_ADDRESS",
            Reason::NoRoute => "NO_ROUTE",
            Reason::TooHeavy => "TOO_HEAVY",
        }
    }
}

impl From<Rejection> for Reason {
    fn from(r: Rejection) -> Reason {
        match r {
            Rejection::NoPriceBoard => Reason::NoPriceBoard,
            Rejection::NoRoute => Reason::NoRoute,
            Rejection::TooHeavy => Reason::TooHeavy,
        }
    }
}
