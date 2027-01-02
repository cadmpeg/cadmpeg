// SPDX-License-Identifier: Apache-2.0
//! Token-space cursor and subtype walkers over framed [`Token`] payloads.
//!
//! The framer resolves the integer width and retains payload identifiers, so
//! the walkers use token names and positions. Token positions identify fields
//! within a record payload without depending on serialized byte offsets. A
//! writer that edits stored bytes takes the offsets from [`LexedPayload`].

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use crate::kernel_header::RefWidth;
use crate::nurbs::reader::{checked_knot_layout, BsplineMarker, KnotLayout, Nullable};
use crate::sab::{lex_payload, Token};
use crate::units::LEN_TO_MM;
use cadmpeg_core::decode::bounded_len;
use cadmpeg_ir::geometry::tsplines::InlineTSplineSubtransform;
use std::ops::{ControlFlow, Range};
use std::sync::{Arc, OnceLock};

pub(crate) struct LexedPayload {
    tokens: Vec<Token>,
    offsets: Vec<usize>,
}

impl LexedPayload {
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

    pub(super) fn value_offset(&self, position: usize) -> Option<usize> {
        self.offset(position)?.checked_add(1)
    }

    pub(super) fn knot_layout(
        &self,
        scope_start: usize,
        pairs: &Range<usize>,
    ) -> Option<KnotLayout> {
        let value_offsets = pairs
            .clone()
            .step_by(2)
            .map(|value| {
                scope_start
                    .checked_add(value)
                    .and_then(|at| self.value_offset(at))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(KnotLayout { value_offsets })
    }
}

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

/// The bounds of an interval and the token positions of the present ones.
pub(super) type OptionalRange = ([Option<f64>; 2], [Option<usize>; 2]);

/// A cursor over one record's payload tokens.
///
/// `take_*` methods consume one token or counted group and return its value.
/// A failed type match leaves the cursor position unchanged.
#[derive(Clone, Copy)]
pub struct Cur<'a> {
    toks: &'a [Token],
    pos: usize,
    dropped_pcurve: bool,
}

impl<'a> Cur<'a> {
    /// A cursor over `toks` starting at token index `pos`.
    pub fn at(toks: &'a [Token], pos: usize) -> Self {
        Self {
            toks,
            pos,
            dropped_pcurve: false,
        }
    }

    /// Current token index.
    pub fn pos(&self) -> usize {
        self.pos
    }

    pub(super) fn set_pos(&mut self, pos: usize) {
        self.pos = pos;
    }

    pub(super) fn toks(&self) -> &'a [Token] {
        self.toks
    }

    pub(super) fn peek(&self) -> Option<&'a Token> {
        self.toks.get(self.pos)
    }

    pub(super) fn at_scope_end(&self) -> bool {
        self.pos.checked_add(1) == Some(self.toks.len())
            && matches!(self.toks.get(self.pos), Some(Token::SubtypeClose))
    }

    pub(super) fn bump(&mut self) -> Option<&'a Token> {
        let token = self.toks.get(self.pos)?;
        self.pos = self.pos.checked_add(1)?;
        Some(token)
    }

    pub(super) fn rest(&self) -> &'a [Token] {
        self.toks.get(self.pos..).unwrap_or(&[])
    }

    fn take_if<T>(&mut self, value: impl FnOnce(&'a Token) -> Option<T>) -> Option<T> {
        let taken = value(self.peek()?)?;
        self.pos = self.pos.checked_add(1)?;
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

    /// The stored count of a list whose members hold at least one token each,
    /// where the tokens after it can hold that many members.
    pub(super) fn take_count(&mut self) -> Option<usize> {
        let count = u64::try_from(self.take_long()?).ok()?;
        bounded_len(count, 1, self.rest().len())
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

    pub(super) fn take_ident(&mut self) -> Option<&'a str> {
        self.take_if(|token| match token {
            Token::Ident(value) | Token::SubIdent(value) => Some(value.as_str()),
            _ => None,
        })
    }

    /// Consume the identifier `name` when it comes next.
    pub(super) fn take_word(&mut self, name: &str) -> bool {
        let found =
            matches!(self.peek(), Some(Token::Ident(word) | Token::SubIdent(word)) if word == name);
        if found {
            let Some(next) = self.pos.checked_add(1) else {
                return false;
            };
            self.pos = next;
        }
        found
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

    /// Consume `N` consecutive counted arrays.
    pub(super) fn take_float_arrays<const N: usize>(&mut self) -> Option<[Vec<f64>; N]> {
        let mut arrays = [const { Vec::new() }; N];
        for array in &mut arrays {
            *array = self.take_float_array()?;
        }
        Some(arrays)
    }

    pub(super) fn take_range_value(&mut self) -> Option<f64> {
        let mark = self.pos;
        if matches!(self.peek(), Some(Token::True | Token::False)) {
            self.pos = self.pos.checked_add(1)?;
        }
        let Some(value) = self.take_f64() else {
            self.pos = mark;
            return None;
        };
        Some(value)
    }

    pub(super) fn take_range(&mut self) -> Option<([f64; 2], [usize; 2])> {
        let low = self.take_range_value()?;
        let low_position = self.pos.checked_sub(1)?;
        let high = self.take_range_value()?;
        Some(([low, high], [low_position, self.pos.checked_sub(1)?]))
    }

    pub(super) fn take_optional_range_value(&mut self) -> Option<Nullable<f64>> {
        let mark = self.pos;
        match self.peek()? {
            Token::True => {
                self.pos = self.pos.checked_add(1)?;
                let Some(value) = self.take_f64() else {
                    self.pos = mark;
                    return None;
                };
                Some(Nullable::Value(value))
            }
            Token::False => {
                self.pos = self.pos.checked_add(1)?;
                Some(Nullable::Null)
            }
            Token::Double(_) => self.take_f64().map(Nullable::Value),
            _ => None,
        }
    }

    /// Consume the optional fit tolerance after a solved cache, in millimetres.
    pub(super) fn take_fit_tolerance(&mut self) -> Option<f64> {
        self.take_f64().map(|value| value * LEN_TO_MM)
    }

    /// Record that a stored support pcurve is not in the decoded construction.
    pub(super) fn drop_pcurve(&mut self) {
        self.dropped_pcurve = true;
    }

    pub(super) fn dropped_pcurve(&self) -> bool {
        self.dropped_pcurve
    }

    /// Consume the two bounds of one interval, each absent or present.
    pub(super) fn take_optional_range(&mut self) -> Option<[Option<f64>; 2]> {
        self.take_optional_range_fields().map(|(bounds, _)| bounds)
    }

    /// Consume one optional interval. Gives the bounds and the positions of the
    /// present ones.
    pub(super) fn take_optional_range_fields(&mut self) -> Option<OptionalRange> {
        let low = self.take_optional_range_value()?.value();
        let low_position = low.and_then(|_| self.pos.checked_sub(1));
        let high = self.take_optional_range_value()?.value();
        Some((
            [low, high],
            [low_position, high.and_then(|_| self.pos.checked_sub(1))],
        ))
    }

    /// Whether the next token is an integer.
    pub(super) fn at_integer(&self) -> bool {
        matches!(self.peek(), Some(Token::Long(_)))
    }

    /// Consume the U and then the V bounds of a surface.
    pub(super) fn take_optional_bounds(&mut self) -> Option<[Option<f64>; 4]> {
        let [u_low, u_high] = self.take_optional_range()?;
        let [v_low, v_high] = self.take_optional_range()?;
        Some([u_low, u_high, v_low, v_high])
    }
}

pub(super) fn take_knot_table(
    cur: &mut Cur<'_>,
    n: usize,
    degree: i64,
) -> Option<(Vec<f64>, usize)> {
    if n > cur.rest().len() / 2 {
        return None;
    }
    let mut values = Vec::new();
    let mut mults = Vec::new();
    values.try_reserve_exact(n).ok()?;
    mults.try_reserve_exact(n).ok()?;
    for _ in 0..n {
        values.push(cur.take_f64()?);
        mults.push(cur.take_long()?);
    }
    let expansion = checked_knot_layout(&mults, degree)?;
    let mut expanded_cap = 0usize;
    for (index, multiplicity) in mults.iter().enumerate() {
        let endpoint = usize::from(index == 0 || index.checked_add(1) == Some(mults.len()));
        expanded_cap = expanded_cap
            .checked_add(usize::try_from(*multiplicity).ok()?.checked_add(endpoint)?)?;
    }
    let mut expanded = Vec::new();
    expanded.try_reserve_exact(expanded_cap).ok()?;
    for (index, (value, multiplicity)) in values.iter().zip(&mults).enumerate() {
        let endpoint = usize::from(index == 0 || index.checked_add(1) == Some(mults.len()));
        let run_length = usize::try_from(*multiplicity).ok()?.checked_add(endpoint)?;
        for _ in 0..run_length {
            expanded.push(*value);
        }
    }
    Some((expanded, expansion.n_poles))
}

pub(super) fn marker_at(toks: &[Token], pos: usize) -> Option<BsplineMarker> {
    match toks.get(pos)? {
        Token::Ident(name) if name == "nubs" => Some(BsplineMarker::Nubs),
        Token::Ident(name) if name == "nurbs" => Some(BsplineMarker::Nurbs),
        _ => None,
    }
}

pub(super) fn owned_marker_positions(toks: &[Token]) -> Option<Vec<usize>> {
    let mut out = Vec::new();
    each_owned_marker(toks, |pos| {
        out.push(pos);
    })?;
    Some(out)
}

/// [`visit_owned_markers`] over every marker.
fn each_owned_marker(toks: &[Token], mut visit: impl FnMut(usize)) -> Option<()> {
    visit_owned_markers(toks, |pos| {
        visit(pos);
        ControlFlow::<()>::Continue(())
    })
    .map(|_| ())
}

/// Give each marker that the scope owns directly to `visit`, in token order,
/// until it breaks. A marker inside a nested construction belongs to that
/// construction (`asm.md` §6.3). An unbalanced stream gives `None`.
///
/// `toks` starts at the `SubtypeOpen` of the scope, or is a bare block list.
fn visit_owned_markers<T>(
    toks: &[Token],
    mut visit: impl FnMut(usize) -> ControlFlow<T>,
) -> Option<ControlFlow<T>> {
    let mut depth = 0usize;
    let mut outer = usize::from(matches!(toks.first(), Some(Token::SubtypeOpen)));
    for (pos, token) in toks.iter().enumerate().skip(outer) {
        match token {
            Token::SubtypeOpen => depth = depth.checked_add(1)?,
            Token::SubtypeClose => match depth.checked_sub(1) {
                Some(next) => depth = next,
                None => outer = outer.checked_sub(1)?,
            },
            _ if depth == 0 && marker_at(toks, pos).is_some() => {
                if let answer @ ControlFlow::Break(_) = visit(pos) {
                    return Some(answer);
                }
            }
            _ => {}
        }
    }
    Some(ControlFlow::Continue(()))
}

#[derive(Default)]
pub(super) struct SmallSeen {
    inline: [usize; 8],
    len: usize,
    overflow: crate::fast_hash::FastSet<usize>,
}

impl SmallSeen {
    pub(super) fn insert(&mut self, val: usize) -> bool {
        if self.len > self.inline.len() {
            return self.overflow.insert(val);
        }
        if self
            .inline
            .get(..self.len)
            .is_some_and(|s| s.contains(&val))
        {
            return false;
        }
        if let Some(slot) = self.inline.get_mut(self.len) {
            *slot = val;
            let Some(next) = self.len.checked_add(1) else {
                return false;
            };
            self.len = next;
            return true;
        }
        self.overflow.extend(self.inline);
        self.overflow.insert(val);
        if let Some(next) = self.len.checked_add(1) {
            self.len = next;
        }
        true
    }
}

/// The first owned marker of `toks`; `None` also where the scopes do not balance.
pub(super) fn first_owned_marker_balanced(toks: &[Token]) -> Option<usize> {
    let mut first = None;
    each_owned_marker(toks, |pos| {
        first.get_or_insert(pos);
    })?;
    first
}

pub(super) struct SmallMarkers {
    inline: [usize; 4],
    inline_len: usize,
    overflow: Vec<usize>,
}

impl SmallMarkers {
    const fn new() -> Self {
        Self {
            inline: [0; 4],
            inline_len: 0,
            overflow: Vec::new(),
        }
    }

    #[inline]
    fn len(&self) -> usize {
        if self.overflow.is_empty() {
            self.inline_len
        } else {
            self.overflow.len()
        }
    }

    #[inline]
    fn push(&mut self, pos: usize) {
        if !self.overflow.is_empty() {
            self.overflow.push(pos);
        } else if let Some(slot) = self.inline.get_mut(self.inline_len) {
            *slot = pos;
            if let Some(next) = self.inline_len.checked_add(1) {
                self.inline_len = next;
            }
        } else {
            self.overflow = Vec::new();
            self.overflow.extend_from_slice(&self.inline);
            self.overflow.push(pos);
        }
    }

    #[inline]
    fn as_slice(&self) -> &[usize] {
        if self.overflow.is_empty() {
            self.inline.get(..self.inline_len).unwrap_or(&self.inline)
        } else {
            &self.overflow
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct OwnedDef<'a> {
    pub(super) start: usize,
    pub(super) end: Option<usize>,
    pub(super) name: &'a str,
    pub(super) has_direct_marker: bool,
    marker_start: usize,
    marker_len: usize,
}

impl OwnedDef<'_> {
    const EMPTY: Self = Self {
        start: 0,
        end: None,
        name: "",
        has_direct_marker: false,
        marker_start: 0,
        marker_len: 0,
    };
}

pub(super) struct OwnedDefs<'a> {
    inline: [OwnedDef<'a>; 8],
    inline_len: usize,
    overflow: Vec<OwnedDef<'a>>,
    def_markers: SmallMarkers,
    bare_markers: SmallMarkers,
}

impl<'a> OwnedDefs<'a> {
    pub(super) fn collect(toks: &'a [Token]) -> Option<Self> {
        let mut defs = Self {
            inline: [OwnedDef::EMPTY; 8],
            inline_len: 0,
            overflow: Vec::new(),
            def_markers: SmallMarkers::new(),
            bare_markers: SmallMarkers::new(),
        };
        let mut depth = 0usize;
        let mut current_def: Option<usize> = None;
        let mut in_leading_open = matches!(toks.first(), Some(Token::SubtypeOpen));
        for (pos, token) in toks.iter().enumerate() {
            match token {
                Token::SubtypeOpen => {
                    if depth == 0 {
                        if let Some(Token::Ident(name) | Token::SubIdent(name)) =
                            pos.checked_add(1).and_then(|next| toks.get(next))
                        {
                            let marker_start = defs.def_markers.len();
                            let idx = defs.push(OwnedDef {
                                start: pos,
                                end: None,
                                name: name.as_str(),
                                has_direct_marker: false,
                                marker_start,
                                marker_len: 0,
                            });
                            current_def = Some(idx);
                        } else {
                            current_def = None;
                        }
                    }
                    depth = depth.checked_add(1)?;
                }
                Token::SubtypeClose => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        in_leading_open = false;
                        if let Some(idx) = current_def.take() {
                            if let Some(def) = defs.get_mut(idx) {
                                def.end = Some(pos);
                            }
                        }
                    }
                }
                Token::Ident(name) if name == "nubs" || name == "nurbs" => {
                    if depth == 1 {
                        if let Some(idx) = current_def {
                            let def_start = defs.get_mut(idx)?.start;
                            let rel = pos.checked_sub(def_start)?;
                            defs.def_markers.push(rel);
                            let def = defs.get_mut(idx)?;
                            def.has_direct_marker = true;
                            def.marker_len = def.marker_len.checked_add(1)?;
                        }
                        if in_leading_open {
                            defs.bare_markers.push(pos);
                        }
                    } else if depth == 0 && !in_leading_open {
                        defs.bare_markers.push(pos);
                    }
                }
                _ => {}
            }
        }
        Some(defs)
    }

    #[inline]
    pub(super) fn def_markers(&self, def: &OwnedDef<'_>) -> &[usize] {
        def.marker_start
            .checked_add(def.marker_len)
            .and_then(|end| self.def_markers.as_slice().get(def.marker_start..end))
            .unwrap_or(&[])
    }

    #[inline]
    pub(super) fn bare_markers(&self) -> &[usize] {
        self.bare_markers.as_slice()
    }

    fn push(&mut self, item: OwnedDef<'a>) -> usize {
        if !self.overflow.is_empty() {
            let idx = self.overflow.len();
            self.overflow.push(item);
            idx
        } else if let Some(slot) = self.inline.get_mut(self.inline_len) {
            let idx = self.inline_len;
            *slot = item;
            if let Some(next) = self.inline_len.checked_add(1) {
                self.inline_len = next;
            }
            idx
        } else {
            self.overflow = Vec::new();
            self.overflow.extend_from_slice(&self.inline);
            let idx = self.overflow.len();
            self.overflow.push(item);
            idx
        }
    }

    #[inline]
    fn get_mut(&mut self, idx: usize) -> Option<&mut OwnedDef<'a>> {
        if self.overflow.is_empty() {
            self.inline.get_mut(idx)
        } else {
            self.overflow.get_mut(idx)
        }
    }

    pub(super) fn as_slice(&self) -> &[OwnedDef<'a>] {
        if self.overflow.is_empty() {
            self.inline.get(..self.inline_len).unwrap_or(&self.inline)
        } else {
            &self.overflow
        }
    }

    #[cfg(test)]
    fn into_vec(self) -> Vec<(usize, &'a str)> {
        self.as_slice()
            .iter()
            .map(|def| (def.start, def.name))
            .collect()
    }

    pub(super) fn construction_subtype(&self) -> Option<String> {
        self.as_slice()
            .iter()
            .map(|def| def.name)
            .find(|name| *name != "ref")
            .map(|name| canonical_intcurve_kind(name).to_owned())
    }
}

#[cfg(test)]
pub(super) fn owned_subtype_defs(toks: &[Token]) -> Option<Vec<(usize, &str)>> {
    OwnedDefs::collect(toks).map(OwnedDefs::into_vec)
}

pub(super) fn find_owned_subtype_marker<'n>(
    toks: &[Token],
    names: &[&'n str],
) -> Option<(usize, &'n str)> {
    let owned = OwnedDefs::collect(toks)?;
    let slice = owned.as_slice();
    names.iter().copied().find_map(|name| {
        slice
            .iter()
            .find(|def| def.name == name)
            .map(|def| (def.start, name))
    })
}

pub(super) fn find_owned_subtype_def<'t, 'n>(
    toks: &'t [Token],
    names: &[&'n str],
) -> Option<(usize, &'n str, Option<SubtypeScope<'t>>)> {
    let owned = OwnedDefs::collect(toks)?;
    let slice = owned.as_slice();
    let (def, name) = names.iter().copied().find_map(|name| {
        slice
            .iter()
            .find(|def| def.name == name)
            .map(|def| (*def, name))
    })?;
    let scope = def
        .end
        .and_then(|end| toks.get(def.start..=end))
        .map(|tokens| SubtypeScope { tokens });
    Some((def.start, name, scope))
}

pub(super) fn find_owned_subtype_scope<'t, 'n>(
    toks: &'t [Token],
    names: &[&'n str],
) -> Option<(usize, &'n str, SubtypeScope<'t>)> {
    let (start, name, scope) = find_owned_subtype_def(toks, names)?;
    Some((start, name, scope?))
}

/// The construction `toks` is, under its modern name: the first subtype
/// definition `toks` owns other than `ref`, canonicalized.
pub fn owned_construction_subtype(toks: &[Token]) -> Option<String> {
    OwnedDefs::collect(toks)?.construction_subtype()
}

pub(crate) fn construction_subtype_resolving_refs(
    toks: &[Token],
    table: &SubtypeTable,
) -> Option<String> {
    if let Some(kind) = owned_construction_subtype(toks) {
        return Some(kind);
    }
    let mut seen = SmallSeen::default();
    let mut pending = owned_subtype_refs(toks);
    pending.reverse();
    while let Some(index) = pending.pop() {
        if !seen.insert(index) {
            continue;
        }
        let Some(scope) = table.span(index) else {
            continue;
        };
        if let Some(kind) = owned_construction_subtype(scope.tokens()) {
            return Some(kind);
        }
        let mut references = owned_subtype_refs(scope.tokens());
        references.reverse();
        pending.extend(references);
    }
    None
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
pub(super) fn located_cache_scope(toks: &[Token]) -> Option<(usize, &[Token])> {
    cache_scope_from_owned(toks, &OwnedDefs::collect(toks)?)
}

pub(super) fn cache_scope_from_owned<'t>(
    toks: &'t [Token],
    owned: &OwnedDefs<'_>,
) -> Option<(usize, &'t [Token])> {
    cache_scope_with_markers_from_owned(toks, owned).map(|(start, scope, _)| (start, scope))
}

pub(super) fn cache_scope_with_markers_from_owned<'t, 'o>(
    toks: &'t [Token],
    owned: &'o OwnedDefs<'_>,
) -> Option<(usize, &'t [Token], &'o [usize])> {
    let mut constructions = 0usize;
    let mut cache_bearing = None;
    for def in owned.as_slice() {
        if def.name == "ref" {
            continue;
        }
        constructions = constructions.checked_add(1)?;
        let Some(end) = def.end else {
            continue;
        };
        if def.has_direct_marker {
            if cache_bearing.is_some() {
                return None;
            }
            cache_bearing = Some((
                def.start,
                toks.get(def.start..=end)?,
                owned.def_markers(def),
            ));
        }
    }
    match (cache_bearing, constructions) {
        (Some(scope), _) => Some(scope),
        (None, 0) => Some((0, toks, owned.bare_markers())),
        (None, _) => None,
    }
}

fn canonical_intcurve_kind(name: &str) -> &str {
    INTCURVE_ALIASES
        .iter()
        .find_map(|(modern, legacy)| (*legacy == name).then_some(*modern))
        .unwrap_or(name)
}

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
/// The field is private and the type has no `From` and no `Deref`; only
/// balanced-scope constructors in this module (`subtype_span`,
/// `find_owned_subtype_def`, and `SubtypeTable::span`) construct it. Every
/// value therefore states one scope whose every `SubtypeClose` has a matching
/// open within the span, and whose final token is the close that balances it.
/// The walks that refuse an unbalanced stream are total over this type.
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
    /// Total: only balanced-scope constructors in this module build this type.
    /// Each refuses unless the token at `start` is the scope's own
    /// `SubtypeOpen` and `pos > start` is its matching `SubtypeClose`, so the
    /// slice holds at least the opening and closing delimiters and this range
    /// is in bounds. The proof is the constructor's, not the caller's.
    pub fn interior(&self) -> &'a [Token] {
        match self.tokens {
            [_, inner @ .., _] => inner,
            _ => &[],
        }
    }

    /// The subtype-table index of a scope that only names another definition.
    pub(super) fn alias(&self) -> Option<usize> {
        let index = match self.interior() {
            [Token::Long(index)] => index,
            [Token::Ident(name), Token::Long(index)] if name == "ref" => index,
            _ => return None,
        };
        usize::try_from(*index).ok()
    }

    /// Zero-allocation lookup of the first `nubs`/`nurbs` marker directly owned
    /// by this balanced scope.
    pub fn first_owned_marker(&self) -> Option<usize> {
        self.find_owned_marker(Some)
    }

    /// Zero-allocation forward search over `nubs`/`nurbs` markers directly
    /// owned by this balanced scope.
    pub(super) fn find_owned_marker<T>(&self, mut f: impl FnMut(usize) -> Option<T>) -> Option<T> {
        visit_owned_markers(self.tokens, |pos| {
            f(pos).map_or(ControlFlow::Continue(()), ControlFlow::Break)
        })?
        .break_value()
    }

    /// Stack-buffered reverse search over `nubs`/`nurbs` markers directly owned
    /// by this balanced scope.
    pub(super) fn rfind_owned_marker<T>(&self, f: impl FnMut(usize) -> Option<T>) -> Option<T> {
        let mut markers = SmallMarkers::new();
        each_owned_marker(self.tokens, |pos| {
            markers.push(pos);
        })?;
        markers.as_slice().iter().copied().rev().find_map(f)
    }
}

pub(super) fn subtype_span(toks: &[Token], start: usize) -> Option<SubtypeScope<'_>> {
    matches!(toks.get(start), Some(Token::SubtypeOpen)).then_some(())?;
    let mut depth = 0usize;
    for (pos, token) in toks.iter().enumerate().skip(start) {
        match token {
            Token::SubtypeOpen => depth = depth.checked_add(1)?,
            Token::SubtypeClose => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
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

pub(super) fn subtype_refs(toks: &[Token]) -> impl Iterator<Item = usize> + '_ {
    toks.iter().enumerate().filter_map(|(pos, token)| {
        if !matches!(token, Token::SubtypeOpen) {
            return None;
        }
        match (
            pos.checked_add(1).and_then(|next| toks.get(next)),
            pos.checked_add(2).and_then(|next| toks.get(next)),
        ) {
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

/// Top-level subtype references directly owned by `toks`, when `toks` owns no
/// non-`ref` procedural construction. Nested `{ ref N }` inside a construction
/// belongs to that construction's support, source, guide, or child field and is
/// never a candidate for the outer record's own cache or construction.
pub(super) fn owned_subtype_refs(toks: &[Token]) -> Vec<usize> {
    let mut refs = Vec::new();
    let mut depth = 0usize;
    for (pos, token) in toks.iter().enumerate() {
        match token {
            Token::SubtypeOpen => {
                if depth == 0 {
                    match (
                        pos.checked_add(1).and_then(|next| toks.get(next)),
                        pos.checked_add(2).and_then(|next| toks.get(next)),
                    ) {
                        (Some(Token::Ident(name)), Some(Token::Long(index)))
                            if name == "ref" && *index >= 0 =>
                        {
                            if let Ok(index) = usize::try_from(*index) {
                                refs.push(index);
                            }
                        }
                        (Some(Token::Long(index)), Some(Token::SubtypeClose)) if *index >= 0 => {
                            if let Ok(index) = usize::try_from(*index) {
                                refs.push(index);
                            }
                        }
                        (Some(Token::Ident(_) | Token::SubIdent(_)), _) => return Vec::new(),
                        _ => {}
                    }
                }
                let Some(next_depth) = depth.checked_add(1) else {
                    return Vec::new();
                };
                depth = next_depth;
            }
            Token::SubtypeClose => match depth.checked_sub(1) {
                Some(next) => depth = next,
                None => return Vec::new(),
            },
            _ => {}
        }
    }
    if depth != 0 {
        return Vec::new();
    }
    refs
}

/// What one construction states about the value that a walk looks for.
pub(super) enum Lookup<T> {
    Found(T),
    Missing,
    Rejected,
}

impl<T> From<Option<T>> for Lookup<T> {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Missing, Self::Found)
    }
}

/// The value that `visit` finds in `toks` or, depth first, in the subtype-table
/// entries that it owns references to. `enter` admits each level, which stays
/// open until its references are exhausted. A rejection ends the walk.
pub(super) fn first_through_refs<T, G, E>(
    (toks, table): (&[Token], &SubtypeTable),
    enter: impl Fn() -> Result<G, E>,
    visit: impl Fn(&[Token]) -> Result<Lookup<T>, E>,
) -> Option<Result<T, E>> {
    let mut seen = SmallSeen::default();
    let mut open = Vec::new();
    let mut target = toks;
    loop {
        let level = propagate_resource!(enter());
        match propagate_resource!(visit(target)) {
            Lookup::Found(value) => return Some(Ok(value)),
            Lookup::Rejected => return None,
            Lookup::Missing => {}
        }
        open.push((level, owned_subtype_refs(target).into_iter()));
        let index = loop {
            let (_, references) = open.last_mut()?;
            match references.find(|&index| seen.insert(index)) {
                Some(index) => break index,
                None => open.pop(),
            };
        };
        target = table.span(index)?.tokens();
    }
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
        chunk = chunk.checked_add(1)?;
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
    end: usize,
    t_spline: OnceLock<Arc<InlineTSplineSubtransform>>,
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

/// Records whose payload names subtype-table entry `index`.
pub(crate) fn records_naming_subtype(records: &[crate::sab::Record], index: usize) -> usize {
    records
        .iter()
        .filter(|record| subtype_refs(record.tokens.as_slice()).any(|found| found == index))
        .count()
}

/// Token positions of the stream's subtype definitions, in stream order.
///
/// `{ref N}` references resolve to the `N`-th entry. Each entry holds the owning record's shared payload tokens and the
/// definition's token index within them, so resolution needs no side channel
/// back to the record table.
pub struct SubtypeTable {
    defs: Vec<SubtypeDef>,
    save_format_version: Option<u32>,
}

impl SubtypeTable {
    /// Build the table over each framed record's payload tokens, in order.
    pub fn from_records(records: &[crate::sab::Record]) -> Self {
        let parallelism = cadmpeg_core::parallelism();
        if records.len() >= 4_096 && parallelism > 1 {
            let workers = parallelism.min(12);
            let chunk_dims = records
                .len()
                .checked_sub(1)
                .and_then(|last| last.checked_div(workers))
                .and_then(|idx| idx.checked_add(1))
                .and_then(|chunk_len| {
                    let chunk_count = records
                        .len()
                        .checked_sub(1)
                        .and_then(|last| last.checked_div(chunk_len))
                        .and_then(|idx| idx.checked_add(1))?;
                    Some((chunk_len, chunk_count))
                });
            if let Some((chunk_len, chunk_count)) = chunk_dims {
                let chunks = cadmpeg_core::parallelism::Schedule::at_once(workers).map(
                    chunk_count,
                    |chunk_idx| {
                        let Some(start) = chunk_idx.checked_mul(chunk_len) else {
                            return Vec::new();
                        };
                        let end = start
                            .checked_add(chunk_len)
                            .map_or(records.len(), |end| records.len().min(end));
                        let mut local_defs = Vec::new();
                        let mut open_stack = Vec::new();
                        for record in records.get(start..end).unwrap_or(&[]) {
                            Self::push_record_defs(&mut local_defs, &mut open_stack, record);
                        }
                        local_defs
                    },
                );
                let mut defs = Vec::new();
                for mut chunk in chunks {
                    defs.append(&mut chunk);
                }
                return Self {
                    defs,
                    save_format_version: None,
                };
            }
        }
        Self::collect(records)
    }

    /// Build the table over borrowed records without cloning the record table.
    pub fn from_record_refs(records: &[&crate::sab::Record]) -> Self {
        Self::collect(records.iter().copied())
    }

    /// Build the table over an iterator of borrowed records without allocating.
    pub fn from_record_iter<'r>(records: impl IntoIterator<Item = &'r crate::sab::Record>) -> Self {
        Self::collect(records)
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
                        let idx = defs.len();
                        defs.push(SubtypeDef {
                            tokens: record.tokens.clone(),
                            start: pos,
                            end: 0,
                            t_spline: OnceLock::new(),
                        });
                        idx
                    });
                    open_stack.push(def_idx);
                }
                Token::SubtypeClose => {
                    if let Some(Some(def_idx)) = open_stack.pop() {
                        if let Some(def) = defs.get_mut(def_idx) {
                            def.end = pos;
                        }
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
                    t_spline: OnceLock::new(),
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

    pub(super) fn save_format_version(&self) -> Option<u32> {
        self.save_format_version
    }

    pub(super) fn span(&self, index: usize) -> Option<SubtypeScope<'_>> {
        let def = self.defs.get(index)?;
        if def.end != 0 {
            return Some(SubtypeScope {
                tokens: def.tokens.get(def.start..=def.end)?,
            });
        }
        subtype_span(&def.tokens, def.start)
    }

    /// The T-spline program of entry `index`, once a reference has read it.
    pub(super) fn t_spline(&self, index: usize) -> Option<&Arc<InlineTSplineSubtransform>> {
        self.defs.get(index)?.t_spline.get()
    }

    /// Holds `program` as the program of entry `index`, and returns the one
    /// that every reference to the entry shares.
    pub(super) fn share_t_spline(
        &self,
        index: usize,
        program: InlineTSplineSubtransform,
    ) -> Arc<InlineTSplineSubtransform> {
        let program = Arc::new(program);
        match self.defs.get(index) {
            Some(def) => Arc::clone(def.t_spline.get_or_init(|| program)),
            None => program,
        }
    }
}

#[cfg(test)]
pub(crate) fn admit_subtype_references(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[impl AsRef<crate::sab::Record>],
    table: &SubtypeTable,
) -> Result<(), cadmpeg_core::CodecError> {
    admit_subtype_references_with(ctx, records, table, &mut ReferenceReach::new(table))
}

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

pub(crate) struct ReferenceReach {
    def_count: usize,
    local: crate::fast_hash::FastMap<usize, usize>,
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
            local: crate::fast_hash::FastMap::default(),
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

    pub(crate) fn of(&mut self, table: &SubtypeTable, index: usize) -> usize {
        if index >= self.def_count {
            return 0;
        }
        let local_idx = self.intern(index);
        if self.order.get(local_idx).copied() == Some(UNVISITED) {
            self.explore(table, local_idx);
        }
        let component = self.component.get(local_idx).copied().unwrap_or(UNVISITED);
        if component == UNVISITED {
            0
        } else {
            self.reach.get(component).copied().unwrap_or(0)
        }
    }

    fn visit(&mut self, table: &SubtypeTable, local_idx: usize, stack: &mut Vec<usize>) {
        let Some(next_order) = self.next_order.checked_add(1) else {
            return;
        };
        if let Some(slot) = self.order.get_mut(local_idx) {
            *slot = self.next_order;
        }
        if let Some(slot) = self.low.get_mut(local_idx) {
            *slot = self.next_order;
        }
        self.next_order = next_order;
        stack.push(local_idx);
        if let Some(slot) = self.on_stack.get_mut(local_idx) {
            *slot = true;
        }
        let Some(&global_idx) = self.global.get(local_idx) else {
            return;
        };
        if let Some(scope) = table.span(global_idx) {
            if let Some(slot) = self.followed.get_mut(local_idx) {
                *slot = true;
            }
            let mut targets = Vec::new();
            for target in subtype_refs(scope.tokens()) {
                if target < self.def_count {
                    targets.push(self.intern(target));
                }
            }
            if let Some(slot) = self.edges.get_mut(local_idx) {
                *slot = targets;
            }
        }
    }

    fn explore(&mut self, table: &SubtypeTable, root: usize) {
        let mut stack = Vec::new();
        self.visit(table, root, &mut stack);
        let mut frames = vec![(root, 0usize)];
        while let Some(&mut (index, ref mut position)) = frames.last_mut() {
            if let Some(&target) = self.edges.get(index).and_then(|edges| edges.get(*position)) {
                if let Some(next_position) = position.checked_add(1) {
                    *position = next_position;
                }
                let order = self.order.get(target).copied().unwrap_or(UNVISITED);
                if order == UNVISITED {
                    self.visit(table, target, &mut stack);
                    frames.push((target, 0));
                } else if self.on_stack.get(target).copied().unwrap_or(false) {
                    if let Some(slot) = self.low.get_mut(index) {
                        *slot = (*slot).min(order);
                    }
                }
                continue;
            }
            frames.pop();
            let index_low = self.low.get(index).copied().unwrap_or(UNVISITED);
            if let Some(&(parent, _)) = frames.last() {
                if let Some(slot) = self.low.get_mut(parent) {
                    *slot = (*slot).min(index_low);
                }
            }
            if index_low == self.order.get(index).copied().unwrap_or(UNVISITED) {
                self.close_component(index, &mut stack);
            }
        }
    }

    fn close_component(&mut self, root: usize, stack: &mut Vec<usize>) {
        let component = self.reach.len();
        let mut members = Vec::new();
        while let Some(member) = stack.pop() {
            if let Some(slot) = self.on_stack.get_mut(member) {
                *slot = false;
            }
            if let Some(slot) = self.component.get_mut(member) {
                *slot = component;
            }
            members.push(member);
            if member == root {
                break;
            }
        }
        let mut below = 0_usize;
        let followed = members
            .iter()
            .filter(|&&member| self.followed.get(member).copied().unwrap_or(false))
            .count();
        for &member in &members {
            if let Some(edges) = self.edges.get(member) {
                for &target in edges {
                    let other = self.component.get(target).copied().unwrap_or(UNVISITED);
                    if other != UNVISITED && other != component {
                        below = below.max(self.reach.get(other).copied().unwrap_or(0));
                    }
                }
            }
        }
        let reach = match followed.checked_add(below) {
            Some(total) => total,
            None => usize::MAX,
        };
        self.reach.push(reach);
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
        find_owned_intcurve_subtype, owned_construction_subtype, owned_marker_positions,
        owned_subtype_defs,
    };
    use crate::sab::Token;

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

    fn ident(name: &str) -> Token {
        Token::Ident(name.into())
    }

    #[test]
    fn one_unbalanced_close_refuses_the_owned_walks() {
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

        let count = 2048_usize;
        let mut defs = Vec::with_capacity(count);
        for idx in 0..count {
            let refs: Vec<i64> = match idx {
                0 => vec![1, 2],
                1 => vec![3],
                2 => vec![3],
                3 => vec![],
                4 => vec![4],
                5 => vec![6, 3],
                6 => vec![7],
                7 => vec![5],
                8 => vec![5, 4, 9999],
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

        assert_eq!(sparse.of(&table, 9999), 0);
        assert!(sparse.global.is_empty());

        for probe in [0, 1, 2, 3, 4, 5, 6, 7, 8, 1190, 1207, 1224, 2047] {
            assert_eq!(
                sparse.of(&table, probe),
                want[probe],
                "mismatch at definition index {probe}"
            );
        }
        assert!(sparse.global.len() < 32);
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

    #[test]
    fn one_pass_owned_defs_matches_subtype_span_and_walk_owned_markers() {
        fn ref_cache_scope(toks: &[Token]) -> Option<(usize, &[Token])> {
            let defs = super::owned_subtype_defs(toks)?;
            let mut constructions = 0usize;
            let mut cache_bearing = None;
            for (start, name) in defs {
                if name == "ref" {
                    continue;
                }
                constructions = constructions.checked_add(1)?;
                let Some(scope) = super::subtype_span(toks, start) else {
                    continue;
                };
                if scope.first_owned_marker().is_some() {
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

        // Case 1: nested marker only (not direct) + direct marker in second def + ref def.
        let mut many_defs = vec![
            Token::SubtypeOpen,
            ident("ref"),
            Token::Long(0),
            Token::SubtypeClose,
            Token::SubtypeOpen,
            ident("nested_only"),
            Token::SubtypeOpen,
            ident("child"),
            ident("nubs"),
            Token::SubtypeClose,
            Token::SubtypeClose,
            Token::SubtypeOpen,
            ident("direct_cache"),
            Token::Long(1),
            ident("nurbs"),
            Token::SubtypeClose,
        ];
        // Push 8 more empty defs to also exercise the overflow Vec (> 8 inline entries).
        for idx in 0..8_i64 {
            many_defs.extend([
                Token::SubtypeOpen,
                ident("extra_def"),
                Token::Long(idx),
                Token::SubtypeClose,
            ]);
        }

        // Case 2: two cache-bearing defs -> ambiguous (None).
        let ambiguous = vec![
            Token::SubtypeOpen,
            ident("first"),
            ident("nubs"),
            Token::SubtypeClose,
            Token::SubtypeOpen,
            ident("second"),
            ident("nurbs"),
            Token::SubtypeClose,
        ];

        // Case 3: unclosed top-level def -> end == None, cache_scope == None.
        let unclosed = vec![Token::SubtypeOpen, ident("unclosed"), ident("nubs")];

        // Case 4: source-less (no non-ref defs) -> (0, toks).
        let sourceless = vec![
            Token::SubtypeOpen,
            ident("ref"),
            Token::Long(3),
            Token::SubtypeClose,
            ident("nubs"),
        ];

        // Case 5: def whose own name is "nubs".
        let named_nubs = vec![Token::SubtypeOpen, ident("nubs"), Token::SubtypeClose];

        for case in [many_defs, ambiguous, unclosed, sourceless, named_nubs] {
            let owned = super::OwnedDefs::collect(&case).expect("balanced or unclosed");
            for def in owned.as_slice() {
                let expected_scope = super::subtype_span(&case, def.start);
                match (def.end, expected_scope) {
                    (Some(end), Some(scope)) => {
                        assert_eq!(&case[def.start..=end], scope.tokens());
                        assert_eq!(def.has_direct_marker, scope.first_owned_marker().is_some());
                    }
                    (None, None) => {}
                    other => panic!("mismatch between 1-pass OwnedDef and subtype_span: {other:?}"),
                }
            }
            assert_eq!(
                super::cache_scope_from_owned(&case, &owned),
                ref_cache_scope(&case)
            );
        }
    }

    #[test]
    fn unclosed_primary_subtype_name_does_not_fall_through_to_alias() {
        let toks = [
            Token::SubtypeOpen,
            ident("loftsur"),
            Token::Long(1),
            Token::SubtypeClose,
            Token::SubtypeOpen,
            ident("loft_spl_sur"),
            Token::Long(2),
        ];
        // Priority order lists "loft_spl_sur" before "loftsur": the unclosed primary
        // def wins selection and refuses rather than falling through to "loftsur".
        assert_eq!(
            super::find_owned_subtype_def(&toks, &["loft_spl_sur", "loftsur"]),
            Some((4, "loft_spl_sur", None))
        );
        assert_eq!(
            super::find_owned_subtype_scope(&toks, &["loft_spl_sur", "loftsur"]),
            None
        );
        // When only the closed alias is queried, its balanced scope is returned.
        let (start, name, scope) =
            super::find_owned_subtype_scope(&toks, &["loftsur"]).expect("closed alias");
        assert_eq!((start, name), (0, "loftsur"));
        assert_eq!(scope.tokens(), &toks[0..=3]);
    }
}
