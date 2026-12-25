// SPDX-License-Identifier: Apache-2.0
//! Token-space cursor and subtype walkers over framed [`Token`] payloads.
//!
//! The framer resolves the integer width and retains payload identifiers, so
//! the walkers use token names and positions. Token positions identify fields
//! within a record payload without depending on serialized byte offsets. A
//! writer that edits stored bytes takes the offsets from [`LexedPayload`].

use crate::kernel_header::RefWidth;
use crate::nurbs::reader::{checked_knot_layout, BsplineMarker, KnotLayout, Nullable};
use crate::sab::{lex_payload, Token};
use std::ops::Range;

/// The tokens of a stored payload, with the byte offset of each token.
pub(crate) struct LexedPayload {
    tokens: Vec<Token>,
    offsets: Vec<usize>,
}

impl LexedPayload {
    /// Lex `bytes` at the stream's known integer width.
    pub(crate) fn new(bytes: &[u8], int_width: RefWidth) -> Self {
        let (tokens, offsets) = lex_payload(bytes, 0, int_width);
        Self { tokens, offsets }
    }

    pub(crate) fn tokens(&self) -> &[Token] {
        &self.tokens
    }

    /// The byte offset of the tag of the token at `position`. The position
    /// after the last token gives the end of the payload.
    pub(crate) fn offset(&self, position: usize) -> Option<usize> {
        self.offsets.get(position).copied()
    }

    /// The byte offset of the value of the tagged token at `position`.
    pub(super) fn value_offset(&self, position: usize) -> Option<usize> {
        self.offset(position)?.checked_add(1)
    }

    /// The knot values of the `pairs` of a scope that starts at `scope_start`.
    pub(super) fn knot_layout(
        &self,
        scope_start: usize,
        pairs: &Range<usize>,
    ) -> Option<KnotLayout> {
        let value_offsets = pairs
            .clone()
            .step_by(2)
            .map(|value| self.value_offset(scope_start + value))
            .collect::<Option<Vec<_>>>()?;
        Some(KnotLayout { value_offsets })
    }
}

/// Modern and legacy spellings of the same intcurve construction.
const INTCURVE_ALIASES: &[(&str, &str)] = &[
    ("blend_int_cur", "bldcur"),
    ("spring_int_cur", "blndsprngcur"),
    ("exact_int_cur", "exactcur"),
    ("law_int_cur", "lawintcur"),
    ("off_int_cur", "offintcur"),
    ("offset_int_cur", "offsetintcur"),
    ("off_surf_int_cur", "offsurfintcur"),
    ("para_silh_int_cur", "parasil"),
    ("par_int_cur", "parcur"),
    ("proj_int_cur", "projcur"),
    ("surf_int_cur", "surfcur"),
    ("int_int_cur", "surfintcur"),
    ("skin_int_cur", "d5c2_cur"),
    ("subset_int_cur", "subsetintcur"),
];

/// A cursor over one record's payload tokens.
///
/// `take_*` methods consume one token or counted group and return its value.
/// A failed type match leaves the cursor position unchanged.
#[derive(Clone, Copy)]
pub struct Cur<'a> {
    toks: &'a [Token],
    pos: usize,
}

impl<'a> Cur<'a> {
    /// A cursor over `toks` starting at token index `pos`.
    pub fn at(toks: &'a [Token], pos: usize) -> Self {
        Self { toks, pos }
    }

    /// Current token index.
    pub fn pos(&self) -> usize {
        self.pos
    }

    /// Move the cursor to token index `pos`.
    pub(super) fn set_pos(&mut self, pos: usize) {
        self.pos = pos;
    }

    /// The full token slice the cursor walks.
    pub(super) fn toks(&self) -> &'a [Token] {
        self.toks
    }

    /// The token at the cursor, without consuming it.
    pub(super) fn peek(&self) -> Option<&'a Token> {
        self.toks.get(self.pos)
    }

    /// Whether the cursor is at the closing token of this complete subtype
    /// span, with no unconsumed field before or token after it.
    pub(super) fn at_scope_end(&self) -> bool {
        self.pos + 1 == self.toks.len()
            && matches!(self.toks.get(self.pos), Some(Token::SubtypeClose))
    }

    /// Consume one token of any kind.
    pub(super) fn bump(&mut self) -> Option<&'a Token> {
        let token = self.toks.get(self.pos)?;
        self.pos += 1;
        Some(token)
    }

    /// The remaining tokens from the cursor onward.
    pub(super) fn rest(&self) -> &'a [Token] {
        self.toks.get(self.pos..).unwrap_or(&[])
    }

    /// Consume the next token when `value` reads it.
    fn take_if<T>(&mut self, value: impl FnOnce(&'a Token) -> Option<T>) -> Option<T> {
        let taken = value(self.peek()?)?;
        self.pos += 1;
        Some(taken)
    }

    pub(super) fn take_f64(&mut self) -> Option<f64> {
        self.take_if(|token| match token {
            Token::Double(value) => Some(*value),
            _ => None,
        })
    }

    pub(super) fn take_long(&mut self) -> Option<i64> {
        self.take_if(|token| match token {
            Token::Long(value) => Some(*value),
            _ => None,
        })
    }

    pub(super) fn take_enum(&mut self) -> Option<i64> {
        self.take_if(|token| match token {
            Token::Enum(value) => Some(*value),
            _ => None,
        })
    }

    pub(super) fn take_bool(&mut self) -> Option<bool> {
        self.take_if(|token| match token {
            Token::True => Some(true),
            Token::False => Some(false),
            _ => None,
        })
    }

    pub(super) fn take_str(&mut self) -> Option<&'a str> {
        self.take_if(|token| match token {
            Token::Str(value) => Some(value.as_str()),
            _ => None,
        })
    }

    /// Consume one payload identifier (`Ident` or `SubIdent`).
    pub(super) fn take_ident(&mut self) -> Option<&'a str> {
        self.take_if(|token| match token {
            Token::Ident(value) | Token::SubIdent(value) => Some(value.as_str()),
            _ => None,
        })
    }

    /// Consume one `0x13` position triple.
    pub(super) fn take_position(&mut self) -> Option<[f64; 3]> {
        self.take_if(|token| match token {
            Token::Position(value) => Some(*value),
            _ => None,
        })
    }

    /// Consume one `0x14` vector triple.
    pub(super) fn take_vector3(&mut self) -> Option<[f64; 3]> {
        self.take_if(|token| match token {
            Token::Vector3(value) => Some(*value),
            _ => None,
        })
    }

    /// Consume a `Long` count followed by that many `Double`s.
    pub(super) fn take_float_array(&mut self) -> Option<Vec<f64>> {
        let mark = self.pos;
        let Some(count) = self.take_long().and_then(|c| usize::try_from(c).ok()) else {
            self.pos = mark;
            return None;
        };
        let mut values = Vec::new();
        for _ in 0..count {
            let Some(value) = self.take_f64() else {
                self.pos = mark;
                return None;
            };
            values.push(value);
        }
        Some(values)
    }

    /// Consume an optional leading boolean, then one `Double`: the range-bound
    /// form whose presence flag some releases serialize and some omit.
    pub(super) fn take_range_value(&mut self) -> Option<f64> {
        let mark = self.pos;
        if matches!(self.peek(), Some(Token::True | Token::False)) {
            self.pos += 1;
        }
        let Some(value) = self.take_f64() else {
            self.pos = mark;
            return None;
        };
        Some(value)
    }

    /// Consume the two bounds of a range. Gives their values and the token
    /// positions of the two numbers.
    pub(super) fn take_range(&mut self) -> Option<([f64; 2], [usize; 2])> {
        let low = self.take_range_value()?;
        let low_position = self.pos - 1;
        let high = self.take_range_value()?;
        Some(([low, high], [low_position, self.pos - 1]))
    }

    /// Consume one optional range bound: `True` + `Double` or a bare `Double`
    /// is a present bound, `False` is an absent bound. The outer `None` is a
    /// parse failure.
    pub(super) fn take_optional_range_value(&mut self) -> Option<Nullable<f64>> {
        let mark = self.pos;
        match self.peek()? {
            Token::True => {
                self.pos += 1;
                let Some(value) = self.take_f64() else {
                    self.pos = mark;
                    return None;
                };
                Some(Nullable::Value(value))
            }
            Token::False => {
                self.pos += 1;
                Some(Nullable::Null)
            }
            Token::Double(_) => self.take_f64().map(Nullable::Value),
            _ => None,
        }
    }
}

/// Read a knot table of `n` `(knot, multiplicity)` pairs from the cursor.
///
/// Expansion adds one to each endpoint multiplicity. The pole count is
/// `sum(mult) - (degree - 1)`.
pub(super) fn take_knot_table(
    cur: &mut Cur<'_>,
    n: usize,
    degree: i64,
) -> Option<(Vec<f64>, usize)> {
    // Each typed pair comes from a complete double and integer field. The
    // retained token boundary provides enough fields for at least n pairs.
    if n > cur.rest().len() / 2 {
        return None;
    }
    let mut values = Vec::with_capacity(n);
    let mut mults = Vec::with_capacity(n);
    for _ in 0..n {
        values.push(cur.take_f64()?);
        mults.push(cur.take_long()?);
    }
    let expansion = checked_knot_layout(&mults, degree)?;
    let mut expanded_cap = 0usize;
    for (index, multiplicity) in mults.iter().enumerate() {
        expanded_cap = expanded_cap.checked_add(
            usize::try_from(*multiplicity).ok()?
                + usize::from(index == 0 || index + 1 == mults.len()),
        )?;
    }
    let mut expanded = Vec::with_capacity(expanded_cap);
    for (index, (value, multiplicity)) in values.iter().zip(&mults).enumerate() {
        let run_length = usize::try_from(*multiplicity).ok()?
            + usize::from(index == 0 || index + 1 == mults.len());
        for _ in 0..run_length {
            expanded.push(*value);
        }
    }
    Some((expanded, expansion.n_poles))
}

/// The B-spline marker at token `pos`, if any.
pub(super) fn marker_at(toks: &[Token], pos: usize) -> Option<BsplineMarker> {
    match toks.get(pos)? {
        Token::Ident(name) if name == "nubs" => Some(BsplineMarker::Nubs),
        Token::Ident(name) if name == "nurbs" => Some(BsplineMarker::Nurbs),
        _ => None,
    }
}

/// Token indices of the `nubs`/`nurbs` markers `toks` itself owns: those
/// outside every construction nested within it. The span's outer
/// `SubtypeOpen` sets the initial nesting depth.
///
/// A `SubtypeClose` with no open scope is a malformed token stream and is
/// refused: pinning the depth at zero would make every later marker read as one
/// this span owns.
pub(super) fn owned_marker_positions(toks: &[Token]) -> Option<Vec<usize>> {
    let (out, balanced) = walk_owned_markers(toks);
    balanced.then_some(out)
}

/// The owned-marker walk, with the balance it observed.
///
/// The second element is `false` when the walk met a `SubtypeClose` that no
/// open in `toks` matches. A balanced stream always answers `true`, so a caller
/// holding a [`SubtypeScope`] reads the first element alone.
fn walk_owned_markers(toks: &[Token]) -> (Vec<usize>, bool) {
    let mut out = Vec::new();
    let mut depth = 0usize;
    // The span's own leading `SubtypeOpen` is skipped, so the close that
    // matches it is the one close this walk admits at depth zero.
    let mut outer = usize::from(matches!(toks.first(), Some(Token::SubtypeOpen)));
    for (pos, token) in toks.iter().enumerate().skip(outer) {
        match token {
            Token::SubtypeOpen => depth += 1,
            Token::SubtypeClose => match depth.checked_sub(1) {
                Some(next) => depth = next,
                None => match outer.checked_sub(1) {
                    Some(next) => outer = next,
                    None => return (out, false),
                },
            },
            _ => {
                if depth == 0 && marker_at(toks, pos).is_some() {
                    out.push(pos);
                }
            }
        }
    }
    (out, true)
}

/// Stack-allocated visited-index set for tiny subtype reference graphs,
/// spilling to [`crate::brep::FastSet`] past 8 entries.
#[derive(Default)]
pub(super) struct SmallSeen {
    inline: [usize; 8],
    len: usize,
    overflow: crate::brep::FastSet<usize>,
}

impl SmallSeen {
    pub(super) fn insert(&mut self, val: usize) -> bool {
        if self.len > self.inline.len() {
            return self.overflow.insert(val);
        }
        if self.inline[..self.len].contains(&val) {
            return false;
        }
        if self.len < self.inline.len() {
            self.inline[self.len] = val;
            self.len += 1;
            return true;
        }
        self.overflow.reserve(self.inline.len() + 1);
        self.overflow.extend(self.inline);
        self.overflow.insert(val);
        self.len += 1;
        true
    }
}

/// Stack-allocated collection of subtype definitions directly owned by a token
/// slice (spilling to a `Vec` only past 8 definitions).
pub(super) struct OwnedDefs<'a> {
    inline: [(usize, &'a str); 8],
    inline_len: usize,
    overflow: Vec<(usize, &'a str)>,
}

impl<'a> OwnedDefs<'a> {
    /// Collect owned subtype definitions from `toks`. Returns `None` on an
    /// unbalanced `SubtypeClose`.
    pub(super) fn collect(toks: &'a [Token]) -> Option<Self> {
        let mut defs = Self {
            inline: [(0, ""); 8],
            inline_len: 0,
            overflow: Vec::new(),
        };
        let mut depth = 0usize;
        for (pos, token) in toks.iter().enumerate() {
            match token {
                Token::SubtypeOpen => {
                    if depth == 0 {
                        if let Some(Token::Ident(name) | Token::SubIdent(name)) = toks.get(pos + 1)
                        {
                            defs.push((pos, name.as_str()));
                        }
                    }
                    depth += 1;
                }
                Token::SubtypeClose => depth = depth.checked_sub(1)?,
                _ => {}
            }
        }
        Some(defs)
    }

    fn push(&mut self, item: (usize, &'a str)) {
        if !self.overflow.is_empty() {
            self.overflow.push(item);
        } else if self.inline_len < self.inline.len() {
            self.inline[self.inline_len] = item;
            self.inline_len += 1;
        } else {
            self.overflow = Vec::with_capacity(self.inline.len() + 4);
            self.overflow.extend_from_slice(&self.inline);
            self.overflow.push(item);
        }
    }

    pub(super) fn as_slice(&self) -> &[(usize, &'a str)] {
        if self.overflow.is_empty() {
            &self.inline[..self.inline_len]
        } else {
            &self.overflow
        }
    }

    #[cfg(test)]
    fn into_vec(self) -> Vec<(usize, &'a str)> {
        if self.overflow.is_empty() {
            self.inline[..self.inline_len].to_vec()
        } else {
            self.overflow
        }
    }

    pub(super) fn construction_subtype(&self) -> Option<String> {
        self.as_slice()
            .iter()
            .map(|(_, name)| *name)
            .find(|name| *name != "ref")
            .map(|name| canonical_intcurve_kind(name).to_owned())
    }
}

/// Token indices and names of the subtype definitions `toks` itself owns: the
/// `SubtypeOpen`s at the outermost nesting level whose next token is an
/// identifier, in order, `ref` included. A definition inside a nested scope
/// belongs to that scope's construction, not to `toks`.
///
/// A `SubtypeClose` with no open scope is a malformed token stream and is
/// refused.
#[cfg(test)]
pub(super) fn owned_subtype_defs(toks: &[Token]) -> Option<Vec<(usize, &str)>> {
    OwnedDefs::collect(toks).map(OwnedDefs::into_vec)
}

/// Token index of the first subtype definition `toks` owns whose name matches
/// one of `names`, with the matched name. Names are tried in order; the first
/// name with a hit wins.
///
/// A construction owns a record through its own definition. Nested definitions
/// belong to their enclosing construction, so this function ignores matching
/// markers in nested scopes.
pub(super) fn find_owned_subtype_marker<'n>(
    toks: &[Token],
    names: &[&'n str],
) -> Option<(usize, &'n str)> {
    let owned = OwnedDefs::collect(toks)?;
    let slice = owned.as_slice();
    names.iter().copied().find_map(|name| {
        slice
            .iter()
            .find(|(_, owned_name)| *owned_name == name)
            .map(|(start, _)| (*start, name))
    })
}

/// The construction `toks` is, under its modern name: the first subtype
/// definition `toks` owns other than `ref`, canonicalized.
pub fn owned_construction_subtype(toks: &[Token]) -> Option<String> {
    OwnedDefs::collect(toks)?.construction_subtype()
}

/// The token span that carries `toks`'s cache, or `None` when the record
/// states none.
///
/// `docs/formats/asm.md`: "the outer non-`ref` procedural subtype owns the
/// record's solved curve or surface cache. A B-spline block inside a subtype
/// nested by that construction belongs to the nested support, source, guide,
/// or child field and is not a candidate for the outer construction's cache."
/// A scope is cache-bearing when it directly owns at least one B-spline
/// marker. The sentence states a construction's ownership, so it decides where
/// the record owns a construction:
///
/// * Exactly one non-`ref` scope the record owns directly is cache-bearing:
///   that scope is the cache span.
/// * More than one is cache-bearing: the record names no single owner, so it
///   states no cache span.
/// * The record owns non-`ref` scopes and none is cache-bearing: the
///   construction's cache is absent. Every remaining block sits in a nested
///   support, source, guide or child scope, which the sentence excludes, so
///   the record states no cache span.
/// * The record owns no non-`ref` scope: it states no construction, so no
///   construction owns its blocks and the record's own stream is the cache
///   span. This last case is the decoder's decision, not the sentence's. The
///   sentence states what a construction owns, so a record that states no
///   construction is outside it. The nearest sentence that bears on it is
///   `docs/formats/asm.md:403`, `exact_int_cur`: "the solved `nubs`/`nurbs`
///   curve cache is the authoritative exact construction payload" — the cache
///   is the record's own payload there — but that sentence names one subtype,
///   and this case covers every record that states no owned construction,
///   including the `ref` forms whose subtype is named in the subtype table. No
///   sentence in `asm.md` states the general case. What states it is the
///   routes that exercise it: the four f3d writer round trips
///   `writer::tests::source_less_nurbs::
///   generated_source_less_face_writes_nurbs_surface_carrier`,
///   `..._writes_rational_nurbs_surface_carrier`,
///   `..._writes_rational_nurbs_edge_curve` and
///   `generated_source_less_multi_face_writes_nurbs_carriers_and_pcurve` in
///   `cadmpeg-codec-f3d`, which encode a source-less NURBS body and decode it
///   back. The written record owns no procedural subtype at all, so its
///   B-spline block is the record's geometry and not a construction's cache.
///   Removing this arm fails all four on `solved carrier`.
///
/// This is the one answer; every reader of a record cache calls it and none
/// states a fallback of its own.
///
/// A malformed token stream is refused, not worked around: `owned_subtype_defs`
/// answers `None` rather than passing over the scope that stated it.
pub(super) fn cache_scope(toks: &[Token]) -> Option<&[Token]> {
    located_cache_scope(toks).map(|(_, scope)| scope)
}

/// [`cache_scope`], with the token index of its first token.
pub(super) fn located_cache_scope(toks: &[Token]) -> Option<(usize, &[Token])> {
    cache_scope_from_owned(toks, &OwnedDefs::collect(toks)?)
}

pub(super) fn cache_scope_from_owned<'t>(
    toks: &'t [Token],
    owned: &OwnedDefs<'_>,
) -> Option<(usize, &'t [Token])> {
    let mut constructions = 0usize;
    let mut cache_bearing = None;
    for &(start, name) in owned.as_slice() {
        if name == "ref" {
            continue;
        }
        constructions += 1;
        let Some(scope) = subtype_span(toks, start) else {
            continue;
        };
        if !scope.owned_marker_positions().is_empty() {
            if cache_bearing.is_some() {
                return None;
            }
            cache_bearing = Some((start, scope.tokens()));
        }
    }
    match (cache_bearing, constructions) {
        (Some(scope), _) => Some(scope),
        (None, 0) => Some((0, toks)),
        (None, _) => None,
    }
}

fn canonical_intcurve_kind(name: &str) -> &str {
    INTCURVE_ALIASES
        .iter()
        .find_map(|(modern, legacy)| (*legacy == name).then_some(*modern))
        .unwrap_or(name)
}

/// Token index of the `intcurve` subtype definition `toks` owns, given the
/// subtype's modern name. The legacy spelling of the same construction is
/// accepted as a second candidate.
pub(super) fn find_owned_intcurve_subtype(toks: &[Token], modern: &str) -> Option<usize> {
    if modern.is_empty() {
        return None;
    }
    let legacy = INTCURVE_ALIASES
        .iter()
        .find_map(|(name, alias)| (*name == modern).then_some(*alias));
    let found = match legacy {
        Some(legacy) => find_owned_subtype_marker(toks, &[modern, legacy]),
        None => find_owned_subtype_marker(toks, &[modern]),
    };
    found.map(|(marker, _)| marker)
}

/// A balanced subtype scope in token space.
///
/// `subtype_span` is the only constructor: the field is private and the type
/// has no `From` and no `Deref`. Every value therefore states one scope whose
/// every `SubtypeClose` has a matching open within the span, and whose final
/// token is the close that balances it. The walks that refuse an unbalanced
/// stream are total over this type.
///
/// The fields are not reachable from another module:
///
/// ```compile_fail
/// use cadmpeg_asm::nurbs::toks::SubtypeScope;
/// use cadmpeg_asm::sab::Token;
///
/// let toks = [Token::SubtypeOpen, Token::SubtypeClose];
/// let scope = SubtypeScope { tokens: &toks[..] };
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SubtypeScope<'a> {
    tokens: &'a [Token],
}

impl<'a> SubtypeScope<'a> {
    /// The scope's tokens, both delimiters included.
    pub fn tokens(&self) -> &'a [Token] {
        self.tokens
    }

    /// The tokens the scope encloses: everything between its opening token and
    /// the close that balances it. For a scope that names a construction the
    /// first of these is the identifier that names it, and the rest are the
    /// fields the construction states.
    ///
    /// Total: `subtype_span` is the only constructor. It refuses unless the
    /// token at `start` is the scope's own `SubtypeOpen`, and it builds
    /// `tokens` as `toks[start..=pos]` with `pos > start`, so the slice holds
    /// at least the opening and the closing delimiter and this range is in
    /// bounds. The proof is the constructor's, not the caller's.
    pub fn interior(&self) -> &'a [Token] {
        &self.tokens[1..self.tokens.len() - 1]
    }

    /// Token indices of the `nubs`/`nurbs` markers the scope itself owns: those
    /// outside every construction nested within it. The scope's outer
    /// `SubtypeOpen` sets the initial nesting depth.
    ///
    /// Direct ownership is the format's rule. `docs/formats/asm.md:395`: "the
    /// outer non-`ref` procedural subtype owns the record's solved curve or
    /// surface cache. A B-spline block inside a subtype nested by that
    /// construction belongs to the nested support, source, guide, or child
    /// field and is not a candidate for the outer construction's cache", and
    /// the owning block's ordinal is fixed "among the B-spline blocks directly
    /// owned by the construction".
    ///
    /// The walk skips one leading `SubtypeOpen`, which over these tokens is the
    /// scope's own. A caller that passed the slice after the scope's name token
    /// instead made the walk skip the open of a *first nested* scope and
    /// collect that nested construction's markers as owned; that shape was the
    /// defect, and no caller states it now.
    ///
    /// Total: the unbalanced stream that `owned_marker_positions` refuses is
    /// a state this type cannot hold.
    pub fn owned_marker_positions(&self) -> Vec<usize> {
        walk_owned_markers(self.tokens).0
    }
}

/// The balanced subtype scope opening at `start`, inclusive of both delimiters.
///
/// `None` unless the token at `start` is a `SubtypeOpen`. A scope opens at its
/// own opening delimiter, so a `start` that names another token names no
/// scope, and the span is then at least two tokens.
pub(super) fn subtype_span(toks: &[Token], start: usize) -> Option<SubtypeScope<'_>> {
    matches!(toks.get(start), Some(Token::SubtypeOpen)).then_some(())?;
    let mut depth = 0usize;
    for (pos, token) in toks.iter().enumerate().skip(start) {
        match token {
            Token::SubtypeOpen => depth += 1,
            Token::SubtypeClose => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    // `pos > start`: reaching depth one needs a `SubtypeOpen`
                    // at or after `start`, so the close that returns depth to
                    // zero is never the token at `start` itself. Both slices
                    // are therefore in range.
                    return Some(SubtypeScope {
                        tokens: toks.get(start..=pos)?,
                    });
                }
            }
            _ => {}
        }
    }
    None
}

/// Subtype-table reference indices in `toks`, in token order: the
/// `{ref N}` form (`SubtypeOpen`, `Ident("ref")`, `Long(N)`) and the bare
/// index form (`SubtypeOpen`, `Long(N)`, `SubtypeClose`).
pub(super) fn subtype_refs(toks: &[Token]) -> impl Iterator<Item = usize> + '_ {
    toks.iter().enumerate().filter_map(|(pos, token)| {
        if !matches!(token, Token::SubtypeOpen) {
            return None;
        }
        match (toks.get(pos + 1), toks.get(pos + 2)) {
            (Some(Token::Ident(name)), Some(Token::Long(index)))
                if name == "ref" && *index >= 0 =>
            {
                usize::try_from(*index).ok()
            }
            (Some(Token::Long(index)), Some(Token::SubtypeClose)) if *index >= 0 => {
                usize::try_from(*index).ok()
            }
            _ => None,
        }
    })
}

/// The subtype scope at payload chunk `chunk_index` with name `expected`.
/// The name `ref` also selects a compact `{N}` subtype-table reference.
pub fn payload_subtype_toks<'r>(
    record: &'r crate::sab::Record,
    chunk_index: usize,
    expected: &str,
) -> Option<SubtypeScope<'r>> {
    let mut chunk = 0usize;
    let mut open = None;
    for (pos, token) in record.tokens.iter().enumerate() {
        if token.is_payload_ident() {
            continue;
        }
        if chunk == chunk_index {
            open = Some(pos);
            break;
        }
        chunk += 1;
    }
    let open = open?;
    if !matches!(record.tokens.get(open), Some(Token::SubtypeOpen)) {
        return None;
    }
    let scope = subtype_span(&record.tokens, open)?;
    match scope.interior() {
        [Token::Long(_)] if expected == "ref" => Some(scope),
        [Token::Ident(name) | Token::SubIdent(name), ..] if name == expected => Some(scope),
        _ => None,
    }
}

struct SubtypeDef {
    tokens: crate::sab::TokenSlice,
    start: usize,
    /// Closing `SubtypeClose` token index (inclusive), or `0` when `from_definitions`
    /// skipped precomputation (a balanced scope never closes at index 0).
    end: usize,
}

/// The name of the subtype definition that opens at token `at`. A definition
/// opens as `SubtypeOpen` followed by an identifier other than `ref`, at any
/// nesting depth. `{ref N}` names the `N`-th definition of the stream.
#[must_use]
pub fn definition_name(toks: &[Token], at: usize) -> Option<&str> {
    match toks.get(at..)? {
        [Token::SubtypeOpen, Token::Ident(name) | Token::SubIdent(name), ..] if name != "ref" => {
            Some(name)
        }
        _ => None,
    }
}

/// The record position and the token index of every subtype definition of a
/// stream, in stream order.
pub(crate) fn definitions(
    records: &[crate::sab::Record],
) -> impl Iterator<Item = (usize, usize)> + '_ {
    records.iter().enumerate().flat_map(|(owner, record)| {
        let tokens = &record.tokens;
        let candidates = if tokens.has_subtype_open() {
            0..tokens.len()
        } else {
            0..0
        };
        candidates
            .filter(|&at| definition_name(tokens, at).is_some())
            .map(move |at| (owner, at))
    })
}

/// Token positions of the stream's subtype definitions, in stream order.
///
/// `{ref N}` references resolve to the `N`-th entry. Each entry holds the owning record's shared payload tokens and the
/// definition's token index within them, so resolution needs no side channel
/// back to the record table.
pub struct SubtypeTable {
    defs: Vec<SubtypeDef>,
    /// The stream's ASM save format version from the `asmheader` record. Tokens
    /// omit this value, so the table carries it into token-space decoders.
    save_format_version: Option<u32>,
}

impl SubtypeTable {
    /// Build the table over each framed record's payload tokens, in order.
    pub fn from_records(records: &[crate::sab::Record]) -> Self {
        let parallelism = cadmpeg_core::parallelism();
        if records.len() >= 4_096 && parallelism > 1 {
            let workers = parallelism.min(12);
            let chunk_len = records.len().div_ceil(workers);
            let chunk_count = records.len().div_ceil(chunk_len);
            let chunks = cadmpeg_core::parallelism::Schedule::at_once(workers).map(
                chunk_count,
                |chunk_idx| {
                    let start = chunk_idx * chunk_len;
                    let end = records.len().min(start + chunk_len);
                    let mut local_defs = Vec::new();
                    let mut open_stack = Vec::new();
                    for record in &records[start..end] {
                        Self::push_record_defs(&mut local_defs, &mut open_stack, record);
                    }
                    local_defs
                },
            );
            let total: usize = chunks.iter().map(Vec::len).sum();
            let mut defs = Vec::with_capacity(total);
            for mut chunk in chunks {
                defs.append(&mut chunk);
            }
            return Self {
                defs,
                save_format_version: None,
            };
        }
        Self::collect(records)
    }

    /// Build the table over borrowed records without cloning the record table.
    pub fn from_record_refs(records: &[&crate::sab::Record]) -> Self {
        Self::collect(records.iter().copied())
    }

    fn collect<'r>(records: impl IntoIterator<Item = &'r crate::sab::Record>) -> Self {
        let mut defs = Vec::new();
        let mut open_stack = Vec::new();
        for record in records {
            Self::push_record_defs(&mut defs, &mut open_stack, record);
        }
        Self {
            defs,
            save_format_version: None,
        }
    }

    fn push_record_defs(
        defs: &mut Vec<SubtypeDef>,
        open_stack: &mut Vec<Option<usize>>,
        record: &crate::sab::Record,
    ) {
        if !record.tokens.has_subtype_open() {
            return;
        }
        open_stack.clear();
        for (pos, token) in record.tokens.iter().enumerate() {
            match token {
                Token::SubtypeOpen => {
                    let def_idx = definition_name(&record.tokens, pos).map(|_| {
                        defs.push(SubtypeDef {
                            tokens: record.tokens.clone(),
                            start: pos,
                            end: 0,
                        });
                        defs.len() - 1
                    });
                    open_stack.push(def_idx);
                }
                Token::SubtypeClose => {
                    if let Some(Some(def_idx)) = open_stack.pop() {
                        defs[def_idx].end = pos;
                    }
                }
                _ => {}
            }
        }
    }

    /// Build from definition token positions in complete record-table order.
    /// Each pair names the owning payload and its opening subtype token.
    pub fn from_definitions(defs: Vec<(crate::sab::TokenSlice, usize)>) -> Self {
        Self {
            defs: defs
                .into_iter()
                .map(|(tokens, start)| SubtypeDef {
                    tokens,
                    start,
                    end: 0,
                })
                .collect(),
            save_format_version: None,
        }
    }

    /// Attach the stream's ASM save format version.
    #[must_use]
    pub fn with_save_format_version(mut self, version: Option<u32>) -> Self {
        self.save_format_version = version;
        self
    }

    /// The stream's ASM save format version, when known.
    pub(super) fn save_format_version(&self) -> Option<u32> {
        self.save_format_version
    }

    /// The balanced scope of definition `index`, sliced from its owning record.
    pub(super) fn span(&self, index: usize) -> Option<SubtypeScope<'_>> {
        let def = self.defs.get(index)?;
        if def.end != 0 {
            return Some(SubtypeScope {
                tokens: def.tokens.get(def.start..=def.end)?,
            });
        }
        subtype_span(&def.tokens, def.start)
    }
}

/// Admit every subtype-reference walk before semantic candidates read the
/// table. A walk from a record holds one policy depth guard per definition on
/// its path, so the deepest walk any record can take must fit the policy.
#[cfg(test)]
pub(crate) fn admit_subtype_references(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[impl AsRef<crate::sab::Record>],
    table: &SubtypeTable,
) -> Result<(), cadmpeg_core::CodecError> {
    admit_subtype_references_with(ctx, records, table, &mut ReferenceReach::new(table))
}

/// [`admit_subtype_references`] with the reaches of the definitions of
/// `table` that `reach` has walked.
#[cfg(test)]
pub(crate) fn admit_subtype_references_with(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[impl AsRef<crate::sab::Record>],
    table: &SubtypeTable,
    reach: &mut ReferenceReach,
) -> Result<(), cadmpeg_core::CodecError> {
    if table.defs.is_empty() {
        return Ok(());
    }
    let mut guards = Vec::new();
    for record in records.iter().map(AsRef::as_ref) {
        for index in subtype_refs(&record.tokens) {
            let depth = reach.of(table, index);
            while guards.len() < depth {
                guards.push(ctx.enter_nested("follow ASM subtype reference")?);
            }
        }
    }
    Ok(())
}

/// [`admit_subtype_references_with`] skipping records without `SubtypeOpen`.
pub(crate) fn admit_subtype_references_with_flags(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[impl AsRef<crate::sab::Record>],
    flags: &[u8],
    subtype_flag: u8,
    table: &SubtypeTable,
    reach: &mut ReferenceReach,
) -> Result<(), cadmpeg_core::CodecError> {
    if table.defs.is_empty() {
        return Ok(());
    }
    let mut guards = Vec::new();
    for (record, &flag) in records.iter().map(AsRef::as_ref).zip(flags) {
        if flag & subtype_flag == 0 {
            continue;
        }
        for index in subtype_refs(&record.tokens) {
            let depth = reach.of(table, index);
            while guards.len() < depth {
                guards.push(ctx.enter_nested("follow ASM subtype reference")?);
            }
        }
    }
    Ok(())
}

const UNVISITED: usize = usize::MAX;

/// The longest reference walk from each definition: the definitions on the
/// longest chain it reaches, where a reference cycle counts each of its
/// definitions once, since a walk enters a definition at most once.
///
/// Definitions are explored lazily on first reference in strongly connected
/// components (iterative Tarjan); zero memory is allocated until a reference is
/// actually resolved.
pub(crate) struct ReferenceReach {
    def_count: usize,
    local: crate::brep::FastMap<usize, usize>,
    global: Vec<usize>,
    order: Vec<usize>,
    low: Vec<usize>,
    on_stack: Vec<bool>,
    component: Vec<usize>,
    edges: Vec<Vec<usize>>,
    followed: Vec<bool>,
    reach: Vec<usize>,
    next_order: usize,
}

impl ReferenceReach {
    pub(crate) fn new(table: &SubtypeTable) -> Self {
        Self {
            def_count: table.defs.len(),
            local: crate::brep::FastMap::default(),
            global: Vec::new(),
            order: Vec::new(),
            low: Vec::new(),
            on_stack: Vec::new(),
            component: Vec::new(),
            edges: Vec::new(),
            followed: Vec::new(),
            reach: Vec::new(),
            next_order: 0,
        }
    }

    fn intern(&mut self, global_idx: usize) -> usize {
        if let Some(&local_idx) = self.local.get(&global_idx) {
            return local_idx;
        }
        let local_idx = self.global.len();
        self.local.insert(global_idx, local_idx);
        self.global.push(global_idx);
        self.order.push(UNVISITED);
        self.low.push(0);
        self.on_stack.push(false);
        self.component.push(UNVISITED);
        self.edges.push(Vec::new());
        self.followed.push(false);
        local_idx
    }

    /// The reach of definition `index`; zero for an index the table does not
    /// hold as a balanced scope, which no walk follows.
    pub(crate) fn of(&mut self, table: &SubtypeTable, index: usize) -> usize {
        if index >= self.def_count {
            return 0;
        }
        let local_idx = self.intern(index);
        if self.order[local_idx] == UNVISITED {
            self.explore(table, local_idx);
        }
        let component = self.component[local_idx];
        if component == UNVISITED {
            0
        } else {
            self.reach[component]
        }
    }

    fn visit(&mut self, table: &SubtypeTable, local_idx: usize, stack: &mut Vec<usize>) {
        self.order[local_idx] = self.next_order;
        self.low[local_idx] = self.next_order;
        self.next_order += 1;
        stack.push(local_idx);
        self.on_stack[local_idx] = true;
        let global_idx = self.global[local_idx];
        if let Some(scope) = table.span(global_idx) {
            self.followed[local_idx] = true;
            let mut targets = Vec::new();
            for target in subtype_refs(scope.tokens()) {
                if target < self.def_count {
                    targets.push(self.intern(target));
                }
            }
            self.edges[local_idx] = targets;
        }
    }

    fn explore(&mut self, table: &SubtypeTable, root: usize) {
        let mut stack = Vec::new();
        self.visit(table, root, &mut stack);
        let mut frames = vec![(root, 0usize)];
        while let Some(&mut (index, ref mut position)) = frames.last_mut() {
            if let Some(&target) = self.edges[index].get(*position) {
                *position += 1;
                let order = self.order[target];
                if order == UNVISITED {
                    self.visit(table, target, &mut stack);
                    frames.push((target, 0));
                } else if self.on_stack[target] {
                    self.low[index] = self.low[index].min(order);
                }
                continue;
            }
            frames.pop();
            if let Some(&(parent, _)) = frames.last() {
                self.low[parent] = self.low[parent].min(self.low[index]);
            }
            if self.low[index] == self.order[index] {
                self.close_component(index, &mut stack);
            }
        }
    }

    fn close_component(&mut self, root: usize, stack: &mut Vec<usize>) {
        let component = self.reach.len();
        let mut members = Vec::new();
        while let Some(member) = stack.pop() {
            self.on_stack[member] = false;
            self.component[member] = component;
            members.push(member);
            if member == root {
                break;
            }
        }
        let mut below = 0;
        let mut followed = 0;
        for &member in &members {
            followed += usize::from(self.followed[member]);
            for &target in &self.edges[member] {
                let other = self.component[target];
                if other != UNVISITED && other != component {
                    below = below.max(self.reach[other]);
                }
            }
        }
        self.reach.push(followed + below);
    }
}

/// Lex a bare byte span (a subtype scope or block without a record name or
/// terminator) into payload tokens, for tests that build byte fixtures.
///
/// # Errors
///
/// Refuses malformed tokens and bytes that frame as more than one record.
#[cfg(any(test, feature = "test-support"))]
pub fn lex_test_span(
    bytes: &[u8],
    ref_width: RefWidth,
) -> Result<crate::sab::TokenSlice, crate::stream_error::StreamError> {
    let mut wrapped = vec![0x0d, 1, b'x'];
    wrapped.extend_from_slice(bytes);
    wrapped.push(0x11);
    let records = crate::test_support::sab::frame(&wrapped, 0, wrapped.len(), ref_width)?;
    let [record]: [crate::sab::Record; 1] =
        records
            .try_into()
            .map_err(|records: Vec<_>| crate::stream_error::StreamError {
                format: crate::stream_error::StreamFormat::Binary,
                offset: 0,
                reason: format!(
                    "bare payload frames as {} records, expected one",
                    records.len()
                ),
            })?;
    Ok(record.tokens)
}

/// Build a [`SubtypeTable`] over a bare byte span, for tests.
#[cfg(any(test, feature = "test-support"))]
pub fn test_table(
    bytes: &[u8],
    ref_width: RefWidth,
) -> Result<SubtypeTable, crate::stream_error::StreamError> {
    let record = crate::sab::Record {
        index: 0,
        name: String::new(),
        tokens: lex_test_span(bytes, ref_width)?,
        offset: 0,
        len: 0,
    };
    Ok(SubtypeTable::from_records(&[record]))
}

#[cfg(test)]
mod tests {
    use super::{
        cache_scope, find_owned_intcurve_subtype, lex_test_span, marker_at,
        owned_construction_subtype, owned_marker_positions, owned_subtype_defs, subtype_refs,
        subtype_span, test_table, Cur,
    };
    use crate::kernel_header::RefWidth;
    use crate::nurbs::reader::BsplineMarker;
    use crate::sab::Token;

    /// A `defm_int_cur` record whose bend data nests a complete `int_int_cur`
    /// construction is the deformable curve, not the intersection: the
    /// intersection belongs to the construction the record embeds.
    #[test]
    fn a_nested_intcurve_construction_does_not_own_the_record() {
        let tokens = [
            Token::SubtypeOpen,
            Token::Ident("defm_int_cur".into()),
            Token::Long(0),
            Token::SubtypeOpen,
            Token::Ident("int_int_cur".into()),
            Token::SubtypeClose,
            Token::SubtypeClose,
        ];
        assert_eq!(
            find_owned_intcurve_subtype(&tokens, "defm_int_cur"),
            Some(0)
        );
        assert_eq!(find_owned_intcurve_subtype(&tokens, "int_int_cur"), None);
        assert_eq!(
            owned_construction_subtype(&tokens).as_deref(),
            Some("defm_int_cur")
        );
    }

    #[test]
    fn subtype_reference_walk_refuses_depth_before_following_next_definition() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
        use cadmpeg_core::CodecError;

        let records: Vec<crate::sab::Record> = (0..3)
            .map(|index| {
                let mut tokens = vec![Token::SubtypeOpen, Token::Ident("node".into())];
                if index < 2 {
                    tokens.extend([
                        Token::SubtypeOpen,
                        Token::Ident("ref".into()),
                        Token::Long(index + 1),
                        Token::SubtypeClose,
                    ]);
                }
                tokens.push(Token::SubtypeClose);
                crate::sab::Record {
                    index: usize::try_from(index).expect("test value fits"),
                    name: "node".into(),
                    tokens: tokens.into(),
                    offset: 0,
                    len: 0,
                }
            })
            .collect();
        let table = super::SubtypeTable::from_records(&records);
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 1;
        let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &policy).unwrap();
        let error = super::admit_subtype_references(&ctx, &records, &table)
            .expect_err("second followed reference exceeds depth one");
        let CodecError::ResourceLimit(limit) = error else {
            panic!("expected resource refusal, got {error:?}");
        };
        assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
        assert_eq!(limit.operation, "follow ASM subtype reference");

        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &policy).unwrap();
        super::admit_subtype_references(&ctx, &records, &table)
            .expect("admit the finite subtype reference chain");
    }

    fn reference_record(index: usize, tokens: Vec<Token>) -> crate::sab::Record {
        crate::test_support::sab::record(index, "node", tokens)
    }

    fn reference(index: i64) -> [Token; 4] {
        [
            Token::SubtypeOpen,
            Token::Ident("ref".into()),
            Token::Long(index),
            Token::SubtypeClose,
        ]
    }

    #[test]
    fn many_records_sharing_one_large_definition_admit_in_linear_time() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        // Walking the definition again per record would read 2^33 tokens.
        const RECORDS: usize = 1 << 16;
        const TOKENS: i64 = 1 << 16;
        let mut definition = vec![Token::SubtypeOpen, Token::Ident("large".into())];
        definition.extend((0..TOKENS).map(Token::Long));
        definition.push(Token::SubtypeClose);
        let mut records = vec![reference_record(0, definition)];
        records.extend((1..=RECORDS).map(|index| reference_record(index, reference(0).to_vec())));
        let table = super::SubtypeTable::from_records(&records);
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 1;
        let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &policy).unwrap();
        super::admit_subtype_references(&ctx, &records, &table).unwrap();
        assert!(ctx.finish_session().is_ok());
    }

    #[test]
    fn a_reference_cycle_holds_each_of_its_definitions_once() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        // Definitions 0 and 1 reference each other; a record enters at 1.
        let node = |target| {
            let mut tokens = vec![Token::SubtypeOpen, Token::Ident("node".into())];
            tokens.extend(reference(target));
            tokens.push(Token::SubtypeClose);
            tokens
        };
        let records = vec![
            reference_record(0, node(1)),
            reference_record(1, node(0)),
            reference_record(2, reference(1).to_vec()),
        ];
        let table = super::SubtypeTable::from_records(&records);
        for (depth, admitted) in [(1, false), (2, true)] {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::service();
            policy.limits.max_recursion_depth = depth;
            let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &policy).unwrap();
            assert_eq!(
                super::admit_subtype_references(&ctx, &records, &table).is_ok(),
                admitted
            );
        }
    }

    #[test]
    fn reaches_kept_across_tables_admit_each_table_as_its_own_reaches_do() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        // Definitions 0 -> 1 -> 2 form a chain; one table enters it at 0, the
        // other at 2.
        let node = |target: Option<i64>| {
            let mut tokens = vec![Token::SubtypeOpen, Token::Ident("node".into())];
            tokens.extend(target.into_iter().flat_map(reference));
            tokens.push(Token::SubtypeClose);
            tokens
        };
        let definitions = [
            reference_record(0, node(Some(1))),
            reference_record(1, node(Some(2))),
            reference_record(2, node(None)),
        ];
        let table = super::SubtypeTable::from_records(&definitions);
        let deep = [reference_record(3, reference(0).to_vec())];
        let shallow = [reference_record(4, reference(2).to_vec())];
        let admits =
            |records: &[crate::sab::Record], reach: &mut super::ReferenceReach, depth: u64| {
                let arena = DecodeArena::new();
                let mut policy = DecodePolicy::service();
                policy.limits.max_recursion_depth = depth;
                let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &policy).unwrap();
                super::admit_subtype_references_with(&ctx, records, &table, reach).is_ok()
            };
        for (first, second, depth) in [(&deep, &shallow, 1), (&shallow, &deep, 3)] {
            let mut kept = super::ReferenceReach::new(&table);
            assert!(admits(first, &mut kept, 3));
            for depth in [depth - 1, depth] {
                assert_eq!(
                    admits(second, &mut kept, depth),
                    admits(second, &mut super::ReferenceReach::new(&table), depth),
                );
            }
            assert!(admits(second, &mut kept, depth));
            assert!(!admits(second, &mut kept, depth - 1));
        }
    }

    #[test]
    fn supplied_definitions_preserve_global_order_and_admit_external_references() {
        use crate::sab::Record;
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        let payload: crate::sab::TokenSlice = vec![
            Token::SubtypeOpen,
            Token::Ident("first".into()),
            Token::SubtypeClose,
            Token::SubtypeOpen,
            Token::Ident("second".into()),
            Token::SubtypeClose,
        ]
        .into();
        let table = super::SubtypeTable::from_definitions(vec![(payload.clone(), 3), (payload, 0)])
            .with_save_format_version(Some(23100));
        assert_eq!(
            table.span(0).unwrap().interior(),
            &[Token::Ident("second".into())]
        );
        assert_eq!(
            table.span(1).unwrap().interior(),
            &[Token::Ident("first".into())]
        );
        assert_eq!(table.save_format_version(), Some(23100));
        let subset = [Record {
            index: 8,
            name: "unused".into(),
            offset: 0,
            len: 0,
            tokens: vec![
                Token::SubtypeOpen,
                Token::Ident("ref".into()),
                Token::Long(1),
                Token::SubtypeClose,
            ]
            .into(),
        }];
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 0;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        assert!(super::admit_subtype_references(&ctx, &subset, &table).is_err());
        assert!(super::admit_subtype_references(
            &ctx,
            &subset,
            &super::SubtypeTable::from_records(&subset)
        )
        .is_ok());
    }

    fn ident(name: &str) -> Token {
        Token::Ident(name.into())
    }

    #[test]
    fn bare_payload_admission_preserves_empty_and_single_token_payloads() {
        for width in [RefWidth::Four, RefWidth::Eight] {
            assert!(lex_test_span(&[], width).unwrap().is_empty());
            assert_eq!(&*lex_test_span(&[0x0a], width).unwrap(), &[Token::True]);
        }
    }

    #[test]
    fn bare_payload_admission_refuses_truncated_tokens() {
        for width in [RefWidth::Four, RefWidth::Eight] {
            assert!(lex_test_span(&[0x06], width).is_err());
            assert!(test_table(&[0x06], width).is_err());
        }
    }

    #[test]
    fn bare_payload_admission_refuses_an_extra_record() {
        for width in [RefWidth::Four, RefWidth::Eight] {
            let bytes = [0x11, 0x0d, 1, b'y'];
            let error = lex_test_span(&bytes, width).unwrap_err();
            assert!(error.reason.contains("2 records"), "{error}");
            assert!(test_table(&bytes, width).is_err());
        }
    }

    #[test]
    fn cursor_take_methods_do_not_advance_on_mismatch() {
        let toks = [Token::Double(2.5), Token::True, Token::Long(7)];
        let mut cur = Cur::at(&toks, 0);
        assert_eq!(cur.take_long(), None);
        assert_eq!(cur.take_f64(), Some(2.5));
        assert_eq!(cur.take_bool(), Some(true));
        assert_eq!(cur.take_long(), Some(7));
        assert_eq!(cur.bump(), None);
    }

    #[test]
    fn float_array_restores_position_on_a_truncated_body() {
        let toks = [Token::Long(2), Token::Double(1.0), Token::True];
        let mut cur = Cur::at(&toks, 0);
        assert_eq!(cur.take_float_array(), None);
        assert_eq!(cur.pos(), 0);
    }

    #[test]
    fn scope_end_requires_the_terminal_close() {
        let toks = [Token::SubtypeOpen, ident("x"), Token::SubtypeClose];
        assert!(Cur::at(&toks, 2).at_scope_end());
        assert!(!Cur::at(&toks, 1).at_scope_end());

        let trailing = [
            Token::SubtypeOpen,
            ident("x"),
            Token::SubtypeClose,
            Token::Double(1.0),
        ];
        assert!(!Cur::at(&trailing, 2).at_scope_end());
    }

    #[test]
    fn owned_defs_skip_nested_constructions() {
        // The ref belongs to the nested `ref` scope.
        let toks = [
            Token::SubtypeOpen,
            ident("exactcur"),
            Token::SubtypeOpen,
            ident("ref"),
            Token::Long(3),
            Token::SubtypeClose,
            Token::SubtypeClose,
        ];
        assert_eq!(owned_subtype_defs(&toks), Some(vec![(0, "exactcur")]));
        assert_eq!(subtype_refs(&toks).collect::<Vec<_>>(), vec![3]);
        assert_eq!(
            owned_construction_subtype(&toks),
            Some("exact_int_cur".to_string())
        );
        assert_eq!(
            subtype_span(&toks, 2).map(|scope| scope.tokens()),
            Some(&toks[2..=5])
        );
    }

    #[test]
    fn owned_markers_ignore_nested_scopes_and_a_leading_open() {
        let toks = [
            Token::SubtypeOpen,
            ident("nubs"),
            Token::SubtypeOpen,
            ident("nurbs"),
            Token::SubtypeClose,
        ];
        // Leading open is the span's own scope: the first `nubs` is owned, the
        // `nurbs` inside the nested scope is not.
        assert_eq!(owned_marker_positions(&toks), Some(vec![1]));
        assert_eq!(marker_at(&toks, 1), Some(BsplineMarker::Nubs));
        assert_eq!(marker_at(&toks, 3), Some(BsplineMarker::Nurbs));
    }

    #[test]
    fn a_scope_yields_its_owned_markers_with_no_refusal_to_answer() {
        // Two nested constructions inside one scope. The call binds a
        // `Vec<usize>` directly: `SubtypeScope::owned_marker_positions` states
        // no `Option`, because the type has already proven the balance the
        // raw-stream walk refuses.
        let toks = [
            Token::SubtypeOpen,
            ident("exactcur"),
            ident("nubs"),
            Token::SubtypeOpen,
            ident("ref"),
            Token::SubtypeOpen,
            ident("nurbs"),
            Token::SubtypeClose,
            Token::SubtypeClose,
            ident("nurbs"),
            Token::SubtypeClose,
        ];
        let scope = subtype_span(&toks, 0).expect("balanced scope");
        let owned: Vec<usize> = scope.owned_marker_positions();
        assert_eq!(owned, vec![2, 9]);
        assert_eq!(scope.tokens(), &toks[..]);
    }

    /// A scope opens at its own `SubtypeOpen`. An index that names another
    /// token names no scope, so `interior()` is total by construction: the
    /// constructor never hands back a span whose first token is not the open.
    #[test]
    fn a_span_that_does_not_open_at_start_is_not_a_scope() {
        let toks = [
            ident("x"),
            Token::SubtypeOpen,
            ident("exactcur"),
            Token::SubtypeClose,
        ];

        assert_eq!(subtype_span(&toks, 0), None);
        assert_eq!(subtype_span(&toks, 2), None);
        assert_eq!(subtype_span(&toks, 3), None);
        assert_eq!(subtype_span(&toks, 4), None);
        let scope = subtype_span(&toks, 1).expect("balanced scope");
        assert_eq!(scope.tokens(), &toks[1..=3]);
        assert_eq!(scope.interior(), &toks[2..3]);
    }

    #[test]
    fn a_first_nested_scope_does_not_own_the_outer_scopes_markers() {
        // The interior opens with a nested marker-bearing construction. Only
        // the outer scope's own `nurbs` is directly owned; the nested `nubs`
        // belongs to the nested construction (`docs/formats/asm.md:395`).
        let toks = [
            Token::SubtypeOpen,
            ident("exactcur"),
            Token::SubtypeOpen,
            ident("support"),
            ident("nubs"),
            Token::SubtypeClose,
            ident("nurbs"),
            Token::SubtypeClose,
        ];
        let scope = subtype_span(&toks, 0).expect("balanced scope");
        assert_eq!(scope.owned_marker_positions(), vec![6]);
        assert_eq!(scope.interior(), &toks[1..7]);

        // The slice after the scope's name token opens with the nested scope,
        // so the free walk skips that nested open and reports the nested
        // marker as owned. That is the shape the scope type replaces.
        assert_eq!(owned_marker_positions(&toks[2..7]), Some(vec![2, 4]));
    }

    #[test]
    fn one_cache_bearing_scope_is_the_cache_scope_and_two_are_ambiguous() {
        // `exactcur` owns a `nubs` marker; the `ref` scope is skipped by name.
        let one = [
            Token::SubtypeOpen,
            ident("exactcur"),
            ident("nubs"),
            Token::SubtypeClose,
            Token::SubtypeOpen,
            ident("ref"),
            Token::Long(3),
            Token::SubtypeClose,
        ];
        assert_eq!(cache_scope(&one), Some(&one[0..=3]));

        // A second scope owning a marker leaves no unique carrier.
        let two = [
            Token::SubtypeOpen,
            ident("exactcur"),
            ident("nubs"),
            Token::SubtypeClose,
            Token::SubtypeOpen,
            ident("exactcur"),
            ident("nurbs"),
            Token::SubtypeClose,
        ];
        assert_eq!(cache_scope(&two), None);

        // A scope owning no marker is not a candidate, and leaves the one
        // that does as the answer.
        let bare = [
            Token::SubtypeOpen,
            ident("exactcur"),
            Token::SubtypeClose,
            Token::SubtypeOpen,
            ident("exactcur"),
            ident("nubs"),
            Token::SubtypeClose,
        ];
        assert_eq!(cache_scope(&bare), Some(&bare[3..=6]));
    }

    #[test]
    fn an_unbalanced_close_refuses_the_cache_scope_rather_than_moving_to_another() {
        // The stream states one close more than it opens, so no scope is
        // chosen at all.
        let toks = [
            Token::SubtypeOpen,
            ident("exactcur"),
            ident("nubs"),
            Token::SubtypeClose,
            Token::SubtypeClose,
            Token::SubtypeOpen,
            ident("exactcur"),
            ident("nurbs"),
            Token::SubtypeClose,
        ];
        assert_eq!(owned_subtype_defs(&toks), None);
        assert_eq!(cache_scope(&toks), None);
    }

    #[test]
    fn one_unbalanced_close_refuses_the_owned_walks() {
        // One close more than the stream opens. Everything after it sits
        // outside every scope, so a walk that pinned the depth at zero
        // reported the trailing `nurbs` as a marker this span owns.
        let toks = [
            Token::SubtypeOpen,
            ident("exactcur"),
            Token::SubtypeOpen,
            ident("ref"),
            Token::SubtypeClose,
            Token::SubtypeClose,
            Token::SubtypeClose,
            ident("nurbs"),
        ];
        assert_eq!(owned_marker_positions(&toks), None);
        assert_eq!(owned_subtype_defs(&toks), None);
    }
    #[test]
    fn subtype_table_walks_wide_strings_at_the_stream_ref_width() {
        fn t_ident(b: &mut Vec<u8>, s: &str) {
            b.push(0x0d);
            b.push(u8::try_from(s.len()).expect("test value fits"));
            b.extend_from_slice(s.as_bytes());
        }

        for ref_width in [
            crate::kernel_header::RefWidth::Four,
            crate::kernel_header::RefWidth::Eight,
        ] {
            // The last four payload bytes spell a definition opening. Only a walker
            // that consumes the length prefix at `ref_width` steps past them.
            let payload = [b'0', b'1', b'2', b'3', 0x0f, 0x0d, 0x01, b'x'];

            let mut active = Vec::new();
            t_ident(&mut active, "tspl");
            active.push(0x09);
            active.extend_from_slice(&payload.len().to_le_bytes()[..ref_width.bytes()]);
            active.extend_from_slice(&payload);
            active.extend_from_slice(b"\x0f\x0d\x08real_def\x10");
            active.push(0x11);

            let records = crate::test_support::sab::frame(&active, 0, active.len(), ref_width)
                .expect("wide-string record frames at its declared width");
            let table = super::SubtypeTable::from_records(&records);
            assert_eq!(table.defs.len(), 1);
            assert!(matches!(table.span(0).expect("real definition").tokens(),
            [Token::SubtypeOpen, Token::Ident(name), Token::SubtypeClose] if name == "real_def"));
        }
    }

    #[test]
    fn sparse_reference_reach_matches_dense_tarjan_on_cycles_and_large_tables() {
        fn ref_def(refs: &[i64]) -> (crate::sab::TokenSlice, usize) {
            let mut toks = vec![Token::SubtypeOpen, ident("holder")];
            for &r in refs {
                toks.push(Token::SubtypeOpen);
                toks.push(ident("ref"));
                toks.push(Token::Long(r));
                toks.push(Token::SubtypeClose);
            }
            toks.push(Token::SubtypeClose);
            (toks.into(), 0)
        }

        // Exact eager dense Tarjan oracle across every entry 0..n.
        fn dense_tarjan_reach(table: &super::SubtypeTable) -> Vec<usize> {
            let n = table.defs.len();
            let mut edges = vec![Vec::new(); n];
            let mut has_scope = vec![false; n];
            for i in 0..n {
                if let Some(scope) = table.span(i) {
                    has_scope[i] = true;
                    edges[i] = super::subtype_refs(scope.tokens())
                        .filter(|&t| t < n)
                        .collect();
                }
            }
            let mut order = vec![usize::MAX; n];
            let mut low = vec![0usize; n];
            let mut on_stack = vec![false; n];
            let mut comp = vec![usize::MAX; n];
            let mut comp_reach = Vec::new();
            let mut next_order = 0usize;
            let mut stack = Vec::new();
            for start in 0..n {
                if order[start] != usize::MAX {
                    continue;
                }
                order[start] = next_order;
                low[start] = next_order;
                next_order += 1;
                stack.push(start);
                on_stack[start] = true;
                let mut frames = vec![(start, 0usize)];
                while let Some(&mut (u, ref mut pos)) = frames.last_mut() {
                    if let Some(&v) = edges[u].get(*pos) {
                        *pos += 1;
                        if order[v] == usize::MAX {
                            order[v] = next_order;
                            low[v] = next_order;
                            next_order += 1;
                            stack.push(v);
                            on_stack[v] = true;
                            frames.push((v, 0));
                        } else if on_stack[v] {
                            low[u] = low[u].min(order[v]);
                        }
                        continue;
                    }
                    frames.pop();
                    if let Some(&(parent, _)) = frames.last() {
                        low[parent] = low[parent].min(low[u]);
                    }
                    if low[u] == order[u] {
                        let c = comp_reach.len();
                        let mut members = Vec::new();
                        while let Some(m) = stack.pop() {
                            on_stack[m] = false;
                            comp[m] = c;
                            members.push(m);
                            if m == u {
                                break;
                            }
                        }
                        let mut below = 0usize;
                        let mut followed = 0usize;
                        for &m in &members {
                            followed += usize::from(has_scope[m]);
                            for &t in &edges[m] {
                                let other = comp[t];
                                if other != usize::MAX && other != c {
                                    below = below.max(comp_reach[other]);
                                }
                            }
                        }
                        comp_reach.push(followed + below);
                    }
                }
            }
            (0..n).map(|i| comp_reach[comp[i]]).collect()
        }

        // Build a large table (2048 defs) with chains, diamonds, self-cycle, 3-cycle, and orphans.
        let count = 2048_usize;
        let mut defs = Vec::with_capacity(count);
        for idx in 0..count {
            let refs: Vec<i64> = match idx {
                0 => vec![1, 2],
                1 => vec![3],
                2 => vec![3],
                3 => vec![],
                4 => vec![4],    // self cycle
                5 => vec![6, 3], // cycle + tail
                6 => vec![7],    // 3-cycle: 5 -> 6 -> 7 -> 5
                7 => vec![5],
                8 => vec![5, 4, 9999], // links into cycle + self-cycle + OOB ref
                _ if idx < 1200 => vec![],
                _ if idx + 1 < count && idx % 17 == 0 => vec![i64::try_from(idx + 1).expect("idx")],
                _ => vec![],
            };
            defs.push(ref_def(&refs));
        }

        let table = super::SubtypeTable::from_definitions(defs);
        let want = dense_tarjan_reach(&table);
        let mut sparse = super::ReferenceReach::new(&table);
        assert!(
            sparse.global.is_empty(),
            "lazy reach must allocate nothing before queries"
        );

        // Zero-{ref} fast check: querying out-of-range allocates nothing.
        assert_eq!(sparse.of(&table, 9999), 0);
        assert!(sparse.global.is_empty());

        for probe in [0, 1, 2, 3, 4, 5, 6, 7, 8, 1190, 1207, 1224, 2047] {
            assert_eq!(
                sparse.of(&table, probe),
                want[probe],
                "mismatch at definition index {probe}"
            );
        }
        // Only the reachable neighborhood of probed entries was interned (`<< 2048`).
        assert!(sparse.global.len() < 32);
    }

    #[test]
    fn subtype_table_matches_with_and_without_subtype_open_flag() {
        let with_open = crate::sab::Record {
            index: 0,
            name: "plane-surface".to_owned(),
            tokens: crate::sab::TokenSlice::from_vec(vec![
                Token::SubtypeOpen,
                ident("nested_def"),
                Token::Long(7),
                Token::SubtypeClose,
            ]),
            offset: 0,
            len: 0,
        };
        let without_open_plain = crate::sab::Record {
            index: 1,
            name: "point".to_owned(),
            tokens: crate::sab::TokenSlice::from_vec(vec![Token::Long(1), Token::Double(2.0)]),
            offset: 10,
            len: 0,
        };
        let without_open_ref = crate::sab::Record {
            index: 2,
            name: "body".to_owned(),
            tokens: crate::sab::TokenSlice::from_vec(vec![Token::Ref(1), Token::SubtypeClose]),
            offset: 20,
            len: 0,
        };
        assert!(with_open.tokens.has_subtype_open());
        assert!(!without_open_plain.tokens.has_subtype_open());
        assert!(!without_open_ref.tokens.has_subtype_open());

        let records = vec![with_open.clone(), without_open_plain, without_open_ref];
        let table = super::SubtypeTable::from_records(&records);
        let refs: Vec<&crate::sab::Record> = records.iter().collect();
        let table_refs = super::SubtypeTable::from_record_refs(&refs);
        let only_open = super::SubtypeTable::from_records(&[with_open]);

        assert_eq!(table.defs.len(), 1);
        assert_eq!(table_refs.defs.len(), only_open.defs.len());
        assert_eq!(
            table.span(0).expect("span").tokens(),
            only_open.span(0).expect("span").tokens()
        );
        assert!(table.span(1).is_none());
    }

    #[test]
    fn subtype_table_from_records_parallel_matches_serial() {
        let records: Vec<crate::sab::Record> = (0..5_000)
            .map(|i| crate::sab::Record {
                index: i,
                name: "plane-surface".to_owned(),
                tokens: if i % 3 == 0 {
                    crate::sab::TokenSlice::from_vec(vec![
                        Token::SubtypeOpen,
                        ident("nested_def"),
                        Token::Long(i64::try_from(i).unwrap()),
                        Token::SubtypeClose,
                    ])
                } else {
                    crate::sab::TokenSlice::from_vec(vec![Token::Long(i64::try_from(i).unwrap())])
                },
                offset: i * 16,
                len: 16,
            })
            .collect();
        let serial =
            cadmpeg_core::parallelism::serially(|| super::SubtypeTable::from_records(&records));
        let parallel = super::SubtypeTable::from_records(&records);
        assert_eq!(parallel.defs.len(), serial.defs.len());
        for idx in 0..serial.defs.len() {
            assert_eq!(parallel.defs[idx].start, serial.defs[idx].start);
            assert_eq!(parallel.defs[idx].end, serial.defs[idx].end);
            assert_eq!(
                parallel.span(idx).expect("parallel span").tokens(),
                serial.span(idx).expect("serial span").tokens()
            );
        }
    }
}
