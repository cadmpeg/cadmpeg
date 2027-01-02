// SPDX-License-Identifier: Apache-2.0
//! Pretty-printing JSON serializer with float filtering, depth admission, and
//! struct-walk callbacks.
//!
//! Hosting the concrete `serde_json::Serializer<&mut dyn Write, PrettyFormatter>`
//! instantiation in `cadmpeg-core` keeps JSON formatting and string escaping
//! compiled once under `cadmpeg-core`'s optimization level instead of being
//! re-monomorphized inside unoptimized downstream crates.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use serde::ser::Serialize;
use sha2::Digest as _;

use crate::decode::{DecodeContext, DepthGuard, ResourceLimit};
use crate::digest_stream::Sha256Stream;
pub use crate::serde_erase::pretty::{line_break_str, EscapedTexts, JsonFloats};
use crate::serde_erase::pretty::{IoSink, PrettyDirectSerializer, PrettyHooks, PrettyRenderer};
use crate::serde_erase::{serialize_with, PrettyVecRenderer, RenderError, SerAdapter, SerError};
use crate::CodecError;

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

impl From<RenderError> for FiniteJsonError {
    fn from(error: RenderError) -> Self {
        match error {
            RenderError::NonFinite(value) => Self::NonFinite(value),
            RenderError::Serialize(error) => Self::Serialize(error),
        }
    }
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
    let hooks = FiniteHooks {
        admission,
        structs,
        resource: None,
        guards: Vec::new(),
        walk: &walk,
    };
    let mut renderer = PrettyRenderer::with_sink(IoSink { writer }, floats, hooks, 0);
    renderer.texts = Some(Arc::clone(&walk.texts));
    let outcome = serialize_with(PrettyDirectSerializer::new(&mut renderer), write);
    if let Some(limit) = renderer.hooks.resource.take() {
        return Err(FiniteJsonError::Resource(limit));
    }
    renderer
        .finish_result(outcome)
        .map(|_| ())
        .map_err(Into::into)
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

    /// Keeps the literals this batch escapes in `texts`.
    #[must_use]
    pub fn keeping(mut self, texts: Arc<EscapedTexts>) -> Self {
        self.renderer.texts = Some(texts);
        self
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
            .map_err(Into::into)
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
            .map_err(Into::into)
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
            .map_err(Into::into)
    }
}

struct WalkShared {
    floats: JsonFloats,
    level: Cell<usize>,
    depth: Cell<usize>,
    peak: Cell<usize>,
    headroom: Option<u64>,
    pending: Cell<usize>,
    texts: Arc<EscapedTexts>,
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
            texts: Arc::default(),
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

    /// The literals the walk has escaped, for the batches that render parts
    /// of it.
    #[must_use]
    pub fn texts(&self) -> Arc<EscapedTexts> {
        Arc::clone(&self.0.texts)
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

struct FiniteHooks<'a, 'input> {
    admission: Option<(&'a DecodeContext<'input>, &'static str)>,
    structs: Option<&'a dyn JsonStructs>,
    resource: Option<ResourceLimit>,
    guards: Vec<DepthGuard<'a>>,
    walk: &'a WalkShared,
}

impl FiniteHooks<'_, '_> {
    fn admit<'g>(
        &mut self,
        entered: Result<DepthGuard<'g>, CodecError>,
    ) -> Result<DepthGuard<'g>, SerError> {
        entered.map_err(|error| {
            if let CodecError::ResourceLimit(limit) = error {
                if self.resource.is_none() {
                    self.resource = Some(limit);
                }
            }
            serde::ser::Error::custom("canonical JSON resource admission refused")
        })
    }
}

impl PrettyHooks for FiniteHooks<'_, '_> {
    fn enter(&mut self) -> Result<(), SerError> {
        let pending = self.walk.pending.replace(0);
        if let Some((ctx, operation)) = self.admission {
            let guard = self.admit(ctx.enter_nested(operation))?;
            let mut nested = Vec::new();
            nested
                .try_reserve_exact(pending)
                .map_err(|_| serde::ser::Error::custom("canonical JSON guard allocation failed"))?;
            for _ in 0..pending {
                nested.push(self.admit(ctx.enter_nested(operation))?);
            }
            drop(nested);
            self.guards.push(guard);
        }
        let depth = self.walk.depth.get() + 1;
        self.walk.depth.set(depth);
        if depth > self.walk.peak.get() {
            self.walk.peak.set(depth);
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.walk.depth.set(self.walk.depth.get() - 1);
        if self.admission.is_some() {
            self.guards.pop();
        }
    }

    fn set_level(&mut self, level: usize) {
        self.walk.level.set(level);
    }

    fn begin_map(&mut self) {
        if let Some(structs) = self.structs {
            structs.map();
        }
    }

    fn begin_struct(&mut self, name: &'static str) {
        if let Some(structs) = self.structs {
            structs.begin(name);
        }
    }

    fn end_struct(&mut self) {
        if let Some(structs) = self.structs {
            structs.end();
        }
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
    fn writes_a_repeated_long_string_as_the_serde_json_writer_does() {
        let line = "v 1.5 \"q\" \\ \u{1} \u{1f}\ttab\n";
        let long = line.repeat((70 << 10) / line.len());
        let longer = format!("{long}{long}");
        let value = crate::json!([long, longer, long, { "k": long }, longer]);

        assert_eq!(
            written(&value),
            serde_json::to_string_pretty(&value).unwrap()
        );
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

    #[test]
    fn finite_json_matches_legacy_raw_struct_newtype_and_bytes_depth() {
        use super::{render_pretty_at, write_pretty_json_erased, JsonFloats, JsonStructs};
        use std::cell::RefCell;

        struct Trace(RefCell<Vec<&'static str>>);
        impl JsonStructs for Trace {
            fn begin(&self, name: &'static str) {
                self.0.borrow_mut().push(name);
            }
            fn end(&self) {
                self.0.borrow_mut().push("end");
            }
        }

        struct RawStruct(&'static str);
        impl serde::Serialize for RawStruct {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                use serde::ser::SerializeStruct;
                let mut st = s.serialize_struct("$serde_json::private::RawValue", 1)?;
                st.serialize_field("$serde_json::private::RawValue", self.0)?;
                st.end()
            }
        }

        struct RawNewtype(&'static str);
        impl serde::Serialize for RawNewtype {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_newtype_struct("$serde_json::private::RawValue", self.0)
            }
        }

        struct RawBytes(&'static [u8]);
        impl serde::Serialize for RawBytes {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_bytes(self.0)
            }
        }

        struct FailingWriter(usize);
        impl std::io::Write for FailingWriter {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                if self.0 == 0 {
                    return Err(std::io::Error::other("sink full"));
                }
                let take = buf.len().min(self.0);
                self.0 -= take;
                Ok(take)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        #[derive(serde::Serialize)]
        enum E {
            Pair(u8, u8),
        }

        // 1. RawValue struct invokes JsonStructs::begin/end, matching old finite_json.
        let trace = Trace(RefCell::new(Vec::new()));
        let mut out = Vec::new();
        write_pretty_json_erased(None, JsonFloats::Canonical, Some(&trace), &mut out, &|s| {
            serde::Serialize::serialize(&RawStruct("{\"a\":1}"), s)
        })
        .unwrap();
        assert_eq!(out, b"{\"a\":1}");
        assert_eq!(
            *trace.0.borrow(),
            vec!["$serde_json::private::RawValue", "end"]
        );

        // 2. Newtype struct named RAW_VALUE_TOKEN is serialized as a quoted JSON string.
        let mut out = Vec::new();
        write_pretty_json_erased(None, JsonFloats::Canonical, None, &mut out, &|s| {
            serde::Serialize::serialize(&RawNewtype("{\"a\":1}"), s)
        })
        .unwrap();
        assert_eq!(out, b"\"{\\\"a\\\":1}\"");

        // 3. serialize_bytes only enters depth once for the byte array, not per byte.
        let mut out = Vec::new();
        let depth = render_pretty_at(0, JsonFloats::Canonical, &mut out, &|s| {
            serde::Serialize::serialize(&RawBytes(&[1, 2, 3]), s)
        })
        .unwrap();
        assert_eq!(out, b"[\n  1,\n  2,\n  3\n]");
        assert_eq!(depth, 1);

        // 4. Variant compound error unwinds depth/level cleanly on sink write failure.
        let mut w = FailingWriter(10);
        let err = write_pretty_json_erased(None, JsonFloats::Canonical, None, &mut w, &|s| {
            serde::Serialize::serialize(&E::Pair(1, 2), s)
        })
        .unwrap_err();
        assert!(matches!(err, super::FiniteJsonError::Serialize(_)));
    }

    #[test]
    fn pretty_map_keys_reject_some_and_always_quote_inside_raw_value() {
        use super::{write_pretty_json_erased, FiniteJsonError, JsonFloats, PrettyBatch};
        use serde::ser::SerializeMap as _;
        use std::collections::BTreeMap;

        #[derive(serde::Serialize)]
        enum Key {
            Alpha,
        }

        struct RawMap;
        impl serde::Serialize for RawMap {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                let mut m = s.serialize_map(Some(2))?;
                m.serialize_entry("raw_key", &1_u8)?;
                m.serialize_entry(&Key::Alpha, &2_u8)?;
                m.end()
            }
        }

        struct RawWrappedMap;
        impl serde::Serialize for RawWrappedMap {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                use serde::ser::SerializeStruct as _;
                let mut st = s.serialize_struct("$serde_json::private::RawValue", 1)?;
                st.serialize_field("$serde_json::private::RawValue", &RawMap)?;
                st.end()
            }
        }

        let map = BTreeMap::from([(Some("k"), 1_u8)]);
        let mut batch = PrettyBatch::new(JsonFloats::Canonical);

        let mut vec_out = Vec::new();
        let err = batch
            .render_at(0, &mut vec_out, &|s| serde::Serialize::serialize(&map, s))
            .unwrap_err();
        assert!(
            matches!(err, FiniteJsonError::Serialize(ref e) if e.to_string().contains("key must be a string")),
            "render_at accepted Some key: {vec_out:?} / {err:?}"
        );

        vec_out.clear();
        let err = batch
            .render_serialize_at(0, &mut vec_out, &map)
            .unwrap_err();
        assert!(
            matches!(err, FiniteJsonError::Serialize(ref e) if e.to_string().contains("key must be a string")),
            "render_serialize_at accepted Some key: {vec_out:?} / {err:?}"
        );

        let mut str_out = String::new();
        let err = batch
            .render_serialize_str_at(0, &mut str_out, &map)
            .unwrap_err();
        assert!(
            matches!(err, FiniteJsonError::Serialize(ref e) if e.to_string().contains("key must be a string")),
            "render_serialize_str_at accepted Some key: {str_out:?} / {err:?}"
        );

        let expected = "{\n  \"raw_key\": 1,\n  \"Alpha\": 2\n}";
        vec_out.clear();
        batch
            .render_at(0, &mut vec_out, &|s| {
                serde::Serialize::serialize(&RawWrappedMap, s)
            })
            .unwrap();
        assert_eq!(std::str::from_utf8(&vec_out).unwrap(), expected);

        vec_out.clear();
        batch
            .render_serialize_at(0, &mut vec_out, &RawWrappedMap)
            .unwrap();
        assert_eq!(std::str::from_utf8(&vec_out).unwrap(), expected);

        str_out.clear();
        batch
            .render_serialize_str_at(0, &mut str_out, &RawWrappedMap)
            .unwrap();
        assert_eq!(str_out, expected);

        vec_out.clear();
        write_pretty_json_erased(None, JsonFloats::Canonical, None, &mut vec_out, &|s| {
            serde::Serialize::serialize(&RawWrappedMap, s)
        })
        .unwrap();
        assert_eq!(std::str::from_utf8(&vec_out).unwrap(), expected);
    }
}
