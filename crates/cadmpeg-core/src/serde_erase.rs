// SPDX-License-Identifier: Apache-2.0
//! Type-erased `serde::Serializer` and `serde::Deserializer` adapters.
//!
//! Generic `Serialize` and `Deserialize` implementations monomorphize the full
//! reachable type graph once per concrete serializer or deserializer in every
//! crate that invokes them. Routing hub wire types through [`serialize_with`]
//! and [`deserialize_with`] compiles each reachable type once against
//! [`SerAdapter`] and [`DeAdapter`], while forwarding every `serde` event,
//! visitor callback, and concrete error unchanged.

use std::fmt;

pub(crate) mod pretty;

pub(crate) use pretty::{PrettyVecRenderer, RenderError};

use serde::de::{
    self, DeserializeSeed, Deserializer, EnumAccess, MapAccess, SeqAccess, VariantAccess, Visitor,
};
use serde::ser::{
    self, Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant,
    SerializeTuple, SerializeTupleStruct, SerializeTupleVariant, Serializer,
};

#[derive(Debug)]
struct ErasedError {
    inner: bool,
    message: String,
}

impl ErasedError {
    fn inner(error: &impl fmt::Display) -> Self {
        Self {
            inner: true,
            message: error.to_string(),
        }
    }

    fn consumed(message: &'static str) -> Self {
        Self {
            inner: false,
            message: message.to_owned(),
        }
    }

    fn custom(message: impl fmt::Display) -> Self {
        Self {
            inner: false,
            message: message.to_string(),
        }
    }

    fn into_error<E>(self, inner: Option<E>, custom: fn(String) -> E) -> E {
        if self.inner {
            if let Some(error) = inner {
                return error;
            }
        }
        custom(self.message)
    }

    fn fmt_with(&self, fallback: &'static str, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.inner && self.message.is_empty() {
            formatter.write_str(fallback)
        } else {
            formatter.write_str(&self.message)
        }
    }
}

/// Error produced while driving an erased [`Serializer`].
#[derive(Debug)]
pub struct SerError(ErasedError);

impl SerError {
    fn inner(error: &impl fmt::Display) -> Self {
        Self(ErasedError::inner(error))
    }

    fn consumed() -> Self {
        Self(ErasedError::consumed("erased serializer consumed twice"))
    }

    fn into_error<E: ser::Error>(self, inner: Option<E>) -> E {
        self.0.into_error(inner, E::custom)
    }
}

impl fmt::Display for SerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt_with("serializer error", formatter)
    }
}

impl std::error::Error for SerError {}

impl ser::Error for SerError {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self(ErasedError::custom(message))
    }
}

/// Object-safe value accepted by [`ErasedSerializer`].
pub trait ErasedSerialize {
    /// Serializes `self` into `serializer`.
    fn erased_serialize(&self, serializer: &mut dyn ErasedSerializer) -> Result<(), SerError>;
}

impl<T: Serialize + ?Sized> ErasedSerialize for T {
    fn erased_serialize(&self, serializer: &mut dyn ErasedSerializer) -> Result<(), SerError> {
        self.serialize(SerAdapter(SerAdapterInner::Erased(serializer)))
    }
}

/// Object-safe [`Serializer`].
pub trait ErasedSerializer {
    /// Writes a `bool`.
    fn erased_serialize_bool(&mut self, value: bool) -> Result<(), SerError>;
    /// Writes an `i8`.
    fn erased_serialize_i8(&mut self, value: i8) -> Result<(), SerError>;
    /// Writes an `i16`.
    fn erased_serialize_i16(&mut self, value: i16) -> Result<(), SerError>;
    /// Writes an `i32`.
    fn erased_serialize_i32(&mut self, value: i32) -> Result<(), SerError>;
    /// Writes an `i64`.
    fn erased_serialize_i64(&mut self, value: i64) -> Result<(), SerError>;
    /// Writes an `i128`.
    fn erased_serialize_i128(&mut self, value: i128) -> Result<(), SerError>;
    /// Writes a `u8`.
    fn erased_serialize_u8(&mut self, value: u8) -> Result<(), SerError>;
    /// Writes a `u16`.
    fn erased_serialize_u16(&mut self, value: u16) -> Result<(), SerError>;
    /// Writes a `u32`.
    fn erased_serialize_u32(&mut self, value: u32) -> Result<(), SerError>;
    /// Writes a `u64`.
    fn erased_serialize_u64(&mut self, value: u64) -> Result<(), SerError>;
    /// Writes a `u128`.
    fn erased_serialize_u128(&mut self, value: u128) -> Result<(), SerError>;
    /// Writes an `f32`.
    fn erased_serialize_f32(&mut self, value: f32) -> Result<(), SerError>;
    /// Writes an `f64`.
    fn erased_serialize_f64(&mut self, value: f64) -> Result<(), SerError>;
    /// Writes a `char`.
    fn erased_serialize_char(&mut self, value: char) -> Result<(), SerError>;
    /// Writes a string slice.
    fn erased_serialize_str(&mut self, value: &str) -> Result<(), SerError>;
    /// Writes a byte slice.
    fn erased_serialize_bytes(&mut self, value: &[u8]) -> Result<(), SerError>;
    /// Writes `None`.
    fn erased_serialize_none(&mut self) -> Result<(), SerError>;
    /// Writes `Some(value)`.
    fn erased_serialize_some(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError>;
    /// Writes `()`.
    fn erased_serialize_unit(&mut self) -> Result<(), SerError>;
    /// Writes a unit struct.
    fn erased_serialize_unit_struct(&mut self, name: &'static str) -> Result<(), SerError>;
    /// Writes a unit variant.
    fn erased_serialize_unit_variant(
        &mut self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
    ) -> Result<(), SerError>;
    /// Writes a newtype struct.
    fn erased_serialize_newtype_struct(
        &mut self,
        name: &'static str,
        value: &dyn ErasedSerialize,
    ) -> Result<(), SerError>;
    /// Writes a newtype variant.
    fn erased_serialize_newtype_variant(
        &mut self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
        value: &dyn ErasedSerialize,
    ) -> Result<(), SerError>;
    /// Begins a sequence.
    fn erased_serialize_seq(
        &mut self,
        len: Option<usize>,
    ) -> Result<Box<dyn ErasedSerializeSeq + '_>, SerError>;
    /// Begins a tuple.
    fn erased_serialize_tuple(
        &mut self,
        len: usize,
    ) -> Result<Box<dyn ErasedSerializeTuple + '_>, SerError>;
    /// Begins a tuple struct.
    fn erased_serialize_tuple_struct(
        &mut self,
        name: &'static str,
        len: usize,
    ) -> Result<Box<dyn ErasedSerializeTupleStruct + '_>, SerError>;
    /// Begins a tuple variant.
    fn erased_serialize_tuple_variant(
        &mut self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Box<dyn ErasedSerializeTupleVariant + '_>, SerError>;
    /// Begins a map.
    fn erased_serialize_map(
        &mut self,
        len: Option<usize>,
    ) -> Result<Box<dyn ErasedSerializeMap + '_>, SerError>;
    /// Begins a struct.
    fn erased_serialize_struct(
        &mut self,
        name: &'static str,
        len: usize,
    ) -> Result<Box<dyn ErasedSerializeStruct + '_>, SerError>;
    /// Begins a struct variant.
    fn erased_serialize_struct_variant(
        &mut self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Box<dyn ErasedSerializeStructVariant + '_>, SerError>;
    /// Writes formatted display text.
    fn erased_collect_str(&mut self, value: &dyn fmt::Display) -> Result<(), SerError>;
    /// Reports whether the underlying serializer is human-readable.
    fn erased_is_human_readable(&self) -> bool;
}

/// Object-safe [`SerializeSeq`].
pub trait ErasedSerializeSeq {
    /// Serializes one element.
    fn erased_serialize_element(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError>;
    /// Completes the sequence.
    fn erased_end(self: Box<Self>) -> Result<(), SerError>;
}

/// Object-safe [`SerializeTuple`].
pub trait ErasedSerializeTuple {
    /// Serializes one element.
    fn erased_serialize_element(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError>;
    /// Completes the tuple.
    fn erased_end(self: Box<Self>) -> Result<(), SerError>;
}

/// Object-safe [`SerializeTupleStruct`].
pub trait ErasedSerializeTupleStruct {
    /// Serializes one field.
    fn erased_serialize_field(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError>;
    /// Completes the tuple struct.
    fn erased_end(self: Box<Self>) -> Result<(), SerError>;
}

/// Object-safe [`SerializeTupleVariant`].
pub trait ErasedSerializeTupleVariant {
    /// Serializes one field.
    fn erased_serialize_field(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError>;
    /// Completes the tuple variant.
    fn erased_end(self: Box<Self>) -> Result<(), SerError>;
}

/// Object-safe [`SerializeMap`].
pub trait ErasedSerializeMap {
    /// Serializes one key.
    fn erased_serialize_key(&mut self, key: &dyn ErasedSerialize) -> Result<(), SerError>;
    /// Serializes one value.
    fn erased_serialize_value(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError>;
    /// Serializes one key-value entry.
    fn erased_serialize_entry(
        &mut self,
        key: &dyn ErasedSerialize,
        value: &dyn ErasedSerialize,
    ) -> Result<(), SerError>;
    /// Completes the map.
    fn erased_end(self: Box<Self>) -> Result<(), SerError>;
}

/// Object-safe [`SerializeStruct`].
pub trait ErasedSerializeStruct {
    /// Serializes one field.
    fn erased_serialize_field(
        &mut self,
        key: &'static str,
        value: &dyn ErasedSerialize,
    ) -> Result<(), SerError>;
    /// Skips one field.
    fn erased_skip_field(&mut self, key: &'static str) -> Result<(), SerError>;
    /// Completes the struct.
    fn erased_end(self: Box<Self>) -> Result<(), SerError>;
}

/// Object-safe [`SerializeStructVariant`].
pub trait ErasedSerializeStructVariant {
    /// Serializes one field.
    fn erased_serialize_field(
        &mut self,
        key: &'static str,
        value: &dyn ErasedSerialize,
    ) -> Result<(), SerError>;
    /// Skips one field.
    fn erased_skip_field(&mut self, key: &'static str) -> Result<(), SerError>;
    /// Completes the struct variant.
    fn erased_end(self: Box<Self>) -> Result<(), SerError>;
}

fn keep_error<T, E, W>(
    slot: &mut Option<E>,
    result: Result<T, E>,
    erase: fn(&E) -> W,
) -> Result<T, W> {
    result.map_err(|error| {
        let erased = erase(&error);
        *slot = Some(error);
        erased
    })
}

enum SerAdapterInner<'a> {
    Erased(&'a mut dyn ErasedSerializer),
    Pretty(&'a mut PrettyVecRenderer),
}

enum CompoundInner<'a, E: ?Sized> {
    Erased(Box<E>),
    Pretty(&'a mut PrettyVecRenderer),
}

impl<E: ?Sized> CompoundInner<'_, E> {
    fn step(
        &mut self,
        erased: impl FnOnce(&mut E) -> Result<(), SerError>,
        pretty: impl FnOnce(&mut PrettyVecRenderer) -> Result<(), SerError>,
    ) -> Result<(), SerError> {
        match self {
            Self::Erased(compound) => erased(compound),
            Self::Pretty(renderer) => pretty(renderer),
        }
    }

    fn end(
        self,
        erased: impl FnOnce(Box<E>) -> Result<(), SerError>,
        pretty: fn(&mut PrettyVecRenderer),
    ) -> Result<(), SerError> {
        match self {
            Self::Erased(compound) => erased(compound),
            Self::Pretty(renderer) => {
                pretty(renderer);
                Ok(())
            }
        }
    }
}

/// Concrete [`Serializer`] forwarding into a type-erased [`ErasedSerializer`]
/// or the direct-to-buffer pretty JSON serializer.
pub struct SerAdapter<'a>(SerAdapterInner<'a>);

impl<'a> SerAdapter<'a> {
    /// Serializes a type-erased value through this adapter.
    pub fn serialize_erased(self, value: &dyn ErasedSerialize) -> Result<(), SerError> {
        self.dispatch(
            |s| value.erased_serialize(s),
            |_| {
                Err(ser::Error::custom(
                    "erased value cannot nest inside pretty renderer",
                ))
            },
        )
    }

    fn dispatch(
        self,
        erased: impl FnOnce(&'a mut dyn ErasedSerializer) -> Result<(), SerError>,
        pretty: impl FnOnce(&'a mut PrettyVecRenderer) -> Result<(), SerError>,
    ) -> Result<(), SerError> {
        match self.0 {
            SerAdapterInner::Erased(s) => erased(s),
            SerAdapterInner::Pretty(p) => pretty(p),
        }
    }

    fn dispatch_ok(
        self,
        erased: impl FnOnce(&'a mut dyn ErasedSerializer) -> Result<(), SerError>,
        pretty: impl FnOnce(&mut PrettyVecRenderer),
    ) -> Result<(), SerError> {
        self.dispatch(erased, |p| {
            pretty(p);
            Ok(())
        })
    }

    fn open_compound<E: ?Sized + 'a, W>(
        self,
        wrap: fn(CompoundInner<'a, E>) -> W,
        erased: impl FnOnce(&'a mut dyn ErasedSerializer) -> Result<Box<E>, SerError>,
        pretty: impl FnOnce(&mut PrettyVecRenderer) -> Result<(), SerError>,
    ) -> Result<W, SerError> {
        let inner = match self.0 {
            SerAdapterInner::Erased(s) => CompoundInner::Erased(erased(s)?),
            SerAdapterInner::Pretty(p) => {
                pretty(p)?;
                CompoundInner::Pretty(p)
            }
        };
        Ok(wrap(inner))
    }
}

/// Concrete [`SerializeSeq`] forwarding into a type-erased sequence serializer.
pub struct ErasedSeq<'a>(CompoundInner<'a, dyn ErasedSerializeSeq + 'a>);

/// Concrete [`SerializeTuple`] forwarding into a type-erased tuple serializer.
pub struct ErasedTuple<'a>(CompoundInner<'a, dyn ErasedSerializeTuple + 'a>);

/// Concrete [`SerializeTupleStruct`] forwarding into a type-erased tuple-struct serializer.
pub struct ErasedTupleStruct<'a>(CompoundInner<'a, dyn ErasedSerializeTupleStruct + 'a>);

/// Concrete [`SerializeTupleVariant`] forwarding into a type-erased tuple-variant serializer.
pub struct ErasedTupleVariant<'a>(CompoundInner<'a, dyn ErasedSerializeTupleVariant + 'a>);

/// Concrete [`SerializeMap`] forwarding into a type-erased map serializer.
pub struct ErasedMap<'a>(CompoundInner<'a, dyn ErasedSerializeMap + 'a>);

/// Concrete [`SerializeStruct`] forwarding into a type-erased struct serializer.
pub struct ErasedStruct<'a>(CompoundInner<'a, dyn ErasedSerializeStruct + 'a>);

/// Concrete [`SerializeStructVariant`] forwarding into a type-erased struct-variant serializer.
pub struct ErasedStructVariant<'a>(CompoundInner<'a, dyn ErasedSerializeStructVariant + 'a>);

macro_rules! forward_adapter_scalar {
    ($($method:ident($ty:ty) => $erased:ident, $write:ident;)*) => {$(
        fn $method(self, value: $ty) -> Result<(), SerError> {
            self.dispatch(|s| s.$erased(value), |p| p.$write(value))
        }
    )*};
}

impl<'a> Serializer for SerAdapter<'a> {
    type Ok = ();
    type Error = SerError;
    type SerializeSeq = ErasedSeq<'a>;
    type SerializeTuple = ErasedTuple<'a>;
    type SerializeTupleStruct = ErasedTupleStruct<'a>;
    type SerializeTupleVariant = ErasedTupleVariant<'a>;
    type SerializeMap = ErasedMap<'a>;
    type SerializeStruct = ErasedStruct<'a>;
    type SerializeStructVariant = ErasedStructVariant<'a>;

    fn serialize_bool(self, value: bool) -> Result<(), SerError> {
        self.dispatch_ok(|s| s.erased_serialize_bool(value), |p| p.write_bool(value))
    }
    forward_adapter_scalar! {
        serialize_i8(i8) => erased_serialize_i8, write_scalar;
        serialize_i16(i16) => erased_serialize_i16, write_scalar;
        serialize_i32(i32) => erased_serialize_i32, write_scalar;
        serialize_i64(i64) => erased_serialize_i64, write_scalar;
        serialize_i128(i128) => erased_serialize_i128, write_scalar;
        serialize_u8(u8) => erased_serialize_u8, write_scalar;
        serialize_u16(u16) => erased_serialize_u16, write_scalar;
        serialize_u32(u32) => erased_serialize_u32, write_scalar;
        serialize_u64(u64) => erased_serialize_u64, write_scalar;
        serialize_u128(u128) => erased_serialize_u128, write_scalar;
        serialize_f32(f32) => erased_serialize_f32, write_f32;
        serialize_f64(f64) => erased_serialize_f64, write_f64;
        serialize_char(char) => erased_serialize_char, write_scalar;
        serialize_str(&str) => erased_serialize_str, write_str;
        serialize_bytes(&[u8]) => erased_serialize_bytes, write_bytes;
    }

    fn serialize_none(self) -> Result<(), SerError> {
        self.dispatch_ok(
            ErasedSerializer::erased_serialize_none,
            PrettyVecRenderer::write_null,
        )
    }
    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<(), SerError> {
        self.dispatch(|s| s.erased_serialize_some(&value), |p| p.write_some(value))
    }
    fn serialize_unit(self) -> Result<(), SerError> {
        self.dispatch_ok(
            ErasedSerializer::erased_serialize_unit,
            PrettyVecRenderer::write_null,
        )
    }
    fn serialize_unit_struct(self, name: &'static str) -> Result<(), SerError> {
        self.dispatch_ok(
            |s| s.erased_serialize_unit_struct(name),
            PrettyVecRenderer::write_null,
        )
    }
    fn serialize_unit_variant(
        self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
    ) -> Result<(), SerError> {
        self.dispatch(
            |s| s.erased_serialize_unit_variant(name, variant_index, variant),
            |p| p.write_scalar(variant),
        )
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        name: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.dispatch(
            |s| s.erased_serialize_newtype_struct(name, &value),
            |p| p.write_newtype_struct(name, value),
        )
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.dispatch(
            |s| s.erased_serialize_newtype_variant(name, variant_index, variant, &value),
            |p| p.write_newtype_variant(variant, value),
        )
    }
    fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq, SerError> {
        self.open_compound(
            ErasedSeq,
            |s| s.erased_serialize_seq(len),
            |p| {
                p.begin_seq();
                Ok(())
            },
        )
    }
    fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple, SerError> {
        self.open_compound(
            ErasedTuple,
            |s| s.erased_serialize_tuple(len),
            |p| {
                p.begin_seq();
                Ok(())
            },
        )
    }
    fn serialize_tuple_struct(
        self,
        name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleStruct, SerError> {
        self.open_compound(
            ErasedTupleStruct,
            |s| s.erased_serialize_tuple_struct(name, len),
            |p| {
                p.begin_seq();
                Ok(())
            },
        )
    }
    fn serialize_tuple_variant(
        self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleVariant, SerError> {
        self.open_compound(
            ErasedTupleVariant,
            |s| s.erased_serialize_tuple_variant(name, variant_index, variant, len),
            |p| p.begin_variant_compound(variant, b'['),
        )
    }
    fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap, SerError> {
        self.open_compound(
            ErasedMap,
            |s| s.erased_serialize_map(len),
            |p| {
                p.begin_map();
                Ok(())
            },
        )
    }
    fn serialize_struct(
        self,
        name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStruct, SerError> {
        self.open_compound(
            ErasedStruct,
            |s| s.erased_serialize_struct(name, len),
            |p| {
                p.begin_struct(name);
                Ok(())
            },
        )
    }
    fn serialize_struct_variant(
        self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStructVariant, SerError> {
        self.open_compound(
            ErasedStructVariant,
            |s| s.erased_serialize_struct_variant(name, variant_index, variant, len),
            |p| p.begin_variant_compound(variant, b'{'),
        )
    }
    fn collect_str<T: ?Sized + fmt::Display>(self, value: &T) -> Result<(), SerError> {
        self.dispatch(
            |s| s.erased_collect_str(&value),
            |p| p.write_collect_str(value),
        )
    }
    fn is_human_readable(&self) -> bool {
        match &self.0 {
            SerAdapterInner::Erased(s) => s.erased_is_human_readable(),
            SerAdapterInner::Pretty(_) => true,
        }
    }
}

macro_rules! impl_erased_seq_compound {
    ($($ty:ident : $trait:ident :: $method:ident => $erased:ident),* $(,)?) => {$(
        impl $trait for $ty<'_> {
            type Ok = ();
            type Error = SerError;
            fn $method<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
                self.0.step(|s| s.$erased(&value), |p| p.seq_element(value))
            }
            fn end(self) -> Result<(), SerError> {
                self.0.end(|s| s.erased_end(), PrettyVecRenderer::end_seq)
            }
        }
    )*};
}

macro_rules! impl_erased_struct_compound {
    ($($ty:ident : $trait:ident),* $(,)?) => {$(
        impl $trait for $ty<'_> {
            type Ok = ();
            type Error = SerError;
            fn serialize_field<T: ?Sized + Serialize>(
                &mut self,
                key: &'static str,
                value: &T,
            ) -> Result<(), SerError> {
                self.0.step(
                    |s| s.erased_serialize_field(key, &value),
                    |p| p.struct_field(key, value),
                )
            }
            fn skip_field(&mut self, key: &'static str) -> Result<(), SerError> {
                self.0.step(|s| s.erased_skip_field(key), |_| Ok(()))
            }
            fn end(self) -> Result<(), SerError> {
                self.0
                    .end(|s| s.erased_end(), PrettyVecRenderer::end_object)
            }
        }
    )*};
}

impl_erased_seq_compound!(
    ErasedSeq: SerializeSeq::serialize_element => erased_serialize_element,
    ErasedTuple: SerializeTuple::serialize_element => erased_serialize_element,
    ErasedTupleStruct: SerializeTupleStruct::serialize_field => erased_serialize_field,
    ErasedTupleVariant: SerializeTupleVariant::serialize_field => erased_serialize_field,
);

impl SerializeMap for ErasedMap<'_> {
    type Ok = ();
    type Error = SerError;
    fn serialize_key<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), SerError> {
        self.0
            .step(|s| s.erased_serialize_key(&key), |p| p.map_key(key))
    }
    fn serialize_value<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        self.0
            .step(|s| s.erased_serialize_value(&value), |p| p.map_value(value))
    }
    fn serialize_entry<K: ?Sized + Serialize, V: ?Sized + Serialize>(
        &mut self,
        key: &K,
        value: &V,
    ) -> Result<(), SerError> {
        self.0.step(
            |s| s.erased_serialize_entry(&key, &value),
            |p| {
                p.map_key(key)?;
                p.map_value(value)
            },
        )
    }
    fn end(self) -> Result<(), SerError> {
        self.0.end(
            ErasedSerializeMap::erased_end,
            PrettyVecRenderer::end_object,
        )
    }
}

impl_erased_struct_compound!(
    ErasedStruct: SerializeStruct,
    ErasedStructVariant: SerializeStructVariant,
);

struct WrapSerialize<'a>(&'a dyn ErasedSerialize);

impl Serialize for WrapSerialize<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize_with(serializer, |adapter| match adapter.0 {
            SerAdapterInner::Erased(s) => self.0.erased_serialize(s),
            SerAdapterInner::Pretty(_) => Err(ser::Error::custom(
                "erased value cannot nest inside pretty renderer",
            )),
        })
    }
}

struct Outcome<'a, OkT, ErrT> {
    ok: &'a mut Option<OkT>,
    error: &'a mut Option<ErrT>,
}

impl<OkT, ErrT: fmt::Display> Outcome<'_, OkT, ErrT> {
    fn reborrow(&mut self) -> Outcome<'_, OkT, ErrT> {
        Outcome {
            ok: &mut *self.ok,
            error: &mut *self.error,
        }
    }

    fn check<T>(&mut self, result: Result<T, ErrT>) -> Result<T, SerError> {
        keep_error(self.error, result, SerError::inner)
    }

    fn finish(&mut self, result: Result<OkT, ErrT>) -> Result<(), SerError> {
        *self.ok = Some(self.check(result)?);
        Ok(())
    }
}

type CompoundOf<'a, C, S> =
    ConcreteCompound<'a, C, <S as Serializer>::Ok, <S as Serializer>::Error>;

struct ConcreteSerializer<'a, S: Serializer> {
    inner: Option<S>,
    outcome: Outcome<'a, S::Ok, S::Error>,
}

impl<S: Serializer> ConcreteSerializer<'_, S> {
    fn take(&mut self) -> Result<S, SerError> {
        self.inner.take().ok_or_else(SerError::consumed)
    }

    fn finish(&mut self, call: impl FnOnce(S) -> Result<S::Ok, S::Error>) -> Result<(), SerError> {
        let result = call(self.take()?);
        self.outcome.finish(result)
    }

    fn open_compound<C>(
        &mut self,
        open: impl FnOnce(S) -> Result<C, S::Error>,
    ) -> Result<Box<CompoundOf<'_, C, S>>, SerError> {
        let result = open(self.take()?);
        let inner = self.outcome.check(result)?;
        Ok(Box::new(ConcreteCompound {
            inner: Some(inner),
            outcome: self.outcome.reborrow(),
        }))
    }
}

struct ConcreteCompound<'a, C, OkT, ErrT> {
    inner: Option<C>,
    outcome: Outcome<'a, OkT, ErrT>,
}

impl<C, OkT, ErrT: fmt::Display> ConcreteCompound<'_, C, OkT, ErrT> {
    fn take(&mut self) -> Result<C, SerError> {
        self.inner.take().ok_or_else(SerError::consumed)
    }

    fn check(&mut self, call: impl FnOnce(&mut C) -> Result<(), ErrT>) -> Result<(), SerError> {
        let inner = self.inner.as_mut().ok_or_else(SerError::consumed)?;
        self.outcome.check(call(inner))
    }

    fn finish_end(&mut self, call: impl FnOnce(C) -> Result<OkT, ErrT>) -> Result<(), SerError> {
        let inner = self.take()?;
        self.outcome.finish(call(inner))
    }
}

macro_rules! impl_concrete_seq_compound {
    ($($erased:ident::$erased_method:ident => $trait:ident::$method:ident),* $(,)?) => {$(
        impl<C: $trait> $erased for ConcreteCompound<'_, C, C::Ok, C::Error> {
            fn $erased_method(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError> {
                self.check(|c| c.$method(&WrapSerialize(value)))
            }
            fn erased_end(mut self: Box<Self>) -> Result<(), SerError> {
                self.finish_end($trait::end)
            }
        }
    )*};
}

macro_rules! impl_concrete_struct_compound {
    ($($erased:ident => $trait:ident),* $(,)?) => {$(
        impl<C: $trait> $erased for ConcreteCompound<'_, C, C::Ok, C::Error> {
            fn erased_serialize_field(
                &mut self,
                key: &'static str,
                value: &dyn ErasedSerialize,
            ) -> Result<(), SerError> {
                self.check(|c| c.serialize_field(key, &WrapSerialize(value)))
            }
            fn erased_skip_field(&mut self, key: &'static str) -> Result<(), SerError> {
                self.check(|c| c.skip_field(key))
            }
            fn erased_end(mut self: Box<Self>) -> Result<(), SerError> {
                self.finish_end($trait::end)
            }
        }
    )*};
}

impl_concrete_seq_compound!(
    ErasedSerializeSeq::erased_serialize_element => SerializeSeq::serialize_element,
    ErasedSerializeTuple::erased_serialize_element => SerializeTuple::serialize_element,
    ErasedSerializeTupleStruct::erased_serialize_field => SerializeTupleStruct::serialize_field,
    ErasedSerializeTupleVariant::erased_serialize_field => SerializeTupleVariant::serialize_field,
);

impl<C: SerializeMap> ErasedSerializeMap for ConcreteCompound<'_, C, C::Ok, C::Error> {
    fn erased_serialize_key(&mut self, key: &dyn ErasedSerialize) -> Result<(), SerError> {
        self.check(|c| c.serialize_key(&WrapSerialize(key)))
    }
    fn erased_serialize_value(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError> {
        self.check(|c| c.serialize_value(&WrapSerialize(value)))
    }
    fn erased_serialize_entry(
        &mut self,
        key: &dyn ErasedSerialize,
        value: &dyn ErasedSerialize,
    ) -> Result<(), SerError> {
        self.check(|c| c.serialize_entry(&WrapSerialize(key), &WrapSerialize(value)))
    }
    fn erased_end(mut self: Box<Self>) -> Result<(), SerError> {
        self.finish_end(SerializeMap::end)
    }
}

impl_concrete_struct_compound!(
    ErasedSerializeStruct => SerializeStruct,
    ErasedSerializeStructVariant => SerializeStructVariant,
);

macro_rules! forward_concrete_scalar {
    ($($erased:ident => $method:ident($ty:ty);)*) => {$(
        fn $erased(&mut self, value: $ty) -> Result<(), SerError> {
            self.finish(|s| s.$method(value))
        }
    )*};
}

impl<S: Serializer> ErasedSerializer for ConcreteSerializer<'_, S> {
    forward_concrete_scalar! {
        erased_serialize_bool => serialize_bool(bool);
        erased_serialize_i8 => serialize_i8(i8);
        erased_serialize_i16 => serialize_i16(i16);
        erased_serialize_i32 => serialize_i32(i32);
        erased_serialize_i64 => serialize_i64(i64);
        erased_serialize_i128 => serialize_i128(i128);
        erased_serialize_u8 => serialize_u8(u8);
        erased_serialize_u16 => serialize_u16(u16);
        erased_serialize_u32 => serialize_u32(u32);
        erased_serialize_u64 => serialize_u64(u64);
        erased_serialize_u128 => serialize_u128(u128);
        erased_serialize_f32 => serialize_f32(f32);
        erased_serialize_f64 => serialize_f64(f64);
        erased_serialize_char => serialize_char(char);
        erased_serialize_str => serialize_str(&str);
        erased_serialize_bytes => serialize_bytes(&[u8]);
    }
    fn erased_serialize_none(&mut self) -> Result<(), SerError> {
        self.finish(Serializer::serialize_none)
    }
    fn erased_serialize_some(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError> {
        self.finish(|s| s.serialize_some(&WrapSerialize(value)))
    }
    fn erased_serialize_unit(&mut self) -> Result<(), SerError> {
        self.finish(Serializer::serialize_unit)
    }
    fn erased_serialize_unit_struct(&mut self, name: &'static str) -> Result<(), SerError> {
        self.finish(|s| s.serialize_unit_struct(name))
    }
    fn erased_serialize_unit_variant(
        &mut self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
    ) -> Result<(), SerError> {
        self.finish(|s| s.serialize_unit_variant(name, variant_index, variant))
    }
    fn erased_serialize_newtype_struct(
        &mut self,
        name: &'static str,
        value: &dyn ErasedSerialize,
    ) -> Result<(), SerError> {
        self.finish(|s| s.serialize_newtype_struct(name, &WrapSerialize(value)))
    }
    fn erased_serialize_newtype_variant(
        &mut self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
        value: &dyn ErasedSerialize,
    ) -> Result<(), SerError> {
        self.finish(|s| {
            s.serialize_newtype_variant(name, variant_index, variant, &WrapSerialize(value))
        })
    }
    fn erased_serialize_seq(
        &mut self,
        len: Option<usize>,
    ) -> Result<Box<dyn ErasedSerializeSeq + '_>, SerError> {
        Ok(self.open_compound(|s| s.serialize_seq(len))?)
    }
    fn erased_serialize_tuple(
        &mut self,
        len: usize,
    ) -> Result<Box<dyn ErasedSerializeTuple + '_>, SerError> {
        Ok(self.open_compound(|s| s.serialize_tuple(len))?)
    }
    fn erased_serialize_tuple_struct(
        &mut self,
        name: &'static str,
        len: usize,
    ) -> Result<Box<dyn ErasedSerializeTupleStruct + '_>, SerError> {
        Ok(self.open_compound(|s| s.serialize_tuple_struct(name, len))?)
    }
    fn erased_serialize_tuple_variant(
        &mut self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Box<dyn ErasedSerializeTupleVariant + '_>, SerError> {
        Ok(self.open_compound(|s| s.serialize_tuple_variant(name, variant_index, variant, len))?)
    }
    fn erased_serialize_map(
        &mut self,
        len: Option<usize>,
    ) -> Result<Box<dyn ErasedSerializeMap + '_>, SerError> {
        Ok(self.open_compound(|s| s.serialize_map(len))?)
    }
    fn erased_serialize_struct(
        &mut self,
        name: &'static str,
        len: usize,
    ) -> Result<Box<dyn ErasedSerializeStruct + '_>, SerError> {
        Ok(self.open_compound(|s| s.serialize_struct(name, len))?)
    }
    fn erased_serialize_struct_variant(
        &mut self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Box<dyn ErasedSerializeStructVariant + '_>, SerError> {
        Ok(self.open_compound(|s| s.serialize_struct_variant(name, variant_index, variant, len))?)
    }
    fn erased_collect_str(&mut self, value: &dyn fmt::Display) -> Result<(), SerError> {
        self.finish(|s| s.collect_str(&DisplayWrap(value)))
    }
    fn erased_is_human_readable(&self) -> bool {
        self.inner
            .as_ref()
            .is_none_or(Serializer::is_human_readable)
    }
}

struct DisplayWrap<'a>(&'a dyn fmt::Display);

impl fmt::Display for DisplayWrap<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Drives `body` with a [`SerAdapter`] backed by `serializer`.
pub fn serialize_with<S: Serializer>(
    serializer: S,
    body: impl FnOnce(SerAdapter<'_>) -> Result<(), SerError>,
) -> Result<S::Ok, S::Error> {
    let mut ok = None;
    let mut error = None;
    let mut concrete = ConcreteSerializer {
        inner: Some(serializer),
        outcome: Outcome {
            ok: &mut ok,
            error: &mut error,
        },
    };
    match body(SerAdapter(SerAdapterInner::Erased(&mut concrete))) {
        Ok(()) => ok.ok_or_else(|| ser::Error::custom("erased serializer produced no value")),
        Err(ser_error) => Err(ser_error.into_error(error)),
    }
}

/// Serializes an erased value directly into a [`serde_json::Value`] inside
/// `cadmpeg-core`, keeping `serde_json::value::Serializer` compiled once.
pub fn serialize_to_json_value(
    body: &dyn Fn(SerAdapter<'_>) -> Result<(), SerError>,
) -> Result<serde_json::Value, serde_json::Error> {
    serialize_with(serde_json::value::Serializer, body)
}

/// Serializes `value` into a [`serde_json::Value`] through [`SerAdapter`],
/// keeping `serde_json::value::Serializer` compiled once in `cadmpeg-core`.
pub fn to_json_value<T: Serialize + ?Sized>(
    value: &T,
) -> Result<serde_json::Value, serde_json::Error> {
    serialize_to_json_value(&|adapter| value.serialize(adapter))
}

/// Serializes an erased value via `serde_json::json!` using a single
/// monomorphization (`WrapSerialize`) inside `cadmpeg-core`.
#[doc(hidden)]
#[expect(
    clippy::disallowed_macros,
    reason = "single monomorphized serde_json::json! adapter behind cadmpeg_core::json!"
)]
pub fn json_value_from_erased(value: &dyn ErasedSerialize) -> serde_json::Value {
    crate::__serde_json::json!(WrapSerialize(value))
}

/// Serializes an erased value directly into a compact JSON string inside
/// `cadmpeg-core`, keeping `serde_json::Serializer` compiled once.
pub fn serialize_to_json_string(
    body: &dyn Fn(SerAdapter<'_>) -> Result<(), SerError>,
) -> Result<String, serde_json::Error> {
    let bytes = serialize_to_json_bytes(body, false)?;
    String::from_utf8(bytes).map_err(ser::Error::custom)
}

fn serialize_to_json_bytes(
    body: &dyn Fn(SerAdapter<'_>) -> Result<(), SerError>,
    pretty: bool,
) -> Result<Vec<u8>, serde_json::Error> {
    let mut bytes = Vec::new();
    if pretty {
        serialize_with(&mut serde_json::Serializer::pretty(&mut bytes), body)?;
    } else {
        serialize_with(&mut serde_json::Serializer::new(&mut bytes), body)?;
    }
    Ok(bytes)
}

/// Serializes `value` into a compact JSON string through [`SerAdapter`],
/// keeping `serde_json::Serializer` compiled once in `cadmpeg-core`.
pub fn to_json_string<T: Serialize + ?Sized>(value: &T) -> Result<String, serde_json::Error> {
    serialize_to_json_string(&|adapter| value.serialize(adapter))
}

/// Serializes `value` into a pretty-printed JSON string through [`SerAdapter`],
/// keeping `serde_json::Serializer` compiled once in `cadmpeg-core`.
pub fn to_json_string_pretty<T: Serialize + ?Sized>(
    value: &T,
) -> Result<String, serde_json::Error> {
    let bytes = serialize_to_json_bytes(&|adapter| value.serialize(adapter), true)?;
    String::from_utf8(bytes).map_err(ser::Error::custom)
}

/// Serializes `value` into a compact JSON byte vector through [`SerAdapter`],
/// keeping `serde_json::Serializer` compiled once in `cadmpeg-core`.
pub fn to_json_vec<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, serde_json::Error> {
    serialize_to_json_bytes(&|adapter| value.serialize(adapter), false)
}

/// Serializes `value` into a pretty-printed JSON byte vector through
/// [`SerAdapter`], keeping `serde_json::Serializer` compiled once in
/// `cadmpeg-core`.
pub fn to_json_vec_pretty<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, serde_json::Error> {
    serialize_to_json_bytes(&|adapter| value.serialize(adapter), true)
}

/// Error produced while driving an erased [`Deserializer`].
#[derive(Debug)]
pub struct DeError(ErasedError);

impl DeError {
    fn inner(error: &impl fmt::Display) -> Self {
        Self(ErasedError::inner(error))
    }

    fn consumed() -> Self {
        Self(ErasedError::consumed("erased deserializer consumed twice"))
    }

    fn into_error<E: de::Error>(self, inner: Option<E>) -> E {
        self.0.into_error(inner, E::custom)
    }
}

impl fmt::Display for DeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt_with("deserializer error", formatter)
    }
}

impl std::error::Error for DeError {}

impl de::Error for DeError {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self(ErasedError::custom(message))
    }

    fn invalid_type(unexp: de::Unexpected<'_>, exp: &dyn de::Expected) -> Self {
        Self::custom(serde_json::Error::invalid_type(unexp, exp))
    }

    fn invalid_value(unexp: de::Unexpected<'_>, exp: &dyn de::Expected) -> Self {
        Self::custom(serde_json::Error::invalid_value(unexp, exp))
    }

    fn invalid_length(len: usize, exp: &dyn de::Expected) -> Self {
        Self::custom(serde_json::Error::invalid_length(len, exp))
    }

    fn unknown_variant(variant: &str, expected: &'static [&'static str]) -> Self {
        Self::custom(serde_json::Error::unknown_variant(variant, expected))
    }

    fn unknown_field(field: &str, expected: &'static [&'static str]) -> Self {
        Self::custom(serde_json::Error::unknown_field(field, expected))
    }

    fn missing_field(field: &'static str) -> Self {
        Self::custom(serde_json::Error::missing_field(field))
    }

    fn duplicate_field(field: &'static str) -> Self {
        Self::custom(serde_json::Error::duplicate_field(field))
    }
}

/// Object-safe [`DeserializeSeed`].
pub trait ErasedDeserializeSeed<'de> {
    /// Deserializes a value from `deserializer`.
    fn erased_deserialize(
        &mut self,
        deserializer: &mut dyn ErasedDeserializer<'de>,
    ) -> Result<(), DeError>;
}

/// Object-safe [`SeqAccess`].
pub trait ErasedSeqAccess<'de> {
    /// Reads the next sequence element into `seed`, returning `false` at end.
    fn erased_next_element_seed(
        &mut self,
        seed: &mut dyn ErasedDeserializeSeed<'de>,
    ) -> Result<bool, DeError>;
    /// Returns the size hint, if known.
    fn erased_size_hint(&self) -> Option<usize>;
}

/// Object-safe [`MapAccess`].
pub trait ErasedMapAccess<'de> {
    /// Reads the next map key into `seed`, returning `false` at end.
    fn erased_next_key_seed(
        &mut self,
        seed: &mut dyn ErasedDeserializeSeed<'de>,
    ) -> Result<bool, DeError>;
    /// Reads the next map value into `seed`.
    fn erased_next_value_seed(
        &mut self,
        seed: &mut dyn ErasedDeserializeSeed<'de>,
    ) -> Result<(), DeError>;
    /// Reads the next map entry into `kseed` and `vseed`, returning `false` at end.
    fn erased_next_entry_seed(
        &mut self,
        kseed: &mut dyn ErasedDeserializeSeed<'de>,
        vseed: &mut dyn ErasedDeserializeSeed<'de>,
    ) -> Result<bool, DeError>;
    /// Returns the size hint, if known.
    fn erased_size_hint(&self) -> Option<usize>;
}

/// Object-safe [`VariantAccess`].
pub trait ErasedVariantAccess<'de> {
    /// Completes a unit variant.
    fn erased_unit_variant(self: Box<Self>) -> Result<(), DeError>;
    /// Reads a newtype variant payload into `seed`.
    fn erased_newtype_variant_seed(
        self: Box<Self>,
        seed: &mut dyn ErasedDeserializeSeed<'de>,
    ) -> Result<(), DeError>;
    /// Reads a tuple variant payload into `visitor`.
    fn erased_tuple_variant(
        self: Box<Self>,
        len: usize,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Reads a struct variant payload into `visitor`.
    fn erased_struct_variant(
        self: Box<Self>,
        fields: &'static [&'static str],
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
}

/// Object-safe [`EnumAccess`].
pub trait ErasedEnumAccess<'de> {
    /// Reads the variant discriminant into `seed` and returns the variant payload reader.
    fn erased_variant_seed(
        &mut self,
        seed: &mut dyn ErasedDeserializeSeed<'de>,
    ) -> Result<Box<dyn ErasedVariantAccess<'de> + '_>, DeError>;
}

/// One deserialization event delivered to an [`ErasedVisitor`].
pub enum VisitEvent<'a, 'de> {
    /// A `bool`.
    Bool(bool),
    /// A signed integer widened to `i64`.
    I64(i64),
    /// An unsigned integer widened to `u64`.
    U64(u64),
    /// A floating-point number widened to `f64`.
    F64(f64),
    /// A borrowed string.
    Str(&'a str),
    /// A `'de`-borrowed string.
    BorrowedStr(&'de str),
    /// An owned string.
    String(String),
    /// Borrowed bytes.
    Bytes(&'a [u8]),
    /// `None`.
    None,
    /// `Some`.
    Some(&'a mut dyn ErasedDeserializer<'de>),
    /// `()`.
    Unit,
    /// A newtype struct.
    NewtypeStruct(&'a mut dyn ErasedDeserializer<'de>),
    /// A sequence.
    Seq(&'a mut dyn ErasedSeqAccess<'de>),
    /// A map.
    Map(&'a mut dyn ErasedMapAccess<'de>),
    /// An enum.
    Enum(&'a mut dyn ErasedEnumAccess<'de>),
}

/// Object-safe [`Visitor`].
pub trait ErasedVisitor<'de> {
    /// Formats the expectation description.
    fn erased_expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result;
    /// Visits one deserialization event.
    fn erased_visit(&mut self, event: VisitEvent<'_, 'de>) -> Result<(), DeError>;
}

/// Object-safe [`Deserializer`].
pub trait ErasedDeserializer<'de> {
    /// Drives `deserialize_any`.
    fn erased_deserialize_any(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_bool`.
    fn erased_deserialize_bool(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_i8`.
    fn erased_deserialize_i8(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_i16`.
    fn erased_deserialize_i16(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_i32`.
    fn erased_deserialize_i32(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_i64`.
    fn erased_deserialize_i64(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_i128`.
    fn erased_deserialize_i128(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_u8`.
    fn erased_deserialize_u8(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_u16`.
    fn erased_deserialize_u16(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_u32`.
    fn erased_deserialize_u32(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_u64`.
    fn erased_deserialize_u64(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_u128`.
    fn erased_deserialize_u128(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_f32`.
    fn erased_deserialize_f32(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_f64`.
    fn erased_deserialize_f64(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_char`.
    fn erased_deserialize_char(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_str`.
    fn erased_deserialize_str(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_string`.
    fn erased_deserialize_string(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_bytes`.
    fn erased_deserialize_bytes(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_byte_buf`.
    fn erased_deserialize_byte_buf(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_option`.
    fn erased_deserialize_option(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_unit`.
    fn erased_deserialize_unit(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_unit_struct`.
    fn erased_deserialize_unit_struct(
        &mut self,
        name: &'static str,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_newtype_struct`.
    fn erased_deserialize_newtype_struct(
        &mut self,
        name: &'static str,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_seq`.
    fn erased_deserialize_seq(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_tuple`.
    fn erased_deserialize_tuple(
        &mut self,
        len: usize,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_tuple_struct`.
    fn erased_deserialize_tuple_struct(
        &mut self,
        name: &'static str,
        len: usize,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_map`.
    fn erased_deserialize_map(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_struct`.
    fn erased_deserialize_struct(
        &mut self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_enum`.
    fn erased_deserialize_enum(
        &mut self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_identifier`.
    fn erased_deserialize_identifier(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Drives `deserialize_ignored_any`.
    fn erased_deserialize_ignored_any(
        &mut self,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError>;
    /// Reports whether the underlying deserializer is human-readable.
    fn erased_is_human_readable(&self) -> bool;
}

/// Concrete [`Deserializer`] forwarding into a type-erased [`ErasedDeserializer`].
pub struct DeAdapter<'a, 'de>(pub &'a mut dyn ErasedDeserializer<'de>);

struct SeedSlot<S, T> {
    seed: Option<S>,
    output: Option<T>,
}

impl<S, T> SeedSlot<S, T> {
    fn new(seed: S) -> Self {
        Self {
            seed: Some(seed),
            output: None,
        }
    }

    fn produced(self, missing: &'static str) -> Result<T, DeError> {
        self.output.ok_or_else(|| de::Error::custom(missing))
    }
}

impl<'de, S: DeserializeSeed<'de>> SeedSlot<S, S::Value> {
    fn run(
        seed: S,
        missing: &'static str,
        drive: impl FnOnce(&mut dyn ErasedDeserializeSeed<'de>) -> Result<(), DeError>,
    ) -> Result<S::Value, DeError> {
        let mut slot = Self::new(seed);
        drive(&mut slot)?;
        slot.produced(missing)
    }

    fn run_optional(
        seed: S,
        missing: &'static str,
        drive: impl FnOnce(&mut dyn ErasedDeserializeSeed<'de>) -> Result<bool, DeError>,
    ) -> Result<Option<S::Value>, DeError> {
        let mut slot = Self::new(seed);
        let found = drive(&mut slot)?;
        found.then(|| slot.produced(missing)).transpose()
    }
}

impl<'de, S: DeserializeSeed<'de>> ErasedDeserializeSeed<'de> for SeedSlot<S, S::Value> {
    fn erased_deserialize(
        &mut self,
        deserializer: &mut dyn ErasedDeserializer<'de>,
    ) -> Result<(), DeError> {
        let seed = self.seed.take().ok_or_else(DeError::consumed)?;
        self.output = Some(seed.deserialize(DeAdapter(deserializer))?);
        Ok(())
    }
}

trait VisitorSlotExt<'de, V: Visitor<'de>>: ErasedVisitor<'de> + Sized {
    fn new_slot(visitor: V) -> Self;
    fn take_output(self) -> Option<V::Value>;

    fn run(
        visitor: V,
        missing: &'static str,
        drive: impl FnOnce(&mut dyn ErasedVisitor<'de>) -> Result<(), DeError>,
    ) -> Result<V::Value, DeError> {
        let mut slot = Self::new_slot(visitor);
        drive(&mut slot)?;
        slot.take_output().ok_or_else(|| de::Error::custom(missing))
    }
}

struct VisitorSlot<V, T> {
    visitor: Option<V>,
    output: Option<T>,
}

impl<'de, V: Visitor<'de>> VisitorSlotExt<'de, V> for VisitorSlot<V, V::Value> {
    fn new_slot(visitor: V) -> Self {
        Self {
            visitor: Some(visitor),
            output: None,
        }
    }

    fn take_output(self) -> Option<V::Value> {
        self.output
    }
}

impl<'de, V: Visitor<'de>> VisitorSlot<V, V::Value> {
    fn take(&mut self) -> Result<V, DeError> {
        self.visitor.take().ok_or_else(DeError::consumed)
    }

    fn store(&mut self, result: Result<V::Value, DeError>) -> Result<(), DeError> {
        self.output = Some(result?);
        Ok(())
    }
}

struct SeqAdapter<'a, 'de>(&'a mut dyn ErasedSeqAccess<'de>);

impl<'de> SeqAccess<'de> for SeqAdapter<'_, 'de> {
    type Error = DeError;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, DeError> {
        SeedSlot::run_optional(seed, "erased sequence seed produced no value", |slot| {
            self.0.erased_next_element_seed(slot)
        })
    }

    fn size_hint(&self) -> Option<usize> {
        self.0.erased_size_hint()
    }
}

struct MapAdapter<'a, 'de>(&'a mut dyn ErasedMapAccess<'de>);

impl<'de> MapAccess<'de> for MapAdapter<'_, 'de> {
    type Error = DeError;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, DeError> {
        SeedSlot::run_optional(seed, "erased map key seed produced no value", |slot| {
            self.0.erased_next_key_seed(slot)
        })
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, DeError> {
        SeedSlot::run(seed, "erased map value seed produced no value", |slot| {
            self.0.erased_next_value_seed(slot)
        })
    }

    fn next_entry_seed<K: DeserializeSeed<'de>, V: DeserializeSeed<'de>>(
        &mut self,
        kseed: K,
        vseed: V,
    ) -> Result<Option<(K::Value, V::Value)>, DeError> {
        let mut kslot = SeedSlot::new(kseed);
        let mut vslot = SeedSlot::new(vseed);
        if self.0.erased_next_entry_seed(&mut kslot, &mut vslot)? {
            let key = kslot.produced("erased map key seed produced no value")?;
            let value = vslot.produced("erased map value seed produced no value")?;
            Ok(Some((key, value)))
        } else {
            Ok(None)
        }
    }

    fn size_hint(&self) -> Option<usize> {
        self.0.erased_size_hint()
    }
}

struct VariantAdapter<'a, 'de>(Box<dyn ErasedVariantAccess<'de> + 'a>);

impl<'de> VariantAccess<'de> for VariantAdapter<'_, 'de> {
    type Error = DeError;

    fn unit_variant(self) -> Result<(), DeError> {
        self.0.erased_unit_variant()
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, DeError> {
        SeedSlot::run(seed, "erased newtype variant produced no value", |slot| {
            self.0.erased_newtype_variant_seed(slot)
        })
    }

    fn tuple_variant<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value, DeError> {
        SeqVisitorSlot::run(visitor, "erased tuple variant produced no value", |slot| {
            self.0.erased_tuple_variant(len, slot)
        })
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, DeError> {
        StructVisitorSlot::run(visitor, "erased struct variant produced no value", |slot| {
            self.0.erased_struct_variant(fields, slot)
        })
    }
}

struct EnumAdapter<'a, 'de>(&'a mut dyn ErasedEnumAccess<'de>);

impl<'a, 'de> EnumAccess<'de> for EnumAdapter<'a, 'de> {
    type Error = DeError;
    type Variant = VariantAdapter<'a, 'de>;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), DeError> {
        let mut slot = SeedSlot::new(seed);
        let variant = self.0.erased_variant_seed(&mut slot)?;
        let value = slot.produced("erased enum seed produced no value")?;
        Ok((value, VariantAdapter(variant)))
    }
}

struct ErasedExpected<'a, 'de>(&'a dyn ErasedVisitor<'de>);

impl de::Expected for ErasedExpected<'_, '_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.erased_expecting(formatter)
    }
}

fn unexpected_visit_event<'de>(
    event: VisitEvent<'_, 'de>,
    visitor: &dyn ErasedVisitor<'de>,
) -> DeError {
    let expected = ErasedExpected(visitor);
    match event {
        VisitEvent::Bool(value) => de::Error::invalid_type(de::Unexpected::Bool(value), &expected),
        VisitEvent::I64(value) => de::Error::invalid_type(de::Unexpected::Signed(value), &expected),
        VisitEvent::U64(value) => {
            de::Error::invalid_type(de::Unexpected::Unsigned(value), &expected)
        }
        VisitEvent::F64(value) => de::Error::invalid_type(de::Unexpected::Float(value), &expected),
        VisitEvent::Str(value) | VisitEvent::BorrowedStr(value) => {
            de::Error::invalid_type(de::Unexpected::Str(value), &expected)
        }
        VisitEvent::String(value) => {
            de::Error::invalid_type(de::Unexpected::Str(&value), &expected)
        }
        VisitEvent::Bytes(value) => {
            de::Error::invalid_type(de::Unexpected::Bytes(value), &expected)
        }
        VisitEvent::None | VisitEvent::Some(_) => {
            de::Error::invalid_type(de::Unexpected::Option, &expected)
        }
        VisitEvent::Unit => de::Error::invalid_type(de::Unexpected::Unit, &expected),
        VisitEvent::NewtypeStruct(_) => {
            de::Error::invalid_type(de::Unexpected::NewtypeStruct, &expected)
        }
        VisitEvent::Seq(_) => de::Error::invalid_type(de::Unexpected::Seq, &expected),
        VisitEvent::Map(_) => de::Error::invalid_type(de::Unexpected::Map, &expected),
        VisitEvent::Enum(_) => de::Error::invalid_type(de::Unexpected::Enum, &expected),
    }
}

impl<'de, V: Visitor<'de>> ErasedVisitor<'de> for VisitorSlot<V, V::Value> {
    fn erased_expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.visitor {
            Some(visitor) => visitor.expecting(formatter),
            None => formatter.write_str("a value"),
        }
    }

    fn erased_visit(&mut self, event: VisitEvent<'_, 'de>) -> Result<(), DeError> {
        let visitor = self.take()?;
        let result = match event {
            VisitEvent::Bool(value) => visitor.visit_bool(value),
            VisitEvent::I64(value) => visitor.visit_i64(value),
            VisitEvent::U64(value) => visitor.visit_u64(value),
            VisitEvent::F64(value) => visitor.visit_f64(value),
            VisitEvent::Str(value) => visitor.visit_str(value),
            VisitEvent::BorrowedStr(value) => visitor.visit_borrowed_str(value),
            VisitEvent::String(value) => visitor.visit_string(value),
            VisitEvent::Bytes(value) => visitor.visit_bytes(value),
            VisitEvent::None => visitor.visit_none(),
            VisitEvent::Some(deserializer) => visitor.visit_some(DeAdapter(deserializer)),
            VisitEvent::Unit => visitor.visit_unit(),
            VisitEvent::NewtypeStruct(deserializer) => {
                visitor.visit_newtype_struct(DeAdapter(deserializer))
            }
            VisitEvent::Seq(seq) => visitor.visit_seq(SeqAdapter(seq)),
            VisitEvent::Map(map) => visitor.visit_map(MapAdapter(map)),
            VisitEvent::Enum(data) => visitor.visit_enum(EnumAdapter(data)),
        };
        self.store(result)
    }
}

macro_rules! specialized_visitor_slot {
    ($name:ident, |$visitor:ident, $event:ident| { $($pat:pat => $arm:expr),* $(,)? }) => {
        struct $name<V, T> {
            visitor: Option<V>,
            output: Option<T>,
        }

        impl<'de, V: Visitor<'de>> VisitorSlotExt<'de, V> for $name<V, V::Value> {
            fn new_slot(visitor: V) -> Self {
                Self {
                    visitor: Some(visitor),
                    output: None,
                }
            }

            fn take_output(self) -> Option<V::Value> {
                self.output
            }
        }

        impl<'de, V: Visitor<'de>> ErasedVisitor<'de> for $name<V, V::Value> {
            fn erased_expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                match &self.visitor {
                    Some(visitor) => visitor.expecting(formatter),
                    None => formatter.write_str("a value"),
                }
            }

            fn erased_visit(&mut self, $event: VisitEvent<'_, 'de>) -> Result<(), DeError> {
                match $event {
                    $(
                        $pat => {
                            let $visitor = self.visitor.take().ok_or_else(DeError::consumed)?;
                            self.output = Some($arm?);
                            Ok(())
                        }
                    )*
                    other => Err(unexpected_visit_event(other, self)),
                }
            }
        }
    };
}

specialized_visitor_slot!(BoolVisitorSlot, |visitor, event| {
    VisitEvent::Bool(value) => visitor.visit_bool(value),
});

specialized_visitor_slot!(NumVisitorSlot, |visitor, event| {
    VisitEvent::I64(value) => visitor.visit_i64(value),
    VisitEvent::U64(value) => visitor.visit_u64(value),
    VisitEvent::F64(value) => visitor.visit_f64(value),
});

specialized_visitor_slot!(StrVisitorSlot, |visitor, event| {
    VisitEvent::Str(value) => visitor.visit_str(value),
    VisitEvent::BorrowedStr(value) => visitor.visit_borrowed_str(value),
    VisitEvent::String(value) => visitor.visit_string(value),
});

specialized_visitor_slot!(BytesVisitorSlot, |visitor, event| {
    VisitEvent::Bytes(value) => visitor.visit_bytes(value),
    VisitEvent::Str(value) => visitor.visit_str(value),
    VisitEvent::BorrowedStr(value) => visitor.visit_borrowed_str(value),
    VisitEvent::String(value) => visitor.visit_string(value),
    VisitEvent::Seq(seq) => visitor.visit_seq(SeqAdapter(seq)),
});

specialized_visitor_slot!(OptionVisitorSlot, |visitor, event| {
    VisitEvent::None => visitor.visit_none(),
    VisitEvent::Some(deserializer) => visitor.visit_some(DeAdapter(deserializer)),
    VisitEvent::Unit => visitor.visit_unit(),
});

specialized_visitor_slot!(UnitVisitorSlot, |visitor, event| {
    VisitEvent::Unit => visitor.visit_unit(),
    VisitEvent::None => visitor.visit_none(),
});

specialized_visitor_slot!(NewtypeVisitorSlot, |visitor, event| {
    VisitEvent::NewtypeStruct(deserializer) => visitor.visit_newtype_struct(DeAdapter(deserializer)),
});

specialized_visitor_slot!(SeqVisitorSlot, |visitor, event| {
    VisitEvent::Seq(seq) => visitor.visit_seq(SeqAdapter(seq)),
});

specialized_visitor_slot!(MapVisitorSlot, |visitor, event| {
    VisitEvent::Map(map) => visitor.visit_map(MapAdapter(map)),
});

specialized_visitor_slot!(StructVisitorSlot, |visitor, event| {
    VisitEvent::Seq(seq) => visitor.visit_seq(SeqAdapter(seq)),
    VisitEvent::Map(map) => visitor.visit_map(MapAdapter(map)),
});

specialized_visitor_slot!(EnumVisitorSlot, |visitor, event| {
    VisitEvent::Enum(data) => visitor.visit_enum(EnumAdapter(data)),
});

specialized_visitor_slot!(IdentVisitorSlot, |visitor, event| {
    VisitEvent::Str(value) => visitor.visit_str(value),
    VisitEvent::BorrowedStr(value) => visitor.visit_borrowed_str(value),
    VisitEvent::String(value) => visitor.visit_string(value),
    VisitEvent::Bytes(value) => visitor.visit_bytes(value),
    VisitEvent::U64(value) => visitor.visit_u64(value),
});

macro_rules! forward_de_adapter {
    ($($method:ident => $erased:ident ($($arg:ident: $ty:ty),*) via $slot:ident),* $(,)?) => {$(
        fn $method<V: Visitor<'de>>(self, $($arg: $ty,)* visitor: V) -> Result<V::Value, DeError> {
            $slot::run(visitor, "erased visitor produced no value", |slot| {
                self.0.$erased($($arg,)* slot)
            })
        }
    )*};
}

impl<'de> Deserializer<'de> for DeAdapter<'_, 'de> {
    type Error = DeError;

    forward_de_adapter!(
        deserialize_any => erased_deserialize_any() via VisitorSlot,
        deserialize_bool => erased_deserialize_bool() via BoolVisitorSlot,
        deserialize_i8 => erased_deserialize_i8() via NumVisitorSlot,
        deserialize_i16 => erased_deserialize_i16() via NumVisitorSlot,
        deserialize_i32 => erased_deserialize_i32() via NumVisitorSlot,
        deserialize_i64 => erased_deserialize_i64() via NumVisitorSlot,
        deserialize_i128 => erased_deserialize_i128() via NumVisitorSlot,
        deserialize_u8 => erased_deserialize_u8() via NumVisitorSlot,
        deserialize_u16 => erased_deserialize_u16() via NumVisitorSlot,
        deserialize_u32 => erased_deserialize_u32() via NumVisitorSlot,
        deserialize_u64 => erased_deserialize_u64() via NumVisitorSlot,
        deserialize_u128 => erased_deserialize_u128() via NumVisitorSlot,
        deserialize_f32 => erased_deserialize_f32() via NumVisitorSlot,
        deserialize_f64 => erased_deserialize_f64() via NumVisitorSlot,
        deserialize_char => erased_deserialize_char() via StrVisitorSlot,
        deserialize_str => erased_deserialize_str() via StrVisitorSlot,
        deserialize_string => erased_deserialize_string() via StrVisitorSlot,
        deserialize_bytes => erased_deserialize_bytes() via BytesVisitorSlot,
        deserialize_byte_buf => erased_deserialize_byte_buf() via BytesVisitorSlot,
        deserialize_option => erased_deserialize_option() via OptionVisitorSlot,
        deserialize_unit => erased_deserialize_unit() via UnitVisitorSlot,
        deserialize_unit_struct => erased_deserialize_unit_struct(name: &'static str) via UnitVisitorSlot,
        deserialize_newtype_struct => erased_deserialize_newtype_struct(name: &'static str) via NewtypeVisitorSlot,
        deserialize_seq => erased_deserialize_seq() via SeqVisitorSlot,
        deserialize_tuple => erased_deserialize_tuple(len: usize) via SeqVisitorSlot,
        deserialize_tuple_struct => erased_deserialize_tuple_struct(name: &'static str, len: usize) via SeqVisitorSlot,
        deserialize_map => erased_deserialize_map() via MapVisitorSlot,
        deserialize_struct => erased_deserialize_struct(name: &'static str, fields: &'static [&'static str]) via StructVisitorSlot,
        deserialize_enum => erased_deserialize_enum(name: &'static str, variants: &'static [&'static str]) via EnumVisitorSlot,
        deserialize_identifier => erased_deserialize_identifier() via IdentVisitorSlot,
        deserialize_ignored_any => erased_deserialize_ignored_any() via VisitorSlot,
    );

    fn is_human_readable(&self) -> bool {
        self.0.erased_is_human_readable()
    }
}

fn with_error_slot<E: de::Error>(
    call: impl FnOnce(&mut Option<E>) -> Result<(), DeError>,
) -> Result<(), E> {
    let mut error = None;
    call(&mut error).map_err(|de_error| de_error.into_error(error))
}

struct WrapSeed<'a, 'de>(&'a mut dyn ErasedDeserializeSeed<'de>);

impl<'de> DeserializeSeed<'de> for WrapSeed<'_, 'de> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        with_error_slot(|error| {
            self.0
                .erased_deserialize(&mut ConcreteDeserializer::new(deserializer, error))
        })
    }
}

struct ConcreteAccess<'a, 'de, A, E> {
    inner: A,
    error: &'a mut Option<E>,
    _marker: std::marker::PhantomData<&'de ()>,
}

impl<'a, A, E: fmt::Display> ConcreteAccess<'a, '_, A, E> {
    fn new(inner: A, error: &'a mut Option<E>) -> Self {
        Self {
            inner,
            error,
            _marker: std::marker::PhantomData,
        }
    }

    fn check<T>(&mut self, call: impl FnOnce(&mut A) -> Result<T, E>) -> Result<T, DeError> {
        keep_error(self.error, call(&mut self.inner), DeError::inner)
    }

    fn check_some<T>(
        &mut self,
        call: impl FnOnce(&mut A) -> Result<Option<T>, E>,
    ) -> Result<bool, DeError> {
        Ok(self.check(call)?.is_some())
    }

    fn into_check<T>(self, call: impl FnOnce(A) -> Result<T, E>) -> Result<T, DeError> {
        let result = call(self.inner);
        keep_error(self.error, result, DeError::inner)
    }
}

impl<'de, A: SeqAccess<'de>> ErasedSeqAccess<'de> for ConcreteAccess<'_, 'de, A, A::Error> {
    fn erased_next_element_seed(
        &mut self,
        seed: &mut dyn ErasedDeserializeSeed<'de>,
    ) -> Result<bool, DeError> {
        self.check_some(|inner| inner.next_element_seed(WrapSeed(seed)))
    }

    fn erased_size_hint(&self) -> Option<usize> {
        self.inner.size_hint()
    }
}

impl<'de, A: MapAccess<'de>> ErasedMapAccess<'de> for ConcreteAccess<'_, 'de, A, A::Error> {
    fn erased_next_key_seed(
        &mut self,
        seed: &mut dyn ErasedDeserializeSeed<'de>,
    ) -> Result<bool, DeError> {
        self.check_some(|inner| inner.next_key_seed(WrapSeed(seed)))
    }

    fn erased_next_value_seed(
        &mut self,
        seed: &mut dyn ErasedDeserializeSeed<'de>,
    ) -> Result<(), DeError> {
        self.check(|inner| inner.next_value_seed(WrapSeed(seed)))
    }

    fn erased_next_entry_seed(
        &mut self,
        kseed: &mut dyn ErasedDeserializeSeed<'de>,
        vseed: &mut dyn ErasedDeserializeSeed<'de>,
    ) -> Result<bool, DeError> {
        self.check_some(|inner| inner.next_entry_seed(WrapSeed(kseed), WrapSeed(vseed)))
    }

    fn erased_size_hint(&self) -> Option<usize> {
        self.inner.size_hint()
    }
}

impl<'de, A: VariantAccess<'de>> ErasedVariantAccess<'de> for ConcreteAccess<'_, 'de, A, A::Error> {
    fn erased_unit_variant(self: Box<Self>) -> Result<(), DeError> {
        (*self).into_check(VariantAccess::unit_variant)
    }

    fn erased_newtype_variant_seed(
        self: Box<Self>,
        seed: &mut dyn ErasedDeserializeSeed<'de>,
    ) -> Result<(), DeError> {
        (*self).into_check(|inner| inner.newtype_variant_seed(WrapSeed(seed)))
    }

    fn erased_tuple_variant(
        self: Box<Self>,
        len: usize,
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError> {
        (*self).into_check(|inner| inner.tuple_variant(len, WrapVisitor(visitor)))
    }

    fn erased_struct_variant(
        self: Box<Self>,
        fields: &'static [&'static str],
        visitor: &mut dyn ErasedVisitor<'de>,
    ) -> Result<(), DeError> {
        (*self).into_check(|inner| inner.struct_variant(fields, WrapVisitor(visitor)))
    }
}

struct ConcreteEnumAccess<'a, 'de, A: EnumAccess<'de>> {
    inner: Option<A>,
    error: &'a mut Option<A::Error>,
    _marker: std::marker::PhantomData<&'de ()>,
}

impl<'a, 'de, A: EnumAccess<'de>> ConcreteEnumAccess<'a, 'de, A> {
    fn new(inner: A, error: &'a mut Option<A::Error>) -> Self {
        Self {
            inner: Some(inner),
            error,
            _marker: std::marker::PhantomData,
        }
    }
}

impl<'de, A: EnumAccess<'de>> ErasedEnumAccess<'de> for ConcreteEnumAccess<'_, 'de, A> {
    fn erased_variant_seed(
        &mut self,
        seed: &mut dyn ErasedDeserializeSeed<'de>,
    ) -> Result<Box<dyn ErasedVariantAccess<'de> + '_>, DeError> {
        let inner = self.inner.take().ok_or_else(DeError::consumed)?;
        let result = inner.variant_seed(WrapSeed(seed));
        let ((), variant) = keep_error(self.error, result, DeError::inner)?;
        Ok(Box::new(ConcreteAccess::new(variant, &mut *self.error)))
    }
}

struct WrapVisitor<'a, 'de>(&'a mut dyn ErasedVisitor<'de>);

impl<'de> WrapVisitor<'_, 'de> {
    fn visit_narrowed<T, E: de::Error>(
        self,
        narrow: Option<T>,
        label: &'static str,
        visit: fn(Self, T) -> Result<(), E>,
    ) -> Result<(), E> {
        match narrow {
            Some(value) => visit(self, value),
            None => Err(E::invalid_type(de::Unexpected::Other(label), &self)),
        }
    }

    fn visit_de<D: Deserializer<'de>>(
        self,
        deserializer: D,
        event: for<'b> fn(&'b mut dyn ErasedDeserializer<'de>) -> VisitEvent<'b, 'de>,
    ) -> Result<(), D::Error> {
        with_error_slot(|error| {
            let mut concrete = ConcreteDeserializer::new(deserializer, error);
            self.0.erased_visit(event(&mut concrete))
        })
    }
}

impl<'de> Visitor<'de> for WrapVisitor<'_, 'de> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.erased_expecting(formatter)
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<(), E> {
        self.0
            .erased_visit(VisitEvent::Bool(value))
            .map_err(|err| err.into_error(None))
    }

    fn visit_i8<E: de::Error>(self, value: i8) -> Result<(), E> {
        self.visit_i64(i64::from(value))
    }

    fn visit_i16<E: de::Error>(self, value: i16) -> Result<(), E> {
        self.visit_i64(i64::from(value))
    }

    fn visit_i32<E: de::Error>(self, value: i32) -> Result<(), E> {
        self.visit_i64(i64::from(value))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<(), E> {
        self.0
            .erased_visit(VisitEvent::I64(value))
            .map_err(|err| err.into_error(None))
    }

    fn visit_i128<E: de::Error>(self, value: i128) -> Result<(), E> {
        self.visit_narrowed(
            i64::try_from(value).ok(),
            "128-bit integer",
            Self::visit_i64,
        )
    }

    fn visit_u8<E: de::Error>(self, value: u8) -> Result<(), E> {
        self.visit_u64(u64::from(value))
    }

    fn visit_u16<E: de::Error>(self, value: u16) -> Result<(), E> {
        self.visit_u64(u64::from(value))
    }

    fn visit_u32<E: de::Error>(self, value: u32) -> Result<(), E> {
        self.visit_u64(u64::from(value))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<(), E> {
        self.0
            .erased_visit(VisitEvent::U64(value))
            .map_err(|err| err.into_error(None))
    }

    fn visit_u128<E: de::Error>(self, value: u128) -> Result<(), E> {
        self.visit_narrowed(
            u64::try_from(value).ok(),
            "128-bit unsigned integer",
            Self::visit_u64,
        )
    }

    fn visit_f32<E: de::Error>(self, value: f32) -> Result<(), E> {
        self.visit_f64(f64::from(value))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<(), E> {
        self.0
            .erased_visit(VisitEvent::F64(value))
            .map_err(|err| err.into_error(None))
    }

    fn visit_char<E: de::Error>(self, value: char) -> Result<(), E> {
        let mut buf = [0u8; 4];
        self.visit_str(value.encode_utf8(&mut buf))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<(), E> {
        self.0
            .erased_visit(VisitEvent::Str(value))
            .map_err(|err| err.into_error(None))
    }

    fn visit_borrowed_str<E: de::Error>(self, value: &'de str) -> Result<(), E> {
        self.0
            .erased_visit(VisitEvent::BorrowedStr(value))
            .map_err(|err| err.into_error(None))
    }

    fn visit_string<E: de::Error>(self, value: String) -> Result<(), E> {
        self.0
            .erased_visit(VisitEvent::String(value))
            .map_err(|err| err.into_error(None))
    }

    fn visit_bytes<E: de::Error>(self, value: &[u8]) -> Result<(), E> {
        self.0
            .erased_visit(VisitEvent::Bytes(value))
            .map_err(|err| err.into_error(None))
    }

    fn visit_borrowed_bytes<E: de::Error>(self, value: &'de [u8]) -> Result<(), E> {
        self.visit_bytes(value)
    }

    fn visit_byte_buf<E: de::Error>(self, value: Vec<u8>) -> Result<(), E> {
        self.visit_bytes(&value)
    }

    fn visit_none<E: de::Error>(self) -> Result<(), E> {
        self.0
            .erased_visit(VisitEvent::None)
            .map_err(|err| err.into_error(None))
    }

    fn visit_unit<E: de::Error>(self) -> Result<(), E> {
        self.0
            .erased_visit(VisitEvent::Unit)
            .map_err(|err| err.into_error(None))
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        self.visit_de(deserializer, |d| VisitEvent::Some(d))
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        self.visit_de(deserializer, |d| VisitEvent::NewtypeStruct(d))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<(), A::Error> {
        with_error_slot(|error| {
            self.0
                .erased_visit(VisitEvent::Seq(&mut ConcreteAccess::new(seq, error)))
        })
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<(), A::Error> {
        with_error_slot(|error| {
            self.0
                .erased_visit(VisitEvent::Map(&mut ConcreteAccess::new(map, error)))
        })
    }

    fn visit_enum<A: EnumAccess<'de>>(self, data: A) -> Result<(), A::Error> {
        with_error_slot(|error| {
            self.0
                .erased_visit(VisitEvent::Enum(&mut ConcreteEnumAccess::new(data, error)))
        })
    }
}

struct ConcreteDeserializer<'a, 'de, D: Deserializer<'de>> {
    inner: Option<D>,
    error: &'a mut Option<D::Error>,
    _marker: std::marker::PhantomData<&'de ()>,
}

impl<'a, 'de, D: Deserializer<'de>> ConcreteDeserializer<'a, 'de, D> {
    fn new(inner: D, error: &'a mut Option<D::Error>) -> Self {
        Self {
            inner: Some(inner),
            error,
            _marker: std::marker::PhantomData,
        }
    }
}

macro_rules! forward_erased_de {
    ($($erased:ident => $method:ident ($($arg:ident: $ty:ty),*)),* $(,)?) => {$(
        fn $erased(&mut self, $($arg: $ty,)* visitor: &mut dyn ErasedVisitor<'de>) -> Result<(), DeError> {
            let inner = self.inner.take().ok_or_else(DeError::consumed)?;
            let result = inner.$method($($arg,)* WrapVisitor(visitor));
            keep_error(&mut self.error, result, DeError::inner)
        }
    )*};
}

/// Implements [`ErasedDeserializer`] for a holder of `inner` and its `error` slot.
macro_rules! impl_erased_deserializer {
    ($holder:ty) => {
        impl<'de, D: Deserializer<'de>> ErasedDeserializer<'de> for $holder {
            forward_erased_de!(
                erased_deserialize_any => deserialize_any(),
                erased_deserialize_bool => deserialize_bool(),
                erased_deserialize_i8 => deserialize_i8(),
                erased_deserialize_i16 => deserialize_i16(),
                erased_deserialize_i32 => deserialize_i32(),
                erased_deserialize_i64 => deserialize_i64(),
                erased_deserialize_i128 => deserialize_i128(),
                erased_deserialize_u8 => deserialize_u8(),
                erased_deserialize_u16 => deserialize_u16(),
                erased_deserialize_u32 => deserialize_u32(),
                erased_deserialize_u64 => deserialize_u64(),
                erased_deserialize_u128 => deserialize_u128(),
                erased_deserialize_f32 => deserialize_f32(),
                erased_deserialize_f64 => deserialize_f64(),
                erased_deserialize_char => deserialize_char(),
                erased_deserialize_str => deserialize_str(),
                erased_deserialize_string => deserialize_string(),
                erased_deserialize_bytes => deserialize_bytes(),
                erased_deserialize_byte_buf => deserialize_byte_buf(),
                erased_deserialize_option => deserialize_option(),
                erased_deserialize_unit => deserialize_unit(),
                erased_deserialize_unit_struct => deserialize_unit_struct(name: &'static str),
                erased_deserialize_newtype_struct => deserialize_newtype_struct(name: &'static str),
                erased_deserialize_seq => deserialize_seq(),
                erased_deserialize_tuple => deserialize_tuple(len: usize),
                erased_deserialize_tuple_struct => deserialize_tuple_struct(name: &'static str, len: usize),
                erased_deserialize_map => deserialize_map(),
                erased_deserialize_struct => deserialize_struct(name: &'static str, fields: &'static [&'static str]),
                erased_deserialize_enum => deserialize_enum(name: &'static str, variants: &'static [&'static str]),
                erased_deserialize_identifier => deserialize_identifier(),
                erased_deserialize_ignored_any => deserialize_ignored_any(),
            );

            fn erased_is_human_readable(&self) -> bool {
                self.inner
                    .as_ref()
                    .is_none_or(Deserializer::is_human_readable)
            }
        }
    };
}

impl_erased_deserializer!(ConcreteDeserializer<'_, 'de, D>);

/// Stack guard holding an erased [`Deserializer`] and its concrete error slot.
pub struct DeGuard<'de, D: Deserializer<'de>> {
    inner: Option<D>,
    error: Option<D::Error>,
    _marker: std::marker::PhantomData<&'de ()>,
}

impl<'de, D: Deserializer<'de>> DeGuard<'de, D> {
    /// Wraps `deserializer` for type-erased deserialization.
    pub const fn new(deserializer: D) -> Self {
        Self {
            inner: Some(deserializer),
            error: None,
            _marker: std::marker::PhantomData,
        }
    }

    /// Borrows a [`DeAdapter`] backed by the stored deserializer.
    pub fn adapter(&mut self) -> DeAdapter<'_, 'de> {
        DeAdapter(self)
    }

    /// Converts the erased result back into the concrete deserializer's error type.
    pub fn finish<T>(mut self, result: Result<T, DeError>) -> Result<T, D::Error> {
        match result {
            Ok(value) => Ok(value),
            Err(de_error) => Err(de_error.into_error(self.error.take())),
        }
    }
}

impl_erased_deserializer!(DeGuard<'de, D>);

/// Deserializes `T` through a [`DeAdapter`] backed by `deserializer`.
pub fn deserialize<'de, T: serde::Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<T, D::Error> {
    let mut guard = DeGuard::new(deserializer);
    let value = T::deserialize(guard.adapter());
    guard.finish(value)
}

/// Deserializes `T` through a [`DeAdapter`] using a non-generic reader `read`.
pub fn deserialize_with<'de, T, D: Deserializer<'de>>(
    deserializer: D,
    read: fn(DeAdapter<'_, 'de>) -> Result<T, DeError>,
) -> Result<T, D::Error> {
    let mut guard = DeGuard::new(deserializer);
    let value = read(guard.adapter());
    guard.finish(value)
}

/// `error` without the text position the parser appends to its message.
///
/// A reader of text that it wrote itself, or that another reader cut out of
/// a larger text, states a refusal the way a reader of the value would: the
/// position would name a place in text the caller never sees.
pub fn without_position(error: serde_json::Error) -> serde_json::Error {
    if error.line() == 0 {
        return error;
    }
    let text = error.to_string();
    let position = format!(" at line {} column {}", error.line(), error.column());
    match text.strip_suffix(&position) {
        Some(stated) => de::Error::custom(stated),
        None => error,
    }
}

/// Returns a JSON deserializer over `text` with `serde_json`'s recursion limit
/// disabled, for callers that bound nesting themselves and call `.end()`.
pub fn str_deserializer(text: &str) -> serde_json::Deserializer<serde_json::de::StrRead<'_>> {
    let mut deserializer = serde_json::Deserializer::from_str(text);
    deserializer.disable_recursion_limit();
    deserializer
}

pub(crate) fn finish_json_str<T>(
    read: Result<T, serde_json::Error>,
    mut deserializer: serde_json::Deserializer<serde_json::de::StrRead<'_>>,
) -> Result<T, serde_json::Error> {
    read.and_then(|value| deserializer.end().map(|()| value))
        .map_err(without_position)
}

/// Reads `T` from JSON text whose writer bounded its nesting: the parser's
/// recursion limit is lifted, text after the value is refused, and a refusal
/// carries no text position ([`without_position`]).
///
/// Every typed read in the workspace goes through `serde_json`'s `StrRead`
/// deserializer, so each type's read compiles once.
///
/// # Errors
///
/// Returns the refusal of `T`, or of text after the value.
pub fn from_json_str<T: de::DeserializeOwned>(text: &str) -> Result<T, serde_json::Error> {
    let mut deserializer = str_deserializer(text);
    let parsed = T::deserialize(&mut deserializer);
    finish_json_str(parsed, deserializer)
}

/// Deserializes `T` from a [`serde_json::Value`] by writing the value as text
/// and reading it with [`from_json_str`], so `T` compiles no read against
/// `serde_json::Value`'s deserializer.
pub fn from_json_value<T: de::DeserializeOwned>(
    value: &serde_json::Value,
) -> Result<T, serde_json::Error> {
    let text = serde_json::to_string(value)?;
    from_json_str(&text)
}

/// Deserializes `T` from UTF-8 JSON bytes with `serde_json::from_str`, so
/// `T` compiles its read against `StrRead`, the deserializer every other
/// typed read uses, and not against `SliceRead` as well.
pub fn from_json_slice<T: de::DeserializeOwned>(slice: &[u8]) -> Result<T, serde_json::Error> {
    let text = std::str::from_utf8(slice).map_err(de::Error::custom)?;
    serde_json::from_str(text)
}

/// Drop-in JSON helpers matching `serde_json`'s free-function signatures while
/// routing serialization through [`SerAdapter`] and deserialization through
/// `serde_json`'s `StrRead` deserializer.
pub mod json {
    use serde::{de::DeserializeOwned, Serialize};

    /// Streams compact JSON without allocating a document-sized byte vector.
    pub fn to_writer<T: ?Sized + Serialize>(
        writer: &mut dyn std::io::Write,
        value: &T,
    ) -> serde_json::Result<()> {
        let mut serializer = serde_json::Serializer::new(writer);
        let body: &dyn Fn(super::SerAdapter<'_>) -> Result<(), super::SerError> =
            &|adapter| value.serialize(adapter);
        super::serialize_with(&mut serializer, body)
    }

    /// Serializes `value` into a [`serde_json::Value`] via [`super::to_json_value`].
    pub fn to_value<T: Serialize>(value: T) -> serde_json::Result<serde_json::Value> {
        super::to_json_value(&value)
    }

    /// Deserializes `T` from `value` via [`super::from_json_value`],
    /// consuming `value` as `serde_json::from_value` does.
    pub fn from_value<T: DeserializeOwned>(value: serde_json::Value) -> serde_json::Result<T> {
        let read = super::from_json_value(&value);
        drop(value);
        read
    }

    /// Serializes `value` into a compact JSON string via [`super::to_json_string`].
    pub fn to_string<T: ?Sized + Serialize>(value: &T) -> serde_json::Result<String> {
        super::to_json_string(value)
    }

    /// Serializes `value` into a pretty-printed JSON string via
    /// [`super::to_json_string_pretty`].
    pub fn to_string_pretty<T: ?Sized + Serialize>(value: &T) -> serde_json::Result<String> {
        super::to_json_string_pretty(value)
    }

    /// Serializes `value` into compact JSON bytes via [`super::to_json_vec`].
    pub fn to_vec<T: ?Sized + Serialize>(value: &T) -> serde_json::Result<Vec<u8>> {
        super::to_json_vec(value)
    }

    /// Serializes `value` into pretty-printed JSON bytes via
    /// [`super::to_json_vec_pretty`].
    pub fn to_vec_pretty<T: ?Sized + Serialize>(value: &T) -> serde_json::Result<Vec<u8>> {
        super::to_json_vec_pretty(value)
    }

    /// Deserializes `T` from UTF-8 JSON bytes via [`super::from_json_slice`].
    pub fn from_slice<T: DeserializeOwned>(slice: &[u8]) -> serde_json::Result<T> {
        super::from_json_slice(slice)
    }
}
