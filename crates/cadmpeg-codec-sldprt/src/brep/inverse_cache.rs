// SPDX-License-Identifier: Apache-2.0
//! Decode-local reuse of exact inverse queries.

use std::cell::RefCell;
use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::units::FinitePoint2;

use super::graph::InverseResolution;

// resource-cap: MAX_KEY_BYTES = N
const MAX_KEY_BYTES: usize = 64 * 1024 * 1024;

struct Memo<V> {
    entries: BTreeMap<Vec<u8>, V>,
    bytes: usize,
}

impl<V> Default for Memo<V> {
    fn default() -> Self {
        Self {
            entries: BTreeMap::new(),
            bytes: 0,
        }
    }
}

impl<V: Copy> Memo<V> {
    fn insert(&mut self, key: Vec<u8>, value: V) {
        if key.len() > MAX_KEY_BYTES {
            return;
        }
        if self.bytes + key.len() > MAX_KEY_BYTES {
            self.entries.clear();
            self.bytes = 0;
        }
        self.bytes += key.len();
        self.entries.insert(key, value);
    }
}

#[derive(Default)]
struct Cache {
    curves: Memo<InverseResolution<f64>>,
    surfaces: Memo<Option<FinitePoint2>>,
}

thread_local! {
    static CACHE: RefCell<Option<Cache>> = const { RefCell::new(None) };
}

pub(crate) struct Scope(Option<Cache>);

impl Scope {
    pub(crate) fn new() -> Self {
        Self(CACHE.with(|cache| cache.replace(Some(Cache::default()))))
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        CACHE.with(|cache| cache.replace(self.0.take()));
    }
}

pub(super) fn key(value: &impl serde::Serialize) -> Option<Vec<u8>> {
    serde_json::to_vec(value).ok()
}

fn reuse<V: Copy>(
    key: Option<Vec<u8>>,
    select: impl Fn(&mut Cache) -> &mut Memo<V>,
    solve: impl FnOnce() -> Result<V, CodecError>,
) -> Result<V, CodecError> {
    let Some(key) = key else {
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

pub(super) fn curve(
    key: Option<Vec<u8>>,
    solve: impl FnOnce() -> Result<InverseResolution<f64>, CodecError>,
) -> Result<InverseResolution<f64>, CodecError> {
    reuse(key, |cache| &mut cache.curves, solve)
}

pub(super) fn surface(
    key: Option<Vec<u8>>,
    solve: impl FnOnce() -> Result<Option<FinitePoint2>, CodecError>,
) -> Result<Option<FinitePoint2>, CodecError> {
    reuse(key, |cache| &mut cache.surfaces, solve)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_queries_skip_the_solver_and_scopes_restore_the_cache() {
        let _scope = Scope::new();
        let key = || Some(vec![1, 2, 3]);
        let expected = InverseResolution::Unique(0.375);
        assert_eq!(curve(key(), || Ok(expected)).unwrap(), expected);
        {
            let _nested = Scope::new();
            assert_eq!(
                curve(key(), || Ok(InverseResolution::NoMatch)).unwrap(),
                InverseResolution::NoMatch
            );
        }
        assert_eq!(
            curve(key(), || panic!("repeated query evaluated")).unwrap(),
            expected
        );
        assert!(surface(key(), || Ok(None)).unwrap().is_none());
        assert!(surface(key(), || panic!("repeated surface evaluated"))
            .unwrap()
            .is_none());
    }
}
