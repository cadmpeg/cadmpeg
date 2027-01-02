// SPDX-License-Identifier: Apache-2.0
//! Canonical JSON text for typed native records.
//!
//! Writes exactly the compact text `serde_json` writes for the
//! `serde_json::to_value` tree of a record of finite numbers: object keys in
//! key order at every depth, and the `Value` scalar conventions (an `f32`
//! widens to `f64`, an integer map key becomes its decimal string). It adds the
//! four admissions the plain value serializer does not make: a NaN or
//! infinite number is refused by its member path, where `serde_json::to_value`
//! writes `null`; object keys must be distinct; an object key that begins with

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
//! the name of `RawValue`'s struct protocol is refused, because `serde_json`
//! refuses raw JSON text that holds such an object; and a `RawValue` payload
//! is read through one-container replay, so a record nested deeper than the
//! JSON parser's recursion limit is still admitted.
//!
//! Every value is written in place into one output buffer. An object's members
//! are written in arrival order; when they did not arrive in key order, the
//! object's text is rewritten in key order when it closes.
//!
//! The serializer recurses one frame per container of the record it is handed,
//! and a record field holding a `serde_json::Value` states its own shape, so
//! the descent is counted against [`MAX_NATIVE_NESTING_DEPTH`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::serde_erase::json;
use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt::{Display, Write as _};
use std::io::{self, Write};
use std::ops::Range;

use cadmpeg_core::decode::{DecodeContext, DepthGuard};
use cadmpeg_core::CodecError;

use serde::ser::{self, Serialize};

use super::NativeConvertError;
use crate::json_text::{nests_too_deep_message, Nesting, MAX_NATIVE_NESTING_DEPTH};

// serde_json's RawValue Serialize protocol. The RawValue owner fixtures check
// this spelling against the dependency's actual serializer.
const RAW_VALUE_STRUCT: &str = "$serde_json::private::RawValue";
pub(super) const WORK: &str = "construct canonical native value";

pub(super) enum Written {
    Text,
    Object(Members),
}

impl Written {
    pub(super) fn place(self, out: &mut Vec<u8>) {
        if let Self::Object(members) = self {
            members.close(out);
        }
    }
}

struct Member {
    text: Range<usize>,
    value: usize,
}

#[inline]
fn write_json_str(out: &mut Vec<u8>, text: &str) -> serde_json::Result<()> {
    let bytes = text.as_bytes();
    if bytes.iter().all(|&b| b >= 0x20 && b != b'"' && b != b'\\') {
        if let Some(needed) = bytes.len().checked_add(2) {
            drop(out.try_reserve(needed));
        }
        out.push(b'"');
        out.extend_from_slice(bytes);
        out.push(b'"');
        return Ok(());
    }
    serde_json::to_writer(out, text)
}

#[inline]
fn write_u64(out: &mut Vec<u8>, value: u64) {
    let mut buf = [0_u8; 20];
    out.extend_from_slice(super::writer::format_u64(value, &mut buf).as_bytes());
}

#[inline]
fn write_i64(out: &mut Vec<u8>, value: i64) {
    if value < 0 {
        out.push(b'-');
    }
    write_u64(out, value.unsigned_abs());
}

pub(super) struct Members {
    start: usize,
    entries: Vec<(Cow<'static, str>, Member)>,
    unsorted: Option<HashSet<Cow<'static, str>>>,
    in_order: bool,
}

const SORTED_MEMBERS: usize = 64;

impl Members {
    fn place(&mut self, key: &str, after_last: bool) -> Result<usize, Error> {
        let duplicate = || CanonError::Message(format!("duplicate key {key}"));
        if let Some(keys) = &self.unsorted {
            return if keys.contains(key) {
                Err(duplicate())
            } else {
                Ok(self.entries.len())
            };
        }
        if after_last {
            return Ok(self.entries.len());
        }
        match self
            .entries
            .binary_search_by(|(existing, _)| existing.as_ref().cmp(key))
        {
            Ok(_) => Err(duplicate()),
            Err(position) if self.entries.len() < SORTED_MEMBERS => Ok(position),
            Err(_) => {
                let keys = self.entries.iter().map(|(key, _)| key.clone()).collect();
                self.unsorted = Some(keys);
                Ok(self.entries.len())
            }
        }
    }

    fn sort(&mut self) {
        if self.unsorted.take().is_some() {
            self.entries
                .sort_unstable_by(|left, right| left.0.cmp(&right.0));
        }
    }

    fn close(mut self, out: &mut Vec<u8>) {
        self.sort();
        if !self.in_order {
            if let Some(body_start) = self.start.checked_add(1) {
                let end = out.len();
                reorder(
                    out,
                    body_start..end,
                    self.entries.iter().map(|(_, member)| &member.text),
                );
            }
        }
        out.push(b'}');
    }

    pub(super) fn into_record(
        mut self,
        out: &mut Vec<u8>,
    ) -> Result<(crate::ids::Identity, &str), NativeConvertError> {
        self.sort();
        let id_pos = self
            .entries
            .binary_search_by(|(key, _)| key.as_ref().cmp("id"))
            .map_err(|_| NativeConvertError::MissingId)?;
        let member_range = self.entries[id_pos].1.text.clone();
        let member_value = self.entries[id_pos].1.value;
        let raw_id = &out[member_value..member_range.end];
        let id = if let Some(inner) = raw_id
            .strip_prefix(b"\"")
            .and_then(|rest| rest.strip_suffix(b"\""))
            .filter(|inner| inner.iter().all(|&b| b >= 0x20 && b != b'\\' && b != b'"'))
        {
            let text = std::str::from_utf8(inner).map_err(|_| NativeConvertError::MissingId)?;
            crate::ids::Identity::new(text)?
        } else {
            let id =
                json::from_slice::<String>(raw_id).map_err(|_| NativeConvertError::MissingId)?;
            crate::ids::Identity::new(id)?
        };
        let (_, id_member) = self.entries.remove(id_pos);
        let already_canonical = self.start == 0
            && Some(id_member.text.start) == self.start.checked_add(1)
            && self
                .entries
                .is_sorted_by_key(|(_, member)| member.text.start);
        if !already_canonical {
            if let Some(body_start) = self.start.checked_add(1) {
                let body = body_start..out.len();
                let order = std::iter::once(&id_member.text)
                    .chain(self.entries.iter().map(|(_, member)| &member.text));
                reorder(out, body, order);
            }
        }
        out.push(b'}');
        let slice = std::str::from_utf8(&out[self.start..]).map_err(|_| {
            NativeConvertError::ConversionMessage("canonical native text is not UTF-8".to_owned())
        })?;
        Ok((id, slice))
    }
}

fn reorder<'m>(
    out: &mut [u8],
    body: Range<usize>,
    order: impl Iterator<Item = &'m Range<usize>> + Clone,
) {
    let Some((longest, longest_text)) =
        order.clone().enumerate().max_by_key(|(_, text)| text.len())
    else {
        return;
    };
    let Some(aside_cap) = body.len().checked_sub(longest_text.len()) else {
        return;
    };
    let mut aside = Vec::new();
    if aside.try_reserve_exact(aside_cap).is_err() {
        return;
    }
    let mut target = body.start;
    for (index, text) in order.clone().enumerate() {
        if index != longest {
            let Some(slice) = out.get(text.clone()) else {
                return;
            };
            aside.extend_from_slice(slice);
        }
        if index < longest {
            let Some(step) = text.len().checked_add(1) else {
                return;
            };
            let Some(next) = target.checked_add(step) else {
                return;
            };
            target = next;
        }
    }
    out.copy_within(longest_text.clone(), target);
    let mut at = body.start;
    let mut read = 0_usize;
    for (index, text) in order.enumerate() {
        if index > 0 {
            out[at] = b',';
            let Some(next) = at.checked_add(1) else {
                return;
            };
            at = next;
        }
        let Some(at_end) = at.checked_add(text.len()) else {
            return;
        };
        if index != longest {
            let Some(read_end) = read.checked_add(text.len()) else {
                return;
            };
            out[at..at_end].copy_from_slice(&aside[read..read_end]);
            read = read_end;
        }
        at = at_end;
    }
}

fn open_variant(out: &mut Vec<u8>, variant: &str) -> serde_json::Result<()> {
    out.push(b'{');
    serde_json::to_writer(&mut *out, variant)?;
    out.push(b':');
    Ok(())
}

pub(super) fn to_text<'a, T: Serialize + ?Sized>(
    ctx: &'a DecodeContext<'a>,
    depth: usize,
    value: &T,
) -> Result<String, CanonError> {
    let mut out = Vec::new();
    value
        .serialize(CanonText::within(ctx, depth, &mut out, None))?
        .place(&mut out);
    String::from_utf8(out)
        .map_err(|_| <CanonError as ser::Error>::custom("canonical native text is not UTF-8"))
}

pub(super) fn collect_display_text<T: Display + ?Sized>(value: &T) -> Result<String, CanonError> {
    let mut text = String::new();
    write!(text, "{value}")
        .map_err(|_| <CanonError as ser::Error>::custom("a formatting error occurred"))?;
    Ok(text)
}

#[derive(Debug)]
pub(super) enum Step {
    Key(String),
    Index(usize),
}

#[derive(Debug)]
pub(super) enum CanonError {
    NonFinite(Vec<Step>),
    Json(serde_json::Error),
    Resource(Box<CodecError>),
    Message(String),
}

impl CanonError {
    pub(super) fn into_native(self, ctx: &DecodeContext<'_>) -> super::NativeConvertError {
        if let Some(limit) = ctx.resource_refusal() {
            return super::NativeConvertError::Resource(cadmpeg_core::CodecError::ResourceLimit(
                limit,
            ));
        }
        match self {
            Self::NonFinite(steps) => super::NativeConvertError::NonFiniteNumber {
                field: Self::field_path(&steps),
            },
            Self::Json(error) => super::NativeConvertError::Serde(error),
            Self::Resource(error) => super::NativeConvertError::Resource(*error),
            Self::Message(message) => super::NativeConvertError::ConversionMessage(message),
        }
    }

    pub(super) fn within(self, step: impl FnOnce() -> Step) -> Self {
        let Self::NonFinite(mut steps) = self else {
            return self;
        };
        steps.push(step());
        Self::NonFinite(steps)
    }

    pub(super) fn field_path(steps: &[Step]) -> String {
        let mut path = String::new();
        for step in steps.iter().rev() {
            match step {
                Step::Key(key) => {
                    if !path.is_empty() {
                        path.push('.');
                    }
                    path.push_str(key);
                }
                Step::Index(index) => {
                    path.push('[');
                    path.push_str(&index.to_string());
                    path.push(']');
                }
            }
        }
        path
    }
}

impl std::fmt::Display for CanonError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NonFinite(steps) => {
                f.write_str("field ")?;
                let mut started = false;
                for step in steps.iter().rev() {
                    match step {
                        Step::Key(key) => {
                            if started {
                                f.write_str(".")?;
                            }
                            f.write_str(key)?;
                            started |= !key.is_empty();
                        }
                        Step::Index(index) => {
                            write!(f, "[{index}]")?;
                            started = true;
                        }
                    }
                }
                f.write_str(" holds a non-finite number")
            }
            Self::Json(error) => error.fmt(f),
            Self::Resource(error) => error.fmt(f),
            Self::Message(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for CanonError {}

impl ser::Error for CanonError {
    fn custom<T: Display>(message: T) -> Self {
        Self::Json(<serde_json::Error as ser::Error>::custom(message))
    }
}

impl From<CodecError> for CanonError {
    fn from(error: CodecError) -> Self {
        Self::Resource(Box::new(error))
    }
}

impl From<serde_json::Error> for CanonError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

fn enter<'a>(
    ctx: &'a DecodeContext<'a>,
    depth: usize,
    nesting: &mut Option<&mut Nesting>,
) -> Result<(usize, DepthGuard<'a>), Error> {
    match depth.checked_sub(1) {
        Some(depth) => {
            let nested = ctx.enter_nested(WORK)?;
            if let Some(seen) = nesting.as_deref_mut() {
                let containers = const { MAX_NATIVE_NESTING_DEPTH + 1 }
                    .checked_sub(depth)
                    .ok_or_else(|| <Error as ser::Error>::custom(nests_too_deep_message()))?;
                seen.containers = seen.containers.max(containers);
                seen.levels = seen.levels.max(containers);
            }
            Ok((depth, nested))
        }
        None => Err(ser::Error::custom(nests_too_deep_message())),
    }
}

fn open_map<'a, 'o>(
    ctx: &'a DecodeContext<'a>,
    depth: usize,
    out: &'o mut Vec<u8>,
    mut nesting: Option<&'o mut Nesting>,
    _len: Option<usize>,
) -> Result<CanonMap<'a, 'o>, Error> {
    let (depth, nested) = enter(ctx, depth, &mut nesting)?;
    let start = out.len();
    out.push(b'{');
    Ok(CanonMap {
        ctx,
        _nested: nested,
        out,
        nesting,
        members: Members {
            start,
            entries: Vec::new(),
            unsorted: None,
            in_order: true,
        },
        key: PendingKey::default(),
        depth,
    })
}

#[derive(Default)]
pub(super) struct PendingKey(Option<String>);

impl PendingKey {
    pub(super) fn push<T: Serialize + ?Sized>(
        &mut self,
        ctx: &DecodeContext<'_>,
        key: &T,
    ) -> Result<(), Error> {
        if self.0.is_some() {
            return Err(ser::Error::custom(
                "key serialized before the preceding value",
            ));
        }
        self.0 = Some(key.serialize(CanonKey { ctx })?);
        Ok(())
    }

    pub(super) fn take(&mut self) -> Result<String, Error> {
        self.0
            .take()
            .ok_or_else(|| <Error as ser::Error>::custom("value serialized before key"))
    }

    pub(super) fn finish(&self) -> Result<(), Error> {
        if self.0.is_some() {
            return Err(ser::Error::custom("map ended before the pending value"));
        }
        Ok(())
    }
}

pub(super) fn serialize_bytes_as_seq<S: ser::Serializer>(
    serializer: S,
    value: &[u8],
) -> Result<S::Ok, S::Error> {
    let mut seq = serializer.serialize_seq(Some(value.len()))?;
    for byte in value {
        ser::SerializeSeq::serialize_element(&mut seq, byte)?;
    }
    ser::SerializeSeq::end(seq)
}

pub(super) struct CanonText<'a, 'o> {
    ctx: &'a DecodeContext<'a>,
    depth: usize,
    out: &'o mut Vec<u8>,
    nesting: Option<&'o mut Nesting>,
}

type Error = CanonError;

impl<'a, 'o> CanonText<'a, 'o> {
    #[cfg(test)]
    pub(super) fn for_record(ctx: &'a DecodeContext<'a>, out: &'o mut Vec<u8>) -> Self {
        Self::within(ctx, MAX_NATIVE_NESTING_DEPTH + 1, out, None)
    }

    pub(super) fn for_record_tracking(
        ctx: &'a DecodeContext<'a>,
        out: &'o mut Vec<u8>,
        nesting: &'o mut Nesting,
    ) -> Self {
        Self::within(
            ctx,
            const { MAX_NATIVE_NESTING_DEPTH + 1 },
            out,
            Some(nesting),
        )
    }

    pub(super) fn within(
        ctx: &'a DecodeContext<'a>,
        depth: usize,
        out: &'o mut Vec<u8>,
        mut nesting: Option<&'o mut Nesting>,
    ) -> Self {
        if let Some(seen) = nesting.as_deref_mut() {
            seen.levels = seen.levels.max(
                const { MAX_NATIVE_NESTING_DEPTH + 2 }
                    .checked_sub(depth)
                    .unwrap_or(seen.levels),
            );
        }
        Self {
            ctx,
            depth,
            out,
            nesting,
        }
    }

    fn scalar<T: Serialize + ?Sized>(self, value: &T) -> Result<Written, Error> {
        serde_json::to_writer(self.out, value)?;
        Ok(Written::Text)
    }

    /// Write a finite number, negative zero as zero (§2.5), or refuse a NaN
    /// or infinite one.
    fn number(self, value: f64) -> Result<Written, Error> {
        if !value.is_finite() {
            return Err(CanonError::NonFinite(Vec::new()));
        }
        self.scalar(&(value + 0.0))
    }

    fn null(self) -> Written {
        self.out.extend_from_slice(b"null");
        Written::Text
    }
}

impl<'a, 'o> ser::Serializer for CanonText<'a, 'o> {
    type Ok = Written;
    type Error = Error;
    type SerializeSeq = CanonSeq<'a, 'o>;
    type SerializeTuple = CanonSeq<'a, 'o>;
    type SerializeTupleStruct = CanonSeq<'a, 'o>;
    type SerializeTupleVariant = CanonVariant<'a, CanonSeq<'a, 'o>>;
    type SerializeMap = CanonMap<'a, 'o>;
    type SerializeStruct = CanonStruct<'a, 'o>;
    type SerializeStructVariant = CanonVariant<'a, CanonMap<'a, 'o>>;

    fn serialize_bool(self, value: bool) -> Result<Written, Error> {
        self.out
            .extend_from_slice(if value { b"true" } else { b"false" });
        Ok(Written::Text)
    }

    fn serialize_i8(self, value: i8) -> Result<Written, Error> {
        write_i64(self.out, i64::from(value));
        Ok(Written::Text)
    }

    fn serialize_i16(self, value: i16) -> Result<Written, Error> {
        write_i64(self.out, i64::from(value));
        Ok(Written::Text)
    }

    fn serialize_i32(self, value: i32) -> Result<Written, Error> {
        write_i64(self.out, i64::from(value));
        Ok(Written::Text)
    }

    fn serialize_i64(self, value: i64) -> Result<Written, Error> {
        write_i64(self.out, value);
        Ok(Written::Text)
    }

    fn serialize_i128(self, value: i128) -> Result<Written, Error> {
        if let Ok(value) = i64::try_from(value) {
            write_i64(self.out, value);
            return Ok(Written::Text);
        }
        if let Ok(value) = u64::try_from(value) {
            write_u64(self.out, value);
            return Ok(Written::Text);
        }
        Err(ser::Error::custom("number out of range"))
    }

    fn serialize_u8(self, value: u8) -> Result<Written, Error> {
        write_u64(self.out, u64::from(value));
        Ok(Written::Text)
    }

    fn serialize_u16(self, value: u16) -> Result<Written, Error> {
        write_u64(self.out, u64::from(value));
        Ok(Written::Text)
    }

    fn serialize_u32(self, value: u32) -> Result<Written, Error> {
        write_u64(self.out, u64::from(value));
        Ok(Written::Text)
    }

    fn serialize_u64(self, value: u64) -> Result<Written, Error> {
        write_u64(self.out, value);
        Ok(Written::Text)
    }

    fn serialize_u128(self, value: u128) -> Result<Written, Error> {
        if let Ok(value) = u64::try_from(value) {
            write_u64(self.out, value);
            return Ok(Written::Text);
        }
        Err(ser::Error::custom("number out of range"))
    }

    fn serialize_f32(self, value: f32) -> Result<Written, Error> {
        self.number(f64::from(value))
    }

    fn serialize_f64(self, value: f64) -> Result<Written, Error> {
        self.number(value)
    }

    fn serialize_char(self, value: char) -> Result<Written, Error> {
        self.scalar(&value)
    }

    fn serialize_str(self, value: &str) -> Result<Written, Error> {
        write_json_str(self.out, value)?;
        Ok(Written::Text)
    }

    fn serialize_bytes(self, value: &[u8]) -> Result<Written, Error> {
        serialize_bytes_as_seq(self, value)
    }

    fn serialize_none(self) -> Result<Written, Error> {
        Ok(self.null())
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<Written, Error> {
        let _depth = self.ctx.enter_nested(WORK)?;

        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<Written, Error> {
        Ok(self.null())
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<Written, Error> {
        Ok(self.null())
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
    ) -> Result<Written, Error> {
        self.serialize_str(variant)
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<Written, Error> {
        let _depth = self.ctx.enter_nested(WORK)?;

        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        mut self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<Written, Error> {
        let (depth, _nested) = enter(self.ctx, self.depth, &mut self.nesting)?;
        open_variant(self.out, variant)?;
        value
            .serialize(CanonText::within(
                self.ctx,
                depth,
                &mut *self.out,
                self.nesting,
            ))
            .map_err(|error| error.within(|| Step::Key(variant.to_owned())))?
            .place(self.out);
        self.out.push(b'}');
        Ok(Written::Text)
    }

    fn serialize_seq(mut self, _len: Option<usize>) -> Result<CanonSeq<'a, 'o>, Error> {
        let (depth, nested) = enter(self.ctx, self.depth, &mut self.nesting)?;
        self.out.push(b'[');
        Ok(CanonSeq {
            ctx: self.ctx,
            _nested: nested,
            out: self.out,
            nesting: self.nesting,
            len: 0,
            depth,
        })
    }

    fn serialize_tuple(self, len: usize) -> Result<CanonSeq<'a, 'o>, Error> {
        self.serialize_seq(Some(len))
    }

    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        len: usize,
    ) -> Result<CanonSeq<'a, 'o>, Error> {
        self.serialize_seq(Some(len))
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<CanonVariant<'a, CanonSeq<'a, 'o>>, Error> {
        self.open_variant_with(variant, |s| s.serialize_seq(Some(len)))
    }

    fn serialize_map(self, len: Option<usize>) -> Result<CanonMap<'a, 'o>, Error> {
        open_map(self.ctx, self.depth, self.out, self.nesting, len)
    }

    fn serialize_struct(
        self,
        name: &'static str,
        len: usize,
    ) -> Result<CanonStruct<'a, 'o>, Error> {
        if name == RAW_VALUE_STRUCT {
            Ok(CanonStruct::Raw {
                ctx: self.ctx,
                depth: self.depth,
                out: self.out,
                nesting: self.nesting,
                parsed: None,
            })
        } else {
            self.serialize_map(Some(len)).map(CanonStruct::Object)
        }
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<CanonVariant<'a, CanonMap<'a, 'o>>, Error> {
        self.open_variant_with(variant, |s| s.serialize_map(Some(len)))
    }

    fn collect_str<T: Display + ?Sized>(self, value: &T) -> Result<Written, Error> {
        let start = self.out.len();
        self.out.push(b'"');
        let mut content = StringContent {
            out: &mut *self.out,
        };
        if write!(content, "{value}").is_err() {
            self.out.truncate(start);
            return Err(ser::Error::custom("a formatting error occurred"));
        }
        self.out.push(b'"');
        Ok(Written::Text)
    }
}

struct StringContent<'o> {
    out: &'o mut Vec<u8>,
}

impl std::fmt::Write for StringContent<'_> {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        // `serde_json` escapes exactly the control characters, `"` and `\`.
        if text
            .bytes()
            .all(|byte| byte >= 0x20 && byte != b'"' && byte != b'\\')
        {
            self.out.extend_from_slice(text.as_bytes());
            return Ok(());
        }
        let start = self.out.len();
        serde_json::to_writer(&mut *self.out, text).map_err(|_| std::fmt::Error)?;
        self.out.pop();
        self.out.remove(start);
        Ok(())
    }
}

pub(super) struct CanonSeq<'a, 'o> {
    ctx: &'a DecodeContext<'a>,
    _nested: DepthGuard<'a>,
    out: &'o mut Vec<u8>,
    nesting: Option<&'o mut Nesting>,
    len: usize,
    depth: usize,
}

impl<'o> CanonSeq<'_, 'o> {
    fn close(self) -> &'o mut Vec<u8> {
        self.out.push(b']');
        self.out
    }
}

impl ser::SerializeSeq for CanonSeq<'_, '_> {
    type Ok = Written;
    type Error = Error;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        let start = self.out.len();
        if self.len > 0 {
            self.out.push(b',');
        }
        let written = value
            .serialize(CanonText::within(
                self.ctx,
                self.depth,
                &mut *self.out,
                self.nesting.as_deref_mut(),
            ))
            .map(|element| element.place(self.out));
        match written {
            Ok(()) => {
                self.len = self
                    .len
                    .checked_add(1)
                    .ok_or_else(|| <Error as ser::Error>::custom("sequence length overflow"))?;
                Ok(())
            }
            Err(error) => {
                self.out.truncate(start);
                let index = self.len;
                Err(error.within(|| Step::Index(index)))
            }
        }
    }

    fn end(self) -> Result<Written, Error> {
        self.close();
        Ok(Written::Text)
    }
}

impl ser::SerializeTuple for CanonSeq<'_, '_> {
    type Ok = Written;
    type Error = Error;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        ser::SerializeSeq::serialize_element(self, value)
    }

    fn end(self) -> Result<Written, Error> {
        ser::SerializeSeq::end(self)
    }
}

impl ser::SerializeTupleStruct for CanonSeq<'_, '_> {
    type Ok = Written;
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        ser::SerializeSeq::serialize_element(self, value)
    }

    fn end(self) -> Result<Written, Error> {
        ser::SerializeSeq::end(self)
    }
}

pub(super) struct CanonVariant<'a, T> {
    _nested: DepthGuard<'a>,
    variant: &'static str,
    inner: T,
}

impl<'a> CanonText<'a, '_> {
    fn open_variant_with<T>(
        mut self,
        variant: &'static str,
        inner: impl FnOnce(Self) -> Result<T, Error>,
    ) -> Result<CanonVariant<'a, T>, Error> {
        let (depth, nested) = enter(self.ctx, self.depth, &mut self.nesting)?;
        open_variant(self.out, variant)?;
        Ok(CanonVariant {
            _nested: nested,
            variant,
            inner: inner(CanonText::within(self.ctx, depth, self.out, self.nesting))?,
        })
    }
}

impl ser::SerializeTupleVariant for CanonVariant<'_, CanonSeq<'_, '_>> {
    type Ok = Written;
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        let variant = self.variant;
        ser::SerializeSeq::serialize_element(&mut self.inner, value)
            .map_err(|error| error.within(|| Step::Key(variant.to_owned())))
    }

    fn end(self) -> Result<Written, Error> {
        self.inner.close().push(b'}');
        Ok(Written::Text)
    }
}

pub(super) struct CanonMap<'a, 'o> {
    ctx: &'a DecodeContext<'a>,
    _nested: DepthGuard<'a>,
    out: &'o mut Vec<u8>,
    nesting: Option<&'o mut Nesting>,
    members: Members,
    key: PendingKey,
    depth: usize,
}

impl<'o> CanonMap<'_, 'o> {
    fn insert<T: Serialize + ?Sized>(
        &mut self,
        key: Cow<'static, str>,
        value: &T,
    ) -> Result<(), Error> {
        if key.starts_with(RAW_VALUE_STRUCT) {
            return Err(CanonError::Message(format!(
                "object key {key} begins with the reserved RawValue protocol name"
            )));
        }
        let members = &mut self.members;
        let after_last = members.entries.last().is_none_or(|(last, _)| key > *last);
        let position = members.place(&key, after_last)?;
        let out = &mut *self.out;
        let separator = out.len();
        if !members.entries.is_empty() {
            out.push(b',');
        }
        let text = out.len();
        match write_member(
            self.ctx,
            self.depth,
            out,
            self.nesting.as_deref_mut(),
            &key,
            value,
        ) {
            Ok(value_start) => {
                let member = Member {
                    text: text..out.len(),
                    value: value_start,
                };
                if let Some(keys) = &mut members.unsorted {
                    keys.insert(key.clone());
                }
                members.entries.insert(position, (key, member));
                members.in_order &= after_last;
                Ok(())
            }
            Err(error) => {
                out.truncate(separator);
                Err(error.within(|| Step::Key(key.into_owned())))
            }
        }
    }

    fn finish(self) -> Result<(Members, &'o mut Vec<u8>), Error> {
        self.key.finish()?;
        Ok((self.members, self.out))
    }
}

impl ser::SerializeMap for CanonMap<'_, '_> {
    type Ok = Written;
    type Error = Error;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Error> {
        self.key.push(self.ctx, key)
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        let key = self.key.take()?;
        self.insert(Cow::Owned(key), value)
    }

    fn end(self) -> Result<Written, Error> {
        let (members, _) = self.finish()?;
        Ok(Written::Object(members))
    }
}

fn write_member<'a, T: Serialize + ?Sized>(
    ctx: &'a DecodeContext<'a>,
    depth: usize,
    out: &mut Vec<u8>,
    nesting: Option<&mut Nesting>,
    key: &str,
    value: &T,
) -> Result<usize, Error> {
    write_json_str(out, key)?;
    out.push(b':');
    let value_start = out.len();
    value
        .serialize(CanonText::within(ctx, depth, &mut *out, nesting))?
        .place(out);
    Ok(value_start)
}

pub(super) enum CanonStruct<'a, 'o> {
    Object(CanonMap<'a, 'o>),
    Raw {
        ctx: &'a DecodeContext<'a>,
        depth: usize,
        out: &'o mut Vec<u8>,
        nesting: Option<&'o mut Nesting>,
        parsed: Option<Written>,
    },
}

impl ser::SerializeStruct for CanonStruct<'_, '_> {
    type Ok = Written;
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        match self {
            Self::Object(map) => map.insert(Cow::Borrowed(key), value),
            Self::Raw {
                ctx,
                depth,
                out,
                nesting,
                parsed,
            } => {
                if key != RAW_VALUE_STRUCT || parsed.is_some() {
                    return Err(ser::Error::custom(
                        "raw JSON requires exactly one payload field",
                    ));
                }
                let text = to_text(ctx, *depth, value)?;
                let Ok(json) = serde_json::from_str::<String>(&text) else {
                    return Err(ser::Error::custom("raw JSON payload must be a string"));
                };
                let start = out.len();
                match crate::json_text::replay::emit(
                    &json,
                    CanonText::within(ctx, *depth, out, nesting.as_deref_mut()),
                    *depth,
                ) {
                    Ok(replayed) => {
                        *parsed = Some(replayed);
                        Ok(())
                    }
                    Err(error) => {
                        out.truncate(start);
                        Err(error)
                    }
                }
            }
        }
    }

    fn end(self) -> Result<Written, Error> {
        match self {
            Self::Object(map) => ser::SerializeMap::end(map),
            Self::Raw {
                parsed: Some(parsed),
                ..
            } => Ok(parsed),
            Self::Raw { parsed: None, .. } => {
                Err(ser::Error::custom("raw JSON has no payload field"))
            }
        }
    }
}

impl ser::SerializeStructVariant for CanonVariant<'_, CanonMap<'_, '_>> {
    type Ok = Written;
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        let variant = self.variant;
        self.inner
            .insert(Cow::Borrowed(key), value)
            .map_err(|error| error.within(|| Step::Key(variant.to_owned())))
    }

    fn end(self) -> Result<Written, Error> {
        let (members, out) = self.inner.finish()?;
        members.close(out);
        out.push(b'}');
        Ok(Written::Text)
    }
}

/// Map-key serializer with `serde_json::Value`'s key conventions: strings
/// pass through, scalar keys and unit variants use their string forms, and
/// compound or absent keys are rejected. Floating-point keys must be finite.
pub(super) struct CanonKey<'a> {
    pub(super) ctx: &'a DecodeContext<'a>,
}

struct NumberText {
    bytes: [u8; 128],
    len: usize,
}

impl Write for NumberText {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let end = self
            .len
            .checked_add(bytes.len())
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| io::Error::other("native number text exceeds its fixed buffer"))?;
        self.bytes[self.len..end].copy_from_slice(bytes);
        self.len = end;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn number_key_text<T: Serialize>(value: &T, finite: bool) -> Result<String, Error> {
    if !finite {
        return Err(ser::Error::custom("float key must be finite"));
    }
    let mut text = NumberText {
        bytes: [0; 128],
        len: 0,
    };
    serde_json::to_writer(&mut text, value)?;
    let text = std::str::from_utf8(&text.bytes[..text.len])
        .map_err(|_| <Error as ser::Error>::custom("native number text is not UTF-8"))?;
    Ok(text.to_owned())
}

fn key_must_be_a_string() -> Error {
    ser::Error::custom("key must be a string")
}

impl ser::Serializer for CanonKey<'_> {
    type Ok = String;
    type Error = Error;
    type SerializeSeq = ser::Impossible<String, Error>;
    type SerializeTuple = ser::Impossible<String, Error>;
    type SerializeTupleStruct = ser::Impossible<String, Error>;
    type SerializeTupleVariant = ser::Impossible<String, Error>;
    type SerializeMap = ser::Impossible<String, Error>;
    type SerializeStruct = ser::Impossible<String, Error>;
    type SerializeStructVariant = ser::Impossible<String, Error>;

    fn serialize_bool(self, value: bool) -> Result<String, Error> {
        let text = if value { "true" } else { "false" };
        Ok(text.to_owned())
    }

    fn serialize_i8(self, value: i8) -> Result<String, Error> {
        Ok(value.to_string())
    }

    fn serialize_i16(self, value: i16) -> Result<String, Error> {
        Ok(value.to_string())
    }

    fn serialize_i32(self, value: i32) -> Result<String, Error> {
        Ok(value.to_string())
    }

    fn serialize_i64(self, value: i64) -> Result<String, Error> {
        Ok(value.to_string())
    }

    fn serialize_i128(self, value: i128) -> Result<String, Error> {
        Ok(value.to_string())
    }

    fn serialize_u8(self, value: u8) -> Result<String, Error> {
        Ok(value.to_string())
    }

    fn serialize_u16(self, value: u16) -> Result<String, Error> {
        Ok(value.to_string())
    }

    fn serialize_u32(self, value: u32) -> Result<String, Error> {
        Ok(value.to_string())
    }

    fn serialize_u64(self, value: u64) -> Result<String, Error> {
        Ok(value.to_string())
    }

    fn serialize_u128(self, value: u128) -> Result<String, Error> {
        Ok(value.to_string())
    }

    fn serialize_f32(self, value: f32) -> Result<String, Error> {
        number_key_text(&(value + 0.0), value.is_finite())
    }

    fn serialize_f64(self, value: f64) -> Result<String, Error> {
        number_key_text(&(value + 0.0), value.is_finite())
    }

    fn serialize_char(self, value: char) -> Result<String, Error> {
        Ok(value.to_string())
    }

    fn serialize_str(self, value: &str) -> Result<String, Error> {
        Ok(value.to_owned())
    }

    fn serialize_bytes(self, _value: &[u8]) -> Result<String, Error> {
        Err(key_must_be_a_string())
    }

    fn serialize_none(self) -> Result<String, Error> {
        Err(key_must_be_a_string())
    }

    fn serialize_some<T: Serialize + ?Sized>(self, _value: &T) -> Result<String, Error> {
        Err(key_must_be_a_string())
    }

    fn serialize_unit(self) -> Result<String, Error> {
        Err(key_must_be_a_string())
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<String, Error> {
        Err(key_must_be_a_string())
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
    ) -> Result<String, Error> {
        Ok(variant.to_owned())
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<String, Error> {
        let _depth = self.ctx.enter_nested(WORK)?;

        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        _value: &T,
    ) -> Result<String, Error> {
        Err(key_must_be_a_string())
    }

    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, Error> {
        Err(key_must_be_a_string())
    }

    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple, Error> {
        Err(key_must_be_a_string())
    }

    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleStruct, Error> {
        Err(key_must_be_a_string())
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, Error> {
        Err(key_must_be_a_string())
    }

    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, Error> {
        Err(key_must_be_a_string())
    }

    fn serialize_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, Error> {
        Err(key_must_be_a_string())
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, Error> {
        Err(key_must_be_a_string())
    }

    fn collect_str<T: Display + ?Sized>(self, value: &T) -> Result<String, Error> {
        collect_display_text(value)
    }
}

#[cfg(test)]
mod tests;
