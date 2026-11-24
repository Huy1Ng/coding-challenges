//! Units as newtypes: a plain integer at runtime, a meaning at compile time.
//!
//! A unit says what a number counts, not that it is valid: `Grams(0)` is a fine
//! amount of free room. Proofs such as "a positive weight" live in the types that
//! need them (`Parcel`).
//!
//! Money saturates instead of overflowing. Only an absurd parcel gets near
//! `u64::MAX` dong, and TOO_HEAVY rejects it right after pricing, so a
//! saturated amount is never printed.

use std::fmt;
use std::ops::{Add, Mul};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Grams(pub u64);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Km(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Dong(pub u64);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Percent(pub u32);

impl Add for Grams {
    type Output = Grams;
    fn add(self, g: Grams) -> Grams {
        Grams(self.0 + g.0)
    }
}

impl Add for Km {
    type Output = Km;
    fn add(self, k: Km) -> Km {
        Km(self.0 + k.0)
    }
}

impl Add for Dong {
    type Output = Dong;
    fn add(self, d: Dong) -> Dong {
        Dong(self.0.saturating_add(d.0))
    }
}

/// A fee times a count of blocks.
impl Mul<u64> for Dong {
    type Output = Dong;
    fn mul(self, n: u64) -> Dong {
        Dong(self.0.saturating_mul(n))
    }
}

/// A share of an amount, rounded down to a whole dong.
impl Mul<Percent> for Dong {
    type Output = Dong;
    fn mul(self, p: Percent) -> Dong {
        let share = u128::from(self.0) * u128::from(p.0) / 100;
        Dong(u64::try_from(share).unwrap_or(u64::MAX))
    }
}

/// An amount that went through rounding. The field is private and only
/// `round_half_up` makes one, so code that takes a `Rounded<M>` cannot be
/// handed an unrounded value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rounded<M>(M);

impl<M: Copy> Rounded<M> {
    pub fn get(self) -> M {
        self.0
    }
}

impl Dong {
    /// To the nearest multiple of `step`, half up. `step` must be positive.
    pub fn round_half_up(self, step: Dong) -> Rounded<Dong> {
        Rounded(Dong(self.0.saturating_add(step.0 / 2) / step.0 * step.0))
    }
}

macro_rules! display_inner {
    ($($t:ty),*) => { $(impl fmt::Display for $t {
        fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { self.0.fmt(f) }
    })* };
}
display_inner!(Grams, Km, Dong, Percent);

impl<M: fmt::Display> fmt::Display for Rounded<M> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.fmt(f)
    }
}
