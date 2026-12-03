/*! The core's own data structures. Each knows nothing of orders, dates or the spec: only `std`, and nothing from the rest of this crate. A crate would enforce that; here the rule is this line.

`NonEmpty`: a sequence with at least one value. `StepFunction`: a value at every key, each in force from its key until the next. `MaxTree` (`segtree`): the first index from `i` with a value at least `x`, in O(log n).
*/

pub mod nonempty;
pub mod segtree;
pub mod step_function;

pub use nonempty::NonEmpty;
pub use segtree::MaxTree;
pub use step_function::{DuplicatedKeyError, StepFunction};
