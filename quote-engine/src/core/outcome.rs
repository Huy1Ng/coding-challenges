//! What an order gets: a quote or a rejection with its reason.

use super::Rejection;
use super::dispatch::Quote;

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

#[derive(Clone, Copy, Debug)]
pub enum Outcome {
    Quoted(Quote),
    Rejected(Reason),
}
