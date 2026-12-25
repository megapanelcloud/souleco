//! What waits for a later task and must still be at hand when the plugin stops: the server
//! drops the tasks then.

use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::core::util::lock;

/// Every entry is taken by its task; this only bounds a list whose tasks do not run.
const MOST: usize = 1 << 16;

/// Entries in the order they came, each to be taken once.
pub struct Kept<T> {
    entries: Mutex<(u64, BTreeMap<u64, T>)>,
}

impl<T> Default for Kept<T> {
    fn default() -> Kept<T> {
        Kept { entries: Mutex::new((0, BTreeMap::new())) }
    }
}

impl<T> Kept<T> {
    /// Keeps an entry; the number takes it back.
    pub fn keep(&self, entry: T) -> u64 {
        let mut entries = lock(&self.entries);
        let (next, map) = &mut *entries;
        if map.len() >= MOST {
            map.pop_first();
        }
        *next += 1;
        map.insert(*next, entry);
        *next
    }

    /// The entry, unless it was taken already.
    pub fn take(&self, id: u64) -> Option<T> {
        lock(&self.entries).1.remove(&id)
    }

    /// Takes everything still here, the oldest first.
    pub fn rest(&self) -> Vec<T> {
        std::mem::take(&mut lock(&self.entries).1).into_values().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_entry_is_taken_exactly_once() {
        let kept = Kept::default();
        let (a, _, c) = (kept.keep("a"), kept.keep("b"), kept.keep("c"));
        assert_eq!(kept.take(a), Some("a"));
        assert_eq!(kept.take(a), None);
        assert_eq!(kept.rest(), ["b", "c"]);
        assert_eq!(kept.take(c), None);
        assert!(kept.rest().is_empty());
    }
}
