// SPDX-License-Identifier: Apache-2.0
//! Decode-local reuse of exact inverse queries.

use std::cell::RefCell;
use std::collections::HashMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::units::FinitePoint2;
use serde::ser::{self, Serialize};
use serde_json::Error;

use super::project::InverseResolution;

// resource-cap: MAX_KEY_BYTES = N
const MAX_KEY_BYTES: usize = 64 * 1024 * 1024;

/// One query of an interned carrier: the bits of its point and of its seed.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Query {
    carrier: u64,
    point: [u64; 3],
    seed: Option<[u64; 2]>,
}

struct Memo<V> {
    /// The handle of each carrier, keyed by the carrier's serialized bits.
    carriers: HashMap<Vec<u8>, u64, FastBuildHasher>,
    entries: HashMap<Query, V, FastBuildHasher>,
    bytes: usize,
    /// The handle of the next carrier. Clearing the memo does not reset it, so
    /// a solve that spans a clear cannot store its value under another
    /// carrier.
    next: u64,
}

impl<V> Default for Memo<V> {
    fn default() -> Self {
        Self {
            carriers: HashMap::default(),
            entries: HashMap::default(),
            bytes: 0,
            next: 0,
        }
    }
}

impl<V: Copy> Memo<V> {
    /// Charge `bytes` of keys, clearing the memo first when they do not fit.
    /// Returns whether the keys may be stored.
    fn admit(&mut self, bytes: usize) -> bool {
        if bytes > MAX_KEY_BYTES {
            return false;
        }
        if self.bytes + bytes > MAX_KEY_BYTES {
            self.carriers.clear();
            self.entries.clear();
            self.bytes = 0;
        }
        self.bytes += bytes;
        true
    }

    /// The handle of the carrier with serialized bits `bits`, or `None` for a
    /// carrier that no memo can hold.
    fn intern(&mut self, bits: &[u8]) -> Option<u64> {
        if let Some(&carrier) = self.carriers.get(bits) {
            return Some(carrier);
        }
        if !self.admit(bits.len()) {
            return None;
        }
        let carrier = self.next;
        self.next += 1;
        self.carriers.insert(bits.to_vec(), carrier);
        Some(carrier)
    }

    fn insert(&mut self, query: Query, value: V) {
        if self.admit(size_of::<(Query, V)>()) {
            self.entries.insert(query, value);
        }
    }
}

#[derive(Default)]
struct Cache {
    curves: Memo<InverseResolution<f64>>,
    surfaces: Memo<Option<FinitePoint2>>,
    /// The serialization buffer that every query reuses.
    bits: Vec<u8>,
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

const END: u8 = 0;
const ELEMENT: u8 = 1;
const SKIPPED: u8 = 2;

/// A value's serde data model written as raw little-endian bits, so two values
/// of one type have equal bits exactly when their serialized data are equal.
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

/// The result of `solve`, reused from an earlier query with the same carrier,
/// point and seed. A query on a thread whose decode holds no cache does not
/// serialize its carrier.
fn reuse<V: Copy>(
    carrier: &impl Serialize,
    point: Point3,
    seed: Option<Point2>,
    select: impl Fn(&mut Cache) -> &mut Memo<V>,
    solve: impl FnOnce() -> Result<V, CodecError>,
) -> Result<V, CodecError> {
    let looked_up = CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let cache = cache.as_mut()?;
        let mut bits = Bits(std::mem::take(&mut cache.bits));
        bits.0.clear();
        let serialized = carrier.serialize(&mut bits).is_ok();
        let memo = select(cache);
        let looked_up = serialized
            .then(|| memo.intern(&bits.0))
            .flatten()
            .map(|carrier| {
                let query = Query {
                    carrier,
                    point: [point.x.to_bits(), point.y.to_bits(), point.z.to_bits()],
                    seed: seed.map(|seed| [seed.u.to_bits(), seed.v.to_bits()]),
                };
                (query, memo.entries.get(&query).copied())
            });
        cache.bits = bits.0;
        looked_up
    });
    let query = match looked_up {
        None => return solve(),
        Some((_, Some(value))) => return Ok(value),
        Some((query, None)) => query,
    };
    let value = solve()?;
    CACHE.with(|cache| {
        if let Some(cache) = cache.borrow_mut().as_mut() {
            select(cache).insert(query, value);
        }
    });
    Ok(value)
}

pub(crate) fn curve(
    carrier: &impl Serialize,
    point: Point3,
    solve: impl FnOnce() -> Result<InverseResolution<f64>, CodecError>,
) -> Result<InverseResolution<f64>, CodecError> {
    reuse(carrier, point, None, |cache| &mut cache.curves, solve)
}

pub(crate) fn surface(
    carrier: &impl Serialize,
    point: Point3,
    seed: Option<Point2>,
    solve: impl FnOnce() -> Result<Option<FinitePoint2>, CodecError>,
) -> Result<Option<FinitePoint2>, CodecError> {
    reuse(carrier, point, seed, |cache| &mut cache.surfaces, solve)
}

#[cfg(test)]
mod tests {
    use super::*;

    const POINT: Point3 = Point3 {
        x: 1.0,
        y: 2.0,
        z: 3.0,
    };

    fn bits(value: &impl Serialize) -> Vec<u8> {
        let mut bits = Bits(Vec::new());
        value.serialize(&mut bits).unwrap();
        bits.0
    }

    #[test]
    fn repeated_queries_skip_the_solver_and_scopes_restore_the_cache() {
        let _scope = Scope::new();
        let carrier = [1_u8, 2, 3];
        let expected = InverseResolution::Unique(0.375);
        assert_eq!(curve(&carrier, POINT, || Ok(expected)).unwrap(), expected);
        {
            let _nested = Scope::new();
            assert_eq!(
                curve(&carrier, POINT, || Ok(InverseResolution::NoMatch)).unwrap(),
                InverseResolution::NoMatch
            );
        }
        assert_eq!(
            curve(&carrier, POINT, || panic!("repeated query evaluated")).unwrap(),
            expected
        );
        assert!(surface(&carrier, POINT, None, || Ok(None))
            .unwrap()
            .is_none());
        assert!(surface(&carrier, POINT, None, || panic!(
            "repeated surface evaluated"
        ))
        .unwrap()
        .is_none());
    }

    #[test]
    fn queries_that_differ_in_carrier_point_or_seed_are_distinct() {
        let _scope = Scope::new();
        let found = |u: f64| FinitePoint2::new(Point2::new(u, 0.0));
        let queries = [
            ([0_u8, 1], POINT, None),
            ([1, 0], POINT, None),
            ([0, 1], Point3::new(1.0, 2.0, 4.0), None),
            ([0, 1], POINT, Some(Point2::new(0.0, 0.0))),
            ([0, 1], POINT, Some(Point2::new(-0.0, 0.0))),
        ];
        for (value, (carrier, point, seed)) in [0.0, 1.0, 2.0, 3.0, 4.0].into_iter().zip(&queries) {
            assert_eq!(
                surface(carrier, *point, *seed, || Ok(found(value))).unwrap(),
                found(value)
            );
        }
        for (value, (carrier, point, seed)) in [0.0, 1.0, 2.0, 3.0, 4.0].into_iter().zip(&queries) {
            assert_eq!(
                surface(carrier, *point, *seed, || panic!("repeated query")).unwrap(),
                found(value)
            );
        }
    }

    #[test]
    fn a_solve_that_spans_a_clear_does_not_answer_for_another_carrier() {
        let mut memo = Memo::<u8>::default();
        let query = |carrier| Query {
            carrier,
            point: [0; 3],
            seed: None,
        };
        let first = memo.intern(&[1]).unwrap();
        // The second carrier fills the memo, which drops the first one.
        let filler = memo.intern(&vec![0; MAX_KEY_BYTES]).unwrap();
        memo.insert(query(first), 1);
        let second = memo.intern(&[2]).unwrap();
        assert_ne!(first, second);
        assert_ne!(filler, second);
        assert!(!memo.entries.contains_key(&query(second)));
        assert!(memo.bytes <= MAX_KEY_BYTES);
        assert!(memo.intern(&vec![0; MAX_KEY_BYTES + 1]).is_none());
    }

    #[test]
    fn a_thread_without_a_cache_builds_no_key() {
        struct Unserialized;
        impl Serialize for Unserialized {
            fn serialize<S: ser::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
                panic!("key built without a cache")
            }
        }
        let expected = InverseResolution::Unique(0.5);
        assert_eq!(
            curve(&Unserialized, POINT, || Ok(expected)).unwrap(),
            expected
        );
        assert!(surface(&Unserialized, POINT, None, || Ok(None))
            .unwrap()
            .is_none());
    }

    #[test]
    fn keys_are_equal_exactly_when_the_values_are() {
        assert_eq!(bits(&(0.5_f64, [1_u64, 2])), bits(&(0.5_f64, [1_u64, 2])));
        assert_ne!(bits(&0.0_f64), bits(&-0.0_f64));
        assert_ne!(
            bits(&(vec![1.0_f64], vec![2.0_f64])),
            bits(&(vec![1.0_f64, 2.0], Vec::<f64>::new()))
        );
        assert_ne!(
            bits(&(None::<f64>, Some(1.0_f64))),
            bits(&(Some(1.0_f64), None::<f64>))
        );
        assert_ne!(bits(&("ab", "c")), bits(&("a", "bc")));
    }
}
