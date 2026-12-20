// SPDX-License-Identifier: Apache-2.0
//! Decode-local reuse of exact inverse queries.

use std::cell::RefCell;
use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::units::FinitePoint2;
use serde::ser::{self, Serialize};
use serde_json::Error;

use super::project::InverseResolution;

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

/// The key of `value`: its serde data model written as raw little-endian
/// bits, so two values of one type have equal keys exactly when their
/// serialized data are equal.
pub(crate) fn key(value: &impl Serialize) -> Option<Vec<u8>> {
    let mut bits = Bits(Vec::new());
    value.serialize(&mut bits).ok()?;
    Some(bits.0)
}

const END: u8 = 0;
const ELEMENT: u8 = 1;
const SKIPPED: u8 = 2;

struct Bits(Vec<u8>);

impl Bits {
    fn put(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    fn sized(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let len = u64::try_from(bytes.len()).map_err(ser::Error::custom)?;
        self.put(&len.to_le_bytes());
        self.put(bytes);
        Ok(())
    }

    fn element(&mut self, value: &(impl Serialize + ?Sized)) -> Result<(), Error> {
        self.0.push(ELEMENT);
        value.serialize(self)
    }
}

impl ser::Serializer for &mut Bits {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = Self;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = Self;
    type SerializeStruct = Self;
    type SerializeStructVariant = Self;

    fn serialize_bool(self, value: bool) -> Result<(), Error> {
        self.0.push(u8::from(value));
        Ok(())
    }
    fn serialize_i8(self, value: i8) -> Result<(), Error> {
        self.put(&value.to_le_bytes());
        Ok(())
    }
    fn serialize_i16(self, value: i16) -> Result<(), Error> {
        self.put(&value.to_le_bytes());
        Ok(())
    }
    fn serialize_i32(self, value: i32) -> Result<(), Error> {
        self.put(&value.to_le_bytes());
        Ok(())
    }
    fn serialize_i64(self, value: i64) -> Result<(), Error> {
        self.put(&value.to_le_bytes());
        Ok(())
    }
    fn serialize_i128(self, value: i128) -> Result<(), Error> {
        self.put(&value.to_le_bytes());
        Ok(())
    }
    fn serialize_u8(self, value: u8) -> Result<(), Error> {
        self.put(&value.to_le_bytes());
        Ok(())
    }
    fn serialize_u16(self, value: u16) -> Result<(), Error> {
        self.put(&value.to_le_bytes());
        Ok(())
    }
    fn serialize_u32(self, value: u32) -> Result<(), Error> {
        self.put(&value.to_le_bytes());
        Ok(())
    }
    fn serialize_u64(self, value: u64) -> Result<(), Error> {
        self.put(&value.to_le_bytes());
        Ok(())
    }
    fn serialize_u128(self, value: u128) -> Result<(), Error> {
        self.put(&value.to_le_bytes());
        Ok(())
    }
    fn serialize_f32(self, value: f32) -> Result<(), Error> {
        self.put(&value.to_le_bytes());
        Ok(())
    }
    fn serialize_f64(self, value: f64) -> Result<(), Error> {
        self.put(&value.to_le_bytes());
        Ok(())
    }
    fn serialize_char(self, value: char) -> Result<(), Error> {
        self.put(&u32::from(value).to_le_bytes());
        Ok(())
    }
    fn serialize_str(self, value: &str) -> Result<(), Error> {
        self.sized(value.as_bytes())
    }
    fn serialize_bytes(self, value: &[u8]) -> Result<(), Error> {
        self.sized(value)
    }
    fn serialize_none(self) -> Result<(), Error> {
        self.0.push(END);
        Ok(())
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<(), Error> {
        self.element(value)
    }
    fn serialize_unit(self) -> Result<(), Error> {
        Ok(())
    }
    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), Error> {
        Ok(())
    }
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        index: u32,
        _variant: &'static str,
    ) -> Result<(), Error> {
        self.serialize_u32(index)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        index: u32,
        _variant: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.put(&index.to_le_bytes());
        value.serialize(self)
    }
    fn serialize_seq(self, _len: Option<usize>) -> Result<Self, Error> {
        Ok(self)
    }
    fn serialize_tuple(self, _len: usize) -> Result<Self, Error> {
        Ok(self)
    }
    fn serialize_tuple_struct(self, _name: &'static str, _len: usize) -> Result<Self, Error> {
        Ok(self)
    }
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self, Error> {
        self.put(&index.to_le_bytes());
        Ok(self)
    }
    fn serialize_map(self, _len: Option<usize>) -> Result<Self, Error> {
        Ok(self)
    }
    fn serialize_struct(self, _name: &'static str, _len: usize) -> Result<Self, Error> {
        Ok(self)
    }
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self, Error> {
        self.put(&index.to_le_bytes());
        Ok(self)
    }
}

impl ser::SerializeSeq for &mut Bits {
    type Ok = ();
    type Error = Error;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.element(value)
    }
    fn end(self) -> Result<(), Error> {
        self.0.push(END);
        Ok(())
    }
}

impl ser::SerializeTuple for &mut Bits {
    type Ok = ();
    type Error = Error;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.element(value)
    }
    fn end(self) -> Result<(), Error> {
        self.0.push(END);
        Ok(())
    }
}

impl ser::SerializeTupleStruct for &mut Bits {
    type Ok = ();
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.element(value)
    }
    fn end(self) -> Result<(), Error> {
        self.0.push(END);
        Ok(())
    }
}

impl ser::SerializeTupleVariant for &mut Bits {
    type Ok = ();
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.element(value)
    }
    fn end(self) -> Result<(), Error> {
        self.0.push(END);
        Ok(())
    }
}

impl ser::SerializeMap for &mut Bits {
    type Ok = ();
    type Error = Error;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Error> {
        self.element(key)
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Error> {
        self.0.push(END);
        Ok(())
    }
}

impl ser::SerializeStruct for &mut Bits {
    type Ok = ();
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        _key: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.element(value)
    }
    fn skip_field(&mut self, _key: &'static str) -> Result<(), Error> {
        self.0.push(SKIPPED);
        Ok(())
    }
    fn end(self) -> Result<(), Error> {
        self.0.push(END);
        Ok(())
    }
}

impl ser::SerializeStructVariant for &mut Bits {
    type Ok = ();
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        _key: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.element(value)
    }
    fn skip_field(&mut self, _key: &'static str) -> Result<(), Error> {
        self.0.push(SKIPPED);
        Ok(())
    }
    fn end(self) -> Result<(), Error> {
        self.0.push(END);
        Ok(())
    }
}

/// Whether the decode on the current thread holds a cache.
pub(crate) fn active() -> bool {
    CACHE.with(|cache| cache.borrow().is_some())
}

/// The result of `solve`, reused from an earlier query with the same key.
/// `key` runs only on a thread whose decode holds a cache, so a query
/// elsewhere does not serialize its inputs.
fn reuse<V: Copy>(
    key: impl FnOnce() -> Option<Vec<u8>>,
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
    key: impl FnOnce() -> Option<Vec<u8>>,
    solve: impl FnOnce() -> Result<InverseResolution<f64>, CodecError>,
) -> Result<InverseResolution<f64>, CodecError> {
    reuse(key, |cache| &mut cache.curves, solve)
}

pub(crate) fn surface(
    key: impl FnOnce() -> Option<Vec<u8>>,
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
    }

    #[test]
    fn keys_are_equal_exactly_when_the_values_are() {
        assert_eq!(key(&(0.5_f64, [1_u64, 2])), key(&(0.5_f64, [1_u64, 2])));
        assert_ne!(key(&0.0_f64), key(&-0.0_f64));
        assert_ne!(
            key(&(vec![1.0_f64], vec![2.0_f64])),
            key(&(vec![1.0_f64, 2.0], Vec::<f64>::new()))
        );
        assert_ne!(
            key(&(None::<f64>, Some(1.0_f64))),
            key(&(Some(1.0_f64), None::<f64>))
        );
        assert_ne!(key(&("ab", "c")), key(&("a", "bc")));
    }
}
