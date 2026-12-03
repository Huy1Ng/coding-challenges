/*! `Geo`'s tables, in two types. A `TableBuilder` only takes rows: `insert` or `insert_or_first`, then `finish`. A `Table` only answers: by key (the lookups that can miss) or by id (cannot miss). Builders build, consumers consume; private to `geo`, so no id exists without its row.
 */

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;
use std::marker::PhantomData;
use std::ops::Index;

/// An id that indexes one `Table`: the row's position. Only `TableBuilder` calls `new`.
pub(super) trait Id: Copy {
    fn new(i: usize) -> Self;
    fn index(self) -> usize;
}

/// `insert` found the key already there: provinces.json names a province twice.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct DuplicatedRowError;

/// Takes rows, each under a key, and nothing else. Becomes a `Table` by `finish`.
pub(super) struct TableBuilder<K, I, T> {
    index: HashMap<K, I>,
    rows: Vec<T>,
}

impl<K: Hash + Eq, I: Id, T> TableBuilder<K, I, T> {
    pub(super) fn new() -> Self {
        TableBuilder { index: HashMap::new(), rows: Vec::new() }
    }

    /// Adds the row `row` makes from its new id, under `key`, a key the table must not hold yet.
    pub(super) fn insert(&mut self, key: K, row: impl FnOnce(I) -> T) -> Result<I, DuplicatedRowError> {
        if self.index.contains_key(&key) {
            return Err(DuplicatedRowError);
        }
        Ok(self.insert_or_first(key, row))
    }

    /// The id holding `key`: an earlier row's if there is one (the first row for a key wins: the spec's mapping is a function, so several old wards become one new ward), else a new row's, made by `row`.
    pub(super) fn insert_or_first(&mut self, key: K, row: impl FnOnce(I) -> T) -> I {
        if let Some(&id) = self.index.get(&key) {
            return id;
        }
        let id = I::new(self.rows.len());
        self.rows.push(row(id));
        self.index.insert(key, id);
        id
    }

    pub(super) fn finish(self) -> Table<K, I, T> {
        let TableBuilder { index, rows } = self;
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
