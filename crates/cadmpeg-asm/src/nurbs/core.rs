// SPDX-License-Identifier: Apache-2.0
//! Core cached B-spline surface and curve blocks: the grammar of a block, the
//! choice of the block that is the solved shape itself, and the payload offsets
//! of the values that an edit of the stored bytes writes.

use crate::kernel_header::RefWidth;
use crate::nurbs::reader::{collect_poles, is_periodic, BsplineMarker, KnotLayout, ReadPoles3};
use crate::nurbs::toks::{self, Cur, LexedPayload};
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
    let mut cur = Cur::at(toks, marker_pos + 1);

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

struct CurveBlock {
    curve: NurbsCurve,
    degree: usize,
    knots: Range<usize>,
    controls: Range<usize>,
}

pub(super) fn curve_block(toks: &[Token], marker_pos: usize) -> Option<(NurbsCurve, usize)> {
    located_curve_block(toks, marker_pos).map(|block| (block.curve, block.controls.end))
}

fn located_curve_block(toks: &[Token], marker_pos: usize) -> Option<CurveBlock> {
    let marker = toks::marker_at(toks, marker_pos)?;
    let mut cur = Cur::at(toks, marker_pos + 1);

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
    let (knot_vector, n_poles) = knots(&mut cur, usize::try_from(n_uniq).ok()?, degree)?;
    let controls = cur.pos();
    let poles = control_points(&mut cur, n_poles, marker)?;

    let curve = NurbsCurve::new(
        u32::try_from(degree).ok()?,
        knot_vector,
        poles.into_lane(),
        is_periodic(closure),
    )
    .ok()?;
    Some(CurveBlock {
        curve,
        degree: degree_position,
        knots: knot_start..controls,
        controls: controls..cur.pos(),
    })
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
        let next = 2 + usize::from(revision) + usize::from(form);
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

fn located_solved_surface_in_scope(scope: toks::SubtypeScope<'_>) -> Option<SurfaceBlock> {
    let tokens = scope.tokens();
    let decode = |marker| located_surface_block(tokens, marker);
    Opening::read(tokens)
        .and_then(|opening| opening.block)
        .and_then(decode)
        .or_else(|| scope.for_each_owned_marker_rev(decode))
}

pub(super) fn solved_surface_block(scope: &[Token]) -> Option<(NurbsSurface, usize)> {
    located_solved_surface(scope).map(|block| (block.surface, block.controls.end))
}

fn located_solved_curve_with_markers(scope: &[Token], markers: &[usize]) -> Option<CurveBlock> {
    if is_early_close_projection(scope) {
        return None;
    }
    let decode = |marker| located_curve_block(scope, marker);
    match Opening::read(scope) {
        None => markers.iter().copied().find_map(decode),
        Some(Opening {
            name: "subset_int_cur" | "subsetintcur",
            revision: false,
            ..
        }) => markers.iter().copied().rev().find_map(decode),
        Some(Opening {
            block: Some(marker),
            ..
        }) => decode(marker),
        Some(Opening {
            revision: true,
            form: true,
            ..
        }) => None,
        Some(_) => markers.iter().copied().rev().find_map(decode),
    }
}

fn located_solved_curve_in_scope(scope: toks::SubtypeScope<'_>) -> Option<CurveBlock> {
    let tokens = scope.tokens();
    if is_early_close_projection(tokens) {
        return None;
    }
    let decode = |marker| located_curve_block(tokens, marker);
    match Opening::read(tokens) {
        None => scope.find_owned_marker(decode),
        Some(Opening {
            name: "subset_int_cur" | "subsetintcur",
            revision: false,
            ..
        }) => scope.for_each_owned_marker_rev(decode),
        Some(Opening {
            block: Some(marker),
            ..
        }) => decode(marker),
        Some(Opening {
            revision: true,
            form: true,
            ..
        }) => None,
        Some(_) => scope.for_each_owned_marker_rev(decode),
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

pub(super) fn early_close_projection_from_owned<'t>(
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

fn placed_solved_curve_with_markers<'t>(
    record: &'t [Token],
    start: usize,
    scope: &'t [Token],
    markers: Option<&[usize]>,
) -> Option<(&'t [Token], CurveBlock)> {
    if is_early_close_projection(scope) {
        let tokens = record.get(start..)?;
        return Some((tokens, located_curve_block(tokens, scope.len())?));
    }
    let block = match markers {
        Some(markers) => located_solved_curve_with_markers(scope, markers)?,
        None => {
            let markers = toks::owned_marker_positions(scope)?;
            located_solved_curve_with_markers(scope, &markers)?
        }
    };
    Some((scope, block))
}

pub(super) fn solved_curve_and_next_with_markers<'t>(
    record: &'t [Token],
    start: usize,
    scope: &'t [Token],
    markers: Option<&[usize]>,
) -> Option<(NurbsCurve, Option<&'t Token>)> {
    let (tokens, block) = placed_solved_curve_with_markers(record, start, scope, markers)?;
    Some((block.curve, tokens.get(block.controls.end)))
}

pub(super) fn surface_cache(toks: &[Token]) -> Option<NurbsSurface> {
    surface_cache_block(toks).map(|(surface, _)| surface)
}

fn surface_cache_with_stored_fit(toks: &[Token]) -> Option<NurbsSurface> {
    let (mut surface, fit) = surface_cache_block(toks)?;
    if let Some(value) = fit {
        surface.set_cache_fit_tolerance(
            cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(value).ok(),
        );
    }
    Some(surface)
}

fn surface_cache_block(toks: &[Token]) -> Option<(NurbsSurface, Option<f64>)> {
    let owned = toks::OwnedDefs::collect(toks)?;
    let (_, scope, markers) = toks::cache_scope_with_markers_from_owned(toks, &owned)?;
    let block = located_solved_surface_with_markers(scope, markers)?;
    let tolerance = match scope.get(block.controls.end) {
        Some(Token::Double(value)) => Some(*value * LEN_TO_MM),
        _ => None,
    };
    Some((block.surface, tolerance))
}

pub(super) fn owned_surface_cache(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scope: toks::SubtypeScope<'_>,
) -> Option<Result<NurbsSurface, cadmpeg_core::CodecError>> {
    let tokens = scope.tokens();
    if matches!(scope.interior().first(), Some(Token::Ident(name) | Token::SubIdent(name))
        if crate::nurbs::blend::VARIABLE_BLEND_NAMES.contains(&name.as_str()))
    {
        let _depth = propagate_resource!(ctx.enter_nested("admit ASM variable-blend cache"));
        let cache_marker = propagate_resource!(crate::nurbs::blend::var_blend_spl_sur(
            ctx,
            tokens,
            crate::nurbs::blend::SupportCaches::Skip,
        )
        .transpose()
        .map(|decoded| decoded.and_then(|decoded| decoded.current_cache_marker)));
        return surface_cache_with_fit(tokens, cache_marker?).map(Ok);
    }
    let block = located_solved_surface_in_scope(scope)?;
    with_fit((block.surface, block.controls.end), tokens).map(Ok)
}

fn surface_cache_with_fit(tokens: &[Token], marker: usize) -> Option<NurbsSurface> {
    with_fit(surface_block(tokens, marker)?, tokens)
}

fn with_fit((mut surface, end): (NurbsSurface, usize), tokens: &[Token]) -> Option<NurbsSurface> {
    if let Some(Token::Double(value)) = tokens.get(end) {
        surface.set_cache_fit_tolerance(Some(
            cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(value * LEN_TO_MM).ok()?,
        ));
    }
    Some(surface)
}

pub(super) fn curve_cache(toks: &[Token]) -> Option<NurbsCurve> {
    let owned = toks::OwnedDefs::collect(toks)?;
    if let Some((start, scope)) = early_close_projection_from_owned(toks, &owned) {
        return placed_solved_curve_with_markers(toks, start, scope, None)
            .map(|(_, block)| block.curve);
    }
    let (start, scope, markers) = toks::cache_scope_with_markers_from_owned(toks, &owned)?;
    placed_solved_curve_with_markers(toks, start, scope, Some(markers))
        .map(|(_, block)| block.curve)
}

pub(super) fn owned_curve_cache(scope: toks::SubtypeScope<'_>) -> Option<NurbsCurve> {
    located_solved_curve_in_scope(scope).map(|block| block.curve)
}

enum CacheLookup<T> {
    Found(T),
    Missing,
    Rejected,
}

fn cache_from_subtype_refs<T, E>(
    toks: &[Token],
    table: &toks::SubtypeTable,
    decode_scope: impl Fn(toks::SubtypeScope<'_>) -> Result<CacheLookup<T>, E>,
) -> Option<Result<T, E>> {
    let mut seen = toks::SmallSeen::default();
    let mut pending = Vec::new();
    pending.push(toks::owned_subtype_refs(toks).into_iter());
    while let Some(references) = pending.last_mut() {
        let Some(index) = references.next() else {
            pending.pop();
            continue;
        };
        if !seen.insert(index) {
            continue;
        }
        let target = table.span(index)?;
        match decode_scope(target) {
            Ok(CacheLookup::Found(decoded)) => return Some(Ok(decoded)),
            Ok(CacheLookup::Rejected) => return None,
            Ok(CacheLookup::Missing) => {}
            Err(error) => return Some(Err(error)),
        }
        pending.push(toks::owned_subtype_refs(target.tokens()).into_iter());
    }
    None
}

/// Decode a surface cache, following subtype-table references.
pub fn surface_cache_resolving_refs(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &toks::SubtypeTable,
) -> Option<Result<NurbsSurface, cadmpeg_core::CodecError>> {
    cache_resolving_refs(ctx, toks, table, surface_cache)
}

/// The face-surface cache of a spline surface record whose subtype has no
/// decoded construction, with the fit tolerance stored after the cache. The
/// cache is then the only carrier of the surface, so its fit is kept on it.
pub fn untyped_surface_cache_resolving_refs(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &toks::SubtypeTable,
) -> Option<Result<NurbsSurface, cadmpeg_core::CodecError>> {
    cache_resolving_refs(ctx, toks, table, surface_cache_with_stored_fit)
}

fn cache_resolving_refs(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[Token],
    table: &toks::SubtypeTable,
    cache: fn(&[Token]) -> Option<NurbsSurface>,
) -> Option<Result<NurbsSurface, cadmpeg_core::CodecError>> {
    if let Some((_, _, scope)) =
        toks::find_owned_subtype_def(toks, crate::nurbs::blend::VARIABLE_BLEND_NAMES)
    {
        return owned_surface_cache(ctx, scope?);
    }
    cache(toks).map(Ok).or_else(|| {
        cache_from_subtype_refs(toks, table, |scope| {
            if matches!(scope.interior().first(), Some(Token::Ident(name) | Token::SubIdent(name))
                if crate::nurbs::blend::VARIABLE_BLEND_NAMES.contains(&name.as_str()))
            {
                owned_surface_cache(ctx, scope)
                    .transpose()
                    .map(|cache| cache.map_or(CacheLookup::Rejected, CacheLookup::Found))
            } else {
                Ok(cache(scope.tokens()).map_or(CacheLookup::Missing, CacheLookup::Found))
            }
        })
    })
}

pub(super) fn owned_surface_cache_resolving_refs(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scope: toks::SubtypeScope<'_>,
    table: &toks::SubtypeTable,
) -> Option<Result<NurbsSurface, cadmpeg_core::CodecError>> {
    if let Some(cache) = owned_surface_cache(ctx, scope) {
        return Some(cache);
    }
    let index = match scope.interior() {
        [Token::Ident(name), Token::Long(index)] if name == "ref" => *index,
        [Token::Long(index)] => *index,
        _ => return None,
    };
    let target = table.span(usize::try_from(index).ok()?)?;
    owned_surface_cache(ctx, target)
}

/// Decode a curve cache, following subtype-table references.
pub fn curve_cache_resolving_refs(
    toks: &[Token],
    table: &toks::SubtypeTable,
) -> Option<NurbsCurve> {
    curve_cache(toks)
        .or_else(|| curve_from_subtype_refs(toks, table, |scope| curve_cache(scope.tokens())))
}

fn curve_from_subtype_refs(
    toks: &[Token],
    table: &toks::SubtypeTable,
    decode_scope: impl Fn(toks::SubtypeScope<'_>) -> Option<NurbsCurve>,
) -> Option<NurbsCurve> {
    if located_early_close_projection(toks).is_some() {
        return None;
    }
    let Ok(curve) = cache_from_subtype_refs(toks, table, |scope| {
        Ok::<_, std::convert::Infallible>(match decode_scope(scope) {
            Some(curve) => CacheLookup::Found(curve),
            None if is_early_close_projection(scope.tokens()) => CacheLookup::Rejected,
            None => CacheLookup::Missing,
        })
    })?;
    Some(curve)
}

pub(super) fn owned_curve_cache_resolving_refs(
    scope: toks::SubtypeScope<'_>,
    table: &toks::SubtypeTable,
) -> Option<NurbsCurve> {
    owned_curve_cache(scope)
        .or_else(|| curve_from_subtype_refs(scope.tokens(), table, owned_curve_cache))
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
        let value = |position: usize| payload.value_offset(scope_start + position);
        let [u_knots, v_knots] = &block.knots;
        Some(Self {
            controls: DoubleRun::new(payload, scope_start, &block.controls)?,
            u_knots: payload.knot_layout(scope_start, u_knots)?,
            v_knots: payload.knot_layout(scope_start, v_knots)?,
            periodic_value_offsets: [value(block.closures)?, value(block.closures + 1)?],
            degree_value_offsets: [value(block.degrees)?, value(block.degrees + 1)?],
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
    start: usize,
    count: usize,
}

impl DoubleRun {
    const DOUBLE_LEN: usize = 9;

    fn new(payload: &LexedPayload, scope_start: usize, tokens: &Range<usize>) -> Option<Self> {
        Some(Self {
            start: payload.offset(scope_start + tokens.start)?,
            count: tokens.len(),
        })
    }

    fn end(&self) -> usize {
        self.start + self.count * Self::DOUBLE_LEN
    }

    fn value_offsets(&self) -> impl ExactSizeIterator<Item = usize> + '_ {
        (0..self.count).map(|ordinal| self.start + ordinal * Self::DOUBLE_LEN + 1)
    }
}

/// Locate the solved surface of a spline record, the one that
/// [`surface_cache_resolving_refs`] reads, at the stream's known integer width.
pub fn solved_surface_patch_layout(
    record: &[u8],
    int_width: RefWidth,
) -> Option<SurfacePatchLayout> {
    let payload = LexedPayload::new(record, int_width);
    let owned = toks::OwnedDefs::collect(payload.tokens())?;
    let (start, scope, markers) =
        toks::cache_scope_with_markers_from_owned(payload.tokens(), &owned)?;
    SurfacePatchLayout::new(
        &payload,
        start,
        located_solved_surface_with_markers(scope, markers)?,
    )
}

/// Locate the surface block at `ordinal` among valid surface caches at the
/// stream's known integer width.
pub fn surface_patch_layout_at(
    record: &[u8],
    ordinal: usize,
    int_width: RefWidth,
) -> Option<SurfacePatchLayout> {
    let payload = LexedPayload::new(record, int_width);
    let owned = toks::OwnedDefs::collect(payload.tokens())?;
    let (start, scope, markers) =
        toks::cache_scope_with_markers_from_owned(payload.tokens(), &owned)?;
    let block = markers
        .iter()
        .copied()
        .filter_map(|marker| located_surface_block(scope, marker))
        .nth(ordinal)?;
    SurfacePatchLayout::new(&payload, start, block)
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
    fn new(payload: &LexedPayload, scope_start: usize, block: CurveBlock) -> Option<Self> {
        Some(Self {
            controls: DoubleRun::new(payload, scope_start, &block.controls)?,
            knots: payload.knot_layout(scope_start, &block.knots)?,
            periodic_value_offset: payload.value_offset(scope_start + block.degree + 1)?,
            degree_value_offset: payload.value_offset(scope_start + block.degree)?,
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
    let toks = payload.tokens();
    let owned = toks::OwnedDefs::collect(toks)?;
    let (start, scope, markers) = match early_close_projection_from_owned(toks, &owned) {
        Some((start, scope)) => (start, scope, None),
        None => {
            let (start, scope, markers) = toks::cache_scope_with_markers_from_owned(toks, &owned)?;
            (start, scope, Some(markers))
        }
    };
    let (_, block) = placed_solved_curve_with_markers(toks, start, scope, markers)?;
    CurvePatchLayout::new(&payload, start, block)
}

/// Locate the final 3D curve cache of a record, such as the spine of a
/// rolling-ball blend, at the stream's known integer width.
pub fn final_curve_patch_layout(record: &[u8], int_width: RefWidth) -> Option<CurvePatchLayout> {
    let payload = LexedPayload::new(record, int_width);
    let owned = toks::OwnedDefs::collect(payload.tokens())?;
    let (start, scope, markers) =
        toks::cache_scope_with_markers_from_owned(payload.tokens(), &owned)?;
    let block = markers
        .iter()
        .copied()
        .rev()
        .find_map(|marker| located_curve_block(scope, marker))?;
    CurvePatchLayout::new(&payload, start, block)
}

#[cfg(test)]
mod tests {

    use crate::nurbs::toks::SubtypeTable;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;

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
            Token::Double(0.0),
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
            super::surface_cache_resolving_refs(&ctx, &tokens, &table)
                .is_some_and(|res| res.is_ok()),
            "closed other_def should decode its surface cache on its own"
        );

        tokens.extend([
            Token::SubtypeOpen,
            Token::Ident("var_blend_spl_sur".into()),
            Token::Long(1),
        ]);
        assert!(
            super::surface_cache_resolving_refs(&ctx, &tokens, &table).is_none(),
            "unclosed variable-blend def must refuse rather than falling through to other_def"
        );
    }
}
