// SPDX-License-Identifier: Apache-2.0
//! Value representations (spec §9.6, §9.7).
//!
//! A field's value is a 64-bit representation: flag bits, a type, and a
//! payload. The payload holds the value itself or the layer offset of its
//! bytes. [`Unpacker::unpack`] reads a representation into a [`Datum`],
//! whose scalar and array values use the value syntax of the text grammar.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use super::integers::{self, Width};
use super::sections::{self, absolute, Structure, Version};
use crate::text::half;
use crate::text::syntax::{
    Dictionary, DictionaryEntry, DictionaryValue, ListOp, Number, Numbers, Packed, Reference, Value,
};
use crate::text::value::{typed, Component, Shape, ValueType};

pub(in crate::usdc) const ARRAY_BIT: u64 = 1 << 63;
pub(in crate::usdc) const INLINED_BIT: u64 = 1 << 62;
pub(in crate::usdc) const COMPRESSED_BIT: u64 = 1 << 61;
const ARRAY_EDIT_BIT: u64 = 1 << 60;
pub(in crate::usdc) const TYPE_SHIFT: u32 = 48;
const PAYLOAD_MASK: u64 = (1 << 48) - 1;
/// Representation bits 56 to 59, which no field uses.
const UNUSED_BITS: u64 = 0xF << 56;
const INLINE_MASK: u64 = 0xFFFF_FFFF;
pub(in crate::usdc) const MIN_COMPRESSED_ARRAY: usize = 16;
const ELEMENT_CHARGE: u64 = 8;
const LEGACY_CONFIG_VARIABILITY: u32 = 2;

const RANK_REMOVED: Version = [0, 5, 0];
const COMPRESSED_INTEGERS: Version = [0, 5, 0];
const COMPRESSED_REALS: Version = [0, 6, 0];
const WIDE_ARRAY_SIZE: Version = [0, 7, 0];
const PAYLOAD_OFFSET: Version = [0, 8, 0];

/// The type numbers of the value representations (spec §9.6) that
/// [`ValueType::numbered`] does not give, and of the three that the writer
/// names.
pub(in crate::usdc) mod ty {
    use crate::text::value::ValueType;

    pub(in crate::usdc) const BOOL: u8 = ValueType::BOOL.number;
    pub(in crate::usdc) const STRING: u8 = ValueType::STRING.number;
    pub(in crate::usdc) const TOKEN: u8 = ValueType::TOKEN.number;
    pub(in crate::usdc) const DICTIONARY: u8 = 31;
    pub(in crate::usdc) const TOKEN_LIST_OP: u8 = 32;
    pub(in crate::usdc) const STRING_LIST_OP: u8 = 33;
    pub(in crate::usdc) const PATH_LIST_OP: u8 = 34;
    pub(in crate::usdc) const REFERENCE_LIST_OP: u8 = 35;
    pub(in crate::usdc) const INT_LIST_OP: u8 = 36;
    pub(in crate::usdc) const INT64_LIST_OP: u8 = 37;
    pub(in crate::usdc) const UINT_LIST_OP: u8 = 38;
    pub(in crate::usdc) const UINT64_LIST_OP: u8 = 39;
    pub(in crate::usdc) const PATH_VECTOR: u8 = 40;
    pub(in crate::usdc) const TOKEN_VECTOR: u8 = 41;
    pub(in crate::usdc) const SPECIFIER: u8 = 42;
    pub(in crate::usdc) const PERMISSION: u8 = 43;
    pub(in crate::usdc) const VARIABILITY: u8 = 44;
    pub(in crate::usdc) const VARIANT_SELECTIONS: u8 = 45;
    pub(in crate::usdc) const TIME_SAMPLES: u8 = 46;
    pub(in crate::usdc) const PAYLOAD: u8 = 47;
    pub(in crate::usdc) const DOUBLE_VECTOR: u8 = 48;
    pub(in crate::usdc) const LAYER_OFFSET_VECTOR: u8 = 49;
    pub(in crate::usdc) const STRING_VECTOR: u8 = 50;
    pub(in crate::usdc) const VALUE_BLOCK: u8 = 51;
    pub(in crate::usdc) const BOXED_VALUE: u8 = 52;
    pub(in crate::usdc) const UNREGISTERED_VALUE: u8 = 53;
    pub(in crate::usdc) const UNREGISTERED_LIST_OP: u8 = 54;
    pub(in crate::usdc) const PAYLOAD_LIST_OP: u8 = 55;
    pub(in crate::usdc) const RELOCATES: u8 = 58;
    pub(in crate::usdc) const SPLINE: u8 = 59;
    pub(in crate::usdc) const ANIMATION_BLOCK: u8 = 60;
    pub(in crate::usdc) const DURATION: u8 = 61;
}

/// The list-operation header bit that makes the list explicit (spec §9.7).
pub(in crate::usdc) const LIST_EXPLICIT: u8 = 1;
/// The header bit of each item vector, in stored order (spec §9.7).
pub(in crate::usdc) const LIST_VECTORS: [(u8, Option<ListOp>); 6] = [
    (1 << 1, None),
    (1 << 2, Some(ListOp::Add)),
    (1 << 5, Some(ListOp::Prepend)),
    (1 << 6, Some(ListOp::Append)),
    (1 << 3, Some(ListOp::Delete)),
    (1 << 4, Some(ListOp::Reorder)),
];

impl Component {
    pub(super) const fn size(self) -> usize {
        match self {
            Self::Bool | Self::U8 => 1,
            Self::F16 => 2,
            Self::I32 | Self::U32 | Self::F32 | Self::String | Self::Token | Self::Asset => 4,
            Self::I64 | Self::U64 | Self::F64 => 8,
        }
    }

    const fn width(self) -> Width {
        match self {
            Self::I64 | Self::U64 => Width::Bits64,
            _ => Width::Bits32,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ListOpValue<T> {
    pub(super) parts: Vec<(Option<ListOp>, Vec<T>)>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Item {
    Value(Value),
    Path(String),
    Reference(Reference),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Datum {
    Value {
        type_name: &'static str,
        array: bool,
        value: Value,
    },
    Dictionary(Dictionary),
    ListOp(ListOpValue<Item>),
    Paths(Vec<String>),
    Tokens(Vec<String>),
    Strings(Vec<String>),
    Doubles(Vec<f64>),
    LayerOffsets(Vec<(f64, f64)>),
    Specifier(u32),
    Permission(u32),
    Variability(u32),
    Selections(Vec<(String, String)>),
    TimeSamples(Vec<(f64, Datum)>),
    Payload(Reference),
    Relocates(Vec<(String, String)>),
    Block,
    AnimationBlock,
    Unread(&'static str),
}

fn malformed(what: &str) -> CodecError {
    CodecError::malformed(format_args!("corrupt USDC value: {what}"))
}

pub(super) const fn real(float: f64) -> Value {
    Value::Number(Number {
        float,
        integer: None,
    })
}

fn integer(value: i128) -> Value {
    let float = i64::try_from(value)
        .ok()
        .and_then(cadmpeg_core::convert::f64_from_i64)
        .or_else(|| {
            u64::try_from(value)
                .ok()
                .and_then(cadmpeg_core::convert::f64_from_u64)
        })
        .unwrap_or(f64::NAN);
    Value::Number(Number {
        float,
        integer: Some(value),
    })
}

fn table_entry<T>(table: &[T], index: u64) -> Result<&T, CodecError> {
    usize::try_from(index)
        .ok()
        .and_then(|index| table.get(index))
        .ok_or_else(|| malformed("a token, string, or path index exceeds its table"))
}

fn bool_value(value: bool) -> Value {
    Value::Identifier(if value { "true" } else { "false" }.to_owned())
}

fn shaped(shape: Shape, mut components: Vec<Value>) -> Value {
    match shape {
        Shape::Scalar => components.pop().unwrap_or(Value::List(Vec::new())),
        Shape::Vector(_) => Value::Tuple(components),
        Shape::Quaternion => {
            components.rotate_right(1);
            Value::Tuple(components)
        }
        Shape::Matrix(order) => {
            let rows = order.rows();
            let mut out = Vec::new();
            let mut rest = components.into_iter();
            for _ in 0..rows {
                out.push(Value::Tuple(rest.by_ref().take(rows).collect()));
            }
            Value::Tuple(out)
        }
    }
}

/// Moves `view` by the stored offset, which counts from its own position.
fn seek_relative(view: &mut View<'_>) -> Result<(), CodecError> {
    let start = view.position();
    let offset = view.req_i64_le()?;
    i64::try_from(start)
        .ok()
        .and_then(|start| start.checked_add(offset))
        .and_then(|target| usize::try_from(target).ok())
        .and_then(|target| view.seek(target))
        .ok_or_else(|| malformed("a value offset is out of range"))
}

pub(super) struct Unpacker<'s, 'a> {
    ctx: &'s DecodeContext<'a>,
    structure: &'s Structure<'a>,
    paths: &'s [Option<String>],
    pub(super) unread: BTreeSet<&'static str>,
}

impl<'s, 'a> Unpacker<'s, 'a> {
    pub(super) fn new(
        ctx: &'s DecodeContext<'a>,
        structure: &'s Structure<'a>,
        paths: &'s [Option<String>],
    ) -> Self {
        Self {
            ctx,
            structure,
            paths,
            unread: BTreeSet::new(),
        }
    }

    fn version(&self) -> Version {
        self.structure.version
    }

    pub(super) fn token(&self, index: u64) -> Result<String, CodecError> {
        table_entry(&self.structure.tokens, index).cloned()
    }

    fn string(&self, index: u64) -> Result<String, CodecError> {
        let token = table_entry(&self.structure.strings, index)?;
        self.token(cadmpeg_core::decode::u64_from_index(*token))
    }

    fn path(&self, index: u64) -> Result<String, CodecError> {
        Ok(table_entry(self.paths, index)?.clone().unwrap_or_default())
    }

    fn at(&self, offset: u64) -> Result<View<'a>, CodecError> {
        let file = self.structure.file;
        let offset =
            usize::try_from(offset).map_err(|_| malformed("a value offset is out of range"))?;
        let mut view = file;
        view.seek(absolute(file, offset)?)
            .ok_or_else(|| malformed("a value offset is past the end"))?;
        Ok(view)
    }

    fn charge(&self, elements: usize) -> Result<(), CodecError> {
        let bytes = cadmpeg_core::decode::u64_from_index(elements)
            .checked_mul(ELEMENT_CHARGE)
            .ok_or_else(|| malformed("a value size overflows"))?;
        self.ctx.retain_bytes(bytes, "usdc_values")
    }

    fn count(&self, view: &mut View<'_>, size: usize) -> Result<usize, CodecError> {
        let count = sections::count(view, size, "a value count exceeds the layer")?;
        self.charge(count)?;
        Ok(count)
    }

    /// `count` elements of `kind` that the rest of `view` can hold.
    fn elements(&self, view: &View<'_>, count: u64, kind: ValueType) -> Result<usize, CodecError> {
        let element_size = kind
            .component
            .size()
            .checked_mul(kind.shape.components())
            .ok_or_else(|| malformed("an element size overflows"))?;
        let count = view
            .counted(count, element_size)
            .map(cadmpeg_core::decode::BoundedCount::get)
            .ok_or_else(|| malformed("an array exceeds the layer"))?;
        self.charge(count)?;
        Ok(count)
    }

    fn component(&self, view: &mut View<'_>, component: Component) -> Result<Value, CodecError> {
        Ok(match component {
            Component::Bool => bool_value(view.req_u8()? != 0),
            Component::U8 => integer(i128::from(view.req_u8()?)),
            Component::I32 => integer(i128::from(view.req_i32_le()?)),
            Component::U32 => integer(i128::from(view.req_u32_le()?)),
            Component::I64 => integer(i128::from(view.req_i64_le()?)),
            Component::U64 => integer(i128::from(view.req_u64_le()?)),
            Component::F16 => real(half::decode(view.req_u16_le()?)),
            Component::F32 => real(f64::from(view.req_f32_le()?)),
            Component::F64 => real(view.req_f64_le()?),
            Component::String => Value::String(self.string(u64::from(view.req_u32_le()?))?),
            Component::Token => Value::String(self.token(u64::from(view.req_u32_le()?))?),
            Component::Asset => Value::Asset(self.string(u64::from(view.req_u32_le()?))?),
        })
    }

    fn element(&self, view: &mut View<'_>, kind: ValueType) -> Result<Value, CodecError> {
        let mut components = Vec::with_capacity(kind.shape.components());
        for _ in 0..kind.shape.components() {
            components.push(self.component(view, kind.component)?);
        }
        Ok(shaped(kind.shape, components))
    }

    fn inline_component(&self, bits: u32, component: Component) -> Result<Value, CodecError> {
        let bytes = bits.to_le_bytes();
        Ok(match component {
            Component::Bool => bool_value(bytes[0] != 0),
            Component::U8 => integer(i128::from(bytes[0])),
            Component::I32 => integer(i128::from(bits.cast_signed())),
            Component::U32 => integer(i128::from(bits)),
            Component::I64 => integer(i128::from(bits.cast_signed())),
            Component::U64 => integer(i128::from(bits)),
            Component::F16 => real(half::decode(
                u16::try_from(bits & 0xFFFF).map_err(|_| malformed("an inline half"))?,
            )),
            Component::F32 | Component::F64 => real(f64::from(f32::from_bits(bits))),
            Component::String => Value::String(self.string(u64::from(bits))?),
            Component::Token => Value::String(self.token(u64::from(bits))?),
            Component::Asset => Value::Asset(self.token(u64::from(bits))?),
        })
    }

    fn scalar(&self, rep: u64, kind: ValueType) -> Result<Value, CodecError> {
        let payload = rep & PAYLOAD_MASK;
        let low = u32::try_from(payload & INLINE_MASK).map_err(|_| malformed("an inline value"))?;
        let always_inlined = kind.shape == Shape::Scalar
            && (kind.component.size() <= 4 || kind.component == Component::Asset);
        if always_inlined {
            return self.inline_component(low, kind.component);
        }
        if rep & INLINED_BIT != 0 {
            let small = low.to_le_bytes().map(u8::cast_signed);
            let small_value = |value: i8| match kind.component {
                Component::I32 | Component::I64 => integer(i128::from(value)),
                _ => real(f64::from(value)),
            };
            return Ok(match kind.shape {
                Shape::Scalar => self.inline_component(low, kind.component)?,
                Shape::Vector(count) => Value::Tuple(
                    small
                        .iter()
                        .take(count)
                        .map(|value| small_value(*value))
                        .collect(),
                ),
                Shape::Matrix(order) => {
                    let rows = order.rows();
                    let total = rows
                        .checked_mul(rows)
                        .ok_or_else(|| malformed("a matrix size overflows"))?;
                    let mut components = Vec::with_capacity(total);
                    for row in 0..rows {
                        for column in 0..rows {
                            components.push(if row == column {
                                small
                                    .get(row)
                                    .map_or(real(1.0), |value| small_value(*value))
                            } else {
                                real(0.0)
                            });
                        }
                    }
                    shaped(kind.shape, components)
                }
                Shape::Quaternion => return Err(malformed("a quaternion is inlined")),
            });
        }
        let mut view = self.at(payload)?;
        self.element(&mut view, kind)
    }

    fn array_size(&self, view: &mut View<'_>) -> Result<u64, CodecError> {
        Ok(if self.version() < WIDE_ARRAY_SIZE {
            u64::from(view.req_u32_le()?)
        } else {
            view.req_u64_le()?
        })
    }

    fn raw_elements(
        &self,
        view: &mut View<'_>,
        count: u64,
        kind: ValueType,
    ) -> Result<Vec<Value>, CodecError> {
        let count = self.elements(view, count, kind)?;
        let mut out = self.ctx.alloc_filled(count, real(0.0), "usdc_array")?;
        for slot in &mut out {
            *slot = self.element(view, kind)?;
        }
        Ok(out)
    }

    fn raw_numbers(
        &self,
        view: &mut View<'_>,
        count: u64,
        kind: ValueType,
    ) -> Result<Packed, CodecError> {
        let width = kind.shape.components();
        let count = self.elements(view, count, kind)?;
        let total = count
            .checked_mul(width)
            .ok_or_else(|| malformed("an array size overflows"))?;
        let mut numbers = if kind.component.is_real() {
            let mut out = self.ctx.alloc_filled(total, 0.0_f64, "usdc_array")?;
            for slot in &mut out {
                *slot = match kind.component {
                    Component::F16 => half::decode(view.req_u16_le()?),
                    Component::F32 => f64::from(view.req_f32_le()?),
                    _ => view.req_f64_le()?,
                };
            }
            Numbers::Reals(out)
        } else {
            let mut out = self.ctx.alloc_filled(total, 0_i128, "usdc_array")?;
            for slot in &mut out {
                *slot = match kind.component {
                    Component::U8 => i128::from(view.req_u8()?),
                    Component::I32 => i128::from(view.req_i32_le()?),
                    Component::U32 => i128::from(view.req_u32_le()?),
                    Component::I64 => i128::from(view.req_i64_le()?),
                    _ => i128::from(view.req_u64_le()?),
                };
            }
            Numbers::Integers(out)
        };
        // A quaternion is stored imaginary part first.
        if kind.shape == Shape::Quaternion {
            match &mut numbers {
                Numbers::Reals(values) => {
                    values.chunks_mut(4).for_each(|chunk| chunk.rotate_right(1));
                }
                Numbers::Integers(values) => {
                    values.chunks_mut(4).for_each(|chunk| chunk.rotate_right(1));
                }
                _ => {}
            }
        }
        let rows = match kind.shape {
            Shape::Matrix(order) => Some(order.rows()),
            _ => None,
        };
        Ok(Packed {
            numbers,
            width,
            rows,
        })
    }

    fn compressed_integers(
        &self,
        view: &mut View<'a>,
        count: usize,
        component: Component,
    ) -> Result<Vec<i128>, CodecError> {
        self.charge(count)?;
        let values = integers::read(self.ctx, view, count, component.width())?;
        values
            .into_iter()
            .map(|value| match component {
                Component::U32 => i128::from(value)
                    .checked_rem_euclid(1 << 32)
                    .ok_or_else(|| malformed("a compressed integer overflows")),
                Component::U64 => i128::from(value)
                    .checked_rem_euclid(1 << 64)
                    .ok_or_else(|| malformed("a compressed integer overflows")),
                _ => Ok(i128::from(value)),
            })
            .collect()
    }

    fn array(&self, rep: u64, kind: ValueType) -> Result<Value, CodecError> {
        let payload = rep & PAYLOAD_MASK;
        if payload == 0 {
            return Ok(Value::List(Vec::new()));
        }
        let numeric = !matches!(
            kind.component,
            Component::Bool | Component::String | Component::Token | Component::Asset
        );
        let mut view = self.at(payload)?;
        if self.version() < RANK_REMOVED {
            view.req_u32_le()?;
        }
        let count = self.array_size(&mut view)?;
        let compressed = rep & COMPRESSED_BIT != 0;
        let integers = matches!(
            kind.component,
            Component::I32 | Component::U32 | Component::I64 | Component::U64
        ) && kind.shape == Shape::Scalar;
        let reals = kind.component.is_real() && kind.shape == Shape::Scalar;
        let compressed_integers = compressed && integers && self.version() >= COMPRESSED_INTEGERS;
        let compressed_reals = compressed && reals && self.version() >= COMPRESSED_REALS;
        if !(compressed_integers || compressed_reals)
            || usize::try_from(count).is_ok_and(|count| count < MIN_COMPRESSED_ARRAY)
        {
            return if numeric {
                self.raw_numbers(&mut view, count, kind).map(Value::Packed)
            } else {
                self.raw_elements(&mut view, count, kind).map(Value::List)
            };
        }
        // A compressed sequence codes each element in at least two bits,
        // which the LZ4 framing expands at most 255 times per input byte.
        let count = usize::try_from(count)
            .ok()
            .filter(|count| {
                view.remaining()
                    .checked_mul(255)
                    .is_none_or(|reach| *count / 4 <= reach)
            })
            .ok_or_else(|| malformed("a compressed array exceeds the layer"))?;
        let packed = |numbers: Numbers| {
            Value::Packed(Packed {
                numbers,
                width: 1,
                rows: None,
            })
        };
        if compressed_integers {
            return Ok(packed(Numbers::Integers(self.compressed_integers(
                &mut view,
                count,
                kind.component,
            )?)));
        }
        match view.req_u8()? {
            b'i' => self
                .compressed_integers(&mut view, count, Component::I32)?
                .into_iter()
                .map(|value| {
                    i64::try_from(value)
                        .ok()
                        .and_then(cadmpeg_core::convert::f64_from_i64)
                        .ok_or_else(|| malformed("a compressed real exceeds binary64"))
                })
                .collect::<Result<Vec<f64>, _>>()
                .map(|values| packed(Numbers::Reals(values))),
            b't' => {
                let table_size = view.req_u32_le()?;
                let Numbers::Reals(table) = self
                    .raw_numbers(&mut view, u64::from(table_size), kind)?
                    .numbers
                else {
                    return Err(malformed("a real table holds integers"));
                };
                self.charge(count)?;
                let indices = integers::read(self.ctx, &mut view, count, Width::Bits32)?;
                indices
                    .into_iter()
                    .map(|index| {
                        usize::try_from(index)
                            .ok()
                            .and_then(|index| table.get(index))
                            .copied()
                            .ok_or_else(|| malformed("a table index exceeds the table"))
                    })
                    .collect::<Result<Vec<f64>, _>>()
                    .map(|values| packed(Numbers::Reals(values)))
            }
            _ => Err(malformed("a compressed real array has no known code")),
        }
    }

    fn u32_vector(&self, view: &mut View<'_>) -> Result<Vec<u32>, CodecError> {
        let count = self.count(view, 4)?;
        let mut out = self.ctx.alloc_filled(count, 0_u32, "usdc_vector")?;
        for slot in &mut out {
            *slot = view.req_u32_le()?;
        }
        Ok(out)
    }

    fn indexed(
        &self,
        view: &mut View<'_>,
        text: fn(&Self, u64) -> Result<String, CodecError>,
    ) -> Result<Vec<String>, CodecError> {
        self.u32_vector(view)?
            .into_iter()
            .map(|index| text(self, u64::from(index)))
            .collect()
    }

    fn layer_offset(view: &mut View<'_>) -> Result<(f64, f64), CodecError> {
        Ok((view.req_f64_le()?, view.req_f64_le()?))
    }

    fn dictionary(&mut self, view: &mut View<'a>) -> Result<Dictionary, CodecError> {
        let count = self.count(view, 16)?;
        let mut entries = Vec::new();
        for _ in 0..count {
            let key = self.string(u64::from(view.req_u32_le()?))?;
            let datum = self.boxed_value(view)?;
            match dictionary_value(datum) {
                Ok(value) => entries.push(DictionaryEntry { key, value }),
                Err(what) => {
                    self.unread.insert(what);
                }
            }
        }
        Ok(Dictionary { entries })
    }

    fn boxed_value(&mut self, view: &mut View<'a>) -> Result<Datum, CodecError> {
        seek_relative(view)?;
        let rep = view.req_u64_le()?;
        self.unpack(rep)
    }

    fn reference(&mut self, view: &mut View<'a>, payload: bool) -> Result<Reference, CodecError> {
        let asset = self.string(u64::from(view.req_u32_le()?))?;
        let prim_path = self.path(u64::from(view.req_u32_le()?))?;
        let (offset, scale) = if !payload || self.version() >= PAYLOAD_OFFSET {
            Self::layer_offset(view)?
        } else {
            (0.0, 1.0)
        };
        let custom_data = if payload {
            None
        } else {
            Some(self.dictionary(view)?).filter(|dictionary| !dictionary.entries.is_empty())
        };
        Ok(Reference {
            asset: (!asset.is_empty()).then_some(asset),
            prim_path: (!prim_path.is_empty()).then_some(prim_path),
            offset: (offset != 0.0).then_some(Number {
                float: offset,
                integer: None,
            }),
            scale: (scale != 1.0).then_some(Number {
                float: scale,
                integer: None,
            }),
            custom_data,
        })
    }

    fn list_item(&mut self, view: &mut View<'a>, ty: u8) -> Result<Item, CodecError> {
        Ok(match ty {
            ty::TOKEN_LIST_OP => {
                Item::Value(Value::String(self.token(u64::from(view.req_u32_le()?))?))
            }
            ty::STRING_LIST_OP => {
                Item::Value(Value::String(self.string(u64::from(view.req_u32_le()?))?))
            }
            ty::PATH_LIST_OP => Item::Path(self.path(u64::from(view.req_u32_le()?))?),
            ty::REFERENCE_LIST_OP => Item::Reference(self.reference(view, false)?),
            ty::PAYLOAD_LIST_OP => Item::Reference(self.reference(view, true)?),
            ty::INT_LIST_OP => Item::Value(integer(i128::from(view.req_i32_le()?))),
            ty::INT64_LIST_OP => Item::Value(integer(i128::from(view.req_i64_le()?))),
            ty::UINT_LIST_OP => Item::Value(integer(i128::from(view.req_u32_le()?))),
            _ => Item::Value(integer(i128::from(view.req_u64_le()?))),
        })
    }

    fn list_op(&mut self, view: &mut View<'a>, ty: u8) -> Result<ListOpValue<Item>, CodecError> {
        let header = view.req_u8()?;
        let mut parts = Vec::new();
        for (bit, op) in LIST_VECTORS {
            if header & bit == 0 {
                continue;
            }
            let count = self.count(view, 4)?;
            let mut items = Vec::new();
            for _ in 0..count {
                items.push(self.list_item(view, ty)?);
            }
            parts.push((op, items));
        }
        let explicit = header & LIST_EXPLICIT != 0;
        parts.retain(|(op, _)| op.is_none() == explicit);
        if explicit && parts.is_empty() {
            parts.push((None, Vec::new()));
        }
        Ok(ListOpValue { parts })
    }

    fn time_samples(&mut self, view: &mut View<'a>) -> Result<Datum, CodecError> {
        let times = match self.boxed_value(view)? {
            Datum::Doubles(times) => Some(times),
            Datum::Value {
                value, array: true, ..
            } => typed(&value, "double", true)
                .ok()
                .and_then(|times| times.reals().map(<[f64]>::to_vec)),
            _ => None,
        }
        .ok_or_else(|| malformed("the sample times are not doubles"))?;
        seek_relative(view)?;
        let count = self.count(view, 8)?;
        if count != times.len() {
            return Err(malformed("the sample times and values differ in count"));
        }
        let mut samples = Vec::new();
        for time in times {
            let rep = view.req_u64_le()?;
            samples.push((time, self.unpack(rep)?));
        }
        Ok(Datum::TimeSamples(samples))
    }

    pub(super) fn unpack(&mut self, rep: u64) -> Result<Datum, CodecError> {
        let _depth = self.ctx.enter_nested("usdc_value_nesting")?;
        if rep & UNUSED_BITS != 0 {
            return Err(malformed("a value representation sets bits 56 to 59"));
        }
        let ty = u8::try_from((rep >> TYPE_SHIFT) & 0xFF).map_err(|_| malformed("a type"))?;
        let payload = rep & PAYLOAD_MASK;
        let low = u32::try_from(payload & INLINE_MASK).map_err(|_| malformed("a payload"))?;
        if rep & ARRAY_EDIT_BIT != 0 {
            return Ok(Datum::Unread("array edit"));
        }
        if let Some(kind) = ValueType::numbered(ty) {
            let array = rep & ARRAY_BIT != 0;
            let value = if array {
                self.array(rep, kind)?
            } else {
                self.scalar(rep, kind)?
            };
            return Ok(Datum::Value {
                type_name: kind.name,
                array,
                value,
            });
        }
        let inlined = rep & INLINED_BIT != 0;
        Ok(match ty {
            ty::DICTIONARY if inlined => Datum::Dictionary(Dictionary::default()),
            ty::DICTIONARY => Datum::Dictionary(self.dictionary(&mut self.at(payload)?)?),
            ty::TOKEN_LIST_OP..=ty::UINT64_LIST_OP | ty::PAYLOAD_LIST_OP => {
                Datum::ListOp(self.list_op(&mut self.at(payload)?, ty)?)
            }
            ty::PATH_VECTOR => Datum::Paths(self.indexed(&mut self.at(payload)?, Self::path)?),
            ty::TOKEN_VECTOR => Datum::Tokens(self.indexed(&mut self.at(payload)?, Self::token)?),
            ty::SPECIFIER => Datum::Specifier(low),
            ty::PERMISSION => Datum::Permission(low),
            ty::VARIABILITY if low == LEGACY_CONFIG_VARIABILITY => Datum::Variability(1),
            ty::VARIABILITY => Datum::Variability(low),
            ty::VARIANT_SELECTIONS => {
                let mut view = self.at(payload)?;
                let count = self.count(&mut view, 8)?;
                let mut pairs = Vec::new();
                for _ in 0..count {
                    let set = self.string(u64::from(view.req_u32_le()?))?;
                    let variant = self.string(u64::from(view.req_u32_le()?))?;
                    pairs.push((set, variant));
                }
                Datum::Selections(pairs)
            }
            ty::TIME_SAMPLES => self.time_samples(&mut self.at(payload)?)?,
            ty::PAYLOAD => Datum::Payload(self.reference(&mut self.at(payload)?, true)?),
            ty::DOUBLE_VECTOR => {
                let mut view = self.at(payload)?;
                let count = self.count(&mut view, 8)?;
                let mut out = self.ctx.alloc_filled(count, 0.0, "usdc_vector")?;
                for slot in &mut out {
                    *slot = view.req_f64_le()?;
                }
                Datum::Doubles(out)
            }
            ty::LAYER_OFFSET_VECTOR => {
                let mut view = self.at(payload)?;
                let count = self.count(&mut view, 16)?;
                let mut out = self.ctx.alloc_filled(count, (0.0, 1.0), "usdc_vector")?;
                for slot in &mut out {
                    *slot = Self::layer_offset(&mut view)?;
                }
                Datum::LayerOffsets(out)
            }
            ty::STRING_VECTOR => {
                Datum::Strings(self.indexed(&mut self.at(payload)?, Self::string)?)
            }
            ty::VALUE_BLOCK => Datum::Block,
            ty::BOXED_VALUE | ty::UNREGISTERED_VALUE => self.boxed_value(&mut self.at(payload)?)?,
            ty::RELOCATES => {
                let mut view = self.at(payload)?;
                let count = self.count(&mut view, 8)?;
                let mut pairs = Vec::new();
                for _ in 0..count {
                    let source = self.path(u64::from(view.req_u32_le()?))?;
                    let target = self.path(u64::from(view.req_u32_le()?))?;
                    pairs.push((source, target));
                }
                Datum::Relocates(pairs)
            }
            ty::ANIMATION_BLOCK => Datum::AnimationBlock,
            ty::UNREGISTERED_LIST_OP => Datum::Unread("unregistered list operation"),
            ty::SPLINE => Datum::Unread("spline"),
            ty::DURATION => Datum::Unread("duration"),
            _ => Datum::Unread("unknown value type"),
        })
    }
}

pub(super) fn dictionary_value(datum: Datum) -> Result<DictionaryValue, &'static str> {
    let list = |type_name: &str, values: Vec<Value>| DictionaryValue::Typed {
        type_name: type_name.to_owned(),
        array: true,
        value: Value::List(values),
    };
    Ok(match datum {
        Datum::Value {
            type_name,
            array,
            value,
        } => DictionaryValue::Typed {
            type_name: type_name.to_owned(),
            array,
            value,
        },
        Datum::Dictionary(dictionary) => DictionaryValue::Dictionary(dictionary),
        Datum::Tokens(values) => list("token", values.into_iter().map(Value::String).collect()),
        Datum::Strings(values) => list("string", values.into_iter().map(Value::String).collect()),
        Datum::Doubles(values) => list("double", values.into_iter().map(real).collect()),
        Datum::Unread(what) => return Err(what),
        _ => return Err("dictionary value"),
    })
}
