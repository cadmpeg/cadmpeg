// SPDX-License-Identifier: Apache-2.0
//! Pretty-printing JSON serializer with float filtering, depth admission, and
//! struct-walk callbacks.
//!
//! Hosting the concrete `serde_json::Serializer<&mut dyn Write, PrettyFormatter>`
//! instantiation in `cadmpeg-core` keeps JSON formatting and string escaping
//! compiled once under `cadmpeg-core`'s optimization level instead of being
//! re-monomorphized inside unoptimized downstream crates.

use std::cell::{Cell, RefCell};
use std::fmt::Display;
use std::rc::Rc;

use serde::ser::{
    Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant, SerializeTuple,
    SerializeTupleStruct, SerializeTupleVariant, Serializer,
};
use sha2::Digest as _;

use crate::decode::{DecodeContext, DepthGuard, ResourceLimit};
use crate::digest_stream::Sha256Stream;
use crate::serde_erase::{serialize_with, PrettyVecRenderer, RenderError, SerAdapter, SerError};
use crate::CodecError;

/// How a pretty-JSON walk writes floating-point numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonFloats {
    /// Refuse a non-finite float and write negative zero as zero.
    Canonical,
    /// Write every float as `serde_json` writes it, negative zero as zero.
    SerdeJson,
    /// Write every float as `serde_json::to_value` stores it, negative zero as
    /// zero: an `f32` as the `f64` it widens to.
    Value,
}

/// Receives the structs and maps a pretty-JSON walk writes, in writing order.
pub trait JsonStructs {
    /// A struct named `name` begins: its JSON text follows.
    fn begin(&self, name: &'static str);
    /// The innermost struct that began has ended: its JSON text precedes.
    fn end(&self);
    /// A map begins: its JSON text follows.
    fn map(&self) {}
}

/// Outcome of a pretty-JSON serialization walk.
#[derive(Debug)]
pub enum FiniteJsonError {
    /// The caller's resource policy refused traversal depth.
    Resource(ResourceLimit),
    /// A float on the value is not finite.
    NonFinite(f64),
    /// Serialization or I/O failed.
    Serialize(serde_json::Error),
    /// Flushing the digest buffer failed.
    Write(std::io::Error),
}

struct DigestWriter(Sha256Stream);

impl std::io::Write for DigestWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Buffer size in bytes used when streaming canonical JSON into SHA-256.
pub const DIGEST_BUFFER_BYTES: usize = 64 * 1024;

/// Computes the SHA-256 of canonical pretty JSON for an erased value, keeping
/// both `serde_json::Serializer::pretty` and `BufWriter<DigestWriter>` compiled
/// inside `cadmpeg-core`.
pub fn canonical_json_sha256_erased(
    admission: Option<(&DecodeContext<'_>, &'static str)>,
    write: &dyn Fn(SerAdapter<'_>) -> Result<(), SerError>,
) -> Result<[u8; 32], FiniteJsonError> {
    let mut buffered =
        std::io::BufWriter::with_capacity(DIGEST_BUFFER_BYTES, DigestWriter(Sha256Stream::new()));
    write_pretty_json_erased(admission, JsonFloats::Canonical, None, &mut buffered, write)?;
    let writer = buffered
        .into_inner()
        .map_err(|error| FiniteJsonError::Write(error.into_error()))?;
    Ok(writer.0.finalize().finalize().into())
}

/// Writes an erased value as pretty JSON through `writer` with float policy
/// `floats`, optional depth admission `admission`, and optional struct callbacks.
///
/// A walk without struct callbacks is the current walk of this thread while
/// it runs ([`current_walk`]), so a value it writes can render parts of
/// itself on other threads.
pub fn write_pretty_json_erased(
    admission: Option<(&DecodeContext<'_>, &'static str)>,
    floats: JsonFloats,
    structs: Option<&dyn JsonStructs>,
    writer: &mut dyn std::io::Write,
    write: &dyn Fn(SerAdapter<'_>) -> Result<(), SerError>,
) -> Result<(), FiniteJsonError> {
    let walk = Rc::new(WalkShared::new(
        floats,
        0,
        admission.map(|(ctx, _)| ctx.nesting_headroom()),
    ));
    let _current = CurrentWalk::replace(structs.is_none().then(|| Rc::clone(&walk)));
    let guard = FiniteGuard::new(admission, floats, structs, &walk);
    let mut json = serde_json::Serializer::with_formatter(writer, PrettyLines::new(&walk.level));
    let outcome = serialize_with(FiniteSerializer::new(&mut json, &guard), write);
    if let Some(limit) = guard.resource.borrow_mut().take() {
        return Err(FiniteJsonError::Resource(limit));
    }
    if let Some(value) = guard.refused() {
        return Err(FiniteJsonError::NonFinite(value));
    }
    outcome.map_err(FiniteJsonError::Serialize)
}

/// Appends to `out` the pretty JSON text an erased value takes as an
/// element of an array whose elements a walk writes at `level` (the
/// containers open around them), with float policy `floats` and no depth
/// admission, and returns the deepest nesting the value enters: one for a
/// scalar, as a walk's admission counts it.
///
/// The text is the one [`write_pretty_json_erased`] writes for that element
/// after its line break and indentation. The rendering is no current walk of
/// this thread, so the value renders no part of itself on other threads.
pub fn render_pretty_at(
    level: usize,
    floats: JsonFloats,
    out: &mut Vec<u8>,
    write: &dyn Fn(SerAdapter<'_>) -> Result<(), SerError>,
) -> Result<usize, FiniteJsonError> {
    let mut batch = PrettyBatch::new(floats);
    batch.render_at(level, out, write)
}

/// Reusable pretty-JSON renderer for formatting multiple values in a chunk
/// without resetting thread-local walk state or reallocating the container
/// stack on each value.
pub struct PrettyBatch {
    renderer: PrettyVecRenderer,
    _current: CurrentWalk,
}

impl PrettyBatch {
    /// Creates a batch renderer with float policy `floats`, clearing the
    /// current walk of this thread until dropped.
    #[must_use]
    pub fn new(floats: JsonFloats) -> Self {
        Self {
            renderer: PrettyVecRenderer::new(floats),
            _current: CurrentWalk::replace(None),
        }
    }

    /// Appends the pretty JSON text of one value at indentation `level` to
    /// `out`, returning the deepest nesting the value enters.
    pub fn render_at(
        &mut self,
        level: usize,
        out: &mut Vec<u8>,
        write: &dyn Fn(SerAdapter<'_>) -> Result<(), SerError>,
    ) -> Result<usize, FiniteJsonError> {
        self.renderer
            .render_into(level, out, write)
            .map_err(|err| match err {
                RenderError::NonFinite(value) => FiniteJsonError::NonFinite(value),
                RenderError::Serialize(error) => FiniteJsonError::Serialize(error),
            })
    }

    /// Appends the pretty JSON text of a concrete `Serialize` value at
    /// indentation `level` to `out` without `serde_erase` enum dispatch or
    /// closure indirection, returning the deepest nesting the value enters.
    pub fn render_serialize_at<T: Serialize + ?Sized>(
        &mut self,
        level: usize,
        out: &mut Vec<u8>,
        value: &T,
    ) -> Result<usize, FiniteJsonError> {
        self.renderer
            .render_serialize_into(level, out, value)
            .map_err(|err| match err {
                RenderError::NonFinite(value) => FiniteJsonError::NonFinite(value),
                RenderError::Serialize(error) => FiniteJsonError::Serialize(error),
            })
    }

    /// Appends the pretty JSON text of a concrete `Serialize` value at
    /// indentation `level` directly to a `String` without `serde_erase`
    /// dispatch or whole-buffer `String::from_utf8` re-validation, returning
    /// the deepest nesting the value enters.
    pub fn render_serialize_str_at<T: Serialize + ?Sized>(
        &mut self,
        level: usize,
        out: &mut String,
        value: &T,
    ) -> Result<usize, FiniteJsonError> {
        self.renderer
            .render_serialize_str_into(level, out, value)
            .map_err(|err| match err {
                RenderError::NonFinite(value) => FiniteJsonError::NonFinite(value),
                RenderError::Serialize(error) => FiniteJsonError::Serialize(error),
            })
    }
}

struct WalkShared {
    floats: JsonFloats,
    level: Cell<usize>,
    depth: Cell<usize>,
    peak: Cell<usize>,
    headroom: Option<u64>,
    pending: Cell<usize>,
}

impl WalkShared {
    fn new(floats: JsonFloats, level: usize, headroom: Option<u64>) -> Self {
        Self {
            floats,
            level: Cell::new(level),
            depth: Cell::new(0),
            peak: Cell::new(0),
            headroom,
            pending: Cell::new(0),
        }
    }
}

thread_local! {
    static CURRENT_WALK: RefCell<Option<Rc<WalkShared>>> = const { RefCell::new(None) };
}

struct CurrentWalk(Option<Rc<WalkShared>>);

impl CurrentWalk {
    fn replace(walk: Option<Rc<WalkShared>>) -> Self {
        Self(CURRENT_WALK.with(|current| current.replace(walk)))
    }
}

impl Drop for CurrentWalk {
    fn drop(&mut self) {
        let outer = self.0.take();
        CURRENT_WALK.with(|current| *current.borrow_mut() = outer);
    }
}

/// The pretty-JSON walk running on this thread, seen from a value it is
/// about to write: how the value may render its elements on other threads
/// with [`render_pretty_at`] and write them as raw text.
pub struct CurrentWalkView(Rc<WalkShared>);

/// The walk [`write_pretty_json_erased`] runs on this thread without struct
/// callbacks, if one runs.
#[must_use]
pub fn current_walk() -> Option<CurrentWalkView> {
    CURRENT_WALK.with(|current| current.borrow().clone().map(CurrentWalkView))
}

impl CurrentWalkView {
    /// The walk's float policy.
    #[must_use]
    pub fn floats(&self) -> JsonFloats {
        self.0.floats
    }

    /// The containers the walk has open: for a value about to open an
    /// array, its elements are written at one more.
    #[must_use]
    pub fn level(&self) -> usize {
        self.0.level.get()
    }

    /// The values the walk has entered and not yet left. A value that opens
    /// a container through the walk's own serializer enters one more.
    #[must_use]
    pub fn depth(&self) -> usize {
        self.0.depth.get()
    }

    /// Whether the walk's admission admits `nesting` more levels below the
    /// values it has entered, nesting as [`render_pretty_at`] reports it.
    #[must_use]
    pub fn admits(&self, nesting: usize) -> bool {
        self.0.headroom.is_none_or(|headroom| {
            self.0
                .depth
                .get()
                .checked_add(nesting)
                .and_then(|need| u64::try_from(need).ok())
                .is_some_and(|need| need <= headroom)
        })
    }

    /// Makes the admission of the next value the walk enters also enter
    /// `nesting` further levels and leave them, so that the walk charges a
    /// value written as raw text the depth of the value it renders.
    pub fn charge_next(&self, nesting: usize) {
        self.0.pending.set(nesting);
    }
}

struct PrettyLines<'w> {
    level: &'w Cell<usize>,
    has_value: bool,
}

/// Static separator, newline, and indentation string for `line_break_str`.
const LINE_STR: &str = ",\n                                                                                                                                                                                                                                                                ";

static LINE: [u8; 2 + 2 * 128] = {
    let mut line = [b' '; 2 + 2 * 128];
    line[0] = b',';
    line[1] = b'\n';
    line
};

const _: () = assert!(LINE_STR.len() == LINE.len());

/// Emits a line break and the indent of `level` as `&'static str`, after a
/// comma where `comma`.
#[inline]
pub fn line_break_str<E>(
    level: usize,
    comma: bool,
    mut emit: impl FnMut(&'static str) -> Result<(), E>,
) -> Result<(), E> {
    let start = usize::from(!comma);
    let mut spaces = 2 * level;
    let first = spaces.min(LINE_STR.len() - 2);
    emit(&LINE_STR[start..2 + first])?;
    spaces -= first;
    while spaces > 0 {
        let part = spaces.min(LINE_STR.len() - 2);
        emit(&LINE_STR[2..2 + part])?;
        spaces -= part;
    }
    Ok(())
}

#[inline]
pub(crate) fn line_break<E>(
    level: usize,
    comma: bool,
    mut emit: impl FnMut(&'static [u8]) -> Result<(), E>,
) -> Result<(), E> {
    let start = usize::from(!comma);
    let mut spaces = 2 * level;
    let first = spaces.min(LINE.len() - 2);
    emit(&LINE[start..2 + first])?;
    spaces -= first;
    while spaces > 0 {
        let part = spaces.min(LINE.len() - 2);
        emit(&LINE[2..2 + part])?;
        spaces -= part;
    }
    Ok(())
}

impl<'w> PrettyLines<'w> {
    fn new(level: &'w Cell<usize>) -> Self {
        Self {
            level,
            has_value: false,
        }
    }

    fn line<W: ?Sized + std::io::Write>(&self, writer: &mut W, comma: bool) -> std::io::Result<()> {
        line_break(self.level.get(), comma, |part| writer.write_all(part))
    }

    fn close<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        bracket: &[u8],
    ) -> std::io::Result<()> {
        self.level.set(self.level.get() - 1);
        if self.has_value {
            self.line(writer, false)?;
        }
        writer.write_all(bracket)
    }
}

impl serde_json::ser::Formatter for PrettyLines<'_> {
    fn begin_array<W: ?Sized + std::io::Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        self.level.set(self.level.get() + 1);
        self.has_value = false;
        writer.write_all(b"[")
    }

    fn end_array<W: ?Sized + std::io::Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        self.close(writer, b"]")
    }

    fn begin_array_value<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> std::io::Result<()> {
        self.line(writer, !first)
    }

    fn end_array_value<W: ?Sized + std::io::Write>(
        &mut self,
        _writer: &mut W,
    ) -> std::io::Result<()> {
        self.has_value = true;
        Ok(())
    }

    fn begin_object<W: ?Sized + std::io::Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        self.level.set(self.level.get() + 1);
        self.has_value = false;
        writer.write_all(b"{")
    }

    fn end_object<W: ?Sized + std::io::Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        self.close(writer, b"}")
    }

    fn begin_object_key<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> std::io::Result<()> {
        self.line(writer, !first)
    }

    fn begin_object_value<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
    ) -> std::io::Result<()> {
        writer.write_all(b": ")
    }

    fn end_object_value<W: ?Sized + std::io::Write>(
        &mut self,
        _writer: &mut W,
    ) -> std::io::Result<()> {
        self.has_value = true;
        Ok(())
    }
}

struct FiniteGuard<'a, 'input> {
    refused: Cell<Option<f64>>,
    admission: Option<(&'a DecodeContext<'input>, &'static str)>,
    floats: JsonFloats,
    structs: Option<&'a dyn JsonStructs>,
    resource: RefCell<Option<ResourceLimit>>,
    walk: &'a WalkShared,
}

struct Entered<'g> {
    walk: &'g WalkShared,
    _depth: Option<DepthGuard<'g>>,
}

impl Drop for Entered<'_> {
    fn drop(&mut self) {
        self.walk.depth.set(self.walk.depth.get() - 1);
    }
}

impl<'a, 'input> FiniteGuard<'a, 'input> {
    fn new(
        admission: Option<(&'a DecodeContext<'input>, &'static str)>,
        floats: JsonFloats,
        structs: Option<&'a dyn JsonStructs>,
        walk: &'a WalkShared,
    ) -> Self {
        Self {
            refused: Cell::new(None),
            admission,
            floats,
            structs,
            resource: RefCell::new(None),
            walk,
        }
    }

    fn enter<E: serde::ser::Error>(&self) -> Result<Entered<'_>, E> {
        let pending = self.walk.pending.replace(0);
        let admitted = match self.admission {
            None => None,
            Some((ctx, operation)) => {
                let admitted = self.admit(ctx.enter_nested(operation))?;
                let mut nested = Vec::with_capacity(pending);
                for _ in 0..pending {
                    nested.push(self.admit::<E>(ctx.enter_nested(operation))?);
                }
                drop(nested);
                Some(admitted)
            }
        };
        let depth = self.walk.depth.get() + 1;
        self.walk.depth.set(depth);
        if depth > self.walk.peak.get() {
            self.walk.peak.set(depth);
        }
        Ok(Entered {
            walk: self.walk,
            _depth: admitted,
        })
    }

    fn admit<'g, E: serde::ser::Error>(
        &self,
        entered: Result<DepthGuard<'g>, CodecError>,
    ) -> Result<DepthGuard<'g>, E> {
        entered.map_err(|error| {
            if let CodecError::ResourceLimit(limit) = error {
                let mut refusal = self.resource.borrow_mut();
                if refusal.is_none() {
                    *refusal = Some(limit);
                }
            }
            E::custom("canonical JSON resource admission refused")
        })
    }

    fn refused(&self) -> Option<f64> {
        self.refused.get()
    }

    fn refuse<E: serde::ser::Error>(&self, value: f64) -> E {
        self.refused.set(Some(value));
        E::custom(format_args!("non-finite float {value}"))
    }
}

struct FiniteSerializer<'guard, 'ctx, 'input, S> {
    inner: S,
    guard: &'guard FiniteGuard<'ctx, 'input>,
}

impl<'guard, 'ctx, 'input, S> FiniteSerializer<'guard, 'ctx, 'input, S> {
    fn new(inner: S, guard: &'guard FiniteGuard<'ctx, 'input>) -> Self {
        Self { inner, guard }
    }
}

struct FiniteValue<'guard, 'ctx, 'input, 'value, T: ?Sized> {
    value: &'value T,
    guard: &'guard FiniteGuard<'ctx, 'input>,
}

impl<T: ?Sized + Serialize> Serialize for FiniteValue<'_, '_, '_, '_, T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.value
            .serialize(FiniteSerializer::new(serializer, self.guard))
    }
}

struct FiniteCompound<'guard, 'ctx, 'input, C> {
    inner: C,
    guard: &'guard FiniteGuard<'ctx, 'input>,
    _depth: Entered<'guard>,
    _variant_depth: Option<Entered<'guard>>,
}

impl<'guard, 'ctx, 'input, C> FiniteCompound<'guard, 'ctx, 'input, C> {
    fn new(
        inner: C,
        guard: &'guard FiniteGuard<'ctx, 'input>,
        depth: Entered<'guard>,
        variant_depth: Option<Entered<'guard>>,
    ) -> Self {
        Self {
            inner,
            guard,
            _depth: depth,
            _variant_depth: variant_depth,
        }
    }

    fn wrap<'value, T: ?Sized>(
        &self,
        value: &'value T,
    ) -> FiniteValue<'guard, 'ctx, 'input, 'value, T> {
        FiniteValue {
            value,
            guard: self.guard,
        }
    }
}

impl<'guard, 'ctx, 'input, S: Serializer> Serializer for FiniteSerializer<'guard, 'ctx, 'input, S> {
    type Ok = S::Ok;
    type Error = S::Error;
    type SerializeSeq = FiniteCompound<'guard, 'ctx, 'input, S::SerializeSeq>;
    type SerializeTuple = FiniteCompound<'guard, 'ctx, 'input, S::SerializeTuple>;
    type SerializeTupleStruct = FiniteCompound<'guard, 'ctx, 'input, S::SerializeTupleStruct>;
    type SerializeTupleVariant = FiniteCompound<'guard, 'ctx, 'input, S::SerializeTupleVariant>;
    type SerializeMap = FiniteCompound<'guard, 'ctx, 'input, S::SerializeMap>;
    type SerializeStruct = FiniteCompound<'guard, 'ctx, 'input, S::SerializeStruct>;
    type SerializeStructVariant = FiniteCompound<'guard, 'ctx, 'input, S::SerializeStructVariant>;

    fn serialize_f64(self, value: f64) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        match self.guard.floats {
            JsonFloats::SerdeJson | JsonFloats::Value => self.inner.serialize_f64(value + 0.0),
            JsonFloats::Canonical if value.is_finite() => self.inner.serialize_f64(value + 0.0),
            JsonFloats::Canonical => Err(self.guard.refuse(value)),
        }
    }

    fn serialize_f32(self, value: f32) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        match self.guard.floats {
            JsonFloats::SerdeJson => self.inner.serialize_f32(value + 0.0),
            JsonFloats::Value => self.inner.serialize_f64(f64::from(value) + 0.0),
            JsonFloats::Canonical if value.is_finite() => self.inner.serialize_f32(value + 0.0),
            JsonFloats::Canonical => Err(self.guard.refuse(f64::from(value))),
        }
    }

    fn serialize_bool(self, value: bool) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_bool(value)
    }

    fn serialize_i8(self, value: i8) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_i8(value)
    }

    fn serialize_i16(self, value: i16) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_i16(value)
    }

    fn serialize_i32(self, value: i32) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_i32(value)
    }

    fn serialize_i64(self, value: i64) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_i64(value)
    }

    fn serialize_i128(self, value: i128) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_i128(value)
    }

    fn serialize_u8(self, value: u8) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_u8(value)
    }

    fn serialize_u16(self, value: u16) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_u16(value)
    }

    fn serialize_u32(self, value: u32) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_u32(value)
    }

    fn serialize_u64(self, value: u64) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_u64(value)
    }

    fn serialize_u128(self, value: u128) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_u128(value)
    }

    fn serialize_char(self, value: char) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_char(value)
    }

    fn serialize_str(self, value: &str) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_str(value)
    }

    fn serialize_bytes(self, value: &[u8]) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_bytes(value)
    }

    fn serialize_none(self) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_none()
    }

    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        let guard = self.guard;
        self.inner.serialize_some(&FiniteValue { value, guard })
    }

    fn serialize_unit(self) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_unit()
    }

    fn serialize_unit_struct(self, name: &'static str) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_unit_struct(name)
    }

    fn serialize_unit_variant(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
    ) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.serialize_unit_variant(name, index, variant)
    }

    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        name: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        if name == "$serde_json::private::RawValue" {
            let guard = self.guard;
            return self
                .inner
                .serialize_newtype_struct(name, &FiniteValue { value, guard });
        }
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        let guard = self.guard;
        self.inner
            .serialize_newtype_variant(name, index, variant, &FiniteValue { value, guard })
    }

    fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        let depth = self.guard.enter::<S::Error>()?;
        let guard = self.guard;
        self.inner
            .serialize_seq(len)
            .map(|inner| FiniteCompound::new(inner, guard, depth, None))
    }

    fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple, Self::Error> {
        let depth = self.guard.enter::<S::Error>()?;
        let guard = self.guard;
        self.inner
            .serialize_tuple(len)
            .map(|inner| FiniteCompound::new(inner, guard, depth, None))
    }

    fn serialize_tuple_struct(
        self,
        name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleStruct, Self::Error> {
        let depth = self.guard.enter::<S::Error>()?;
        let guard = self.guard;
        self.inner
            .serialize_tuple_struct(name, len)
            .map(|inner| FiniteCompound::new(inner, guard, depth, None))
    }

    fn serialize_tuple_variant(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        let depth = self.guard.enter::<S::Error>()?;
        let variant_depth = self.guard.enter::<S::Error>()?;
        let guard = self.guard;
        self.inner
            .serialize_tuple_variant(name, index, variant, len)
            .map(|inner| FiniteCompound::new(inner, guard, depth, Some(variant_depth)))
    }

    fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        let depth = self.guard.enter::<S::Error>()?;
        let guard = self.guard;
        if let Some(structs) = guard.structs {
            structs.map();
        }
        self.inner
            .serialize_map(len)
            .map(|inner| FiniteCompound::new(inner, guard, depth, None))
    }

    fn serialize_struct(
        self,
        name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        let depth = self.guard.enter::<S::Error>()?;
        let guard = self.guard;
        if let Some(structs) = guard.structs {
            structs.begin(name);
        }
        self.inner
            .serialize_struct(name, len)
            .map(|inner| FiniteCompound::new(inner, guard, depth, None))
    }

    fn serialize_struct_variant(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        let depth = self.guard.enter::<S::Error>()?;
        let variant_depth = self.guard.enter::<S::Error>()?;
        let guard = self.guard;
        self.inner
            .serialize_struct_variant(name, index, variant, len)
            .map(|inner| FiniteCompound::new(inner, guard, depth, Some(variant_depth)))
    }

    fn collect_str<T: ?Sized + Display>(self, value: &T) -> Result<Self::Ok, Self::Error> {
        let _depth = self.guard.enter::<S::Error>()?;
        self.inner.collect_str(value)
    }

    fn is_human_readable(&self) -> bool {
        self.inner.is_human_readable()
    }
}

impl<C: SerializeSeq> SerializeSeq for FiniteCompound<'_, '_, '_, C> {
    type Ok = C::Ok;
    type Error = C::Error;

    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        let wrapped = self.wrap(value);
        self.inner.serialize_element(&wrapped)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        self.inner.end()
    }
}

impl<C: SerializeTuple> SerializeTuple for FiniteCompound<'_, '_, '_, C> {
    type Ok = C::Ok;
    type Error = C::Error;

    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        let wrapped = self.wrap(value);
        self.inner.serialize_element(&wrapped)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        self.inner.end()
    }
}

impl<C: SerializeTupleStruct> SerializeTupleStruct for FiniteCompound<'_, '_, '_, C> {
    type Ok = C::Ok;
    type Error = C::Error;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        let wrapped = self.wrap(value);
        self.inner.serialize_field(&wrapped)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        self.inner.end()
    }
}

impl<C: SerializeTupleVariant> SerializeTupleVariant for FiniteCompound<'_, '_, '_, C> {
    type Ok = C::Ok;
    type Error = C::Error;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        let wrapped = self.wrap(value);
        self.inner.serialize_field(&wrapped)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        self.inner.end()
    }
}

impl<C: SerializeMap> SerializeMap for FiniteCompound<'_, '_, '_, C> {
    type Ok = C::Ok;
    type Error = C::Error;

    fn serialize_key<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), Self::Error> {
        let wrapped = self.wrap(key);
        self.inner.serialize_key(&wrapped)
    }

    fn serialize_value<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        let wrapped = self.wrap(value);
        self.inner.serialize_value(&wrapped)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        self.inner.end()
    }
}

impl<C: SerializeStruct> SerializeStruct for FiniteCompound<'_, '_, '_, C> {
    type Ok = C::Ok;
    type Error = C::Error;

    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        name: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        let wrapped = self.wrap(value);
        self.inner.serialize_field(name, &wrapped)
    }

    fn skip_field(&mut self, name: &'static str) -> Result<(), Self::Error> {
        self.inner.skip_field(name)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        let structs = self.guard.structs;
        let ok = self.inner.end()?;
        if let Some(structs) = structs {
            structs.end();
        }
        Ok(ok)
    }
}

impl<C: SerializeStructVariant> SerializeStructVariant for FiniteCompound<'_, '_, '_, C> {
    type Ok = C::Ok;
    type Error = C::Error;

    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        name: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        let wrapped = self.wrap(value);
        self.inner.serialize_field(name, &wrapped)
    }

    fn skip_field(&mut self, name: &'static str) -> Result<(), Self::Error> {
        self.inner.skip_field(name)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        self.inner.end()
    }
}

#[cfg(test)]
mod tests {
    use super::{write_pretty_json_erased, JsonFloats};

    fn written(value: &serde_json::Value) -> String {
        let mut out = Vec::new();
        write_pretty_json_erased(None, JsonFloats::Canonical, None, &mut out, &|adapter| {
            serde::Serialize::serialize(value, adapter)
        })
        .unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn writes_the_text_of_the_serde_json_pretty_writer() {
        let mut deep = crate::json!({"leaf": [1, {"k": "v"}]});
        for level in 0..150 {
            deep = if level % 2 == 0 {
                crate::json!([deep, level])
            } else {
                crate::json!({"a": deep, "b": []})
            };
        }
        let samples = [
            crate::json!(null),
            crate::json!([]),
            crate::json!({}),
            crate::json!({"a": [], "b": {}, "c": [1, 2.5, "x"], "d": {"e": [[], {}]}}),
            crate::json!([[[1]], {"k": {"l": [true, false, null]}}, "s\"\\\n"]),
            deep,
        ];
        for sample in &samples {
            let expected = serde_json::to_string_pretty(sample).unwrap();
            assert_eq!(written(sample), expected);
        }
    }

    #[test]
    fn pretty_vec_serializer_matches_erased_writer_and_depth_and_refusals() {
        use super::{render_pretty_at, PrettyBatch};
        use std::collections::BTreeMap;

        #[derive(serde::Serialize)]
        struct UnitStruct;

        #[derive(serde::Serialize)]
        struct NewtypeStruct(i32);

        #[derive(serde::Serialize)]
        struct TupleStruct(bool, f32);

        #[derive(serde::Serialize)]
        enum EnumSamples {
            Unit,
            Newtype(String),
            Tuple(i16, Vec<u8>),
            Struct { a: Option<f64>, b: [i32; 2] },
            EmptyTuple(),
            EmptyStruct {},
        }

        struct RawChunk<'a>(&'a str);
        impl serde::Serialize for RawChunk<'_> {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                use serde::ser::SerializeStruct;
                let mut st = s.serialize_struct("$serde_json::private::RawValue", 1)?;
                st.serialize_field("$serde_json::private::RawValue", self.0)?;
                st.end()
            }
        }

        #[derive(serde::Serialize)]
        struct AllTypes {
            b: bool,
            i8_v: i8,
            i16_v: i16,
            i32_v: i32,
            i64_v: i64,
            i128_v: i128,
            u8_v: u8,
            u16_v: u16,
            u32_v: u32,
            u64_v: u64,
            u128_v: u128,
            f32_neg_zero: f32,
            f64_neg_zero: f64,
            ch: char,
            escaped: String,
            opt_none: Option<u32>,
            opt_some: Option<u32>,
            unit: (),
            unit_s: UnitStruct,
            newtype_s: NewtypeStruct,
            tuple_s: TupleStruct,
            variants: Vec<EnumSamples>,
            int_map: BTreeMap<i32, &'static str>,
            empty_seq: Vec<i32>,
            empty_map: BTreeMap<String, i32>,
        }

        let mut int_map = BTreeMap::new();
        int_map.insert(-5, "neg");
        int_map.insert(42, "ans\"\\");

        let value = AllTypes {
            b: true,
            i8_v: -12,
            i16_v: -1234,
            i32_v: -123_456,
            i64_v: i64::MIN,
            i128_v: -1_000_000_000_000_000_000_000,
            u8_v: 255,
            u16_v: 65_535,
            u32_v: 4_000_000_000,
            u64_v: u64::MAX,
            u128_v: 1_000_000_000_000_000_000_000,
            f32_neg_zero: -0.0,
            f64_neg_zero: -0.0,
            ch: 'λ',
            escaped: "line1\nline2\t\"quoted\"\\\u{0007}".to_owned(),
            opt_none: None,
            opt_some: Some(7),
            unit: (),
            unit_s: UnitStruct,
            newtype_s: NewtypeStruct(99),
            tuple_s: TupleStruct(false, 1.25),
            variants: vec![
                EnumSamples::Unit,
                EnumSamples::Newtype("nv".to_owned()),
                EnumSamples::Tuple(3, vec![1, 2]),
                EnumSamples::Struct {
                    a: Some(2.5),
                    b: [4, 5],
                },
                EnumSamples::EmptyTuple(),
                EnumSamples::EmptyStruct {},
            ],
            int_map,
            empty_seq: Vec::new(),
            empty_map: BTreeMap::new(),
        };

        let mut expected = Vec::new();
        write_pretty_json_erased(
            None,
            JsonFloats::Canonical,
            None,
            &mut expected,
            &|adapter| serde::Serialize::serialize(&value, adapter),
        )
        .unwrap();

        let mut actual = Vec::new();
        let depth = render_pretty_at(0, JsonFloats::Canonical, &mut actual, &|adapter| {
            serde::Serialize::serialize(&value, adapter)
        })
        .unwrap();
        assert_eq!(actual, expected);
        assert!(depth >= 4);

        let mut indented = Vec::new();
        let mut batch = PrettyBatch::new(JsonFloats::Canonical);
        let d_indented = batch
            .render_at(3, &mut indented, &|adapter| {
                serde::Serialize::serialize(&value, adapter)
            })
            .unwrap();
        assert_eq!(d_indented, depth);
        let prefix_expected = String::from_utf8(expected.clone())
            .unwrap()
            .replace('\n', "\n      ");
        assert_eq!(String::from_utf8(indented).unwrap(), prefix_expected);

        let mut buf = Vec::new();
        let err = batch
            .render_at(0, &mut buf, &|adapter| {
                serde::Serialize::serialize(&vec![1.0_f64, f64::INFINITY, f64::NAN], adapter)
            })
            .unwrap_err();
        assert!(matches!(err, super::FiniteJsonError::NonFinite(v) if v.is_infinite() && v > 0.0));

        let mut buf_f32 = Vec::new();
        let err_f32 = render_pretty_at(0, JsonFloats::Canonical, &mut buf_f32, &|adapter| {
            serde::Serialize::serialize(&vec![f32::NAN, f32::NEG_INFINITY], adapter)
        })
        .unwrap_err();
        assert!(matches!(err_f32, super::FiniteJsonError::NonFinite(v) if v.is_nan()));

        let mut raw_out = Vec::new();
        let raw_depth = batch
            .render_at(1, &mut raw_out, &|adapter| {
                serde::Serialize::serialize(&vec![RawChunk("{\n    \"k\": 1\n  }")], adapter)
            })
            .unwrap();
        assert_eq!(
            String::from_utf8(raw_out).unwrap(),
            "[\n    {\n    \"k\": 1\n  }\n  ]"
        );
        assert_eq!(raw_depth, 3);
    }
    #[test]
    fn pretty_batch_direct_and_str_match_erased_writer_and_escapes() {
        use super::{write_pretty_json_erased, FiniteJsonError, JsonFloats, PrettyBatch};
        use std::collections::BTreeMap;

        #[derive(serde::Serialize)]
        struct Nested {
            text: String,
            nums: Vec<f64>,
            map: BTreeMap<String, Vec<Option<i64>>>,
            flag: bool,
            ch: char,
        }

        let mut all_ascii = String::new();
        for b in 0_u8..=0x7f {
            all_ascii.push(char::from(b));
        }
        all_ascii.push_str("héllo € 😀");

        let mut map = BTreeMap::new();
        map.insert("plain".to_owned(), vec![Some(-1), None, Some(i64::MAX)]);
        map.insert("a\"b\\c\n\t\x01".to_owned(), vec![Some(0)]);
        let value = Nested {
            text: all_ascii,
            nums: vec![-0.0, 0.0, 1.25, -3.5e-40, 9.876_543_21e100],
            map,
            flag: true,
            ch: '\n',
        };

        for level in [0, 2, 5] {
            let mut erased = Vec::new();
            let mut batch = PrettyBatch::new(JsonFloats::Canonical);
            let d_erased = batch
                .render_at(level, &mut erased, &|s| {
                    serde::Serialize::serialize(&value, s)
                })
                .unwrap();

            let mut direct_bytes = Vec::new();
            let d_direct = batch
                .render_serialize_at(level, &mut direct_bytes, &value)
                .unwrap();

            let mut direct_str = String::new();
            let d_str = batch
                .render_serialize_str_at(level, &mut direct_str, &value)
                .unwrap();

            assert_eq!(direct_bytes, erased);
            assert_eq!(direct_str.as_bytes(), erased.as_slice());
            assert_eq!(d_direct, d_erased);
            assert_eq!(d_str, d_erased);

            if level == 0 {
                let mut walked = Vec::new();
                write_pretty_json_erased(None, JsonFloats::Canonical, None, &mut walked, &|s| {
                    serde::Serialize::serialize(&value, s)
                })
                .unwrap();
                assert_eq!(direct_str.as_bytes(), walked.as_slice());
            }
        }

        let mut batch = PrettyBatch::new(JsonFloats::Canonical);
        let mut s_out = String::new();
        let err = batch
            .render_serialize_str_at(0, &mut s_out, &vec![1.0_f64, f64::NAN, f64::INFINITY])
            .unwrap_err();
        assert!(matches!(err, FiniteJsonError::NonFinite(v) if v.is_nan()));
    }
}
