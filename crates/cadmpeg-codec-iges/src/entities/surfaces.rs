// SPDX-License-Identifier: Apache-2.0
//! Analytic and free-form surface projection.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(super) mod offset_side;

use super::composite::{
    bounded_nurbs_for_curve, bounded_parameter_range_for_curve, curve_carrier_id,
    curve_carrier_sequence, reverse_nurbs, CompositeIndex, Type142CurveSpace,
};
use super::curve_conversion::turn_arc;
use super::directrix_file_interval;
use super::geometry::{
    declared_unit_vector, source_object, unit_vector, DeclaredInterval, ProjectionOutcome,
};
use cadmpeg_ir::unknown::part::Cause;
use Type142CurveSpace::Model as ModelCurve;

use super::spline_extension::extended_surface;
use crate::directory::{stated_sequence, DirectoryEntry};
use crate::global::{GlobalTable, ProjectedGlobal, RealPrecision};
use crate::ids::Word;
use crate::loss::IgesLossCode;
use crate::parameter::{ParameterRecord, SplineLayout};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::bezier::{boundaries_within_resolution, positive_spans};
use cadmpeg_ir::geometry::nurbs::{
    KnotVector, NurbsCurve, NurbsError, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis,
    SurfaceParameterAxis, WeightedPole3,
};
use cadmpeg_ir::geometry::placement::placed_surface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, PlacedSurface, ProceduralSurface, RecordBounds, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::scalar::{FiniteReal, NonZeroReal, PositiveReal};
use cadmpeg_ir::scalar::{OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

const EPS_PLACEMENT_SIMILARITY: f64 = 1.0e-10;

// resource-cap: MAX_SURFACE_POLES = 2
const MAX_SURFACE_POLES: usize = 1_000_000;

trait SurfaceGridWeight {
    fn admit(self, index: usize) -> Result<NonZeroReal, NurbsError>;
}

impl SurfaceGridWeight for NonZeroReal {
    fn admit(self, _index: usize) -> Result<NonZeroReal, NurbsError> {
        Ok(self)
    }
}

impl SurfaceGridWeight for f64 {
    fn admit(self, index: usize) -> Result<NonZeroReal, NurbsError> {
        NonZeroReal::new(self).ok_or_else(|| NurbsError::UnusableWeight {
            field: "pole grid row".to_owned(),
            index,
            weight: self,
        })
    }
}

fn pair_admitted_surface_poles<W: SurfaceGridWeight>(
    rows: Vec<Vec<FinitePoint3>>,
    weights: Option<Vec<Vec<W>>>,
) -> Result<NurbsPoleGrid<FinitePoint3>, NurbsError> {
    let Some(weights) = weights else {
        return Ok(NurbsPoleGrid::Polynomial { rows });
    };
    if rows.len() != weights.len() {
        return Err(NurbsError::WeightLaneLength {
            field: "pole grid".to_owned(),
            poles: rows.len(),
            weights: weights.len(),
        });
    }
    let mut paired = Vec::new();
    for (row, weight_row) in rows.into_iter().zip(weights) {
        if row.len() != weight_row.len() {
            return Err(NurbsError::WeightLaneLength {
                field: "pole grid row".to_owned(),
                poles: row.len(),
                weights: weight_row.len(),
            });
        }
        let mut paired_row = Vec::new();
        for (index, (point, weight)) in row.into_iter().zip(weight_row).enumerate() {
            paired_row.push(WeightedPole3 {
                point,
                weight: weight.admit(index)?,
            });
        }
        paired.push(paired_row);
    }
    Ok(NurbsPoleGrid::Rational { rows: paired })
}

/// Return the source-declared intervals for a Type 128 surface's four
/// parameter-range fields.
///
/// The range fields are after the variable knot, weight, and pole blocks. The
/// projected surface keeps their parsed representatives in `record_bounds`,
/// but a trimming consumer must retain the source real-token interval when it
/// checks a derived p-curve. This is the same declaration interval used when
/// admitting a Type 128 range against its active knot domain below.
pub(super) fn type128_parameter_bound_intervals(
    record: &ParameterRecord,
    precision: RealPrecision,
) -> Option<[DeclaredInterval; 4]> {
    let range_start = SplineLayout::<2>::declared(record)?.range_start;
    let interval_at = |offset: usize| {
        let index = range_start.checked_add(offset)?;
        let value = record.number(index)?;
        Some(DeclaredInterval::around(
            value,
            record.number_uncertainty(index, value, precision),
        ))
    };
    Some([
        interval_at(0)?,
        interval_at(1)?,
        interval_at(2)?,
        interval_at(3)?,
    ])
}

/// Adds a curve that `entry` derives from one of its own curves.
fn push_derived_curve(
    ir: &mut CadIr,
    sequences: &mut super::geometry::SourceSequences,
    ctx: &DecodeContext<'_>,
    entry: &DirectoryEntry,
    word: Word,
    geometry: SolvedCurveGeometry,
) -> Result<CurveId, CodecError> {
    let id = crate::ids::curve(&crate::ids::Stem::directory(entry.sequence).tail(word));
    sequences.record_curve(&id, entry.sequence);
    ctx.charge_entities(1, "iges_geometry_surfaces")?;
    ir.geometry.curves.push(Curve {
        source_object: Some(source_object(entry)?),
        ..Curve::new(id.clone(), CurveGeometry::Solved(geometry))
    });
    Ok(id)
}

fn place_curve(
    curve: SolvedCurveGeometry,
    transform: Transform,
) -> Result<SolvedCurveGeometry, CodecError> {
    cadmpeg_ir::geometry::PlacedCurve::try_new(Box::new(curve), transform)
        .map(SolvedCurveGeometry::Transformed)
        .map_err(CodecError::malformed)
}

/// Adds the surface of `entry` whose geometry only its construction states.
fn push_procedural_surface(
    ir: &mut CadIr,
    sequences: &mut super::geometry::SourceSequences,
    ctx: &DecodeContext<'_>,
    entry: &DirectoryEntry,
) -> Result<(SurfaceId, ProceduralSurfaceId), CodecError> {
    let stem = crate::ids::Stem::directory(entry.sequence);
    let surface_id = crate::ids::surface(&stem);
    let procedural_id = crate::ids::procedural_surface(&stem);
    sequences.record_surface(&surface_id, entry.sequence);
    ctx.charge_entities(1, "iges_geometry_surfaces")?;
    ir.geometry.surfaces.push(Surface {
        source_object: Some(source_object(entry)?),
        ..Surface::new(
            surface_id.clone(),
            SurfaceGeometry::Procedural {
                construction: procedural_id.clone(),
                cache: None,
            },
        )
    });
    Ok((surface_id, procedural_id))
}

/// The placed end of the generatrix of a tabulated cylinder, and its vector
/// from the placed start of the directrix.
fn tabulated_direction(
    start: FinitePoint3,
    generatrix_end: Point3,
    transform: Transform,
) -> Result<(FinitePoint3, FiniteVector3), (Cause, &'static str)> {
    let target = transform
        .apply_point(generatrix_end)
        .ok_or((Cause::Undecoded, "placement produces a non-finite point"))?;
    let direction = FiniteVector3::new(target.get().vector_from(start.get()))
        .filter(|direction| {
            let length = direction.get().norm();
            length.is_finite() && length > 0.0
        })
        .ok_or((
            Cause::Unreadable,
            "tabulated direction is zero or non-finite",
        ))?;
    Ok((target, direction))
}

fn tabulated_directrix_type_allowed(
    entity_type: i64,
    form: i64,
    global_table: GlobalTable,
) -> bool {
    super::base_curve_type_allowed(entity_type, form, global_table)
        || (entity_type, form) == (102, 0)
}

fn similarity_orientation(transform: cadmpeg_ir::transform::Transform) -> Option<f64> {
    let similarity = transform.similarity(EPS_PLACEMENT_SIMILARITY)?;
    Some(if similarity.mirrored { -1.0 } else { 1.0 })
}

fn placed_revolution_axis(
    transform: cadmpeg_ir::transform::Transform,
    (origin, direction): (FinitePoint3, UnitVector3),
    orientation: f64,
) -> Result<(FinitePoint3, UnitVector3), &'static str> {
    let origin = transform
        .apply_point(origin.get())
        .ok_or("placement produces a non-finite revolution origin")?;
    let direction = transform
        .apply_vector(*direction.as_raw())
        .and_then(|direction| unit_vector(direction.get()))
        .and_then(|direction| UnitVector3::new(direction.scale(orientation)))
        .ok_or("placement collapses the revolution axis")?;
    Ok((origin, direction))
}

fn constant_speed_curve(geometry: &CurveGeometry) -> bool {
    match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_)) => true,
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(_)) => true,
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve)) => {
            ellipse_curve.major_radius().get() == ellipse_curve.minor_radius().get()
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)) => {
            curve.degree() == 1
                && curve.pole_rows().weight_at(0).is_none()
                && curve.pole_count() == 2
                && curve
                    .pole_rows()
                    .point_at(0)
                    .zip(curve.pole_rows().point_at(1))
                    .is_some_and(|(first, second)| {
                        let distance = first.distance(second.get());
                        distance.is_finite() && distance > 0.0
                    })
                && curve.knots()[0] == curve.knots()[1]
                && curve.knots()[2] == curve.knots()[3]
                && curve.knots()[1] < curve.knots()[2]
        }
        _ => false,
    }
}

fn interval_certified_linear_bezier(
    geometry: &NurbsCurve,
    record: &ParameterRecord,
    global: &ProjectedGlobal,
) -> bool {
    if record.integer(0) != Some(126) {
        return false;
    }
    let Ok(degree) = usize::try_from(geometry.degree()) else {
        return false;
    };
    let Some(control_count) = degree.checked_add(1) else {
        return false;
    };
    if degree < 2
        || geometry.pole_rows().weight_at(0).is_some()
        || geometry.periodic()
        || geometry.pole_count() != control_count
    {
        return false;
    }
    let Some(lower) = geometry.knots().first().copied() else {
        return false;
    };
    let Some(upper) = geometry.knots().last().copied() else {
        return false;
    };
    let Some(last_control_index) = control_count.checked_sub(1) else {
        return false;
    };
    if lower >= upper
        || geometry.knots()[..control_count]
            .iter()
            .any(|knot| *knot != lower)
        || geometry.knots()[control_count..]
            .iter()
            .any(|knot| *knot != upper)
        || geometry
            .pole_rows()
            .point_at(0)
            .zip(geometry.pole_rows().point_at(last_control_index))
            .is_none_or(|(first, last)| {
                let distance = first.distance(last.get());
                !distance.is_finite() || distance <= 0.0
            })
    {
        return false;
    }

    let Some(layout) = SplineLayout::<1>::declared(record)
        .filter(|layout| layout.degrees == [degree] && layout.pole_counts == [control_count])
    else {
        return false;
    };
    let precision = global.real_precision();
    let mut coordinate_values = [Vec::new(), Vec::new(), Vec::new()];
    let mut coordinate_uncertainties = [Vec::new(), Vec::new(), Vec::new()];
    for (coordinate, index) in [0_usize, 1, 2].into_iter().cycle().zip(layout.poles) {
        let Some(value) = record.number(index) else {
            return false;
        };
        coordinate_values[coordinate].push(value);
        coordinate_uncertainties[coordinate]
            .push(record.number_uncertainty(index, value, precision));
    }
    coordinate_values
        .into_iter()
        .zip(coordinate_uncertainties)
        .all(|(values, uncertainties)| {
            super::geometry::declared_affine_progression(&values, &uncertainties)
        })
}

fn equal_arc_length_parameterization(
    ir: &CadIr,
    sequences: [u32; 2],
    first_interval: [f64; 2],
    second_interval: [f64; 2],
    records: &BTreeMap<u32, &ParameterRecord>,
    global: &ProjectedGlobal,
) -> Result<bool, CodecError> {
    let [first_sequence, second_sequence] = sequences;
    let mut first_storage = [0_u8; 64];
    let mut second_storage = [0_u8; 64];
    let first_id =
        crate::ids::directory_lookup_key("iges:model:curve#D", first_sequence, &mut first_storage);
    let second_id = crate::ids::directory_lookup_key(
        "iges:model:curve#D",
        second_sequence,
        &mut second_storage,
    );
    let first = ir
        .geometry
        .curves
        .iter()
        .find(|curve| Some(curve.id.as_str()) == first_id)
        .map(|curve| &curve.geometry);
    let second = ir
        .geometry
        .curves
        .iter()
        .find(|curve| Some(curve.id.as_str()) == second_id)
        .map(|curve| &curve.geometry);
    let Some((first, second)) = first.zip(second) else {
        return Ok(false);
    };
    let valid_interval = |interval: [f64; 2]| {
        interval[0].is_finite() && interval[1].is_finite() && interval[0] < interval[1]
    };
    if !valid_interval(first_interval) || !valid_interval(second_interval) {
        return Ok(false);
    }
    let constant_speed = |sequence: u32, geometry: &CurveGeometry| -> Result<bool, CodecError> {
        if constant_speed_curve(geometry) {
            return Ok(true);
        }
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)) = geometry else {
            return Ok(false);
        };
        let Some(record) = records.get(&sequence) else {
            return Ok(false);
        };
        Ok(interval_certified_linear_bezier(curve, record, global))
    };
    Ok(constant_speed(first_sequence, first)? && constant_speed(second_sequence, second)?)
}

/// Whether points at equal parameters of two rails are, within `resolution`,
/// points at equal fractions of their arc lengths. The rails share a basis and
/// differ by one vector plus a remainder. The arc lengths of the rails up to a
/// parameter differ by at most the length of the polygon of the remainder, so a
/// point moves by at most twice that length.
fn rails_are_translates(first: &NurbsCurve, second: &NurbsCurve, resolution: f64) -> bool {
    if first.degree() != second.degree()
        || first.knots() != second.knots()
        || !first
            .weighted_poles()
            .map(|(_, weight)| weight)
            .eq(second.weighted_poles().map(|(_, weight)| weight))
        || first.weighted_poles().any(|(_, weight)| weight <= 0.0)
    {
        return false;
    }
    let apart: Vec<Vector3> = first
        .weighted_poles()
        .zip(second.weighted_poles())
        .map(|((first, _), (second, _))| second.vector_from(first))
        .collect();
    let remainder: f64 = apart
        .windows(2)
        .map(|pair| {
            Vector3::new(
                pair[1].x - pair[0].x,
                pair[1].y - pair[0].y,
                pair[1].z - pair[0].z,
            )
            .norm()
        })
        .sum();
    2.0 * remainder <= resolution
}

fn bounded_evaluable_curve<'a>(
    ir: &'a CadIr,
    curve_id: &CurveId,
    tolerance: f64,
    index: &CompositeIndex,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(&'a CurveGeometry, [f64; 2])>, CodecError> {
    let Some(curve) = index.curve_by_id(ir, curve_id) else {
        return Ok(None);
    };
    let geometry = &curve.geometry;
    if matches!(
        geometry,
        CurveGeometry::Solved(
            SolvedCurveGeometry::Composite { .. } | SolvedCurveGeometry::Unknown { .. }
        ) | CurveGeometry::Procedural { .. }
    ) {
        return Ok(None);
    }
    let Some(parameter_interval) = super::composite::bounded_parameter_range_for_curve(
        ir,
        curve_id,
        tolerance,
        Some(index),
        ctx,
    )?
    else {
        return Ok(None);
    };
    if !parameter_interval[0].is_finite()
        || !parameter_interval[1].is_finite()
        || parameter_interval[0] >= parameter_interval[1]
    {
        return Ok(None);
    }
    for parameter in parameter_interval {
        if finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::curve_point(ctx, geometry, parameter),
        )?)?
        .is_none()
        {
            return Ok(None);
        }
    }
    Ok(geometry.solved().map(|_| (geometry, parameter_interval)))
}

fn is_line_carrier(geometry: &SolvedCurveGeometry) -> bool {
    match geometry {
        SolvedCurveGeometry::Line(_) => true,
        SolvedCurveGeometry::Transformed(placed) => is_line_carrier(placed.basis()),
        _ => false,
    }
}

fn source_parameter_interval(geometry: &CurveGeometry, carrier_interval: [f64; 2]) -> [f64; 2] {
    let is_line = geometry.solved().is_some_and(is_line_carrier);
    directrix_file_interval(is_line, None).unwrap_or(carrier_interval)
}

fn curve_geometry<'a>(ir: &'a CadIr, curve_id: &CurveId) -> Option<&'a CurveGeometry> {
    ir.geometry
        .curves
        .iter()
        .find(|curve| curve.id == *curve_id)
        .map(|curve| &curve.geometry)
}

/// Whether a revolution grid from this generatrix and angular basis exceeds
/// [`MAX_SURFACE_POLES`], including when the product overflows `usize`.
fn revolution_pole_count_exceeds_limit(generatrix_count: usize, angular_controls: usize) -> bool {
    generatrix_count
        .checked_mul(angular_controls)
        .is_none_or(|count| count > MAX_SURFACE_POLES)
}

fn homogeneous_curve_boundary_matches(
    first: &NurbsCurve,
    second: &NurbsCurve,
    range: [f64; 2],
    resolution: f64,
) -> Option<bool> {
    if !resolution.is_finite()
        || resolution < 0.0
        || !range[0].is_finite()
        || !range[1].is_finite()
        || range[0] >= range[1]
    {
        return None;
    }
    let first_spans = positive_spans(first)?;
    let second_spans = positive_spans(second)?;
    if first.degree() != second.degree()
        || first.knots() != second.knots()
        || first_spans.len() != second_spans.len()
    {
        return None;
    }
    for (first_span, second_span) in first_spans.iter().zip(&second_spans) {
        if first_span.domain[1] <= range[0] || first_span.domain[0] >= range[1] {
            continue;
        }
        if first_span.domain != second_span.domain {
            return None;
        }
        if !boundaries_within_resolution(&first_span.controls, &second_span.controls, resolution)? {
            return Some(false);
        }
    }
    Some(true)
}

fn promote_nurbs_periodic_axes(
    surface: NurbsSurface,
    u_periodic: bool,
    v_periodic: bool,
) -> NurbsSurface {
    if u_periodic == surface.u_periodic() && v_periodic == surface.v_periodic() {
        return surface;
    }
    let points: Vec<Vec<Point3>> = surface
        .control_grid()
        .into_iter()
        .map(|row| row.into_iter().map(FinitePoint3::get).collect())
        .collect();
    let weights = surface.weights().map(|rows| {
        rows.into_iter()
            .map(|row| row.into_iter().map(NonZeroReal::get).collect())
            .collect()
    });
    NurbsPoleGrid::from_lanes(points, weights)
        .and_then(|poles| {
            NurbsSurface::new(
                NurbsSurfaceAxis::new(surface.u_degree(), surface.u_knots().to_vec(), u_periodic),
                NurbsSurfaceAxis::new(surface.v_degree(), surface.v_knots().to_vec(), v_periodic),
                poles,
                surface.normal_reversed(),
            )
        })
        .unwrap_or(surface)
}

fn clamped_seam_is_c1_continuous(
    surface: &NurbsSurface,
    axis: SurfaceParameterAxis,
    range: [f64; 2],
) -> bool {
    const SEAM_C1_REL_TOL: f64 = 1.0e-6;
    let (degree_u32, knots, count, other_count) = match axis {
        SurfaceParameterAxis::U => (
            surface.u_degree(),
            surface.u_knots().as_slice(),
            surface.u_count(),
            surface.v_count(),
        ),
        SurfaceParameterAxis::V => (
            surface.v_degree(),
            surface.v_knots().as_slice(),
            surface.v_count(),
            surface.u_count(),
        ),
    };
    let Some(degree) = usize::try_from(degree_u32)
        .ok()
        .filter(|&d| d >= 1 && count >= 2)
    else {
        return false;
    };
    let Some(expected_knots) = count
        .checked_add(degree)
        .and_then(|value| value.checked_add(1))
    else {
        return false;
    };
    if knots.len() != expected_knots {
        return false;
    }
    let (Some(&start), Some(&end)) = (knots.first(), knots.last()) else {
        return false;
    };
    if !start.is_finite() || !end.is_finite() || start >= end {
        return false;
    }
    let (Some(first_inner_index), Some(last_inner_index), Some(prev2_index)) = (
        degree.checked_add(1),
        count.checked_sub(1),
        count.checked_sub(2),
    ) else {
        return false;
    };
    if range != [start, end]
        || knots[..=degree].iter().any(|&k| k != start)
        || knots[count..].iter().any(|&k| k != end)
    {
        return false;
    }
    let (Some(&first_inner_knot), Some(&last_inner_knot)) =
        (knots.get(first_inner_index), knots.get(last_inner_index))
    else {
        return false;
    };
    let first_span = first_inner_knot - start;
    let last_span = end - last_inner_knot;
    if !first_span.is_finite() || !last_span.is_finite() || first_span <= 0.0 || last_span <= 0.0 {
        return false;
    }
    let grid = surface.control_grid();
    let weights = surface.weights();
    let pole = |i: usize, j: usize| -> (Point3, f64) {
        let (u, v) = match axis {
            SurfaceParameterAxis::U => (i, j),
            SurfaceParameterAxis::V => (j, i),
        };
        let point = grid[u][v].get();
        let weight = weights.as_ref().map_or(1.0, |w| w[u][v].get());
        (point, weight)
    };
    let degree_f = f64::from(degree_u32);
    let mut saw_nonzero_derivative = false;
    for j in 0..other_count {
        let (p0, w0) = pole(0, j);
        let (p1, w1) = pole(1, j);
        let (pm1, wm1) = pole(last_inner_index, j);
        let (pm2, wm2) = pole(prev2_index, j);
        if w0 <= 0.0 || w1 <= 0.0 || wm1 <= 0.0 || wm2 <= 0.0 {
            return false;
        }
        let s0 = degree_f * w1 / (w0 * first_span);
        let s1 = degree_f * wm2 / (wm1 * last_span);
        if !s0.is_finite() || !s1.is_finite() {
            return false;
        }
        let d0 = Vector3::new((p1.x - p0.x) * s0, (p1.y - p0.y) * s0, (p1.z - p0.z) * s0);
        let d1 = Vector3::new(
            (pm1.x - pm2.x) * s1,
            (pm1.y - pm2.y) * s1,
            (pm1.z - pm2.z) * s1,
        );
        let scale =
            d0.x.hypot(d0.y)
                .hypot(d0.z)
                .max(d1.x.hypot(d1.y).hypot(d1.z));
        if !scale.is_finite() {
            return false;
        }
        if scale == 0.0 {
            continue;
        }
        saw_nonzero_derivative = true;
        let diff_mag = (d0.x - d1.x).hypot(d0.y - d1.y).hypot(d0.z - d1.z);
        if !diff_mag.is_finite() || diff_mag > SEAM_C1_REL_TOL * scale {
            return false;
        }
    }
    saw_nonzero_derivative
}

pub(crate) fn surface_boundary_is_closed(
    admission: cadmpeg_ir::eval::admission::EvaluationAdmission<'_, '_>,
    surface: &NurbsSurface,
    fixed_axis: SurfaceParameterAxis,
    fixed_range: [f64; 2],
    varying_range: [f64; 2],
    resolution: f64,
) -> Result<Option<bool>, CodecError> {
    let Some(first) =
        cadmpeg_ir::eval::nurbs_surface_isocurve(admission, surface, fixed_axis, fixed_range[0])?
    else {
        return Ok(None);
    };
    let Some(second) =
        cadmpeg_ir::eval::nurbs_surface_isocurve(admission, surface, fixed_axis, fixed_range[1])?
    else {
        return Ok(None);
    };
    Ok(homogeneous_curve_boundary_matches(
        &first,
        &second,
        varying_range,
        resolution,
    ))
}

fn revolution_turn([start, end]: [f64; 2]) -> Option<RationalArc> {
    turn_arc([start, end])?;
    turn_arc([start, end.min(start + std::f64::consts::TAU)])
}

fn offset_indicator_parameters(bounds: Option<[Option<f64>; 4]>) -> [f64; 2] {
    match bounds {
        Some([Some(u0), Some(u1), Some(v0), Some(v1)]) => [u0.midpoint(u1), v0.midpoint(v1)],
        _ => [0.0, 0.0],
    }
}

fn indicator_normal(
    index: &ModelIndex<'_>,
    surface: &SurfaceId,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vector3>, CodecError> {
    if super::trimming::parameters_are_arc_lengths(index, surface) {
        return Ok(None);
    }
    let [u, v] = offset_indicator_parameters(super::trimming::surface_parameter_bounds(
        index, surface, ctx,
    )?);
    let partials = finite_or_refusal(cadmpeg_ir::eval::model_surface_partials_by_id(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
        index,
        surface,
        u,
        v,
    ))?;
    Ok(partials.and_then(|partials| unit_vector(partials.du.cross(partials.dv.get()))))
}

/// The Type 140 entries by the number of Type 140 surfaces that each one's
/// chain of supports passes, so that every level finds its supports among the
/// levels before it. A chain that returns to itself starts at one of its
/// entries, whose support is then missing.
fn offset_levels<'a>(
    directory: &'a [DirectoryEntry],
    records: &BTreeMap<u32, &ParameterRecord>,
) -> Result<BTreeMap<usize, Vec<&'a DirectoryEntry>>, CodecError> {
    let offsets: Vec<&DirectoryEntry> = directory
        .iter()
        .filter(|entry| entry.entity_type == 140 && entry.form == 0)
        .collect();
    let sequences: BTreeSet<u32> = offsets.iter().map(|entry| entry.sequence).collect();
    let support = |sequence: u32| {
        super::pointer(records.get(&sequence)?, 5).filter(|support| sequences.contains(support))
    };
    let mut levels = BTreeMap::new();
    for entry in &offsets {
        let mut chain = Vec::new();
        let mut next = Some(entry.sequence);
        while let Some(sequence) = next.filter(|sequence| !levels.contains_key(sequence)) {
            levels.insert(sequence, 0_usize);
            chain.push(sequence);
            next = support(sequence);
        }
        let base = match next {
            None => 0_usize,
            Some(sequence) => levels
                .get(&sequence)
                .copied()
                .and_then(|level| level.checked_add(1))
                .ok_or_else(|| CodecError::malformed("offset support depth overflows usize"))?,
        };
        for (above, sequence) in chain.into_iter().rev().enumerate() {
            let level = base
                .checked_add(above)
                .ok_or_else(|| CodecError::malformed("offset support depth overflows usize"))?;
            levels.insert(sequence, level);
        }
    }
    let mut leveled = BTreeMap::<usize, Vec<&DirectoryEntry>>::new();
    for entry in offsets {
        leveled
            .entry(levels[&entry.sequence])
            .or_default()
            .push(entry);
    }
    Ok(leveled)
}

/// The side of a support whose normal is `normal` that `indicator` states: 1
/// where it is that unit normal within its declared precision, -1 where it is
/// the negation, and none where it is neither.
fn indicator_orientation(
    record: &ParameterRecord,
    indicator: Vector3,
    normal: Vector3,
    global: &ProjectedGlobal,
) -> Option<f64> {
    let precision = global.real_precision();
    let indicator = declared_unit_vector(record, 1, indicator, precision)?;
    let values = [indicator.x, indicator.y, indicator.z];
    let contains = |candidate: Vector3| {
        [
            (1_usize, values[0], candidate.x),
            (2_usize, values[1], candidate.y),
            (3_usize, values[2], candidate.z),
        ]
        .into_iter()
        .all(|(index, value, component)| {
            super::geometry::DeclaredInterval::around(
                value,
                record.number_uncertainty(index, value, precision),
            )
            .contains(component)
        })
    };
    if contains(normal) {
        Some(1.0)
    } else if contains(normal.scale(-1.0)) {
        Some(-1.0)
    } else {
        None
    }
}

/// The side of a support that an `indicator` which is not its unit normal most
/// likely means: the side it points to, or the positive one where it points to
/// neither.
fn likely_side(indicator: Vector3, normal: Vector3) -> f64 {
    if indicator.dot(normal) < 0.0 {
        -1.0
    } else {
        1.0
    }
}

/// `basis` under `transform`: the surface it becomes, or a placement of it
/// where no surface of its kind is that image.
fn placed_carrier(
    transform: cadmpeg_ir::transform::Transform,
    basis: &SolvedSurfaceGeometry,
) -> Option<SolvedSurfaceGeometry> {
    placed_surface(transform, basis).or_else(|| inline_placement(transform, basis))
}

fn inline_placement(
    transform: cadmpeg_ir::transform::Transform,
    basis: &SolvedSurfaceGeometry,
) -> Option<SolvedSurfaceGeometry> {
    PlacedSurface::try_new(Box::new(basis.clone()), transform)
        .ok()
        .map(SolvedSurfaceGeometry::Transformed)
}

/// The placed copy of a support that an offset under a matrix names.
struct PlacedSupport {
    geometry: SolvedSurfaceGeometry,
    /// The distance from the copy. A reflection reverses the normal of the
    /// copy.
    distance: FiniteReal,
    /// The parameter bounds of the support, on the parameters of the copy.
    bounds: Option<RecordBounds>,
}

fn placed_offset_support(
    index: &ModelIndex<'_>,
    support: &Surface,
    transform: cadmpeg_ir::transform::Transform,
    distance: FiniteReal,
    ctx: &DecodeContext<'_>,
) -> Result<Option<PlacedSupport>, CodecError> {
    let Some((solved, orientation)) = support
        .geometry
        .solved()
        .zip(similarity_orientation(transform))
    else {
        return Ok(None);
    };
    let definition = index
        .procedural_surface_for_surface(support.id.as_str(), cadmpeg_ir::index::StandardIndex)
        .map(ProceduralSurface::definition);
    let (geometry, bounds) = match definition {
        // The solved form of a swept surface does not have the parameters of
        // its construction. An inline placement of it states no source
        // parameters to a boundary.
        Some(
            ProceduralSurfaceDefinition::Extrusion(_) | ProceduralSurfaceDefinition::Revolution(_),
        ) => (inline_placement(transform, solved), knot_bounds(solved)),
        _ => (
            placed_carrier(transform, solved),
            super::trimming::surface_parameter_bounds(index, &support.id, ctx)?,
        ),
    };
    let Some((geometry, distance)) = geometry.zip(FiniteReal::new(distance.get() * orientation))
    else {
        return Ok(None);
    };
    Ok(Some(PlacedSupport {
        geometry,
        distance,
        bounds: bounds.and_then(|bounds| RecordBounds::try_new(bounds).ok()),
    }))
}

/// The parameters over which the knots of a spline surface define it.
fn knot_bounds(solved: &SolvedSurfaceGeometry) -> Option<[Option<f64>; 4]> {
    let SolvedSurfaceGeometry::Nurbs(surface) = solved else {
        return None;
    };
    let ends = |knots: &KnotVector, degree: u32| {
        let knots = knots.as_slice();
        let degree = usize::try_from(degree).ok()?;
        let last = knots.len().checked_sub(degree.checked_add(1)?)?;
        Some([knots.get(degree).copied(), knots.get(last).copied()])
    };
    let [u0, u1] = ends(surface.u_knots(), surface.u_degree())?;
    let [v0, v1] = ends(surface.v_knots(), surface.v_degree())?;
    Some([u0, u1, v0, v1])
}

const TYPE128_CHUNK: usize = 16;

struct StagedType128 {
    sequence: u32,
    surface_id: SurfaceId,
    surface: Surface,
    procedural: ProceduralSurface,
}

fn stage_type128_entry(
    entry: &DirectoryEntry,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    global: &ProjectedGlobal,
    ctx: &DecodeContext<'_>,
) -> Result<(Vec<LossNote>, Option<StagedType128>), CodecError> {
    let mut losses = Vec::new();
    let factor = global.length_factor_mm();
    let Some(record) = super::require_geometry_record(records, entry, &mut losses) else {
        return Ok((losses, None));
    };
    let indices = [record.integer(1), record.integer(2)];
    let degrees = [record.integer(3), record.integer(4)];
    let [Some(raw_k1), Some(raw_k2)] = indices else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface upper indices K1 or K2 are invalid"),
        );
        return Ok((losses, None));
    };
    let [Some(k1), Some(k2)] = [raw_k1, raw_k2].map(|value| usize::try_from(value).ok()) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface upper indices K1 or K2 are invalid"),
        );
        return Ok((losses, None));
    };
    let [Some(u_degree), Some(v_degree)] =
        degrees.map(|value| value.and_then(|v| u32::try_from(v).ok()))
    else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface degrees M1 or M2 are invalid"),
        );
        return Ok((losses, None));
    };
    let [u_degree_usize, v_degree_usize] =
        [u_degree, v_degree].map(cadmpeg_core::decode::index_from_u32);
    if k1 < u_degree_usize || k2 < v_degree_usize {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface pole counts are smaller than their degrees plus one"),
        );
        return Ok((losses, None));
    }
    let flags: [Option<i64>; 5] = [5, 6, 7, 8, 9].map(|index| record.integer(index));
    if flags.iter().any(|flag| !matches!(flag, Some(0 | 1))) {
        super::push_attributed_loss(
            &mut losses,
            entry,
            crate::loss::IgesLossCode::SplineClaimRecovered,
            format_args!("one or more surface flags are not 0 or 1"),
        );
    }
    let Some(layout) = SplineLayout::<2>::declared(record) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface field positions overflow"),
        );
        return Ok((losses, None));
    };
    let SplineLayout {
        pole_counts: [u_count, v_count],
        knots: [u_knot_fields, v_knot_fields],
        weights,
        poles,
        range_start,
        ..
    } = layout;
    if weights.len() > MAX_SURFACE_POLES {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Undecoded,
            format_args!("surface pole count exceeds {MAX_SURFACE_POLES}"),
        );
        return Ok((losses, None));
    }
    let (u_knot_start, v_knot_start) = (u_knot_fields.start, v_knot_fields.start);
    let weight_start = weights.start;
    let collect_numbers = |fields: Range<usize>| -> Option<Vec<FiniteReal>> {
        fields
            .map(|index| record.number(index).and_then(FiniteReal::new))
            .collect()
    };
    let Some(finite_u_knots) = collect_numbers(u_knot_fields) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("u-knot vector is truncated or non-finite"),
        );
        return Ok((losses, None));
    };
    let Some(finite_v_knots) = collect_numbers(v_knot_fields) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("v-knot vector is truncated or non-finite"),
        );
        return Ok((losses, None));
    };
    let raw_u_knots: Vec<f64> = finite_u_knots.into_iter().map(FiniteReal::get).collect();
    let raw_v_knots: Vec<f64> = finite_v_knots.into_iter().map(FiniteReal::get).collect();
    let (Some(u_raw_domain), Some(v_raw_domain)) = (
        cadmpeg_ir::geometry::nurbs::nurbs_domain_knots(u_degree, &raw_u_knots, u_count),
        cadmpeg_ir::geometry::nurbs::nurbs_domain_knots(v_degree, &raw_v_knots, v_count),
    ) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface knot vector has no active domain"),
        );
        return Ok((losses, None));
    };
    let (Some(u0), Some(u1), Some(v0), Some(v1)) = (
        FiniteReal::new(u_raw_domain[0]),
        FiniteReal::new(u_raw_domain[1]),
        FiniteReal::new(v_raw_domain[0]),
        FiniteReal::new(v_raw_domain[1]),
    ) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface knot domain is non-finite"),
        );
        return Ok((losses, None));
    };
    let u_domain = [u0, u1];
    let v_domain = [v0, v1];
    let (Ok(u_knots), Ok(v_knots)) = (KnotVector::new(raw_u_knots), KnotVector::new(raw_v_knots))
    else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface knot vector is decreasing"),
        );
        return Ok((losses, None));
    };
    let Some(native_weights) = collect_numbers(weights) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface weight vector is truncated or non-finite"),
        );
        return Ok((losses, None));
    };
    let Some(native_weights) = native_weights
        .into_iter()
        .map(|weight| PositiveReal::try_from(weight).ok())
        .collect::<Option<Vec<_>>>()
    else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface weights are not strictly positive"),
        );
        return Ok((losses, None));
    };
    let precision = global.real_precision();
    let uncertainty = |index: usize, value: f64| record.number_uncertainty(index, value, precision);
    let polynomial = super::geometry::check_spline_weight_claim(
        (record, entry),
        (weight_start, flags[2] == Some(1), "surface"),
        &native_weights,
        precision,
        &mut losses,
    );
    let Some(native_poles) = collect_numbers(poles) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface poles are truncated or non-finite"),
        );
        return Ok((losses, None));
    };
    let Some(range_end) = range_start.checked_add(4) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface parameter range position overflows"),
        );
        return Ok((losses, None));
    };
    let Some(ranges) = collect_numbers(range_start..range_end) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface parameter ranges are missing"),
        );
        return Ok((losses, None));
    };
    let clamp_range = |start_index: usize,
                       values: [FiniteReal; 2],
                       domain_indices: [usize; 2],
                       domain: [FiniteReal; 2]|
     -> Option<IncreasingParameterInterval> {
        let mut clamped = values;
        for (offset, bound) in clamped.iter_mut().enumerate() {
            let bound_index = start_index.checked_add(offset)?;
            let bound_uncertainty = uncertainty(bound_index, bound.get());
            if bound.get() < domain[0].get()
                && (domain[0].get() - bound.get()).abs()
                    <= bound_uncertainty + uncertainty(domain_indices[0], domain[0].get())
            {
                *bound = domain[0];
            } else if bound.get() > domain[1].get()
                && (bound.get() - domain[1].get()).abs()
                    <= bound_uncertainty + uncertainty(domain_indices[1], domain[1].get())
            {
                *bound = domain[1];
            }
        }
        IncreasingParameterInterval::between(clamped[0], clamped[1])
    };
    let (Some(u_dom_start), Some(u_dom_end)) = (
        u_knot_start.checked_add(u_degree_usize),
        u_knot_start.checked_add(u_count),
    ) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("u parameter range index overflows"),
        );
        return Ok((losses, None));
    };
    let Some(u_range) = clamp_range(
        range_start,
        [ranges[0], ranges[1]],
        [u_dom_start, u_dom_end],
        u_domain,
    ) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("u parameter range is empty"),
        );
        return Ok((losses, None));
    };
    let (Some(v_range_start), Some(v_dom_start), Some(v_dom_end)) = (
        range_start.checked_add(2),
        v_knot_start.checked_add(v_degree_usize),
        v_knot_start.checked_add(v_count),
    ) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("v parameter range index overflows"),
        );
        return Ok((losses, None));
    };
    let Some(v_range) = clamp_range(
        v_range_start,
        [ranges[2], ranges[3]],
        [v_dom_start, v_dom_end],
        v_domain,
    ) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("v parameter range is empty"),
        );
        return Ok((losses, None));
    };
    let Some(transform) =
        super::require_geometry_transform(entry, entries, records, global, ctx, &mut losses)?
    else {
        return Ok((losses, None));
    };
    let mut control_points = Vec::new();
    let mut weights = if polynomial { None } else { Some(Vec::new()) };
    for u in 0..u_count {
        for v in 0..v_count {
            let Some(native_index) = v.checked_mul(u_count).and_then(|base| base.checked_add(u))
            else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("surface pole index overflows"),
                );
                return Ok((losses, None));
            };
            let Some(pole_start) = native_index.checked_mul(3) else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("surface pole coordinate index overflows"),
                );
                return Ok((losses, None));
            };
            let Some(pole_end) = pole_start.checked_add(3) else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("surface pole coordinate index overflows"),
                );
                return Ok((losses, None));
            };
            let Some(point) = native_poles.get(pole_start..pole_end) else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("surface pole coordinate index is out of bounds"),
                );
                return Ok((losses, None));
            };
            let Some(pole) = transform.apply_point(Point3::new(
                point[0].get() * factor,
                point[1].get() * factor,
                point[2].get() * factor,
            )) else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("length unit or placement produces a non-finite surface pole"),
                );
                return Ok((losses, None));
            };
            control_points.push(pole);
            if let Some(weights) = &mut weights {
                let Some(&weight) = native_weights.get(native_index) else {
                    super::push_geometry_loss(
                        &mut losses,
                        entry,
                        Cause::Unreadable,
                        format_args!("surface weight index is out of bounds"),
                    );
                    return Ok((losses, None));
                };
                weights.push(NonZeroReal::from(weight));
            }
        }
    }
    let mut pole_rows = Vec::new();
    for points in control_points.chunks(v_count) {
        let row = points.to_vec();
        pole_rows.push(row);
    }
    let weight_rows = if let Some(values) = weights {
        let mut rows = Vec::new();
        for values in values.chunks(v_count) {
            let row = values.to_vec();
            rows.push(row);
        }
        Some(rows)
    } else {
        None
    };
    let paired = pair_admitted_surface_poles(pole_rows, weight_rows);
    let construction = paired.and_then(|poles| {
        NurbsSurface::new(
            NurbsSurfaceAxis::new(u_degree, u_knots, flags[3] == Some(1)),
            NurbsSurfaceAxis::new(v_degree, v_knots, flags[4] == Some(1)),
            poles,
            false,
        )
    });
    let mut surface = match construction {
        Ok(nurbs) => nurbs,
        Err(error) => {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("spline surface cardinalities are inconsistent: {error}"),
            );
            return Ok((losses, None));
        }
    };
    match extended_surface(&surface, [u_range.endpoints(), v_range.endpoints()]) {
        Ok(None) => {}
        Ok(Some(extended)) => {
            surface = extended;
            super::push_attributed_loss(
                &mut losses,
                entry,
                IgesLossCode::SplineDomainExtended,
                format_args!(
                    "a parameter range leaves its surface knot domain; the end spans are extended \
                     to the range"
                ),
            );
        }
        Err(axis) => {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("{axis} parameter range lies outside its knot domain"),
            );
            return Ok((losses, None));
        }
    }
    let mut u_periodic = surface.u_periodic();
    let mut v_periodic = surface.v_periodic();
    for (declared, fixed_axis, fixed_range, varying_range, direction) in [
        (
            flags[0] == Some(1),
            SurfaceParameterAxis::U,
            u_range.endpoints(),
            v_range.endpoints(),
            "U",
        ),
        (
            flags[1] == Some(1),
            SurfaceParameterAxis::V,
            v_range.endpoints(),
            u_range.endpoints(),
            "V",
        ),
    ] {
        let Some(actual) = surface_boundary_is_closed(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
            &surface,
            fixed_axis,
            fixed_range,
            varying_range,
            global.minimum_resolution_mm(),
        )?
        else {
            super::push_attributed_loss(
            &mut losses,
            entry,
            crate::loss::IgesLossCode::SplineClaimRecovered,
            format_args!("{direction}-closed surface consistency claim could not be checked; retained the serialized carrier"),
        );
            continue;
        };
        if actual != declared {
            super::push_attributed_loss(
                &mut losses,
                entry,
                crate::loss::IgesLossCode::SplineClaimRecovered,
                format_args!("{direction}-closed surface flag disagrees with boundary curves"),
            );
        }
        if declared && actual {
            match fixed_axis {
                SurfaceParameterAxis::U
                    if !u_periodic
                        && clamped_seam_is_c1_continuous(&surface, fixed_axis, fixed_range) =>
                {
                    u_periodic = true;
                }
                SurfaceParameterAxis::V
                    if !v_periodic
                        && clamped_seam_is_c1_continuous(&surface, fixed_axis, fixed_range) =>
                {
                    v_periodic = true;
                }
                _ => {}
            }
        }
    }
    surface = promote_nurbs_periodic_axes(surface, u_periodic, v_periodic);
    let surface_id = crate::ids::surface(&crate::ids::Stem::directory(entry.sequence));

    ctx.charge_entities(1, "iges_geometry_surfaces")?;
    let surface = Surface {
        source_object: Some(source_object(entry)?),
        ..Surface::new(
            surface_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
        )
    };
    let [u_lower, u_upper] = u_range.finite_endpoints();
    let [v_lower, v_upper] = v_range.finite_endpoints();

    ctx.charge_entities(1, "iges_geometry_surfaces")?;
    let procedural = ProceduralSurface::new(
        crate::ids::procedural_surface(&crate::ids::Stem::directory(entry.sequence)),
        ProceduralSurfaceDefinition::Exact(
            cadmpeg_ir::geometry::surface_payloads::ExactSurfacePayload::from_intervals(
                u_range, v_range,
            ),
        ),
        Some(RecordBounds::from_finite([
            u_lower, u_upper, v_lower, v_upper,
        ])),
    );
    Ok((
        losses,
        Some(StagedType128 {
            sequence: entry.sequence,
            surface_id,
            surface,
            procedural,
        }),
    ))
}

pub(super) fn project(
    ir: &mut CadIr,
    directory: &[DirectoryEntry],
    parameters: &[ParameterRecord],
    global: &ProjectedGlobal,
    ctx: &DecodeContext<'_>,
    sequences: &mut super::geometry::SourceSequences,
) -> Result<ProjectionOutcome, CodecError> {
    let mut procedural_admission = cadmpeg_ir::brep::procedural::ProceduralIndex::new(&ir.geometry);

    let records = crate::parameter::by_directory(parameters);
    let entries = crate::directory::seq_index(directory);

    let composite_index = if directory
        .iter()
        .any(|entry| matches!(entry.entity_type, 118 | 120 | 122))
    {
        CompositeIndex::from_ir(ir)
    } else {
        CompositeIndex::default()
    };
    let mut decoded = BTreeSet::new();
    let mut losses = Vec::new();

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 108 && matches!(entry.form, -1..=1))
    {
        let factor = global.length_factor_mm();
        let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
            continue;
        };
        let Some([a, b, c, d]) = super::record_numbers(
            record,
            1,
            entry,
            super::LossDomain::Geometry,
            &mut losses,
            "plane coefficients are not numeric",
        ) else {
            continue;
        };
        let [Some(a), Some(b), Some(c), Some(d)] = [a, b, c, d].map(FiniteReal::new) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("plane coefficients are not finite"),
            );
            continue;
        };
        let finite_coefficients = [a, b, c, d];
        let [a, b, c, d] = finite_coefficients.map(FiniteReal::get);
        let Some(boundary) = record.integer(5) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("plane boundary pointer is not an integer"),
            );
            continue;
        };
        let boundary_pointer = stated_sequence(boundary);
        let boundary_sequence = boundary_pointer.filter(|sequence| entries.contains_key(*sequence));
        if (entry.form == 0 && boundary != 0) || (entry.form != 0 && boundary_sequence.is_none()) {
            super::push_geometry_loss_needing(&mut losses, entry, boundary_pointer.filter(|_| entry.form != 0), Cause::Unreadable, format_args!("plane form and boundary pointer are inconsistent or the boundary target is missing"));
            continue;
        }
        let local_normal = Vector3::new(a, b, c);
        let normal_squared = a * a + b * b + c * c;
        if !normal_squared.is_finite() || normal_squared <= 0.0 {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("plane normal is degenerate"),
            );
            continue;
        }
        let Some(local_normal_unit) = UnitVector3::normalized_by_reciprocal(local_normal) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("plane normal cannot be normalized"),
            );
            continue;
        };
        let local_u = local_normal_unit.derived_reference();
        let local_v = local_normal_unit.as_raw().cross(*local_u.as_raw());
        let local_origin = Point3::new(
            a * d / normal_squared * factor,
            b * d / normal_squared * factor,
            c * d / normal_squared * factor,
        );
        let Some(transform) =
            super::require_geometry_transform(entry, &entries, &records, global, ctx, &mut losses)?
        else {
            continue;
        };
        let Some(u_axis) = transform
            .apply_vector(*local_u.as_raw())
            .and_then(|axis| UnitVector3::normalized_by_reciprocal(axis.get()))
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("plane placement collapses its u direction"),
            );
            continue;
        };
        let Some(v_axis) = transform
            .apply_vector(local_v)
            .and_then(|axis| UnitVector3::normalized_by_reciprocal(axis.get()))
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("plane placement collapses its v direction"),
            );
            continue;
        };
        let Some(normal) =
            UnitVector3::normalized_by_reciprocal(u_axis.as_raw().cross(*v_axis.as_raw()))
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("plane placement collapses its normal"),
            );
            continue;
        };
        let Some(origin) = transform.apply_point(local_origin) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("plane placement produces a non-finite origin"),
            );
            continue;
        };
        let frame = OrthonormalFrame3::from_units(normal, u_axis).ok_or_else(|| {
            CodecError::malformed("PlaneSurface.normal/u_axis must form an orthonormal frame")
        })?;
        sequences.record_surface(
            &crate::ids::surface(&crate::ids::Stem::directory(entry.sequence)),
            entry.sequence,
        );

        ctx.charge_entities(1, "iges_geometry_surfaces")?;
        ir.geometry.surfaces.push(Surface {
            source_object: Some(source_object(entry)?),
            ..Surface::new(
                crate::ids::surface(&crate::ids::Stem::directory(entry.sequence)),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::new(origin, frame),
                )),
            )
        });
        decoded.insert(entry.sequence);
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 118 && matches!(entry.form, 0 | 1))
    {
        let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
            continue;
        };
        let Some(first_sequence) = super::pointer(record, 1) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("first rail pointer is invalid"),
            );
            continue;
        };
        let Some(second_sequence) = super::pointer(record, 2) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("second rail pointer is invalid"),
            );
            continue;
        };
        let Some(direction_flag) = record.integer(3).filter(|value| matches!(value, 0 | 1)) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("ruled-surface direction flag is not 0 or 1"),
            );
            continue;
        };
        let developable_claim = record.integer(4).filter(|value| matches!(value, 0 | 1));
        let Some(transform) =
            super::require_geometry_transform(entry, &entries, &records, global, ctx, &mut losses)?
        else {
            continue;
        };
        let [first_sequence, second_sequence] = [first_sequence, second_sequence].map(|rail| {
            curve_carrier_sequence(rail, &entries, &records, ModelCurve).unwrap_or(rail)
        });
        let first_id = crate::ids::curve(&crate::ids::Stem::directory(first_sequence));
        let first_curve = composite_index.curve_by_id(ir, &first_id);
        let second_id = crate::ids::curve(&crate::ids::Stem::directory(second_sequence));
        let second_curve = composite_index.curve_by_id(ir, &second_id);
        let missing_rail = match (first_curve, second_curve) {
            (None, _) => Some(first_sequence),
            (_, None) => Some(second_sequence),
            _ => None,
        };
        let rail_tolerance = Some(global.minimum_resolution_mm());
        let rails = (
            match first_curve {
                Some(curve) => bounded_nurbs_for_curve(
                    ir,
                    &curve.id,
                    rail_tolerance,
                    ctx,
                    Some(&composite_index),
                ),
                None => Ok(None),
            },
            match second_curve {
                Some(curve) => bounded_nurbs_for_curve(
                    ir,
                    &curve.id,
                    rail_tolerance,
                    ctx,
                    Some(&composite_index),
                ),
                None => Ok(None),
            },
        );
        let rails = match rails {
            (Ok(first), Ok(second)) => (first, second),
            (Err(error), _) | (_, Err(error)) => {
                let error = error.non_resource()?;
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("a rail curve states no NURBS carrier: {error}"),
                );
                continue;
            }
        };
        let (Some((mut first, first_interval)), Some((mut second, second_interval))) = rails else {
            super::push_geometry_loss_needing(
                &mut losses,
                entry,
                missing_rail,
                Cause::Undecoded,
                format_args!("rail curves do not have bounded polynomial or NURBS carriers"),
            );
            continue;
        };
        let rail_parameters_are_stated = entry.form == 1
            || equal_arc_length_parameterization(
                ir,
                [first_sequence, second_sequence],
                first_interval,
                second_interval,
                &records,
                global,
            )?;
        let mut second_interval = second_interval;
        if direction_flag == 1 {
            (second, second_interval) = match reverse_nurbs(second, second_interval) {
                Ok(reversed) => reversed,
                Err(error) => {
                    let error = error.non_resource()?;
                    super::push_geometry_loss(
                        &mut losses,
                        entry,
                        Cause::Undecoded,
                        format_args!("the second rail does not reverse: {error}"),
                    );
                    continue;
                }
            };
        }
        if !rail_parameters_are_stated
            && !rails_are_translates(&first, &second, global.minimum_resolution_mm())
        {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!(
                    "equal-arc-length ruled projection has no exact normalized arc-length carrier"
                ),
            );
            continue;
        }
        if entry.transform != 0
            && (first
                .try_map_control_points(|_, point| transform.apply_point(point.get()).ok_or(()))
                .is_err()
                || second
                    .try_map_control_points(|_, point| transform.apply_point(point.get()).ok_or(()))
                    .is_err())
        {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("ruled-surface placement produces a non-finite rail"),
            );
            continue;
        }
        let surface = match NurbsSurface::ruled(&first, &second, [0.0, 1.0]) {
            Ok(surface) => surface,
            Err(error) => {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("ruled rails state no NURBS carrier: {error}"),
                );
                continue;
            }
        };
        let first_id = if entry.transform != 0 {
            let placed = SolvedCurveGeometry::Nurbs(first);
            push_derived_curve(ir, sequences, ctx, entry, Word::PlacedFirstRail, placed)?
        } else {
            first_id
        };
        let second_id = if entry.transform != 0 {
            let placed = SolvedCurveGeometry::Nurbs(second);
            push_derived_curve(ir, sequences, ctx, entry, Word::PlacedSecondRail, placed)?
        } else if direction_flag == 1 {
            let reversed = SolvedCurveGeometry::Nurbs(second);
            push_derived_curve(ir, sequences, ctx, entry, Word::ReversedRail, reversed)?
        } else {
            second_id
        };
        let surface_id = crate::ids::surface(&crate::ids::Stem::directory(entry.sequence));
        sequences.record_surface(&surface_id, entry.sequence);

        ctx.charge_entities(1, "iges_geometry_surfaces")?;
        ir.geometry.surfaces.push(Surface {
            source_object: Some(source_object(entry)?),
            ..Surface::new(
                surface_id.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
            )
        });

        ctx.charge_entities(1, "iges_geometry_surfaces")?;
        let _attached = procedural_admission.add(
            &mut ir.geometry,
            &surface_id,
            ProceduralSurface::new(
                crate::ids::procedural_surface(&crate::ids::Stem::directory(entry.sequence)),
                ProceduralSurfaceDefinition::Ruled {
                    first: first_id,
                    second: second_id,
                    cache: None,
                },
                rail_parameters_are_stated
                    .then(|| {
                        RecordBounds::try_new([
                            Some(first_interval[0]),
                            Some(first_interval[1]),
                            Some(second_interval[0]),
                            Some(second_interval[1]),
                        ])
                    })
                    .transpose()
                    .map_err(cadmpeg_core::CodecError::malformed)?,
            ),
        )?;
        let developability = match developable_claim {
            Some(0) => None,
            Some(_) => Some((
                IgesLossCode::RuledDevelopabilityNotTransferred,
                "Type 118 developability is retained only in the native entity record",
            )),
            None => Some((
                IgesLossCode::RuledDevelopabilityRecovered,
                "Type 118 developability claim is unusable; retained the surface defined by its readable rails and direction",
            )),
        };
        if let Some((code, message)) = developability {
            super::push_attributed_loss(&mut losses, entry, code, format_args!("{message}"));
        }
        decoded.insert(entry.sequence);
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 122 && entry.form == 0)
    {
        let factor = global.length_factor_mm();
        let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
            continue;
        };
        let Some(directrix_sequence) = super::pointer(record, 1) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("directrix pointer is invalid"),
            );
            continue;
        };
        let Some(directrix_entry) = entries.get(directrix_sequence).copied() else {
            super::push_geometry_loss_needing(
                &mut losses,
                entry,
                Some(directrix_sequence),
                Cause::Undecoded,
                format_args!("directrix entity is missing"),
            );
            continue;
        };
        if !tabulated_directrix_type_allowed(
            directrix_entry.entity_type,
            directrix_entry.form,
            global.global_table(),
        ) {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("directrix entity is outside the effective specification family"),
            );
            continue;
        }
        let Some([x, y, z]) = super::record_numbers(
            record,
            2,
            entry,
            super::LossDomain::Geometry,
            &mut losses,
            "generatrix endpoint is not numeric",
        ) else {
            continue;
        };
        let Some(transform) =
            super::require_geometry_transform(entry, &entries, &records, global, ctx, &mut losses)?
        else {
            continue;
        };
        let Some(directrix_id) =
            curve_carrier_id(directrix_sequence, &entries, &records, ModelCurve)
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("directrix model-space carrier pointer is invalid"),
            );
            continue;
        };
        let directrix_carrier =
            match bounded_nurbs_for_curve(ir, &directrix_id, None, ctx, Some(&composite_index)) {
                Ok(carrier) => carrier,
                Err(error) => {
                    let error = error.non_resource()?;
                    super::push_geometry_loss(
                        &mut losses,
                        entry,
                        Cause::Undecoded,
                        format_args!("the directrix states no NURBS carrier: {error}"),
                    );
                    continue;
                }
            };
        let Some((directrix, cached_interval)) = directrix_carrier else {
            let Some((directrix_geometry, carrier_interval)) = bounded_evaluable_curve(
                ir,
                &directrix_id,
                global.minimum_resolution_mm(),
                &composite_index,
                ctx,
            )?
            else {
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    composite_index
                        .curve_by_id(ir, &directrix_id)
                        .is_none()
                        .then(|| {
                            curve_carrier_sequence(
                                directrix_sequence,
                                &entries,
                                &records,
                                ModelCurve,
                            )
                        })
                        .flatten(),
                    Cause::Undecoded,
                    format_args!(
                        "directrix has no bounded polynomial, NURBS, or exact evaluable carrier"
                    ),
                );
                continue;
            };
            let Some(directrix_solved) = directrix_geometry.solved() else {
                continue;
            };
            let source_interval = source_parameter_interval(directrix_geometry, carrier_interval);
            let Some(start) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::curve_point(ctx, directrix_geometry, carrier_interval[0]),
            )?)?
            else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("directrix start cannot be evaluated"),
                );
                continue;
            };
            let Some(start) = transform.apply_point(start.get()) else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("placement produces a non-finite point"),
                );
                continue;
            };
            let generatrix_end = Point3::new(x * factor, y * factor, z * factor);
            let (target, direction) = match tabulated_direction(start, generatrix_end, transform) {
                Ok(generatrix) => generatrix,
                Err((cause, message)) => {
                    super::push_geometry_loss(&mut losses, entry, cause, format_args!("{message}"));
                    continue;
                }
            };
            let placed_solved = (entry.transform != 0).then(|| directrix_solved.clone());
            let procedural_directrix = if let Some(placed_solved) = placed_solved {
                let placed = place_curve(placed_solved, transform)?;
                push_derived_curve(ir, sequences, ctx, entry, Word::PlacedDirectrix, placed)?
            } else {
                directrix_id
            };
            let (surface_id, procedural_id) = push_procedural_surface(ir, sequences, ctx, entry)?;
            let parameter_interval =
                IncreasingParameterInterval::new(source_interval).ok_or_else(|| {
                    CodecError::malformed(
                        cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
                            "Extrusion.parameter_interval must be finite and strictly increasing",
                        ),
                    )
                })?;
            let bounds = RecordBounds::try_new([
                Some(carrier_interval[0]),
                Some(carrier_interval[1]),
                None,
                None,
            ])
            .map_err(|_| {
                CodecError::malformed(
                    cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
                        "record bounds must be finite",
                    ),
                )
            })?;

            ctx.charge_entities(1, "iges_geometry_surfaces")?;
            let _attached = procedural_admission.add(&mut ir.geometry, &surface_id, ProceduralSurface::new(
                    procedural_id,
                    ProceduralSurfaceDefinition::Extrusion(
                        cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::legacy(
                            procedural_directrix,
                            Some(parameter_interval),
                            direction,
                            Some(target),
                            None,
                        ),
                    ),
                    Some(bounds),
                ))?;
            decoded.insert(entry.sequence);
            continue;
        };
        let carrier_interval = bounded_parameter_range_for_curve(
            ir,
            &directrix_id,
            global.minimum_resolution_mm(),
            Some(&composite_index),
            ctx,
        )?
        .unwrap_or(cached_interval);
        let source_interval = curve_geometry(ir, &directrix_id)
            .map_or(cached_interval, |geometry| {
                source_parameter_interval(geometry, cached_interval)
            });
        let mut directrix = directrix;
        let placed_directrix = if entry.transform == 0 {
            directrix
        } else {
            match directrix
                .try_map_control_points(|_, point| transform.apply_point(point.get()).ok_or(()))
            {
                Ok(()) => directrix,
                Err(()) => {
                    super::push_geometry_loss(
                        &mut losses,
                        entry,
                        Cause::Undecoded,
                        format_args!("placement produces non-finite directrix poles"),
                    );
                    continue;
                }
            }
        };
        let Some(start) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::nurbs_curve_point_at(
                ctx,
                &placed_directrix,
                cached_interval[0],
            ),
        )?)?
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("directrix start cannot be evaluated"),
            );
            continue;
        };
        let generatrix_end = Point3::new(x * factor, y * factor, z * factor);
        let (target, direction) = match tabulated_direction(start, generatrix_end, transform) {
            Ok(generatrix) => generatrix,
            Err((cause, message)) => {
                super::push_geometry_loss(&mut losses, entry, cause, format_args!("{message}"));
                continue;
            }
        };
        let Ok(_) = u32::try_from(placed_directrix.pole_count()) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("directrix pole count exceeds u32"),
            );
            continue;
        };
        let surface_id = crate::ids::surface(&crate::ids::Stem::directory(entry.sequence));
        let construction = NurbsSurface::extruded(&placed_directrix, direction.get(), [0.0, 1.0]);
        let surface = match construction {
            Ok(nurbs) => nurbs,
            Err(error) => {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!(
                        "tabulated-cylinder carrier cardinalities are inconsistent: {error}"
                    ),
                );
                continue;
            }
        };
        let procedural_directrix = if entry.transform == 0 {
            directrix_id
        } else {
            let placed = SolvedCurveGeometry::Nurbs(placed_directrix);
            push_derived_curve(ir, sequences, ctx, entry, Word::PlacedDirectrix, placed)?
        };
        sequences.record_surface(&surface_id, entry.sequence);

        ctx.charge_entities(1, "iges_geometry_surfaces")?;
        ir.geometry.surfaces.push(Surface {
            source_object: Some(source_object(entry)?),
            ..Surface::new(
                surface_id.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
            )
        });
        let parameter_interval =
            IncreasingParameterInterval::new(source_interval).ok_or_else(|| {
                CodecError::malformed(
                    cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
                        "Extrusion.parameter_interval must be finite and strictly increasing",
                    ),
                )
            })?;
        let directrix_bounds = if entry.transform == 0 {
            carrier_interval
        } else {
            cached_interval
        };
        let bounds = RecordBounds::try_new([
            Some(directrix_bounds[0]),
            Some(directrix_bounds[1]),
            None,
            None,
        ])
        .map_err(|_| {
            CodecError::malformed(
                cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
                    "record bounds must be finite",
                ),
            )
        })?;

        ctx.charge_entities(1, "iges_geometry_surfaces")?;
        let _attached = procedural_admission.add(
            &mut ir.geometry,
            &surface_id,
            ProceduralSurface::new(
                crate::ids::procedural_surface(&crate::ids::Stem::directory(entry.sequence)),
                ProceduralSurfaceDefinition::Extrusion(
                    cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::legacy(
                        procedural_directrix,
                        Some(parameter_interval),
                        direction,
                        Some(target),
                        None,
                    ),
                ),
                Some(bounds),
            ),
        )?;
        decoded.insert(entry.sequence);
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 120 && entry.form == 0)
    {
        let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
            continue;
        };
        let Some(axis_sequence) = super::pointer(record, 1) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("revolution axis pointer is invalid"),
            );
            continue;
        };
        let Some(generatrix_sequence) = super::pointer(record, 2) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("revolution generatrix pointer is invalid"),
            );
            continue;
        };
        let Some([start_angle, end_angle]) = super::record_numbers(
            record,
            3,
            entry,
            super::LossDomain::Geometry,
            &mut losses,
            "revolution angles are not numeric",
        ) else {
            continue;
        };
        let Some(turn) = revolution_turn([start_angle, end_angle]) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("revolution angular interval is not in (0, 2*pi]"),
            );
            continue;
        };
        let Some(transform) =
            super::require_geometry_transform(entry, &entries, &records, global, ctx, &mut losses)?
        else {
            continue;
        };
        let axis_id = crate::ids::curve(&crate::ids::Stem::directory(axis_sequence));
        let Some(axis_curve) = composite_index.curve_by_id(ir, &axis_id) else {
            super::push_geometry_loss_needing(
                &mut losses,
                entry,
                Some(axis_sequence),
                Cause::Undecoded,
                format_args!("revolution axis carrier is missing"),
            );
            continue;
        };
        let Some(SolvedCurveGeometry::Line(line_curve)) = axis_curve.geometry.solved() else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("revolution axis is not a Line Entity carrier"),
            );
            continue;
        };
        let admitted_axis = (line_curve.origin(), line_curve.direction());
        let axis_origin = admitted_axis.0.get();
        let Some(generatrix_id) =
            curve_carrier_id(generatrix_sequence, &entries, &records, ModelCurve)
        else {
            super::push_geometry_loss_needing(
                &mut losses,
                entry,
                (!entries.contains_key(generatrix_sequence)).then_some(generatrix_sequence),
                Cause::Unreadable,
                format_args!("revolution model-space carrier pointer is invalid"),
            );
            continue;
        };
        let generatrix_carrier =
            match bounded_nurbs_for_curve(ir, &generatrix_id, None, ctx, Some(&composite_index)) {
                Ok(carrier) => carrier,
                Err(error) => {
                    let error = error.non_resource()?;
                    super::push_geometry_loss(
                        &mut losses,
                        entry,
                        Cause::Undecoded,
                        format_args!("the generatrix states no NURBS carrier: {error}"),
                    );
                    continue;
                }
            };
        let Some((generatrix, cached_interval)) = generatrix_carrier else {
            let Some((directrix_geometry, carrier_interval)) = bounded_evaluable_curve(
                ir,
                &generatrix_id,
                global.minimum_resolution_mm(),
                &composite_index,
                ctx,
            )?
            else {
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    composite_index
                        .curve_by_id(ir, &generatrix_id)
                        .is_none()
                        .then(|| {
                            curve_carrier_sequence(
                                generatrix_sequence,
                                &entries,
                                &records,
                                ModelCurve,
                            )
                        })
                        .flatten(),
                    Cause::Undecoded,
                    format_args!(
                        "generatrix has no bounded polynomial, NURBS, or exact evaluable carrier"
                    ),
                );
                continue;
            };
            let Some(directrix_solved) = directrix_geometry.solved() else {
                continue;
            };
            let source_interval = source_parameter_interval(directrix_geometry, carrier_interval);
            let mut procedural_directrix = generatrix_id.clone();
            let mut procedural_axis = admitted_axis;
            let placed_solved = (entry.transform != 0).then(|| directrix_solved.clone());
            if let Some(placed_solved) = placed_solved {
                let Some(orientation) = similarity_orientation(transform) else {
                    super::push_geometry_loss(
                        &mut losses,
                        entry,
                        Cause::Undecoded,
                        format_args!(
                            "placement cannot preserve the exact revolution parameterization"
                        ),
                    );
                    continue;
                };
                procedural_axis =
                    match placed_revolution_axis(transform, admitted_axis, orientation) {
                        Ok(axis) => axis,
                        Err(message) => {
                            super::push_geometry_loss(
                                &mut losses,
                                entry,
                                Cause::Undecoded,
                                format_args!("{message}"),
                            );
                            continue;
                        }
                    };
                let placed = place_curve(placed_solved, transform)?;
                procedural_directrix =
                    push_derived_curve(ir, sequences, ctx, entry, Word::PlacedGeneratrix, placed)?;
            }
            let (surface_id, procedural_id) = push_procedural_surface(ir, sequences, ctx, entry)?;

            ctx.charge_entities(1, "iges_geometry_surfaces")?;
            let _attached = procedural_admission.add(
                &mut ir.geometry,
                &surface_id,
                cadmpeg_ir::geometry::surface_payloads::RevolutionSurfaceConstruction::try_new(
                    procedural_directrix,
                    procedural_axis,
                    [start_angle, end_angle],
                    None,
                    Some(source_interval),
                    false,
                    None,
                )
                .and_then(|admitted_payload| {
                    Ok(ProceduralSurface::new(
                        procedural_id,
                        ProceduralSurfaceDefinition::Revolution(admitted_payload),
                        Some(
                            RecordBounds::try_new([
                                Some(carrier_interval[0]),
                                Some(carrier_interval[1]),
                                None,
                                None,
                            ])
                            .map_err(|_| {
                                cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
                                    "record bounds must be finite",
                                )
                            })?,
                        ),
                    ))
                })
                .map_err(cadmpeg_core::CodecError::malformed)?,
            )?;
            decoded.insert(entry.sequence);
            continue;
        };
        let carrier_interval = bounded_parameter_range_for_curve(
            ir,
            &generatrix_id,
            global.minimum_resolution_mm(),
            Some(&composite_index),
            ctx,
        )?
        .unwrap_or(cached_interval);
        let source_interval = curve_geometry(ir, &generatrix_id)
            .map_or(cached_interval, |geometry| {
                source_parameter_interval(geometry, cached_interval)
            });
        let generatrix_count = generatrix.pole_count();
        let Ok(_) = u32::try_from(generatrix_count) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("generatrix pole count exceeds u32"),
            );
            continue;
        };
        if revolution_pole_count_exceeds_limit(generatrix_count, turn.poles().count()) {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("revolution pole count exceeds {MAX_SURFACE_POLES}"),
            );
            continue;
        }
        let surface_id = crate::ids::surface(&crate::ids::Stem::directory(entry.sequence));
        let mut construction = NurbsSurface::revolved(
            &generatrix,
            axis_origin,
            admitted_axis.1,
            turn,
            super::curve_conversion::angularly_equal(
                end_angle - start_angle,
                std::f64::consts::TAU,
            ),
        );
        if let (Ok(surface), true) = (&mut construction, entry.transform != 0) {
            if surface
                .try_map_control_points(|_, point| transform.apply_point(point.get()).ok_or(()))
                .is_err()
            {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("placement produces a non-finite revolution pole"),
                );
                continue;
            }
        }
        let mut surface = match construction {
            Ok(nurbs) => nurbs,
            Err(error) => {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!(
                        "surface-of-revolution carrier cardinalities are inconsistent: {error}"
                    ),
                );
                continue;
            }
        };
        // A full revolution whose serialized angles carry decimal roundoff short
        // of 2*pi (beyond ANGULAR_TOLERANCE) still closes smoothly as a periodic
        // surface when its seam isocurves coincide within Global minimum
        // resolution and match C1 derivatives across the seam.
        if !surface.v_periodic() {
            if let [Some(u_domain), Some(v_domain)] = super::trimming::knot_domains(&surface) {
                if surface_boundary_is_closed(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
                    &surface,
                    SurfaceParameterAxis::V,
                    v_domain,
                    u_domain,
                    global.minimum_resolution_mm(),
                )? == Some(true)
                    && clamped_seam_is_c1_continuous(&surface, SurfaceParameterAxis::V, v_domain)
                {
                    let u_periodic = surface.u_periodic();
                    surface = promote_nurbs_periodic_axes(surface, u_periodic, true);
                }
            }
        }
        // A placement that is no similarity keeps the poles and states no
        // construction.
        let placed = if entry.transform == 0 {
            Ok(Some((admitted_axis, None)))
        } else if let Some(orientation) = similarity_orientation(transform) {
            placed_revolution_axis(transform, admitted_axis, orientation).and_then(|axis| {
                let mut placed_generatrix = generatrix;
                placed_generatrix
                    .try_map_control_points(|_, point| {
                        transform
                            .apply_point(point.get())
                            .ok_or("placement produces non-finite generatrix poles")
                    })
                    .map(|()| Some((axis, Some(placed_generatrix))))
            })
        } else {
            Ok(None)
        };
        let placed = match placed {
            Ok(placed) => placed,
            Err(message) => {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("{message}"),
                );
                continue;
            }
        };
        sequences.record_surface(&surface_id, entry.sequence);

        ctx.charge_entities(1, "iges_geometry_surfaces")?;
        ir.geometry.surfaces.push(Surface {
            source_object: Some(source_object(entry)?),
            ..Surface::new(
                surface_id.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
            )
        });
        if let Some((procedural_axis, placed_generatrix)) = placed {
            let directrix_bounds = if placed_generatrix.is_some() {
                cached_interval
            } else {
                carrier_interval
            };
            let procedural_directrix = if let Some(placed_generatrix) = placed_generatrix {
                let placed = SolvedCurveGeometry::Nurbs(placed_generatrix);
                push_derived_curve(ir, sequences, ctx, entry, Word::PlacedGeneratrix, placed)?
            } else {
                generatrix_id
            };
            ctx.charge_entities(1, "iges_geometry_surfaces")?;
            let (admitted_payload, bounds) =
                cadmpeg_ir::geometry::surface_payloads::RevolutionSurfaceConstruction::try_new(
                    procedural_directrix,
                    procedural_axis,
                    [start_angle, end_angle],
                    None,
                    Some(source_interval),
                    false,
                    None,
                )
                .and_then(|admitted_payload| {
                    RecordBounds::try_new([
                        Some(directrix_bounds[0]),
                        Some(directrix_bounds[1]),
                        None,
                        None,
                    ])
                    .map_err(|_| {
                        cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
                            "record bounds must be finite",
                        )
                    })
                    .map(|bounds| (admitted_payload, bounds))
                })
                .map_err(cadmpeg_core::CodecError::malformed)?;
            let procedural = ProceduralSurface::new(
                crate::ids::procedural_surface(&crate::ids::Stem::directory(entry.sequence)),
                ProceduralSurfaceDefinition::Revolution(admitted_payload),
                Some(bounds),
            );
            let _attached = procedural_admission.add(&mut ir.geometry, &surface_id, procedural)?;
        }
        decoded.insert(entry.sequence);
    }

    let type128_entries: Vec<&DirectoryEntry> = directory
        .iter()
        .filter(|entry| entry.entity_type == 128 && (0..=9).contains(&entry.form))
        .collect();
    let mut commit_type128 =
        |entry_losses: Vec<LossNote>, staged: Option<StagedType128>| -> Result<(), CodecError> {
            losses.extend(entry_losses);
            if let Some(staged) = staged {
                sequences.record_surface(&staged.surface_id, staged.sequence);
                ir.geometry.surfaces.push(staged.surface);
                let _attached = procedural_admission.add(
                    &mut ir.geometry,
                    &staged.surface_id,
                    staged.procedural,
                )?;
                decoded.insert(staged.sequence);
            }
            Ok(())
        };
    let staged = ctx.try_map_chunks(&type128_entries, TYPE128_CHUNK, |ctx, entry| {
        stage_type128_entry(entry, &entries, &records, global, ctx)
    })?;
    for (entry_losses, staged) in staged {
        commit_type128(entry_losses, staged)?;
    }

    for level in offset_levels(directory, &records)?.into_values() {
        let index = ModelIndex::new_model_only(ir);
        let mut staged = Vec::new();
        for entry in level {
            let factor = global.length_factor_mm();
            let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
                continue;
            };
            let Some([x, y, z]) = super::record_numbers(
                record,
                1,
                entry,
                super::LossDomain::Geometry,
                &mut losses,
                "offset indicator is not numeric",
            ) else {
                continue;
            };
            let indicator = Vector3::new(x, y, z);
            let Some(distance) = record
                .number(4)
                .filter(|value| value.is_finite() && *value != 0.0)
            else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("offset distance is zero or non-finite"),
                );
                continue;
            };
            let Some(support_sequence) = super::pointer(record, 5) else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("offset support pointer is invalid"),
                );
                continue;
            };
            let Some(transform) = super::require_geometry_transform(
                entry,
                &entries,
                &records,
                global,
                ctx,
                &mut losses,
            )?
            else {
                continue;
            };
            let support_id = crate::ids::surface(&crate::ids::Stem::directory(support_sequence));
            let Some(support) =
                index.surfaces(support_id.as_str(), cadmpeg_ir::index::StandardIndex)
            else {
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    Some(support_sequence),
                    Cause::Undecoded,
                    format_args!("offset support surface is missing"),
                );
                continue;
            };
            let Some(normal) = indicator_normal(&index, &support_id, ctx)? else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!(
                        "support normal cannot be evaluated at the offset-indicator parameters"
                    ),
                );
                continue;
            };
            let stated_side = indicator_orientation(record, indicator, normal, global);
            let orientation = stated_side.unwrap_or_else(|| likely_side(indicator, normal));
            let Some(signed_distance) = FiniteReal::new(distance * factor * orientation) else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("length unit produces a non-finite offset distance"),
                );
                continue;
            };
            let mut offset_support = support_id;
            let mut offset_distance = signed_distance;
            let mut offset_bounds = None;
            let mut placed_support = None;
            if transform != cadmpeg_ir::transform::Transform::identity() {
                let Some(placed) =
                    placed_offset_support(&index, support, transform, signed_distance, ctx)?
                else {
                    super::push_geometry_loss(
                        &mut losses,
                        entry,
                        Cause::Undecoded,
                        format_args!("the offset support has no exact placed carrier"),
                    );
                    continue;
                };
                offset_support = crate::ids::surface(
                    &crate::ids::Stem::directory(entry.sequence).tail(Word::PlacedSource),
                );
                offset_distance = placed.distance;
                offset_bounds = placed.bounds;
                placed_support = Some(placed.geometry);
            }
            let construction =
                crate::ids::procedural_surface(&crate::ids::Stem::directory(entry.sequence));
            let solved = support.geometry.solved();
            let geometry = match solved
                .and_then(|solved| solved.analytic_offset(signed_distance.get()))
                .and_then(|offset| match placed_support {
                    Some(_) => placed_carrier(transform, &offset),
                    None => Some(offset),
                }) {
                Some(offset) => SurfaceGeometry::Solved(offset),
                None if matches!(
                    solved,
                    Some(
                        SolvedSurfaceGeometry::Plane(_)
                            | SolvedSurfaceGeometry::Cylinder(_)
                            | SolvedSurfaceGeometry::Sphere(_)
                            | SolvedSurfaceGeometry::Torus(_)
                    )
                ) =>
                {
                    super::push_geometry_loss(
                        &mut losses,
                        entry,
                        Cause::Undecoded,
                        format_args!("the offset distance collapses the analytic support surface"),
                    );
                    continue;
                }
                None => SurfaceGeometry::Procedural {
                    construction: construction.clone(),
                    cache: None,
                },
            };
            if stated_side.is_none() {
                sequences.record_assumed_offset_side(entry.sequence);
            }
            let surface_id = crate::ids::surface(&crate::ids::Stem::directory(entry.sequence));
            if let Some(geometry) = placed_support {
                sequences.record_surface(&offset_support, entry.sequence);

                ctx.charge_entities(1, "iges_geometry_surfaces")?;
                staged.push((
                    Surface {
                        source_object: Some(source_object(entry)?),
                        ..Surface::new(offset_support.clone(), SurfaceGeometry::Solved(geometry))
                    },
                    None,
                ));
            }
            sequences.record_surface(&surface_id, entry.sequence);

            ctx.charge_entities(1, "iges_geometry_surfaces")?;
            let surface = Surface {
                source_object: Some(source_object(entry)?),
                ..Surface::new(surface_id, geometry)
            };

            ctx.charge_entities(1, "iges_geometry_surfaces")?;
            let admitted_payload =
                cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                    offset_support,
                    offset_distance,
                );
            let procedural = ProceduralSurface::new(
                construction,
                ProceduralSurfaceDefinition::Offset(admitted_payload),
                offset_bounds,
            );
            staged.push((surface, Some(procedural)));
            decoded.insert(entry.sequence);
        }
        for (surface, procedural) in staged {
            let surface_id = surface.id.clone();
            ir.geometry.surfaces.push(surface);
            if let Some(procedural) = procedural {
                let _attached =
                    procedural_admission.add(&mut ir.geometry, &surface_id, procedural)?;
            }
        }
    }

    Ok(ProjectionOutcome { decoded, losses })
}

#[cfg(test)]
mod tests;
