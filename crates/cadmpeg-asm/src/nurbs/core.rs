// SPDX-License-Identifier: Apache-2.0
//! Core cached B-spline surface and curve blocks: the grammar of a block, the
//! choice of the block that is the solved shape itself, and the payload offsets
//! of the values that an edit of the stored bytes writes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::kernel_header::RefWidth;
use crate::nurbs::reader::{collect_poles, is_periodic, BsplineMarker, KnotLayout, ReadPoles3};
use crate::nurbs::toks::{self, Cur, LexedPayload, Lookup};
use crate::sab::Token;
use crate::units::LEN_TO_MM;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis};
use std::ops::Range;

use crate::nurbs::toks::take_knot_table as knots;

// resource-cap: MAX_RECOVERY_SURFACE_POLES = 2
const MAX_RECOVERY_SURFACE_POLES: u64 = 200_000;

fn control_points(cur: &mut Cur<'_>, count: usize, marker: BsplineMarker) -> Option<ReadPoles3> {
    collect_poles(count, marker, || cur.take_f64())
}

struct SurfaceBlock {
    surface: NurbsSurface,
    degrees: usize,
    closures: usize,
    knots: [Range<usize>; 2],
    controls: Range<usize>,
}

pub(super) fn surface_block(toks: &[Token], marker_pos: usize) -> Option<(NurbsSurface, usize)> {
    located_surface_block(toks, marker_pos).map(|block| (block.surface, block.controls.end))
}

fn located_surface_block(toks: &[Token], marker_pos: usize) -> Option<SurfaceBlock> {
    let marker = toks::marker_at(toks, marker_pos)?;
    let mut cur = Cur::at(toks, marker_pos.checked_add(1)?);

    let degrees = cur.pos();
    let degree_u = cur.take_long()?;
    let degree_v = cur.take_long()?;
    if !(1..=20).contains(&degree_u) || !(1..=20).contains(&degree_v) {
        return None;
    }
    // Some caches carry an optional scope identifier (`u`/`v`/`both`) before
    // the enum block; skip it so knot counts stay aligned.
    if matches!(cur.peek(), Some(Token::Ident(_))) {
        cur.bump();
    }
    let closures = cur.pos();
    let mut enums = [0i64; 4];
    for e in &mut enums {
        *e = cur.take_enum()?;
    }
    let n_uniq_u = cur.take_long()?;
    let n_uniq_v = cur.take_long()?;
    if n_uniq_u < 1 || n_uniq_v < 1 {
        return None;
    }

    let u_start = cur.pos();
    let (u_knots, n_poles_u) = knots(&mut cur, usize::try_from(n_uniq_u).ok()?, degree_u)?;
    let v_start = cur.pos();
    let (v_knots, n_poles_v) = knots(&mut cur, usize::try_from(n_uniq_v).ok()?, degree_v)?;
    let controls = cur.pos();
    let pole_count = n_poles_u.checked_mul(n_poles_v)?;
    if cadmpeg_core::decode::u64_from_index(pole_count) > MAX_RECOVERY_SURFACE_POLES {
        return None;
    }

    // Grid is stored v-major (v outer, u inner); transpose to the IR's u-major
    // order where index `u * v_count + v` is pole `(u, v)`.
    let poles = control_points(&mut cur, pole_count, marker)?;
    let grid = poles.into_transposed_grid(n_poles_u, n_poles_v)?;
    let surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(
            u32::try_from(degree_u).ok()?,
            u_knots,
            is_periodic(enums[0]),
        ),
        NurbsSurfaceAxis::new(
            u32::try_from(degree_v).ok()?,
            v_knots,
            is_periodic(enums[1]),
        ),
        grid,
        false,
    )
    .ok()?;
    Some(SurfaceBlock {
        surface,
        degrees,
        closures,
        knots: [u_start..v_start, v_start..controls],
        controls: controls..cur.pos(),
    })
}

/// One decoded curve block and the positions of its stored values.
pub(super) struct CurveBlock<T> {
    pub(super) curve: T,
    pub(super) degree: usize,
    pub(super) knots: Range<usize>,
    pub(super) controls: Range<usize>,
}

/// The fields of a curve block before its poles.
pub(super) struct CurveHeader {
    pub(super) marker: BsplineMarker,
    pub(super) degree: u32,
    pub(super) knots: Vec<f64>,
    pub(super) pole_count: usize,
    pub(super) periodic: bool,
}

/// Read the curve block whose marker is at `marker_pos`. `finish` reads the
/// poles, which are the only fields that depend on the dimension.
pub(super) fn located_curve<T>(
    toks: &[Token],
    marker_pos: usize,
    finish: impl FnOnce(&mut Cur<'_>, CurveHeader) -> Option<T>,
) -> Option<CurveBlock<T>> {
    let marker = toks::marker_at(toks, marker_pos)?;
    let mut cur = Cur::at(toks, marker_pos.checked_add(1)?);
    let degree_position = cur.pos();
    let degree = cur.take_long()?;
    if !(1..=20).contains(&degree) {
        return None;
    }
    let closure = cur.take_enum()?;
    let n_uniq = cur.take_long()?;
    if n_uniq < 1 {
        return None;
    }
    let knot_start = cur.pos();
    let (knots, pole_count) = knots(&mut cur, usize::try_from(n_uniq).ok()?, degree)?;
    let controls = cur.pos();
    let header = CurveHeader {
        marker,
        degree: u32::try_from(degree).ok()?,
        knots,
        pole_count,
        periodic: is_periodic(closure),
    };
    Some(CurveBlock {
        curve: finish(&mut cur, header)?,
        degree: degree_position,
        knots: knot_start..controls,
        controls: controls..cur.pos(),
    })
}

fn located_curve_block(toks: &[Token], marker_pos: usize) -> Option<CurveBlock<NurbsCurve>> {
    located_curve(toks, marker_pos, |cur, header| {
        let poles = control_points(cur, header.pole_count, header.marker)?.into_lane();
        NurbsCurve::new(header.degree, header.knots, poles, header.periodic).ok()
    })
}

pub(super) fn curve_block(toks: &[Token], marker_pos: usize) -> Option<(NurbsCurve, usize)> {
    located_curve_block(toks, marker_pos).map(|block| (block.curve, block.controls.end))
}

impl Cur<'_> {
    pub(super) fn take_curve_block(&mut self) -> Option<NurbsCurve> {
        let (curve, end) = curve_block(self.toks(), self.pos())?;
        self.set_pos(end);
        Some(curve)
    }

    pub(super) fn take_surface_block(&mut self) -> Option<NurbsSurface> {
        let (surface, end) = surface_block(self.toks(), self.pos())?;
        self.set_pos(end);
        Some(surface)
    }
}

/// The fields between the name of a construction scope and its first other
/// field. They state the form of the layout, and with it the place of the
/// solved shape (`asm.md` §6.3).
struct Opening<'a> {
    name: &'a str,
    revision: bool,
    form: bool,
    block: Option<usize>,
}

impl<'a> Opening<'a> {
    fn read(scope: &'a [Token]) -> Option<Self> {
        let [Token::SubtypeOpen, Token::Ident(name) | Token::SubIdent(name), fields @ ..] = scope
        else {
            return None;
        };
        if toks::marker_at(scope, 1).is_some() {
            return None;
        }
        let revision = matches!(fields.first(), Some(Token::Long(revision)) if *revision > 0);
        let form = matches!(fields.get(usize::from(revision)), Some(Token::Enum(_)));
        let next = 2_usize
            .checked_add(usize::from(revision))?
            .checked_add(usize::from(form))?;
        Some(Self {
            name: name.as_str(),
            revision,
            form,
            block: toks::marker_at(scope, next).map(|_| next),
        })
    }
}

fn located_solved_surface_with_markers(scope: &[Token], markers: &[usize]) -> Option<SurfaceBlock> {
    let decode = |marker| located_surface_block(scope, marker);
    Opening::read(scope)
        .and_then(|opening| opening.block)
        .and_then(decode)
        .or_else(|| markers.iter().copied().rev().find_map(decode))
}

fn located_solved_surface(scope: &[Token]) -> Option<SurfaceBlock> {
    let markers = toks::owned_marker_positions(scope)?;
    located_solved_surface_with_markers(scope, &markers)
}

pub(super) fn solved_surface_block(scope: &[Token]) -> Option<(NurbsSurface, usize)> {
    located_solved_surface(scope).map(|block| (block.surface, block.controls.end))
}

/// The marker of the solved curve among those that its scope owns.
enum SolvedMarker {
    First,
    Last,
    At(usize),
}

impl SolvedMarker {
    fn of(scope: &[Token]) -> Option<Self> {
        if is_early_close_projection(scope) {
            return None;
        }
        match Opening::read(scope) {
            None => Some(Self::First),
            Some(Opening {
                name: "subset_int_cur" | "subsetintcur",
                revision: false,
                ..
            }) => Some(Self::Last),
            Some(Opening {
                block: Some(marker),
                ..
            }) => Some(Self::At(marker)),
            Some(Opening {
                revision: true,
                form: true,
                ..
            }) => None,
            Some(_) => Some(Self::Last),
        }
    }
}

fn is_early_close_projection(scope: &[Token]) -> bool {
    let opening = Opening::read(scope);
    matches!(
        opening,
        Some(Opening {
            name: "proj_int_cur" | "projcur",
            revision: false,
            block: None,
            ..
        })
    ) && matches!(scope, [.., Token::True | Token::False, Token::SubtypeClose])
}

fn early_close_projection_from_owned<'t>(
    toks: &'t [Token],
    owned: &toks::OwnedDefs<'_>,
) -> Option<(usize, &'t [Token])> {
    let slice = owned.as_slice();
    let def = slice
        .iter()
        .find(|def| def.name == "proj_int_cur")
        .or_else(|| slice.iter().find(|def| def.name == "projcur"))?;
    let scope = toks.get(def.start..=def.end?)?;
    is_early_close_projection(scope).then_some((def.start, scope))
}

pub(super) fn located_early_close_projection(toks: &[Token]) -> Option<(usize, &[Token])> {
    let owned = toks::OwnedDefs::collect(toks)?;
    early_close_projection_from_owned(toks, &owned)
}

/// The solved curve of a record: where its scope starts, the tokens that its
/// block is placed in, and the block.
fn placed_solved_curve<'t>(
    record: &'t [Token],
    owned: &toks::OwnedDefs<'_>,
) -> Option<(usize, &'t [Token], CurveBlock<NurbsCurve>)> {
    let (start, scope, markers) = match early_close_projection_from_owned(record, owned) {
        Some((start, scope)) => (start, scope, &[][..]),
        None => toks::cache_scope_with_markers_from_owned(record, owned)?,
    };
    if is_early_close_projection(scope) {
        let tokens = record.get(start..)?;
        return Some((start, tokens, located_curve_block(tokens, scope.len())?));
    }
    let decode = |marker| located_curve_block(scope, marker);
    let mut markers = markers.iter().copied();
    let block = match SolvedMarker::of(scope)? {
        SolvedMarker::First => markers.find_map(decode),
        SolvedMarker::Last => markers.rev().find_map(decode),
        SolvedMarker::At(marker) => decode(marker),
    }?;
    Some((start, scope, block))
}

/// The solved curve of a record and the token after its block.
pub(super) fn solved_curve_and_next<'t>(
    record: &'t [Token],
    owned: &toks::OwnedDefs<'_>,
) -> Option<(NurbsCurve, Option<&'t Token>)> {
    let (_, tokens, block) = placed_solved_curve(record, owned)?;
    Some((block.curve, tokens.get(block.controls.end)))
}

#[cfg(test)]
pub(super) fn surface_cache(toks: &[Token]) -> Option<NurbsSurface> {
    let owned = toks::OwnedDefs::collect(toks)?;
    let (_, scope, markers) = toks::cache_scope_with_markers_from_owned(toks, &owned)?;
    located_solved_surface_with_markers(scope, markers).map(|block| block.surface)
}

/// Whether a surface cache keeps the fit tolerance that is stored after it. A
/// decoded construction carries the tolerance itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceCacheFit {
    /// The construction of the surface carries the tolerance.
    OnConstruction,
    /// The cache is the only carrier of the surface.
    OnCache,
}

fn is_variable_blend(scope: &[Token]) -> bool {
    matches!(scope, [Token::SubtypeOpen, Token::Ident(name) | Token::SubIdent(name), ..]
        if crate::nurbs::blend::VARIABLE_BLEND_NAMES.contains(&name.as_str()))
}

/// The solved surface that a construction scope owns, with its fit tolerance.
pub(super) fn owned_surface_cache(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scope: &[Token],
) -> Option<Result<NurbsSurface, cadmpeg_core::CodecError>> {
    if is_variable_blend(scope) {
        let _depth = propagate_resource!(ctx.enter_nested("admit ASM variable-blend cache"));
        let cache_marker = propagate_resource!(crate::nurbs::blend::var_blend_spl_sur(
            ctx,
            scope,
            crate::nurbs::blend::SupportCaches::Skip,
        )
        .transpose()
        .map(|decoded| decoded.and_then(|decoded| decoded.current_cache_marker)));
        return surface_block(scope, cache_marker?).map(|block| Ok(with_fit(block, scope)));
    }
    solved_surface_block(scope).map(|block| Ok(with_fit(block, scope)))
}

/// Attach the fit tolerance that follows a solved surface in `tokens`. An
/// invalid tolerance leaves the surface without one.
fn with_fit((mut surface, end): (NurbsSurface, usize), tokens: &[Token]) -> NurbsSurface {
    if let Some(Token::Double(value)) = tokens.get(end) {
        surface.set_cache_fit_tolerance(
            cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(value * LEN_TO_MM).ok(),
        );
    }
    surface
}

pub(super) fn curve_cache(toks: &[Token]) -> Option<NurbsCurve> {
    let owned = toks::OwnedDefs::collect(toks)?;
    placed_solved_curve(toks, &owned).map(|(_, _, block)| block.curve)
}

pub(super) fn owned_curve_cache(scope: toks::SubtypeScope<'_>) -> Option<NurbsCurve> {
    let decode = |marker| located_curve_block(scope.tokens(), marker);
    let block = match SolvedMarker::of(scope.tokens())? {
        SolvedMarker::First => scope.find_owned_marker(decode),
        SolvedMarker::Last => scope.rfind_owned_marker(decode),
        SolvedMarker::At(marker) => decode(marker),
    }?;
    Some(block.curve)
}

/// Decode a surface cache, following subtype-table references.
pub fn surface_cache_resolving_refs(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &toks::SubtypeTable,
    fit: SurfaceCacheFit,
) -> Option<Result<NurbsSurface, cadmpeg_core::CodecError>> {
    toks::first_through_refs(
        (toks, table),
        || Ok(()),
        |tokens| {
            if let Some((_, _, scope)) =
                toks::find_owned_subtype_def(tokens, crate::nurbs::blend::VARIABLE_BLEND_NAMES)
            {
                let cache = scope.and_then(|scope| owned_surface_cache(ctx, scope.tokens()));
                return Ok(cache.transpose()?.map_or(Lookup::Rejected, Lookup::Found));
            }
            let cache = toks::OwnedDefs::collect(tokens)
                .and_then(|owned| {
                    let (_, scope, markers) =
                        toks::cache_scope_with_markers_from_owned(tokens, &owned)?;
                    let block = located_solved_surface_with_markers(scope, markers)?;
                    let block = (block.surface, block.controls.end);
                    Some(match fit {
                        SurfaceCacheFit::OnConstruction => block.0,
                        SurfaceCacheFit::OnCache => with_fit(block, scope),
                    })
                })
                .or_else(|| crate::nurbs::pipe::unstamped_pipe_surface(tokens, table));
            Ok(cache.into())
        },
    )
}

/// The solved surface of a support scope, or of the construction that it names.
pub(super) fn owned_surface_cache_resolving_refs(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scope: toks::SubtypeScope<'_>,
    table: &toks::SubtypeTable,
) -> Option<Result<NurbsSurface, cadmpeg_core::CodecError>> {
    toks::first_through_refs(
        (scope.tokens(), table),
        || Ok(()),
        |tokens| {
            let cache = owned_surface_cache(ctx, tokens)
                .transpose()?
                .or_else(|| crate::nurbs::pipe::unstamped_pipe_surface(tokens, table));
            Ok(cache.into())
        },
    )
}

/// Decode a curve cache, following subtype-table references.
pub fn curve_cache_resolving_refs(
    toks: &[Token],
    table: &toks::SubtypeTable,
) -> Option<NurbsCurve> {
    curve_through_refs(toks, table, curve_cache)
}

/// The solved curve of a curve scope, or of the construction that it names.
pub(super) fn owned_curve_cache_resolving_refs(
    scope: toks::SubtypeScope<'_>,
    table: &toks::SubtypeTable,
) -> Option<NurbsCurve> {
    curve_through_refs(scope.tokens(), table, |tokens| {
        owned_curve_cache(toks::subtype_span(tokens, 0)?)
    })
}

fn curve_through_refs(
    toks: &[Token],
    table: &toks::SubtypeTable,
    cache: impl Fn(&[Token]) -> Option<NurbsCurve>,
) -> Option<NurbsCurve> {
    let Ok(curve) = toks::first_through_refs(
        (toks, table),
        || Ok::<_, std::convert::Infallible>(()),
        |tokens| {
            Ok(match cache(tokens) {
                None if located_early_close_projection(tokens).is_some() => Lookup::Rejected,
                cache => cache.into(),
            })
        },
    )?;
    Some(curve)
}

/// The stored values of a surface cache that an edit writes.
pub struct SurfacePatchLayout {
    /// Decoded surface cache.
    pub surface: NurbsSurface,
    controls: DoubleRun,
    /// Native payload offsets for U knots.
    pub u_knots: KnotLayout,
    /// Native payload offsets for V knots.
    pub v_knots: KnotLayout,
    /// Payload offsets for the U/V closure enums.
    pub periodic_value_offsets: [usize; 2],
    /// Payload offsets for the U/V degree integers.
    pub degree_value_offsets: [usize; 2],
}

impl SurfacePatchLayout {
    fn new(payload: &LexedPayload, scope_start: usize, block: SurfaceBlock) -> Option<Self> {
        let value = |position: usize| payload.value_offset(scope_start.checked_add(position)?);
        let [u_knots, v_knots] = &block.knots;
        Some(Self {
            controls: DoubleRun::new(payload, scope_start, &block.controls)?,
            u_knots: payload.knot_layout(scope_start, u_knots)?,
            v_knots: payload.knot_layout(scope_start, v_knots)?,
            periodic_value_offsets: [
                value(block.closures)?,
                value(block.closures.checked_add(1)?)?,
            ],
            degree_value_offsets: [value(block.degrees)?, value(block.degrees.checked_add(1)?)?],
            surface: block.surface,
        })
    }

    /// Offset immediately after the final control component.
    pub fn end(&self) -> usize {
        self.controls.end()
    }

    /// Native v-major tagged-double payload offsets, excluding each tag byte.
    pub fn control_value_offsets(&self) -> impl ExactSizeIterator<Item = usize> + '_ {
        self.controls.value_offsets()
    }
}

struct DoubleRun {
    first_value: usize,
    end: usize,
    count: usize,
}

impl DoubleRun {
    const DOUBLE_LEN: usize = 9;

    fn new(payload: &LexedPayload, scope_start: usize, tokens: &Range<usize>) -> Option<Self> {
        let start = payload.offset(scope_start.checked_add(tokens.start)?)?;
        let count = tokens.len();
        let end = start.checked_add(count.checked_mul(Self::DOUBLE_LEN)?)?;
        let first_value = if count == 0 {
            start
        } else {
            start.checked_add(1)?
        };
        Some(Self {
            first_value,
            end,
            count,
        })
    }

    fn end(&self) -> usize {
        self.end
    }

    fn value_offsets(&self) -> impl ExactSizeIterator<Item = usize> + '_ {
        StrideOffsets::new(self.first_value, self.count, Self::DOUBLE_LEN)
    }
}

pub(super) struct StrideOffsets {
    next: usize,
    remaining: usize,
    stride: usize,
}

impl StrideOffsets {
    pub(super) fn new(first: usize, count: usize, stride: usize) -> Self {
        Self {
            next: first,
            remaining: count,
            stride,
        }
    }
}

impl Iterator for StrideOffsets {
    type Item = usize;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        let current = self.next;
        self.remaining = self.remaining.checked_sub(1)?;
        if self.remaining > 0 {
            self.next = self.next.checked_add(self.stride)?;
        }
        Some(current)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for StrideOffsets {}

/// Lay out a block of the scope that holds the solved shape of a record.
/// `build` takes the payload, the start of the scope, its tokens and the
/// markers that it owns.
fn in_cache_scope<T>(
    record: &[u8],
    int_width: RefWidth,
    build: impl FnOnce(&LexedPayload, usize, &[Token], &[usize]) -> Option<T>,
) -> Option<T> {
    let payload = LexedPayload::new(record, int_width);
    in_cache_scope_with_payload(&payload, build)
}

fn in_cache_scope_with_payload<T>(
    payload: &LexedPayload,
    build: impl FnOnce(&LexedPayload, usize, &[Token], &[usize]) -> Option<T>,
) -> Option<T> {
    let owned = toks::OwnedDefs::collect(payload.tokens())?;
    let (start, scope, markers) =
        toks::cache_scope_with_markers_from_owned(payload.tokens(), &owned)?;
    build(payload, start, scope, markers)
}

/// Locate the solved surface of a spline record, the one that
/// [`surface_cache_resolving_refs`] reads, at the stream's known integer width.
pub fn solved_surface_patch_layout(
    record: &[u8],
    int_width: RefWidth,
) -> Option<SurfacePatchLayout> {
    in_cache_scope(record, int_width, |payload, start, scope, markers| {
        let block = located_solved_surface_with_markers(scope, markers)?;
        SurfacePatchLayout::new(payload, start, block)
    })
}

/// Locate the surface block at `ordinal` among valid surface caches at the
/// stream's known integer width.
pub fn surface_patch_layout_at(
    record: &[u8],
    ordinal: usize,
    int_width: RefWidth,
) -> Option<SurfacePatchLayout> {
    in_cache_scope(record, int_width, |payload, start, scope, markers| {
        let mut blocks = markers
            .iter()
            .filter_map(|&marker| located_surface_block(scope, marker));
        SurfacePatchLayout::new(payload, start, blocks.nth(ordinal)?)
    })
}

/// The stored values of a curve cache that an edit writes.
pub struct CurvePatchLayout {
    /// Decoded curve cache.
    pub curve: NurbsCurve,
    controls: DoubleRun,
    /// Native unique-knot payloads.
    pub knots: KnotLayout,
    /// Payload offset for the closure enum.
    pub periodic_value_offset: usize,
    /// Payload offset for the degree integer.
    pub degree_value_offset: usize,
}

impl CurvePatchLayout {
    fn new(
        payload: &LexedPayload,
        scope_start: usize,
        block: CurveBlock<NurbsCurve>,
    ) -> Option<Self> {
        let degree_index = scope_start.checked_add(block.degree)?;
        Some(Self {
            controls: DoubleRun::new(payload, scope_start, &block.controls)?,
            knots: payload.knot_layout(scope_start, &block.knots)?,
            periodic_value_offset: payload.value_offset(degree_index.checked_add(1)?)?,
            degree_value_offset: payload.value_offset(degree_index)?,
            curve: block.curve,
        })
    }

    /// Offset immediately after the final control component.
    pub fn end(&self) -> usize {
        self.controls.end()
    }

    /// Tagged-double payload offsets in pole/component order.
    pub fn control_value_offsets(&self) -> impl ExactSizeIterator<Item = usize> + '_ {
        self.controls.value_offsets()
    }
}

/// Locate the solved curve of a record, the one that
/// [`curve_cache_resolving_refs`] reads, at the stream's known integer width.
pub fn solved_curve_patch_layout(record: &[u8], int_width: RefWidth) -> Option<CurvePatchLayout> {
    let payload = LexedPayload::new(record, int_width);
    let owned = toks::OwnedDefs::collect(payload.tokens())?;
    let (start, _, block) = placed_solved_curve(payload.tokens(), &owned)?;
    CurvePatchLayout::new(&payload, start, block)
}

/// Locate the final 3D curve cache of a record, such as the spine of a
/// rolling-ball blend, at the stream's known integer width.
pub fn final_curve_patch_layout(record: &[u8], int_width: RefWidth) -> Option<CurvePatchLayout> {
    let payload = LexedPayload::new(record, int_width);
    if let Some(pos) = crate::nurbs::blend::rolling_ball_spine_curve_pos(payload.tokens()) {
        if let Some(block) = located_curve_block(payload.tokens(), pos) {
            return CurvePatchLayout::new(&payload, 0, block);
        }
    }
    in_cache_scope_with_payload(&payload, |payload, start, scope, markers| {
        let mut blocks = markers
            .iter()
            .rev()
            .filter_map(|&marker| located_curve_block(scope, marker));
        CurvePatchLayout::new(payload, start, blocks.next()?)
    })
}

#[cfg(test)]
mod tests {

    use crate::nurbs::toks::SubtypeTable;
    use crate::test_support::sab::tokens;
    use crate::test_support::with_service_context;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;

    const PLANE: &str = "nubs L1 L1 E0 E0 E0 E0 L2 L2 0. L1 1. L1 0. L1 1. L1 \
         0. 0. 0. 1. 0. 0. 0. 1. 0. 1. 1. 0.";

    #[test]
    fn an_invalid_fit_tolerance_leaves_the_solved_surface() {
        for (tolerance, kept) in [("0.5", Some(5.0)), ("-1.0", None)] {
            let scope = tokens(&format!("{{ exact_spl_sur {PLANE} {tolerance} }}"));
            let surface = with_service_context(&[], |ctx| super::owned_surface_cache(ctx, &scope))
                .unwrap()
                .expect("a solved surface")
                .unwrap();
            assert_eq!(
                surface
                    .cache_fit_tolerance()
                    .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
                kept
            );
        }
    }

    #[test]
    fn a_curve_without_a_solved_shape_does_not_take_that_of_its_operand() {
        let line = "{ exact_int_cur nubs L1 E0 L2 0. L1 1. L1 0. 0. 0. 1. 0. 0. 0. }";
        let table = SubtypeTable::from_definitions(vec![(tokens(line).into(), 0)]);
        let curve = |text: &str| {
            let scope = tokens(text);
            let scope = crate::nurbs::toks::subtype_span(&scope, 0).unwrap();
            super::owned_curve_cache_resolving_refs(scope, &table)
        };
        assert!(curve("{ ref L0 }").is_some());
        assert!(curve("{ offset_int_cur F intcurve F { ref L0 } 0. 1. V0,0,1 }").is_none());
    }

    #[test]
    fn cached_nurbs_recovery_admits_large_knot_tables() {
        use crate::sab::Token;
        let mut curve = vec![
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Enum(0),
            Token::Long(1_001),
        ];
        for index in 0_u32..1_001 {
            curve.extend([Token::Double(f64::from(index)), Token::Long(1)]);
        }
        for index in 0_u32..1_001 {
            curve.extend([
                Token::Double(f64::from(index)),
                Token::Double(0.0),
                Token::Double(0.0),
            ]);
        }
        let (decoded, end) = super::curve_block(&curve, 0).unwrap();
        assert_eq!(decoded.control_points().len(), 1_001);
        assert_eq!(decoded.knots().len(), 1_003);
        assert_eq!(end, curve.len());
        for width in [
            crate::kernel_header::RefWidth::Four,
            crate::kernel_header::RefWidth::Eight,
        ] {
            let bytes = knot_block_bytes(&curve, width);
            let decoded = super::solved_curve_patch_layout(&bytes, width).unwrap();
            assert_eq!(decoded.curve.control_points().len(), 1_001);
            assert_eq!(decoded.knots.value_offsets.len(), 1_001);
            assert_eq!(decoded.end(), bytes.len());
        }
        let mut surface = vec![
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Long(1),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Long(2),
            Token::Long(1_001),
        ];
        for count in [2_u32, 1_001] {
            for index in 0..count {
                surface.extend([Token::Double(f64::from(index)), Token::Long(1)]);
            }
        }
        for v in 0_u32..1_001 {
            for u in 0_u32..2 {
                surface.extend([
                    Token::Double(f64::from(u)),
                    Token::Double(f64::from(v)),
                    Token::Double(0.0),
                ]);
            }
        }
        let (decoded, end) = super::surface_block(&surface, 0).unwrap();
        assert_eq!(decoded.poles().len(), 2_002);
        assert_eq!(decoded.v_knots().len(), 1_003);
        assert_eq!(end, surface.len());
        for width in [
            crate::kernel_header::RefWidth::Four,
            crate::kernel_header::RefWidth::Eight,
        ] {
            let bytes = knot_block_bytes(&surface, width);
            let decoded = super::solved_surface_patch_layout(&bytes, width).unwrap();
            assert_eq!(decoded.surface.poles().len(), 2_002);
            assert_eq!(decoded.v_knots.value_offsets.len(), 1_001);
            assert_eq!(decoded.end(), bytes.len());
        }
    }

    #[test]
    fn cached_surface_past_the_pole_limit_is_not_recovered() {
        use crate::sab::Token;
        let mut grid = vec![
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Long(1),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Long(449),
            Token::Long(449),
        ];
        for _ in 0..2 {
            for index in 0_u32..449 {
                grid.extend([Token::Double(f64::from(index)), Token::Long(1)]);
            }
        }
        grid.extend(std::iter::repeat_n(Token::Double(0.0), 449 * 449 * 3));
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("root");
        assert!(
            super::surface_block(&grid, 0).is_none(),
            "a grid past the pole ceiling is not recovered"
        );
        assert!(ctx.resource_refusal().is_none());
    }

    fn knot_block_bytes(
        tokens: &[crate::sab::Token],
        width: crate::kernel_header::RefWidth,
    ) -> Vec<u8> {
        use crate::sab::Token;
        let mut bytes = Vec::new();
        for token in tokens {
            match token {
                Token::Ident(name) => {
                    bytes.extend([0x0d, u8::try_from(name.len()).unwrap()]);
                    bytes.extend(name.as_bytes());
                }
                Token::Double(value) => {
                    bytes.push(0x06);
                    bytes.extend(value.to_le_bytes());
                }
                Token::Long(value) | Token::Enum(value) => {
                    bytes.push(if matches!(token, Token::Long(_)) {
                        0x04
                    } else {
                        0x15
                    });
                    match width {
                        crate::kernel_header::RefWidth::Four => {
                            bytes.extend(i32::try_from(*value).unwrap().to_le_bytes());
                        }
                        crate::kernel_header::RefWidth::Eight => bytes.extend(value.to_le_bytes()),
                    }
                }
                _ => panic!("not a knot-block token"),
            }
        }
        bytes
    }

    #[test]
    fn knot_counts_without_complete_source_fields_do_not_allocate() {
        use crate::sab::Token;
        let curve = [
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Enum(0),
            Token::Long(i64::MAX),
            Token::Double(0.0),
            Token::Long(1),
        ];
        assert!(super::curve_block(&curve, 0).is_none());
        let surface = [
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Long(1),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Long(i64::MAX),
            Token::Long(2),
            Token::Double(0.0),
            Token::Long(1),
        ];
        assert!(super::surface_block(&surface, 0).is_none());
        for width in [
            crate::kernel_header::RefWidth::Four,
            crate::kernel_header::RefWidth::Eight,
        ] {
            let mut truncated = curve.clone();
            truncated[3] = Token::Long(i64::from(i32::MAX));
            assert!(
                super::solved_curve_patch_layout(&knot_block_bytes(&truncated, width), width)
                    .is_none()
            );
        }
    }

    fn variable_blend_tokens(name: &str, current: i64) -> Vec<crate::sab::Token> {
        use crate::sab::Token;
        let mut tokens = vec![
            Token::SubtypeOpen,
            Token::Ident(name.into()),
            Token::Long(1),
        ];
        for _ in 0..2 {
            tokens.extend([
                Token::Str("blend_support_zero_curve".into()),
                Token::Ident("null_surface".into()),
                Token::Ident("null_curve".into()),
                Token::Ident("nullbs".into()),
                Token::Position([0.0; 3]),
                Token::Ident("nullbs".into()),
            ]);
        }
        tokens.extend([
            Token::Ident("straight".into()),
            Token::Position([0.0; 3]),
            Token::Vector3([1.0, 0.0, 0.0]),
            Token::True,
            Token::Double(0.0),
            Token::True,
            Token::Double(1.0),
            Token::Double(0.0),
            Token::Double(0.0),
            Token::Enum(0),
            Token::Str("two_ends".into()),
            Token::Enum(0),
            Token::True,
            Token::Double(0.0),
            Token::Double(1.0),
            Token::Double(1.0),
            Token::Double(1.0),
            Token::Enum(7),
            Token::Double(1.0),
            Token::Double(1.0),
            Token::Double(0.0),
            Token::Double(1.0),
            Token::Double(0.0),
            Token::False,
            Token::Long(current),
            Token::Double(0.001),
            Token::Double(0.001),
            Token::Long(1),
            Token::Enum(0),
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Long(1),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Long(2),
            Token::Long(2),
        ]);
        for _ in 0..2 {
            tokens.extend([
                Token::Double(0.0),
                Token::Long(1),
                Token::Double(1.0),
                Token::Long(1),
            ]);
        }
        for point in [[7., 0., 0.], [8., 0., 0.], [7., 1., 0.], [8., 1., 0.]] {
            tokens.extend(point.map(Token::Double));
        }
        tokens.extend([
            Token::Double(0.001),
            Token::Long(0),
            Token::Long(0),
            Token::Long(0),
            Token::Long(0),
            Token::Long(0),
            Token::Long(0),
            Token::False,
            Token::Long(0),
            Token::Long(0),
            Token::Long(0),
            Token::Ident("null_curve".into()),
            Token::True,
            Token::True,
            Token::False,
            Token::False,
            Token::Ident("nullbs".into()),
            Token::Ident("nullbs".into()),
            Token::SubtypeClose,
        ]);
        tokens
    }

    #[test]
    fn variable_blend_cache_reference_cycles_do_not_recurse() {
        use crate::sab::{Record, Token};
        fn records(name: &str, side: usize) -> [Record; 1] {
            let mut tokens = variable_blend_tokens(name, 1);
            tokens.splice(
                side + 1..side + 2,
                [
                    Token::Ident("spline".into()),
                    Token::False,
                    Token::SubtypeOpen,
                    Token::Ident("ref".into()),
                    Token::Long(0),
                    Token::SubtypeClose,
                    Token::False,
                    Token::False,
                    Token::False,
                    Token::False,
                ],
            );
            [Record {
                index: 0,
                name: "spline".into(),
                tokens: tokens.into(),
                offset: 0,
                len: 0,
            }]
        }
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 3;
        for name in crate::nurbs::blend::VARIABLE_BLEND_NAMES {
            for side in [3, 9] {
                let records = records(name, side);
                let table = SubtypeTable::from_records(&records);
                let scope = table.span(0).unwrap();
                let arena = DecodeArena::new();
                let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
                let surface = super::owned_surface_cache_resolving_refs(&ctx, scope, &table)
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    surface.poles()[0].get(),
                    cadmpeg_ir::math::Point3::new(70., 0., 0.),
                    "{name}, side token {side}"
                );
                if let Some(Err(error)) =
                    crate::nurbs::proc_surface::procedural_surface_resolving_refs(
                        &ctx,
                        &records[0].tokens,
                        &table,
                    )
                {
                    panic!("{name}, side token {side}: {error:?}");
                }
            }
        }

        let records = records("var_blend_spl_sur", 3);
        let table = SubtypeTable::from_records(&records);
        let scope = table.span(0).unwrap();
        policy.limits.max_recursion_depth = 0;
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let error = super::owned_surface_cache_resolving_refs(&ctx, scope, &table)
            .unwrap()
            .unwrap_err();
        let CodecError::ResourceLimit(limit) = error else {
            panic!("depth refusal: {error:?}");
        };
        assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
        assert_eq!(limit.operation, "admit ASM variable-blend cache");
    }

    #[test]
    fn unclosed_variable_blend_does_not_fall_through_to_other_surface_cache() {
        use crate::sab::Token;
        let table = SubtypeTable::from_records(&[]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();

        let mut tokens = variable_blend_tokens("other_def", 1);
        assert!(
            super::surface_cache_resolving_refs(
                &ctx,
                &tokens,
                &table,
                super::SurfaceCacheFit::OnConstruction
            )
            .is_some_and(|res| res.is_ok()),
            "closed other_def should decode its surface cache on its own"
        );

        tokens.extend([
            Token::SubtypeOpen,
            Token::Ident("var_blend_spl_sur".into()),
            Token::Long(1),
        ]);
        assert!(
            super::surface_cache_resolving_refs(
                &ctx,
                &tokens,
                &table,
                super::SurfaceCacheFit::OnConstruction
            )
            .is_none(),
            "unclosed variable-blend def must refuse rather than falling through to other_def"
        );
    }
}
