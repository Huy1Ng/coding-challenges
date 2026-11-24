//! What is shipped. A `Parcel` proves a positive weight and either all three
//! dimensions or none.

use std::num::NonZeroU64;

use super::units::Grams;

/// cm³ per gram of volume weight (spec 2.2 step 2).
const VOLUMETRIC_DIVISOR: u128 = 5;

#[derive(Clone, Copy, Debug)]
pub struct Parcel {
    weight: NonZeroU64,
    dims: Option<Dims>,
}

/// Length, width and height in cm, all positive.
#[derive(Clone, Copy, Debug)]
pub struct Dims([NonZeroU64; 3]);

impl Parcel {
    pub fn new(weight: NonZeroU64, dims: Option<Dims>) -> Self {
        Parcel { weight, dims }
    }

    /// The larger of actual and volume weight. Saturates instead of overflowing,
    /// so an absurd parcel is simply too heavy.
    pub fn chargeable(&self) -> Grams {
        let weight = Grams(self.weight.get());
        self.dims.map_or(weight, |d| weight.max(d.volume_g()))
    }
}

impl Dims {
    pub fn new(l: NonZeroU64, w: NonZeroU64, h: NonZeroU64) -> Self {
        Dims([l, w, h])
    }

    /// l × w × h / 5, rounded up.
    fn volume_g(&self) -> Grams {
        let [l, w, h] = self.0.map(|x| u128::from(x.get()));
        let cm3 = l.checked_mul(w).and_then(|lw| lw.checked_mul(h)).unwrap_or(u128::MAX);
        Grams(u64::try_from(cm3.div_ceil(VOLUMETRIC_DIVISOR)).unwrap_or(u64::MAX))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(x: u64) -> NonZeroU64 {
        NonZeroU64::new(x).unwrap()
    }

    #[test]
    fn chargeable_is_the_larger_weight() {
        assert_eq!(Parcel::new(n(800), Some(Dims::new(n(30), n(20), n(20)))).chargeable(), Grams(2400));
        assert_eq!(Parcel::new(n(800), Some(Dims::new(n(1), n(1), n(6)))).chargeable(), Grams(800));
        assert_eq!(Dims::new(n(1), n(1), n(6)).volume_g(), Grams(2)); // 6 / 5 rounds up
        assert_eq!(Parcel::new(n(1500), None).chargeable(), Grams(1500));
        let huge = n(u64::MAX);
        assert_eq!(Parcel::new(n(1), Some(Dims::new(huge, huge, huge))).chargeable(), Grams(u64::MAX));
    }
}
