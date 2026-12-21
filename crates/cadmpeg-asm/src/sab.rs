// SPDX-License-Identifier: Apache-2.0
//! Frame SAB (ACIS binary) token streams.
//!
//! The active slice of an ASM `.smbh` or `.smb` stream uses one-byte type tags.
//! Payloads have fixed widths or length prefixes. A `0x11` tag terminates a
//! record at subtype depth zero, while `0x0f` and `0x10` delimit subtype scopes.
//! Record names join a chain of `0x0e` sub-identifiers ending in one `0x0d`
//! identifier.
//!
//! [`frame`] returns an indexed [`Record`] table. Framing every token preserves
//! byte synchronization and record extents without requiring semantic decoding
//! of each payload.

use crate::kernel_header::RefWidth;
use crate::stream_error::{StreamError, StreamFailure, StreamFormat};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use std::borrow::{Borrow, Cow};
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::sync::{Arc, OnceLock};

pub(crate) fn int_le_at(bytes: &[u8], offset: usize, width: RefWidth) -> Option<i64> {
    match width {
        RefWidth::Four => Some(i64::from(View::i32_le_at(bytes, offset)?)),
        RefWidth::Eight => View::i64_le_at(bytes, offset),
    }
}

pub(crate) fn vec3_le_at(bytes: &[u8], offset: usize) -> Option<[f64; 3]> {
    Some([
        View::f64_le_at(bytes, offset)?,
        View::f64_le_at(bytes, offset.checked_add(8)?)?,
        View::f64_le_at(bytes, offset.checked_add(16)?)?,
    ])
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

/// Scan record boundaries and exact names without constructing a record table.
pub(crate) fn scan_history_boundary(
    bytes: &[u8],
    start: usize,
    ref_width: RefWidth,
    preamble: Option<&[&str]>,
) -> Option<usize> {
    if start > bytes.len() {
        return None;
    }
    {
        let mut pos = start;
        while pos < bytes.len() {
            let rec_start = pos;
            let mut name_index = 0usize;
            let mut preamble_matches = preamble.is_some();
            let mut delta_matches = true;
            let mut preamble_candidate = false;
            let mut name_done = false;
            let mut depth = 0usize;
            loop {
                let (lexed, next) = lex(bytes, pos, ref_width).ok()?;
                pos = next;
                let terminal_name = matches!(lexed, Lexed::Ident(_));
                match lexed {
                    Lexed::SubIdent(part) | Lexed::Ident(part) if !name_done => {
                        let part = part.text().ok()?;
                        preamble_matches &= preamble
                            .and_then(|parts| parts.get(name_index))
                            .is_some_and(|expected| *expected == part);
                        delta_matches &= name_index == 0 && part == "delta_state";
                        name_index += 1;
                        if terminal_name {
                            name_done = true;
                            preamble_candidate = (preamble_matches
                                && preamble.is_some_and(|parts| parts.len() == name_index))
                                || (preamble.is_some()
                                    && name_index == 1
                                    && part == "Begin-of-ASM-History-Data");
                            if delta_matches && name_index == 1 {
                                return Some(rec_start);
                            }
                        }
                    }
                    Lexed::Value(Token::SubtypeOpen) => depth = depth.checked_add(1)?,
                    Lexed::Value(Token::SubtypeClose) => depth = depth.checked_sub(1)?,
                    Lexed::Terminator if depth == 0 => {
                        if preamble_candidate {
                            return Some(rec_start);
                        }
                        break;
                    }
                    Lexed::Terminator => return None,
                    _ => {}
                }
            }
        }
        None
    }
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
        let Ok(len) = u32::try_from(tokens.len()) else {
            return Self::empty();
        };
        let flags = Self::compute_flags(&tokens);
        Self {
            slab: Arc::from(tokens),
            start: 0,
            len,
            flags,
        }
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
        let Ok(len) = u32::try_from(tokens.len()) else {
            return Self::empty();
        };
        let flags = Self::compute_flags(tokens);
        Self {
            slab: Arc::from(tokens),
            start: 0,
            len,
            flags,
        }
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
        0x11 => (Lexed::Terminator, p),
        0x13 => (
            Lexed::Value(Token::Position(vec3_le_at(bytes, p).ok_or_else(truncated)?)),
            p + 24,
        ),
        0x14 => (
            Lexed::Value(Token::Vector3(vec3_le_at(bytes, p).ok_or_else(truncated)?)),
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
    /// Whether the normalization removed nothing.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.base_integers == 0 && self.body_integers == 0
    }

    /// Whether a removed integer has another value than the constant of its
    /// position.
    #[must_use]
    pub const fn deviates(&self) -> bool {
        self.base_deviations != 0 || self.body_deviations != 0
    }
}

/// Rewrite records of a save format with the extended entity base to the base
/// the shared decoders read: entity id, then pattern reference. Returns what
/// it removed, for the caller to report.
///
/// A record qualifies when it is not an attribute record (its name does not end
/// in `attrib`; attribute records keep their stored form) and its third value
/// is an integer followed by a reference. That integer is removed. A `body`
/// record then also stores one integer before its first-lump reference, which
/// is removed too.
pub fn normalize_extended_base(
    records: &mut [Record],
    save_format: Option<u32>,
) -> ExtendedBaseRemoval {
    let mut removed = ExtendedBaseRemoval::default();
    if !save_format
        .is_some_and(|version| crate::kernel_header::EXTENDED_ACIS_SAVE_FORMATS.contains(&version))
    {
        return removed;
    }
    for record in records {
        if record.name.ends_with("attrib") {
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
        if !matches!(value(2), Some(Token::Long(_))) || !matches!(value(3), Some(Token::Ref(_))) {
            continue;
        }
        removed.base_integers += 1;
        if !matches!(value(2), Some(Token::Long(EXTENDED_BASE_INTEGER))) {
            removed.base_deviations += 1;
        }
        let mut drop = vec![value_positions[2]];
        if record.head() == "body"
            && matches!(value(3), Some(Token::Ref(_)))
            && matches!(value(4), Some(Token::Long(_)))
        {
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
        FrameMode::default(),
    )
}

/// Frame like [`frame`], or like [`frame_history`] when
/// `eof_terminates_final_record` is set, for the save format the header
/// declares. A save format of [`EXTENDED_ACIS_SAVE_FORMATS`] stores identifiers
/// through the intern table, which framing resolves.
pub fn frame_for_header(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    limit: usize,
    ref_width: RefWidth,
    header: &crate::kernel_header::KernelHeader,
    eof_terminates_final_record: bool,
) -> Result<Vec<Record>, StreamFailure> {
    let intern_names = header
        .save_format_version
        .is_some_and(|version| crate::kernel_header::EXTENDED_ACIS_SAVE_FORMATS.contains(&version));
    frame_impl(
        ctx,
        bytes,
        start,
        limit,
        ref_width,
        header.entity_count,
        FrameMode {
            eof_terminates_final_record,
            intern_names,
        },
    )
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
            eof_terminates_final_record: true,
            intern_names: false,
        },
    )
}

/// How one framing pass treats the stream end and identifiers.
#[derive(Clone, Copy, Default)]
struct FrameMode {
    /// The final record ends at the stream boundary without a `0x11` terminator.
    eof_terminates_final_record: bool,
    /// Identifiers are resolved through the save format's intern table.
    intern_names: bool,
}

fn frame_impl(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    limit: usize,
    ref_width: RefWidth,
    declared_entities: Option<u64>,
    mode: FrameMode,
) -> Result<Vec<Record>, StreamFailure> {
    match ref_width {
        RefWidth::Four => {
            frame_impl_wide::<false>(ctx, bytes, start, limit, declared_entities, mode)
        }
        RefWidth::Eight => {
            frame_impl_wide::<true>(ctx, bytes, start, limit, declared_entities, mode)
        }
    }
}

const PARALLEL_FRAME_MIN_BYTES: usize = 512 * 1024;
const PARALLEL_FRAME_CHUNK_BYTES: usize = 256 * 1024;

/// Advance past a single binary token payload starting at `pos` without
/// decoding strings, floats, or allocating tokens.
#[inline]
fn skip_token<const WIDE: bool>(bytes: &[u8], mut pos: usize) -> Option<(u8, usize)> {
    let int_bytes = if WIDE { 8 } else { 4 };
    let mut tag = *bytes.get(pos)?;
    if tag == 0x00 {
        pos = skip_untagged_naming_block(bytes, pos)?;
        tag = *bytes.get(pos)?;
    }
    let p = pos + 1;
    let next = match tag {
        0x02 => p.checked_add(1)?,
        0x03 => p.checked_add(2)?,
        0x04 | 0x0c | 0x15 => p.checked_add(int_bytes)?,
        0x05 => p.checked_add(4)?,
        0x06 | 0x17 => p.checked_add(8)?,
        0x07 | 0x0d | 0x0e => {
            let len = usize::from(*bytes.get(p)?);
            p.checked_add(1)?.checked_add(len)?
        }
        0x08 => {
            let len = usize::from(View::u16_le_at(bytes, p)?);
            p.checked_add(2)?.checked_add(len)?
        }
        0x09 | 0x12 => {
            let ref_width = if WIDE {
                RefWidth::Eight
            } else {
                RefWidth::Four
            };
            let len = usize::try_from(int_le_at(bytes, p, ref_width)?).ok()?;
            p.checked_add(int_bytes)?.checked_add(len)?
        }
        0x0a | 0x0b | 0x0f | 0x10 | 0x11 => p,
        0x13 | 0x14 => p.checked_add(24)?,
        0x16 => p.checked_add(16)?,
        _ => return None,
    };
    if next > bytes.len() {
        return None;
    }
    Some((tag, next))
}

/// Partition `bytes[start..limit]` into exact top-level record byte ranges,
/// stopping before any `delta_state` history boundary. Returns `None` if any
/// record is malformed or truncated so framing falls back to the serial path.
fn scan_record_boundaries<const WIDE: bool>(
    bytes: &[u8],
    start: usize,
    limit: usize,
    target_chunks: usize,
) -> Option<(usize, Vec<(usize, usize)>)> {
    let span = limit - start;
    let step = span.div_ceil(target_chunks).max(PARALLEL_FRAME_CHUNK_BYTES);
    let mut ranges = Vec::with_capacity(target_chunks);
    let mut chunk_start = start;
    let mut next_cut = start.checked_add(step).unwrap_or(limit).min(limit);
    let mut pos = start;
    let mut effective_limit = limit;

    while pos < limit {
        let rec_start = pos;
        let mut depth = 0_usize;
        let mut name_done = false;
        let mut first_part = true;
        let mut is_delta = false;
        let mut saw_name = false;

        loop {
            if pos == limit && depth == 0 && saw_name {
                break;
            }
            let tok_pos = pos;
            let (tag, next) = skip_token::<WIDE>(bytes, pos)?;
            pos = next;
            match tag {
                0x11 if depth == 0 => break,
                0x11 => return None,
                0x0f => {
                    depth += 1;
                    name_done = true;
                    first_part = false;
                }
                0x10 => {
                    depth = depth.checked_sub(1)?;
                    first_part = false;
                }
                0x0e if !name_done => {
                    saw_name = true;
                    first_part = false;
                }
                0x0d if !name_done => {
                    saw_name = true;
                    name_done = true;
                    if first_part {
                        let p = if bytes[tok_pos] == 0x00 {
                            skip_untagged_naming_block(bytes, tok_pos)?
                        } else {
                            tok_pos
                        };
                        let len = usize::from(*bytes.get(p + 1)?);
                        let end = p + 2 + len;
                        if bytes.get(p + 2..end) == Some(b"delta_state") {
                            is_delta = true;
                            break;
                        }
                    }
                    first_part = false;
                }
                _ => {
                    name_done = true;
                    first_part = false;
                }
            }
        }

        if is_delta {
            effective_limit = rec_start;
            break;
        }
        if pos >= next_cut && pos < limit && pos > chunk_start {
            ranges.push((chunk_start, pos));
            chunk_start = pos;
            next_cut = pos.checked_add(step).unwrap_or(limit).min(limit);
        }
    }

    if chunk_start < effective_limit {
        ranges.push((chunk_start, effective_limit));
    }
    Some((effective_limit, ranges))
}

fn frame_chunk_wide<const WIDE: bool>(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    limit: usize,
    mode: FrameMode,
    admitted_entities: &mut u64,
) -> Result<(Vec<Record>, usize), StreamFailure> {
    let FrameMode {
        eof_terminates_final_record,
        intern_names,
    } = mode;
    let mut records = Vec::new();
    let mut pos = start;
    let mut index = 0usize;
    let mut names = NameTable {
        enabled: intern_names,
        entries: crate::brep::FastMap::default(),
    };

    let mut name_parts: Vec<&str> = Vec::with_capacity(8);
    let mut tokens: Vec<Token> = Vec::with_capacity(32);
    let mut slab_buf: Vec<Token> = Vec::with_capacity(SLAB_CHUNK_TOKENS);
    let mut pending: Vec<PendingRecord> = Vec::with_capacity(256);
    let mut embedded_history_parts: Vec<&str> = Vec::new();
    let mut max_guards = Vec::new();
    let mut max_depth = 0usize;
    while pos < limit {
        let rec_start = pos;
        name_parts.clear();
        tokens.clear();
        embedded_history_parts.clear();
        let mut depth = 0usize;
        let mut name_done = false;
        let mut is_delta = false;
        let mut embedded_history_name = None;
        let mut payload_start = true;

        loop {
            if eof_terminates_final_record && pos == limit && depth == 0 && !name_parts.is_empty() {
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
                    // The history partition opens with the delta_state record.
                    // Stop at its name; the active slice ends before its payload.
                    if name_parts.first() == Some(&"delta_state") {
                        is_delta = true;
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
                    tokens.push(Token::Ident(SymStr::intern(identifier)));
                }
                Lexed::SubIdent(identifier) => {
                    let identifier = names.resolve(identifier, token_offset)?;
                    if payload_start && history_section_chain(&name_parts) {
                        embedded_history_parts.push(identifier);
                    } else {
                        payload_start = false;
                    }
                    tokens.push(Token::SubIdent(SymStr::intern(identifier)));
                }
                Lexed::Str(value) => {
                    payload_start = false;
                    name_done = true;
                    let owned = value.into_owned();
                    tokens.push(Token::Str(owned));
                }
                Lexed::Value(Token::SubtypeOpen) => {
                    payload_start = false;
                    depth += 1;
                    if depth > max_depth {
                        max_depth = depth;
                    }
                    if depth > max_guards.len() {
                        let guard = ctx
                            .enter_nested("frame SAB subtype")
                            .map_err(StreamFailure::from_operation)?;
                        max_guards.push(guard);
                    }
                    name_done = true;
                    tokens.push(Token::SubtypeOpen);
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
                    tokens.push(Token::SubtypeClose);
                }
                Lexed::Value(v) => {
                    payload_start = false;
                    name_done = true;
                    tokens.push(v);
                }
            }
        }

        if is_delta {
            break;
        }
        let name = embedded_history_name.unwrap_or_else(|| match name_parts.as_slice() {
            [single] => (*single).to_owned(),
            parts => parts.join("-"),
        });

        let population = cadmpeg_core::decode::u64_from_index(index + 1);
        if population > *admitted_entities {
            ctx.admit_entities(population, admitted_entities, "admit SAB native record")
                .map_err(StreamFailure::from_operation)?;
        }
        let byte_len = pos - rec_start;
        if tokens.is_empty() {
            flush_slab(&mut slab_buf, &mut pending, &mut records);
            records.push(Record {
                index,
                name,
                tokens: TokenSlice::empty(),
                offset: rec_start,
                len: byte_len,
            });
        } else if tokens.len() >= SLAB_CHUNK_TOKENS {
            flush_slab(&mut slab_buf, &mut pending, &mut records);
            let record_tokens = TokenSlice::from_vec(std::mem::take(&mut tokens));
            if tokens.capacity() > SLAB_CHUNK_TOKENS {
                tokens = Vec::with_capacity(32);
            }
            records.push(Record {
                index,
                name,
                tokens: record_tokens,
                offset: rec_start,
                len: byte_len,
            });
        } else {
            let fits_slab = slab_buf
                .len()
                .checked_add(tokens.len())
                .is_some_and(|total| total <= SLAB_CHUNK_TOKENS);
            if !slab_buf.is_empty() && !fits_slab {
                flush_slab(&mut slab_buf, &mut pending, &mut records);
            }
            let start_u32 = u32::try_from(slab_buf.len()).unwrap_or(0);
            let len_u32 = u32::try_from(tokens.len()).unwrap_or(0);
            let flags = TokenSlice::compute_flags(&tokens);
            slab_buf.append(&mut tokens);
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

    Ok((records, max_depth))
}

fn frame_impl_wide<const WIDE: bool>(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    limit: usize,
    declared_entities: Option<u64>,
    mode: FrameMode,
) -> Result<Vec<Record>, StreamFailure> {
    let FrameMode {
        eof_terminates_final_record,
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
    let mut admitted_entities = 0;
    if let Some(count) = declared_entities {
        ctx.admit_entities(count, &mut admitted_entities, "admit SAT header entities")
            .map_err(StreamFailure::from_operation)?;
    }

    if !intern_names && eof_terminates_final_record && limit - start >= PARALLEL_FRAME_MIN_BYTES {
        let helpers = cadmpeg_core::parallelism::available_helpers();
        if let Some(workers) = (helpers >= 1).then(|| helpers.checked_add(1)).flatten() {
            if let Some((effective_limit, ranges)) =
                scan_record_boundaries::<WIDE>(bytes, start, limit, workers)
            {
                if ranges.len() >= 2 {
                    let forks = ctx.fork_each(workers, &ranges, |local, &(c_start, c_end)| {
                        let mut local_admitted = admitted_entities;
                        frame_chunk_wide::<WIDE>(
                            local,
                            bytes,
                            c_start,
                            c_end,
                            FrameMode {
                                eof_terminates_final_record: c_end == effective_limit,
                                intern_names: false,
                            },
                            &mut local_admitted,
                        )
                        .ok()
                    });
                    if forks.len() == ranges.len() {
                        let total_records: usize =
                            forks.iter().map(|fork| fork.value.0.len()).sum();
                        let max_depth: usize =
                            forks.iter().map(|fork| fork.value.1).max().unwrap_or(0);
                        let mut max_guards = Vec::with_capacity(max_depth);
                        for _ in 0..max_depth {
                            let guard = ctx
                                .enter_nested("frame SAB subtype")
                                .map_err(StreamFailure::from_operation)?;
                            max_guards.push(guard);
                        }
                        let total_u64 = cadmpeg_core::decode::u64_from_index(total_records);
                        if total_u64 > admitted_entities {
                            ctx.admit_entities(
                                total_u64,
                                &mut admitted_entities,
                                "admit SAB native record",
                            )
                            .map_err(StreamFailure::from_operation)?;
                        }
                        let mut records = Vec::with_capacity(total_records);
                        let mut base_index = 0_usize;
                        for fork in forks {
                            let (mut chunk, _) = fork.value;
                            let count = chunk.len();
                            if base_index > 0 {
                                for record in &mut chunk {
                                    record.index += base_index;
                                }
                            }
                            records.append(&mut chunk);
                            base_index += count;
                        }
                        return Ok(records);
                    }
                }
            }
        }
    }

    let (records, _) =
        frame_chunk_wide::<WIDE>(ctx, bytes, start, limit, mode, &mut admitted_entities)?;
    Ok(records)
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
            let header = if acis {
                crate::acis_header::parse(&bytes)
            } else {
                crate::asm_header::parse(&bytes)
            }
            .expect("binary header");
            let boundary = bytes.len() - 13;
            let result = if acis {
                crate::acis_header::solved_record_limit_with_header(&bytes, &header)
            } else {
                crate::asm_header::solved_record_limit_with_header(&bytes, &header)
            };
            assert_eq!(result, Some(boundary));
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

    fn framed_for(save_format: u32, bytes: &[u8]) -> Vec<Record> {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())
            .expect("test stream fits the service input limit");
        let header = crate::kernel_header::KernelHeader {
            save_format_version: Some(save_format),
            entity_count: None,
            flags: None,
            product_family: None,
            product_version: None,
            save_date: None,
            scale: None,
            linear: None,
            angular: None,
        };
        super::frame_for_header(&ctx, bytes, 0, bytes.len(), RefWidth::Four, &header, false)
            .unwrap_or_else(|_| panic!("test stream frames"))
    }

    #[test]
    fn identifier_table_applies_only_to_the_extended_save_formats() {
        let mut bytes = vec![0x0d, 9];
        bytes.extend_from_slice(b"body%\x01\x00\x00\x00");
        bytes.push(0x11);
        bytes.extend_from_slice(&[0x0d, 5, b'%', 1, 0, 0, 0, 0x11]);
        let extended = framed_for(3300, &bytes);
        assert_eq!(
            extended
                .iter()
                .map(|record| record.name.as_str())
                .collect::<Vec<_>>(),
            ["body", "body"]
        );
        let older = framed_for(21800, &bytes);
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
        match outcome {
            Ok(records) => Ok(records),
            Err(
                StreamFailure::Parse(error)
                | StreamFailure::Malformed(error)
                | StreamFailure::NotImplemented(error),
            ) => Err(error),
            Err(StreamFailure::Operation(error)) => {
                panic!("test context operation failed: {error}")
            }
            Err(StreamFailure::Resource(error)) => {
                panic!(
                    "test stream exhausted a resource: {}",
                    StreamFailure::Resource(error)
                )
            }
        }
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

    #[test]
    fn history_marker_dispatches_its_embedded_edge_record() {
        let mut bytes = Vec::new();
        for part in ["End", "of", "ASM", "History"] {
            bytes.extend_from_slice(&[0x0e, u8::try_from(part.len()).unwrap()]);
            bytes.extend_from_slice(part.as_bytes());
        }
        bytes.extend_from_slice(&[0x0d, 7]);
        bytes.extend_from_slice(b"Section");
        bytes.extend_from_slice(&[0x0d, 4]);
        bytes.extend_from_slice(b"edge");
        for reference in [4i64, -1, 5, 6, 7, 8] {
            bytes.push(0x0c);
            bytes.extend_from_slice(&reference.to_le_bytes());
        }
        bytes.push(0x11);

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
        let mut bytes = Vec::new();
        for part in ["End", "of", "ACIS", "History"] {
            bytes.extend_from_slice(&[0x0e, u8::try_from(part.len()).unwrap()]);
            bytes.extend_from_slice(part.as_bytes());
        }
        bytes.extend_from_slice(&[0x0d, 7]);
        bytes.extend_from_slice(b"Section");
        let edge_offset = bytes.len();
        bytes.extend_from_slice(&[0x0d, 4]);
        bytes.extend_from_slice(b"edge");
        for reference in [4i64, -1, 5, 6, 7, 8] {
            bytes.push(0x0c);
            bytes.extend_from_slice(&reference.to_le_bytes());
        }
        bytes.push(0x11);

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
        let mut bytes = Vec::new();
        for part in ["End", "of", "ASM", "History"] {
            bytes.extend_from_slice(&[0x0e, u8::try_from(part.len()).unwrap()]);
            bytes.extend_from_slice(part.as_bytes());
        }
        bytes.extend_from_slice(&[0x0d, 7]);
        bytes.extend_from_slice(b"Section");
        let body_offset = bytes.len();
        bytes.extend_from_slice(&[0x0d, 4]);
        bytes.extend_from_slice(b"body");
        for reference in [1263i64, -1, 3, -1, 4] {
            bytes.push(0x0c);
            bytes.extend_from_slice(&reference.to_le_bytes());
        }
        bytes.push(0x11);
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
        let mut bytes = Vec::new();
        for part in ["End", "of", "ASM", "History"] {
            bytes.extend_from_slice(&[0x0e, u8::try_from(part.len()).unwrap()]);
            bytes.extend_from_slice(part.as_bytes());
        }
        bytes.extend_from_slice(&[0x0d, 7]);
        bytes.extend_from_slice(b"Section");
        let face_offset = bytes.len();
        bytes.extend_from_slice(&[0x0d, 4]);
        bytes.extend_from_slice(b"face");
        for reference in [4i64, -1, 5, 6, 7, -1, 8] {
            bytes.push(0x0c);
            bytes.extend_from_slice(&reference.to_le_bytes());
        }
        bytes.push(0x11);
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

    fn generated_pcurve_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0d, 6];
        bytes.extend_from_slice(b"pcurve");
        for (tag, value) in [(0x0c, -1i64), (0x04, -1), (0x0c, -1), (0x04, 0)] {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        bytes.extend_from_slice(&[0x0b, 0x0f, 0x0d, 11]);
        bytes.extend_from_slice(b"exp_par_cur");
        bytes.extend_from_slice(&[0x02, 0x7f, 0x10, 0x11]);
        bytes
    }

    fn generated_ref_pcurve_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0d, 6];
        bytes.extend_from_slice(b"pcurve");
        for (tag, value) in [(0x0c, -1i64), (0x04, -1), (0x0c, -1), (0x04, 2), (0x0c, 20)] {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        for value in [-2.0f64, 4.0] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0x11);
        bytes
    }

    fn generated_cone_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0e, 4];
        bytes.extend_from_slice(b"cone");
        bytes.extend_from_slice(&[0x0d, 7]);
        bytes.extend_from_slice(b"surface");
        for (tag, value) in [(0x0c, -1i64), (0x04, -1), (0x0c, -1)] {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        for (tag, values) in [
            (0x13, [1.0f64, 2.0, 3.0]),
            (0x14, [0.0, 0.0, 1.0]),
            (0x14, [4.0, 0.0, 0.0]),
        ] {
            bytes.push(tag);
            for value in values {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes.push(0x06);
        bytes.extend_from_slice(&0.5f64.to_le_bytes());
        bytes.extend_from_slice(&[0x0b, 0x0b]);
        for value in [-0.25f64, 0.75, 4.0] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&[0x0b; 5]);
        bytes.push(0x11);
        bytes
    }

    fn generated_sphere_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0e, 6];
        bytes.extend_from_slice(b"sphere");
        bytes.extend_from_slice(&[0x0d, 7]);
        bytes.extend_from_slice(b"surface");
        for (tag, value) in [(0x0c, -1i64), (0x04, -1), (0x0c, -1)] {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        bytes.push(0x13);
        for value in [1.0f64, 2.0, 3.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0x06);
        bytes.extend_from_slice(&(-2.5f64).to_le_bytes());
        for values in [[1.0f64, 0.0, 0.0], [0.0, 0.0, 1.0]] {
            bytes.push(0x14);
            for value in values {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes.extend_from_slice(&[0x0b; 5]);
        bytes.push(0x11);
        bytes
    }

    fn generated_torus_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0e, 5];
        bytes.extend_from_slice(b"torus");
        bytes.extend_from_slice(&[0x0d, 7]);
        bytes.extend_from_slice(b"surface");
        for (tag, value) in [(0x0c, -1i64), (0x04, -1), (0x0c, -1)] {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        for (tag, values) in [(0x13, [1.0f64, 2.0, 3.0]), (0x14, [0.0, 0.0, 1.0])] {
            bytes.push(tag);
            for value in values {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        for value in [4.0f64, -5.0] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0x14);
        for value in [1.0f64, 0.0, 0.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&[0x0b; 5]);
        bytes.push(0x11);
        bytes
    }

    fn generated_plane_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0e, 5];
        bytes.extend_from_slice(b"plane");
        bytes.extend_from_slice(&[0x0d, 7]);
        bytes.extend_from_slice(b"surface");
        for (tag, value) in [(0x0c, -1i64), (0x04, -1), (0x0c, -1)] {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        for (tag, values) in [
            (0x13, [1.0f64, 2.0, 3.0]),
            (0x14, [0.0, 0.0, 1.0]),
            (0x14, [1.0, 0.0, 0.0]),
        ] {
            bytes.push(tag);
            for value in values {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes.extend_from_slice(&[0x0b, 0x11]);
        bytes
    }

    fn generated_ellipse_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0e, 7];
        bytes.extend_from_slice(b"ellipse");
        bytes.extend_from_slice(&[0x0d, 5]);
        bytes.extend_from_slice(b"curve");
        for (tag, value) in [(0x0c, -1i64), (0x04, -1), (0x0c, -1)] {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        for (tag, values) in [
            (0x13, [1.0f64, 2.0, 3.0]),
            (0x14, [0.0, 0.0, 1.0]),
            (0x14, [4.0, 0.0, 0.0]),
        ] {
            bytes.push(tag);
            for value in values {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes.push(0x06);
        bytes.extend_from_slice(&(-0.5f64).to_le_bytes());
        bytes.push(0x11);
        bytes
    }

    fn generated_straight_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0e, 8];
        bytes.extend_from_slice(b"straight");
        bytes.extend_from_slice(&[0x0d, 5]);
        bytes.extend_from_slice(b"curve");
        for (tag, value) in [(0x0c, -1i64), (0x04, -1), (0x0c, -1)] {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        for (tag, values) in [(0x13, [1.0f64, 2.0, 3.0]), (0x14, [4.0, 5.0, 6.0])] {
            bytes.push(tag);
            for value in values {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes.push(0x11);
        bytes
    }

    fn generated_degenerate_curve_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0e, 16];
        bytes.extend_from_slice(b"degenerate_curve");
        bytes.extend_from_slice(&[0x0d, 5]);
        bytes.extend_from_slice(b"curve");
        for (tag, value) in [(0x0c, -1i64), (0x04, -1), (0x0c, -1)] {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        bytes.push(0x13);
        for value in [1.0f64, 2.0, 3.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&[0x0b, 0x0b, 0x11]);
        bytes
    }

    fn generated_point_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0d, 5];
        bytes.extend_from_slice(b"point");
        for (tag, value) in [(0x0c, -1i64), (0x04, -1), (0x0c, -1)] {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        bytes.push(0x13);
        for value in [1.0f64, 2.0, 3.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0x11);
        bytes
    }

    fn generated_edge_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0d, 4];
        bytes.extend_from_slice(b"edge");
        for (tag, value) in [(0x0c, -1i64), (0x04, -1), (0x0c, -1), (0x0c, 10)] {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        bytes.push(0x06);
        bytes.extend_from_slice(&(-2.0f64).to_le_bytes());
        bytes.push(0x0c);
        bytes.extend_from_slice(&11i64.to_le_bytes()[..ref_width.bytes()]);
        bytes.push(0x06);
        bytes.extend_from_slice(&3.0f64.to_le_bytes());
        for value in [-1i64, 12] {
            bytes.push(0x0c);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        bytes.extend_from_slice(&[0x0b, 0x07, 7]);
        bytes.extend_from_slice(b"unknown");
        bytes.push(0x11);
        bytes
    }

    fn generated_tedge_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = generated_edge_record(ref_width);
        bytes.splice(1..6, [5, b't', b'e', b'd', b'g', b'e']);
        bytes.pop();
        bytes.push(0x06);
        bytes.extend_from_slice(&0.0035f64.to_le_bytes());
        for value in [22800i64, 0] {
            bytes.push(0x04);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        bytes.push(0x11);
        bytes
    }

    fn generated_tcoedge_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0d, 7];
        bytes.extend_from_slice(b"tcoedge");
        for (tag, value) in [
            (0x0c, -1i64),
            (0x04, -1),
            (0x0c, -1),
            (0x0c, 1),
            (0x0c, 2),
            (0x0c, 3),
            (0x0c, 4),
        ] {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        bytes.push(0x0b);
        for (tag, value) in [(0x0c, 5i64), (0x04, 0), (0x0c, 6)] {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        for value in [-2.0f64, 3.0] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in [-1i64, 0, 0] {
            bytes.push(if value == -1 { 0x0c } else { 0x04 });
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        bytes.push(0x11);
        bytes
    }

    fn generated_face_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0d, 4];
        bytes.extend_from_slice(b"face");
        for (tag, value) in [
            (0x0c, -1i64),
            (0x04, -1),
            (0x0c, -1),
            (0x0c, -1),
            (0x0c, 1),
            (0x0c, 2),
            (0x04, 0),
            (0x0c, 3),
        ] {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        bytes.extend_from_slice(&[0x0b, 0x0a, 0x0b, 0x11]);
        bytes
    }

    fn generated_tvertex_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0d, 7];
        bytes.extend_from_slice(b"tvertex");
        for (tag, value) in [
            (0x0c, -1i64),
            (0x04, -1),
            (0x0c, -1),
            (0x0c, 10),
            (0x04, 1),
            (0x0c, 11),
        ] {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        // The fixture writes two `-1` sentinels, the evaluated tolerance, and
        // integer 0.
        for value in [-1.0f64, -1.0, 0.001] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0x04);
        bytes.extend_from_slice(&0i64.to_le_bytes()[..ref_width.bytes()]);
        bytes.push(0x11);
        bytes
    }

    fn generated_body_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0d, 4];
        bytes.extend_from_slice(b"body");
        for (tag, value) in [
            (0x0c, -1i64),
            (0x04, 42),
            (0x0c, -1),
            (0x0c, 1),
            (0x0c, -1),
            (0x0c, -1),
        ] {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        bytes.push(0x11);
        bytes
    }

    fn generated_transform_record() -> Vec<u8> {
        let mut bytes = vec![0x0d, 9];
        bytes.extend_from_slice(b"transform");
        for vector in [
            [1.0f64, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [2.0, 3.0, 4.0],
        ] {
            bytes.push(0x14);
            for value in vector {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes.push(0x06);
        bytes.extend_from_slice(&1.0f64.to_le_bytes());
        bytes.extend_from_slice(&[0x0b, 0x0a, 0x0b, 0x11]);
        bytes
    }

    fn generated_wire_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0d, 4];
        bytes.extend_from_slice(b"wire");
        for (tag, value) in [
            (0x0c, -1i64),
            (0x04, -1),
            (0x0c, -1),
            (0x0c, -1),
            (0x0c, 1),
            (0x0c, 2),
            (0x0c, -1),
        ] {
            bytes.push(tag);
            bytes.extend_from_slice(&value.to_le_bytes()[..ref_width.bytes()]);
        }
        bytes.extend_from_slice(&[0x0b, 0x11]);
        bytes
    }

    fn generated_rgb_attribute_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0e, 9];
        bytes.extend_from_slice(b"rgb_color");
        bytes.extend_from_slice(&[0x0e, 2]);
        bytes.extend_from_slice(b"st");
        bytes.extend_from_slice(&[0x0d, 6]);
        bytes.extend_from_slice(b"attrib");
        bytes.push(0x0c);
        bytes.extend_from_slice(&(-1i64).to_le_bytes()[..ref_width.bytes()]);
        for value in [0.1f64, 0.2, 0.3] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0x11);
        bytes
    }

    fn generated_timestamp_attribute_record(ref_width: RefWidth) -> Vec<u8> {
        let mut bytes = vec![0x0e, 13];
        bytes.extend_from_slice(b"ATTRIB_CUSTOM");
        bytes.extend_from_slice(&[0x0d, 6]);
        bytes.extend_from_slice(b"attrib");
        bytes.push(0x0c);
        bytes.extend_from_slice(&(-1i64).to_le_bytes()[..ref_width.bytes()]);
        bytes.extend_from_slice(&[0x07, 20]);
        bytes.extend_from_slice(b"Timestamp_attrib_def");
        bytes.push(0x04);
        bytes.extend_from_slice(&1i64.to_le_bytes()[..ref_width.bytes()]);
        bytes.push(0x06);
        bytes.extend_from_slice(&1_579_392_000_000_007.0f64.to_le_bytes());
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

    #[test]
    fn generated_cone_geometry_has_fixed_payload_fields_at_both_widths() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let bytes = generated_cone_record(ref_width);
            let records = frame(&bytes, 0, bytes.len(), ref_width).expect("generated cone");
            let record = &records[0];
            for (index, tag) in [
                (3usize, 0x13),
                (4, 0x14),
                (5, 0x14),
                (6, 0x06),
                (9, 0x06),
                (10, 0x06),
                (11, 0x06),
            ] {
                let (offset, _) =
                    payload_token(&bytes, record, ref_width, index).expect("cone field offset");
                assert_eq!(bytes[offset], tag);
            }
        }
    }

    #[test]
    fn generated_sphere_geometry_has_fixed_payload_fields_at_both_widths() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let bytes = generated_sphere_record(ref_width);
            let records = frame(&bytes, 0, bytes.len(), ref_width).expect("generated sphere");
            let record = &records[0];
            for (index, tag) in [(3usize, 0x13), (4, 0x06), (5, 0x14), (6, 0x14)] {
                let (offset, _) =
                    payload_token(&bytes, record, ref_width, index).expect("sphere field offset");
                assert_eq!(bytes[offset], tag);
            }
        }
    }

    #[test]
    fn generated_torus_geometry_has_fixed_payload_fields_at_both_widths() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let bytes = generated_torus_record(ref_width);
            let records = frame(&bytes, 0, bytes.len(), ref_width).expect("generated torus");
            let record = &records[0];
            for (index, tag) in [(3usize, 0x13), (4, 0x14), (5, 0x06), (6, 0x06), (7, 0x14)] {
                let (offset, _) =
                    payload_token(&bytes, record, ref_width, index).expect("torus field offset");
                assert_eq!(bytes[offset], tag);
            }
        }
    }

    #[test]
    fn generated_plane_geometry_has_fixed_payload_fields_at_both_widths() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let bytes = generated_plane_record(ref_width);
            let records = frame(&bytes, 0, bytes.len(), ref_width).expect("generated plane");
            let record = &records[0];
            for (index, tag) in [(3usize, 0x13), (4, 0x14), (5, 0x14)] {
                let (offset, _) =
                    payload_token(&bytes, record, ref_width, index).expect("plane field offset");
                assert_eq!(bytes[offset], tag);
            }
        }
    }

    #[test]
    fn generated_ellipse_geometry_has_fixed_payload_fields_at_both_widths() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let bytes = generated_ellipse_record(ref_width);
            let records = frame(&bytes, 0, bytes.len(), ref_width).expect("generated ellipse");
            let record = &records[0];
            for (index, tag) in [(3usize, 0x13), (4, 0x14), (5, 0x14), (6, 0x06)] {
                let (offset, _) =
                    payload_token(&bytes, record, ref_width, index).expect("ellipse field offset");
                assert_eq!(bytes[offset], tag);
            }
        }
    }

    #[test]
    fn generated_straight_geometry_has_fixed_payload_fields_at_both_widths() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let bytes = generated_straight_record(ref_width);
            let records = frame(&bytes, 0, bytes.len(), ref_width).expect("generated straight");
            let record = &records[0];
            for (index, tag) in [(3usize, 0x13), (4, 0x14)] {
                let (offset, _) =
                    payload_token(&bytes, record, ref_width, index).expect("straight field offset");
                assert_eq!(bytes[offset], tag);
            }
        }
    }

    #[test]
    fn generated_degenerate_curve_has_fixed_point_field_at_both_widths() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let bytes = generated_degenerate_curve_record(ref_width);
            let records =
                frame(&bytes, 0, bytes.len(), ref_width).expect("generated degenerate curve");
            let record = &records[0];
            let (offset, _) =
                payload_token(&bytes, record, ref_width, 3).expect("degenerate point offset");
            assert_eq!(bytes[offset], 0x13);
        }
    }

    #[test]
    fn generated_point_has_fixed_position_field_at_both_widths() {
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let bytes = generated_point_record(ref_width);
            let records = frame(&bytes, 0, bytes.len(), ref_width).expect("generated point");
            let record = &records[0];
            let (offset, _) =
                payload_token(&bytes, record, ref_width, 3).expect("point position offset");
            assert_eq!(bytes[offset], 0x13);
        }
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
        for ref_width in [RefWidth::Four, RefWidth::Eight] {
            let bytes = generated_tvertex_record(ref_width);
            let records =
                frame(&bytes, 0, bytes.len(), ref_width).expect("generated tolerant vertex");
            let record = &records[0];
            for (index, tag) in [
                (3usize, 0x0c),
                (4, 0x04),
                (5, 0x0c),
                (6, 0x06),
                (7, 0x06),
                (8, 0x06),
                (9, 0x04),
            ] {
                let (offset, _) = payload_token(&bytes, record, ref_width, index)
                    .expect("tolerant vertex metadata field");
                assert_eq!(bytes[offset], tag);
            }
        }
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
                eof_terminates_final_record: false,
                intern_names,
            },
        )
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

    fn base_record(name: &str, tokens: Vec<Token>) -> Record {
        Record {
            index: 0,
            name: name.to_owned(),
            tokens: tokens.into(),
            offset: 0,
            len: 0,
        }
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
            base_record(name, tokens)
        };
        let attribute = base_record(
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
            base_record("point", vec![reference(-1), Token::Long(7), reference(-1)]),
        ];
        let removed = super::normalize_extended_base(&mut records, Some(3300));
        assert_eq!(
            removed,
            super::ExtendedBaseRemoval {
                base_integers: 2,
                body_integers: 1,
                base_deviations: 2,
                body_deviations: 1,
            }
        );
        assert!(!removed.is_empty());
        assert!(removed.deviates());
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
    fn extended_base_constants_are_removed_without_a_deviation() {
        let mut records = vec![
            base_record(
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
            base_record(
                "face",
                vec![
                    Token::Ref(-1),
                    Token::Long(6),
                    Token::Long(super::EXTENDED_BASE_INTEGER),
                    Token::Ref(-1),
                ],
            ),
        ];
        let removed = super::normalize_extended_base(&mut records, Some(3300));
        assert_eq!(removed.base_integers, 2);
        assert_eq!(removed.body_integers, 1);
        assert!(!removed.is_empty());
        assert!(!removed.deviates());
        assert_eq!(records[0].tokens.len(), 4);
        assert_eq!(records[1].tokens.len(), 3);
    }

    #[test]
    fn extended_base_normalization_leaves_other_save_formats_alone() {
        let record = base_record(
            "body",
            vec![
                Token::Ref(-1),
                Token::Long(5),
                Token::Long(77),
                Token::Ref(-1),
            ],
        );
        for save_format in [None, Some(700), Some(10_000)] {
            let mut records = vec![record.clone()];
            let removed = super::normalize_extended_base(&mut records, save_format);
            assert!(removed.is_empty(), "{save_format:?}");
            assert_eq!(records[0].tokens, record.tokens);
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
    fn frame_history_parallel_matches_serial_and_refuses_identically() {
        let mut bytes = Vec::with_capacity(700 * 1024);
        let mut count = 0_usize;
        while bytes.len() < 600 * 1024 {
            // Alternate plain records and records with a nested subtype scope.
            bytes.extend_from_slice(b"\x0d\x04face\x04");
            bytes.extend_from_slice(&(i32::try_from(count).unwrap_or(0)).to_le_bytes());
            if count.is_multiple_of(7) {
                bytes.extend_from_slice(b"\x0f\x0f\x0d\x01s\x10\x10");
            }
            bytes.extend_from_slice(b"\x07\x05hello\x11");
            count += 1;
        }
        let body_end = bytes.len();
        bytes.extend_from_slice(b"\x0d\x0bdelta_state\x04\x01\x00\x00\x00\x11");

        let arena_par = DecodeArena::new();
        let (ctx_par, _) =
            DecodeContext::from_root_bytes(&bytes, &arena_par, &DecodePolicy::service())
                .expect("stream fits policy");
        let par = frame_history_stream(&ctx_par, &bytes, 0, bytes.len(), RefWidth::Four, None)
            .expect("parallel frame_history succeeds");

        let arena_ser = DecodeArena::new();
        let (ctx_ser, _) =
            DecodeContext::from_root_bytes(&bytes, &arena_ser, &DecodePolicy::service())
                .expect("stream fits policy");
        let mut admitted = 0_u64;
        let (ser, _) = super::frame_chunk_wide::<false>(
            &ctx_ser,
            &bytes,
            0,
            bytes.len(),
            super::FrameMode {
                eof_terminates_final_record: true,
                intern_names: false,
            },
            &mut admitted,
        )
        .expect("serial frame_chunk_wide succeeds");

        assert_eq!(par.len(), count);
        assert_eq!(ser.len(), count);
        assert_eq!(par.last().map(|r| r.offset + r.len), Some(body_end));
        for (a, b) in par.iter().zip(&ser) {
            assert_eq!(a.index, b.index);
            assert_eq!(a.name, b.name);
            assert_eq!(a.offset, b.offset);
            assert_eq!(a.len, b.len);
            assert_eq!(a.tokens.as_slice(), b.tokens.as_slice());
        }

        // Entity and recursion limits refuse identically to serial framing.
        let arena_ent = DecodeArena::new();
        let mut policy_ent = DecodePolicy::service();
        policy_ent.limits.max_entities = 10;
        let (ctx_ent, _) = DecodeContext::from_root_bytes(&bytes, &arena_ent, &policy_ent)
            .expect("stream fits input limit");
        let err_ent = frame_history_stream(&ctx_ent, &bytes, 0, bytes.len(), RefWidth::Four, None)
            .expect_err("entity cap must refuse");
        let StreamFailure::Resource(limit_ent) = err_ent else {
            panic!("expected entity resource refusal, got {err_ent:?}");
        };
        assert_eq!(limit_ent.dimension, ResourceDimension::Entities);

        let arena_dep = DecodeArena::new();
        let mut policy_dep = DecodePolicy::service();
        policy_dep.limits.max_recursion_depth = 1;
        let (ctx_dep, _) = DecodeContext::from_root_bytes(&bytes, &arena_dep, &policy_dep)
            .expect("stream fits input limit");
        let err_dep = frame_history_stream(&ctx_dep, &bytes, 0, bytes.len(), RefWidth::Four, None)
            .expect_err("depth cap must refuse");
        let StreamFailure::Resource(limit_dep) = err_dep else {
            panic!("expected depth resource refusal, got {err_dep:?}");
        };
        assert_eq!(limit_dep.dimension, ResourceDimension::RecursionDepth);
    }
}
