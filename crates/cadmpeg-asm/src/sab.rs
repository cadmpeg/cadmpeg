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

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use crate::kernel_header::{BinaryHeader, KernelFamily, RefWidth};
use crate::stream_error::{StreamError, StreamFailure, StreamFormat};
use crate::units::tolerance_length;
use cadmpeg_core::decode::{DecodeContext, DepthGuard, View};
use cadmpeg_core::CodecError;
use std::borrow::{Borrow, Cow};
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::{Deref, Range};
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Boundary {
    History,
    End,
    Unread,
}

impl Boundary {
    pub(crate) fn of<W: AsRef<[u8]>>(parts: &[W]) -> Option<Self> {
        let named = |name: &str| match parts {
            [whole] => whole.as_ref() == name.as_bytes(),
            words => words
                .iter()
                .map(AsRef::as_ref)
                .eq(name.split('-').map(str::as_bytes)),
        };
        let families = KernelFamily::BOTH;
        if parts.first()?.as_ref() == b"delta_state"
            || families
                .iter()
                .any(|family| named(family.history_preamble()))
        {
            Some(Self::History)
        } else {
            families
                .iter()
                .any(|family| named(family.end_record()))
                .then_some(Self::End)
        }
    }
}

const BOUNDARY_WORDS: usize = 5;

fn skip_string_token(bytes: &[u8], pos: usize, ref_width: RefWidth) -> Option<usize> {
    let p = pos.checked_add(1)?;
    let (header, len) = match *bytes.get(pos)? {
        0x07 => (1, usize::from(*bytes.get(p)?)),
        0x08 => (2, usize::from(View::u16_le_at(bytes, p)?)),
        0x09 | 0x12 => {
            let int_bytes = match ref_width {
                RefWidth::Four => 4,
                RefWidth::Eight => 8,
            };
            let len = usize::try_from(int_le_at(bytes, p, ref_width)?).ok()?;
            (int_bytes, len)
        }
        _ => return None,
    };
    let end = p.checked_add(header)?.checked_add(len)?;
    (end <= bytes.len()).then_some(end)
}

pub(crate) fn walk_record_headers(
    bytes: &[u8],
    start: usize,
    ref_width: RefWidth,
    interned_names: bool,
    mut on_name: impl FnMut(usize, Option<usize>, &[&[u8]]) -> bool,
) -> Option<()> {
    let mut pos = start;
    let mut prev_terminator: Option<usize> = None;
    let mut names = NameTable {
        enabled: interned_names,
        entries: crate::fast_hash::FastMap::default(),
    };
    while pos < bytes.len() {
        let rec_start = pos;
        let mut words: [&[u8]; BOUNDARY_WORDS] = [&[]; BOUNDARY_WORDS];
        let mut word_count = 0usize;
        let mut name_done = false;
        let mut depth = 0usize;
        loop {
            if let Some(next) = skip_string_token(bytes, pos, ref_width) {
                name_done = true;
                pos = next;
                continue;
            }
            let (lexed, next) = lex(bytes, pos, ref_width).ok()?;
            pos = next;
            let last_word = matches!(lexed, Lexed::Ident(_));
            match lexed {
                Lexed::SubIdent(word) | Lexed::Ident(word) if !name_done => {
                    let part = names.resolve(word, word.offset).ok()?;
                    if let Some(slot) = words.get_mut(word_count) {
                        *slot = part.as_bytes();
                    }
                    word_count = word_count.checked_add(1)?;
                    if last_word {
                        name_done = true;
                        let chain = words.get(..word_count).unwrap_or_default();
                        if on_name(rec_start, prev_terminator, chain) {
                            return Some(());
                        }
                    }
                }
                Lexed::SubIdent(word) | Lexed::Ident(word) => {
                    if names.enabled {
                        names.resolve(word, word.offset).ok()?;
                    }
                }
                Lexed::Terminator if depth == 0 => {
                    prev_terminator = next.checked_sub(1);
                    break;
                }
                Lexed::Terminator => return None,
                payload => {
                    name_done = true;
                    match payload {
                        Lexed::Value(Token::SubtypeOpen) => depth = depth.checked_add(1)?,
                        Lexed::Value(Token::SubtypeClose) => depth = depth.checked_sub(1)?,
                        _ => {}
                    }
                }
            }
        }
    }
    Some(())
}

pub(crate) fn scan_history_boundary(
    bytes: &[u8],
    start: usize,
    ref_width: RefWidth,
    interned_names: bool,
) -> Option<usize> {
    let mut found = None;
    walk_record_headers(
        bytes,
        start,
        ref_width,
        interned_names,
        |rec_start, _, chain| {
            if Boundary::of(chain) == Some(Boundary::History) {
                found = Some(rec_start);
                return true;
            }
            false
        },
    )?;
    found
}

pub(crate) fn history_section_chain(parts: &[&str]) -> bool {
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
    #[inline]
    fn intern_with<T: AsRef<str>>(value: T, own: impl FnOnce(T) -> Box<str>) -> Self {
        if let Some(static_str) = static_ident_bytes(value.as_ref().as_bytes()) {
            Self(SymInner::Static(static_str))
        } else {
            Self(SymInner::Owned(own(value)))
        }
    }

    /// Intern `s` against the static ASM/ACIS identifier table or box it.
    #[must_use]
    pub fn intern(s: &str) -> Self {
        Self::intern_with(s, Box::from)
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

fn static_ident_bytes(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        b"nubs" => Some("nubs"),
        b"nurbs" => Some("nurbs"),
        b"ref" => Some("ref"),
        b"full" => Some("full"),
        b"summary" => Some("summary"),
        b"forward" => Some("forward"),
        b"reversed" => Some("reversed"),
        b"forward_v" => Some("forward_v"),
        b"reversed_v" => Some("reversed_v"),
        b"forward_u" => Some("forward_u"),
        b"reversed_u" => Some("reversed_u"),
        b"single" => Some("single"),
        b"double" => Some("double"),
        b"unknown" => Some("unknown"),
        b"in" => Some("in"),
        b"out" => Some("out"),
        b"both" => Some("both"),
        b"free" => Some("free"),
        b"connected" => Some("connected"),
        b"unconnected" => Some("unconnected"),
        b"open" => Some("open"),
        b"closed" => Some("closed"),
        b"open_u" => Some("open_u"),
        b"open_v" => Some("open_v"),
        b"closed_u" => Some("closed_u"),
        b"closed_v" => Some("closed_v"),
        b"periodic" => Some("periodic"),
        b"periodic_u" => Some("periodic_u"),
        b"periodic_v" => Some("periodic_v"),
        b"non_periodic" => Some("non_periodic"),
        b"singular_u" => Some("singular_u"),
        b"singular_v" => Some("singular_v"),
        b"non_singular" => Some("non_singular"),
        b"null_bs" => Some("null_bs"),
        b"nullbs" => Some("nullbs"),
        b"nil" => Some("nil"),
        b"null" => Some("null"),
        b"none" => Some("none"),
        b"T" => Some("T"),
        b"F" => Some("F"),
        b"I" => Some("I"),
        b"true" => Some("true"),
        b"false" => Some("false"),
        b"exactcur" => Some("exactcur"),
        b"exact_int_cur" => Some("exact_int_cur"),
        b"intcur" => Some("intcur"),
        b"lawintcur" => Some("lawintcur"),
        b"law_int_cur" => Some("law_int_cur"),
        b"parcur" => Some("parcur"),
        b"par_int_cur" => Some("par_int_cur"),
        b"projcur" => Some("projcur"),
        b"proj_int_cur" => Some("proj_int_cur"),
        b"compcur" => Some("compcur"),
        b"comp_int_cur" => Some("comp_int_cur"),
        b"surfintcur" => Some("surfintcur"),
        b"surf_int_cur" => Some("surf_int_cur"),
        b"int_int_cur" => Some("int_int_cur"),
        b"ss_int_cur" => Some("ss_int_cur"),
        b"subset_int_cur" => Some("subset_int_cur"),
        b"subsetintcur" => Some("subsetintcur"),
        b"blend_int_cur" => Some("blend_int_cur"),
        b"bldcur" => Some("bldcur"),
        b"spring_int_cur" => Some("spring_int_cur"),
        b"blndsprngcur" => Some("blndsprngcur"),
        b"off_int_cur" => Some("off_int_cur"),
        b"offintcur" => Some("offintcur"),
        b"offset_int_cur" => Some("offset_int_cur"),
        b"offsetintcur" => Some("offsetintcur"),
        b"off_surf_int_cur" => Some("off_surf_int_cur"),
        b"offsurfintcur" => Some("offsurfintcur"),
        b"para_silh_int_cur" => Some("para_silh_int_cur"),
        b"parasil" => Some("parasil"),
        b"skin_int_cur" => Some("skin_int_cur"),
        b"d5c2_cur" => Some("d5c2_cur"),
        b"surfcur" => Some("surfcur"),
        b"exp_par_cur" => Some("exp_par_cur"),
        b"exppc" => Some("exppc"),
        b"pcur" => Some("pcur"),
        b"spl_sur" => Some("spl_sur"),
        b"rot_sur" => Some("rot_sur"),
        b"rot_spl_sur" => Some("rot_spl_sur"),
        b"skin_sur" => Some("skin_sur"),
        b"skin_spl_sur" => Some("skin_spl_sur"),
        b"sweep_sur" => Some("sweep_sur"),
        b"sweep_spl_sur" => Some("sweep_spl_sur"),
        b"offset_sur" => Some("offset_sur"),
        b"off_spl_sur" => Some("off_spl_sur"),
        b"blend_sur" => Some("blend_sur"),
        b"var_blend_spl_sur" => Some("var_blend_spl_sur"),
        b"rb_blend_spl_sur" => Some("rb_blend_spl_sur"),
        b"chamfer_spl_sur" => Some("chamfer_spl_sur"),
        b"loft_spl_sur" => Some("loft_spl_sur"),
        b"net_spl_sur" => Some("net_spl_sur"),
        b"pipe_sur" => Some("pipe_sur"),
        b"pipe_spl_sur" => Some("pipe_spl_sur"),
        b"cone" => Some("cone"),
        b"plane" => Some("plane"),
        b"sphere" => Some("sphere"),
        b"torus" => Some("torus"),
        b"straight" => Some("straight"),
        b"ellipse" => Some("ellipse"),
        b"helix" => Some("helix"),
        b"helix_cur" => Some("helix_cur"),
        b"helix_int_cur" => Some("helix_int_cur"),
        b"bs2" => Some("bs2"),
        b"bs3" => Some("bs3"),
        b"same" => Some("same"),
        b"opposite" => Some("opposite"),
        b"positive" => Some("positive"),
        b"negative" => Some("negative"),
        b"approx" => Some("approx"),
        b"exact" => Some("exact"),
        b"manifold" => Some("manifold"),
        b"non_manifold" => Some("non_manifold"),
        b"solid" => Some("solid"),
        b"sheet" => Some("sheet"),
        b"body" => Some("body"),
        b"lump" => Some("lump"),
        b"shell" => Some("shell"),
        b"subshell" => Some("subshell"),
        b"face" => Some("face"),
        b"loop" => Some("loop"),
        b"wire" => Some("wire"),
        b"coedge" => Some("coedge"),
        b"edge" => Some("edge"),
        b"vertex" => Some("vertex"),
        b"point" => Some("point"),
        b"transform" => Some("transform"),
        b"wcs" => Some("wcs"),
        b"eyepoint" => Some("eyepoint"),
        b"curve" => Some("curve"),
        b"surface" => Some("surface"),
        b"attrib" => Some("attrib"),
        b"entity" => Some("entity"),
        b"copy" => Some("copy"),
        b"merge" => Some("merge"),
        b"split" => Some("split"),
        b"delete" => Some("delete"),
        b"create" => Some("create"),
        b"modify" => Some("modify"),
        b"delta" => Some("delta"),
        b"state" => Some("state"),
        b"history" => Some("history"),
        b"default" => Some("default"),
        b"all" => Some("all"),
        b"any" => Some("any"),
        b"u" => Some("u"),
        b"v" => Some("v"),
        b"interior" => Some("interior"),
        b"exterior" => Some("exterior"),
        b"coincident" => Some("coincident"),
        b"tangent" => Some("tangent"),
        b"normal" => Some("normal"),
        b"null_surface" => Some("null_surface"),
        b"null_curve" => Some("null_curve"),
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
        Self::intern_with(value, String::into_boxed_str)
    }
}

impl From<Box<str>> for SymStr {
    #[inline]
    fn from(value: Box<str>) -> Self {
        Self::intern_with(value, std::convert::identity)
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
        Self::summary(
            tokens
                .iter()
                .fold(0, |flags, token| flags | Self::flags_of(token)),
        )
    }

    #[inline]
    pub(crate) fn flags_of(token: &Token) -> u8 {
        match token {
            Token::SubtypeOpen => Self::FLAG_HAS_SUBTYPE_OPEN,
            Token::Ident(name) if name == "nubs" || name == "nurbs" => {
                Self::FLAG_HAS_PAYLOAD_IDENT | Self::FLAG_HAS_BSPLINE_MARKER
            }
            Token::Ident(_) | Token::SubIdent(_) => Self::FLAG_HAS_PAYLOAD_IDENT,
            Token::Ref(0..) => Self::FLAG_HAS_REF,
            _ => 0,
        }
    }

    /// The summary of the flags that the tokens of a slice give together.
    pub(crate) const fn summary(flags: u8) -> u8 {
        if flags & Self::FLAG_HAS_PAYLOAD_IDENT == 0 {
            flags | Self::FLAG_FLAT_CHUNKS
        } else {
            flags
        }
    }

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
        self.name.split('-').next().unwrap_or(&self.name)
    }

    /// Whether the record is an attribute.
    #[inline]
    #[must_use]
    pub fn is_attribute(&self) -> bool {
        is_attribute_name(&self.name)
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

/// Whether a record name is an attribute's: the last component, the base
/// class, is `attrib`.
#[inline]
#[must_use]
pub fn is_attribute_name(name: &str) -> bool {
    name.strip_suffix("attrib")
        .is_some_and(|derived| derived.is_empty() || derived.ends_with('-'))
}

/// Layout of an attribute record's entity base.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AttributeBase {
    /// `reserved, marker, next, previous, owner`.
    Current,
    /// `reserved, next, previous, owner`.
    Legacy,
    /// `next` first, without owner: the form that early cadmpeg versions wrote.
    Compact,
}

impl AttributeBase {
    /// Chunk index of the next attribute of the chain.
    #[must_use]
    pub const fn next_chunk(self) -> usize {
        match self {
            Self::Current => 2,
            Self::Legacy => 1,
            Self::Compact => 0,
        }
    }

    /// Chunk index of the owner, where the layout has one.
    #[must_use]
    pub const fn owner_chunk(self) -> Option<usize> {
        match self {
            Self::Current => Some(4),
            Self::Legacy => Some(3),
            Self::Compact => None,
        }
    }

    /// Chunk index of the first field of the derived class.
    #[must_use]
    pub const fn payload_chunk(self) -> usize {
        match self {
            Self::Current => 5,
            Self::Legacy => 4,
            Self::Compact => 1,
        }
    }

    pub(crate) fn classify(head: [ChunkClass; 5]) -> Option<Self> {
        use ChunkClass::{Integer, Ref};
        match head {
            [Ref, Integer, Ref, Ref, Ref] => Some(Self::Current),
            [Ref, Ref, Ref, Ref, _] => Some(Self::Legacy),
            [Ref, ..] => Some(Self::Compact),
            _ => None,
        }
    }

    /// The layout of an attribute record.
    #[must_use]
    pub fn of(record: &Record) -> Option<Self> {
        let mut head = [ChunkClass::Absent; 5];
        for (class, token) in head.iter_mut().zip(record.chunks()) {
            *class = ChunkClass::of(token);
        }
        Self::classify(head)
    }
}

/// Kind of one leading chunk, for attribute layout classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChunkClass {
    Absent,
    Ref,
    Integer,
    Other,
}

impl ChunkClass {
    pub(crate) fn of(token: &Token) -> Self {
        match token {
            Token::Ref(_) => Self::Ref,
            Token::Char(_)
            | Token::Short(_)
            | Token::Long(_)
            | Token::Enum(_)
            | Token::Int64(_) => Self::Integer,
            _ => Self::Other,
        }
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
) -> Option<Range<usize>> {
    let (opening, Token::SubtypeOpen) = payload_token(bytes, record, ref_width, token_index)?
    else {
        return None;
    };
    let limit = record.offset.checked_add(record.len)?;
    let bytes = bytes.get(..limit)?;
    let (_, name) = lex(bytes, opening, ref_width).ok()?;
    let (Lexed::Ident(name) | Lexed::SubIdent(name), start) = lex(bytes, name, ref_width).ok()?
    else {
        return None;
    };
    if name.text().ok()? != expected {
        return None;
    }
    let mut pos = start;
    let mut depth = 1usize;
    while pos < limit {
        let (nested, next) = lex(bytes, pos, ref_width).ok()?;
        match nested {
            Lexed::Value(Token::SubtypeOpen) => depth = depth.checked_add(1)?,
            Lexed::Value(Token::SubtypeClose) => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(start..pos);
                }
            }
            Lexed::Terminator => return None,
            _ => {}
        }
        pos = next;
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
                payload_index = payload_index.checked_add(1)?;
            }
            Lexed::Str(value) => {
                name_done = true;
                if payload_index == token_index {
                    return Some((token_offset, Token::Str(value.into_owned())));
                }
                payload_index = payload_index.checked_add(1)?;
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
    offset: usize,
    tag: u8,
}

impl<'a> RawIdent<'a> {
    fn utf8(&self, bytes: &'a [u8]) -> Result<&'a str, StreamError> {
        std::str::from_utf8(bytes).map_err(|error| StreamError {
            format: StreamFormat::Binary,
            offset: match self.offset.checked_add(error.valid_up_to()) {
                Some(offset) => offset,
                None => usize::MAX,
            },
            reason: format!("payload for tag {:#04x} is not valid UTF-8", self.tag),
        })
    }

    pub(crate) fn text(&self) -> Result<&'a str, StreamError> {
        self.utf8(self.bytes)
    }

    fn interned(&self) -> Result<Option<(&'a str, u32)>, StreamError> {
        let Some(split) = self.bytes.len().checked_sub(5) else {
            return Ok(None);
        };
        if self.bytes.get(split) != Some(&b'%') {
            return Ok(None);
        }
        let Some(index) = split
            .checked_add(1)
            .and_then(|at| View::u32_le_at(self.bytes, at))
        else {
            return Ok(None);
        };
        let Some(name_bytes) = self.bytes.get(..split) else {
            return Ok(None);
        };
        Ok(Some((self.utf8(name_bytes)?, index)))
    }
}

/// One byte of Windows-1252 as a char (0x80-0x9F the code page's own letters, the rest Latin-1).
fn windows_1252(byte: u8) -> char {
    cadmpeg_core::text::windows_1252_defined(byte).unwrap_or(char::from(byte))
}

pub(crate) const TERMINATOR_TAG: u8 = 0x11;

/// The offset after the record terminator at `at`, or `at` where there is none.
pub(crate) fn past_terminator(bytes: &[u8], at: usize) -> usize {
    if bytes.get(at) == Some(&TERMINATOR_TAG) {
        match at.checked_add(1) {
            Some(next) => next,
            None => at,
        }
    } else {
        at
    }
}

/// The chunks that can hold the tolerance of a `tvertex` or `tedge` record.
pub(crate) const TOLERANCE_CHUNKS: [usize; 4] = [5, 8, 10, 11];

/// The evaluated tolerance of a `tvertex` record in stored units. `double_at`
/// gives the double of a chunk, and `long_fifth` states that chunk 4 is a long.
pub(crate) fn vertex_tolerance(
    long_fifth: bool,
    double_at: impl Fn(usize) -> Option<f64>,
) -> Option<f64> {
    double_at(if long_fifth { 8 } else { 5 })
}

/// The tolerance of a `tedge` record in stored units.
pub(crate) fn edge_tolerance(double_at: impl Fn(usize) -> Option<f64>) -> Option<f64> {
    double_at(10).or_else(|| double_at(11))
}

/// Whether the stored tolerance of a vertex is neither a length nor unset.
pub(crate) fn is_invalid_vertex_tolerance(stored: f64) -> bool {
    stored != -1.0 && tolerance_length(stored).is_none()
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
    if untagged_naming_block_at(bytes, pos) {
        pos.checked_add(crate::layout::acis_untagged_naming_block::LEN)
    } else {
        None
    }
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

#[cold]
#[inline(never)]
fn lex_eof_err(offset: usize) -> StreamError {
    StreamError {
        format: StreamFormat::Binary,
        offset,
        reason: "end of stream".to_string(),
    }
}

#[cold]
#[inline(never)]
fn lex_overflow_err(offset: usize) -> StreamError {
    StreamError {
        format: StreamFormat::Binary,
        offset,
        reason: "token offset overflow".to_string(),
    }
}

#[cold]
#[inline(never)]
fn lex_truncated_err(offset: usize, tag: u8) -> StreamError {
    StreamError {
        format: StreamFormat::Binary,
        offset,
        reason: format!("truncated payload for tag {tag:#04x}"),
    }
}

#[cold]
#[inline(never)]
fn lex_reason_err(offset: usize, reason: &str) -> StreamError {
    StreamError {
        format: StreamFormat::Binary,
        offset,
        reason: reason.to_string(),
    }
}

#[cold]
#[inline(never)]
fn lex_unknown_tag_err(offset: usize, tag: u8) -> StreamError {
    StreamError {
        format: StreamFormat::Binary,
        offset,
        reason: format!("unrecognized tag {tag:#04x}"),
    }
}

#[cold]
#[inline(never)]
fn lex_windows_1252_string(slice: &[u8]) -> Cow<'_, str> {
    Cow::Owned(slice.iter().map(|byte| windows_1252(*byte)).collect())
}

#[inline]
fn lex_payload_str(
    bytes: &[u8],
    pos: usize,
    tag: u8,
    start: usize,
    len: usize,
) -> Result<Cow<'_, str>, StreamError> {
    let Some(end) = start.checked_add(len) else {
        return Err(lex_truncated_err(pos, tag));
    };
    let Some(slice) = bytes.get(start..end) else {
        return Err(lex_truncated_err(pos, tag));
    };
    // payload strings: UTF-8, else Windows-1252 - one appearance name ("Grün - poliert", "Türkis") written in the
    // Windows code page dropped the whole Inventor part; identifiers stay strict
    if let Ok(text) = std::str::from_utf8(slice) {
        return Ok(Cow::Borrowed(text));
    }
    Ok(lex_windows_1252_string(slice))
}

#[inline]
fn read_int_rest<const WIDE: bool>(rest: &[u8]) -> Option<(i64, usize)> {
    if WIDE {
        let (chunk, _) = rest.split_first_chunk::<8>()?;
        Some((View::i64_le_at(chunk.as_slice(), 0)?, 8))
    } else {
        let (chunk, _) = rest.split_first_chunk::<4>()?;
        Some((i64::from(View::i32_le_at(chunk.as_slice(), 0)?), 4))
    }
}

#[inline]
fn read_f64_rest(rest: &[u8]) -> Option<f64> {
    let (chunk, _) = rest.split_first_chunk::<8>()?;
    View::f64_le_at(chunk.as_slice(), 0)
}

#[inline]
fn read_f64s_le_from(chunk: &[u8; 24]) -> Option<[f64; 3]> {
    View::f64s_le_at(chunk.as_slice(), 0)
}

#[inline]
pub(crate) fn lex_fast<const WIDE: bool>(
    bytes: &[u8],
    pos: usize,
) -> Result<(Lexed<'_>, usize), StreamError> {
    let Some(&[first, ref first_rest @ ..]) = bytes.get(pos..) else {
        return Err(lex_eof_err(pos));
    };
    let (tag, rest, pos) = if first == 0x00 {
        if let Some(next_pos) = skip_untagged_naming_block(bytes, pos) {
            let Some(&[next_tag, ref next_rest @ ..]) = bytes.get(next_pos..) else {
                return Err(lex_eof_err(next_pos));
            };
            (next_tag, next_rest, next_pos)
        } else {
            (first, first_rest, pos)
        }
    } else {
        (first, first_rest, pos)
    };
    let Some(p) = pos.checked_add(1) else {
        return Err(lex_overflow_err(pos));
    };
    // Hoist the four dominant SAB tags to avoid building error closures or
    // touching the wide switch on the hottest tokens.
    match tag {
        TERMINATOR_TAG => Ok((Lexed::Terminator, p)),
        0x0c => {
            let Some((v, n)) = read_int_rest::<WIDE>(rest) else {
                return Err(lex_truncated_err(pos, tag));
            };
            let Some(end) = p.checked_add(n) else {
                return Err(lex_overflow_err(pos));
            };
            Ok((Lexed::Value(Token::Ref(v)), end))
        }
        0x04 => {
            let Some((v, n)) = read_int_rest::<WIDE>(rest) else {
                return Err(lex_truncated_err(pos, tag));
            };
            let Some(end) = p.checked_add(n) else {
                return Err(lex_overflow_err(pos));
            };
            Ok((Lexed::Value(Token::Long(v)), end))
        }
        0x06 => {
            let Some(v) = read_f64_rest(rest) else {
                return Err(lex_truncated_err(pos, tag));
            };
            let Some(end) = p.checked_add(8) else {
                return Err(lex_overflow_err(pos));
            };
            Ok((Lexed::Value(Token::Double(v)), end))
        }
        _ => lex_fast_rest::<WIDE>(bytes, pos, p, tag, rest),
    }
}

fn lex_fast_rest<'a, const WIDE: bool>(
    bytes: &'a [u8],
    pos: usize,
    p: usize,
    tag: u8,
    rest: &'a [u8],
) -> Result<(Lexed<'a>, usize), StreamError> {
    let identifier = |start: usize, len: usize| -> Result<RawIdent<'_>, StreamError> {
        let end = start
            .checked_add(len)
            .ok_or_else(|| lex_truncated_err(pos, tag))?;
        let slice = bytes
            .get(start..end)
            .ok_or_else(|| lex_truncated_err(pos, tag))?;
        Ok(RawIdent {
            bytes: slice,
            offset: start,
            tag,
        })
    };
    let out = match tag {
        0x02 => {
            let Some((&b, _)) = rest.split_first() else {
                return Err(lex_truncated_err(pos, tag));
            };
            (
                Lexed::Value(Token::Char(b)),
                p.checked_add(1).ok_or_else(|| lex_overflow_err(pos))?,
            )
        }
        0x03 => {
            let Some((chunk, _)) = rest.split_first_chunk::<2>() else {
                return Err(lex_truncated_err(pos, tag));
            };
            let v =
                View::i16_le_at(chunk.as_slice(), 0).ok_or_else(|| lex_truncated_err(pos, tag))?;
            (
                Lexed::Value(Token::Short(v)),
                p.checked_add(2).ok_or_else(|| lex_overflow_err(pos))?,
            )
        }
        0x05 => {
            let Some((chunk, _)) = rest.split_first_chunk::<4>() else {
                return Err(lex_truncated_err(pos, tag));
            };
            let v =
                View::f32_le_at(chunk.as_slice(), 0).ok_or_else(|| lex_truncated_err(pos, tag))?;
            (
                Lexed::Value(Token::Float(v)),
                p.checked_add(4).ok_or_else(|| lex_overflow_err(pos))?,
            )
        }
        0x07 => {
            let Some((&len_b, _)) = rest.split_first() else {
                return Err(lex_truncated_err(pos, tag));
            };
            let len = usize::from(len_b);
            let start = p.checked_add(1).ok_or_else(|| lex_overflow_err(pos))?;
            (
                Lexed::Str(lex_payload_str(bytes, pos, tag, start, len)?),
                start
                    .checked_add(len)
                    .ok_or_else(|| lex_overflow_err(pos))?,
            )
        }
        0x08 => {
            let Some((chunk, _)) = rest.split_first_chunk::<2>() else {
                return Err(lex_truncated_err(pos, tag));
            };
            let len = usize::from(
                View::u16_le_at(chunk.as_slice(), 0).ok_or_else(|| lex_truncated_err(pos, tag))?,
            );
            let start = p.checked_add(2).ok_or_else(|| lex_overflow_err(pos))?;
            (
                Lexed::Str(lex_payload_str(bytes, pos, tag, start, len)?),
                start
                    .checked_add(len)
                    .ok_or_else(|| lex_overflow_err(pos))?,
            )
        }
        0x09 | 0x12 => {
            let Some((len, int_bytes)) = read_int_rest::<WIDE>(rest) else {
                return Err(lex_truncated_err(pos, tag));
            };
            let len =
                usize::try_from(len).map_err(|_| lex_reason_err(pos, "negative string length"))?;
            let start = p
                .checked_add(int_bytes)
                .ok_or_else(|| lex_overflow_err(pos))?;
            (
                Lexed::Str(lex_payload_str(bytes, pos, tag, start, len)?),
                start
                    .checked_add(len)
                    .ok_or_else(|| lex_overflow_err(pos))?,
            )
        }
        0x0a => (Lexed::Value(Token::True), p),
        0x0b => (Lexed::Value(Token::False), p),
        0x0d => {
            let Some((&len_b, _)) = rest.split_first() else {
                return Err(lex_truncated_err(pos, tag));
            };
            let len = usize::from(len_b);
            let start = p.checked_add(1).ok_or_else(|| lex_overflow_err(pos))?;
            (
                Lexed::Ident(identifier(start, len)?),
                start
                    .checked_add(len)
                    .ok_or_else(|| lex_overflow_err(pos))?,
            )
        }
        0x0e => {
            let Some((&len_b, _)) = rest.split_first() else {
                return Err(lex_truncated_err(pos, tag));
            };
            let len = usize::from(len_b);
            let start = p.checked_add(1).ok_or_else(|| lex_overflow_err(pos))?;
            (
                Lexed::SubIdent(identifier(start, len)?),
                start
                    .checked_add(len)
                    .ok_or_else(|| lex_overflow_err(pos))?,
            )
        }
        0x0f => (Lexed::Value(Token::SubtypeOpen), p),
        0x10 => (Lexed::Value(Token::SubtypeClose), p),
        0x13 => {
            let Some((chunk, _)) = rest.split_first_chunk::<24>() else {
                return Err(lex_truncated_err(pos, tag));
            };
            let v = read_f64s_le_from(chunk).ok_or_else(|| lex_truncated_err(pos, tag))?;
            (
                Lexed::Value(Token::Position(v)),
                p.checked_add(24).ok_or_else(|| lex_overflow_err(pos))?,
            )
        }
        0x14 => {
            let Some((chunk, _)) = rest.split_first_chunk::<24>() else {
                return Err(lex_truncated_err(pos, tag));
            };
            let v = read_f64s_le_from(chunk).ok_or_else(|| lex_truncated_err(pos, tag))?;
            (
                Lexed::Value(Token::Vector3(v)),
                p.checked_add(24).ok_or_else(|| lex_overflow_err(pos))?,
            )
        }
        0x15 => {
            let Some((v, int_bytes)) = read_int_rest::<WIDE>(rest) else {
                return Err(lex_truncated_err(pos, tag));
            };
            (
                Lexed::Value(Token::Enum(v)),
                p.checked_add(int_bytes)
                    .ok_or_else(|| lex_overflow_err(pos))?,
            )
        }
        0x16 => {
            let Some((chunk, _)) = rest.split_first_chunk::<16>() else {
                return Err(lex_truncated_err(pos, tag));
            };
            let u =
                View::f64_le_at(chunk.as_slice(), 0).ok_or_else(|| lex_truncated_err(pos, tag))?;
            let v =
                View::f64_le_at(chunk.as_slice(), 8).ok_or_else(|| lex_truncated_err(pos, tag))?;
            (
                Lexed::Value(Token::Vector2([u, v])),
                p.checked_add(16).ok_or_else(|| lex_overflow_err(pos))?,
            )
        }
        0x17 => {
            let Some((chunk, _)) = rest.split_first_chunk::<8>() else {
                return Err(lex_truncated_err(pos, tag));
            };
            let v =
                View::i64_le_at(chunk.as_slice(), 0).ok_or_else(|| lex_truncated_err(pos, tag))?;
            (
                Lexed::Value(Token::Int64(v)),
                p.checked_add(8).ok_or_else(|| lex_overflow_err(pos))?,
            )
        }
        other => return Err(lex_unknown_tag_err(pos, other)),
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
    /// Record a stripped extended base integer and count any deviation from
    /// [`EXTENDED_BASE_INTEGER`].
    pub(crate) fn record_base(&mut self, value: i64) {
        if let Some(next) = self.base_integers.checked_add(1) {
            self.base_integers = next;
        }
        if value != EXTENDED_BASE_INTEGER {
            if let Some(next) = self.base_deviations.checked_add(1) {
                self.base_deviations = next;
            }
        }
    }

    /// Record a stripped extended `body` integer and count any deviation from
    /// [`EXTENDED_BODY_INTEGER`].
    pub(crate) fn record_body(&mut self, value: i64) {
        if let Some(next) = self.body_integers.checked_add(1) {
            self.body_integers = next;
        }
        if value != EXTENDED_BODY_INTEGER {
            if let Some(next) = self.body_deviations.checked_add(1) {
                self.body_deviations = next;
            }
        }
    }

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
        let value = |nth: usize| {
            value_positions
                .get(nth)
                .and_then(|&at| record.tokens.get(at))
        };
        if !matches!(
            (value(0), value(1), value(3)),
            (
                Some(Token::Ref(_)),
                Some(Token::Long(_)),
                Some(Token::Ref(_))
            )
        ) {
            continue;
        }
        let Some(Token::Long(base_value)) = value(2) else {
            continue;
        };
        let Some(&base_pos) = value_positions.get(2) else {
            continue;
        };
        removed.record_base(*base_value);
        let mut drop = vec![base_pos];
        if record.head() == "body" {
            if let (Some(Token::Long(body_value)), Some(&body_pos)) =
                (value(4), value_positions.get(4))
            {
                drop.push(body_pos);
                removed.record_body(*body_value);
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

struct NameTable<'a> {
    enabled: bool,
    entries: crate::fast_hash::FastMap<u32, &'a str>,
}

impl<'a> NameTable<'a> {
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
/// stops at `limit` or at the `delta_state` history boundary. A `limit` past
/// the end of `bytes` is a truncated stream, and it is refused with both the
/// declared end and the available length.
pub fn frame(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    limit: usize,
    ref_width: RefWidth,
) -> Result<Vec<Record>, StreamFailure> {
    frame_parallel(ctx, bytes, start, limit, ref_width, 1)
}

const PARALLEL_FRAME_MIN_BYTES: usize = 512 << 10;

const PARALLEL_CANDIDATE_SCAN_BYTES: usize = 64 << 10;

const SPECULATIVE_MAX_DEPTH: usize = 256;

const PARALLEL_ENTITY_BATCH: usize = 64;

fn draw_entity_quota(remaining: &AtomicUsize) -> usize {
    let mut current = remaining.load(AtomicOrdering::Relaxed);
    loop {
        if current == 0 {
            return 0;
        }
        let take = current.min(PARALLEL_ENTITY_BATCH);
        let Some(next) = current.checked_sub(take) else {
            return 0;
        };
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
    workers: usize,
) -> Result<Vec<Record>, StreamFailure> {
    frame_span(ctx, bytes, start..limit, ref_width, Extent::Exact, workers)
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
    /// Reason framing stopped before a malformed or truncated record when
    /// `end == PartitionEnd::Unread`.
    pub unread_reason: Option<String>,
    /// Whether the stream's save format requires an explicit end record.
    pub requires_end_record: bool,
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
    /// A record before the end is malformed or truncated; preceding complete
    /// records are kept.
    Unread,
}

impl SolvedPartition {
    /// The offset of the bytes that framing left unread, if it left any.
    #[must_use]
    pub const fn unread(&self) -> Option<usize> {
        match self.end {
            PartitionEnd::Trailing | PartitionEnd::History | PartitionEnd::Unread => {
                Some(self.limit)
            }
            PartitionEnd::Unmarked if self.requires_end_record => Some(self.limit),
            PartitionEnd::Closed | PartitionEnd::Unmarked => None,
        }
    }

    /// If framing stopped early before a malformed or truncated record, returns
    /// the byte offset and failure reason.
    #[must_use]
    pub fn unread_tail(&self) -> Option<(usize, &str)> {
        (self.end == PartitionEnd::Unread)
            .then(|| {
                self.unread_reason
                    .as_deref()
                    .map(|reason| (self.limit, reason))
            })
            .flatten()
    }

    /// Loss description when framing stopped early before a malformed or
    /// truncated record, ignoring whether the slice carries an end record.
    #[must_use]
    pub fn truncated_tail_loss(&self) -> Option<String> {
        let (offset, reason) = self.unread_tail()?;
        Some(format!(
            "the binary record stream stopped at byte {offset} ({reason}); earlier complete records were kept"
        ))
    }

    /// Loss description for a malformed or truncated tail that framing stopped
    /// before, or for a stream that ends without an end record, or `None` when
    /// the partition finished cleanly.
    #[must_use]
    pub fn unread_tail_loss(&self) -> Option<String> {
        if let Some(text) = self.truncated_tail_loss() {
            return Some(text);
        }
        (self.end == PartitionEnd::Unmarked && self.requires_end_record).then(|| {
            format!(
                "the binary record stream ended at byte {} without an end record; earlier complete records were kept",
                self.limit
            )
        })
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
    let Framed {
        mut records,
        limit,
        boundary,
        unread_reason,
    } = frame_span(
        ctx,
        bytes,
        start..bytes.len(),
        header.width,
        Extent::Solved {
            interned_names: extended,
        },
        workers,
    )?;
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
            Some(Boundary::Unread) => PartitionEnd::Unread,
            None => PartitionEnd::Unmarked,
        },
        unread_reason,
        requires_end_record: header
            .metadata
            .save_format_version
            .is_none_or(|version| version >= crate::kernel_header::FIRST_TERMINATOR_SAVE_FORMAT),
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
) -> Result<Vec<Record>, StreamFailure> {
    frame_span(ctx, bytes, start..limit, ref_width, Extent::OpenEnd, 1).map(|framed| framed.records)
}

/// One payload token as [`RecordScanner`] reads it. Values are typed; strings
/// and identifiers stay borrowed from the stream so an index pass allocates
/// nothing per token.
pub(crate) enum ScanToken<'b> {
    /// A typed value token, subtype delimiters included.
    Value(Token),
    /// A payload string.
    Str(Cow<'b, str>),
    /// A `0x0d` payload identifier.
    Ident(&'b str),
    /// A `0x0e` payload sub-identifier.
    SubIdent(&'b str),
}

impl ScanToken<'_> {
    /// The token that [`frame`] stores for this payload token.
    pub(crate) fn into_token(self) -> Token {
        match self {
            Self::Value(token) => token,
            Self::Str(value) => Token::Str(value.into_owned()),
            Self::Ident(name) => Token::Ident(SymStr::intern(name)),
            Self::SubIdent(name) => Token::SubIdent(SymStr::intern(name)),
        }
    }
}

/// Receiver of the payload of one record that [`RecordScanner`] reads.
pub(crate) trait RecordSink<'b> {
    /// Why a scan into this sink stops: a framing fault, or its own refusal.
    type Refusal: From<StreamError>;
    /// The first payload token follows; `parts` is the name chain read so far.
    fn begin_payload(&mut self, _parts: &[&'b str]) {}
    /// One payload token, in stream order.
    fn token(&mut self, token: ScanToken<'b>);
    /// The record opened subtype scope `depth`.
    fn subtype_depth(&mut self, depth: usize) -> Result<(), Self::Refusal>;
}

/// What [`RecordScanner::scan`] read at its start offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecordScan {
    /// A record that ends at `end`; [`RecordScanner::name`] is its name.
    Record {
        /// Offset after the record.
        end: usize,
    },
    /// The record is not one of the span: it ends the span.
    Boundary {
        /// What the span ends at.
        boundary: Boundary,
        /// Offset of the first byte that the span does not read.
        next: usize,
    },
}

/// Where the records of a span end.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Extent {
    /// At the limit, which follows the `0x11` terminator of the last record.
    Exact,
    /// At the limit, which can end the last record without a terminator.
    OpenEnd,
    /// At the record that ends the solved partition, or as [`Self::OpenEnd`].
    Solved {
        /// Whether the stream stores its identifiers through a name table.
        interned_names: bool,
    },
}

impl Extent {
    fn boundary(self, parts: &[&str]) -> Option<Boundary> {
        match self {
            Self::Solved { .. } => Boundary::of(parts),
            Self::Exact | Self::OpenEnd => {
                (parts.first() == Some(&"delta_state")).then_some(Boundary::History)
            }
        }
    }
}

/// The state machine that frames one record at a time.
pub(crate) struct RecordScanner<'b> {
    bytes: &'b [u8],
    ref_width: RefWidth,
    extent: Extent,
    names: NameTable<'b>,
    parts: Vec<&'b str>,
    embedded: Vec<&'b str>,
    name: String,
    header_len: u16,
}

impl<'b> RecordScanner<'b> {
    /// A scanner over the records of `bytes[span]`.
    pub(crate) fn new(
        bytes: &'b [u8],
        span: Range<usize>,
        ref_width: RefWidth,
        extent: Extent,
    ) -> Result<Self, StreamError> {
        let Range { start, end: limit } = span;
        let refuse = |reason| StreamError {
            format: StreamFormat::Binary,
            offset: start,
            reason,
        };
        let Some(framed) = bytes.get(..limit) else {
            return Err(refuse(format!(
                "record stream declares its end at byte {limit}, but the stream holds {} bytes",
                bytes.len()
            )));
        };
        if start > limit {
            return Err(refuse(format!(
                "record stream starts at byte {start} after its end at byte {limit}"
            )));
        }
        Ok(Self {
            bytes: framed,
            ref_width,
            extent,
            names: NameTable {
                enabled: matches!(
                    extent,
                    Extent::Solved {
                        interned_names: true
                    }
                ),
                entries: crate::fast_hash::FastMap::default(),
            },
            parts: Vec::new(),
            embedded: Vec::new(),
            name: String::new(),
            header_len: 0,
        })
    }

    /// The name of the record that the last [`Self::scan`] read.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// Byte length of the record header up to the first payload byte when the
    /// header ended with an `Ident` and fit in `u16`, else `0`.
    pub(crate) const fn header_len(&self) -> u16 {
        self.header_len
    }

    /// Read the record at `start`, giving its payload to `sink`.
    pub(crate) fn scan<S: RecordSink<'b>>(
        &mut self,
        start: usize,
        sink: &mut S,
    ) -> Result<RecordScan, S::Refusal> {
        self.scan_after(start, 0, sink)
    }

    /// [`Self::scan`] of a record whose name fills its first `header` bytes,
    /// as [`Self::header_len`] gave them. A header that is not 0 is not read
    /// again, and the scanner then has no name for the record.
    pub(crate) fn scan_after<S: RecordSink<'b>>(
        &mut self,
        start: usize,
        header: usize,
        sink: &mut S,
    ) -> Result<RecordScan, S::Refusal> {
        match self.ref_width {
            RefWidth::Four => self.scan_wide::<false, S>(start, header, sink),
            RefWidth::Eight => self.scan_wide::<true, S>(start, header, sink),
        }
    }

    /// Read a record directly into `tokens`, resolving non-negative `Ref`
    /// tokens via `resolve_ref` and accumulating [`TokenSlice::flags_of`] bits
    /// without constructing intermediate [`Lexed`] or [`ScanToken`] wrappers.
    /// Returns `(scan, raw_flags, unplaced_ref)`.
    pub(crate) fn scan_slot_refs<F>(
        &mut self,
        start: usize,
        header: usize,
        tokens: &mut Vec<Token>,
        mut resolve_ref: F,
    ) -> Result<(RecordScan, u8, bool), StreamError>
    where
        F: FnMut(i64) -> Option<i64>,
    {
        match self.ref_width {
            RefWidth::Four => {
                self.scan_slot_refs_wide::<false, F>(start, header, tokens, &mut resolve_ref)
            }
            RefWidth::Eight => {
                self.scan_slot_refs_wide::<true, F>(start, header, tokens, &mut resolve_ref)
            }
        }
    }

    fn scan_slot_refs_wide<const WIDE: bool, F: FnMut(i64) -> Option<i64>>(
        &mut self,
        start: usize,
        header: usize,
        tokens: &mut Vec<Token>,
        resolve_ref: &mut F,
    ) -> Result<(RecordScan, u8, bool), StreamError> {
        let bytes = self.bytes;
        self.parts.clear();
        self.embedded.clear();
        self.name.clear();
        self.header_len = 0;
        let mut pos = start.checked_add(header).ok_or_else(|| StreamError {
            format: StreamFormat::Binary,
            offset: start,
            reason: "record header offset overflows".to_string(),
        })?;
        let mut depth = 0_usize;
        let mut name_done = header > 0;
        let mut is_history_section = false;
        let mut payload_start = true;
        let mut embedded_len = None;
        let mut flags = 0_u8;
        let mut unplaced = false;
        loop {
            if self.extent != Extent::Exact
                && pos == bytes.len()
                && depth == 0
                && (header > 0 || !self.parts.is_empty())
            {
                break;
            }
            let token_offset = pos;
            if name_done {
                let Some(&[first, ref first_rest @ ..]) = bytes.get(pos..) else {
                    return Err(lex_eof_err(pos));
                };
                let (tag, rest, tok_pos) = if first == 0x00 {
                    if let Some(next_pos) = skip_untagged_naming_block(bytes, pos) {
                        let Some(&[next_tag, ref next_rest @ ..]) = bytes.get(next_pos..) else {
                            return Err(lex_eof_err(next_pos));
                        };
                        (next_tag, next_rest, next_pos)
                    } else {
                        (first, first_rest, pos)
                    }
                } else {
                    (first, first_rest, pos)
                };
                let Some(p) = tok_pos.checked_add(1) else {
                    return Err(lex_overflow_err(tok_pos));
                };
                match tag {
                    TERMINATOR_TAG => {
                        if depth == 0 {
                            pos = p;
                            break;
                        }
                        return Err(StreamError {
                            format: StreamFormat::Binary,
                            offset: token_offset,
                            reason: "record terminates inside a subtype scope".to_string(),
                        });
                    }
                    0x0c => {
                        let Some((mut v, n)) = read_int_rest::<WIDE>(rest) else {
                            return Err(lex_truncated_err(tok_pos, tag));
                        };
                        let Some(end) = p.checked_add(n) else {
                            return Err(lex_overflow_err(tok_pos));
                        };
                        pos = end;
                        payload_start = false;
                        if v >= 0 {
                            match resolve_ref(v) {
                                Some(slot) => v = slot,
                                None => unplaced = true,
                            }
                        }
                        if v >= 0 {
                            flags |= TokenSlice::FLAG_HAS_REF;
                        }
                        tokens.push(Token::Ref(v));
                        continue;
                    }
                    0x04 => {
                        let Some((v, n)) = read_int_rest::<WIDE>(rest) else {
                            return Err(lex_truncated_err(tok_pos, tag));
                        };
                        let Some(end) = p.checked_add(n) else {
                            return Err(lex_overflow_err(tok_pos));
                        };
                        pos = end;
                        payload_start = false;
                        tokens.push(Token::Long(v));
                        continue;
                    }
                    0x06 => {
                        let Some(v) = read_f64_rest(rest) else {
                            return Err(lex_truncated_err(tok_pos, tag));
                        };
                        let Some(end) = p.checked_add(8) else {
                            return Err(lex_overflow_err(tok_pos));
                        };
                        pos = end;
                        payload_start = false;
                        tokens.push(Token::Double(v));
                        continue;
                    }
                    _ => {
                        let (lexed, next) = lex_fast_rest::<WIDE>(bytes, tok_pos, p, tag, rest)?;
                        pos = next;
                        match lexed {
                            Lexed::Ident(raw) => {
                                let identifier = self.names.resolve(raw, token_offset)?;
                                if payload_start && is_history_section {
                                    self.embedded.push(identifier);
                                    embedded_len = Some(self.embedded.len());
                                }
                                payload_start = false;
                                let token = Token::Ident(SymStr::intern(identifier));
                                flags |= TokenSlice::flags_of(&token);
                                tokens.push(token);
                            }
                            Lexed::SubIdent(raw) => {
                                let identifier = self.names.resolve(raw, token_offset)?;
                                if payload_start && is_history_section {
                                    self.embedded.push(identifier);
                                } else {
                                    payload_start = false;
                                }
                                flags |= TokenSlice::FLAG_HAS_PAYLOAD_IDENT;
                                tokens.push(Token::SubIdent(SymStr::intern(identifier)));
                            }
                            Lexed::Str(value) => {
                                payload_start = false;
                                tokens.push(Token::Str(value.into_owned()));
                            }
                            Lexed::Value(Token::SubtypeOpen) => {
                                payload_start = false;
                                depth = depth.checked_add(1).ok_or_else(|| StreamError {
                                    format: StreamFormat::Binary,
                                    offset: token_offset,
                                    reason: "subtype nesting depth overflow".to_string(),
                                })?;
                                flags |= TokenSlice::FLAG_HAS_SUBTYPE_OPEN;
                                tokens.push(Token::SubtypeOpen);
                            }
                            Lexed::Value(Token::SubtypeClose) => {
                                payload_start = false;
                                let Some(next_depth) = depth.checked_sub(1) else {
                                    return Err(StreamError {
                                        format: StreamFormat::Binary,
                                        offset: token_offset,
                                        reason: "record closes an unopened subtype scope"
                                            .to_string(),
                                    });
                                };
                                depth = next_depth;
                                tokens.push(Token::SubtypeClose);
                            }
                            Lexed::Value(value) => {
                                payload_start = false;
                                tokens.push(value);
                            }
                            Lexed::Terminator => {
                                if depth == 0 {
                                    break;
                                }
                                return Err(StreamError {
                                    format: StreamFormat::Binary,
                                    offset: token_offset,
                                    reason: "record terminates inside a subtype scope".to_string(),
                                });
                            }
                        }
                        continue;
                    }
                }
            }
            let (lexed, next) = lex_fast::<WIDE>(bytes, pos)?;
            pos = next;
            let token = match lexed {
                Lexed::Terminator if depth == 0 => break,
                Lexed::Terminator => {
                    return Err(StreamError {
                        format: StreamFormat::Binary,
                        offset: token_offset,
                        reason: "record terminates inside a subtype scope".to_string(),
                    });
                }
                Lexed::SubIdent(raw) => {
                    self.parts.push(self.names.resolve(raw, token_offset)?);
                    continue;
                }
                Lexed::Ident(raw) => {
                    self.parts.push(self.names.resolve(raw, token_offset)?);
                    name_done = true;
                    is_history_section = history_section_chain(&self.parts);
                    if let Some(boundary) = self.extent.boundary(&self.parts) {
                        let next = match boundary {
                            Boundary::History | Boundary::Unread => start,
                            Boundary::End => past_terminator(bytes, pos),
                        };
                        return Ok((RecordScan::Boundary { boundary, next }, flags, unplaced));
                    }
                    if let Some(len) = pos
                        .checked_sub(start)
                        .and_then(|len| u16::try_from(len).ok())
                    {
                        self.header_len = len;
                    }
                    continue;
                }
                Lexed::Str(value) => {
                    payload_start = false;
                    name_done = true;
                    Token::Str(value.into_owned())
                }
                Lexed::Value(Token::SubtypeOpen) => {
                    payload_start = false;
                    depth = depth.checked_add(1).ok_or_else(|| StreamError {
                        format: StreamFormat::Binary,
                        offset: token_offset,
                        reason: "subtype nesting depth overflow".to_string(),
                    })?;
                    name_done = true;
                    Token::SubtypeOpen
                }
                Lexed::Value(Token::SubtypeClose) => {
                    payload_start = false;
                    let Some(next_depth) = depth.checked_sub(1) else {
                        return Err(StreamError {
                            format: StreamFormat::Binary,
                            offset: token_offset,
                            reason: "record closes an unopened subtype scope".to_string(),
                        });
                    };
                    depth = next_depth;
                    name_done = true;
                    Token::SubtypeClose
                }
                Lexed::Value(Token::Ref(mut v)) => {
                    payload_start = false;
                    name_done = true;
                    if v >= 0 {
                        match resolve_ref(v) {
                            Some(slot) => v = slot,
                            None => unplaced = true,
                        }
                    }
                    Token::Ref(v)
                }
                Lexed::Value(value) => {
                    payload_start = false;
                    name_done = true;
                    value
                }
            };
            flags |= TokenSlice::flags_of(&token);
            tokens.push(token);
        }
        match embedded_len {
            Some(len) => join_parts(&mut self.name, self.embedded.get(..len).unwrap_or_default()),
            None => join_parts(&mut self.name, &self.parts),
        }
        Ok((RecordScan::Record { end: pos }, flags, unplaced))
    }

    fn scan_wide<const WIDE: bool, S: RecordSink<'b>>(
        &mut self,
        start: usize,
        header: usize,
        sink: &mut S,
    ) -> Result<RecordScan, S::Refusal> {
        let bytes = self.bytes;
        self.parts.clear();
        self.embedded.clear();
        self.name.clear();
        self.header_len = 0;
        let mut pos = start.checked_add(header).ok_or_else(|| {
            S::Refusal::from(StreamError {
                format: StreamFormat::Binary,
                offset: start,
                reason: "record header offset overflows".to_string(),
            })
        })?;
        let mut depth = 0usize;
        let mut name_done = header > 0;
        let mut is_history_section = false;
        let mut payload_start = true;
        let mut began = false;
        let mut embedded_len = None;
        loop {
            if self.extent != Extent::Exact
                && pos == bytes.len()
                && depth == 0
                && (header > 0 || !self.parts.is_empty())
            {
                break;
            }
            let token_offset = pos;
            let (lexed, next) = lex_fast::<WIDE>(bytes, pos)?;
            pos = next;
            let token = match lexed {
                Lexed::Terminator if depth == 0 => break,
                Lexed::Terminator => {
                    return Err(StreamError {
                        format: StreamFormat::Binary,
                        offset: token_offset,
                        reason: "record terminates inside a subtype scope".to_string(),
                    }
                    .into());
                }
                Lexed::SubIdent(raw) if !name_done => {
                    self.parts.push(self.names.resolve(raw, token_offset)?);
                    continue;
                }
                Lexed::Ident(raw) if !name_done => {
                    self.parts.push(self.names.resolve(raw, token_offset)?);
                    name_done = true;
                    is_history_section = history_section_chain(&self.parts);
                    if let Some(boundary) = self.extent.boundary(&self.parts) {
                        let next = match boundary {
                            Boundary::History | Boundary::Unread => start,
                            Boundary::End => past_terminator(bytes, pos),
                        };
                        return Ok(RecordScan::Boundary { boundary, next });
                    }
                    if let Some(len) = pos
                        .checked_sub(start)
                        .and_then(|len| u16::try_from(len).ok())
                    {
                        self.header_len = len;
                    }
                    continue;
                }
                Lexed::Ident(raw) => {
                    let identifier = self.names.resolve(raw, token_offset)?;
                    if payload_start && is_history_section {
                        self.embedded.push(identifier);
                        embedded_len = Some(self.embedded.len());
                    }
                    payload_start = false;
                    ScanToken::Ident(identifier)
                }
                Lexed::SubIdent(raw) => {
                    let identifier = self.names.resolve(raw, token_offset)?;
                    if payload_start && is_history_section {
                        self.embedded.push(identifier);
                    } else {
                        payload_start = false;
                    }
                    ScanToken::SubIdent(identifier)
                }
                Lexed::Str(value) => {
                    payload_start = false;
                    name_done = true;
                    ScanToken::Str(value)
                }
                Lexed::Value(Token::SubtypeOpen) => {
                    payload_start = false;
                    depth = depth.checked_add(1).ok_or_else(|| {
                        S::Refusal::from(StreamError {
                            format: StreamFormat::Binary,
                            offset: token_offset,
                            reason: "subtype nesting depth overflow".to_string(),
                        })
                    })?;
                    sink.subtype_depth(depth)?;
                    name_done = true;
                    ScanToken::Value(Token::SubtypeOpen)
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
                    ScanToken::Value(Token::SubtypeClose)
                }
                Lexed::Value(value) => {
                    payload_start = false;
                    name_done = true;
                    ScanToken::Value(value)
                }
            };
            if !began {
                began = true;
                sink.begin_payload(&self.parts);
            }
            sink.token(token);
        }
        match embedded_len {
            Some(len) => join_parts(&mut self.name, self.embedded.get(..len).unwrap_or_default()),
            None => join_parts(&mut self.name, &self.parts),
        }
        Ok(RecordScan::Record { end: pos })
    }
}

fn join_parts(out: &mut String, parts: &[&str]) {
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            out.push('-');
        }
        out.push_str(part);
    }
}

struct Framed {
    records: Vec<Record>,
    limit: usize,
    boundary: Option<Boundary>,
    unread_reason: Option<String>,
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
            let Ok((tok, next)) = lex(bytes, pos, ref_width) else {
                return false;
            };
            if next > limit {
                return false;
            }
            pos = next;
            match tok {
                Lexed::Ident(raw) | Lexed::SubIdent(raw) if !saw_name => {
                    if raw.text().is_err() {
                        return false;
                    }
                    saw_name = true;
                }
                Lexed::Terminator if depth == 0 => {
                    if !saw_name {
                        return false;
                    }
                    break;
                }
                Lexed::Terminator => return false,
                Lexed::Value(Token::SubtypeOpen) => {
                    if !saw_name {
                        return false;
                    }
                    let Some(next_depth) = depth.checked_add(1) else {
                        return false;
                    };
                    depth = next_depth;
                    if depth > 64 {
                        return false;
                    }
                }
                Lexed::Value(Token::SubtypeClose) => {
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
    while let Some(probe_end) = pos.checked_add(2) {
        if probe_end >= scan_end {
            break;
        }
        if let Some(prev) = pos.checked_sub(1) {
            if bytes.get(prev) == Some(&TERMINATOR_TAG)
                && matches!(bytes.get(pos), Some(0x0d | 0x0e))
            {
                let len = usize::from(*bytes.get(pos.checked_add(1)?)?);
                if (1..=64).contains(&len) {
                    if let Some(word_end) = probe_end.checked_add(len) {
                        if word_end <= limit
                            && bytes
                                .get(probe_end..word_end)
                                .is_some_and(is_asm_record_head)
                            && probe_three_records(bytes, pos, limit, ref_width)
                        {
                            return Some(pos);
                        }
                    }
                }
            }
        }
        pos = pos.checked_add(1)?;
    }
    None
}

/// What framing pays for the records and the scopes that it reads.
pub(crate) trait FrameGate {
    /// Why framing stops: a framing fault, or a refused payment.
    type Refusal: From<StreamError> + std::fmt::Display;
    /// Hold `depth` nesting levels until the gate is dropped.
    fn nest(&mut self, depth: usize) -> Result<(), Self::Refusal>;
    /// Pay for a population of `records`.
    fn admit(&mut self, records: usize) -> Result<(), Self::Refusal>;
    /// Whether a scan refusal ends a solved partition as unread instead of
    /// failing the stream.
    fn tolerate_unread(&self, _err: &Self::Refusal) -> bool {
        false
    }
}

/// Charges the decode session.
pub(crate) struct SessionGate<'c, 'a> {
    ctx: &'c DecodeContext<'a>,
    guards: Vec<DepthGuard<'c>>,
    admitted: u64,
}

impl<'c, 'a> SessionGate<'c, 'a> {
    pub(crate) const fn new(ctx: &'c DecodeContext<'a>) -> Self {
        Self {
            ctx,
            guards: Vec::new(),
            admitted: 0,
        }
    }
}

impl FrameGate for SessionGate<'_, '_> {
    type Refusal = StreamFailure;

    fn nest(&mut self, depth: usize) -> Result<(), StreamFailure> {
        while self.guards.len() < depth {
            let guard = self
                .ctx
                .enter_nested("frame SAB subtype")
                .map_err(StreamFailure::from_operation)?;
            self.guards.push(guard);
        }
        Ok(())
    }

    fn admit(&mut self, records: usize) -> Result<(), StreamFailure> {
        self.ctx
            .admit_entities(
                cadmpeg_core::decode::u64_from_index(records),
                &mut self.admitted,
                "admit SAB native record",
            )
            .map_err(StreamFailure::from_operation)
    }

    fn tolerate_unread(&self, err: &StreamFailure) -> bool {
        matches!(err, StreamFailure::Parse(_) | StreamFailure::Malformed(_))
    }
}

/// A speculative chunk does not frame. Serial framing gives the cause.
struct Unframed;

impl std::fmt::Display for Unframed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("speculative chunk unframed")
    }
}

impl From<StreamError> for Unframed {
    fn from(_: StreamError) -> Self {
        Self
    }
}

/// Draws the records of a speculative chunk from a budget that the chunks
/// share, and charges the session nothing.
struct ChunkGate<'q> {
    depth_cap: Option<usize>,
    max_depth: usize,
    remaining: &'q AtomicUsize,
    quota: usize,
}

impl FrameGate for ChunkGate<'_> {
    type Refusal = Unframed;

    fn nest(&mut self, depth: usize) -> Result<(), Unframed> {
        self.max_depth = self.max_depth.max(depth);
        if self.depth_cap.is_some_and(|cap| depth > cap) {
            return Err(Unframed);
        }
        Ok(())
    }

    fn admit(&mut self, _records: usize) -> Result<(), Unframed> {
        if self.quota == 0 {
            self.quota = draw_entity_quota(self.remaining);
        }
        self.quota = self.quota.checked_sub(1).ok_or(Unframed)?;
        Ok(())
    }
}

/// Collects framed records whose tokens share slabs.
struct SlabSink<'g, G> {
    gate: &'g mut G,
    tokens: Vec<Token>,
    /// Index in `tokens` of the first token of the record that is read.
    first: usize,
    flags: u8,
    pending: Vec<PendingRecord>,
    records: Vec<Record>,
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

impl<'b, G: FrameGate> RecordSink<'b> for SlabSink<'_, G> {
    type Refusal = G::Refusal;

    #[inline]
    fn token(&mut self, token: ScanToken<'b>) {
        let token = token.into_token();
        self.flags |= TokenSlice::flags_of(&token);
        self.tokens.push(token);
    }

    fn subtype_depth(&mut self, depth: usize) -> Result<(), G::Refusal> {
        self.gate.nest(depth)
    }
}

impl<G: FrameGate> SlabSink<'_, G> {
    /// Close the record `name` whose tokens were read last.
    fn end_record(&mut self, name: &str, span: Range<usize>) -> Result<(), G::Refusal> {
        let index = self
            .records
            .len()
            .checked_add(self.pending.len())
            .ok_or_else(|| {
                G::Refusal::from(StreamError {
                    format: StreamFormat::Binary,
                    offset: span.start,
                    reason: "record count overflow".to_string(),
                })
            })?;
        let admitted = index.checked_add(1).ok_or_else(|| {
            G::Refusal::from(StreamError {
                format: StreamFormat::Binary,
                offset: span.start,
                reason: "record count overflow".to_string(),
            })
        })?;
        self.gate.admit(admitted)?;
        let name = name.to_owned();
        let count = self.tokens.len().checked_sub(self.first).ok_or_else(|| {
            G::Refusal::from(StreamError {
                format: StreamFormat::Binary,
                offset: span.start,
                reason: "record token slab index overflow".to_string(),
            })
        })?;
        let shares_slab = (1..SLAB_CHUNK_TOKENS).contains(&count);
        if !shares_slab || self.first > 0 && self.tokens.len() > SLAB_CHUNK_TOKENS {
            let own: Vec<Token> = self.tokens.drain(self.first..).collect();
            self.flush();
            if !shares_slab {
                self.records.push(Record {
                    index,
                    name,
                    tokens: TokenSlice::from_vec(own),
                    offset: span.start,
                    len: span.len(),
                });
                self.flags = 0;
                return Ok(());
            }
            self.tokens.extend(own);
        }
        self.pending.push(PendingRecord {
            index,
            name,
            start: u32::try_from(self.first).unwrap_or(0),
            len: u32::try_from(count).unwrap_or(0),
            flags: TokenSlice::summary(std::mem::take(&mut self.flags)),
            offset: span.start,
            byte_len: span.len(),
        });
        self.first = self.tokens.len();
        Ok(())
    }

    /// Give the pending records one slab and leave `tokens` empty.
    fn flush(&mut self) {
        self.first = 0;
        if self.pending.is_empty() {
            self.tokens.clear();
            return;
        }
        let slab: Arc<[Token]> = self.tokens.drain(..).collect();
        self.records
            .extend(self.pending.drain(..).map(|item| Record {
                index: item.index,
                name: item.name,
                tokens: TokenSlice::from_slab_parts(slab.clone(), item.start, item.len, item.flags),
                offset: item.offset,
                len: item.byte_len,
            }));
    }
}

/// Frame the records of `scanner` that start in `span`.
fn frame_records<G: FrameGate>(
    scanner: &mut RecordScanner<'_>,
    span: Range<usize>,
    gate: &mut G,
) -> Result<Framed, G::Refusal> {
    let mut sink = SlabSink {
        gate,
        tokens: Vec::new(),
        first: 0,
        flags: 0,
        pending: Vec::new(),
        records: Vec::new(),
    };
    let mut limit = span.start;
    let mut boundary = None;
    let mut unread_reason = None;
    while boundary.is_none() && limit < span.end {
        match scanner.scan(limit, &mut sink) {
            Ok(RecordScan::Record { end }) => {
                sink.end_record(scanner.name(), limit..end)?;
                limit = end;
            }
            Ok(RecordScan::Boundary {
                boundary: found,
                next,
            }) => {
                boundary = Some(found);
                limit = next;
            }
            Err(err)
                if matches!(scanner.extent, Extent::Solved { .. })
                    && sink.gate.tolerate_unread(&err)
                    && (!sink.records.is_empty() || !sink.pending.is_empty()) =>
            {
                unread_reason = Some(err.to_string());
                boundary = Some(Boundary::Unread);
                break;
            }
            Err(err) => return Err(err),
        }
    }
    sink.tokens.truncate(sink.first);
    sink.flush();
    Ok(Framed {
        records: sink.records,
        limit,
        boundary,
        unread_reason,
    })
}

/// Frame `bytes[span]` on up to `workers` threads.
fn frame_span(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    span: Range<usize>,
    ref_width: RefWidth,
    extent: Extent,
    workers: usize,
) -> Result<Framed, StreamFailure> {
    let mut gate = SessionGate::new(ctx);
    if let Some((framed, depth)) = frame_chunks(ctx, bytes, &span, ref_width, extent, workers) {
        gate.admit(framed.records.len())?;
        gate.nest(depth)?;
        return Ok(framed);
    }
    let mut scanner = RecordScanner::new(bytes, span.clone(), ref_width, extent)?;
    frame_records(&mut scanner, span, &mut gate)
}

/// Frame the chunks of `span` at the same time, from starts that look like
/// records, and join them where one ends at the start of the next. Returns the
/// records and their greatest subtype depth, or `None` where the span needs
/// serial framing.
fn frame_chunks(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    span: &Range<usize>,
    ref_width: RefWidth,
    extent: Extent,
    workers: usize,
) -> Option<(Framed, usize)> {
    let interned = matches!(
        extent,
        Extent::Solved {
            interned_names: true
        }
    );
    if workers < 2
        || interned
        || span.len() < PARALLEL_FRAME_MIN_BYTES
        || bytes.len() < span.end
        || ctx.resource_refusal().is_some()
    {
        return None;
    }
    let limit = span.end;
    let headroom = usize::try_from(ctx.nesting_headroom()).ok();
    // A record holds at least one byte, so the span bounds the record count.
    let entity_cap = usize::try_from(ctx.policy().limits.max_entities).unwrap_or(span.len());
    let k = workers.min(8);
    if entity_cap < k.checked_mul(PARALLEL_ENTITY_BATCH)? {
        return None;
    }
    let mut starts = vec![span.start];
    for i in 1..k {
        let offset = span.len().checked_mul(i)?.checked_div(k)?;
        let target = span.start.checked_add(offset)?;
        starts.extend(
            find_candidate_record_start(bytes, target, limit, ref_width).filter(|candidate| {
                span.start
                    .checked_add(1)
                    .is_some_and(|after_start| (after_start..limit).contains(candidate))
            }),
        );
    }
    starts.sort_unstable();
    starts.dedup();
    if starts.len() < 2 {
        return None;
    }

    let frame_chunk = |chunk: Range<usize>, depth_cap: Option<usize>, remaining: &AtomicUsize| {
        let mut scanner = RecordScanner::new(bytes, chunk.start..limit, ref_width, extent).ok()?;
        let mut gate = ChunkGate {
            depth_cap,
            max_depth: 0,
            remaining,
            quota: 0,
        };
        let framed = frame_records(&mut scanner, chunk, &mut gate);
        remaining.fetch_add(gate.quota, AtomicOrdering::Relaxed);
        Some((framed.ok()?, gate.max_depth))
    };
    let remaining = AtomicUsize::new(entity_cap);
    let chunks = cadmpeg_core::parallelism::Schedule::at_once(k).map(starts.len(), |index| {
        let depth_cap = if index > 0 {
            Some(headroom.map_or(SPECULATIVE_MAX_DEPTH, |cap| cap.min(SPECULATIVE_MAX_DEPTH)))
        } else {
            headroom
        };
        let end = index
            .checked_add(1)
            .and_then(|next| starts.get(next))
            .copied()
            .unwrap_or(limit);
        frame_chunk(*starts.get(index)?..end, depth_cap, &remaining)
    });

    let total: usize = chunks
        .iter()
        .flatten()
        .map(|(chunk, _)| chunk.records.len())
        .sum();
    let mut chunks = starts.iter().copied().zip(chunks).peekable();
    let (mut framed, mut max_depth) = chunks.next()?.1?;
    if let Some(extra) = total.min(entity_cap).checked_sub(framed.records.len()) {
        if framed.records.try_reserve(extra).is_err() {
            return None;
        }
    }
    while framed.boundary.is_none() && framed.limit < limit {
        let at = framed.limit;
        while chunks.next_if(|(start, _)| *start < at).is_some() {}
        let ready = chunks.next_if(|(start, _)| *start == at);
        let (chunk, depth) = match ready.and_then(|(_, chunk)| chunk) {
            Some(chunk) => chunk,
            None => {
                let end = chunks.peek().map_or(limit, |(start, _)| *start);
                let budget = AtomicUsize::new(entity_cap.checked_sub(framed.records.len())?);
                frame_chunk(at..end, headroom, &budget)?
            }
        };
        let offset = framed.records.len();
        if offset.checked_add(chunk.records.len())? > entity_cap {
            return None;
        }
        let reindexed = chunk
            .records
            .into_iter()
            .map(|mut record| {
                record.index = record.index.checked_add(offset)?;
                Some(record)
            })
            .collect::<Option<Vec<_>>>()?;
        framed.records.extend(reindexed);
        max_depth = max_depth.max(depth);
        framed.boundary = chunk.boundary;
        framed.limit = chunk.limit;
        framed.unread_reason = chunk.unread_reason;
    }
    Some((framed, max_depth))
}

#[cfg(test)]
mod tests {
    use super::{
        frame as frame_stream, frame_history as frame_history_stream, payload_token, Record, Token,
    };
    use crate::kernel_header::RefWidth;
    use crate::stream_error::{StreamError, StreamFailure};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};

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
            let error = frame_stream(&ctx, bytes, 0, bytes.len(), RefWidth::Eight)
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
            frame_history_stream(&ctx, bytes, start, limit, width)
        } else {
            frame_stream(&ctx, bytes, start, limit, width)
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
    fn binary_payload_strings_fall_back_to_windows_1252() {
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

    fn frame_interned(bytes: &[u8], interned_names: bool) -> Result<Vec<Record>, StreamFailure> {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy).expect("input fits");
        super::frame_span(
            &ctx,
            bytes,
            0..bytes.len(),
            RefWidth::Four,
            super::Extent::Solved { interned_names },
            1,
        )
        .map(|framed| framed.records)
    }

    #[test]
    fn name_table_indexes_that_are_not_utf8_resolve() {
        for index in [[0x80, 0, 0, 0], [0xa1, 0xc3, 0x28, 0xa0], [0xff; 4]] {
            let mut bytes = interned_record("shell", index);
            bytes.extend(interned_record("", index));
            let records = frame_interned(&bytes, true).expect("index of any value");
            let names: Vec<&str> = records.iter().map(|record| record.name.as_str()).collect();
            assert_eq!(names, ["shell", "shell"], "index {index:?}");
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

            bytes.extend_from_slice(b"\x0d\x04face");
            bytes.extend_from_slice(b"\x0f\x0d\x01a\x10");
            bytes.extend_from_slice(b"\x0f\x0f\x0f\x0d\x01b\x10\x10\x10");
            for i in 0..4200_i64 {
                push_int(&mut bytes, 0x04, i);
            }
            bytes.push(0x11);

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
            let framed = frame_stream(&ctx, &bytes, 0, bytes.len(), ref_width)
                .expect("depth 3 fits limit 3");
            assert_eq!(framed.len(), 2);
            assert_eq!(framed[0].name, "face");
            assert_eq!(framed[1].name, "custom-attrib");
            assert!(framed[0].tokens.len() > 4200);

            let mut tight = *ctx.policy();
            tight.limits.max_recursion_depth = 2;
            let tight_arena = DecodeArena::new();
            let (tight_ctx, _) = DecodeContext::from_root_bytes(&bytes, &tight_arena, &tight)
                .expect("stream fits input limit");
            let refused = frame_stream(&tight_ctx, &bytes, 0, bytes.len(), ref_width)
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
        let mut framed = frame_stream(&ctx, &bytes, 0, bytes.len(), ref_width)
            .expect("500 records frame cleanly");
        assert_eq!(framed.len(), 500);
        assert!(framed[0].tokens.has_flat_chunks());
        assert!(!framed[0].tokens.has_ref());
        assert_eq!(framed[0].chunk_len(), 10);
        assert_eq!(framed[0].chunk(9), Some(&Token::Long(9)));
        assert_eq!(framed[499].chunk(9), Some(&Token::Long(4999)));

        assert!(std::sync::Arc::ptr_eq(
            &framed[0].tokens.slab,
            &framed[408].tokens.slab
        ));
        assert!(!std::sync::Arc::ptr_eq(
            &framed[0].tokens.slab,
            &framed[499].tokens.slab
        ));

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
        assert!(framed[1].tokens.has_flat_chunks());
        assert!(!framed[1].tokens.has_ref());
        assert_eq!(framed[1].chunk(0), Some(&Token::Long(10)));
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
        let serial = frame_stream(&ctx_s, &bytes, 0, limit, RefWidth::Eight).unwrap();
        let serial_usage = ctx_s.usage();

        for workers in [1, 2, 4, 8] {
            let arena_p = DecodeArena::new();
            let (ctx_p, _) = DecodeContext::from_root_bytes(&bytes, &arena_p, &policy).unwrap();
            let parallel =
                super::frame_parallel(&ctx_p, &bytes, 0, limit, RefWidth::Eight, workers).unwrap();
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
        let serial = frame_stream(&ctx_s, &bytes, 0, limit, RefWidth::Eight).unwrap();

        for workers in [2, 4] {
            let arena_p = DecodeArena::new();
            let (ctx_p, _) = DecodeContext::from_root_bytes(&bytes, &arena_p, &policy).unwrap();
            let parallel =
                super::frame_parallel(&ctx_p, &bytes, 0, limit, RefWidth::Eight, workers).unwrap();
            assert_eq!(parallel.len(), serial.len(), "workers={workers}");
            assert_eq!(ctx_p.usage(), ctx_s.usage(), "workers={workers}");
        }

        let mut bad = bytes;
        let mid = bad.len() / 2;
        let term = bad[mid..].iter().position(|&b| b == 0x11).unwrap() + mid + 1;
        bad[term] = 0xfe;
        let bad_limit = bad.len();
        let arena_bs = DecodeArena::new();
        let (ctx_bs, _) = DecodeContext::from_root_bytes(&bad, &arena_bs, &policy).unwrap();
        let serial_err = frame_stream(&ctx_bs, &bad, 0, bad_limit, RefWidth::Eight)
            .expect_err("serial must reject invalid tag");
        let arena_bp = DecodeArena::new();
        let (ctx_bp, _) = DecodeContext::from_root_bytes(&bad, &arena_bp, &policy).unwrap();
        let parallel_err = super::frame_parallel(&ctx_bp, &bad, 0, bad_limit, RefWidth::Eight, 4)
            .expect_err("parallel must reject invalid tag");
        assert_eq!(parallel_err.to_string(), serial_err.to_string());
    }

    #[test]
    fn frame_parallel_preserves_resource_refusal_order() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};

        let mut bytes = Vec::new();
        let mut idx = 0_i64;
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

        let arena_s = DecodeArena::new();
        let (ctx_s, _) = DecodeContext::from_root_bytes(&bytes, &arena_s, &policy).unwrap();
        let _serial_err = frame_stream(&ctx_s, &bytes, 0, limit, RefWidth::Eight)
            .expect_err("serial must refuse");
        let arena_p = DecodeArena::new();
        let (ctx_p, _) = DecodeContext::from_root_bytes(&bytes, &arena_p, &policy).unwrap();
        let _parallel_err = super::frame_parallel(&ctx_p, &bytes, 0, limit, RefWidth::Eight, 4)
            .expect_err("parallel must refuse");
        assert_eq!(
            ctx_p.resource_refusal().map(|r| r.dimension),
            Some(ResourceDimension::Entities)
        );
        assert_eq!(ctx_p.resource_refusal(), ctx_s.resource_refusal());
    }

    #[test]
    fn frame_solved_keeps_complete_records_before_truncated_tail() {
        let mut bytes = Vec::from(crate::acis_header::MAGIC.as_slice());
        for value in [21_800_u32, 0, 2, 0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in ["ACIS", "218.0 synthetic", "Synthetic"] {
            bytes.push(0x07);
            bytes.push(u8::try_from(value.len()).expect("short string"));
            bytes.extend_from_slice(value.as_bytes());
        }
        for value in [10.0_f64, 1.0e-6, 1.0e-10] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let start = bytes.len();
        bytes.extend_from_slice(b"\x0d\x04body\x0c");
        bytes.extend_from_slice(&(-1_i32).to_le_bytes());
        bytes.push(0x11);
        let tail_start = bytes.len();
        // Truncated double (0x06 expects 8 bytes, only 3 follow).
        bytes.extend_from_slice(b"\x0d\x05point\x06\x00\x01\x02");
        let header = crate::acis_header::parse(&bytes).expect("ACIS header");
        crate::test_support::with_service_context(&bytes, |ctx| {
            let solved = super::frame_solved(ctx, &bytes, start, &header)
                .expect("preceding complete record should be preserved");
            assert_eq!(solved.records.len(), 1);
            assert_eq!(solved.records[0].head(), "body");
            assert_eq!(solved.end, super::PartitionEnd::Unread);
            assert_eq!(solved.unread(), Some(tail_start));
            assert!(solved
                .unread_tail_loss()
                .is_some_and(|msg| msg.contains("truncated")));
        })
        .unwrap();
    }

    #[test]
    fn frame_solved_refuses_when_record_zero_is_truncated() {
        let mut bytes = Vec::from(crate::acis_header::MAGIC.as_slice());
        for value in [21_800_u32, 0, 1, 0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in ["ACIS", "218.0 synthetic", "Synthetic"] {
            bytes.push(0x07);
            bytes.push(u8::try_from(value.len()).expect("short string"));
            bytes.extend_from_slice(value.as_bytes());
        }
        for value in [10.0_f64, 1.0e-6, 1.0e-10] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let start = bytes.len();
        bytes.extend_from_slice(b"\x0d\x05point\x06\x00\x01\x02");
        let header = crate::acis_header::parse(&bytes).expect("ACIS header");
        crate::test_support::with_service_context(&bytes, |ctx| {
            let err = super::frame_solved(ctx, &bytes, start, &header)
                .expect_err("truncated record 0 must still fail");
            assert!(matches!(err, super::StreamFailure::Parse(_)), "{err:?}");
        })
        .unwrap();
    }

    #[test]
    fn frame_solved_skips_unmarked_loss_before_save_format_106() {
        let mut bytes = Vec::from(crate::acis_header::MAGIC.as_slice());
        for value in [105_u32, 0, 1, 0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in ["ACIS", "1.0 synthetic", "Synthetic"] {
            bytes.push(0x07);
            bytes.push(u8::try_from(value.len()).expect("short string"));
            bytes.extend_from_slice(value.as_bytes());
        }
        for value in [10.0_f64, 1.0e-6, 1.0e-10] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let start = bytes.len();
        bytes.extend_from_slice(b"\x0d\x04body\x0c");
        bytes.extend_from_slice(&(-1_i32).to_le_bytes());
        bytes.push(0x11);
        let header = crate::acis_header::parse(&bytes).expect("ACIS header");
        crate::test_support::with_service_context(&bytes, |ctx| {
            let solved = super::frame_solved(ctx, &bytes, start, &header)
                .expect("pre-106 stream frames without end record");
            assert_eq!(solved.end, super::PartitionEnd::Unmarked);
            assert!(!solved.requires_end_record);
            assert_eq!(solved.unread(), None);
            assert_eq!(solved.unread_tail_loss(), None);
        })
        .unwrap();
    }

    #[test]
    fn bogus_string_lengths_and_truncated_tokens_return_errors() {
        for width in [RefWidth::Four, RefWidth::Eight] {
            for tag in [0x09_u8, 0x12_u8] {
                for len in [i64::MAX, i64::from(i32::MAX), -1, 100_000_000] {
                    let mut bytes = vec![0x0d, 1, b'x', tag];
                    let encoded = len.to_le_bytes();
                    bytes.extend_from_slice(&encoded[..width.bytes()]);
                    bytes.push(0x11);
                    assert!(matches!(
                        frame(&bytes, 0, bytes.len(), width),
                        Err(super::StreamError {
                            format: super::StreamFormat::Binary,
                            ..
                        })
                    ));
                }
            }
            for tag in [
                0x02_u8, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0c, 0x0d, 0x0e, 0x12, 0x13,
                0x14, 0x15, 0x16, 0x17,
            ] {
                let bytes = [tag];
                assert!(
                    matches!(
                        super::lex(&bytes, 0, width),
                        Err(super::StreamError {
                            format: super::StreamFormat::Binary,
                            offset: 0,
                            ..
                        })
                    ),
                    "tag {tag:#04x}"
                );
            }
        }
        let truncated_ident = [0x0d, 5, b'a', b'b'];
        assert!(matches!(
            super::lex(&truncated_ident, 0, RefWidth::Four),
            Err(super::StreamError {
                format: super::StreamFormat::Binary,
                offset: 0,
                ..
            })
        ));
    }
}
