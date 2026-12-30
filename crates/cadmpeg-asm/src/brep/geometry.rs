// SPDX-License-Identifier: Apache-2.0
//! Decode analytic surfaces and 3D curves, select edge pcurves, reverse
//! curve orientation, and recognize procedural carriers as analytic geometry.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::entity;
use super::records::TolerantCoedgeExtension;
use crate::analytic::{self, direction};
use crate::ids::{brep_id, IdFormat};
use crate::nurbs::proc_surface::{
    DecodedProceduralSurfaceDefinition, EmbeddedRollingBall, EmbeddedScaledCompoundLoftShape,
};
use crate::nurbs::toks::{payload_subtype_toks, SubtypeScope};
use crate::sab::{Record, Token};
use crate::units::millimetres;
use cadmpeg_ir::geometry::analytic::{CylinderSurface, LineCurve, TorusSurface};
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::pcurve::{PcurveGeneralForm, PcurveInlineForm, PcurveMetadata};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, EdgeId, VertexId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::scalar::{FiniteVector, OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::topology::edge_balance::Boundaries;
use cadmpeg_ir::topology::{EdgeCarrier, Sense};

use crate::fast_hash::{FastMap, FastSet};

use super::AsmBrep;
const EPS_GEOMETRY_PCURVE_RANGES_ON_DOMAIN_E9: f64 = 1.0e-9;
const EPS_GEOMETRY_ANALYTIC_PROCEDURAL_SURFACE_E10: f64 = 1.0e-10;
const EPS_GEOMETRY_ANALYTIC_ROLLING_BALL_SURFACE_E10: f64 = 1.0e-10;
const EPS_GEOMETRY_LINEAR_NURBS_SPINE_E10: f64 = 1.0e-10;
const EPS_GEOMETRY_RATIONAL_FOUR_ARC_CIRCLE_E12: f64 = 1.0e-12;
const EPS_GEOMETRY_RATIONAL_FOUR_ARC_CIRCLE_E10: f64 = 1.0e-10;
const EPS_GEOMETRY_REDUCE_HOMOGENEOUS_BEZIER_TO_QUADRATIC_E10: f64 = 1.0e-10;

pub(in crate::brep) struct Carrier {
    first_position: Option<[f64; 3]>,
    vectors: [[f64; 3]; 2],
    vector_len: u8,
    doubles: [f64; 4],
    double_len: u8,
}

impl Carrier {
    #[inline]
    pub(super) fn first_position(&self) -> Option<[f64; 3]> {
        self.first_position
    }

    #[inline]
    pub(super) fn vectors(&self) -> &[[f64; 3]] {
        &self.vectors[..usize::from(self.vector_len)]
    }

    #[inline]
    pub(super) fn doubles(&self) -> &[f64] {
        &self.doubles[..usize::from(self.double_len)]
    }
}

pub(super) fn collect_carrier(rec: &Record) -> Carrier {
    let mut c = Carrier {
        first_position: None,
        vectors: [[0.0; 3]; 2],
        vector_len: 0,
        doubles: [0.0; 4],
        double_len: 0,
    };
    let is_cone = rec.head() == "cone";
    for (index, t) in rec.tokens.iter().enumerate() {
        // Cone interval endpoints precede sine and cosine. A present bound
        // is TRUE DOUBLE; it is not a cone carrier scalar.
        if is_cone
            && matches!(t, Token::Double(_))
            && index
                .checked_sub(1)
                .is_some_and(|prev| matches!(rec.tokens[prev], Token::True))
        {
            continue;
        }
        match t {
            Token::Position(p) => {
                if c.first_position.is_none() {
                    c.first_position = Some(*p);
                }
            }
            Token::Vector3(v) => {
                let len = usize::from(c.vector_len);
                if len < 2 {
                    c.vectors[len] = *v;
                    if let Some(next) = c.vector_len.checked_add(1) {
                        c.vector_len = next;
                    }
                }
            }
            Token::Double(d) => {
                let len = usize::from(c.double_len);
                if len < 4 {
                    c.doubles[len] = *d;
                    if let Some(next) = c.double_len.checked_add(1) {
                        c.double_len = next;
                    }
                }
            }
            _ => {}
        }
    }
    c
}

pub(super) fn norm3(v: [f64; 3]) -> f64 {
    Vector3::from(v).norm()
}

/// The parameter scale of a `straight` record: how far a unit of edge
/// parameter runs along the line, in the stored length unit (`asm.md` §6.3).
pub fn straight_parameter_scale(rec: &Record) -> f64 {
    let Some(at) = rec
        .tokens
        .iter()
        .position(|token| matches!(token, Token::Vector3(_)))
    else {
        return 1.0;
    };
    let Token::Vector3(direction) = &rec.tokens[at] else {
        return 1.0;
    };
    let explicit = match at.checked_add(1).and_then(|idx| rec.tokens.get(idx)) {
        Some(Token::Double(scale)) => *scale,
        _ => 1.0,
    };
    norm3(*direction) * explicit
}

/// Decode an analytic surface carrier.
///
/// The second value states that the native normal opposes the normal `Su × Sv`
/// of the decoded carrier, so the face sense folds that reversal in. `Su × Sv`
/// of a torus points away from the tube center for either minor-radius sign,
/// except on the inner sheet of a self-intersecting torus, where it points
/// toward that center. A negative major radius smaller than the minor radius
/// selects the inner sheet. A negative minor radius points the native normal
/// toward the tube center.
/// `Su × Sv` of a negative-radius sphere already points toward its center.
pub fn decode_surface(rec: &Record) -> Option<(SolvedSurfaceGeometry, bool)> {
    let start = rec
        .tokens
        .iter()
        .position(|token| matches!(token, Token::Position(_)))?;
    let mut cur = crate::nurbs::toks::Cur::at(&rec.tokens, start);
    let (surface, inward, _) =
        crate::nurbs::proc_curve::parse_analytic_surface(rec.head(), &mut cur, false)?;
    Some((surface, inward))
}

fn ref_after_optional_long(record: &Record, slot: usize) -> Option<i64> {
    let shift = usize::from(matches!(record.chunk(slot), Some(Token::Long(_))));
    record.ref_at(slot.checked_add(shift)?)
}

pub(super) fn vertex_point_ref(record: &Record) -> Option<i64> {
    ref_after_optional_long(record, 4)
}

pub(crate) fn coedge_pcurve_ref(record: &Record) -> Option<i64> {
    ref_after_optional_long(record, 9)
}

pub(super) fn is_edge_record(record: &Record) -> bool {
    matches!(record.head(), "edge" | "tedge")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ExtensionTail {
    /// A final LONG follows the extension fields (save format 225 and later).
    LongField,
    RecordEnd,
}

pub(super) fn tolerant_coedge_extension(
    record: &Record,
    base: usize,
    tail: ExtensionTail,
) -> Option<TolerantCoedgeExtension> {
    let target = match record.chunk(base)? {
        Token::Ref(target) => (*target >= 0).then_some(*target),
        _ => return None,
    };
    let b1 = base.checked_add(1)?;
    let b2 = base.checked_add(2)?;
    let b3 = base.checked_add(3)?;
    match record.chunk(b1)? {
        Token::Long(0) => match (tail, record.chunk(b2)) {
            (ExtensionTail::LongField, Some(Token::Long(value)))
                if *value >= 0 && record.chunk(b3).is_none() =>
            {
                Some(TolerantCoedgeExtension::Empty {
                    target,
                    trailing_field: (*value != 0).then_some(*value),
                })
            }
            (ExtensionTail::RecordEnd, None) => Some(TolerantCoedgeExtension::Empty {
                target,
                trailing_field: None,
            }),
            _ => None,
        },
        Token::Long(1) => {
            let curve_reversed = match record.chunk(b2)? {
                Token::True => true,
                Token::False => false,
                _ => return None,
            };
            if !matches!(record.chunk(b3), Some(Token::SubtypeOpen)) {
                return None;
            }
            let open = record
                .tokens
                .iter()
                .enumerate()
                .filter(|(_, token)| !token.is_payload_ident())
                .nth(b3)
                .map(|(index, _)| index)?;
            let mut depth = 0_usize;
            let mut close = None;
            for (index, token) in record.tokens.iter().enumerate().skip(open) {
                match token {
                    Token::SubtypeOpen => depth = depth.checked_add(1)?,
                    Token::SubtypeClose => {
                        depth = depth.checked_sub(1)?;
                        if depth == 0 {
                            close = Some(index);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let close = close?;
            let mut suffix = record
                .tokens
                .get(close.checked_add(1)?..)?
                .iter()
                .filter(|token| !token.is_payload_ident());
            let (parameter_range, trailing_field) = match tail {
                ExtensionTail::LongField => match (
                    suffix.next(),
                    suffix.next(),
                    suffix.next(),
                    suffix.next(),
                    suffix.next(),
                    suffix.next(),
                ) {
                    (
                        Some(Token::False),
                        Some(Token::False),
                        Some(Token::Long(value)),
                        None,
                        None,
                        None,
                    ) if *value >= 0 => (None, (*value != 0).then_some(*value)),
                    (
                        Some(Token::True),
                        Some(Token::Double(start)),
                        Some(Token::True),
                        Some(Token::Double(end)),
                        Some(Token::Long(value)),
                        None,
                    ) if *value >= 0 => (
                        Some(cadmpeg_ir::scalar::FiniteVector::new([*start, *end])?),
                        (*value != 0).then_some(*value),
                    ),
                    _ => return None,
                },
                ExtensionTail::RecordEnd => match (
                    suffix.next(),
                    suffix.next(),
                    suffix.next(),
                    suffix.next(),
                    suffix.next(),
                ) {
                    (Some(Token::False), Some(Token::False), None, None, None) => (None, None),
                    (
                        Some(Token::True),
                        Some(Token::Double(start)),
                        Some(Token::True),
                        Some(Token::Double(end)),
                        None,
                    ) => (
                        Some(cadmpeg_ir::scalar::FiniteVector::new([*start, *end])?),
                        None,
                    ),
                    _ => return None,
                },
            };
            let payload_token_count = record
                .tokens
                .get(open.checked_add(1)?..close)?
                .iter()
                .filter(|token| !token.is_payload_ident())
                .count();
            Some(TolerantCoedgeExtension::EmbeddedCurve {
                target,
                curve_reversed,
                payload_token_count: u32::try_from(payload_token_count).ok()?,
                parameter_range,
                trailing_field,
            })
        }
        _ => None,
    }
}

pub(super) fn is_stream_delimiter(name: &str) -> bool {
    crate::sab::Boundary::of(&[name]).is_some()
}

#[cfg(test)]
pub(super) fn coedge_pcurve_interval(
    pcurve: &cadmpeg_ir::geometry::pcurve::PcurveNurbs,
    edge: Option<&Record>,
    sense: Sense,
    wrapper_reversed: bool,
) -> (Option<[f64; 2]>, bool) {
    coedge_pcurve_interval_with_period(pcurve, edge, sense, wrapper_reversed, None)
}

pub(super) fn coedge_pcurve_interval_with_period(
    pcurve: &cadmpeg_ir::geometry::pcurve::PcurveNurbs,
    edge: Option<&Record>,
    sense: Sense,
    wrapper_reversed: bool,
    edge_period: Option<f64>,
) -> (Option<[f64; 2]>, bool) {
    let Some(degree) = usize::try_from(pcurve.degree()).ok() else {
        return (None, false);
    };
    let Some(&first) = pcurve.knots().get(degree) else {
        return (None, false);
    };
    let Some(&last) = pcurve.knots().get(pcurve.pole_rows().count()) else {
        return (None, false);
    };
    if first >= last {
        return (None, false);
    }
    let on_domain = |ends: [f64; 2]| {
        let held = |value| {
            cadmpeg_ir::scalar::parameter_in_domain(
                value,
                [first, last],
                EPS_GEOMETRY_PCURVE_RANGES_ON_DOMAIN_E9,
            )
        };
        let ends = ends
            .into_iter()
            .all(held)
            .then(|| ends.map(|value| value.clamp(first, last)))?;
        (ends[0] != ends[1]).then_some(ends)
    };
    let shifted_on_domain = |ends: [f64; 2], period: f64| {
        if !(period.is_finite() && period > 0.0) {
            return None;
        }
        let lo = ends[0].min(ends[1]);
        let tol = EPS_GEOMETRY_PCURVE_RANGES_ON_DOMAIN_E9 * (last - first).max(1.0);
        let shift = ((first - lo - tol) / period).ceil() * period;
        if !shift.is_finite() || shift == 0.0 {
            return None;
        }
        on_domain([ends[0] + shift, ends[1] + shift])
    };
    let of_edge = edge.and_then(|edge| match (edge.chunk(4), edge.chunk(6)) {
        (Some(Token::Double(start)), Some(Token::Double(end))) => Some(sense.along([start, end])),
        _ => None,
    });
    let sign = if (sense == Sense::Reversed) == wrapper_reversed {
        1.0
    } else {
        -1.0
    };
    let whole = if wrapper_reversed {
        [last, first]
    } else {
        [first, last]
    };
    if let Some(ends) = of_edge {
        if let Some(fitted) = [sign, -sign]
            .into_iter()
            .find_map(|sign| on_domain(ends.map(|value| sign * value)))
        {
            return (Some(fitted), false);
        }
        if let Some(period) = edge_period {
            if let Some(fitted) = [sign, -sign]
                .into_iter()
                .find_map(|sign| shifted_on_domain(ends.map(|value| sign * value), period))
            {
                return (Some(fitted), false);
            }
        }
        return (Some(whole), true);
    }
    (Some(whole), false)
}

pub(super) fn tolerant_coedge_parameter_start(record: &Record) -> usize {
    match record.chunk(9) {
        Some(Token::Long(_)) => 11,
        _ => 10,
    }
}

pub(super) fn tolerant_coedge_interval(record: &Record) -> Option<[f64; 2]> {
    let start = tolerant_coedge_parameter_start(record);
    match (record.chunk(start), record.chunk(start.checked_add(1)?)) {
        (Some(Token::Double(first)), Some(Token::Double(last)))
            if first.is_finite() && last.is_finite() =>
        {
            Some([*first, *last])
        }
        _ => None,
    }
}

/// What moves a parameter of an edge with `sense` from the stored chart of an
/// ellipse record to the chart of its curve. A record whose second semiaxis is
/// the larger one states its parameters from the other axis than the curve.
pub(super) fn stored_ellipse_shift(record: &Record, sense: Sense) -> f64 {
    let ratio = collect_carrier(record).doubles().first().copied();
    if !ratio.is_some_and(|ratio| ratio.abs() - 1.0 > f64::EPSILON) {
        return 0.0;
    }
    match sense {
        Sense::Forward => -std::f64::consts::FRAC_PI_2,
        Sense::Reversed => std::f64::consts::FRAC_PI_2,
    }
}

/// Decode an analytic curve carrier.
pub fn decode_curve(rec: &Record) -> Option<CurveGeometry> {
    decode_curve_carrier(rec, &collect_carrier(rec))
}

fn decode_curve_carrier(rec: &Record, carrier: &Carrier) -> Option<CurveGeometry> {
    let base = carrier.first_position()?;
    let vectors = carrier.vectors();
    let doubles = carrier.doubles();
    match rec.head() {
        "straight" => Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::new(
                FinitePoint3::new(millimetres(base))?,
                direction(*vectors.first()?)?,
            ),
        ))),
        "ellipse" => {
            let [axis, major] = [*vectors.first()?, *vectors.get(1)?];
            analytic::ellipse(base, axis, major, *doubles.first()?).map(CurveGeometry::Solved)
        }
        "degenerate_curve" => Some(CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
            cadmpeg_ir::geometry::analytic::DegenerateCurve::try_new(millimetres(base)).ok()?,
        ))),
        _ => None,
    }
}

pub(crate) fn edge_curve_sense(record: &Record) -> Option<(i64, Sense)> {
    if !is_edge_record(record) {
        return None;
    }
    Some((record.ref_at(8)?, sense_at(record, 9)))
}

pub(crate) fn curve_senses(records: &[Record]) -> crate::fast_hash::FastMap<i64, u8> {
    let mut senses = crate::fast_hash::FastMap::default();
    for (index, sense) in records.iter().filter_map(edge_curve_sense) {
        let bit = match sense {
            Sense::Forward => 1,
            Sense::Reversed => 2,
        };
        *senses.entry(index).or_insert(0u8) |= bit;
    }
    senses
}
pub(crate) fn carrier_cache_reversed(
    senses: &crate::fast_hash::FastMap<i64, u8>,
    curve: &Record,
) -> bool {
    record_reversed(curve)
        != (i64::try_from(curve.index).ok().and_then(|i| senses.get(&i)) == Some(&2))
}

pub(super) fn sense_at(rec: &Record, i: usize) -> Sense {
    match rec.chunk(i) {
        Some(Token::True) => Sense::Reversed,
        _ => Sense::Forward,
    }
}

/// The record-level sense bit of an `intcurve` or `spline` carrier: the boolean
/// token immediately before the record's subtype scope ([spec §6.6](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/asm.md#66-intcurve-and-spline-subtypes)). `true`
/// marks geometry as the reverse of its cached definition. A reversed intcurve
/// negates the cache parameterization (`C(t) = cache(-t)`), and a reversed
/// spline surface flips the cache normal.
pub fn record_reversed(rec: &Record) -> bool {
    let mut previous: Option<&Token> = None;
    rec.chunks()
        .find_map(|token| {
            let result = matches!(token, Token::SubtypeOpen)
                .then(|| match previous {
                    Some(Token::True) => Some(true),
                    Some(Token::False) => Some(false),
                    _ => None,
                })
                .flatten();
            previous = Some(token);
            result
        })
        .or_else(|| (rec.head() == "intcurve").then(|| matches!(rec.chunk(3), Some(Token::True))))
        .unwrap_or(false)
}

pub(super) fn reverse_curve_geometry(geometry: &mut CurveGeometry) {
    if let CurveGeometry::Solved(curve) = geometry {
        let _unreversed = curve.reverse_parameterization();
    }
}

pub(super) fn reverse_procedural_curve_definition(
    definition: &mut cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition,
) -> Result<(), &'static str> {
    if let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Helix(helix) =
        definition
    {
        helix.try_reverse_parameterization()?;
    }
    let _unreversed = definition.reverse_support_contexts();
    Ok(())
}

pub(super) fn double_at(rec: &Record, i: usize) -> Option<f64> {
    match rec.chunk(i) {
        Some(Token::Double(d)) => Some(*d),
        _ => None,
    }
}

pub(super) fn pcurve_uv_offset(rec: &Record) -> Option<[f64; 2]> {
    let mut values = rec.chunks().rev();
    match (values.next(), values.next()) {
        (Some(Token::Double(dv)), Some(Token::Double(du))) => Some([*du, *dv]),
        _ => None,
    }
}

/// The sense bit of a pcurve record that stores its curve inline.
pub(super) fn wrapper_reversed(rec: &Record) -> Option<bool> {
    match (rec.chunk(3), rec.chunk(4)) {
        (Some(Token::Long(0)), Some(Token::True)) => Some(true),
        (Some(Token::Long(0)), Some(Token::False)) => Some(false),
        _ => None,
    }
}

/// The scope of the curve that a pcurve record stores inline.
pub(super) fn inline_pcurve_scope(rec: &Record) -> Option<SubtypeScope<'_>> {
    wrapper_reversed(rec)?;
    payload_subtype_toks(rec, 5, "exp_par_cur").or_else(|| payload_subtype_toks(rec, 5, "exppc"))
}

/// The intcurve that a pcurve record takes a side of, and the selector of the
/// side. A negative selector runs against the intcurve.
pub(super) fn intcurve_side(rec: &Record) -> Option<(i64, i64)> {
    match (rec.chunk(3), rec.chunk(4)) {
        (Some(&Token::Long(selector @ (1 | 2 | -1 | -2))), Some(&Token::Ref(reference))) => {
            Some((reference, selector))
        }
        _ => None,
    }
}

pub(super) fn pcurve_metadata(
    rec: &Record,
) -> Result<(PcurveMetadata, bool), cadmpeg_core::CodecError> {
    let uv_offset = pcurve_uv_offset(rec)
        .map(|offset| FiniteVector::new(offset).ok_or(PcurveMetadata::NON_FINITE_UV_OFFSET))
        .transpose()
        .map_err(cadmpeg_core::CodecError::malformed)?;
    let fit_tolerance = inline_pcurve_scope(rec)
        .and_then(crate::nurbs::pcurve::pcurve_fit_tolerance)
        .map(|value| {
            FitTolerance::try_new(value).map_err(|_| PcurveMetadata::INVALID_FIT_TOLERANCE)
        })
        .transpose()
        .map_err(cadmpeg_core::CodecError::malformed)?;
    let wrapper_reversed = wrapper_reversed(rec);
    let tail_flags = pcurve_inline_tail_flags(rec);
    Ok(
        match (wrapper_reversed, tail_flags, uv_offset, fit_tolerance) {
            (Some(wrapper_reversed), Some(tail_flags), Some(uv_offset), Some(fit_tolerance)) => (
                PcurveMetadata::AsmInline {
                    form: PcurveInlineForm::new(
                        wrapper_reversed,
                        tail_flags,
                        uv_offset,
                        fit_tolerance,
                    ),
                },
                false,
            ),
            _ => {
                let mut form = PcurveGeneralForm::new(wrapper_reversed, None, fit_tolerance);
                form.uv_offset = uv_offset;
                (PcurveMetadata::General { form }, tail_flags.is_some())
            }
        },
    )
}

fn pcurve_inline_tail_flags(rec: &Record) -> Option<[bool; 4]> {
    if !matches!(rec.chunk(3), Some(Token::Long(0))) {
        return None;
    }
    let start = rec.chunks().count().checked_sub(6)?;
    let mut flags = [false; 4];
    for (slot, token) in flags.iter_mut().zip(rec.chunks().skip(start)) {
        *slot = match token {
            Token::True => true,
            Token::False => false,
            _ => return None,
        };
    }
    Some(flags)
}

pub(super) fn procedural_surface_definition_is_exact_carrier(
    definition: &DecodedProceduralSurfaceDefinition,
) -> bool {
    match definition {
        DecodedProceduralSurfaceDefinition::Extrusion { .. }
        | DecodedProceduralSurfaceDefinition::Sum { .. }
        | DecodedProceduralSurfaceDefinition::Revolution { .. }
        | DecodedProceduralSurfaceDefinition::Helix(_)
        | DecodedProceduralSurfaceDefinition::Ruled { .. }
        | DecodedProceduralSurfaceDefinition::VertexBlend(_)
        | DecodedProceduralSurfaceDefinition::SubSurface { .. } => true,
        DecodedProceduralSurfaceDefinition::Sweep(construction) => matches!(
            &construction.layout,
            crate::nurbs::proc_surface::EmbeddedSweepSurfaceLayout::Revision { form, .. }
                if matches!(form.cache, cadmpeg_ir::geometry::revision_forms::RevisionCacheForm::Parameterization(_))
        ),
        DecodedProceduralSurfaceDefinition::Law(construction) => !matches!(
            construction.tail,
            cadmpeg_ir::geometry::laws::LawSurfaceTail::Full { .. }
        ),
        DecodedProceduralSurfaceDefinition::ScaledCompoundLoft(construction) => matches!(
            construction.shape,
            EmbeddedScaledCompoundLoftShape::None { .. }
        ),
        DecodedProceduralSurfaceDefinition::Blend {
            native: Some(construction),
            ..
        } => matches!(
            construction.cache,
            cadmpeg_ir::geometry::revision_forms::RevisionCacheForm::Parameterization(_)
        ),
        DecodedProceduralSurfaceDefinition::VariableBlend(construction) => {
            matches!(
                construction.cache,
                cadmpeg_ir::geometry::revision_forms::VariableBlendCache::Parameterization { .. }
                    | cadmpeg_ir::geometry::revision_forms::VariableBlendCache::Stale {}
            )
        }
        _ => false,
    }
}

pub(super) fn analytic_procedural_surface(
    definition: &DecodedProceduralSurfaceDefinition,
) -> Option<SurfaceGeometry> {
    match definition {
        DecodedProceduralSurfaceDefinition::Extrusion {
            directrix,
            direction,
            ..
        } => {
            let (center, normal, ref_direction, radius) = rational_four_arc_circle(directrix)?;
            let axis = UnitVector3::normalized(*direction)?;
            if 1.0 - axis.as_raw().dot(normal).abs() > EPS_GEOMETRY_ANALYTIC_PROCEDURAL_SURFACE_E10
            {
                return None;
            }
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::new(
                    FinitePoint3::new(center)?,
                    OrthonormalFrame3::from_units(axis, UnitVector3::new(ref_direction)?)?,
                    PositiveLength::new(radius)?,
                ),
            )))
        }
        DecodedProceduralSurfaceDefinition::Blend {
            supports,
            spine: Some(spine),
            radius_offsets: [signed_radius, end_offset],
            cross_section: cadmpeg_ir::geometry::blends::BlendCrossSection::Circular,
            native,
        } if signed_radius == end_offset => {
            analytic_rolling_ball_surface(supports, native.as_deref(), spine, *signed_radius)
        }
        _ => None,
    }
}

fn analytic_rolling_ball_surface(
    supports: &[Option<SurfaceGeometry>; 2],
    native: Option<&EmbeddedRollingBall>,
    spine: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    signed_radius: f64,
) -> Option<SurfaceGeometry> {
    let radius = signed_radius.abs();
    if !radius.is_finite() || radius <= f64::EPSILON {
        return None;
    }
    let support = |index: usize| {
        supports[index].as_ref().or_else(|| {
            native.and_then(|native| {
                native.sides[index]
                    .surface
                    .as_ref()
                    .map(|support| &support.surface)
            })
        })
    };
    let first = support(0)?;
    let second = support(1)?;

    if let (
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface_2)),
    ) = (first, second)
    {
        let first_origin = plane_surface.origin();
        let first_normal = *plane_surface.frame().axis().as_raw();
        let second_origin = plane_surface_2.origin();
        let second_normal = *plane_surface_2.frame().axis().as_raw();
        let (origin, axis) = linear_nurbs_spine(spine)?;
        let tolerance = EPS_GEOMETRY_ANALYTIC_ROLLING_BALL_SURFACE_E10 * radius;
        let support_intersection = first_normal.cross(second_normal);
        let support_intersection_norm = support_intersection.norm();
        if support_intersection_norm <= EPS_GEOMETRY_ANALYTIC_ROLLING_BALL_SURFACE_E10
            || 1.0
                - axis
                    .as_raw()
                    .dot(support_intersection.scale(1.0 / support_intersection_norm))
                    .abs()
                > EPS_GEOMETRY_ANALYTIC_ROLLING_BALL_SURFACE_E10
        {
            return None;
        }
        for (plane_origin, plane_normal) in [
            (*first_origin, first_normal),
            (*second_origin, second_normal),
        ] {
            if axis.as_raw().dot(plane_normal).abs()
                > EPS_GEOMETRY_ANALYTIC_ROLLING_BALL_SURFACE_E10
                || (point_vector(plane_origin, origin).dot(plane_normal).abs() - radius).abs()
                    > tolerance
            {
                return None;
            }
        }
        return Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::new(
                FinitePoint3::new(origin)?,
                OrthonormalFrame3::from_units(
                    axis,
                    UnitVector3::new(cadmpeg_ir::scalar::reference::derive_reference_direction(
                        *axis.as_raw(),
                    ))?,
                )?,
                PositiveLength::new(radius)?,
            ),
        )));
    }

    let (plane_origin, plane_normal, cylinder_origin, cylinder_axis, cylinder_radius) =
        match (first, second) {
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)),
            ) => {
                let plane_origin = plane_surface.origin().get();
                let plane_normal = *plane_surface.frame().axis().as_raw();
                let cylinder_origin = cylinder_surface.origin().get();
                let cylinder_axis = *cylinder_surface.frame().axis().as_raw();
                let cylinder_radius = cylinder_surface.radius().get();
                (
                    plane_origin,
                    plane_normal,
                    cylinder_origin,
                    cylinder_axis,
                    cylinder_radius,
                )
            }
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface_2)),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface_2)),
            ) => {
                let cylinder_origin = cylinder_surface_2.origin().get();
                let cylinder_axis = *cylinder_surface_2.frame().axis().as_raw();
                let cylinder_radius = cylinder_surface_2.radius().get();
                let plane_origin = plane_surface_2.origin().get();
                let plane_normal = *plane_surface_2.frame().axis().as_raw();
                (
                    plane_origin,
                    plane_normal,
                    cylinder_origin,
                    cylinder_axis,
                    cylinder_radius,
                )
            }
            _ => {
                return None;
            }
        };
    let (center, axis, ref_direction, major_radius) = rational_four_arc_circle(spine)?;
    let scale = major_radius.max(radius).max(cylinder_radius);
    let tolerance = EPS_GEOMETRY_ANALYTIC_ROLLING_BALL_SURFACE_E10 * scale;
    let center_offset = point_vector(cylinder_origin, center);
    let axial_offset = center_offset.dot(cylinder_axis);
    let axial = cylinder_axis.scale(axial_offset);
    let radial_offset = Vector3::new(
        center_offset.x - axial.x,
        center_offset.y - axial.y,
        center_offset.z - axial.z,
    );
    if 1.0 - axis.dot(plane_normal).abs() > EPS_GEOMETRY_ANALYTIC_ROLLING_BALL_SURFACE_E10
        || 1.0 - axis.dot(cylinder_axis).abs() > EPS_GEOMETRY_ANALYTIC_ROLLING_BALL_SURFACE_E10
        || (point_vector(plane_origin, center).dot(plane_normal).abs() - radius).abs() > tolerance
        || radial_offset.norm() > tolerance
        || ((major_radius - cylinder_radius).abs() - radius).abs() > tolerance
    {
        return None;
    }
    Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(center, axis, ref_direction, major_radius, signed_radius).ok()?,
    )))
}

fn linear_nurbs_spine(
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
) -> Option<(Point3, UnitVector3)> {
    if curve.degree() == 0 || curve.periodic() {
        return None;
    }
    if let Some(weights) = curve.weights() {
        let first_sign = weights.first()?.get().signum();
        if weights
            .iter()
            .any(|weight| weight.get().signum() != first_sign)
        {
            return None;
        }
    }
    let origin = curve.control_points()[0];
    let (_, farthest) = curve
        .control_points()
        .iter()
        .copied()
        .map(|point| (point_vector(origin.get(), point.get()).norm(), point))
        .max_by(|left, right| left.0.total_cmp(&right.0))?;
    let extent = point_vector(origin.get(), farthest.get()).norm();
    if !extent.is_finite() || extent <= f64::EPSILON {
        return None;
    }
    let axis = UnitVector3::normalized(point_vector(origin.get(), farthest.get()))?;
    if curve.control_points().iter().any(|point| {
        let relative = point_vector(origin.get(), point.get());
        let relative = Vector3::new(
            relative.x / extent,
            relative.y / extent,
            relative.z / extent,
        );
        axis.as_raw().cross(relative).norm() > EPS_GEOMETRY_LINEAR_NURBS_SPINE_E10
    }) {
        return None;
    }
    Some((origin.get(), axis))
}

pub(super) fn rational_four_arc_circle(
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
) -> Option<(Point3, Vector3, Vector3, f64)> {
    let cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { points } = curve.pole_rows() else {
        return None;
    };
    let degree = usize::try_from(curve.degree()).ok()?;
    let d1 = degree.checked_add(1)?;
    let d2 = degree.checked_mul(2)?;
    let d3 = degree.checked_mul(3)?;
    let d4 = degree.checked_mul(4)?;
    let d2_1 = d2.checked_add(1)?;
    let d3_1 = d3.checked_add(1)?;
    let d4_1 = d4.checked_add(1)?;
    if degree < 2 || curve.periodic() || points.len() != d4_1 {
        return None;
    }
    let last_knot = curve.knots().len().checked_sub(1)?;
    let knot_tolerance = EPS_GEOMETRY_RATIONAL_FOUR_ARC_CIRCLE_E12
        * (curve.knots()[last_knot] * 0.5 - curve.knots()[0] * 0.5).abs()
        * 2.0;
    let spans = [
        curve.knots()[0],
        curve.knots()[d1],
        curve.knots()[d2_1],
        curve.knots()[d3_1],
        curve.knots()[d4_1],
    ];
    if spans
        .windows(2)
        .any(|pair| pair[1] - pair[0] <= knot_tolerance)
    {
        return None;
    }
    for (span, &span_value) in spans.iter().enumerate() {
        let range = if span == 0 {
            0..d1
        } else if span == 4 {
            d4_1..curve.knots().len()
        } else {
            let start = span.checked_mul(degree)?.checked_add(1)?;
            let end = span.checked_add(1)?.checked_mul(degree)?.checked_add(1)?;
            start..end
        };
        if curve.knots()[range]
            .iter()
            .any(|value| (*value - span_value).abs() > knot_tolerance)
        {
            return None;
        }
    }
    let weight_scale = points
        .iter()
        .map(|pole| pole.weight.get().abs())
        .fold(0.0, f64::max);
    let mut homogeneous = Vec::new();
    for pole in points {
        let point = pole.point;
        let weight = pole.weight.get() / weight_scale;
        let homogeneous_pole = [point.x * weight, point.y * weight, point.z * weight, weight];
        if !(weight.is_finite()
            && weight != 0.0
            && homogeneous_pole.iter().all(|value| value.is_finite()))
        {
            return None;
        }
        homogeneous.push(homogeneous_pole);
    }
    let mut quadratics = [None; 4];
    for (span, quadratic) in quadratics.iter_mut().enumerate() {
        let start = span.checked_mul(degree)?;
        let end = start.checked_add(degree)?;
        *quadratic = Some(reduce_homogeneous_bezier_to_quadratic(
            &homogeneous[start..=end],
        )?);
    }
    let quadratics = [
        quadratics[0]?,
        quadratics[1]?,
        quadratics[2]?,
        quadratics[3]?,
    ];
    let base_weight = quadratics[0][0][3];
    let weight_scale = base_weight.abs();
    let weight_tolerance = EPS_GEOMETRY_RATIONAL_FOUR_ARC_CIRCLE_E10 * weight_scale;
    if !base_weight.is_finite()
        || base_weight == 0.0
        || quadratics.iter().any(|span| {
            (span[0][3] - base_weight).abs() > weight_tolerance
                || (span[2][3] - base_weight).abs() > weight_tolerance
                || (span[1][3] - base_weight * std::f64::consts::FRAC_1_SQRT_2).abs()
                    > weight_tolerance
        })
    {
        return None;
    }
    let quadratic_points = quadratics.map(|span| {
        span.map(|point| {
            Point3::new(
                point[0] / point[3],
                point[1] / point[3],
                point[2] / point[3],
            )
        })
    });
    let point_distance = |left: Point3, right: Point3| point_vector(left, right).norm();
    let scale = quadratic_points
        .iter()
        .flat_map(|span| span.windows(2))
        .map(|pair| point_distance(pair[0], pair[1]))
        .fold(0.0_f64, f64::max);
    let tolerance = EPS_GEOMETRY_RATIONAL_FOUR_ARC_CIRCLE_E10 * scale;
    if point_distance(quadratic_points[0][0], quadratic_points[3][2]) > tolerance
        || quadratic_points
            .windows(2)
            .any(|pair| point_distance(pair[0][2], pair[1][0]) > tolerance)
    {
        return None;
    }
    let first_center = point_sum_difference(
        quadratic_points[0][0],
        quadratic_points[0][2],
        quadratic_points[0][1],
    );
    for span in &quadratic_points {
        let [start, control, end] = *span;
        let center = point_sum_difference(start, end, control);
        if point_distance(center, first_center) > tolerance {
            return None;
        }
    }
    let first_radial = point_vector(first_center, quadratic_points[0][0]);
    let radius = first_radial.norm();
    if !radius.is_finite() || radius <= tolerance {
        return None;
    }
    let mut normal = None;
    for span in &quadratic_points {
        let radial = point_vector(first_center, span[0]);
        let next = point_vector(first_center, span[2]);
        let radial_unit = FiniteVector3::new(radial)?.unit_nonzero()?;
        let next_unit = FiniteVector3::new(next)?.unit_nonzero()?;
        if (radial.norm() - radius).abs() > tolerance
            || radial_unit.dot(next_unit).abs() > EPS_GEOMETRY_RATIONAL_FOUR_ARC_CIRCLE_E10
        {
            return None;
        }
        let span_normal = FiniteVector3::new(radial_unit.cross(next_unit))?.unit_nonzero()?;
        if normal.is_some_and(|normal: Vector3| {
            normal.dot(span_normal) < 1.0 - EPS_GEOMETRY_RATIONAL_FOUR_ARC_CIRCLE_E10
        }) {
            return None;
        }
        normal.get_or_insert(span_normal);
    }
    Some((
        first_center,
        normal?,
        FiniteVector3::new(first_radial)?.unit_nonzero()?,
        radius,
    ))
}

fn reduce_homogeneous_bezier_to_quadratic(input: &[[f64; 4]]) -> Option<[[f64; 4]; 3]> {
    let mut control = Vec::new();
    control.extend_from_slice(input);
    while control.len() > 3 {
        let degree = control.len().checked_sub(1)?;
        let last_reduced = degree.checked_sub(1)?;
        let mut reduced = Vec::new();
        reduced.push(control[0]);
        for (index, point) in control.iter().enumerate().take(degree).skip(1) {
            let prev = index.checked_sub(1)?;
            let alpha = cadmpeg_core::convert::f64_from_index(index)?
                / cadmpeg_core::convert::f64_from_index(degree)?;
            let denominator = 1.0 - alpha;
            reduced.push(std::array::from_fn(|coordinate| {
                (point[coordinate] - alpha * reduced[prev][coordinate]) / denominator
            }));
        }
        if reduced.iter().flatten().any(|value| !value.is_finite()) {
            return None;
        }
        if (0..4).any(|coordinate| {
            let scale = control
                .iter()
                .map(|point| point[coordinate].abs())
                .fold(0.0, f64::max);
            (reduced[last_reduced][coordinate] - control[degree][coordinate]).abs()
                > EPS_GEOMETRY_REDUCE_HOMOGENEOUS_BEZIER_TO_QUADRATIC_E10 * scale
        }) {
            return None;
        }
        control = reduced;
    }
    control.try_into().ok()
}

pub(super) fn point_vector(origin: Point3, point: Point3) -> Vector3 {
    Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z)
}

fn point_sum_difference(first: Point3, second: Point3, subtract: Point3) -> Point3 {
    Point3::new(
        first.x + second.x - subtract.x,
        first.y + second.y - subtract.y,
        first.z + second.z - subtract.z,
    )
}

pub(super) fn clamp_edge_ranges_to_carrier_domains(
    out: &mut AsmBrep,
) -> Result<(), cadmpeg_core::CodecError> {
    let domains = out
        .curves
        .iter()
        .filter_map(|curve| Some((curve.id.as_str(), entity::nurbs_domain(curve)?)))
        .collect::<FastMap<_, _>>();
    if domains.is_empty() {
        return Ok(());
    }
    for edge in &mut out.edges {
        let Some(&domain) = edge.curve().and_then(|curve| domains.get(curve.as_str())) else {
            continue;
        };
        if let Some(carrier) = entity::clamped_edge_carrier(edge, domain)? {
            edge.carrier = carrier;
        }
    }
    Ok(())
}

pub(super) fn collapsed_edges_dense(
    records: &[impl AsRef<Record>],
    view: &super::dense::RecordTableView,
    reach: &super::dense::ReachableBits,
    id_cache: &mut super::dense::IdCache,
) -> FastSet<EdgeId> {
    let mut collapsed = FastSet::default();
    for &pos in &view.edges {
        let canon = view.canon_pos(pos);
        if !reach.has(canon, super::dense::R_EDGE) {
            continue;
        }
        let kind_of = |curve| view.pos_of(curve).map(|c_pos| view.kinds[c_pos]);
        if entity::is_collapsed(records[pos].as_ref(), kind_of) {
            collapsed.insert(EdgeId::from(id_cache.for_pos(canon, view.indices[pos])));
        }
    }
    collapsed
}

/// Give each native point edge a degenerate carrier at its vertex.
pub(super) fn attach_point_edge_carriers_dense(
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    view: &super::dense::RecordTableView,
    id_cache: &mut super::dense::IdCache,
    format: IdFormat,
) {
    let mut point_edges: FastMap<EdgeId, i64> = FastMap::default();
    for &pos in &view.edges {
        if entity::is_point_edge(view.kinds[pos], records[pos].as_ref()) {
            let index = view.indices[pos];
            let edge_id = EdgeId::from(id_cache.for_pos(view.canon_pos(pos), index));
            point_edges.insert(edge_id, index);
        }
    }
    if point_edges.is_empty() {
        return;
    }
    let positions = out
        .points
        .iter()
        .map(|point| (&point.id, point.position()))
        .collect::<FastMap<_, _>>();
    let vertex_positions = out
        .vertices
        .iter()
        .filter_map(|vertex| Some((&vertex.id, *positions.get(&vertex.point)?)))
        .collect::<FastMap<_, _>>();
    let mut curves = Vec::new();
    for edge in &mut out.edges {
        let Some(&index) = point_edges.get(&edge.id) else {
            continue;
        };
        let id = || brep_id!(format, CurveId, "point-edge-curve", index);
        let position_of = |vertex: &VertexId| vertex_positions.get(vertex).copied();
        if let Some(curve) = entity::point_edge_curve(edge, id, position_of) {
            edge.carrier = EdgeCarrier::Curve(curve.id.clone());
            curves.push(curve);
        }
    }
    out.curves.extend(curves);
}

pub(super) fn classify_body_kinds(out: &mut AsmBrep, collapsed: &FastSet<EdgeId>) {
    let double_sided = out
        .face_sidedness
        .iter()
        .filter(|sidedness| sidedness.containment.is_some())
        .map(|sidedness| &sidedness.face)
        .collect::<FastSet<_>>();
    let kinds = Boundaries {
        bodies: &out.bodies,
        regions: &out.regions,
        shells: &out.shells,
        faces: &out.faces,
        loops: &out.loops,
        coedges: &out.coedges,
    }
    .kinds(
        |face| double_sided.contains(face),
        |edge| collapsed.contains(edge),
    );
    for (body, kind) in out.bodies.iter_mut().zip(kinds) {
        body.kind = kind;
    }
}

#[cfg(test)]
mod analytic_surface_tests {
    use super::{collect_carrier, decode_surface};
    use crate::sab::Token;
    use crate::test_support::sab::surface_record;

    #[test]
    fn finite_cone_intervals_do_not_shift_the_carrier_scalars() {
        let record = surface_record(
            "cone",
            vec![
                Token::Position([0.0, 0.0, 0.0]),
                Token::Vector3([0.0, 0.0, 1.0]),
                Token::Vector3([7.0, 0.0, 0.0]),
                Token::Double(1.0),
                Token::True,
                Token::Double(2.0),
                Token::True,
                Token::Double(3.0),
                Token::Double(0.0),
                Token::Double(1.0),
                Token::Double(7.0),
                Token::False,
                Token::True,
                Token::Double(4.0),
                Token::True,
                Token::Double(5.0),
                Token::False,
                Token::False,
            ],
        );
        {
            let carrier = collect_carrier(&record);
            assert_eq!(carrier.doubles(), [1.0, 0.0, 1.0, 7.0]);
            let (surface, _) = decode_surface(&record).unwrap();
            assert!(matches!(
                surface,
                cadmpeg_ir::geometry::SolvedSurfaceGeometry::Cylinder(_)
            ));
        };
    }

    #[test]
    fn analytic_surfaces_require_complete_serialized_frames() {
        let origin = Token::Position([0.0, 0.0, 0.0]);
        let axis = Token::Vector3([0.0, 0.0, 1.0]);

        let plane = surface_record("plane", vec![origin.clone(), axis.clone()]);
        let cone_without_major = surface_record(
            "cone",
            vec![
                origin.clone(),
                axis.clone(),
                Token::Double(1.0),
                Token::Double(0.0),
                Token::Double(1.0),
                Token::Double(7.0),
            ],
        );
        let cone_with_zero_major = surface_record(
            "cone",
            vec![
                origin.clone(),
                axis.clone(),
                Token::Vector3([0.0, 0.0, 0.0]),
                Token::Double(1.0),
            ],
        );
        let sphere = surface_record(
            "sphere",
            vec![origin.clone(), Token::Double(2.0), axis.clone()],
        );
        let torus = surface_record(
            "torus",
            vec![origin, axis, Token::Double(3.0), Token::Double(1.0)],
        );

        for record in [
            plane,
            cone_without_major,
            cone_with_zero_major,
            sphere,
            torus,
        ] {
            assert!(decode_surface(&record).is_none());
        }
    }
}

#[cfg(test)]
mod sense_tests {
    use super::record_reversed;
    use crate::sab::{Record, Token};

    #[test]
    fn intcurve_sense_falls_back_only_when_the_scope_has_no_boolean() {
        for (header, before_scope, expected) in [
            (Token::True, Token::Long(7), true),
            (Token::False, Token::Long(7), false),
            (Token::True, Token::False, false),
            (Token::False, Token::True, true),
        ] {
            let record = Record {
                index: 0,
                name: "intcurve".into(),
                tokens: vec![
                    Token::Ref(-1),
                    Token::Long(-1),
                    Token::Ref(-1),
                    header,
                    before_scope,
                    Token::SubtypeOpen,
                    Token::SubtypeClose,
                ]
                .into(),
                offset: 0,
                len: 0,
            };
            assert_eq!(record_reversed(&record), expected);
        }
    }
}

#[cfg(test)]
mod tests {
    mod numerical_ranges;
    use super::Point3;
    const SMALL_CURVED_SPINE_EXTENT: f64 = 1.0e-10;

    #[test]
    fn numerical_seventh_analytic_spine_rejects_relative_curvature_at_small_scale() {
        for scale in [1.0, SMALL_CURVED_SPINE_EXTENT, 1.0e100] {
            let spine = |height| {
                cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    vec![
                        Point3::new(0.0, 0.0, 0.0),
                        Point3::new(0.5 * scale, height * scale, 0.0),
                        Point3::new(scale, 0.0, 0.0),
                    ],
                    None,
                    false,
                )
                .unwrap()
            };
            assert!(super::linear_nurbs_spine(&spine(0.4)).is_none());
            assert!(super::linear_nurbs_spine(&spine(0.0)).is_some());
        }
    }
    #[test]
    fn audit_regression_circle_recognition_ignores_knot_units() {
        use cadmpeg_ir::geometry::nurbs::NurbsCurve;

        for scale in [1.0, 1e-13] {
            let knots = [0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.]
                .map(|knot| knot * scale)
                .to_vec();
            let poles = [
                (1., 0.),
                (1., 1.),
                (0., 1.),
                (-1., 1.),
                (-1., 0.),
                (-1., -1.),
                (0., -1.),
                (1., -1.),
                (1., 0.),
            ]
            .into_iter()
            .map(|(x, y)| Point3::new(x, y, 0.))
            .collect();
            let weights = (0..9)
                .map(|i| {
                    if i % 2 == 0 {
                        1.
                    } else {
                        std::f64::consts::FRAC_1_SQRT_2
                    }
                })
                .collect();
            let circle = NurbsCurve::from_lanes(2, knots, poles, Some(weights), false).unwrap();
            let (_, _, _, radius) = super::rational_four_arc_circle(&circle).unwrap();
            assert!((radius - 1.0).abs() <= 8.0 * f64::EPSILON);
        }
    }

    #[test]
    fn audit_regression_edge_clamping_preserves_real_domain_violation() {
        use cadmpeg_ir::geometry::nurbs::NurbsCurve;
        use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
        use cadmpeg_ir::ids::{CurveId, EdgeId, VertexId};
        use cadmpeg_ir::topology::{Edge, EdgeCarrier};

        let id = CurveId::mint("sat:audit:curve#domain").unwrap();
        let curve = NurbsCurve::from_lanes(
            1,
            vec![0., 0., 1e-12, 1e-12],
            vec![Point3::new(0., 0., 0.), Point3::new(1., 0., 0.)],
            None,
            false,
        )
        .unwrap();
        let edge = Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint("sat:audit:vertex#a").unwrap(),
                VertexId::mint("sat:audit:vertex#b").unwrap(),
            )),
            ..Edge::new(
                EdgeId::mint("sat:audit:edge#domain").unwrap(),
                EdgeCarrier::new(Some(id.clone()), Some([-1e-10, 5e-13])).unwrap(),
            )
        };
        let mut out = super::AsmBrep {
            curves: vec![Curve::new(
                id,
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            )],
            edges: vec![edge],
            ..Default::default()
        };
        super::clamp_edge_ranges_to_carrier_domains(&mut out).unwrap();
        assert_eq!(
            out.edges[0]
                .param_range()
                .map(cadmpeg_ir::scalar::FiniteVector::get),
            Some([-1e-10, 5e-13])
        );
        out.edges[0].set_param_range(Some(
            cadmpeg_ir::scalar::ParameterInterval::new([-1e-23, 5e-13]).unwrap(),
        ));
        super::clamp_edge_ranges_to_carrier_domains(&mut out).unwrap();
        assert_eq!(
            out.edges[0]
                .param_range()
                .map(cadmpeg_ir::scalar::FiniteVector::get),
            Some([0., 5e-13])
        );
    }

    #[test]
    fn periodic_nurbs_seam_crossing_range_is_not_clamped() {
        use cadmpeg_ir::geometry::nurbs::NurbsCurve;
        use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
        use cadmpeg_ir::ids::{CurveId, EdgeId, VertexId};
        use cadmpeg_ir::topology::{Edge, EdgeCarrier};

        let id = CurveId::mint("sat:audit:curve#periodic").unwrap();
        let curve = NurbsCurve::from_lanes(
            1,
            vec![-0.5, 0.0, 0.5, 1.0, 1.5],
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
            None,
            true,
        )
        .unwrap();
        assert!(curve.periodic());
        let range = [0.5, 1.0 + 5.0e-10];
        let edge = Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint("sat:audit:vertex#pa").unwrap(),
                VertexId::mint("sat:audit:vertex#pb").unwrap(),
            )),
            ..Edge::new(
                EdgeId::mint("sat:audit:edge#periodic").unwrap(),
                EdgeCarrier::new(Some(id.clone()), Some(range)).unwrap(),
            )
        };
        let mut out = super::AsmBrep {
            curves: vec![Curve::new(
                id,
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            )],
            edges: vec![edge],
            ..Default::default()
        };
        super::clamp_edge_ranges_to_carrier_domains(&mut out).unwrap();
        assert_eq!(
            out.edges[0]
                .param_range()
                .map(cadmpeg_ir::scalar::FiniteVector::get),
            Some(range)
        );
    }

    #[test]
    fn is_point_edge_reads_chunk_8_and_accepts_tedge() {
        use super::entity::is_point_edge;
        use crate::brep::dense::RecordKind;
        use crate::sab::{Record, Token};

        let with_ident = Record {
            index: 1,
            name: "edge".into(),
            tokens: vec![
                Token::Ident("marker".into()),
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(10),
                Token::Double(0.0),
                Token::Ref(10),
                Token::Double(0.0),
                Token::Ref(99),
                Token::Ref(-1),
                Token::False,
            ]
            .into(),
            offset: 0,
            len: 0,
        };
        let tedge = Record {
            index: 2,
            name: "tedge".into(),
            tokens: vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(10),
                Token::Double(0.0),
                Token::Ref(10),
                Token::Double(0.0),
                Token::Ref(99),
                Token::Ref(-1),
                Token::False,
            ]
            .into(),
            offset: 0,
            len: 0,
        };
        assert!(is_point_edge(RecordKind::Edge, &with_ident));
        assert!(is_point_edge(RecordKind::TEdge, &tedge));
    }

    #[test]
    fn decode_surface_reads_short_cone_record_without_u_scale_or_bounds() {
        use crate::sab::{Record, Token};
        use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
        let short_cone = Record {
            index: 1,
            name: "cone-surface".into(),
            tokens: vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Position([0.0, 0.0, 0.0]),
                Token::Vector3([0.0, 0.0, 1.0]),
                Token::Vector3([1.0, 0.0, 0.0]),
                Token::Double(1.0),
                Token::Double(0.0),
                Token::Double(1.0),
            ]
            .into(),
            offset: 0,
            len: 0,
        };
        let (surface, inward) =
            super::decode_surface(&short_cone).expect("short cone without bounds or u_scale");
        assert!(!inward);
        assert!(matches!(
            surface,
            SolvedSurfaceGeometry::Cone { .. } | SolvedSurfaceGeometry::Cylinder { .. }
        ));
        let minimal_cone = Record {
            index: 2,
            name: "cone-surface".into(),
            tokens: vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Position([0.0, 0.0, 0.0]),
                Token::Vector3([0.0, 0.0, 1.0]),
                Token::Vector3([2.0, 0.0, 0.0]),
            ]
            .into(),
            offset: 0,
            len: 0,
        };
        assert!(super::decode_surface(&minimal_cone).is_some());
    }
}
