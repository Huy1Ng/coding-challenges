/*! A sequence that cannot be empty: `first` is a field, so no value of the type lacks one. The fields are public because there is nothing to guard: whatever builds it, the rule holds.
 */

#[derive(PartialEq, Eq, Debug)]
pub struct NonEmpty<T> {
    pub first: T,
    pub rest: Vec<T>,
}

impl<T> NonEmpty<T> {
    /// Exactly one value.
    pub fn new(first: T) -> NonEmpty<T> {
        NonEmpty { first, rest: Vec::new() }
    }

    /// The values in their order; `None` when there are none. The caller says what an empty one means.
    pub fn from_vec(values: Vec<T>) -> Option<NonEmpty<T>> {
        let mut values = values.into_iter();
        let first = values.next()?;
        Some(NonEmpty { first, rest: values.collect() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_not_a_sequence() {
        assert_eq!(NonEmpty::<u8>::from_vec(vec![]), None);
    }

    #[test]
    fn the_values_keep_their_order() {
        assert_eq!(NonEmpty::from_vec(vec![1]), Some(NonEmpty::new(1)));
        assert_eq!(NonEmpty::from_vec(vec![3, 1, 2]), Some(NonEmpty { first: 3, rest: vec![1, 2] }));
    }
}
