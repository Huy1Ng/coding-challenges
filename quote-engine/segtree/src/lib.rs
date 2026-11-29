/*! A max segment tree over `u64` that grows at the end. One search: the first index at or after `from` whose value is at least `x`, in O(log n). Point updates in O(log n), appends in amortised O(1) plus the update.

Iterative, over one `Vec`: node `i` has children `2i` and `2i + 1`, the leaves sit at `cap..2 * cap`, and each node holds the largest leaf below it. Leaves past `len` hold 0, and the search asks for at least 1, so they never match.
*/
#![forbid(unsafe_code)]

use std::num::NonZeroU64;

#[derive(Clone, Debug)]
pub struct MaxTree {
    len: usize,
    nodes: Vec<u64>, // `2 * cap` entries; `nodes[0]` is unused
}

impl Default for MaxTree {
    fn default() -> Self {
        MaxTree { len: 0, nodes: vec![0; 2] }
    }
}

impl MaxTree {
    /// The number of values pushed.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn cap(&self) -> usize {
        self.nodes.len() / 2
    }

    /// Appends `value` at index `len`. Doubles the leaves when they are full.
    pub fn push(&mut self, value: u64) {
        if self.len == self.cap() {
            self.grow();
        }
        self.len += 1;
        self.set(self.len - 1, value);
    }

    /// The value at `i`. An `i` past `len` is a bug, and panics.
    pub fn get(&self, i: usize) -> u64 {
        assert!(i < self.len, "index {i} past the {} values", self.len);
        self.nodes[self.cap() + i]
    }

    /// Replaces the value at `i`. An `i` past `len` is a bug, and panics.
    pub fn set(&mut self, i: usize, value: u64) {
        assert!(i < self.len, "index {i} past the {} values", self.len);
        let mut node = self.cap() + i;
        self.nodes[node] = value;
        while node > 1 {
            node /= 2;
            self.nodes[node] = self.nodes[2 * node].max(self.nodes[2 * node + 1]);
        }
    }

    /// The first index at or after `from` whose value is at least `x`; `None` when there is none.
    pub fn first_at_least(&self, from: usize, x: NonZeroU64) -> Option<usize> {
        if from >= self.len {
            return None;
        }
        let (cap, x) = (self.cap(), x.get());
        let mut node = cap + from;
        loop {
            // Climb while `node` is a left child: its parent covers the same first leaf, and more to the right.
            while node.is_multiple_of(2) {
                node /= 2;
            }
            if self.nodes[node] >= x {
                // The answer is below `node`: go down, left whenever the left child has one.
                while node < cap {
                    node *= 2;
                    if self.nodes[node] < x {
                        node += 1;
                    }
                }
                return Some(node - cap); // below `len`: leaves past it hold 0
            }
            node += 1;
            if node.is_power_of_two() {
                return None; // stepped past the last leaf
            }
        }
    }

    /// Doubles the leaves, keeping the values, and rebuilds the nodes above them.
    fn grow(&mut self) {
        let cap = self.cap();
        let mut nodes = vec![0; 4 * cap];
        nodes[2 * cap..2 * cap + cap].copy_from_slice(&self.nodes[cap..2 * cap]);
        for node in (1..2 * cap).rev() {
            nodes[node] = nodes[2 * node].max(nodes[2 * node + 1]);
        }
        self.nodes = nodes;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn at_least(x: u64) -> NonZeroU64 {
        NonZeroU64::new(x).unwrap()
    }

    #[test]
    fn finds_the_first_index_with_enough() {
        let mut t = MaxTree::default();
        for v in [3, 0, 7, 2, 7] {
            t.push(v);
        }
        assert_eq!(t.first_at_least(0, at_least(5)), Some(2));
        assert_eq!(t.first_at_least(3, at_least(5)), Some(4));
        assert_eq!(t.first_at_least(0, at_least(8)), None);
        assert_eq!(t.first_at_least(5, at_least(1)), None); // past the end
        t.set(2, 1);
        assert_eq!(t.first_at_least(0, at_least(5)), Some(4));
    }

    #[derive(Clone, Debug)]
    enum Op {
        Push(u64),
        Set(usize, u64),
        Find(usize, u64),
    }

    fn op() -> impl Strategy<Value = Op> {
        let small = 0..20u64; // few distinct values, so searches hit and miss often
        prop_oneof![
            small.clone().prop_map(Op::Push),
            (any::<usize>(), small.clone()).prop_map(|(i, v)| Op::Set(i, v)),
            (any::<usize>(), 1..21u64).prop_map(|(i, x)| Op::Find(i, x)),
        ]
    }

    proptest! {
        /// The tree answers as a scan over a plain `Vec` would, through pushes that grow it and updates anywhere.
        #[test]
        fn equals_a_linear_scan(ops in prop::collection::vec(op(), 1..300)) {
            let (mut tree, mut plain) = (MaxTree::default(), Vec::new());
            for op in ops {
                match op {
                    Op::Push(v) => {
                        tree.push(v);
                        plain.push(v);
                    }
                    Op::Set(i, v) if !plain.is_empty() => {
                        let i = i % plain.len();
                        tree.set(i, v);
                        plain[i] = v;
                    }
                    Op::Set(..) => {}
                    Op::Find(from, x) => {
                        let from = from % (plain.len() + 2); // sometimes past the end
                        let scan = plain.iter().enumerate().skip(from).find(|&(_, &v)| v >= x).map(|(i, _)| i);
                        prop_assert_eq!(tree.first_at_least(from, at_least(x)), scan);
                    }
                }
                prop_assert_eq!(tree.len(), plain.len());
            }
        }
    }
}
