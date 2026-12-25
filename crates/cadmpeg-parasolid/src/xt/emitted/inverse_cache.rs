// SPDX-License-Identifier: Apache-2.0
//! Decode-local reuse of exact inverse queries.

use std::cell::RefCell;
use std::collections::HashMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3};

use super::project::InverseResolution;
use super::replay_solves::CompactInputKey;

// resource-cap: MAX_KEY_BYTES = N
const MAX_KEY_BYTES: usize = 64 * 1024 * 1024;

struct Memo<V> {
    entries: HashMap<CompactInputKey, V, FastBuildHasher>,
    bytes: usize,
}

impl<V> Default for Memo<V> {
    fn default() -> Self {
        Self {
            entries: HashMap::with_hasher(FastBuildHasher::default()),
            bytes: 0,
        }
    }
}

impl<V: Copy> Memo<V> {
    fn insert(&mut self, key: CompactInputKey, value: V) {
        let entry_bytes = std::mem::size_of::<(CompactInputKey, V)>();
        if entry_bytes > MAX_KEY_BYTES {
            return;
        }
        if self.bytes + entry_bytes > MAX_KEY_BYTES {
            self.entries.clear();
            self.bytes = 0;
        }
        if self.entries.insert(key, value).is_none() {
            self.bytes += entry_bytes;
        }
    }
}

#[derive(Default)]
struct Cache {
    curves: Memo<InverseResolution<f64>>,
    surfaces: Memo<Option<FinitePoint2>>,
    surfaces_with_point: Memo<Option<(FinitePoint2, FinitePoint3)>>,
}

thread_local! {
    static CACHE: RefCell<Option<Cache>> = const { RefCell::new(None) };
}

/// The inverse cache of one decode. Dropping the scope restores the cache
/// that was current when it opened.
pub struct Scope(Option<Cache>);

impl Scope {
    /// Open an empty cache for the current thread.
    #[must_use]
    pub fn new() -> Self {
        Self(CACHE.with(|cache| cache.replace(Some(Cache::default()))))
    }
}

impl Default for Scope {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        CACHE.with(|cache| cache.replace(self.0.take()));
    }
}

/// Whether the decode on the current thread holds a cache.
pub(crate) fn active() -> bool {
    CACHE.with(|cache| cache.borrow().is_some())
}

/// The result of `solve`, reused from an earlier query with the same compact
/// key. `key` runs only on a thread whose decode holds a cache, so a query
/// elsewhere does not digest its inputs.
fn reuse<V: Copy>(
    key: impl FnOnce() -> Option<CompactInputKey>,
    select: impl Fn(&mut Cache) -> &mut Memo<V>,
    solve: impl FnOnce() -> Result<V, CodecError>,
) -> Result<V, CodecError> {
    let Some(key) = active().then(key).flatten() else {
        return solve();
    };
    let hit = CACHE.with(|cache| {
        cache
            .borrow_mut()
            .as_mut()
            .and_then(|cache| select(cache).entries.get(&key).copied())
    });
    if let Some(value) = hit {
        return Ok(value);
    }
    let value = solve()?;
    CACHE.with(|cache| {
        if let Some(cache) = cache.borrow_mut().as_mut() {
            select(cache).insert(key, value);
        }
    });
    Ok(value)
}

pub(crate) fn curve(
    key: impl FnOnce() -> Option<CompactInputKey>,
    solve: impl FnOnce() -> Result<InverseResolution<f64>, CodecError>,
) -> Result<InverseResolution<f64>, CodecError> {
    reuse(key, |cache| &mut cache.curves, solve)
}

pub(crate) fn surface(
    key: impl FnOnce() -> Option<CompactInputKey>,
    solve: impl FnOnce() -> Result<Option<FinitePoint2>, CodecError>,
) -> Result<Option<FinitePoint2>, CodecError> {
    reuse(key, |cache| &mut cache.surfaces, solve)
}

pub(crate) fn surface_and_point(
    key: impl FnOnce() -> Option<CompactInputKey>,
    solve: impl FnOnce() -> Result<Option<(FinitePoint2, FinitePoint3)>, CodecError>,
) -> Result<Option<(FinitePoint2, FinitePoint3)>, CodecError> {
    reuse(key, |cache| &mut cache.surfaces_with_point, solve)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_key(words: &[u64]) -> Option<CompactInputKey> {
        use crate::xt::emitted::replay_solves::KeySink;
        let mut key = CompactInputKey::default();
        key.add(words.iter().copied())?;
        Some(key)
    }

    #[test]
    fn repeated_queries_skip_the_solver_and_scopes_restore_the_cache() {
        let _scope = Scope::new();
        let key = || test_key(&[1, 2, 3]);
        let expected = InverseResolution::Unique(0.375);
        assert_eq!(curve(key, || Ok(expected)).unwrap(), expected);
        {
            let _nested = Scope::new();
            assert_eq!(
                curve(key, || Ok(InverseResolution::NoMatch)).unwrap(),
                InverseResolution::NoMatch
            );
        }
        assert_eq!(
            curve(key, || panic!("repeated query evaluated")).unwrap(),
            expected
        );
        assert!(surface(key, || Ok(None)).unwrap().is_none());
        assert!(surface(key, || panic!("repeated surface evaluated"))
            .unwrap()
            .is_none());
        assert!(surface_and_point(key, || Ok(None)).unwrap().is_none());
        assert!(
            surface_and_point(key, || panic!("repeated surface+point evaluated"))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_thread_without_a_cache_builds_no_key() {
        let expected = InverseResolution::Unique(0.5);
        assert_eq!(
            curve(|| panic!("key built without a cache"), || Ok(expected)).unwrap(),
            expected
        );
        assert!(surface(|| panic!("key built without a cache"), || Ok(None))
            .unwrap()
            .is_none());
        assert!(
            surface_and_point(|| panic!("key built without a cache"), || Ok(None))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn compact_keys_distinguish_signed_zero_and_framing() {
        assert_eq!(
            test_key(&[0.5_f64.to_bits(), 1, 2]),
            test_key(&[0.5_f64.to_bits(), 1, 2])
        );
        assert_ne!(
            test_key(&[0.0_f64.to_bits()]),
            test_key(&[(-0.0_f64).to_bits()])
        );
        assert_ne!(test_key(&[1, 1, 0]), test_key(&[2, 1, 0]));
    }
}
