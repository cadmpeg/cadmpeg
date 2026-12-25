// SPDX-License-Identifier: Apache-2.0
//! Frame SAB (ACIS binary) token streams.
//!
//! The active slice of an ASM `.smbh` or `.smb` stream uses one-byte type tags.
//! Payloads have fixed widths or length prefixes. A `0x11` tag terminates a
//! record at subtype depth zero, while `0x0f` and `0x10` delimit subtype scopes.
//! Record names join a chain of `0x0e` sub-identifiers ending in one `0x0d`
//! identifier.
//!
//! [`frame_solved`] frames the solved records of a model stream as its header
//! declares them, and [`frame`] frames one byte range. Framing every token
//! preserves byte synchronization and record extents without requiring semantic
//! decoding of each payload.

use crate::kernel_header::{BinaryHeader, RefWidth};
use crate::stream_error::{StreamError, StreamFailure, StreamFormat};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use std::borrow::{Borrow, Cow};
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{Arc, OnceLock};

/// The signed little-endian integer of `width` bytes at `offset`.
#[must_use]
pub(crate) fn int_le_at(bytes: &[u8], offset: usize, width: RefWidth) -> Option<i64> {
    match width {
        RefWidth::Four => Some(i64::from(View::i32_le_at(bytes, offset)?)),
        RefWidth::Eight => View::i64_le_at(bytes, offset),
    }
}

/// Whether an exact short identifier token begins at `at`.
///
/// Header partition scanners use this after the framed solved records. Keeping
/// the token law with SAB framing prevents ACIS and ASM headers from defining
/// subtly different boundary recognizers.
#[cfg(test)]
pub(crate) fn exact_identifier_at(bytes: &[u8], at: usize, expected: &str) -> bool {
    let Some((&0x0d, rest)) = bytes.get(at..).and_then(|tail| tail.split_first()) else {
        return false;
    };
    let Some((&length, payload)) = rest.split_first() else {
        return false;
    };
    usize::from(length) == expected.len()
        && payload.get(..usize::from(length)) == Some(expected.as_bytes())
}

/// The record that closes the solved partition of a binary stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Boundary {
    /// The first record of the construction history: the
    /// `Begin-of-ACIS-History-Data` or `Begin-of-ASM-History-Data` preamble, or
    /// a `delta_state` in a stream that stores no preamble.
    History,
    /// `End-of-ACIS-data` or `End-of-ASM-data`.
    End,
}

impl Boundary {
    /// The boundary that a record with the name chain `parts` marks. The names
    /// are stored as one identifier or as one identifier per word.
    pub(crate) fn of<W: AsRef<[u8]>>(parts: &[W]) -> Option<Self> {
        let named = |name: &&[u8]| match parts {
            [whole] => whole.as_ref() == *name,
            words => words
                .iter()
                .map(AsRef::as_ref)
                .eq(name.split(|byte| *byte == b'-')),
        };
        if parts.first()?.as_ref() == b"delta_state" || HISTORY_PREAMBLES.iter().any(named) {
            Some(Self::History)
        } else {
            DATA_ENDS.iter().any(named).then_some(Self::End)
        }
    }
}

/// The names of the record that starts the construction history.
const HISTORY_PREAMBLES: [&[u8]; 2] = [b"Begin-of-ACIS-History-Data", b"Begin-of-ASM-History-Data"];
/// The names of the record that ends the stream.
const DATA_ENDS: [&[u8]; 2] = [b"End-of-ACIS-data", b"End-of-ASM-data"];

/// Number of words in the longest name chain that [`Boundary::of`] knows.
const BOUNDARY_WORDS: usize = 5;

enum SkippedToken<'a> {
    Ident(RawIdent<'a>),
    SubIdent(RawIdent<'a>),
    SubtypeOpen,
    SubtypeClose,
    Terminator,
    Other,
}

#[inline]
fn skip_sab_token(
    bytes: &[u8],
    mut pos: usize,
    ref_width: RefWidth,
) -> Option<(SkippedToken<'_>, usize)> {
    let mut tag = *bytes.get(pos)?;
    if tag == 0x00 {
        if let Some(next_pos) = skip_untagged_naming_block(bytes, pos) {
            pos = next_pos;
            tag = *bytes.get(pos)?;
        }
    }
    let int_bytes = match ref_width {
        RefWidth::Four => 4,
        RefWidth::Eight => 8,
    };
    let p = pos + 1;
    let check_end = |start: usize, len: usize| -> Option<usize> {
        let end = start.checked_add(len)?;
        (end <= bytes.len()).then_some(end)
    };
    let out = match tag {
        0x02 => (SkippedToken::Other, check_end(p, 1)?),
        0x03 => (SkippedToken::Other, check_end(p, 2)?),
        0x04 | 0x0c | 0x15 => (SkippedToken::Other, check_end(p, int_bytes)?),
        0x05 => (SkippedToken::Other, check_end(p, 4)?),
        0x06 | 0x17 => (SkippedToken::Other, check_end(p, 8)?),
        0x07 => {
            let len = usize::from(*bytes.get(p)?);
            (SkippedToken::Other, check_end(p + 1, len)?)
        }
        0x08 => {
            let len = usize::from(View::u16_le_at(bytes, p)?);
            (SkippedToken::Other, check_end(p + 2, len)?)
        }
        0x09 | 0x12 => {
            let len = int_le_at(bytes, p, ref_width)?;
            let len = usize::try_from(len).ok()?;
            (SkippedToken::Other, check_end(p + int_bytes, len)?)
        }
        0x0a | 0x0b => (SkippedToken::Other, p),
        0x0d | 0x0e => {
            let len = usize::from(*bytes.get(p)?);
            let start = p + 1;
            let end = check_end(start, len)?;
            let raw = RawIdent {
                bytes: &bytes[start..end],
                offset: start,
                tag,
            };
            let kind = if tag == 0x0d {
                SkippedToken::Ident(raw)
            } else {
                SkippedToken::SubIdent(raw)
            };
            (kind, end)
        }
        0x0f => (SkippedToken::SubtypeOpen, p),
        0x10 => (SkippedToken::SubtypeClose, p),
        TERMINATOR_TAG => (SkippedToken::Terminator, p),
        0x13 | 0x14 => (SkippedToken::Other, check_end(p, 24)?),
        0x16 => (SkippedToken::Other, check_end(p, 16)?),
        _ => return None,
    };
    Some(out)
}

/// Offset of the first construction-history record, found from record
/// boundaries and names without constructing a record table. String payloads
/// can store the same bytes as a name, so a byte search does not find it.
pub(crate) fn scan_history_boundary(
    bytes: &[u8],
    start: usize,
    ref_width: RefWidth,
) -> Option<usize> {
    let mut pos = start;
    while pos < bytes.len() {
        let rec_start = pos;
        let mut words: [&[u8]; BOUNDARY_WORDS] = [&[]; BOUNDARY_WORDS];
        let mut word_count = 0usize;
        let mut name_done = false;
        let mut depth = 0usize;
        loop {
            let (skipped, next) = skip_sab_token(bytes, pos, ref_width)?;
            pos = next;
            let last_word = matches!(skipped, SkippedToken::Ident(_));
            match skipped {
                SkippedToken::SubIdent(word) | SkippedToken::Ident(word) if !name_done => {
                    word.text().ok()?;
                    if let Some(slot) = words.get_mut(word_count) {
                        *slot = word.bytes;
                    }
                    word_count += 1;
                    if last_word {
                        name_done = true;
                        let chain = words.get(..word_count).unwrap_or_default();
                        if Boundary::of(chain) == Some(Boundary::History) {
                            return Some(rec_start);
                        }
                    }
                }
                SkippedToken::Terminator if depth == 0 => break,
                SkippedToken::Terminator => return None,
                payload => {
                    name_done = true;
                    match payload {
                        SkippedToken::SubtypeOpen => depth = depth.checked_add(1)?,
                        SkippedToken::SubtypeClose => depth = depth.checked_sub(1)?,
                        _ => {}
                    }
                }
            }
        }
    }
    None
}

/// Whether a record name chain is the history-section wrapper of a
/// construction-history archive: `End-of-ASM-History-Section` on the ASM
/// branch or `End-of-ACIS-History-Section` on the ACIS branch.
fn history_section_chain(parts: &[&str]) -> bool {
    matches!(parts, ["End", "of", "ASM" | "ACIS", "History", "Section"])
}

/// A decoded SAB token. The codec assigns typed values to the payload it
/// consumes; framing preserves every token so record boundaries stay exact.
#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    /// `0x02` unsigned 8-bit.
    Char(u8),
    /// `0x03` signed 16-bit.
    Short(i16),
    /// `0x04` signed integer of the stream's ref width.
    Long(i64),
    /// `0x05` IEEE float32.
    Float(f32),
    /// `0x06` IEEE float64.
    Double(f64),
    /// `0x07`/`0x08`/`0x09`/`0x12` UTF-8 string. The `0x07` length prefix is
    /// one byte, `0x08` two bytes, and `0x09`/`0x12` the stream's ref width.
    Str(String),
    /// `0x0a` logical true (also `reversed` in sense fields).
    True,
    /// `0x0b` logical false (also `forward` in sense fields).
    False,
    /// `0x0c` entity reference (`RecordTable` index; `-1` is null).
    Ref(i64),
    /// `0x0f` subtype-scope open.
    SubtypeOpen,
    /// `0x10` subtype-scope close.
    SubtypeClose,
    /// `0x15` enumeration / secondary integer.
    Enum(i64),
    /// `0x13` 3D position `(x, y, z)`.
    Position([f64; 3]),
    /// `0x14` 3D vector `(x, y, z)`.
    Vector3([f64; 3]),
    /// `0x16` 2D `(u, v)` vector.
    Vector2([f64; 2]),
    /// `0x17` `AutoCAD` ASM int64 attribute value.
    Int64(i64),
    /// `0x0d` identifier inside a record payload: the terminal component of a
    /// subtype definition's name chain, e.g. `nubs` in a B-spline cache or
    /// `exactcur` in a legacy intcurve construction.
    Ident(SymStr),
    /// `0x0e` sub-identifier inside a record payload: a non-terminal component
    /// of a subtype definition's name chain, e.g. `full` preceding `nubs`.
    SubIdent(SymStr),
}

/// Chunk target for slab-backed [`TokenSlice`] allocation during SAB framing.
pub const SLAB_CHUNK_TOKENS: usize = 4096;

#[derive(Debug, Clone)]
enum SymInner {
    Static(&'static str),
    Owned(Box<str>),
}

/// Interned identifier string for [`Token::Ident`] and [`Token::SubIdent`].
///
/// Known ACIS/ASM identifier tokens share static strings without heap
/// allocation; uncommon names store an exact-fit boxed string.
#[derive(Debug, Clone)]
pub struct SymStr(SymInner);

impl SymStr {
    /// Intern `s` against the static ASM/ACIS identifier table or box it.
    #[must_use]
    pub fn intern(s: &str) -> Self {
        if let Some(static_str) = static_ident(s) {
            Self(SymInner::Static(static_str))
        } else {
            Self(SymInner::Owned(Box::from(s)))
        }
    }

    /// Borrow as `&str`.
    #[inline]
    #[must_use]
    pub fn as_str(&self) -> &str {
        match &self.0 {
            SymInner::Static(s) => s,
            SymInner::Owned(s) => s,
        }
    }
}

fn static_ident(s: &str) -> Option<&'static str> {
    match s {
        "nubs" => Some("nubs"),
        "nurbs" => Some("nurbs"),
        "full" => Some("full"),
        "summary" => Some("summary"),
        "forward" => Some("forward"),
        "reversed" => Some("reversed"),
        "forward_v" => Some("forward_v"),
        "reversed_v" => Some("reversed_v"),
        "single" => Some("single"),
        "double" => Some("double"),
        "unknown" => Some("unknown"),
        "in" => Some("in"),
        "out" => Some("out"),
        "both" => Some("both"),
        "free" => Some("free"),
        "connected" => Some("connected"),
        "unconnected" => Some("unconnected"),
        "open" => Some("open"),
        "closed" => Some("closed"),
        "periodic" => Some("periodic"),
        "non_periodic" => Some("non_periodic"),
        "null_bs" => Some("null_bs"),
        "nil" => Some("nil"),
        "null" => Some("null"),
        "none" => Some("none"),
        "T" => Some("T"),
        "F" => Some("F"),
        "I" => Some("I"),
        "true" => Some("true"),
        "false" => Some("false"),
        "exactcur" => Some("exactcur"),
        "intcur" => Some("intcur"),
        "lawintcur" => Some("lawintcur"),
        "parcur" => Some("parcur"),
        "projcur" => Some("projcur"),
        "compcur" => Some("compcur"),
        "surfintcur" => Some("surfintcur"),
        "ss_int_cur" => Some("ss_int_cur"),
        "pcur" => Some("pcur"),
        "spl_sur" => Some("spl_sur"),
        "rot_sur" => Some("rot_sur"),
        "skin_sur" => Some("skin_sur"),
        "sweep_sur" => Some("sweep_sur"),
        "offset_sur" => Some("offset_sur"),
        "blend_sur" => Some("blend_sur"),
        "pipe_sur" => Some("pipe_sur"),
        "cone" => Some("cone"),
        "plane" => Some("plane"),
        "sphere" => Some("sphere"),
        "torus" => Some("torus"),
        "straight" => Some("straight"),
        "ellipse" => Some("ellipse"),
        "helix" => Some("helix"),
        "helix_cur" => Some("helix_cur"),
        "bs2" => Some("bs2"),
        "bs3" => Some("bs3"),
        "same" => Some("same"),
        "opposite" => Some("opposite"),
        "positive" => Some("positive"),
        "negative" => Some("negative"),
        "approx" => Some("approx"),
        "exact" => Some("exact"),
        "manifold" => Some("manifold"),
        "non_manifold" => Some("non_manifold"),
        "solid" => Some("solid"),
        "sheet" => Some("sheet"),
        "body" => Some("body"),
        "lump" => Some("lump"),
        "shell" => Some("shell"),
        "subshell" => Some("subshell"),
        "face" => Some("face"),
        "loop" => Some("loop"),
        "wire" => Some("wire"),
        "coedge" => Some("coedge"),
        "edge" => Some("edge"),
        "vertex" => Some("vertex"),
        "point" => Some("point"),
        "transform" => Some("transform"),
        "wcs" => Some("wcs"),
        "eyepoint" => Some("eyepoint"),
        "curve" => Some("curve"),
        "surface" => Some("surface"),
        "attrib" => Some("attrib"),
        "entity" => Some("entity"),
        "copy" => Some("copy"),
        "merge" => Some("merge"),
        "split" => Some("split"),
        "delete" => Some("delete"),
        "create" => Some("create"),
        "modify" => Some("modify"),
        "delta" => Some("delta"),
        "state" => Some("state"),
        "history" => Some("history"),
        "default" => Some("default"),
        "all" => Some("all"),
        "any" => Some("any"),
        "u" => Some("u"),
        "v" => Some("v"),
        _ => None,
    }
}

impl Deref for SymStr {
    type Target = str;

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
}

impl AsRef<str> for SymStr {
    #[inline]
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl Borrow<str> for SymStr {
    #[inline]
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for SymStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl PartialEq for SymStr {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for SymStr {}

impl PartialEq<str> for SymStr {
    #[inline]
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for SymStr {
    #[inline]
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<String> for SymStr {
    #[inline]
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other.as_str()
    }
}

impl PartialEq<SymStr> for str {
    #[inline]
    fn eq(&self, other: &SymStr) -> bool {
        self == other.as_str()
    }
}

impl PartialEq<SymStr> for &str {
    #[inline]
    fn eq(&self, other: &SymStr) -> bool {
        *self == other.as_str()
    }
}

impl PartialEq<SymStr> for String {
    #[inline]
    fn eq(&self, other: &SymStr) -> bool {
        self.as_str() == other.as_str()
    }
}

impl PartialOrd for SymStr {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SymStr {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl Hash for SymStr {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl From<&str> for SymStr {
    #[inline]
    fn from(value: &str) -> Self {
        Self::intern(value)
    }
}

impl From<String> for SymStr {
    #[inline]
    fn from(value: String) -> Self {
        if let Some(static_str) = static_ident(&value) {
            Self(SymInner::Static(static_str))
        } else {
            Self(SymInner::Owned(value.into_boxed_str()))
        }
    }
}

impl From<Box<str>> for SymStr {
    #[inline]
    fn from(value: Box<str>) -> Self {
        if let Some(static_str) = static_ident(&value) {
            Self(SymInner::Static(static_str))
        } else {
            Self(SymInner::Owned(value))
        }
    }
}

impl Token {
    /// Whether this token is a payload identifier ([`Token::Ident`] or
    /// [`Token::SubIdent`]).
    ///
    /// Positional field semantics in topology tables and serialized counts use
    /// value tokens. Payload identifiers name constructions; [`Record::chunk`]
    /// and [`Record::chunk_len`] skip them.
    #[inline]
    pub fn is_payload_ident(&self) -> bool {
        matches!(self, Token::Ident(_) | Token::SubIdent(_))
    }
}

/// Shared, slab-backed slice of [`Token`] values with precomputed summary flags.
#[derive(Debug, Clone)]
pub struct TokenSlice {
    slab: Arc<[Token]>,
    start: u32,
    len: u32,
    flags: u8,
}

impl TokenSlice {
    /// Bit flag: contains at least one [`Token::SubtypeOpen`].
    pub const FLAG_HAS_SUBTYPE_OPEN: u8 = 1 << 0;
    /// Bit flag: contains `nubs` or `nurbs` as a [`Token::Ident`].
    pub const FLAG_HAS_BSPLINE_MARKER: u8 = 1 << 1;
    /// Bit flag: contains at least one [`Token::Ident`] or [`Token::SubIdent`].
    pub const FLAG_HAS_PAYLOAD_IDENT: u8 = 1 << 2;
    /// Bit flag: contains at least one non-null [`Token::Ref`] (`>= 0`).
    pub const FLAG_HAS_REF: u8 = 1 << 3;
    /// Bit flag: contains no payload identifier tokens (chunks equal raw slice).
    pub const FLAG_FLAT_CHUNKS: u8 = 1 << 4;

    /// Empty token slice sharing a single static slab allocation.
    #[must_use]
    pub fn empty() -> Self {
        static EMPTY: OnceLock<Arc<[Token]>> = OnceLock::new();
        let slab = EMPTY.get_or_init(|| Arc::from([])).clone();
        Self {
            slab,
            start: 0,
            len: 0,
            flags: Self::FLAG_FLAT_CHUNKS,
        }
    }

    /// Compute the summary flags for a slice of tokens.
    #[must_use]
    pub fn compute_flags(tokens: &[Token]) -> u8 {
        let mut flags = 0_u8;
        for token in tokens {
            match token {
                Token::SubtypeOpen => flags |= Self::FLAG_HAS_SUBTYPE_OPEN,
                Token::Ident(name) => {
                    flags |= Self::FLAG_HAS_PAYLOAD_IDENT;
                    if name == "nubs" || name == "nurbs" {
                        flags |= Self::FLAG_HAS_BSPLINE_MARKER;
                    }
                }
                Token::SubIdent(_) => flags |= Self::FLAG_HAS_PAYLOAD_IDENT,
                Token::Ref(v) if *v >= 0 => flags |= Self::FLAG_HAS_REF,
                _ => {}
            }
        }
        if flags & Self::FLAG_HAS_PAYLOAD_IDENT == 0 {
            flags |= Self::FLAG_FLAT_CHUNKS;
        }
        flags
    }

    /// Build a [`TokenSlice`] referencing `[start..start + len]` inside `slab`
    /// with precomputed `flags`.
    #[must_use]
    pub(crate) fn from_slab_parts(slab: Arc<[Token]>, start: u32, len: u32, flags: u8) -> Self {
        Self {
            slab,
            start,
            len,
            flags,
        }
    }

    /// Build an owned [`TokenSlice`] from a `Vec<Token>`.
    #[must_use]
    pub fn from_vec(tokens: Vec<Token>) -> Self {
        if tokens.is_empty() {
            return Self::empty();
        }
        Self::from(Arc::<[Token]>::from(tokens))
    }

    /// Return the underlying slice of tokens.
    #[inline]
    #[must_use]
    pub fn as_slice(&self) -> &[Token] {
        let start = usize::try_from(self.start).unwrap_or(0);
        let len = usize::try_from(self.len).unwrap_or(0);
        let Some(end) = start.checked_add(len) else {
            return &[];
        };
        self.slab.get(start..end).unwrap_or(&[])
    }

    /// Whether two [`TokenSlice`] values point to the exact same slab range.
    #[inline]
    #[must_use]
    pub fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.slab, &other.slab) && self.start == other.start && self.len == other.len
    }

    /// Precomputed token summary flags.
    #[inline]
    #[must_use]
    pub fn flags(&self) -> u8 {
        self.flags
    }

    /// Whether the slice contains any [`Token::SubtypeOpen`].
    #[inline]
    #[must_use]
    pub fn has_subtype_open(&self) -> bool {
        self.flags & Self::FLAG_HAS_SUBTYPE_OPEN != 0
    }

    /// Whether the slice contains a `nubs` or `nurbs` payload identifier.
    #[inline]
    #[must_use]
    pub fn has_bspline_marker(&self) -> bool {
        self.flags & Self::FLAG_HAS_BSPLINE_MARKER != 0
    }

    /// Whether the slice contains any payload identifier token.
    #[inline]
    #[must_use]
    pub fn has_payload_ident(&self) -> bool {
        self.flags & Self::FLAG_HAS_PAYLOAD_IDENT != 0
    }

    /// Whether the slice contains any non-null [`Token::Ref`] (`>= 0`).
    #[inline]
    #[must_use]
    pub fn has_ref(&self) -> bool {
        self.flags & Self::FLAG_HAS_REF != 0
    }

    /// Whether every token in the slice is a value chunk (no payload idents).
    #[inline]
    #[must_use]
    pub fn has_flat_chunks(&self) -> bool {
        self.flags & Self::FLAG_FLAT_CHUNKS != 0
    }

    /// Mutate tokens in a unique buffer and recompute [`Self::flags`].
    pub fn with_mut<R>(&mut self, f: impl FnOnce(&mut [Token]) -> R) -> R {
        let len = usize::try_from(self.len).unwrap_or(0);
        if self.start == 0 && len == self.slab.len() {
            if let Some(owned) = Arc::get_mut(&mut self.slab) {
                let result = f(owned);
                self.flags = Self::compute_flags(owned);
                return result;
            }
        }
        let mut copied = self.as_slice().to_vec();
        let result = f(&mut copied);
        *self = Self::from_vec(copied);
        result
    }
}

impl Deref for TokenSlice {
    type Target = [Token];

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

impl AsRef<[Token]> for TokenSlice {
    #[inline]
    fn as_ref(&self) -> &[Token] {
        self.as_slice()
    }
}

impl Default for TokenSlice {
    #[inline]
    fn default() -> Self {
        Self::empty()
    }
}

impl PartialEq for TokenSlice {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.ptr_eq(other) || self.as_slice() == other.as_slice()
    }
}

impl Eq for TokenSlice {}

impl From<Vec<Token>> for TokenSlice {
    #[inline]
    fn from(tokens: Vec<Token>) -> Self {
        Self::from_vec(tokens)
    }
}

impl From<&[Token]> for TokenSlice {
    #[inline]
    fn from(tokens: &[Token]) -> Self {
        if tokens.is_empty() {
            return Self::empty();
        }
        Self::from(Arc::<[Token]>::from(tokens))
    }
}

impl From<Arc<[Token]>> for TokenSlice {
    #[inline]
    fn from(slab: Arc<[Token]>) -> Self {
        if slab.is_empty() {
            return Self::empty();
        }
        let Ok(len) = u32::try_from(slab.len()) else {
            return Self::empty();
        };
        let flags = Self::compute_flags(&slab);
        Self {
            slab,
            start: 0,
            len,
            flags,
        }
    }
}

impl FromIterator<Token> for TokenSlice {
    #[inline]
    fn from_iter<T: IntoIterator<Item = Token>>(iter: T) -> Self {
        Self::from_vec(iter.into_iter().collect())
    }
}

/// One framed record: its `RecordTable` index, assembled name, payload tokens
/// (the tokens after the name chain), and byte extent within the stream.
#[derive(Debug, Clone)]
pub struct Record {
    /// `RecordTable` index. `asmheader` is index 0.
    pub index: usize,
    /// Full `-`-joined record name, e.g. `cone-surface`, `body`.
    pub name: String,

    /// Payload tokens following the name chain (subtype delimiters included).
    pub tokens: TokenSlice,
    /// Byte offset of the record's first name-chain tag in the stream.
    pub offset: usize,
    /// Byte length of the record including its terminator.
    pub len: usize,
}

impl AsRef<Record> for Record {
    fn as_ref(&self) -> &Record {
        self
    }
}

impl Record {
    /// Leading name component used for dispatch, such as `cone` or `body`.
    #[inline]
    #[must_use]
    pub fn head(&self) -> &str {
        let bytes = self.name.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'-' {
                return &self.name[..i];
            }
            i += 1;
        }
        &self.name
    }

    /// Whether the record is an attribute: the last name component, the base
    /// class, is `attrib`.
    #[inline]
    #[must_use]
    pub fn is_attribute(&self) -> bool {
        self.name
            .strip_suffix("attrib")
            .is_some_and(|derived| derived.is_empty() || derived.ends_with('-'))
    }

    /// Returns the `i`th payload value token. Payload identifiers leave field
    /// positions unchanged, so `chunk[i]` has the same meaning in records with
    /// and without named subtypes.
    #[inline]
    pub fn chunk(&self, i: usize) -> Option<&Token> {
        if self.tokens.has_flat_chunks() {
            self.tokens.get(i)
        } else {
            self.chunks().nth(i)
        }
    }

    /// The `chunk[i]` as a non-null entity reference index. Returns `None` for a
    /// null reference (`-1`) or a non-reference token.
    #[inline]
    pub fn ref_at(&self, i: usize) -> Option<i64> {
        if !self.tokens.has_ref() {
            return None;
        }
        match self.chunk(i) {
            Some(Token::Ref(v)) if *v >= 0 => Some(*v),
            _ => None,
        }
    }

    /// The payload value tokens in order, payload identifiers skipped: the
    /// stream that `chunk[i]` indexes.
    #[inline]
    pub fn chunks(&self) -> impl DoubleEndedIterator<Item = &Token> {
        self.tokens.iter().filter(|t| !t.is_payload_ident())
    }

    /// Number of payload value tokens: the length of the stream that
    /// `chunk[i]` indexes.
    #[inline]
    pub fn chunk_len(&self) -> usize {
        if self.tokens.has_flat_chunks() {
            self.tokens.len()
        } else {
            self.chunks().count()
        }
    }

    /// The record's bytes in `stream`, the bytes it was framed in.
    ///
    /// # Errors
    ///
    /// [`CodecError::Malformed`] when the record's extent leaves `stream`.
    pub fn bytes_in<'b>(&self, stream: &'b [u8]) -> Result<&'b [u8], CodecError> {
        self.offset
            .checked_add(self.len)
            .and_then(|end| stream.get(self.offset..end))
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "record {} at byte {} declares {} bytes, beyond the {} the stream holds",
                    self.index,
                    self.offset,
                    self.len,
                    stream.len()
                ))
            })
    }
}

/// Return the absolute byte range inside payload subtype `token_index` when
/// its immediately following identifier is `expected`.
pub fn payload_subtype_range(
    bytes: &[u8],
    record: &Record,
    token_index: usize,
    ref_width: RefWidth,
    expected: &str,
) -> Option<std::ops::Range<usize>> {
    let limit = record.offset.checked_add(record.len)?;
    let bytes = bytes.get(..limit)?;
    let mut pos = record.offset;
    let mut name_done = false;
    let mut payload_index = 0usize;
    while pos < limit {
        let Ok((lexed, next)) = lex(bytes, pos, ref_width) else {
            return None;
        };
        pos = next;
        match lexed {
            Lexed::SubIdent(_) if !name_done => {}
            Lexed::Ident(_) if !name_done => name_done = true,
            Lexed::Value(token) => {
                name_done = true;
                if payload_index == token_index {
                    if !matches!(token, Token::SubtypeOpen) {
                        return None;
                    }
                    let Ok((Lexed::Ident(name) | Lexed::SubIdent(name), start)) =
                        lex(bytes, pos, ref_width)
                    else {
                        return None;
                    };
                    if name.text().ok()? != expected {
                        return None;
                    }
                    pos = start;
                    let mut depth = 1usize;
                    while pos < limit {
                        let token_start = pos;
                        let Ok((nested, next)) = lex(bytes, pos, ref_width) else {
                            return None;
                        };
                        pos = next;
                        match nested {
                            Lexed::Value(Token::SubtypeOpen) => depth += 1,
                            Lexed::Value(Token::SubtypeClose) => {
                                depth -= 1;
                                if depth == 0 {
                                    return Some(start..token_start);
                                }
                            }
                            Lexed::Terminator => return None,
                            _ => {}
                        }
                    }
                    return None;
                }
                payload_index += 1;
            }
            Lexed::Str(_) => {
                name_done = true;
                payload_index += 1;
            }
            Lexed::Terminator => return None,
            Lexed::Ident(_) | Lexed::SubIdent(_) => {}
        }
    }
    None
}

/// Return one payload token and its absolute byte offset by its framed index.
pub fn payload_token(
    bytes: &[u8],
    record: &Record,
    ref_width: RefWidth,
    token_index: usize,
) -> Option<(usize, Token)> {
    let limit = record.offset.checked_add(record.len)?;
    let bytes = bytes.get(..limit)?;
    let mut position = record.offset;
    let mut name_done = false;
    let mut payload_index = 0usize;
    while position < limit {
        let token_offset = position;
        let (lexed, next) = lex(bytes, position, ref_width).ok()?;
        position = next;
        match lexed {
            Lexed::SubIdent(_) if !name_done => {}
            Lexed::Ident(_) if !name_done => name_done = true,
            Lexed::Value(token) => {
                name_done = true;
                if payload_index == token_index {
                    return Some((token_offset, token));
                }
                payload_index += 1;
            }
            Lexed::Str(value) => {
                name_done = true;
                if payload_index == token_index {
                    return Some((token_offset, Token::Str(value.into_owned())));
                }
                payload_index += 1;
            }
            Lexed::Terminator => return None,
            Lexed::Ident(_) | Lexed::SubIdent(_) => {}
        }
    }
    None
}

/// Lex payload tokens from `start` up to a record terminator, the end of
/// `bytes`, or the first byte that does not lex, as [`frame`] types them.
/// Returns the tokens and the byte offset of each token, followed by the
/// offset just past the last token.
pub(crate) fn lex_payload(
    bytes: &[u8],
    start: usize,
    ref_width: RefWidth,
) -> (Vec<Token>, Vec<usize>) {
    let mut tokens = Vec::new();
    let mut offsets = vec![start];
    let mut position = start;
    while position < bytes.len() {
        let Ok((lexed, next)) = lex(bytes, position, ref_width) else {
            break;
        };
        tokens.push(match lexed {
            Lexed::Value(token) => token,
            Lexed::Ident(name) => match name.text() {
                Ok(name) => Token::Ident(SymStr::intern(name)),
                Err(_) => break,
            },
            Lexed::SubIdent(name) => match name.text() {
                Ok(name) => Token::SubIdent(SymStr::intern(name)),
                Err(_) => break,
            },
            Lexed::Str(value) => Token::Str(value.into_owned()),
            Lexed::Terminator => break,
        });
        offsets.push(next);
        position = next;
    }
    (tokens, offsets)
}

/// Read one token starting at `pos`. Returns the token (or a control marker) and
/// the offset just past it. Control tags (`0x0d`/`0x0e` name tokens, `0x11`
/// terminator) are returned via [`Lexed`] so the framer can act on them.
pub(crate) enum Lexed<'a> {
    /// A payload token.
    Value(Token),
    /// `0x0d` identifier (name terminator).
    Ident(RawIdent<'a>),
    /// `0x0e` sub-identifier (name component).
    SubIdent(RawIdent<'a>),
    /// A `0x07`/`0x08`/`0x09`/`0x12` payload string: borrowed when it is UTF-8, else decoded as Windows-1252
    /// (German Inventor stores appearance names such as "Grün - poliert" in the system code page).
    Str(Cow<'a, str>),
    /// `0x11` record terminator.
    Terminator,
}

/// The bytes of a `0x0d` or `0x0e` identifier, not yet decoded.
///
/// A stream that interns identifiers ends a name with `%` and a raw
/// little-endian `u32` table index, and an index can hold any byte value, so
/// the whole identifier is not always UTF-8. Decoding is the consumer's step:
/// [`RawIdent::text`] reads the whole identifier as text, and the intern table
/// reads the name before the suffix.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RawIdent<'a> {
    bytes: &'a [u8],
    /// Stream offset of the first identifier byte.
    offset: usize,
    tag: u8,
}

impl<'a> RawIdent<'a> {
    fn utf8(&self, bytes: &'a [u8]) -> Result<&'a str, StreamError> {
        std::str::from_utf8(bytes).map_err(|error| StreamError {
            format: StreamFormat::Binary,
            offset: self.offset + error.valid_up_to(),
            reason: format!("payload for tag {:#04x} is not valid UTF-8", self.tag),
        })
    }

    /// The whole identifier as UTF-8 text.
    pub(crate) fn text(&self) -> Result<&'a str, StreamError> {
        self.utf8(self.bytes)
    }

    /// The identifier split before a trailing `%` and four index bytes, when it
    /// ends in one. The name part must be UTF-8; the index bytes are raw.
    fn interned(&self) -> Result<Option<(&'a str, u32)>, StreamError> {
        let Some(split) = self.bytes.len().checked_sub(5) else {
            return Ok(None);
        };
        if self.bytes[split] != b'%' {
            return Ok(None);
        }
        let Some(index) = View::u32_le_at(self.bytes, split + 1) else {
            return Ok(None);
        };
        Ok(Some((self.utf8(&self.bytes[..split])?, index)))
    }
}

/// One byte of Windows-1252 as a char (0x80-0x9F the code page's own letters, the rest Latin-1).
fn windows_1252(byte: u8) -> char {
    const HIGH: [char; 32] = [
        '\u{20AC}', '\u{81}', '\u{201A}', '\u{192}', '\u{201E}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{2C6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8D}', '\u{17D}',
        '\u{8F}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}',
        '\u{2014}', '\u{2DC}', '\u{2122}', '\u{161}', '\u{203A}', '\u{153}', '\u{9D}', '\u{17E}',
        '\u{178}',
    ];
    match byte {
        0x80..=0x9f => HIGH[usize::from(byte - 0x80)],
        _ => char::from(byte),
    }
}

/// Tag that ends a record.
const TERMINATOR_TAG: u8 = 0x11;

/// Class identifier of the untagged naming block (asm.md §2.5).
const UNTAGGED_NAMING_CLASS_ID: [u8; 16] = [
    0x08, 0xac, 0x26, 0xae, 0x33, 0xcd, 0xd3, 0x11, 0xb5, 0x89, 0x00, 0x90, 0x27, 0x07, 0xc6, 0xf2,
];

/// Whether the untagged naming block of asm.md §2.5 starts at `pos`: a zero
/// `u32` and the exact class identifier. Byte `0x00` is not a tag, so a stream
/// that frames without this rule has no block at an item position.
fn untagged_naming_block_at(bytes: &[u8], pos: usize) -> bool {
    use crate::layout::acis_untagged_naming_block as block;
    let Some(tail) = bytes.get(pos..) else {
        return false;
    };
    View::u32_le_at(tail, block::ZERO) == Some(0)
        && tail.get(block::CLASS_ID..block::LEN) == Some(&UNTAGGED_NAMING_CLASS_ID[..])
}

#[cold]
#[inline(never)]
fn skip_untagged_naming_block(bytes: &[u8], pos: usize) -> Option<usize> {
    untagged_naming_block_at(bytes, pos)
        .then_some(pos + crate::layout::acis_untagged_naming_block::LEN)
}

/// Read the token at `pos`. An untagged naming block (asm.md §2.5) at `pos`
/// is not a token: the token starts after the block, and the returned end
/// includes the block.
pub(crate) fn lex(
    bytes: &[u8],
    pos: usize,
    ref_width: RefWidth,
) -> Result<(Lexed<'_>, usize), StreamError> {
    match ref_width {
        RefWidth::Four => lex_fast::<false>(bytes, pos),
        RefWidth::Eight => lex_fast::<true>(bytes, pos),
    }
}

#[inline]
fn lex_fast<const WIDE: bool>(
    bytes: &[u8],
    mut pos: usize,
) -> Result<(Lexed<'_>, usize), StreamError> {
    const fn ref_width_const<const WIDE: bool>() -> RefWidth {
        if WIDE {
            RefWidth::Eight
        } else {
            RefWidth::Four
        }
    }
    const fn int_bytes_const<const WIDE: bool>() -> usize {
        if WIDE {
            8
        } else {
            4
        }
    }
    let ref_width = ref_width_const::<WIDE>();
    let int_bytes = int_bytes_const::<WIDE>();
    let mut tag = *bytes.get(pos).ok_or_else(|| StreamError {
        format: StreamFormat::Binary,
        offset: pos,
        reason: "end of stream".to_string(),
    })?;
    if tag == 0x00 {
        if let Some(next_pos) = skip_untagged_naming_block(bytes, pos) {
            pos = next_pos;
            tag = *bytes.get(pos).ok_or_else(|| StreamError {
                format: StreamFormat::Binary,
                offset: pos,
                reason: "end of stream".to_string(),
            })?;
        }
    }
    let err = |reason: &str| StreamError {
        format: StreamFormat::Binary,
        offset: pos,
        reason: reason.to_string(),
    };
    let p = pos + 1;
    let truncated = || StreamError {
        format: StreamFormat::Binary,
        offset: pos,
        reason: format!("truncated payload for tag {tag:#04x}"),
    };
    let identifier = |start: usize, len: usize| {
        let end = start.checked_add(len).ok_or_else(truncated)?;
        let slice = bytes.get(start..end).ok_or_else(truncated)?;
        Ok::<_, StreamError>(RawIdent {
            bytes: slice,
            offset: start,
            tag,
        })
    };
    // payload strings: UTF-8, else Windows-1252 - one appearance name ("Grün - poliert", "Türkis") written in the
    // Windows code page dropped the whole Inventor part; identifiers stay strict
    let payload = |start: usize, len: usize| -> Result<Cow<'_, str>, StreamError> {
        let end = start.checked_add(len).ok_or_else(truncated)?;
        let slice = bytes.get(start..end).ok_or_else(truncated)?;
        Ok(match std::str::from_utf8(slice) {
            Ok(text) => Cow::Borrowed(text),
            Err(_) => Cow::Owned(slice.iter().map(|byte| windows_1252(*byte)).collect()),
        })
    };
    let out = match tag {
        0x02 => (
            Lexed::Value(Token::Char(*bytes.get(p).ok_or_else(truncated)?)),
            p + 1,
        ),
        0x03 => (
            Lexed::Value(Token::Short(
                View::i16_le_at(bytes, p).ok_or_else(truncated)?,
            )),
            p + 2,
        ),
        0x04 => {
            let v = int_le_at(bytes, p, ref_width).ok_or_else(truncated)?;
            (Lexed::Value(Token::Long(v)), p + int_bytes)
        }
        0x05 => (
            Lexed::Value(Token::Float(
                View::f32_le_at(bytes, p).ok_or_else(truncated)?,
            )),
            p + 4,
        ),
        0x06 => (
            Lexed::Value(Token::Double(
                View::f64_le_at(bytes, p).ok_or_else(truncated)?,
            )),
            p + 8,
        ),
        0x07 => {
            let len = usize::from(*bytes.get(p).ok_or_else(truncated)?);
            (Lexed::Str(payload(p + 1, len)?), p + 1 + len)
        }
        0x08 => {
            let len = usize::from(View::u16_le_at(bytes, p).ok_or_else(truncated)?);
            (Lexed::Str(payload(p + 2, len)?), p + 2 + len)
        }
        0x09 | 0x12 => {
            let len = int_le_at(bytes, p, ref_width).ok_or_else(truncated)?;
            let len = usize::try_from(len).map_err(|_| err("negative string length"))?;
            (
                Lexed::Str(payload(p + int_bytes, len)?),
                p + int_bytes + len,
            )
        }
        0x0a => (Lexed::Value(Token::True), p),
        0x0b => (Lexed::Value(Token::False), p),
        0x0c => {
            let v = int_le_at(bytes, p, ref_width).ok_or_else(truncated)?;
            (Lexed::Value(Token::Ref(v)), p + int_bytes)
        }
        0x0d => {
            let len = usize::from(*bytes.get(p).ok_or_else(truncated)?);
            (Lexed::Ident(identifier(p + 1, len)?), p + 1 + len)
        }
        0x0e => {
            let len = usize::from(*bytes.get(p).ok_or_else(truncated)?);
            (Lexed::SubIdent(identifier(p + 1, len)?), p + 1 + len)
        }
        0x0f => (Lexed::Value(Token::SubtypeOpen), p),
        0x10 => (Lexed::Value(Token::SubtypeClose), p),
        TERMINATOR_TAG => (Lexed::Terminator, p),
        0x13 => (
            Lexed::Value(Token::Position(
                View::f64s_le_at(bytes, p).ok_or_else(truncated)?,
            )),
            p + 24,
        ),
        0x14 => (
            Lexed::Value(Token::Vector3(
                View::f64s_le_at(bytes, p).ok_or_else(truncated)?,
            )),
            p + 24,
        ),
        0x15 => {
            let v = int_le_at(bytes, p, ref_width).ok_or_else(truncated)?;
            (Lexed::Value(Token::Enum(v)), p + int_bytes)
        }
        0x16 => {
            let u = View::f64_le_at(bytes, p).ok_or_else(truncated)?;
            let v = View::f64_le_at(bytes, p + 8).ok_or_else(truncated)?;
            (Lexed::Value(Token::Vector2([u, v])), p + 16)
        }
        0x17 => {
            let v = int_le_at(bytes, p, RefWidth::Eight).ok_or_else(truncated)?;
            (Lexed::Value(Token::Int64(v)), p + 8)
        }
        other => {
            return Err(StreamError {
                format: StreamFormat::Binary,
                offset: pos,
                reason: format!("unrecognized tag {other:#04x}"),
            })
        }
    };
    Ok(out)
}

/// The value of the integer between the entity id and the pattern reference in
/// every record of the specimens that store the extended entity base.
pub const EXTENDED_BASE_INTEGER: i64 = -1;

/// The value of the integer a `body` record stores before its first-lump
/// reference in every such specimen.
pub const EXTENDED_BODY_INTEGER: i64 = 0;

/// The integers [`normalize_extended_base`] removed. Neither integer has a
/// neutral projection, and the source states neither one. A removed integer
/// that equals [`EXTENDED_BASE_INTEGER`] or [`EXTENDED_BODY_INTEGER`] loses no
/// information; the deviation counts hold the others.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExtendedBaseRemoval {
    /// Records that lost the integer between the entity id and the pattern
    /// reference.
    pub base_integers: usize,
    /// `body` records that also lost the integer before the first-lump
    /// reference.
    pub body_integers: usize,
    /// Removed base integers that differ from [`EXTENDED_BASE_INTEGER`].
    pub base_deviations: usize,
    /// Removed body integers that differ from [`EXTENDED_BODY_INTEGER`].
    pub body_deviations: usize,
}

impl ExtendedBaseRemoval {
    /// What the source stored in the removed integers and the decode does not
    /// state, or `None` where each one holds the constant of its position.
    #[must_use]
    pub fn loss_text(&self) -> Option<String> {
        (self.base_deviations != 0 || self.body_deviations != 0).then(|| {
            format!(
                "the extended entity base stores an integer other than {EXTENDED_BASE_INTEGER} in \
                 {} record(s), and a body record stores one other than {EXTENDED_BODY_INTEGER} in \
                 {}; the source states neither, and the decoder drops them",
                self.base_deviations, self.body_deviations
            )
        })
    }
}

/// Rewrite records of a save format with the extended entity base to the base
/// the shared decoders read: entity id, then pattern reference. Returns what
/// it removed, for the caller to report.
///
/// A record qualifies when it is not an attribute record (attribute records
/// keep their stored form) and its first four values are the extended base: a
/// reference, two integers and a reference. The second integer is removed. A
/// `body` record then also stores one integer before its first-lump reference,
/// which is removed too.
fn normalize_extended_base(records: &mut [Record]) -> ExtendedBaseRemoval {
    let mut removed = ExtendedBaseRemoval::default();
    for record in records {
        if record.is_attribute() {
            continue;
        }
        let value_positions: Vec<usize> = record
            .tokens
            .iter()
            .enumerate()
            .filter(|(_, token)| !token.is_payload_ident())
            .map(|(position, _)| position)
            .take(5)
            .collect();
        let value = |nth: usize| value_positions.get(nth).map(|&at| &record.tokens[at]);
        if !matches!(
            (value(0), value(1), value(2), value(3)),
            (
                Some(Token::Ref(_)),
                Some(Token::Long(_)),
                Some(Token::Long(_)),
                Some(Token::Ref(_))
            )
        ) {
            continue;
        }
        removed.base_integers += 1;
        if !matches!(value(2), Some(Token::Long(EXTENDED_BASE_INTEGER))) {
            removed.base_deviations += 1;
        }
        let mut drop = vec![value_positions[2]];
        if record.head() == "body" && matches!(value(4), Some(Token::Long(_))) {
            drop.push(value_positions[4]);
            removed.body_integers += 1;
            if !matches!(value(4), Some(Token::Long(EXTENDED_BODY_INTEGER))) {
                removed.body_deviations += 1;
            }
        }
        let kept: Vec<Token> = record
            .tokens
            .iter()
            .enumerate()
            .filter(|(position, _)| !drop.contains(position))
            .map(|(_, token)| token.clone())
            .collect();
        record.tokens = kept.into();
    }
    removed
}

/// Identifier intern table of a stream that writes `name%<u32 LE>` for the
/// first use of an identifier and `%<u32 LE>` for each later use.
struct NameTable<'a> {
    enabled: bool,
    entries: crate::brep::FastMap<u32, &'a str>,
}

impl<'a> NameTable<'a> {
    /// The identifier text with its table suffix resolved.
    fn resolve(&mut self, raw: RawIdent<'a>, offset: usize) -> Result<&'a str, StreamError> {
        if !self.enabled {
            return raw.text();
        }
        let Some((name, id)) = raw.interned()? else {
            return raw.text();
        };
        if name.is_empty() {
            return self.entries.get(&id).copied().ok_or_else(|| StreamError {
                format: StreamFormat::Binary,
                offset,
                reason: format!("identifier refers to undefined name-table entry {id}"),
            });
        }
        self.entries.insert(id, name);
        Ok(name)
    }
}

/// Frame `bytes[start..limit]` into an indexed record table.
///
/// `ref_width` is the stream's reference width (8 for `BinaryFile8`). Framing
/// stops at `limit` or at the `delta_state` history boundary. The declared
/// entity population is admitted once; actual records charge only its excess. A `limit` past
/// the end of `bytes` is a truncated stream, and it is refused with both the
/// declared end and the available length.
pub fn frame(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    limit: usize,
    ref_width: RefWidth,
    declared_entities: Option<u64>,
) -> Result<Vec<Record>, StreamFailure> {
    frame_impl(
        ctx,
        bytes,
        start,
        limit,
        ref_width,
        declared_entities,
        FrameMode {
            extent: Extent::Exact,
            intern_names: false,
        },
    )
    .map(|framed| framed.records)
}

/// Smallest active slice eligible for verified speculative parallel framing.
const PARALLEL_FRAME_MIN_BYTES: usize = 512 << 10;

/// Maximum forward scan from each partition target to locate a candidate record start.
const PARALLEL_CANDIDATE_SCAN_BYTES: usize = 64 << 10;

/// Maximum subtype nesting depth accepted inside a speculative chunk before falling back.
const SPECULATIVE_MAX_DEPTH: usize = 256;

/// Record-count batch each parallel framing worker draws from the shared entity cap.
const PARALLEL_ENTITY_BATCH: usize = 64;

fn draw_entity_quota(remaining: &AtomicUsize) -> usize {
    let mut current = remaining.load(AtomicOrdering::Relaxed);
    loop {
        if current == 0 {
            return 0;
        }
        let take = current.min(PARALLEL_ENTITY_BATCH);
        let next = current - take;
        match remaining.compare_exchange_weak(
            current,
            next,
            AtomicOrdering::Relaxed,
            AtomicOrdering::Relaxed,
        ) {
            Ok(_) => return take,
            Err(observed) => current = observed,
        }
    }
}

/// [`frame`] using verified speculative parallel chunk framing when the slice
/// is large enough and `workers >= 2`. Output and `DecodeContext` admissions
/// match [`frame`] identically.
pub fn frame_parallel(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    limit: usize,
    ref_width: RefWidth,
    declared_entities: Option<u64>,
    workers: usize,
) -> Result<Vec<Record>, StreamFailure> {
    let mode = FrameMode {
        extent: Extent::Exact,
        intern_names: false,
    };
    if workers < 2
        || bytes.get(..limit).is_none()
        || start > limit
        || limit - start < PARALLEL_FRAME_MIN_BYTES
    {
        return frame_impl(ctx, bytes, start, limit, ref_width, declared_entities, mode)
            .map(|framed| framed.records);
    }
    frame_parallel_impl(
        ctx,
        bytes,
        (start, limit),
        ref_width,
        declared_entities,
        mode,
        workers,
    )
    .map(|framed| framed.records)
}

/// The solved records of a binary model stream.
#[derive(Debug)]
pub struct SolvedPartition {
    /// The records in `RecordTable` order. The record that ends the partition
    /// is not one of them.
    pub records: Vec<Record>,
    /// What the reduction of the extended entity base removed from `records`.
    pub removed: ExtendedBaseRemoval,
    /// Byte offset of the first record.
    pub start: usize,
    /// Byte offset of the first byte that framing left unread.
    pub limit: usize,
    /// What the stream stores at `limit`.
    pub end: PartitionEnd,
}

/// How the solved partition of a binary model stream ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartitionEnd {
    /// The end record closes the stream.
    Closed,
    /// Bytes follow the end record.
    Trailing,
    /// The construction history follows.
    History,
    /// The stream ends without an end record.
    Unmarked,
}

impl SolvedPartition {
    /// The offset of the bytes that framing left unread, if it left any.
    #[must_use]
    pub const fn unread(&self) -> Option<usize> {
        match self.end {
            PartitionEnd::Trailing | PartitionEnd::History => Some(self.limit),
            PartitionEnd::Closed | PartitionEnd::Unmarked => None,
        }
    }

    /// Refuse a stream that stores another record, or bytes that do not lex,
    /// after its end record. Values after it belong to the end record, which
    /// states nothing about the model.
    pub fn refuse_trailing(self, bytes: &[u8], ref_width: RefWidth) -> Result<Self, StreamError> {
        if self.end == PartitionEnd::Trailing {
            let mut pos = self.limit;
            while pos < bytes.len() {
                let (lexed, next) = lex(bytes, pos, ref_width)?;
                if matches!(lexed, Lexed::Terminator) {
                    return Err(StreamError {
                        format: StreamFormat::Binary,
                        offset: pos,
                        reason: "a record follows the end record".to_owned(),
                    });
                }
                pos = next;
            }
        }
        Ok(self)
    }
}

/// Frame the solved records of the model stream `bytes`, whose first record is
/// at `start` ([`BinaryHeader::record_stream_start`]).
///
/// Framing stops at the construction history, at the end record, or at the last
/// byte. In a save format of [`EXTENDED_ACIS_SAVE_FORMATS`] it resolves the
/// interned identifiers and reduces the extended entity base, so that a record
/// field has the same position in every save format.
///
/// [`EXTENDED_ACIS_SAVE_FORMATS`]: crate::kernel_header::EXTENDED_ACIS_SAVE_FORMATS
pub fn frame_solved(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    header: &BinaryHeader,
) -> Result<SolvedPartition, StreamFailure> {
    frame_solved_with_workers(ctx, bytes, start, header, 1)
}

/// [`frame_solved`] using verified speculative parallel framing for large
/// non-extended streams when `workers >= 2`.
pub fn frame_solved_with_workers(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    header: &BinaryHeader,
    workers: usize,
) -> Result<SolvedPartition, StreamFailure> {
    let extended = header.metadata.has_extended_records();
    let mode = FrameMode {
        extent: Extent::Solved,
        intern_names: extended,
    };
    let Framed {
        mut records,
        limit,
        boundary,
    } = if !extended
        && workers >= 2
        && start <= bytes.len()
        && bytes.len() - start >= PARALLEL_FRAME_MIN_BYTES
    {
        frame_parallel_impl(
            ctx,
            bytes,
            (start, bytes.len()),
            header.width,
            header.metadata.entity_count,
            mode,
            workers,
        )?
    } else {
        frame_impl(
            ctx,
            bytes,
            start,
            bytes.len(),
            header.width,
            header.metadata.entity_count,
            mode,
        )?
    };
    let removed = if extended {
        normalize_extended_base(&mut records)
    } else {
        ExtendedBaseRemoval::default()
    };
    Ok(SolvedPartition {
        records,
        removed,
        start,
        limit,
        end: match boundary {
            Some(Boundary::History) => PartitionEnd::History,
            Some(Boundary::End) if limit < bytes.len() => PartitionEnd::Trailing,
            Some(Boundary::End) => PartitionEnd::Closed,
            None => PartitionEnd::Unmarked,
        },
    })
}

/// Frame a history-section slice whose final record ends at the enclosing
/// stream boundary without an explicit `0x11` terminator.
pub fn frame_history(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    limit: usize,
    ref_width: RefWidth,
    declared_entities: Option<u64>,
) -> Result<Vec<Record>, StreamFailure> {
    frame_impl(
        ctx,
        bytes,
        start,
        limit,
        ref_width,
        declared_entities,
        FrameMode {
            extent: Extent::OpenEnd,
            intern_names: false,
        },
    )
    .map(|framed| framed.records)
}

/// Where one framing pass stops. Every pass stops at a `delta_state` record.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Extent {
    /// At the limit, which follows the `0x11` terminator of the last record.
    Exact,
    /// At the limit, which can end the last record without a terminator.
    OpenEnd,
    /// Like [`Extent::OpenEnd`], or at the [`Boundary`] of the solved records.
    Solved,
}

/// How one framing pass treats the stream end and identifiers.
#[derive(Clone, Copy)]
struct FrameMode {
    extent: Extent,
    /// Identifiers are resolved through the save format's intern table.
    intern_names: bool,
}

/// The records of one framing pass.
struct Framed {
    records: Vec<Record>,
    /// Offset of the first byte that the pass left unread.
    limit: usize,
    /// The record that stopped the pass before its limit.
    boundary: Option<Boundary>,
}

#[inline]
fn is_asm_record_head(word: &[u8]) -> bool {
    matches!(
        word,
        b"face"
            | b"loop"
            | b"coedge"
            | b"tcoedge"
            | b"edge"
            | b"tedge"
            | b"vertex"
            | b"tvertex"
            | b"point"
            | b"plane"
            | b"cone"
            | b"sphere"
            | b"torus"
            | b"straight"
            | b"ellipse"
            | b"spline"
            | b"intcurve"
            | b"pcurve"
            | b"shell"
            | b"subshell"
            | b"lump"
            | b"body"
            | b"attrib"
            | b"transform"
            | b"ref"
            | b"End"
    )
}

fn probe_three_records(bytes: &[u8], start: usize, limit: usize, ref_width: RefWidth) -> bool {
    let mut pos = start;
    for _ in 0..3 {
        if pos >= limit {
            return false;
        }
        let mut depth = 0usize;
        let mut saw_name = false;
        loop {
            if pos >= limit {
                return false;
            }
            let Some((tok, next)) = skip_sab_token(bytes, pos, ref_width) else {
                return false;
            };
            if next > limit {
                return false;
            }
            pos = next;
            match tok {
                SkippedToken::Ident(raw) | SkippedToken::SubIdent(raw) if !saw_name => {
                    if raw.text().is_err() {
                        return false;
                    }
                    saw_name = true;
                }
                SkippedToken::Terminator if depth == 0 => {
                    if !saw_name {
                        return false;
                    }
                    break;
                }
                SkippedToken::Terminator => return false,
                SkippedToken::SubtypeOpen => {
                    if !saw_name {
                        return false;
                    }
                    depth += 1;
                    if depth > 64 {
                        return false;
                    }
                }
                SkippedToken::SubtypeClose => {
                    let Some(next_depth) = depth.checked_sub(1) else {
                        return false;
                    };
                    depth = next_depth;
                }
                _ => {
                    if !saw_name {
                        return false;
                    }
                }
            }
        }
    }
    true
}

fn find_candidate_record_start(
    bytes: &[u8],
    target: usize,
    limit: usize,
    ref_width: RefWidth,
) -> Option<usize> {
    let scan_start = target.max(1);
    let scan_end = target
        .checked_add(PARALLEL_CANDIDATE_SCAN_BYTES)
        .map_or(limit, |end| end.min(limit));
    let mut pos = scan_start;
    while pos + 2 < scan_end {
        if bytes[pos - 1] == TERMINATOR_TAG && matches!(bytes[pos], 0x0d | 0x0e) {
            let len = usize::from(bytes[pos + 1]);
            if (1..=64).contains(&len) {
                let word_end = pos + 2 + len;
                if word_end <= limit
                    && is_asm_record_head(&bytes[pos + 2..word_end])
                    && probe_three_records(bytes, pos, limit, ref_width)
                {
                    return Some(pos);
                }
            }
        }
        pos += 1;
    }
    None
}

struct ChunkFramed {
    records: Vec<Record>,
    end_pos: usize,
    max_depth: usize,
    hit_boundary: Option<Boundary>,
    err_flag: bool,
}

fn frame_chunk_wide<const WIDE: bool>(
    bytes: &[u8],
    start: usize,
    stop_at: usize,
    limit: usize,
    extent: Extent,
    depth_cap: Option<usize>,
    remaining_entities: &AtomicUsize,
) -> ChunkFramed {
    let Some(bytes) = bytes.get(..limit) else {
        return ChunkFramed {
            records: Vec::new(),
            end_pos: start,
            max_depth: 0,
            hit_boundary: None,
            err_flag: true,
        };
    };
    let mut records = Vec::new();
    let mut pos = start;
    let mut index = 0usize;
    let mut max_depth = 0usize;
    let mut local_entity_quota = 0usize;
    let mut name_parts: Vec<&str> = Vec::with_capacity(8);
    let mut slab_buf: Vec<Token> = Vec::with_capacity(SLAB_CHUNK_TOKENS);
    let mut pending: Vec<PendingRecord> = Vec::with_capacity(256);
    let mut embedded_history_parts: Vec<&str> = Vec::new();
    let mut boundary = None;
    let mut err_flag = false;

    while pos < stop_at {
        let rec_start = pos;
        let rec_tok_start = slab_buf.len();
        let mut flags = 0_u8;
        name_parts.clear();
        embedded_history_parts.clear();
        let mut depth = 0usize;
        let mut name_done = false;
        let mut embedded_history_name = None;
        let mut payload_start = true;

        loop {
            if extent != Extent::Exact && pos == limit && depth == 0 && !name_parts.is_empty() {
                break;
            }
            let Ok((lexed, next)) = lex_fast::<WIDE>(bytes, pos) else {
                err_flag = true;
                break;
            };
            pos = next;
            match lexed {
                Lexed::Terminator if depth == 0 => break,
                Lexed::Terminator => {
                    err_flag = true;
                    break;
                }
                Lexed::SubIdent(s) if !name_done => {
                    let Ok(part) = s.text() else {
                        err_flag = true;
                        break;
                    };
                    name_parts.push(part);
                }
                Lexed::Ident(s) if !name_done => {
                    let Ok(part) = s.text() else {
                        err_flag = true;
                        break;
                    };
                    name_parts.push(part);
                    name_done = true;
                    boundary = match extent {
                        Extent::Solved => Boundary::of(&name_parts),
                        Extent::Exact | Extent::OpenEnd => (name_parts.first()
                            == Some(&"delta_state"))
                        .then_some(Boundary::History),
                    };
                    if boundary.is_some() {
                        break;
                    }
                }
                Lexed::Ident(identifier) => {
                    let Ok(identifier) = identifier.text() else {
                        err_flag = true;
                        break;
                    };
                    if payload_start && history_section_chain(&name_parts) {
                        embedded_history_parts.push(identifier);
                        embedded_history_name = Some(embedded_history_parts.join("-"));
                    }
                    payload_start = false;
                    flags |= TokenSlice::FLAG_HAS_PAYLOAD_IDENT;
                    if identifier == "nubs" || identifier == "nurbs" {
                        flags |= TokenSlice::FLAG_HAS_BSPLINE_MARKER;
                    }
                    slab_buf.push(Token::Ident(SymStr::intern(identifier)));
                }
                Lexed::SubIdent(identifier) => {
                    let Ok(identifier) = identifier.text() else {
                        err_flag = true;
                        break;
                    };
                    if payload_start && history_section_chain(&name_parts) {
                        embedded_history_parts.push(identifier);
                    } else {
                        payload_start = false;
                    }
                    flags |= TokenSlice::FLAG_HAS_PAYLOAD_IDENT;
                    slab_buf.push(Token::SubIdent(SymStr::intern(identifier)));
                }
                Lexed::Str(value) => {
                    payload_start = false;
                    name_done = true;
                    slab_buf.push(Token::Str(value.into_owned()));
                }
                Lexed::Value(Token::SubtypeOpen) => {
                    payload_start = false;
                    depth += 1;
                    if depth > max_depth {
                        max_depth = depth;
                    }
                    if depth_cap.is_some_and(|cap| depth > cap) {
                        err_flag = true;
                        break;
                    }
                    name_done = true;
                    flags |= TokenSlice::FLAG_HAS_SUBTYPE_OPEN;
                    slab_buf.push(Token::SubtypeOpen);
                }
                Lexed::Value(Token::SubtypeClose) => {
                    payload_start = false;
                    let Some(next_depth) = depth.checked_sub(1) else {
                        err_flag = true;
                        break;
                    };
                    depth = next_depth;
                    slab_buf.push(Token::SubtypeClose);
                }
                Lexed::Value(v) => {
                    payload_start = false;
                    name_done = true;
                    if matches!(v, Token::Ref(r) if r >= 0) {
                        flags |= TokenSlice::FLAG_HAS_REF;
                    }
                    slab_buf.push(v);
                }
            }
        }

        if err_flag {
            break;
        }
        if let Some(found) = boundary {
            slab_buf.truncate(rec_tok_start);
            pos = match found {
                Boundary::History => rec_start,
                Boundary::End if bytes.get(pos) == Some(&TERMINATOR_TAG) => pos + 1,
                Boundary::End => pos,
            };
            break;
        }
        if local_entity_quota == 0 {
            local_entity_quota = draw_entity_quota(remaining_entities);
            if local_entity_quota == 0 {
                err_flag = true;
                break;
            }
        }
        local_entity_quota -= 1;
        let name = embedded_history_name.unwrap_or_else(|| match name_parts.as_slice() {
            [single] => (*single).to_owned(),
            parts => parts.join("-"),
        });
        let byte_len = pos - rec_start;
        let rec_tok_len = slab_buf.len() - rec_tok_start;
        if flags & TokenSlice::FLAG_HAS_PAYLOAD_IDENT == 0 {
            flags |= TokenSlice::FLAG_FLAT_CHUNKS;
        }
        if rec_tok_len == 0 {
            flush_slab(&mut slab_buf, &mut pending, &mut records);
            records.push(Record {
                index,
                name,
                tokens: TokenSlice::empty(),
                offset: rec_start,
                len: byte_len,
            });
        } else if rec_tok_len >= SLAB_CHUNK_TOKENS {
            let oversized: Vec<Token> = slab_buf.drain(rec_tok_start..).collect();
            flush_slab(&mut slab_buf, &mut pending, &mut records);
            records.push(Record {
                index,
                name,
                tokens: TokenSlice::from_vec(oversized),
                offset: rec_start,
                len: byte_len,
            });
        } else {
            let (start_u32, len_u32) = if rec_tok_start > 0 && slab_buf.len() > SLAB_CHUNK_TOKENS {
                let overflow: Vec<Token> = slab_buf.drain(rec_tok_start..).collect();
                flush_slab(&mut slab_buf, &mut pending, &mut records);
                slab_buf.extend(overflow);
                (0_u32, u32::try_from(rec_tok_len).unwrap_or(0))
            } else {
                (
                    u32::try_from(rec_tok_start).unwrap_or(0),
                    u32::try_from(rec_tok_len).unwrap_or(0),
                )
            };
            pending.push(PendingRecord {
                index,
                name,
                start: start_u32,
                len: len_u32,
                flags,
                offset: rec_start,
                byte_len,
            });
        }
        if name_parts.capacity() > 64 {
            name_parts = Vec::with_capacity(8);
        }
        index += 1;
    }
    if local_entity_quota > 0 {
        remaining_entities.fetch_add(local_entity_quota, AtomicOrdering::Relaxed);
    }
    if !err_flag {
        flush_slab(&mut slab_buf, &mut pending, &mut records);
    }
    ChunkFramed {
        records,
        end_pos: pos,
        max_depth,
        hit_boundary: boundary,
        err_flag,
    }
}

fn frame_parallel_impl(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    range: (usize, usize),
    ref_width: RefWidth,
    declared_entities: Option<u64>,
    mode: FrameMode,
    workers: usize,
) -> Result<Framed, StreamFailure> {
    let (start, limit) = range;
    if bytes.get(..limit).is_none() || start > limit || ctx.resource_refusal().is_some() {
        return frame_impl(ctx, bytes, start, limit, ref_width, declared_entities, mode);
    }
    let mut admitted_entities = 0_u64;
    if let Some(count) = declared_entities {
        ctx.admit_entities(count, &mut admitted_entities, "admit SAT header entities")
            .map_err(StreamFailure::from_operation)?;
    }

    let nesting_headroom = usize::try_from(ctx.nesting_headroom()).ok();
    let span = limit - start;
    // Each record occupies at least one byte, so `span` strictly upper-bounds any
    // record count when `max_entities` exceeds `usize`.
    let entity_cap = usize::try_from(ctx.policy().limits.max_entities).map_or(span, |cap| cap);
    let k = workers.min(8);
    let Some(min_parallel_entities) = k.checked_mul(PARALLEL_ENTITY_BATCH) else {
        return frame_impl_admitted(
            ctx,
            bytes,
            (start, limit),
            ref_width,
            declared_entities,
            admitted_entities,
            mode,
        );
    };
    if entity_cap < min_parallel_entities {
        return frame_impl_admitted(
            ctx,
            bytes,
            (start, limit),
            ref_width,
            declared_entities,
            admitted_entities,
            mode,
        );
    }

    let mut splits = Vec::with_capacity(k + 1);
    splits.push(start);
    for i in 1..k {
        let Some(offset) = span.checked_mul(i).map(|scaled| scaled / k) else {
            return frame_impl_admitted(
                ctx,
                bytes,
                (start, limit),
                ref_width,
                declared_entities,
                admitted_entities,
                mode,
            );
        };
        let target = start + offset;
        if let Some(candidate) = find_candidate_record_start(bytes, target, limit, ref_width) {
            if candidate > start && candidate < limit {
                splits.push(candidate);
            }
        }
    }
    splits.sort_unstable();
    splits.dedup();
    if splits.len() <= 1 {
        return frame_impl_admitted(
            ctx,
            bytes,
            (start, limit),
            ref_width,
            declared_entities,
            admitted_entities,
            mode,
        );
    }
    splits.push(limit);

    let chunk_count = splits.len() - 1;
    let remaining_entities = AtomicUsize::new(entity_cap);
    let speculative_depth_cap = Some(nesting_headroom.map_or(SPECULATIVE_MAX_DEPTH, |headroom| {
        headroom.min(SPECULATIVE_MAX_DEPTH)
    }));
    let run_chunk = |chunk_idx: usize| {
        let c_start = splits[chunk_idx];
        let c_end = splits[chunk_idx + 1];
        let depth_cap = if chunk_idx > 0 {
            speculative_depth_cap
        } else {
            nesting_headroom
        };
        match ref_width {
            RefWidth::Four => frame_chunk_wide::<false>(
                bytes,
                c_start,
                c_end,
                limit,
                mode.extent,
                depth_cap,
                &remaining_entities,
            ),
            RefWidth::Eight => frame_chunk_wide::<true>(
                bytes,
                c_start,
                c_end,
                limit,
                mode.extent,
                depth_cap,
                &remaining_entities,
            ),
        }
    };
    let chunks = cadmpeg_core::parallelism::Schedule::at_once(k).map(chunk_count, run_chunk);

    if chunks[0].err_flag || chunks[0].records.len() > entity_cap {
        drop(chunks);
        return frame_impl_admitted(
            ctx,
            bytes,
            (start, limit),
            ref_width,
            declared_entities,
            admitted_entities,
            mode,
        );
    }

    let total_hint: usize = chunks.iter().map(|c| c.records.len()).sum();
    let mut chunk_iter = chunks.into_iter();
    let Some(first) = chunk_iter.next() else {
        return frame_impl_admitted(
            ctx,
            bytes,
            (start, limit),
            ref_width,
            declared_entities,
            admitted_entities,
            mode,
        );
    };
    let mut records = Vec::with_capacity(total_hint.min(entity_cap));
    let mut max_depth = first.max_depth;
    let mut final_boundary = first.hit_boundary;
    let mut cur_pos = first.end_pos;
    records.extend(first.records);

    let mut chunk_idx = 1usize;
    let mut next_chunk = chunk_iter.next();
    while final_boundary.is_none() && cur_pos < limit {
        while chunk_idx < chunk_count && splits[chunk_idx] < cur_pos {
            chunk_idx += 1;
            next_chunk = chunk_iter.next();
        }
        if chunk_idx < chunk_count && cur_pos == splits[chunk_idx] {
            let chunk = next_chunk.take();
            chunk_idx += 1;
            next_chunk = chunk_iter.next();
            if let Some(chunk) = chunk {
                if !chunk.err_flag {
                    if records
                        .len()
                        .checked_add(chunk.records.len())
                        .is_none_or(|total| total > entity_cap)
                    {
                        drop(chunk);
                        drop(next_chunk);
                        drop(chunk_iter);
                        drop(records);
                        return frame_impl_admitted(
                            ctx,
                            bytes,
                            (start, limit),
                            ref_width,
                            declared_entities,
                            admitted_entities,
                            mode,
                        );
                    }
                    let offset = records.len();
                    for mut rec in chunk.records {
                        rec.index += offset;
                        records.push(rec);
                    }
                    max_depth = max_depth.max(chunk.max_depth);
                    final_boundary = chunk.hit_boundary;
                    cur_pos = chunk.end_pos;
                    continue;
                }
            }
        }
        let stop_at = if chunk_idx < chunk_count {
            splits[chunk_idx]
        } else {
            limit
        };
        let Some(repair_remaining) = entity_cap.checked_sub(records.len()) else {
            drop(next_chunk);
            drop(chunk_iter);
            drop(records);
            return frame_impl_admitted(
                ctx,
                bytes,
                (start, limit),
                ref_width,
                declared_entities,
                admitted_entities,
                mode,
            );
        };
        let repair_budget = AtomicUsize::new(repair_remaining);
        let repair = match ref_width {
            RefWidth::Four => frame_chunk_wide::<false>(
                bytes,
                cur_pos,
                stop_at,
                limit,
                mode.extent,
                nesting_headroom,
                &repair_budget,
            ),
            RefWidth::Eight => frame_chunk_wide::<true>(
                bytes,
                cur_pos,
                stop_at,
                limit,
                mode.extent,
                nesting_headroom,
                &repair_budget,
            ),
        };
        if repair.err_flag
            || (repair.hit_boundary.is_none() && repair.end_pos <= cur_pos)
            || records
                .len()
                .checked_add(repair.records.len())
                .is_none_or(|total| total > entity_cap)
        {
            drop(repair);
            drop(next_chunk);
            drop(chunk_iter);
            drop(records);
            return frame_impl_admitted(
                ctx,
                bytes,
                (start, limit),
                ref_width,
                declared_entities,
                admitted_entities,
                mode,
            );
        }
        let offset = records.len();
        for mut rec in repair.records {
            rec.index += offset;
            records.push(rec);
        }
        max_depth = max_depth.max(repair.max_depth);
        final_boundary = repair.hit_boundary;
        cur_pos = repair.end_pos;
    }
    drop(next_chunk);
    drop(chunk_iter);

    let population = cadmpeg_core::decode::u64_from_index(records.len());
    if population > admitted_entities {
        ctx.admit_entities(
            population,
            &mut admitted_entities,
            "admit SAB native record",
        )
        .map_err(StreamFailure::from_operation)?;
    }
    let mut max_guards = Vec::with_capacity(max_depth);
    for _ in 0..max_depth {
        let guard = ctx
            .enter_nested("frame SAB subtype")
            .map_err(StreamFailure::from_operation)?;
        max_guards.push(guard);
    }
    drop(max_guards);

    Ok(Framed {
        records,
        limit: cur_pos,
        boundary: final_boundary,
    })
}

fn frame_impl(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    limit: usize,
    ref_width: RefWidth,
    declared_entities: Option<u64>,
    mode: FrameMode,
) -> Result<Framed, StreamFailure> {
    if bytes.get(..limit).is_none() {
        return Err(StreamError {
            format: StreamFormat::Binary,
            offset: start,
            reason: format!(
                "record stream declares its end at byte {limit}, but the stream holds {} bytes",
                bytes.len()
            ),
        }
        .into());
    }
    if start > limit {
        return Err(StreamError {
            format: StreamFormat::Binary,
            offset: start,
            reason: format!("record stream starts at byte {start} after its end at byte {limit}"),
        }
        .into());
    }
    let mut admitted_entities = 0_u64;
    if let Some(count) = declared_entities {
        ctx.admit_entities(count, &mut admitted_entities, "admit SAT header entities")
            .map_err(StreamFailure::from_operation)?;
    }
    frame_impl_admitted(
        ctx,
        bytes,
        (start, limit),
        ref_width,
        declared_entities,
        admitted_entities,
        mode,
    )
}

fn frame_impl_admitted(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    range: (usize, usize),
    ref_width: RefWidth,
    declared_entities: Option<u64>,
    admitted_entities: u64,
    mode: FrameMode,
) -> Result<Framed, StreamFailure> {
    let (start, limit) = range;
    match ref_width {
        RefWidth::Four => frame_impl_wide::<false>(
            ctx,
            bytes,
            start,
            limit,
            declared_entities,
            admitted_entities,
            mode,
        ),
        RefWidth::Eight => frame_impl_wide::<true>(
            ctx,
            bytes,
            start,
            limit,
            declared_entities,
            admitted_entities,
            mode,
        ),
    }
}

fn frame_impl_wide<const WIDE: bool>(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    limit: usize,
    declared_entities: Option<u64>,
    mut admitted_entities: u64,
    mode: FrameMode,
) -> Result<Framed, StreamFailure> {
    let FrameMode {
        extent,
        intern_names,
    } = mode;
    let Some(bytes) = bytes.get(..limit) else {
        return Err(StreamError {
            format: StreamFormat::Binary,
            offset: start,
            reason: format!(
                "record stream declares its end at byte {limit}, but the stream holds {} bytes",
                bytes.len()
            ),
        }
        .into());
    };
    if start > limit {
        return Err(StreamError {
            format: StreamFormat::Binary,
            offset: start,
            reason: format!("record stream starts at byte {start} after its end at byte {limit}"),
        }
        .into());
    }
    let mut records = Vec::new();
    if let Some(count) = declared_entities.and_then(|c| usize::try_from(c).ok()) {
        records.reserve(count.min((limit - start) / 2));
    }
    let mut pos = start;
    let mut index = 0usize;
    let mut names = NameTable {
        enabled: intern_names,
        entries: crate::brep::FastMap::default(),
    };

    let mut name_parts: Vec<&str> = Vec::with_capacity(8);
    let mut slab_buf: Vec<Token> = Vec::with_capacity(SLAB_CHUNK_TOKENS);
    let mut pending: Vec<PendingRecord> = Vec::with_capacity(256);
    let mut embedded_history_parts: Vec<&str> = Vec::new();
    let mut max_guards = Vec::new();
    let mut boundary = None;
    while pos < limit {
        let rec_start = pos;
        let rec_tok_start = slab_buf.len();
        let mut flags = 0_u8;
        name_parts.clear();
        embedded_history_parts.clear();
        let mut depth = 0usize;
        let mut name_done = false;
        let mut embedded_history_name = None;
        let mut payload_start = true;

        loop {
            if extent != Extent::Exact && pos == limit && depth == 0 && !name_parts.is_empty() {
                break;
            }
            let token_offset = pos;
            let (lexed, next) = lex_fast::<WIDE>(bytes, pos)?;
            pos = next;
            match lexed {
                Lexed::Terminator if depth == 0 => break,
                Lexed::Terminator => {
                    return Err(StreamError {
                        format: StreamFormat::Binary,
                        offset: token_offset,
                        reason: "record terminates inside a subtype scope".to_string(),
                    }
                    .into());
                }
                Lexed::SubIdent(s) if !name_done => {
                    let part = names.resolve(s, token_offset)?;
                    name_parts.push(part);
                }
                Lexed::Ident(s) if !name_done => {
                    let part = names.resolve(s, token_offset)?;
                    name_parts.push(part);
                    name_done = true;
                    boundary = match extent {
                        Extent::Solved => Boundary::of(&name_parts),
                        Extent::Exact | Extent::OpenEnd => (name_parts.first()
                            == Some(&"delta_state"))
                        .then_some(Boundary::History),
                    };
                    if boundary.is_some() {
                        break;
                    }
                }
                Lexed::Ident(identifier) => {
                    let identifier = names.resolve(identifier, token_offset)?;
                    if payload_start && history_section_chain(&name_parts) {
                        embedded_history_parts.push(identifier);
                        embedded_history_name = Some(embedded_history_parts.join("-"));
                    }
                    payload_start = false;
                    flags |= TokenSlice::FLAG_HAS_PAYLOAD_IDENT;
                    if identifier == "nubs" || identifier == "nurbs" {
                        flags |= TokenSlice::FLAG_HAS_BSPLINE_MARKER;
                    }
                    slab_buf.push(Token::Ident(SymStr::intern(identifier)));
                }
                Lexed::SubIdent(identifier) => {
                    let identifier = names.resolve(identifier, token_offset)?;
                    if payload_start && history_section_chain(&name_parts) {
                        embedded_history_parts.push(identifier);
                    } else {
                        payload_start = false;
                    }
                    flags |= TokenSlice::FLAG_HAS_PAYLOAD_IDENT;
                    slab_buf.push(Token::SubIdent(SymStr::intern(identifier)));
                }
                Lexed::Str(value) => {
                    payload_start = false;
                    name_done = true;
                    let owned = value.into_owned();
                    slab_buf.push(Token::Str(owned));
                }
                Lexed::Value(Token::SubtypeOpen) => {
                    payload_start = false;
                    depth += 1;
                    if depth > max_guards.len() {
                        let guard = ctx
                            .enter_nested("frame SAB subtype")
                            .map_err(StreamFailure::from_operation)?;
                        max_guards.push(guard);
                    }
                    name_done = true;
                    flags |= TokenSlice::FLAG_HAS_SUBTYPE_OPEN;
                    slab_buf.push(Token::SubtypeOpen);
                }
                Lexed::Value(Token::SubtypeClose) => {
                    payload_start = false;
                    let Some(next_depth) = depth.checked_sub(1) else {
                        return Err(StreamError {
                            format: StreamFormat::Binary,
                            offset: token_offset,
                            reason: "record closes an unopened subtype scope".to_string(),
                        }
                        .into());
                    };
                    depth = next_depth;
                    slab_buf.push(Token::SubtypeClose);
                }
                Lexed::Value(v) => {
                    payload_start = false;
                    name_done = true;
                    if matches!(v, Token::Ref(r) if r >= 0) {
                        flags |= TokenSlice::FLAG_HAS_REF;
                    }
                    slab_buf.push(v);
                }
            }
        }

        if let Some(boundary) = boundary {
            slab_buf.truncate(rec_tok_start);
            pos = match boundary {
                Boundary::History => rec_start,
                Boundary::End if bytes.get(pos) == Some(&TERMINATOR_TAG) => pos + 1,
                Boundary::End => pos,
            };
            break;
        }
        let name = embedded_history_name.unwrap_or_else(|| match name_parts.as_slice() {
            [single] => (*single).to_owned(),
            parts => parts.join("-"),
        });

        let population = cadmpeg_core::decode::u64_from_index(index + 1);
        if population > admitted_entities {
            ctx.admit_entities(
                population,
                &mut admitted_entities,
                "admit SAB native record",
            )
            .map_err(StreamFailure::from_operation)?;
        }
        let byte_len = pos - rec_start;
        let rec_tok_len = slab_buf.len() - rec_tok_start;
        if flags & TokenSlice::FLAG_HAS_PAYLOAD_IDENT == 0 {
            flags |= TokenSlice::FLAG_FLAT_CHUNKS;
        }
        if rec_tok_len == 0 {
            flush_slab(&mut slab_buf, &mut pending, &mut records);
            records.push(Record {
                index,
                name,
                tokens: TokenSlice::empty(),
                offset: rec_start,
                len: byte_len,
            });
        } else if rec_tok_len >= SLAB_CHUNK_TOKENS {
            let oversized: Vec<Token> = slab_buf.drain(rec_tok_start..).collect();
            flush_slab(&mut slab_buf, &mut pending, &mut records);
            let record_tokens = TokenSlice::from_vec(oversized);
            records.push(Record {
                index,
                name,
                tokens: record_tokens,
                offset: rec_start,
                len: byte_len,
            });
        } else {
            let (start_u32, len_u32) = if rec_tok_start > 0 && slab_buf.len() > SLAB_CHUNK_TOKENS {
                let overflow: Vec<Token> = slab_buf.drain(rec_tok_start..).collect();
                flush_slab(&mut slab_buf, &mut pending, &mut records);
                slab_buf.extend(overflow);
                (0_u32, u32::try_from(rec_tok_len).unwrap_or(0))
            } else {
                (
                    u32::try_from(rec_tok_start).unwrap_or(0),
                    u32::try_from(rec_tok_len).unwrap_or(0),
                )
            };
            pending.push(PendingRecord {
                index,
                name,
                start: start_u32,
                len: len_u32,
                flags,
                offset: rec_start,
                byte_len,
            });
        }
        if name_parts.capacity() > 64 {
            name_parts = Vec::with_capacity(8);
        }
        index += 1;
    }
    flush_slab(&mut slab_buf, &mut pending, &mut records);

    Ok(Framed {
        records,
        limit: pos,
        boundary,
    })
}

struct PendingRecord {
    index: usize,
    name: String,
    start: u32,
    len: u32,
    flags: u8,
    offset: usize,
    byte_len: usize,
}

fn flush_slab(
    slab_buf: &mut Vec<Token>,
    pending: &mut Vec<PendingRecord>,
    records: &mut Vec<Record>,
) {
    if pending.is_empty() {
        slab_buf.clear();
        return;
    }
    let slab: Arc<[Token]> = slab_buf.drain(..).collect();
    for item in pending.drain(..) {
        let tokens = TokenSlice::from_slab_parts(slab.clone(), item.start, item.len, item.flags);
        records.push(Record {
            index: item.index,
            name: item.name,
            tokens,
            offset: item.offset,
            len: item.byte_len,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{
        exact_identifier_at, frame as frame_stream, frame_history as frame_history_stream,
        payload_token, Record, Token,
    };
    use crate::kernel_header::RefWidth;
    use crate::stream_error::{StreamError, StreamFailure};
    use crate::test_support::sab::record;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};

    #[test]
    fn sab_history_boundary_follows_the_solved_records() {
        for acis in [false, true] {
            let mut bytes = if acis {
                b"ACIS BinaryFile".to_vec()
            } else {
                b"ASM BinaryFile4".to_vec()
            };
            bytes.resize(31, 0);
            cadmpeg_test_support::bytes::put_u32(&mut bytes, 27, 1);
            bytes.extend_from_slice(&[7, 0, 7, 0, 7, 0]);
            for value in [1.0_f64, 0.0, 0.0] {
                bytes.push(6);
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes.extend_from_slice(b"\x0d\x01x\x0b\x11\x0d\x0bdelta_state");
            let header = crate::kernel_header::BinaryHeader::parse(&bytes).expect("binary header");
            let boundary = bytes.len() - 13;
            assert_eq!(header.solved_record_limit(&bytes), Some(boundary));
        }
    }

    #[test]
    fn sab_framing_refuses_record_entities_and_scope_depth() {
        type LimitCase = (ResourceDimension, fn(&mut DecodePolicy));
        let bytes = b"\x0d\x01x\x0f\x07\x01s\x10\x11";
        let cases: [LimitCase; 2] = [
            (ResourceDimension::Entities, |policy| {
                policy.limits.max_entities = 0;
            }),
            (ResourceDimension::RecursionDepth, |policy| {
                policy.limits.max_recursion_depth = 0;
            }),
        ];
        for (expected, set_limit) in cases {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::service();
            set_limit(&mut policy);
            let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy)
                .expect("source fits input limit");
            let error = frame_stream(&ctx, bytes, 0, bytes.len(), RefWidth::Eight, None)
                .expect_err("resource limit must refuse");
            let StreamFailure::Resource(limit) = error else {
                panic!("expected resource refusal, got {error:?}");
            };
            assert_eq!(limit.dimension, expected);
        }
        assert_eq!(
            frame(bytes, 0, bytes.len(), RefWidth::Eight).unwrap().len(),
            1
        );
    }

    /// The solved records of a bare ACIS record stream of `save_format`.
    fn solved(save_format: u32, bytes: &[u8]) -> Result<super::SolvedPartition, StreamFailure> {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())
            .expect("test stream fits the service input limit");
        let header = crate::kernel_header::BinaryHeader {
            family: crate::kernel_header::KernelFamily::Acis,
            width: RefWidth::Four,
            metadata: crate::kernel_header::KernelHeader {
                save_format_version: Some(save_format),
                entity_count: None,
                flags: None,
                product_family: None,
                product_version: None,
                save_date: None,
                scale: None,
                linear: None,
                angular: None,
            },
        };
        super::frame_solved(&ctx, bytes, 0, &header)
    }

    #[test]
    fn identifier_table_applies_only_to_the_extended_save_formats() {
        let mut bytes = vec![0x0d, 9];
        bytes.extend_from_slice(b"body%\x01\x00\x00\x00");
        bytes.push(0x11);
        bytes.extend_from_slice(&[0x0d, 5, b'%', 1, 0, 0, 0, 0x11]);
        let framed_for = |save_format| {
            solved(save_format, &bytes)
                .expect("test stream frames")
                .records
        };
        let extended = framed_for(3300);
        assert_eq!(
            extended
                .iter()
                .map(|record| record.name.as_str())
                .collect::<Vec<_>>(),
            ["body", "body"]
        );
        let older = framed_for(21800);
        assert_eq!(older[0].name, "body%\x01\x00\x00\x00");
        assert_eq!(older[1].name, "%\x01\x00\x00\x00");
    }

    fn framed(
        bytes: &[u8],
        start: usize,
        limit: usize,
        width: RefWidth,
        history: bool,
    ) -> Result<Vec<Record>, StreamError> {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())
            .expect("test stream fits the service input limit");
        let outcome = if history {
            frame_history_stream(&ctx, bytes, start, limit, width, None)
        } else {
            frame_stream(&ctx, bytes, start, limit, width, None)
        };
        crate::test_support::stream_outcome(outcome)
    }

    fn frame(
        bytes: &[u8],
        start: usize,
        limit: usize,
        width: RefWidth,
    ) -> Result<Vec<Record>, StreamError> {
        framed(bytes, start, limit, width, false)
    }

    fn frame_history(
        bytes: &[u8],
        start: usize,
        limit: usize,
        width: RefWidth,
    ) -> Result<Vec<Record>, StreamError> {
        framed(bytes, start, limit, width, true)
    }

    #[test]
    fn subtype_lookup_rejects_a_record_terminator_before_its_close() {
        for width in [RefWidth::Four, RefWidth::Eight] {
            let mut bytes = b"\x0d\x01x\x0f\x0d\x01y\x0a\x10\x11".to_vec();
            let records = frame(&bytes, 0, bytes.len(), width).unwrap();
            assert_eq!(
                super::payload_subtype_range(&bytes, &records[0], 0, width, "y"),
                Some(7..8)
            );
            bytes[7] = 0x11;
            assert!(frame(&bytes, 0, bytes.len(), width).is_err());
            assert!(super::payload_subtype_range(&bytes, &records[0], 0, width, "y").is_none());
        }
    }

    #[test]
    fn framing_cannot_complete_a_token_from_bytes_after_its_limit() {
        for width in [RefWidth::Four, RefWidth::Eight] {
            let mut bytes = vec![0x0d, 1, b'x', 0x06];
            bytes.extend_from_slice(&1.5f64.to_le_bytes());
            bytes.push(0x11);
            let records = frame(&bytes, 0, bytes.len(), width).expect("complete record");
            assert_eq!(records.len(), 1);
            assert_eq!(records[0].len, bytes.len());
            for limit in 1..bytes.len() {
                assert!(frame(&bytes, 0, limit, width).is_err(), "limit {limit}");
            }
            for limit in [1, 2, 4, 5, 6, 7, 8, 9, 10, 11] {
                assert!(
                    frame_history(&bytes, 0, limit, width).is_err(),
                    "history limit {limit}"
                );
            }
        }
    }

    #[test]
    fn payload_lookup_cannot_complete_a_token_outside_its_record() {
        for width in [RefWidth::Four, RefWidth::Eight] {
            let mut bytes = vec![0x0d, 1, b'x', 0x06];
            bytes.extend_from_slice(&1.5f64.to_le_bytes());
            bytes.push(0x11);
            let mut record = frame(&bytes, 0, bytes.len(), width).unwrap().remove(0);
            record.len = 11;
            assert!(payload_token(&bytes, &record, width, 0).is_none());
            assert!(
                crate::test_support::sab::payload_token_offsets(&bytes, &record, width, 0x06)
                    .is_err()
            );
        }
    }

    #[test]
    fn record_readers_reject_inverted_and_overflowing_extents() {
        let bytes = b"\x0d\x01x\x11";
        assert!(frame(bytes, bytes.len() + 1, bytes.len(), RefWidth::Eight).is_err());
        let mut record = frame(bytes, 0, bytes.len(), RefWidth::Eight)
            .unwrap()
            .remove(0);
        record.offset = usize::MAX;
        record.len = 1;
        assert!(payload_token(bytes, &record, RefWidth::Eight, 0).is_none());
        assert!(crate::test_support::sab::payload_token_offsets(
            bytes,
            &record,
            RefWidth::Eight,
            0x06
        )
        .is_err());
        assert!(super::payload_subtype_range(bytes, &record, 0, RefWidth::Eight, "x").is_none());
    }

    #[test]
    fn exact_identifier_requires_the_tag_length_and_complete_payload() {
        let bytes = b"prefix\x0d\x0bdelta_state suffix";
        let at = "prefix".len();
        assert!(exact_identifier_at(bytes, at, "delta_state"));
        assert!(!exact_identifier_at(bytes, at, "delta"));
        assert!(!exact_identifier_at(&bytes[..at + 7], at, "delta_state"));
        assert!(!exact_identifier_at(
            b"prefix\x07\x0bdelta_state",
            at,
            "delta_state"
        ));
    }

    #[test]
    fn history_framer_accepts_only_the_final_record_at_eof() {
        let bytes = [0x0d, 4, b'e', b'd', b'g', b'e'];
        assert!(frame(&bytes, 0, bytes.len(), RefWidth::Eight).is_err());
        let records =
            frame_history(&bytes, 0, bytes.len(), RefWidth::Eight).expect("history EOF record");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].name, "edge");
        assert_eq!(records[0].len, bytes.len());
    }

    /// A `kernel` history section marker followed by the record `name` with
    /// `references`, and the offset of that record.
    fn marked_history_record(kernel: &str, name: &str, references: &[i64]) -> (Vec<u8>, usize) {
        let mut bytes = Vec::new();
        for part in ["End", "of", kernel, "History"] {
            push_name(&mut bytes, 0x0e, part);
        }
        push_name(&mut bytes, 0x0d, "Section");
        let offset = bytes.len();
        push_name(&mut bytes, 0x0d, name);
        for reference in references {
            push_ints(&mut bytes, RefWidth::Eight, &[(0x0c, *reference)]);
        }
        bytes.push(0x11);
        (bytes, offset)
    }

    #[test]
    fn history_marker_dispatches_its_embedded_edge_record() {
        let (bytes, _) = marked_history_record("ASM", "edge", &[4, -1, 5, 6, 7, 8]);

        let records = frame_history(&bytes, 0, bytes.len(), RefWidth::Eight).expect("wrapped edge");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].name, "edge");
        assert_eq!(records[0].head(), "edge");
        assert_eq!(records[0].ref_at(0), Some(4));
        assert_eq!(records[0].ref_at(5), Some(8));

        let embedded_offset = bytes
            .windows(6)
            .position(|window| window == [0x0d, 4, b'e', b'd', b'g', b'e'])
            .unwrap();
        let mut non_wrapper = bytes;
        non_wrapper.splice(embedded_offset..embedded_offset, [0x02, 0]);
        let records = frame_history(&non_wrapper, 0, non_wrapper.len(), RefWidth::Eight)
            .expect("marker with a later payload identifier");
        assert_eq!(records[0].name, "End-of-ASM-History-Section");
    }

    #[test]
    fn acis_history_marker_dispatches_its_embedded_edge_record() {
        let (mut bytes, edge_offset) = marked_history_record("ACIS", "edge", &[4, -1, 5, 6, 7, 8]);

        let records = frame_history(&bytes, 0, bytes.len(), RefWidth::Eight).expect("wrapped edge");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].name, "edge");
        assert_eq!(records[0].ref_at(0), Some(4));
        assert_eq!(records[0].ref_at(5), Some(8));

        bytes.splice(edge_offset..edge_offset, [0x02, 0]);
        let records = frame_history(&bytes, 0, bytes.len(), RefWidth::Eight).unwrap();
        assert_eq!(records[0].name, "End-of-ACIS-History-Section");
    }

    #[test]
    fn history_marker_dispatches_its_embedded_body_record() {
        let (mut bytes, body_offset) = marked_history_record("ASM", "body", &[1263, -1, 3, -1, 4]);
        let records = frame_history(&bytes, 0, bytes.len(), RefWidth::Eight).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].name, "body");
        assert_eq!(records[0].head(), "body");
        assert_eq!(records[0].ref_at(0), Some(1263));
        assert_eq!(records[0].ref_at(2), Some(3));
        bytes.splice(body_offset..body_offset, [0x02, 0]);
        let records = frame_history(&bytes, 0, bytes.len(), RefWidth::Eight).unwrap();
        assert_eq!(records[0].name, "End-of-ASM-History-Section");
    }

    #[test]
    fn history_marker_dispatches_its_embedded_face_record() {
        let (mut bytes, face_offset) =
            marked_history_record("ASM", "face", &[4, -1, 5, 6, 7, -1, 8]);
        let records = frame_history(&bytes, 0, bytes.len(), RefWidth::Eight).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].name, "face");
        assert_eq!(records[0].head(), "face");
        assert_eq!(records[0].ref_at(0), Some(4));
        assert_eq!(records[0].ref_at(6), Some(8));
        assert_eq!(records[0].offset, 0);
        assert_eq!(records[0].len, bytes.len());
        bytes.splice(face_offset..face_offset, [0x02, 0]);
        let records = frame_history(&bytes, 0, bytes.len(), RefWidth::Eight).unwrap();
        assert_eq!(records[0].name, "End-of-ASM-History-Section");
    }

    #[test]
    fn history_marker_dispatches_embedded_name_chains() {
        use super::Token;

        for parts in [
            vec!["plane", "surface"],
            vec!["intcurve"],
            vec!["custom", "carrier"],
        ] {
            let mut bytes = Vec::new();
            for part in ["End", "of", "ASM", "History"] {
                bytes.extend_from_slice(&[0x0e, u8::try_from(part.len()).unwrap()]);
                bytes.extend_from_slice(part.as_bytes());
            }
            bytes.extend_from_slice(&[0x0d, 7]);
            bytes.extend_from_slice(b"Section");
            let embedded_offset = bytes.len();
            let mut expected_tokens = Vec::new();
            for (index, part) in parts.iter().enumerate() {
                let terminal = index + 1 == parts.len();
                bytes.extend_from_slice(&[
                    if terminal { 0x0d } else { 0x0e },
                    u8::try_from(part.len()).unwrap(),
                ]);
                bytes.extend_from_slice(part.as_bytes());
                expected_tokens.push(if terminal {
                    Token::Ident((*part).into())
                } else {
                    Token::SubIdent((*part).into())
                });
            }
            bytes.push(0x0c);
            bytes.extend_from_slice(&7_i64.to_le_bytes());
            bytes.push(0x11);
            expected_tokens.push(Token::Ref(7));
            for records in [
                frame(&bytes, 0, bytes.len(), RefWidth::Eight).unwrap(),
                frame_history(&bytes, 0, bytes.len(), RefWidth::Eight).unwrap(),
            ] {
                assert_eq!(records.len(), 1);
                assert_eq!(records[0].name, parts.join("-"));
                assert_eq!(records[0].tokens.as_ref(), expected_tokens);
                assert_eq!(records[0].ref_at(0), Some(7));
                assert_eq!(records[0].offset, 0);
                assert_eq!(records[0].len, bytes.len());
            }
            bytes.splice(embedded_offset..embedded_offset, [0x02, 0]);
            let records = frame_history(&bytes, 0, bytes.len(), RefWidth::Eight).unwrap();
            assert_eq!(records[0].name, "End-of-ASM-History-Section");
        }
    }

    #[test]
    fn payload_identifiers_are_retained_and_skipped_by_chunk_indexing() {
        // spline record shape: one value, a named subtype scope wrapping one
        // double, then one trailing value.
        let mut bytes = vec![0x0d, 6];
        bytes.extend_from_slice(b"spline");
        bytes.push(0x0a); // chunk 0
        bytes.push(0x0f); // chunk 1: subtype open
        bytes.extend_from_slice(&[0x0e, 4]);
        bytes.extend_from_slice(b"full"); // payload sub-identifier
        bytes.extend_from_slice(&[0x0d, 4]);
        bytes.extend_from_slice(b"nubs"); // payload identifier
        bytes.push(0x06); // chunk 2
        bytes.extend_from_slice(&1.5f64.to_le_bytes());
        bytes.push(0x10); // chunk 3: subtype close
        bytes.push(0x0b); // chunk 4
        bytes.push(0x11);

        let records = frame(&bytes, 0, bytes.len(), RefWidth::Eight).expect("named subtype");
        assert_eq!(records.len(), 1);
        let record = &records[0];
        // The token stream is faithful: the subtype's name chain is present.
        assert_eq!(
            &*record.tokens,
            [
                super::Token::True,
                super::Token::SubtypeOpen,
                super::Token::SubIdent("full".into()),
                super::Token::Ident("nubs".into()),
                super::Token::Double(1.5),
                super::Token::SubtypeClose,
                super::Token::False,
            ]
        );
        // Chunk indexing is defined over value tokens and skips the names.
        assert_eq!(record.chunk(0), Some(&super::Token::True));
        assert_eq!(record.chunk(1), Some(&super::Token::SubtypeOpen));
        assert_eq!(record.chunk(2), Some(&super::Token::Double(1.5)));
        assert_eq!(record.chunk(3), Some(&super::Token::SubtypeClose));
        assert_eq!(record.chunk(4), Some(&super::Token::False));
        assert_eq!(record.chunk_len(), 5);
    }

    #[test]
    fn subtype_delimiters_fail_at_the_unbalanced_token() {
        for (tail, bad_token_index) in [([0x10, 0x11], 0), ([0x0f, 0x11], 1)] {
            let mut bytes = vec![0x0d, 4, b'e', b'd', b'g', b'e'];
            let tail_offset = bytes.len();
            bytes.extend_from_slice(&tail);

            let error = frame(&bytes, 0, bytes.len(), RefWidth::Eight)
                .expect_err("unbalanced subtype scope");
            assert_eq!(error.offset, tail_offset + bad_token_index);
        }
    }

    fn untagged_naming_block() -> Vec<u8> {
        let mut block = vec![0; crate::layout::acis_untagged_naming_block::LEN];
        block[crate::layout::acis_untagged_naming_block::CLASS_ID..]
            .copy_from_slice(&super::UNTAGGED_NAMING_CLASS_ID);
        block
    }

    fn naming_attribute_with_block(block: &[u8]) -> (Vec<u8>, usize) {
        let mut bytes = vec![0x0e, 18];
        bytes.extend_from_slice(b"NMx_Matched_Entity");
        bytes.extend_from_slice(&[0x0e, 14]);
        bytes.extend_from_slice(b"NamingMatching");
        bytes.extend_from_slice(&[0x0d, 6]);
        bytes.extend_from_slice(b"attrib");
        for value in [3i32, -1] {
            bytes.push(0x04);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let block_offset = bytes.len();
        bytes.extend_from_slice(block);
        for value in [7i32, 1] {
            bytes.push(0x04);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0x11);
        bytes.extend_from_slice(&[0x0d, 4]);
        bytes.extend_from_slice(b"face");
        bytes.push(0x11);
        (bytes, block_offset)
    }

    #[test]
    fn untagged_naming_block_is_skipped_between_payload_tokens() {
        let (bytes, block_offset) = naming_attribute_with_block(&untagged_naming_block());
        let records = frame(&bytes, 0, bytes.len(), RefWidth::Four).expect("block frames");
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].name, "NMx_Matched_Entity-NamingMatching-attrib");
        assert_eq!(
            &records[0].tokens[..],
            [
                Token::Long(3),
                Token::Long(-1),
                Token::Long(7),
                Token::Long(1)
            ]
        );
        assert_eq!(records[0].len, records[1].offset);
        assert_eq!(records[1].name, "face");
        let (offset, token) =
            payload_token(&bytes, &records[0], RefWidth::Four, 3).expect("token after block");
        assert_eq!(token, Token::Long(1));
        assert_eq!(
            offset,
            block_offset + crate::layout::acis_untagged_naming_block::LEN + 5
        );
    }

    #[test]
    fn incomplete_untagged_naming_block_is_malformed_at_its_first_byte() {
        let mut altered = untagged_naming_block();
        altered[crate::layout::acis_untagged_naming_block::LEN - 1] ^= 1;
        let (bytes, block_offset) = naming_attribute_with_block(&altered);
        let error = frame(&bytes, 0, bytes.len(), RefWidth::Four).expect_err("altered block");
        assert_eq!(error.offset, block_offset);

        let mut nonzero = untagged_naming_block();
        nonzero[crate::layout::acis_untagged_naming_block::ZERO + 1] = 1;
        let (bytes, block_offset) = naming_attribute_with_block(&nonzero);
        let error = frame(&bytes, 0, bytes.len(), RefWidth::Four).expect_err("nonzero prefix");
        assert_eq!(error.offset, block_offset);
    }

    #[test]
    fn wide_string_length_prefix_uses_the_stream_ref_width() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let text = "subtransform program text";
            let mut bytes = vec![0x0d, 4];
            bytes.extend_from_slice(b"tspl");
            bytes.push(0x09);
            bytes.extend_from_slice(
                &(cadmpeg_core::decode::u64_from_index(text.len())).to_le_bytes()
                    [..ref_width.bytes()],
            );
            bytes.extend_from_slice(text.as_bytes());
            bytes.push(0x04);
            bytes.extend_from_slice(&7i64.to_le_bytes()[..ref_width.bytes()]);
            bytes.push(0x11);

            let records =
                frame(&bytes, 0, bytes.len(), ref_width).expect("0x09 string at ref width");
            assert_eq!(records.len(), 1);
            assert_eq!(
                records[0].chunk(0),
                Some(&super::Token::Str(text.to_string()))
            );
            assert_eq!(records[0].chunk(1), Some(&super::Token::Long(7)));
        }
    }

    #[test]
    fn binary_identifiers_reject_invalid_utf8_at_the_source_byte() {
        let cases = vec![
            vec![0x0d, 1, 0xff, 0x11],
            vec![0x0e, 1, 0xff, 0x0d, 4, b'e', b'd', b'g', b'e', 0x11],
        ];
        for bytes in cases {
            let invalid_offset = bytes
                .iter()
                .position(|byte| *byte == 0xff)
                .expect("invalid byte offset");
            let error = frame(&bytes, 0, bytes.len(), RefWidth::Eight)
                .expect_err("invalid UTF-8 must fail");
            assert_eq!(error.offset, invalid_offset);
        }
    }

    #[test]
    fn binary_payload_strings_fall_back_to_windows_1252() {
        // "Grün" as German Inventor writes an appearance name: 0xFC is ü in Windows-1252
        for tag in [0x07, 0x08, 0x09, 0x12] {
            let mut bytes = vec![0x0d, 4, b'e', b'd', b'g', b'e', tag];
            match tag {
                0x07 => bytes.push(4),
                0x08 => bytes.extend_from_slice(&4_u16.to_le_bytes()),
                0x09 | 0x12 => bytes.extend_from_slice(&4_i64.to_le_bytes()),
                _ => panic!("string tag is exhaustive"),
            }
            bytes.extend_from_slice(&[b'G', b'r', 0xfc, b'n', 0x11]);
            let records =
                frame(&bytes, 0, bytes.len(), RefWidth::Eight).expect("Windows-1252 string");
            assert_eq!(records[0].chunk(0), Some(&super::Token::Str("Grün".into())));
        }
    }

    #[test]
    fn binary_string_lengths_count_utf8_bytes() {
        for tag in [0x07, 0x08, 0x09, 0x12] {
            let mut bytes = vec![0x0d, 4, b'e', b'd', b'g', b'e', tag];
            match tag {
                0x07 => bytes.push(2),
                0x08 => bytes.extend_from_slice(&2_u16.to_le_bytes()),
                0x09 | 0x12 => bytes.extend_from_slice(&2_i64.to_le_bytes()),
                _ => panic!("string tag is exhaustive"),
            }
            bytes.extend_from_slice("é".as_bytes());
            bytes.push(0x11);

            let records =
                frame(&bytes, 0, bytes.len(), RefWidth::Eight).expect("multibyte UTF-8 string");
            assert_eq!(records[0].chunk(0), Some(&super::Token::Str("é".into())));
        }
    }

    /// Appends each integer field as its tag and its value in the record width.
    fn push_ints(bytes: &mut Vec<u8>, ref_width: RefWidth, fields: &[(u8, i64)]) {
        for &(tag, value) in fields {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
    }

    fn push_doubles(bytes: &mut Vec<u8>, values: &[f64]) {
        for value in values {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }

    /// Appends each position or vector as its tag and three values.
    fn push_triples(bytes: &mut Vec<u8>, fields: &[(u8, [f64; 3])]) {
        for &(tag, values) in fields {
            bytes.push(tag);
            for value in values {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
    }

    /// Appends one name part with its tag and length.
    fn push_name(bytes: &mut Vec<u8>, tag: u8, name: &str) {
        bytes.extend_from_slice(&[tag, u8::try_from(name.len()).expect("short name")]);
        bytes.extend_from_slice(name.as_bytes());
    }

    /// The names and the attribute, ID, and owner fields of a `kind-base` record.
    fn geometry_head(kind: &str, base: &str, ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_name(&mut bytes, 0x0e, kind);
        push_name(&mut bytes, 0x0d, base);
        push_ints(&mut bytes, ref_width, &[(0x0c, -1), (0x04, -1), (0x0c, -1)]);
        bytes
    }

    /// The name and the integer fields of a record with a one-part name.
    fn record_head(name: &str, ref_width: RefWidth, fields: &[(u8, i64)]) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_name(&mut bytes, 0x0d, name);
        push_ints(&mut bytes, ref_width, fields);
        bytes
    }

    fn generated_pcurve_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = record_head(
            "pcurve",
            ref_width,
            &[(0x0c, -1), (0x04, -1), (0x0c, -1), (0x04, 0)],
        );
        bytes.extend_from_slice(&[0x0b, 0x0f]);
        push_name(&mut bytes, 0x0d, "exp_par_cur");
        bytes.extend_from_slice(&[0x02, 0x7f, 0x10, 0x11]);
        bytes
    }

    fn generated_ref_pcurve_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = record_head(
            "pcurve",
            ref_width,
            &[(0x0c, -1), (0x04, -1), (0x0c, -1), (0x04, 2), (0x0c, 20)],
        );
        push_doubles(&mut bytes, &[-2.0, 4.0]);
        bytes.push(0x11);
        bytes
    }

    fn generated_cone_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = geometry_head("cone", "surface", ref_width);
        push_triples(
            &mut bytes,
            &[
                (0x13, [1.0, 2.0, 3.0]),
                (0x14, [0.0, 0.0, 1.0]),
                (0x14, [4.0, 0.0, 0.0]),
            ],
        );
        push_doubles(&mut bytes, &[0.5]);
        bytes.extend_from_slice(&[0x0b, 0x0b]);
        push_doubles(&mut bytes, &[-0.25, 0.75, 4.0]);
        bytes.extend_from_slice(&[0x0b; 5]);
        bytes.push(0x11);
        bytes
    }

    fn generated_sphere_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = geometry_head("sphere", "surface", ref_width);
        push_triples(&mut bytes, &[(0x13, [1.0, 2.0, 3.0])]);
        push_doubles(&mut bytes, &[-2.5]);
        push_triples(
            &mut bytes,
            &[(0x14, [1.0, 0.0, 0.0]), (0x14, [0.0, 0.0, 1.0])],
        );
        bytes.extend_from_slice(&[0x0b; 5]);
        bytes.push(0x11);
        bytes
    }

    fn generated_torus_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = geometry_head("torus", "surface", ref_width);
        push_triples(
            &mut bytes,
            &[(0x13, [1.0, 2.0, 3.0]), (0x14, [0.0, 0.0, 1.0])],
        );
        push_doubles(&mut bytes, &[4.0, -5.0]);
        push_triples(&mut bytes, &[(0x14, [1.0, 0.0, 0.0])]);
        bytes.extend_from_slice(&[0x0b; 5]);
        bytes.push(0x11);
        bytes
    }

    fn generated_plane_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = geometry_head("plane", "surface", ref_width);
        push_triples(
            &mut bytes,
            &[
                (0x13, [1.0, 2.0, 3.0]),
                (0x14, [0.0, 0.0, 1.0]),
                (0x14, [1.0, 0.0, 0.0]),
            ],
        );
        bytes.extend_from_slice(&[0x0b, 0x11]);
        bytes
    }

    fn generated_ellipse_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = geometry_head("ellipse", "curve", ref_width);
        push_triples(
            &mut bytes,
            &[
                (0x13, [1.0, 2.0, 3.0]),
                (0x14, [0.0, 0.0, 1.0]),
                (0x14, [4.0, 0.0, 0.0]),
            ],
        );
        push_doubles(&mut bytes, &[-0.5]);
        bytes.push(0x11);
        bytes
    }

    fn generated_straight_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = geometry_head("straight", "curve", ref_width);
        push_triples(
            &mut bytes,
            &[(0x13, [1.0, 2.0, 3.0]), (0x14, [4.0, 5.0, 6.0])],
        );
        bytes.push(0x11);
        bytes
    }

    fn generated_degenerate_curve_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = geometry_head("degenerate_curve", "curve", ref_width);
        push_triples(&mut bytes, &[(0x13, [1.0, 2.0, 3.0])]);
        bytes.extend_from_slice(&[0x0b, 0x0b, 0x11]);
        bytes
    }

    fn generated_point_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = record_head("point", ref_width, &[(0x0c, -1), (0x04, -1), (0x0c, -1)]);
        push_triples(&mut bytes, &[(0x13, [1.0, 2.0, 3.0])]);
        bytes.push(0x11);
        bytes
    }

    fn generated_edge_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = record_head(
            "edge",
            ref_width,
            &[(0x0c, -1), (0x04, -1), (0x0c, -1), (0x0c, 10)],
        );
        push_doubles(&mut bytes, &[-2.0]);
        push_ints(&mut bytes, ref_width, &[(0x0c, 11)]);
        push_doubles(&mut bytes, &[3.0]);
        push_ints(&mut bytes, ref_width, &[(0x0c, -1), (0x0c, 12)]);
        bytes.push(0x0b);
        push_name(&mut bytes, 0x07, "unknown");
        bytes.push(0x11);
        bytes
    }

    fn generated_tedge_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = generated_edge_record(ref_width);
        bytes.splice(1..6, [5, b't', b'e', b'd', b'g', b'e']);
        bytes.pop();
        push_doubles(&mut bytes, &[0.0035]);
        push_ints(&mut bytes, ref_width, &[(0x04, 22800), (0x04, 0)]);
        bytes.push(0x11);
        bytes
    }

    fn generated_tcoedge_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = record_head(
            "tcoedge",
            ref_width,
            &[
                (0x0c, -1),
                (0x04, -1),
                (0x0c, -1),
                (0x0c, 1),
                (0x0c, 2),
                (0x0c, 3),
                (0x0c, 4),
            ],
        );
        bytes.push(0x0b);
        push_ints(&mut bytes, ref_width, &[(0x0c, 5), (0x04, 0), (0x0c, 6)]);
        push_doubles(&mut bytes, &[-2.0, 3.0]);
        push_ints(&mut bytes, ref_width, &[(0x0c, -1), (0x04, 0), (0x04, 0)]);
        bytes.push(0x11);
        bytes
    }

    fn generated_face_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = record_head(
            "face",
            ref_width,
            &[
                (0x0c, -1),
                (0x04, -1),
                (0x0c, -1),
                (0x0c, -1),
                (0x0c, 1),
                (0x0c, 2),
                (0x04, 0),
                (0x0c, 3),
            ],
        );
        bytes.extend_from_slice(&[0x0b, 0x0a, 0x0b, 0x11]);
        bytes
    }

    fn generated_tvertex_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = record_head(
            "tvertex",
            ref_width,
            &[
                (0x0c, -1),
                (0x04, -1),
                (0x0c, -1),
                (0x0c, 10),
                (0x04, 1),
                (0x0c, 11),
            ],
        );
        // The fixture writes two `-1` sentinels, the evaluated tolerance, and
        // integer 0.
        push_doubles(&mut bytes, &[-1.0, -1.0, 0.001]);
        push_ints(&mut bytes, ref_width, &[(0x04, 0)]);
        bytes.push(0x11);
        bytes
    }

    fn generated_body_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = record_head(
            "body",
            ref_width,
            &[
                (0x0c, -1),
                (0x04, 42),
                (0x0c, -1),
                (0x0c, 1),
                (0x0c, -1),
                (0x0c, -1),
            ],
        );
        bytes.push(0x11);
        bytes
    }

    fn generated_transform_record() -> Vec<u8> {
        let mut bytes = Vec::new();
        push_name(&mut bytes, 0x0d, "transform");
        push_triples(
            &mut bytes,
            &[
                (0x14, [1.0, 0.0, 0.0]),
                (0x14, [0.0, 1.0, 0.0]),
                (0x14, [0.0, 0.0, 1.0]),
                (0x14, [2.0, 3.0, 4.0]),
            ],
        );
        push_doubles(&mut bytes, &[1.0]);
        bytes.extend_from_slice(&[0x0b, 0x0a, 0x0b, 0x11]);
        bytes
    }

    fn generated_wire_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = record_head(
            "wire",
            ref_width,
            &[
                (0x0c, -1),
                (0x04, -1),
                (0x0c, -1),
                (0x0c, -1),
                (0x0c, 1),
                (0x0c, 2),
                (0x0c, -1),
            ],
        );
        bytes.extend_from_slice(&[0x0b, 0x11]);
        bytes
    }

    fn generated_rgb_attribute_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_name(&mut bytes, 0x0e, "rgb_color");
        push_name(&mut bytes, 0x0e, "st");
        push_name(&mut bytes, 0x0d, "attrib");
        push_ints(&mut bytes, ref_width, &[(0x0c, -1)]);
        push_doubles(&mut bytes, &[0.1, 0.2, 0.3]);
        bytes.push(0x11);
        bytes
    }

    fn generated_timestamp_attribute_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_name(&mut bytes, 0x0e, "ATTRIB_CUSTOM");
        push_name(&mut bytes, 0x0d, "attrib");
        push_ints(&mut bytes, ref_width, &[(0x0c, -1)]);
        push_name(&mut bytes, 0x07, "Timestamp_attrib_def");
        push_ints(&mut bytes, ref_width, &[(0x04, 1)]);
        push_doubles(&mut bytes, &[1_579_392_000_000_007.0]);
        bytes.push(0x11);
        bytes
    }

    #[test]
    fn generated_payload_offsets_use_declared_integer_width() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let bytes = generated_pcurve_record(ref_width);
            let records = frame(&bytes, 0, bytes.len(), ref_width).expect("generated record");
            let record = records.first().expect("generated pcurve");
            assert_eq!(
                bytes[payload_token(&bytes, record, ref_width, 4)
                    .expect("required invariant")
                    .0],
                0x0b
            );
            assert_eq!(
                bytes[payload_token(&bytes, record, ref_width, 5)
                    .expect("required invariant")
                    .0],
                0x0f
            );
            assert!(payload_token(&bytes, record, ref_width, 8).is_none());
        }
    }

    #[test]
    fn generated_ref_pcurve_range_has_fixed_payload_fields_at_both_widths() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let bytes = generated_ref_pcurve_record(ref_width);
            let records = frame(&bytes, 0, bytes.len(), ref_width).expect("generated ref pcurve");
            let record = &records[0];
            for (index, expected) in [(5usize, -2.0f64), (6, 4.0)] {
                let (offset, _) =
                    payload_token(&bytes, record, ref_width, index).expect("range field offset");
                assert_eq!(bytes[offset], 0x06);
                assert_eq!(
                    f64::from_le_bytes(
                        bytes[offset + 1..offset + 9]
                            .try_into()
                            .expect("required invariant")
                    ),
                    expected
                );
            }
        }
    }

    /// Asserts the payload field tags of the record that `generate` writes, at both widths.
    fn assert_payload_tags(generate: fn(RefWidth) -> Vec<u8>, name: &str, fields: &[(usize, u8)]) {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let bytes = generate(ref_width);
            let records = frame(&bytes, 0, bytes.len(), ref_width)
                .unwrap_or_else(|error| panic!("generated {name}: {error:?}"));
            for &(index, tag) in fields {
                let (offset, _) = payload_token(&bytes, &records[0], ref_width, index)
                    .unwrap_or_else(|| panic!("{name} field {index} offset"));
                assert_eq!(bytes[offset], tag, "{name} field {index}");
            }
        }
    }

    #[test]
    fn generated_cone_geometry_has_fixed_payload_fields_at_both_widths() {
        assert_payload_tags(
            generated_cone_record,
            "cone",
            &[
                (3, 0x13),
                (4, 0x14),
                (5, 0x14),
                (6, 0x06),
                (9, 0x06),
                (10, 0x06),
                (11, 0x06),
            ],
        );
    }

    #[test]
    fn generated_sphere_geometry_has_fixed_payload_fields_at_both_widths() {
        assert_payload_tags(
            generated_sphere_record,
            "sphere",
            &[(3, 0x13), (4, 0x06), (5, 0x14), (6, 0x14)],
        );
    }

    #[test]
    fn generated_torus_geometry_has_fixed_payload_fields_at_both_widths() {
        assert_payload_tags(
            generated_torus_record,
            "torus",
            &[(3, 0x13), (4, 0x14), (5, 0x06), (6, 0x06), (7, 0x14)],
        );
    }

    #[test]
    fn generated_plane_geometry_has_fixed_payload_fields_at_both_widths() {
        assert_payload_tags(
            generated_plane_record,
            "plane",
            &[(3, 0x13), (4, 0x14), (5, 0x14)],
        );
    }

    #[test]
    fn generated_ellipse_geometry_has_fixed_payload_fields_at_both_widths() {
        assert_payload_tags(
            generated_ellipse_record,
            "ellipse",
            &[(3, 0x13), (4, 0x14), (5, 0x14), (6, 0x06)],
        );
    }

    #[test]
    fn generated_straight_geometry_has_fixed_payload_fields_at_both_widths() {
        assert_payload_tags(
            generated_straight_record,
            "straight",
            &[(3, 0x13), (4, 0x14)],
        );
    }

    #[test]
    fn generated_degenerate_curve_has_fixed_point_field_at_both_widths() {
        assert_payload_tags(
            generated_degenerate_curve_record,
            "degenerate curve",
            &[(3, 0x13)],
        );
    }

    #[test]
    fn generated_point_has_fixed_position_field_at_both_widths() {
        assert_payload_tags(generated_point_record, "point", &[(3, 0x13)]);
    }

    #[test]
    fn generated_topology_ranges_have_fixed_fields_at_both_widths() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let edge = generated_edge_record(ref_width);
            let records = frame(&edge, 0, edge.len(), ref_width).expect("generated edge");
            for index in [4usize, 6] {
                let (offset, _) =
                    payload_token(&edge, &records[0], ref_width, index).expect("edge range offset");
                assert_eq!(edge[offset], 0x06);
            }

            let edge = generated_tedge_record(ref_width);
            let records = frame(&edge, 0, edge.len(), ref_width).expect("generated tolerant edge");
            assert!(
                matches!(records[0].chunk(11), Some(super::Token::Double(value)) if *value == 0.0035)
            );
            assert!(matches!(
                records[0].chunk(12),
                Some(super::Token::Long(22800))
            ));
            assert!(matches!(records[0].chunk(13), Some(super::Token::Long(0))));

            let coedge = generated_tcoedge_record(ref_width);
            let records =
                frame(&coedge, 0, coedge.len(), ref_width).expect("generated tolerant coedge");
            for index in [11usize, 12] {
                let (offset, _) = payload_token(&coedge, &records[0], ref_width, index)
                    .expect("tolerant coedge parameter offset");
                assert_eq!(coedge[offset], 0x06);
            }
            assert!(matches!(records[0].chunk(13), Some(super::Token::Ref(-1))));
            assert!(matches!(records[0].chunk(14), Some(super::Token::Long(0))));
            assert!(matches!(records[0].chunk(15), Some(super::Token::Long(0))));
        }
    }

    #[test]
    fn generated_topology_senses_have_fixed_fields_at_both_widths() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let face = generated_face_record(ref_width);
            let records = frame(&face, 0, face.len(), ref_width).expect("generated face");
            for index in [8usize, 9, 10] {
                let (offset, _) =
                    payload_token(&face, &records[0], ref_width, index).expect("face sense field");
                assert!(matches!(face[offset], 0x0a | 0x0b));
            }

            let coedge = generated_tcoedge_record(ref_width);
            let records =
                frame(&coedge, 0, coedge.len(), ref_width).expect("generated tolerant coedge");
            let (offset, _) =
                payload_token(&coedge, &records[0], ref_width, 7).expect("coedge sense field");
            assert_eq!(coedge[offset], 0x0b);

            let edge = generated_edge_record(ref_width);
            let records = frame(&edge, 0, edge.len(), ref_width).expect("generated edge");
            let (sense, _) =
                payload_token(&edge, &records[0], ref_width, 9).expect("edge sense field");
            let (continuity, _) =
                payload_token(&edge, &records[0], ref_width, 10).expect("edge continuity field");
            assert_eq!(edge[sense], 0x0b);
            assert_eq!(edge[continuity], 0x07);
        }
    }

    #[test]
    fn generated_tolerant_vertex_has_fixed_metadata_fields_at_both_widths() {
        assert_payload_tags(
            generated_tvertex_record,
            "tolerant vertex",
            &[
                (3, 0x0c),
                (4, 0x04),
                (5, 0x0c),
                (6, 0x06),
                (7, 0x06),
                (8, 0x06),
                (9, 0x04),
            ],
        );
    }

    #[test]
    fn generated_ownership_keys_have_fixed_fields_at_both_widths() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let body = generated_body_record(ref_width);
            let records = frame(&body, 0, body.len(), ref_width).expect("generated body");
            let (key, _) = payload_token(&body, &records[0], ref_width, 1).expect("body key field");
            assert_eq!(body[key], 0x04);

            let edge = generated_edge_record(ref_width);
            let records = frame(&edge, 0, edge.len(), ref_width).expect("generated edge");
            let (owner, _) =
                payload_token(&edge, &records[0], ref_width, 7).expect("edge owner field");
            assert_eq!(edge[owner], 0x0c);
        }
    }

    #[test]
    fn generated_transform_has_fixed_matrix_and_hint_fields_at_both_widths() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let bytes = generated_transform_record();
            let records = frame(&bytes, 0, bytes.len(), ref_width).expect("generated transform");
            let record = &records[0];
            for (index, tag) in [(0usize, 0x14), (1, 0x14), (2, 0x14), (3, 0x14), (4, 0x06)] {
                let (offset, _) = payload_token(&bytes, record, ref_width, index)
                    .expect("transform numeric field");
                assert_eq!(bytes[offset], tag);
            }
            for index in 5..=7 {
                let (offset, _) =
                    payload_token(&bytes, record, ref_width, index).expect("transform hint field");
                assert!(matches!(bytes[offset], 0x0a | 0x0b));
            }
        }
    }

    #[test]
    fn generated_wire_has_fixed_side_field_at_both_widths() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let bytes = generated_wire_record(ref_width);
            let records = frame(&bytes, 0, bytes.len(), ref_width).expect("generated wire");
            let (offset, _) =
                payload_token(&bytes, &records[0], ref_width, 7).expect("wire side field");
            assert_eq!(bytes[offset], 0x0b);
        }
    }

    #[test]
    fn generated_attribute_values_have_semantic_fields_at_both_widths() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let color = generated_rgb_attribute_record(ref_width);
            let records =
                frame(&color, 0, color.len(), ref_width).expect("generated RGB attribute");
            for index in 1..=3 {
                let (offset, _) = payload_token(&color, &records[0], ref_width, index)
                    .expect("RGB channel field");
                assert_eq!(color[offset], 0x06);
            }

            let timestamp = generated_timestamp_attribute_record(ref_width);
            let records = frame(&timestamp, 0, timestamp.len(), ref_width)
                .expect("generated timestamp attribute");
            for (index, tag) in [(1usize, 0x07), (2, 0x04), (3, 0x06)] {
                let (offset, _) = payload_token(&timestamp, &records[0], ref_width, index)
                    .expect("timestamp semantic field");
                assert_eq!(timestamp[offset], tag);
            }
        }
    }
    /// One `0x0d` identifier of `name` followed by the intern suffix `%` and the
    /// raw bytes of `index`, then the record terminator.
    fn interned_record(name: &str, index: [u8; 4]) -> Vec<u8> {
        let mut bytes = vec![0x0d, u8::try_from(name.len() + 5).expect("short name")];
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(b'%');
        bytes.extend_from_slice(&index);
        bytes.push(0x11);
        bytes
    }

    fn frame_interned(bytes: &[u8], intern_names: bool) -> Result<Vec<Record>, StreamFailure> {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy).expect("input fits");
        super::frame_impl(
            &ctx,
            bytes,
            0,
            bytes.len(),
            RefWidth::Four,
            None,
            super::FrameMode {
                extent: super::Extent::Exact,
                intern_names,
            },
        )
        .map(|framed| framed.records)
    }

    #[test]
    fn name_table_indexes_that_are_not_utf8_resolve() {
        // 0x80 is a continuation byte, and 0xa1 0xc3 0x28 0xa0 is not UTF-8 in any position.
        for index in [[0x80, 0, 0, 0], [0xa1, 0xc3, 0x28, 0xa0], [0xff; 4]] {
            let mut bytes = interned_record("shell", index);
            bytes.extend(interned_record("", index));
            let records = frame_interned(&bytes, true).expect("index of any value");
            let names: Vec<&str> = records.iter().map(|record| record.name.as_str()).collect();
            assert_eq!(names, ["shell", "shell"], "index {index:?}");
        }
    }

    #[test]
    fn name_table_refuses_an_undefined_or_non_utf8_name() {
        let undefined = interned_record("", [0x80, 0, 0, 0]);
        let error = frame_interned(&undefined, true).expect_err("undefined entry");
        assert!(format!("{error:?}").contains("undefined name-table entry 128"));
        // The name part before the suffix stays strict UTF-8.
        let bad_name = vec![0x0d, 7, 0xff, 0xfe, b'%', 0x80, 0, 0, 0, 0x11];
        let error = frame_interned(&bad_name, true).expect_err("name is not UTF-8");
        assert!(format!("{error:?}").contains("not valid UTF-8"));
        // A stream without the table reads the whole identifier as text.
        let plain = interned_record("shell", [0x80, 0, 0, 0]);
        let error = frame_interned(&plain, false).expect_err("no table, raw suffix");
        assert!(format!("{error:?}").contains("not valid UTF-8"));
    }

    #[test]
    fn extended_base_normalization_reports_what_it_removes() {
        let reference = |at| Token::Ref(at);
        let extended = |name: &str, extra: Vec<Token>| {
            let mut tokens = vec![
                reference(-1),
                Token::Long(5),
                Token::Long(77),
                reference(-1),
            ];
            tokens.extend(extra);
            record(0, name, tokens)
        };
        let attribute = record(
            0,
            "name_attrib-gen-attrib",
            vec![
                reference(-1),
                Token::Long(6),
                Token::Long(77),
                reference(-1),
            ],
        );
        let mut records = vec![
            extended("body", vec![Token::Long(88), reference(2)]),
            extended("face", vec![reference(3)]),
            attribute.clone(),
            // The third value is a reference: the record has no extended base.
            record(
                0,
                "point",
                vec![reference(-1), Token::Long(7), reference(-1)],
            ),
        ];
        let removed = super::normalize_extended_base(&mut records);
        assert_eq!(
            removed,
            super::ExtendedBaseRemoval {
                base_integers: 2,
                body_integers: 1,
                base_deviations: 2,
                body_deviations: 1,
            }
        );
        assert!(removed.loss_text().is_some());
        assert_eq!(
            *records[0].tokens,
            [reference(-1), Token::Long(5), reference(-1), reference(2)]
        );
        assert_eq!(
            *records[1].tokens,
            [reference(-1), Token::Long(5), reference(-1), reference(3)]
        );
        assert_eq!(
            records[2].tokens, attribute.tokens,
            "attribute records keep their form"
        );
        assert_eq!(records[3].tokens.len(), 3);
    }

    #[test]
    fn a_record_whose_first_field_is_no_reference_keeps_its_integers() {
        let tokens = vec![
            Token::Long(-1),
            Token::Long(-1),
            Token::Long(-1),
            Token::Ref(-1),
        ];
        let mut records = [record(0, "lump", tokens.clone())];
        assert_eq!(
            super::normalize_extended_base(&mut records),
            super::ExtendedBaseRemoval::default()
        );
        assert_eq!(*records[0].tokens, tokens);
    }

    #[test]
    fn extended_base_constants_are_removed_without_a_deviation() {
        let mut records = vec![
            record(
                0,
                "body",
                vec![
                    Token::Ref(-1),
                    Token::Long(5),
                    Token::Long(super::EXTENDED_BASE_INTEGER),
                    Token::Ref(-1),
                    Token::Long(super::EXTENDED_BODY_INTEGER),
                    Token::Ref(2),
                ],
            ),
            record(
                0,
                "face",
                vec![
                    Token::Ref(-1),
                    Token::Long(6),
                    Token::Long(super::EXTENDED_BASE_INTEGER),
                    Token::Ref(-1),
                ],
            ),
        ];
        let removed = super::normalize_extended_base(&mut records);
        assert_eq!(removed.base_integers, 2);
        assert_eq!(removed.body_integers, 1);
        assert_eq!(removed.loss_text(), None);
        assert_eq!(records[0].tokens.len(), 4);
        assert_eq!(records[1].tokens.len(), 3);
    }

    fn reference(value: i32) -> Vec<u8> {
        let mut out = vec![0x0c];
        out.extend_from_slice(&value.to_le_bytes());
        out
    }

    fn long(value: i32) -> Vec<u8> {
        let mut out = vec![0x04];
        out.extend_from_slice(&value.to_le_bytes());
        out
    }

    /// One identifier token with its name-table index.
    fn name(tag: u8, text: &str, id: u32) -> Vec<u8> {
        let mut out = vec![tag, u8::try_from(text.len() + 5).expect("short name")];
        out.extend_from_slice(text.as_bytes());
        out.push(b'%');
        out.extend_from_slice(&id.to_le_bytes());
        out
    }

    /// The extended entity base: attribute, entity id, extension integer,
    /// pattern reference.
    fn extended_base() -> Vec<u8> {
        [reference(-1), long(-1), long(-1), reference(-1)].concat()
    }

    const END_OF_ACIS_DATA: &[u8] = b"\x0d\x10End-of-ACIS-data";

    /// A body, two lumps (the second repeats the interned name), and the end
    /// record.
    fn interned_stream() -> Vec<u8> {
        let mut out = name(0x0d, "body", 1);
        out.extend(extended_base());
        out.extend(long(0));
        out.extend([reference(1), reference(-1), reference(-1)].concat());
        out.push(0x11);
        out.extend(name(0x0d, "lump", 2));
        out.extend(extended_base());
        out.extend([reference(-1), reference(2), reference(0)].concat());
        out.push(0x11);
        out.extend(name(0x0d, "", 2));
        out.extend(extended_base());
        out.extend([reference(-1), reference(-1), reference(0)].concat());
        out.push(0x11);
        out.extend_from_slice(END_OF_ACIS_DATA);
        out
    }

    #[test]
    fn interned_names_resolve_and_extended_prefixes_reduce() {
        let framed = solved(3200, &interned_stream()).unwrap();
        let names: Vec<_> = framed
            .records
            .iter()
            .map(|record| record.name.as_str())
            .collect();
        assert_eq!(names, ["body", "lump", "lump"]);
        assert_eq!(framed.removed.base_integers, 3);
        assert_eq!(framed.removed.body_integers, 1);
        assert_eq!(framed.end, super::PartitionEnd::Closed);
        let body = &framed.records[0];
        assert_eq!(body.ref_at(3), Some(1));
        assert_eq!(body.chunk(1), Some(&Token::Long(-1)));
        assert_eq!(framed.records[1].ref_at(4), Some(2));
        assert_eq!(framed.records[1].ref_at(5), Some(0));
    }

    #[test]
    fn a_stream_without_the_end_marker_is_unmarked() {
        let mut bytes = name(0x0d, "body", 1);
        bytes.extend(extended_base());
        bytes.push(0x11);
        let framed = solved(3200, &bytes).unwrap();
        assert_eq!(framed.records.len(), 1);
        assert_eq!(framed.end, super::PartitionEnd::Unmarked);
        assert_eq!(framed.unread(), None);
    }

    #[test]
    fn a_history_partition_is_reported_unread() {
        let mut bytes = name(0x0d, "body", 1);
        bytes.extend(extended_base());
        bytes.extend(long(0));
        bytes.extend([reference(-1), reference(-1), reference(-1)].concat());
        bytes.push(0x11);
        let history = bytes.len();
        bytes.extend(name(0x0d, "delta_state", 2));
        bytes.extend(long(0));
        bytes.push(0x11);
        let framed = solved(3200, &bytes).unwrap();
        assert_eq!(framed.records.len(), 1);
        assert_eq!(framed.end, super::PartitionEnd::History);
        assert_eq!(framed.unread(), Some(history));
    }

    /// The preamble of either branch starts the history, in one identifier or
    /// one per word, also when the header declares no history.
    #[test]
    fn a_history_preamble_ends_the_solved_records() {
        for branch in ["ACIS", "ASM"] {
            let mut words = Vec::new();
            for (tag, word) in [
                (0x0e, "Begin"),
                (0x0e, "of"),
                (0x0e, branch),
                (0x0e, "History"),
                (0x0d, "Data"),
            ] {
                words.extend_from_slice(&[tag, u8::try_from(word.len()).unwrap()]);
                words.extend_from_slice(word.as_bytes());
            }
            let whole = format!("Begin-of-{branch}-History-Data");
            let mut joined = vec![0x0d, u8::try_from(whole.len()).unwrap()];
            joined.extend_from_slice(whole.as_bytes());
            for preamble in [words, joined] {
                let mut bytes = b"\x0d\x04body".to_vec();
                bytes.extend(reference(-1));
                bytes.push(0x11);
                let history = bytes.len();
                bytes.extend(preamble);
                bytes.extend(long(4));
                bytes.push(0x11);
                let framed = solved(21_800, &bytes).unwrap();
                assert_eq!(framed.records.len(), 1, "{branch}");
                assert_eq!(framed.unread(), Some(history), "{branch}");
                assert_eq!(
                    super::scan_history_boundary(&bytes, 0, RefWidth::Four),
                    Some(history),
                    "{branch}"
                );
            }
        }
    }

    #[test]
    fn bytes_after_the_end_marker_are_reported_unread() {
        let mut bytes = interned_stream();
        let end = bytes.len();
        bytes.extend_from_slice(b"tail");
        let framed = solved(3200, &bytes).unwrap();
        assert_eq!(framed.end, super::PartitionEnd::Trailing);
        assert_eq!(framed.unread(), Some(end));
        assert!(framed.refuse_trailing(&bytes, RefWidth::Four).is_err());
        let framed = solved(3200, &interned_stream()).unwrap();
        assert_eq!(framed.unread(), None);
    }

    #[test]
    fn values_after_the_end_marker_belong_to_the_end_record() {
        let framed = |tail: &[u8]| {
            let mut bytes = interned_stream();
            bytes.extend_from_slice(tail);
            solved(3200, &bytes)
                .unwrap()
                .refuse_trailing(&bytes, RefWidth::Four)
        };
        assert_eq!(framed(b"").unwrap().records.len(), 3);
        assert_eq!(framed(b"\x11").unwrap().end, super::PartitionEnd::Closed);
        assert_eq!(framed(b"\x0a").unwrap().records.len(), 3);
        assert!(framed(b"\x0a\x11").is_err());
        assert!(framed(b"\x11\x0d\x04body\x11").is_err());
    }

    #[test]
    fn extended_base_normalization_leaves_other_save_formats_alone() {
        let mut bytes = b"\x0d\x04body".to_vec();
        bytes.extend(extended_base());
        bytes.push(0x11);
        for save_format in [700, 10_000] {
            let framed = solved(save_format, &bytes).unwrap();
            assert_eq!(
                framed.removed,
                super::ExtendedBaseRemoval::default(),
                "{save_format}"
            );
            assert_eq!(framed.records[0].tokens.len(), 4);
        }
    }

    #[test]
    fn hoisted_frame_and_high_watermark_depth_match_refusals_and_usage() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let mut bytes = Vec::new();
            let push_int = |buf: &mut Vec<u8>, tag: u8, val: i64| {
                buf.push(tag);
                let le = val.to_le_bytes();
                buf.extend_from_slice(&le[..ref_width.bytes()]);
            };

            // Record 0: single-part name, shallow depth 1 then depth 3, with a large token payload
            // that triggers the hoisted buffer capacity shrink path.
            bytes.extend_from_slice(b"\x0d\x04face");
            bytes.extend_from_slice(b"\x0f\x0d\x01a\x10");
            bytes.extend_from_slice(b"\x0f\x0f\x0f\x0d\x01b\x10\x10\x10");
            for i in 0..4200_i64 {
                push_int(&mut bytes, 0x04, i);
            }
            bytes.push(0x11);

            // Record 1: hyphenated name, untagged naming block before terminator, depth 2.
            bytes.extend_from_slice(b"\x0e\x06custom\x0d\x06attrib");
            bytes.extend_from_slice(b"\x0f\x0f\x0d\x01c\x10\x10");
            bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
            bytes.extend_from_slice(&super::UNTAGGED_NAMING_CLASS_ID);
            bytes.push(0x11);

            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::service();
            policy.limits.max_recursion_depth = 3;
            let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy)
                .expect("stream fits service limits");
            let framed = frame_stream(&ctx, &bytes, 0, bytes.len(), ref_width, None)
                .expect("depth 3 fits limit 3");
            assert_eq!(framed.len(), 2);
            assert_eq!(framed[0].name, "face");
            assert_eq!(framed[1].name, "custom-attrib");
            assert!(framed[0].tokens.len() > 4200);

            // Peak depth below max (2 < 3) must refuse at exact depth 3 opening.
            let mut tight = *ctx.policy();
            tight.limits.max_recursion_depth = 2;
            let tight_arena = DecodeArena::new();
            let (tight_ctx, _) = DecodeContext::from_root_bytes(&bytes, &tight_arena, &tight)
                .expect("stream fits input limit");
            let refused = frame_stream(&tight_ctx, &bytes, 0, bytes.len(), ref_width, None)
                .expect_err("depth 3 must refuse under limit 2");
            let StreamFailure::Resource(limit) = refused else {
                panic!("expected resource limit refusal, got {refused:?}");
            };
            assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
        }
    }

    #[test]
    fn slab_token_slice_chunks_above_4096_and_with_mut_recomputes_flags() {
        let ref_width = RefWidth::Four;
        let mut bytes = Vec::new();
        let push_int = |buf: &mut Vec<u8>, tag: u8, v: i32| {
            buf.push(tag);
            buf.extend_from_slice(&v.to_le_bytes());
        };
        // Frame 500 records of 10 int tokens each (= 5000 tokens, crossing SLAB_CHUNK_TOKENS = 4096).
        for rec in 0..500_i32 {
            bytes.extend_from_slice(b"\x0d\x04face");
            for k in 0..10_i32 {
                push_int(&mut bytes, 0x04, rec * 10 + k);
            }
            bytes.push(0x11);
        }
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy)
            .expect("stream fits service limits");
        let mut framed = frame_stream(&ctx, &bytes, 0, bytes.len(), ref_width, None)
            .expect("500 records frame cleanly");
        assert_eq!(framed.len(), 500);
        assert!(framed[0].tokens.has_flat_chunks());
        assert!(!framed[0].tokens.has_ref());
        assert_eq!(framed[0].chunk_len(), 10);
        assert_eq!(framed[0].chunk(9), Some(&Token::Long(9)));
        assert_eq!(framed[499].chunk(9), Some(&Token::Long(4999)));

        // Records within the first slab share an Arc<[Token]>, while records past 4096 move to a new slab.
        assert!(std::sync::Arc::ptr_eq(
            &framed[0].tokens.slab,
            &framed[408].tokens.slab
        ));
        assert!(!std::sync::Arc::ptr_eq(
            &framed[0].tokens.slab,
            &framed[499].tokens.slab
        ));

        // Mutating record 0 via with_mut detaches only record 0 and recomputes flags.
        framed[0].tokens.with_mut(|slice| {
            slice[0] = Token::Ref(7);
            slice[1] = Token::Ident("nurbs".into());
        });
        assert!(framed[0].tokens.has_ref());
        assert!(framed[0].tokens.has_payload_ident());
        assert!(framed[0].tokens.has_bspline_marker());
        assert!(!framed[0].tokens.has_flat_chunks());
        assert_eq!(framed[0].ref_at(0), Some(7));
        assert_eq!(framed[0].chunk_len(), 9);
        assert_eq!(framed[0].chunk(0), Some(&Token::Ref(7)));
        assert_eq!(framed[0].chunk(1), Some(&Token::Long(2)));
        // Sibling record 1 remains unchanged on the original slab.
        assert!(framed[1].tokens.has_flat_chunks());
        assert!(!framed[1].tokens.has_ref());
        assert_eq!(framed[1].chunk(0), Some(&Token::Long(10)));
    }

    #[test]
    fn skip_sab_token_matches_lex_across_all_tags() {
        let mut samples: Vec<Vec<u8>> = vec![
            vec![0x00],
            vec![0x01],
            vec![0x02, 0x7f],
            vec![0x03, 0x34, 0x12],
            vec![0x04, 1, 2, 3, 4, 5, 6, 7, 8],
            vec![0x05, 0, 0, 0x80, 0x3f],
            vec![0x06, 0, 0, 0, 0, 0, 0, 0xf0, 0x3f],
            vec![0x07, 3, b'a', 0xff, b'b'],
            vec![0x08, 2, 0, b'x', 0xfe],
            vec![0x09, 2, 0, 0, 0, 0, 0, 0, 0, b'p', b'q'],
            vec![0x0a],
            vec![0x0b],
            vec![0x0c, 1, 2, 3, 4, 5, 6, 7, 8],
            vec![0x0d, 3, b'f', b'o', b'o'],
            vec![0x0e, 3, b'b', b'a', b'r'],
            vec![0x0f],
            vec![0x10],
            vec![0x11],
            vec![0x12, 1, 0, 0, 0, 0, 0, 0, 0, b'z'],
            vec![0x13; 25],
            vec![0x14; 25],
            vec![0x15, 1, 2, 3, 4, 5, 6, 7, 8],
            vec![0x16; 17],
            vec![0x17; 9],
            vec![0x18],
        ];
        // Include negative 0x09/0x12 lengths and truncated payloads.
        samples.push(vec![0x09, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
        samples.push(vec![0x12, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
        samples.push(vec![0x13; 10]);
        for width in [RefWidth::Four, RefWidth::Eight] {
            for sample in &samples {
                let lex_end = super::lex(sample, 0, width).ok().map(|(tok, next)| {
                    let kind = match tok {
                        super::Lexed::Ident(_) => 1_u8,
                        super::Lexed::SubIdent(_) => 2,
                        super::Lexed::Value(Token::SubtypeOpen) => 3,
                        super::Lexed::Value(Token::SubtypeClose) => 4,
                        super::Lexed::Terminator => 5,
                        _ => 6,
                    };
                    (kind, next)
                });
                let skip_end = super::skip_sab_token(sample, 0, width).map(|(tok, next)| {
                    let kind = match tok {
                        super::SkippedToken::Ident(_) => 1_u8,
                        super::SkippedToken::SubIdent(_) => 2,
                        super::SkippedToken::SubtypeOpen => 3,
                        super::SkippedToken::SubtypeClose => 4,
                        super::SkippedToken::Terminator => 5,
                        super::SkippedToken::Other => 6,
                    };
                    (kind, next)
                });
                assert_eq!(skip_end, lex_end, "width={width:?} sample={sample:?}");
            }
        }
    }

    #[test]
    fn frame_parallel_matches_serial_with_embedded_fake_headers() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

        let mut bytes = Vec::new();
        let fake_tail = b"\x11\x0d\x04face\x04\x01\x00\x00\x00\x00\x00\x00\x00\x11\
\x0d\x04edge\x04\x02\x00\x00\x00\x00\x00\x00\x00\x11\
\x0d\x05point\x04\x03\x00\x00\x00\x00\x00\x00\x00\x11";
        let mut idx = 0_i64;
        while bytes.len() < 768 << 10 {
            if idx % 31 == 0 {
                // Embed bytes that pass candidate head + 3-record probe inside a string token.
                bytes.extend_from_slice(b"\x0d\x06attrib");
                bytes.push(0x07);
                let mut payload = Vec::with_capacity(120);
                payload.extend_from_slice(b"pad");
                payload.extend_from_slice(fake_tail);
                payload.extend_from_slice(b"end");
                bytes.push(u8::try_from(payload.len()).unwrap());
                bytes.extend_from_slice(&payload);
                bytes.push(0x11);
            } else {
                bytes.extend_from_slice(b"\x0d\x04face");
                bytes.push(0x04);
                bytes.extend_from_slice(&idx.to_le_bytes());
                bytes.push(0x0f);
                bytes.extend_from_slice(b"\x0d\x04loop");
                bytes.push(0x04);
                bytes.extend_from_slice(&(idx + 1).to_le_bytes());
                bytes.push(0x10);
                bytes.push(0x11);
            }
            idx += 1;
        }
        let limit = bytes.len();
        let arena_s = DecodeArena::new();
        let policy = DecodePolicy::desktop();
        let (ctx_s, _) = DecodeContext::from_root_bytes(&bytes, &arena_s, &policy).unwrap();
        let serial = frame_stream(&ctx_s, &bytes, 0, limit, RefWidth::Eight, None).unwrap();
        let serial_usage = ctx_s.usage();

        for workers in [1, 2, 4, 8] {
            let arena_p = DecodeArena::new();
            let (ctx_p, _) = DecodeContext::from_root_bytes(&bytes, &arena_p, &policy).unwrap();
            let parallel =
                super::frame_parallel(&ctx_p, &bytes, 0, limit, RefWidth::Eight, None, workers)
                    .unwrap();
            assert_eq!(parallel.len(), serial.len(), "workers={workers}");
            for (p, s) in parallel.iter().zip(&serial) {
                assert_eq!(p.index, s.index);
                assert_eq!(p.name, s.name);
                assert_eq!(p.offset, s.offset);
                assert_eq!(p.len, s.len);
                assert_eq!(&*p.tokens, &*s.tokens);
            }
            assert_eq!(ctx_p.usage(), serial_usage, "workers={workers}");
        }
    }

    #[test]
    fn frame_parallel_terminates_when_speculative_chunk_fails_at_exact_boundary() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

        let mut bytes = Vec::new();
        let mut idx = 0_i64;
        let mut inserted_deep = false;
        while bytes.len() < 640 << 10 {
            if !inserted_deep && bytes.len() >= 384 << 10 {
                // Exceeds SPECULATIVE_MAX_DEPTH (256) inside chunk >= 1 while staying below
                // policy.limits.max_recursion_depth (512).
                bytes.extend_from_slice(b"\x0d\x04face");
                bytes.extend(std::iter::repeat_n(0x0f, 270));
                bytes.push(0x04);
                bytes.extend_from_slice(&idx.to_le_bytes());
                bytes.extend(std::iter::repeat_n(0x10, 270));
                bytes.push(0x11);
                inserted_deep = true;
            } else {
                bytes.extend_from_slice(b"\x0d\x04face");
                bytes.push(0x04);
                bytes.extend_from_slice(&idx.to_le_bytes());
                bytes.push(0x11);
            }
            idx += 1;
        }
        let mut policy = DecodePolicy::desktop();
        policy.limits.max_recursion_depth = 512;
        let limit = bytes.len();

        let arena_s = DecodeArena::new();
        let (ctx_s, _) = DecodeContext::from_root_bytes(&bytes, &arena_s, &policy).unwrap();
        let serial = frame_stream(&ctx_s, &bytes, 0, limit, RefWidth::Eight, None).unwrap();

        for workers in [2, 4] {
            let arena_p = DecodeArena::new();
            let (ctx_p, _) = DecodeContext::from_root_bytes(&bytes, &arena_p, &policy).unwrap();
            let parallel =
                super::frame_parallel(&ctx_p, &bytes, 0, limit, RefWidth::Eight, None, workers)
                    .unwrap();
            assert_eq!(parallel.len(), serial.len(), "workers={workers}");
            assert_eq!(ctx_p.usage(), ctx_s.usage(), "workers={workers}");
        }

        // Also verify malformed token inside chunk >= 1 fails cleanly without hanging.
        let mut bad = bytes;
        let mid = bad.len() / 2;
        let term = bad[mid..].iter().position(|&b| b == 0x11).unwrap() + mid + 1;
        bad[term] = 0xfe;
        let bad_limit = bad.len();
        let arena_bs = DecodeArena::new();
        let (ctx_bs, _) = DecodeContext::from_root_bytes(&bad, &arena_bs, &policy).unwrap();
        let serial_err = frame_stream(&ctx_bs, &bad, 0, bad_limit, RefWidth::Eight, None)
            .expect_err("serial must reject invalid tag");
        let arena_bp = DecodeArena::new();
        let (ctx_bp, _) = DecodeContext::from_root_bytes(&bad, &arena_bp, &policy).unwrap();
        let parallel_err =
            super::frame_parallel(&ctx_bp, &bad, 0, bad_limit, RefWidth::Eight, None, 4)
                .expect_err("parallel must reject invalid tag");
        assert_eq!(parallel_err.to_string(), serial_err.to_string());
    }

    #[test]
    fn frame_parallel_preserves_resource_refusal_order_and_declared_cap() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};

        let mut bytes = Vec::new();
        let mut idx = 0_i64;
        // Build a >= 320 KiB stream where early records exceed max_entities (1500)
        // and a later record exceeds max_recursion_depth (8).
        let mut inserted_deep = false;
        while bytes.len() < 320 << 10 {
            if !inserted_deep && idx > 2_000 {
                bytes.extend_from_slice(b"\x0d\x04face");
                bytes.extend(std::iter::repeat_n(0x0f, 12));
                bytes.push(0x04);
                bytes.extend_from_slice(&idx.to_le_bytes());
                bytes.extend(std::iter::repeat_n(0x10, 12));
                bytes.push(0x11);
                inserted_deep = true;
            } else {
                bytes.extend_from_slice(b"\x0d\x04face");
                bytes.push(0x04);
                bytes.extend_from_slice(&idx.to_le_bytes());
                bytes.push(0x11);
            }
            idx += 1;
        }
        assert!(inserted_deep);
        let limit = bytes.len();

        let mut policy = DecodePolicy::desktop();
        policy.limits.max_entities = 1_500;
        policy.limits.max_recursion_depth = 8;

        // 1. declared_entities above max_entities refuses immediately on Entities.
        let arena_d = DecodeArena::new();
        let (ctx_d, _) = DecodeContext::from_root_bytes(&bytes, &arena_d, &policy).unwrap();
        let err_d =
            super::frame_parallel(&ctx_d, &bytes, 0, limit, RefWidth::Eight, Some(2_000), 4)
                .expect_err("declared_entities > max_entities must refuse");
        assert!(matches!(
            ctx_d.resource_refusal().map(|r| r.dimension),
            Some(ResourceDimension::Entities)
        ));
        assert!(matches!(err_d, super::StreamFailure::Resource(_)));

        // 2. Earlier record exceeds max_entities while later record exceeds max_recursion_depth:
        //    must fuse Entities (same ResourceDimension as serial frame_stream).
        let arena_s = DecodeArena::new();
        let (ctx_s, _) = DecodeContext::from_root_bytes(&bytes, &arena_s, &policy).unwrap();
        let _serial_err = frame_stream(&ctx_s, &bytes, 0, limit, RefWidth::Eight, None)
            .expect_err("serial must refuse");
        let arena_p = DecodeArena::new();
        let (ctx_p, _) = DecodeContext::from_root_bytes(&bytes, &arena_p, &policy).unwrap();
        let _parallel_err =
            super::frame_parallel(&ctx_p, &bytes, 0, limit, RefWidth::Eight, None, 4)
                .expect_err("parallel must refuse");
        assert_eq!(
            ctx_p.resource_refusal().map(|r| r.dimension),
            Some(ResourceDimension::Entities)
        );
        assert_eq!(ctx_p.resource_refusal(), ctx_s.resource_refusal());
    }
}
