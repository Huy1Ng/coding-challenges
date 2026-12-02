/*! `Geo`'s tables, in two types. A `TableBuilder` only takes rows: `insert`, then `finish`. A `Table` only answers: by key (the lookups that can miss) or by id (cannot miss). Builders build, consumers consume; private to `geo`, so no id exists without its row.
 */

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;
use std::marker::PhantomData;
use std::num::TryFromIntError;
use std::ops::Index;

/// An id that indexes one `Table`. Only `TableBuilder::insert` calls `new`.
pub(super) trait Id: Copy {
    /// Fails past the last id the type's width holds.
    fn new(i: usize) -> Result<Self, TryFromIntError>;
    fn index(self) -> usize;
}

/// What a builder does with a key it already holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum OnDuplicate {
    /// A second row of the key is an error: provinces.json names each province once.
    Refuse,
    /// The first row stands, and the second gets its id: the spec's mapping is a function, the first row for a key wins (several old wards become one new ward).
    KeepFirst,
}

/// Why a builder took no row. The load stops; the table's name says where.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum InsertError {
    DuplicatedRow(&'static str),
    TooManyRows(&'static str),
}

/// Takes rows, each under a key, and nothing else. Becomes a `Table` by `finish`.
pub(super) struct TableBuilder<K, I, T> {
    name: &'static str,
    on_duplicate: OnDuplicate,
    index: HashMap<K, I>,
    rows: Vec<T>,
}

impl<K: Hash + Eq, I: Id, T> TableBuilder<K, I, T> {
    pub(super) fn new(name: &'static str, on_duplicate: OnDuplicate) -> Self {
        TableBuilder { name, on_duplicate, index: HashMap::new(), rows: Vec::new() }
    }

    /// Adds the row `row` makes from its new id, under `key`: the only way to mint an id. Returns the id now holding `key`, which under `KeepFirst` may be an earlier row's.
    pub(super) fn insert(&mut self, key: K, row: impl FnOnce(I) -> T) -> Result<I, InsertError> {
        if let Some(&id) = self.index.get(&key) {
            return match self.on_duplicate {
                OnDuplicate::Refuse => Err(InsertError::DuplicatedRow(self.name)),
                OnDuplicate::KeepFirst => Ok(id),
            };
        }
        let id = I::new(self.rows.len()).map_err(|_| InsertError::TooManyRows(self.name))?;
        self.rows.push(row(id));
        self.index.insert(key, id);
        Ok(id)
    }

    pub(super) fn finish(self) -> Table<K, I, T> {
        let TableBuilder { index, rows, .. } = self;
        Table { index, rows, id: PhantomData }
    }
}

/// A finished table: read-only. By key, the row or nothing; by id, the row.
pub(super) struct Table<K, I, T> {
    index: HashMap<K, I>,
    rows: Vec<T>,
    id: PhantomData<fn() -> I>, // the id type `Index` takes
}

impl<K: Hash + Eq, I: Id, T> Table<K, I, T> {
    /// The row under `key`; `None` when no row has it.
    pub(super) fn get<Q>(&self, key: &Q) -> Option<&T>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.index.get(key).map(|&id| &self.rows[id.index()])
    }

    /// Every row, in id order.
    pub(super) fn rows(&self) -> &[T] {
        &self.rows
    }
}

/// By an id this table minted: cannot miss. An id from another `Geo` is a bug, and panics.
impl<K, I: Id, T> Index<I> for Table<K, I, T> {
    type Output = T;
    fn index(&self, id: I) -> &T {
        &self.rows[id.index()]
    }
}
