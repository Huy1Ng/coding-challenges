/*! A step function: a value at every key, each in force from its key until the next; before the first key, the first value. It is never empty, so `at` never misses: no key query, only "the value in force here".
 */

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::mem;

#[derive(Debug)]
pub struct StepFunction<K, V> {
    first: (K, V),        // the smallest key
    rest: BTreeMap<K, V>, // keys after first's
}

/// A key given twice: neither value may replace the other.
#[derive(PartialEq, Eq, Debug)]
pub struct DuplicatedKeyError<K>(pub K);

impl<K: Ord + Copy, V> StepFunction<K, V> {
    /// One value, in force at every key.
    pub fn new(key: K, value: V) -> StepFunction<K, V> {
        StepFunction { first: (key, value), rest: BTreeMap::new() }
    }

    /// `value` from `key` on, until the next key. Keys come in any order: one before the first becomes the first.
    pub fn insert(&mut self, key: K, value: V) -> Result<(), DuplicatedKeyError<K>> {
        let StepFunction { first, rest } = self;
        let (first_key, _) = first;
        let (key, value) = match key.cmp(first_key) {
            Ordering::Equal => return Err(DuplicatedKeyError(key)),
            Ordering::Less => mem::replace(first, (key, value)), // the earlier one starts; the other is a step
            Ordering::Greater => (key, value),
        };
        match rest.entry(key) {
            Entry::Occupied(_) => Err(DuplicatedKeyError(key)),
            Entry::Vacant(e) => {
                e.insert(value);
                Ok(())
            }
        }
    }

    /// The first key: where the first value starts.
    pub fn first_key(&self) -> K {
        let (key, _) = &self.first;
        *key
    }

    /// The value in force at `key`: the latest on or before it; before every key, the first.
    pub fn at(&self, key: K) -> &V {
        let StepFunction { first, rest } = self;
        let (_, first) = first;
        rest.range(..=key).next_back().map_or(first, |(_, value)| value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_value_in_force_is_the_latest_on_or_before_the_key() {
        let mut steps = StepFunction::new(30, 'c');
        steps.insert(10, 'a').unwrap(); // before the first: becomes the first
        steps.insert(20, 'b').unwrap();
        assert_eq!(steps.first_key(), 10);
        assert_eq!(steps.at(0), &'a', "before every key: the first");
        assert_eq!(steps.at(10), &'a');
        assert_eq!(steps.at(19), &'a');
        assert_eq!(steps.at(20), &'b');
        assert_eq!(steps.at(30), &'c');
        assert_eq!(steps.at(99), &'c');
    }

    #[test]
    fn a_key_twice_is_refused() {
        let mut steps = StepFunction::new(10, 'a');
        assert_eq!(steps.insert(10, 'b'), Err(DuplicatedKeyError(10)), "the first's key");
        steps.insert(20, 'b').unwrap();
        assert_eq!(steps.insert(20, 'c'), Err(DuplicatedKeyError(20)), "a later key");
        steps.insert(5, 'z').unwrap();
        assert_eq!(steps.insert(10, 'c'), Err(DuplicatedKeyError(10)), "the old first, moved to the steps");
        assert_eq!(steps.at(10), &'a');
    }
}
