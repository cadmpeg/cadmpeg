// SPDX-License-Identifier: Apache-2.0
//! Value representations and the value bytes they point to (spec §9.6,
//! §9.7).

use cadmpeg_core::CodecError;

use super::{encode, unsupported, Crate};
use crate::text::half;
use crate::text::syntax::{Dictionary, DictionaryValue, ListOp, Numbers, Packed, Reference, Value};
use crate::text::value::{
    round_f32, round_to, typed, Component, Components, Shape, Typed, ValueType,
};
use crate::usdc::integers::Width;
use crate::usdc::value::{
    ARRAY_BIT, COMPRESSED_BIT, INLINED_BIT, LIST_EXPLICIT, LIST_VECTORS, MIN_COMPRESSED_ARRAY,
    TYPE_SHIFT,
};

// resource-cap: MAX_REAL_TABLE = N
const MAX_REAL_TABLE: usize = 1024;
const REAL_TABLE_RATIO: usize = 4;

/// Value types of the representations this writer builds (spec §9.6).
pub(super) mod ty {
    pub(in crate::usdc) const BOOL: u8 = 1;
    pub(in crate::usdc) const STRING: u8 = 10;
    pub(in crate::usdc) const TOKEN: u8 = 11;
    pub(in crate::usdc) const DICTIONARY: u8 = 31;
    pub(in crate::usdc) const TOKEN_LIST_OP: u8 = 32;
    pub(in crate::usdc) const STRING_LIST_OP: u8 = 33;
    pub(in crate::usdc) const PATH_LIST_OP: u8 = 34;
    pub(in crate::usdc) const REFERENCE_LIST_OP: u8 = 35;
    pub(in crate::usdc) const TOKEN_VECTOR: u8 = 41;
    pub(in crate::usdc) const SPECIFIER: u8 = 42;
    pub(in crate::usdc) const PERMISSION: u8 = 43;
    pub(in crate::usdc) const VARIABILITY: u8 = 44;
    pub(in crate::usdc) const VARIANT_SELECTIONS: u8 = 45;
    pub(in crate::usdc) const TIME_SAMPLES: u8 = 46;
    pub(in crate::usdc) const DOUBLE_VECTOR: u8 = 48;
    pub(in crate::usdc) const LAYER_OFFSET_VECTOR: u8 = 49;
    pub(in crate::usdc) const STRING_VECTOR: u8 = 50;
    pub(in crate::usdc) const VALUE_BLOCK: u8 = 51;
    pub(in crate::usdc) const PAYLOAD_LIST_OP: u8 = 55;
}

pub(in crate::usdc) fn rep(ty: u8, payload: u64, array: bool, inlined: bool) -> u64 {
    let mut out = (u64::from(ty) << TYPE_SHIFT) | payload;
    if array {
        out |= ARRAY_BIT;
    }
    if inlined {
        out |= INLINED_BIT;
    }
    out
}

/// The value type that stores a value of text type `name`: a time code is a
/// double before 0.9.0.
fn stored_type(name: &str) -> Option<ValueType> {
    ValueType::parse(if name == "timecode" { "double" } else { name })
}

/// `values` in an integer type.
fn narrowed<T: TryFrom<i128>>(values: &[i128]) -> Result<Vec<T>, CodecError> {
    let narrow = |value: &i128| T::try_from(*value);
    let narrowed: Result<Vec<T>, _> = values.iter().map(narrow).collect();
    narrowed.map_err(|_| unsupported("an integer outside its type"))
}

impl Crate {
    fn here(&self) -> u64 {
        cadmpeg_core::decode::u64_from_index(self.out.len())
    }

    pub(super) fn typed_value(
        &mut self,
        value: &Value,
        type_name: &str,
        array: bool,
    ) -> Result<u64, CodecError> {
        if let (true, Value::Packed(packed), Some(kind)) = (array, value, stored_type(type_name)) {
            if let Some(rep) = self.direct(packed, kind)? {
                return Ok(rep);
            }
        }
        let typed = typed(value, type_name, array)
            .map_err(|error| CodecError::malformed(format_args!("{type_name} value: {error}")))?;
        self.typed(&typed, type_name)
    }

    fn direct(&mut self, packed: &Packed, kind: ValueType) -> Result<Option<u64>, CodecError> {
        let width = packed.width;
        if width == 0 || kind.shape.components() != width || kind.shape == Shape::Quaternion {
            return Ok(None);
        }
        let start = self.here();
        let mut repr = rep(kind.number, start, true, false);
        let count = |out: &mut Vec<u8>, n: usize| {
            out.extend_from_slice(&cadmpeg_core::decode::u64_from_index(n / width).to_le_bytes());
        };
        match (&packed.numbers, kind.component) {
            (Numbers::DirectCompressedI32 { len, body }, Component::I32 | Component::U32)
                if width == 1 =>
            {
                count(&mut self.out, *len);
                self.out.extend_from_slice(body);
                repr |= COMPRESSED_BIT;
            }
            (Numbers::DirectU32(values), Component::I32 | Component::U32) => {
                if kind.component == Component::I32 && values.iter().any(|&v| v.cast_signed() < 0) {
                    return Err(unsupported("an integer outside its type"));
                }
                count(&mut self.out, values.len());
                if width == 1 && values.len() >= MIN_COMPRESSED_ARRAY {
                    encode::integers(values, &mut self.out)?;
                    repr |= COMPRESSED_BIT;
                } else {
                    self.out.reserve(values.len() * 4);
                    for v in values {
                        self.out.extend_from_slice(&v.to_le_bytes());
                    }
                }
            }
            (Numbers::DirectConstU32 { value, len }, Component::I32 | Component::U32)
                if width == 1 =>
            {
                if kind.component == Component::I32 && value.cast_signed() < 0 {
                    return Err(unsupported("an integer outside its type"));
                }
                count(&mut self.out, *len);
                if *len >= MIN_COMPRESSED_ARRAY {
                    encode::deltas(
                        std::iter::repeat_n(*value, *len),
                        Width::Bits32,
                        &mut self.out,
                    )?;
                    repr |= COMPRESSED_BIT;
                } else {
                    for _ in 0..*len {
                        self.out.extend_from_slice(&value.to_le_bytes());
                    }
                }
            }
            (Numbers::DirectF32(values), Component::F32) if width > 1 => {
                count(&mut self.out, values.len());
                self.out.reserve(values.len() * 4);
                for v in values {
                    self.out.extend_from_slice(&v.to_le_bytes());
                }
            }
            (Numbers::DirectF64(values), Component::F64) => {
                count(&mut self.out, values.len());
                if width == 1
                    && values.len() >= MIN_COMPRESSED_ARRAY
                    && compress_reals(values, Component::F64, &mut self.out)?
                {
                    repr |= COMPRESSED_BIT;
                } else {
                    self.out.reserve(values.len() * 8);
                    for v in values {
                        self.out.extend_from_slice(&v.to_le_bytes());
                    }
                }
            }
            _ => return Ok(None),
        }
        Ok(Some(repr))
    }

    fn typed(&mut self, typed: &Typed, type_name: &str) -> Result<u64, CodecError> {
        let kind = stored_type(type_name)
            .ok_or_else(|| unsupported(&format!("the value type {type_name}")))?;
        let ty = kind.number;
        let quaternion = kind.shape == Shape::Quaternion;
        let components = match &typed.components {
            Components::Texts(texts) => {
                let indices = texts
                    .iter()
                    .map(|text| match kind.component {
                        Component::Token => self.token(text),
                        Component::Asset if !typed.array => self.token(text),
                        _ => self.string(text),
                    })
                    .collect();
                Lane::Indices(indices)
            }
            Components::Bools(flags) => {
                Lane::Integers(flags.iter().map(|flag| i128::from(*flag)).collect())
            }
            Components::Integers(values) => Lane::Integers(values.clone()),
            Components::Reals(values) => Lane::Reals(values.clone()),
        };
        let width = kind.shape.components();
        if !typed.array && kind.shape == Shape::Scalar && kind.component.size() <= 4 {
            let bits = match (&components, kind.component) {
                (Lane::Indices(indices), _) => indices.first().copied().unwrap_or(0),
                (Lane::Integers(values), _) => {
                    let value = values.first().copied().unwrap_or(0);
                    u32::try_from(value)
                        .or_else(|_| i32::try_from(value).map(i32::cast_unsigned))
                        .map_err(|_| unsupported("an integer outside its type"))?
                }
                (Lane::Reals(values), Component::F16) => u32::from(half::encode(round_f32(
                    values.first().copied().unwrap_or(0.0),
                ))),
                (Lane::Reals(values), _) => {
                    round_f32(values.first().copied().unwrap_or(0.0)).to_bits()
                }
            };
            return Ok(rep(ty, u64::from(bits), false, true));
        }
        let count = components.len() / width.max(1);
        if typed.array && count == 0 {
            return Ok(rep(ty, 0, true, false));
        }
        if typed.array && kind.shape == Shape::Scalar && count >= MIN_COMPRESSED_ARRAY {
            if let Some(body) = compressed(&components, kind.component)? {
                let start = self.here();
                self.out.extend_from_slice(&body);
                return Ok(rep(ty, start, true, false) | COMPRESSED_BIT);
            }
        }
        let start = self.here();
        if typed.array {
            self.out
                .extend_from_slice(&cadmpeg_core::decode::u64_from_index(count).to_le_bytes());
        }
        for element in 0..count {
            for position in 0..width {
                // A quaternion is stored (i, j, k, real); its text form is
                // (real, i, j, k).
                let source = if quaternion {
                    element * width + (position + 1) % 4
                } else {
                    element * width + position
                };
                self.component(&components, source, kind.component)?;
            }
        }
        Ok(rep(ty, start, typed.array, false))
    }

    fn component(
        &mut self,
        lane: &Lane,
        at: usize,
        component: Component,
    ) -> Result<(), CodecError> {
        match (lane, component) {
            (Lane::Indices(indices), _) => {
                self.out.extend_from_slice(&indices[at].to_le_bytes());
            }
            (Lane::Integers(values), _) => {
                let value = values[at];
                let range = || unsupported("an integer outside its type");
                match component {
                    Component::Bool | Component::U8 => {
                        self.out.push(u8::try_from(value).map_err(|_| range())?);
                    }
                    Component::I32 => self.out.extend_from_slice(
                        &i32::try_from(value).map_err(|_| range())?.to_le_bytes(),
                    ),
                    Component::U32 => self.out.extend_from_slice(
                        &u32::try_from(value).map_err(|_| range())?.to_le_bytes(),
                    ),
                    Component::I64 => self.out.extend_from_slice(
                        &i64::try_from(value).map_err(|_| range())?.to_le_bytes(),
                    ),
                    _ => self.out.extend_from_slice(
                        &u64::try_from(value).map_err(|_| range())?.to_le_bytes(),
                    ),
                }
            }
            (Lane::Reals(values), Component::F16) => {
                self.out
                    .extend_from_slice(&half::encode(round_f32(values[at])).to_le_bytes());
            }
            (Lane::Reals(values), Component::F32) => self
                .out
                .extend_from_slice(&round_f32(values[at]).to_le_bytes()),
            (Lane::Reals(values), _) => self.out.extend_from_slice(&values[at].to_le_bytes()),
        }
        Ok(())
    }

    fn counted_vector<T>(
        &mut self,
        ty: u8,
        items: &[T],
        mut write: impl FnMut(&mut Vec<u8>, &T),
    ) -> u64 {
        let start = self.here();
        self.out
            .extend_from_slice(&cadmpeg_core::decode::u64_from_index(items.len()).to_le_bytes());
        for item in items {
            write(&mut self.out, item);
        }
        rep(ty, start, false, false)
    }

    fn index_vector(&mut self, ty: u8, items: &[u32]) -> u64 {
        self.counted_vector(ty, items, |out, item| {
            out.extend_from_slice(&item.to_le_bytes());
        })
    }

    pub(super) fn token_vector(&mut self, names: &[String]) -> u64 {
        let items: Vec<u32> = names.iter().map(|name| self.token(name)).collect();
        self.index_vector(ty::TOKEN_VECTOR, &items)
    }

    pub(super) fn string_vector(&mut self, names: &[String]) -> u64 {
        let items: Vec<u32> = names.iter().map(|name| self.string(name)).collect();
        self.index_vector(ty::STRING_VECTOR, &items)
    }

    pub(super) fn double_vector(&mut self, values: &[f64]) -> u64 {
        self.counted_vector(ty::DOUBLE_VECTOR, values, |out, value| {
            out.extend_from_slice(&value.to_le_bytes());
        })
    }

    pub(super) fn layer_offsets(&mut self, offsets: &[(f64, f64)]) -> u64 {
        self.counted_vector(ty::LAYER_OFFSET_VECTOR, offsets, |out, (offset, scale)| {
            out.extend_from_slice(&offset.to_le_bytes());
            out.extend_from_slice(&scale.to_le_bytes());
        })
    }

    pub(super) fn selections(&mut self, pairs: &[(String, String)]) -> u64 {
        let indices: Vec<(u32, u32)> = pairs
            .iter()
            .map(|(set, variant)| (self.string(set), self.string(variant)))
            .collect();
        let start = self.here();
        self.out
            .extend_from_slice(&cadmpeg_core::decode::u64_from_index(indices.len()).to_le_bytes());
        for (set, variant) in indices {
            self.out.extend_from_slice(&set.to_le_bytes());
            self.out.extend_from_slice(&variant.to_le_bytes());
        }
        rep(ty::VARIANT_SELECTIONS, start, false, false)
    }

    fn dictionary_record(&mut self, dictionary: &Dictionary) -> Result<Vec<u8>, CodecError> {
        let mut entries = Vec::new();
        for entry in &dictionary.entries {
            let value = match &entry.value {
                DictionaryValue::Typed {
                    type_name,
                    array,
                    value,
                } => self.typed_value(value, type_name, *array)?,
                DictionaryValue::Dictionary(inner) => self.dictionary(inner)?,
            };
            entries.push((self.string(&entry.key), value));
        }
        let mut record = cadmpeg_core::decode::u64_from_index(entries.len())
            .to_le_bytes()
            .to_vec();
        for (key, value) in entries {
            record.extend_from_slice(&key.to_le_bytes());
            record.extend_from_slice(&8_i64.to_le_bytes());
            record.extend_from_slice(&value.to_le_bytes());
        }
        Ok(record)
    }

    pub(super) fn dictionary(&mut self, dictionary: &Dictionary) -> Result<u64, CodecError> {
        if dictionary.entries.is_empty() {
            return Ok(rep(ty::DICTIONARY, 0, false, true));
        }
        let record = self.dictionary_record(dictionary)?;
        let start = self.here();
        self.out.extend_from_slice(&record);
        Ok(rep(ty::DICTIONARY, start, false, false))
    }

    pub(super) fn list_op(
        &mut self,
        ty: u8,
        parts: &[(Option<ListOp>, Vec<ListItem<'_>>)],
    ) -> Result<u64, CodecError> {
        let mut header = 0;
        let mut vectors: [Option<(usize, Vec<u8>)>; 6] = Default::default();
        for (op, items) in parts {
            for ((bit, stored), vector) in LIST_VECTORS.iter().zip(&mut vectors) {
                if stored != op {
                    continue;
                }
                header |= bit | if op.is_none() { LIST_EXPLICIT } else { 0 };
                let (count, bytes) = vector.get_or_insert_default();
                *count += items.len();
                for item in items {
                    self.list_item(item, bytes)?;
                }
            }
        }
        let start = self.here();
        self.out.push(header);
        for (count, bytes) in vectors.iter().flatten() {
            self.out
                .extend_from_slice(&cadmpeg_core::decode::u64_from_index(*count).to_le_bytes());
            self.out.extend_from_slice(bytes);
        }
        Ok(rep(ty, start, false, false))
    }

    fn list_item(&mut self, item: &ListItem<'_>, out: &mut Vec<u8>) -> Result<(), CodecError> {
        match item {
            ListItem::Token(name) => out.extend_from_slice(&self.token(name).to_le_bytes()),
            ListItem::String(name) => out.extend_from_slice(&self.string(name).to_le_bytes()),
            ListItem::Path(path) => out.extend_from_slice(&self.path(path)?.to_le_bytes()),
            ListItem::Reference(reference, payload) => {
                let custom = match (&reference.custom_data, payload) {
                    (Some(dictionary), false) => Some(self.dictionary_record(dictionary)?),
                    (None, false) => Some(0_u64.to_le_bytes().to_vec()),
                    _ => None,
                };
                out.extend_from_slice(
                    &self
                        .string(reference.asset.as_deref().unwrap_or(""))
                        .to_le_bytes(),
                );
                let path = match reference.prim_path.as_deref() {
                    Some(path) => self.path(path)?,
                    None => Crate::empty_path(),
                };
                out.extend_from_slice(&path.to_le_bytes());
                let offset = reference.offset.map_or(0.0, |number| number.float);
                let scale = reference.scale.map_or(1.0, |number| number.float);
                out.extend_from_slice(&offset.to_le_bytes());
                out.extend_from_slice(&scale.to_le_bytes());
                if let Some(custom) = custom {
                    out.extend_from_slice(&custom);
                }
            }
        }
        Ok(())
    }

    /// Time samples (spec §9.7): the boxed sample times, then the offset
    /// to the sample count and the sample representations.
    pub(super) fn time_samples(&mut self, times: &[f64], values: &[u64]) -> u64 {
        let times = self.double_vector(times);
        let start = self.here();
        self.out.extend_from_slice(&8_i64.to_le_bytes());
        self.out.extend_from_slice(&times.to_le_bytes());
        self.out.extend_from_slice(&8_i64.to_le_bytes());
        self.out
            .extend_from_slice(&cadmpeg_core::decode::u64_from_index(values.len()).to_le_bytes());
        for value in values {
            self.out.extend_from_slice(&value.to_le_bytes());
        }
        rep(ty::TIME_SAMPLES, start, false, false)
    }
}

fn real_bytes(value: f64, component: Component) -> Vec<u8> {
    match component {
        Component::F16 => half::encode(round_f32(value)).to_le_bytes().to_vec(),
        Component::F32 => round_f32(value).to_le_bytes().to_vec(),
        _ => value.to_le_bytes().to_vec(),
    }
}

fn exact_integer(value: f64) -> Option<i32> {
    cadmpeg_core::convert::truncate_f64_to_i32(value).filter(|integer| {
        f64::from(*integer) == value && (value != 0.0 || value.is_sign_positive())
    })
}

/// The compressed array data (spec §9.7) of a scalar array of `component`
/// with `lane` elements, or `None` when no compressed form holds it.
fn compressed(lane: &Lane, component: Component) -> Result<Option<Vec<u8>>, CodecError> {
    let mut out = cadmpeg_core::decode::u64_from_index(lane.len())
        .to_le_bytes()
        .to_vec();
    match (lane, component) {
        (Lane::Integers(values), Component::I32) => {
            encode::integers(&narrowed::<i32>(values)?, &mut out)?;
        }
        (Lane::Integers(values), Component::U32) => {
            encode::integers(&narrowed::<u32>(values)?, &mut out)?;
        }
        (Lane::Integers(values), Component::I64) => {
            let values = narrowed::<i64>(values)?;
            encode::deltas(values.iter().copied(), Width::Bits64, &mut out)?;
        }
        (Lane::Integers(values), Component::U64) => {
            let values = narrowed::<u64>(values)?;
            let values = values.iter().map(|value| value.cast_signed());
            encode::deltas(values, Width::Bits64, &mut out)?;
        }
        (Lane::Reals(values), Component::F16 | Component::F32 | Component::F64) => {
            if !compress_reals(values, component, &mut out)? {
                return Ok(None);
            }
        }
        _ => return Ok(None),
    }
    Ok(Some(out))
}

fn compress_reals(
    values: &[f64],
    component: Component,
    out: &mut Vec<u8>,
) -> Result<bool, CodecError> {
    let mut integers = Vec::new();
    let mut integral = true;
    let mut table = Vec::new();
    let mut slots = super::FastMap::default();
    let mut indices = Vec::new();
    let mut tabulate = true;
    for &v in values {
        let value = round_to(v, component);
        if integral {
            if let Some(i) = exact_integer(value) {
                integers.push(i);
            } else {
                integral = false;
            }
        }
        if tabulate {
            let next = i32::try_from(table.len()).map_err(|_| unsupported("a real table index"))?;
            let i = *slots.entry(value.to_bits()).or_insert_with(|| {
                table.push(value);
                next
            });
            tabulate =
                table.len() <= MAX_REAL_TABLE && table.len() * REAL_TABLE_RATIO < values.len();
            indices.push(i);
        }
        if !integral && !tabulate {
            return Ok(false);
        }
    }
    if integral {
        out.push(b'i');
        encode::integers(&integers, out)?;
    } else {
        out.push(b't');
        out.extend_from_slice(
            &u32::try_from(table.len())
                .map_err(|_| unsupported("a real table index"))?
                .to_le_bytes(),
        );
        for value in table {
            out.extend_from_slice(&real_bytes(value, component));
        }
        encode::integers(&indices, out)?;
    }
    Ok(true)
}

enum Lane {
    Indices(Vec<u32>),
    Integers(Vec<i128>),
    Reals(Vec<f64>),
}

impl Lane {
    fn len(&self) -> usize {
        match self {
            Self::Indices(values) => values.len(),
            Self::Integers(values) => values.len(),
            Self::Reals(values) => values.len(),
        }
    }
}

pub(super) enum ListItem<'a> {
    Token(&'a str),
    String(&'a str),
    Path(&'a str),
    Reference(&'a Reference, bool),
}

#[cfg(test)]
mod tests;
