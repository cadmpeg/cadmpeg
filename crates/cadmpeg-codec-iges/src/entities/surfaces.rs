// SPDX-License-Identifier: Apache-2.0
//! Analytic and free-form surface projection.

use super::composite::{
    bounded_parameter_range_for_curve, curve_carrier_id, curve_carrier_sequence, CompositeIndex,
};
use super::geometry::{
    declared_unit_vector, resolve_transform, source_object, unit_vector, DeclaredInterval,
    ProjectionOutcome,
};
use super::nurbs_controls::{
    bezier_blends, bezier_span_count, homogeneous_bezier_extraction, MAX_BEZIER_BLENDS,
};
use cadmpeg_ir::unknown::part::Cause;

use crate::directory::DirectoryEntry;
use crate::global::{GlobalTable, ProjectedGlobal, RealPrecision};
use crate::loss::IgesLossCode;
use crate::parameter::ParameterRecord;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::nurbs::bezier::{
    boundaries_within_resolution, positive_controls, HomogeneousBezierSpan,
};
use cadmpeg_ir::geometry::nurbs::{
    KnotVector, NurbsCurve, NurbsError, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis,
    SurfaceParameterAxis, WeightedPole3,
};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, RecordBounds, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    FiniteReal, NonNegativeLength, NonZeroLength, NonZeroReal, PositiveLength, PositiveReal,
};
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::units::{FiniteVector, OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet};

const EPS_SURFACES_SIMILARITY_ORIENTATION_E10: f64 = 1.0e-10;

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
    let [u_count, v_count] = [record.count(1), record.count(2)].map(|count| count?.checked_add(1));
    let [u_degree, v_degree] =
        [record.integer(3), record.integer(4)].map(|degree| usize::try_from(degree?).ok());
    let [Some(u_count), Some(v_count), Some(u_degree), Some(v_degree)] =
        [u_count, v_count, u_degree, v_degree]
    else {
        return None;
    };
    let u_knot_count = u_count.checked_add(u_degree)?.checked_add(1)?;
    let v_knot_count = v_count.checked_add(v_degree)?.checked_add(1)?;
    let pole_count = u_count.checked_mul(v_count)?;
    let pole_value_count = pole_count.checked_mul(3)?;
    let range_start = 10usize
        .checked_add(u_knot_count)?
        .checked_add(v_knot_count)?
        .checked_add(pole_count)?
        .checked_add(pole_value_count)?;
    let interval_at = |offset| {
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

fn tabulated_directrix_type_allowed(
    entity_type: i64,
    form: i64,
    global_table: GlobalTable,
) -> bool {
    if matches!(global_table, GlobalTable::V4_0) {
        return matches!(
            (entity_type, form),
            (100 | 102 | 110 | 112, 0) | (104, 0..=3) | (126, 0..=5)
        );
    }
    matches!(
        (entity_type, form),
        (100 | 102 | 110 | 112 | 130 | 142, 0) | (104, 0..=3) | (126, 0..=5)
    )
}

fn similarity_orientation(transform: cadmpeg_ir::transform::Transform) -> Option<f64> {
    let rows = transform.affine_rows();
    let scale = rows
        .iter()
        .flat_map(|row| &row[..3])
        .fold(0.0_f64, |scale, value| scale.max(value.abs()));
    if scale == 0.0 {
        return None;
    }
    let column = |index| {
        Vector3::new(
            rows[0][index] / scale,
            rows[1][index] / scale,
            rows[2][index] / scale,
        )
    };
    let [x, y, z] = [column(0), column(1), column(2)];
    let squared_scale = x.dot(x);
    if !squared_scale.is_finite() || squared_scale <= 0.0 {
        return None;
    }
    let tolerance = squared_scale * EPS_SURFACES_SIMILARITY_ORIENTATION_E10;
    if (y.dot(y) - squared_scale).abs() > tolerance
        || (z.dot(z) - squared_scale).abs() > tolerance
        || x.dot(y).abs() > tolerance
        || x.dot(z).abs() > tolerance
        || y.dot(z).abs() > tolerance
    {
        return None;
    }
    let determinant = x.dot(y.cross(z));
    let determinant_tolerance =
        squared_scale.sqrt() * squared_scale * EPS_SURFACES_SIMILARITY_ORIENTATION_E10;
    (determinant.is_finite() && determinant.abs() > determinant_tolerance)
        .then(|| determinant.signum())
}

fn bounded_nurbs(
    ir: &CadIr,
    curve_id: &CurveId,
    ctx: &DecodeContext<'_>,
    index: &CompositeIndex,
) -> Result<Option<(NurbsCurve, [f64; 2])>, super::composite::CompositeCurveError> {
    super::composite::bounded_nurbs_for_curve(ir, curve_id, ctx, Some(index))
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
            .zip(geometry.pole_rows().point_at(control_count - 1))
            .is_none_or(|(first, last)| {
                let distance = first.distance(last.get());
                !distance.is_finite() || distance <= 0.0
            })
    {
        return false;
    }

    let Some(k) = record.count(1) else {
        return false;
    };
    let Some(source_degree) = record
        .integer(2)
        .and_then(|value| usize::try_from(value).ok())
    else {
        return false;
    };
    if source_degree != degree || k.checked_add(1) != Some(control_count) {
        return false;
    }
    let Some(knot_count) = control_count
        .checked_add(degree)
        .and_then(|count| count.checked_add(1))
    else {
        return false;
    };
    let Some(weight_start) = 7usize.checked_add(knot_count) else {
        return false;
    };
    let Some(pole_start) = weight_start.checked_add(control_count) else {
        return false;
    };
    let precision = global.real_precision();
    let mut coordinate_values = [Vec::new(), Vec::new(), Vec::new()];
    let mut coordinate_uncertainties = [Vec::new(), Vec::new(), Vec::new()];
    for control_index in 0..control_count {
        for coordinate in 0..3 {
            let Some(index) = pole_start
                .checked_add(control_index * 3)
                .and_then(|index| index.checked_add(coordinate))
            else {
                return false;
            };
            let Some(value) = record.number(index) else {
                return false;
            };
            let uncertainty = record.number_uncertainty(index, value, precision);
            coordinate_values[coordinate].push(value);
            coordinate_uncertainties[coordinate].push(uncertainty);
        }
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
    // A normalized parameter is an arc-length parameter only for a constant-
    // speed carrier. The test is deliberately structural; numerical sampling
    // cannot prove the Form 0 correspondence.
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

/// `cadmpeg_ir::geometry::PlacedCurve::try_new` bounds the chain, so the walk
/// needs no depth of its own.
fn is_line_carrier(geometry: &SolvedCurveGeometry) -> bool {
    match geometry {
        SolvedCurveGeometry::Line(_) => true,
        SolvedCurveGeometry::Transformed(placed) => is_line_carrier(placed.basis()),
        _ => false,
    }
}

fn source_parameter_interval(geometry: &CurveGeometry, carrier_interval: [f64; 2]) -> [f64; 2] {
    if geometry.solved().is_some_and(is_line_carrier) {
        [0.0, 1.0]
    } else {
        carrier_interval
    }
}

fn curve_geometry<'a>(ir: &'a CadIr, curve_id: &CurveId) -> Option<&'a CurveGeometry> {
    ir.geometry
        .curves
        .iter()
        .find(|curve| curve.id == *curve_id)
        .map(|curve| &curve.geometry)
}

fn homogeneous_bezier_spans(
    curve: &NurbsCurve,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<HomogeneousBezierSpan>>, CodecError> {
    let Ok(degree) = usize::try_from(curve.degree()) else {
        return Ok(None);
    };
    let count = curve.pole_count();
    let weights = if curve.pole_rows().weight_at(0).is_some() {
        if (0..count).any(|index| {
            curve
                .pole_rows()
                .weight_at(index)
                .is_none_or(|weight| weight <= 0.0)
        }) {
            return Ok(None);
        }
        let mut weights = Vec::new();
        for index in 0..count {
            let weight = curve
                .pole_rows()
                .weight_at(index)
                .ok_or_else(|| CodecError::malformed("surface closure weight is missing"))?;
            weights.push(weight);
        }
        Some(weights)
    } else {
        None
    };
    let mut points = Vec::new();
    for index in 0..count {
        points.push(
            curve
                .pole_rows()
                .point_at(index)
                .ok_or_else(|| CodecError::malformed("surface closure pole is missing"))?,
        );
    }
    let Some(controls) = positive_controls(&points, weights.as_deref()) else {
        return Ok(None);
    };
    homogeneous_bezier_extraction(ctx, degree, curve.knots(), &controls)
}

fn bernstein_binomial(n: usize, k: usize) -> Option<f64> {
    if k > n {
        return None;
    }
    let k = k.min(n - k);
    let value = (1..=k).try_fold(1.0, |value, factor| {
        let numerator = cadmpeg_core::convert::f64_from_index(n - k + factor)?;
        let denominator = cadmpeg_core::convert::f64_from_index(factor)?;
        let value = value * numerator / denominator;
        value.is_finite().then_some(value)
    })?;
    Some(value)
}

/// `bernstein_binomial(n, k)` for every `k` in `0..=n`.
fn bernstein_binomial_row(n: usize) -> Vec<Option<f64>> {
    let mut row = Vec::new();
    row.extend((0..=n).map(|k| bernstein_binomial(n, k)));
    row
}

/// The Bézier spans of a rail inside its knot domain, counted from its knots.
fn rail_span_count(curve: &NurbsCurve, degree: usize) -> usize {
    let knots = curve.knots();
    knots
        .get(degree)
        .zip(knots.get(curve.pole_count()))
        .map_or(1, |(start, end)| bezier_span_count(knots, [*start, *end]))
}

/// One pole of the product of two Bézier polygons, with each polygon's
/// [`bernstein_binomial_row`] and the row of the product degree.
fn homogeneous_product_control(
    (vector_controls, vector_binomials): (&[[f64; 4]], &[Option<f64>]),
    (scalar_controls, scalar_binomials): (&[[f64; 4]], &[Option<f64>]),
    product_binomials: &[Option<f64>],
    index: usize,
) -> Option<[f64; 4]> {
    // For homogeneous rails C1=A/a and C2=B/b, the ruled blend is
    // ((1-v)A*b + v*B*a)/(a*b). Multiplying Bernstein polynomials gives the
    // exact u-direction poles without fitting the Euclidean curve.
    let vector_degree = vector_controls.len().checked_sub(1)?;
    let scalar_degree = scalar_controls.len().checked_sub(1)?;
    let degree = vector_degree.checked_add(scalar_degree)?;
    if vector_binomials.len() != vector_controls.len()
        || scalar_binomials.len() != scalar_controls.len()
        || product_binomials.len() != degree + 1
    {
        return None;
    }
    let denominator = (*product_binomials.get(index)?)?;
    let upper = index.min(vector_degree);
    let mut control = [0.0; 4];
    for (vector_index, vector_control) in vector_controls.iter().enumerate() {
        if vector_index > upper {
            break;
        }
        let Some(scalar_index) = index.checked_sub(vector_index) else {
            continue;
        };
        let Some(scalar_control) = scalar_controls.get(scalar_index) else {
            continue;
        };
        let coefficient =
            vector_binomials[vector_index]? * scalar_binomials[scalar_index]? / denominator;
        let scalar = scalar_control[3];
        for axis in 0..4 {
            control[axis] += coefficient * vector_control[axis] * scalar;
        }
    }
    control
        .iter()
        .all(|value| value.is_finite())
        .then_some(control)
}

fn span_fraction(value: f64, domain: [f64; 2]) -> Option<f64> {
    if !value.is_finite() || !domain.into_iter().all(f64::is_finite) || domain[0] >= domain[1] {
        return None;
    }
    let width = domain[1] - domain[0];
    let offset = value - domain[0];
    let fraction = if width.is_finite() && offset.is_finite() {
        offset / width
    } else {
        (0.5 * value - 0.5 * domain[0]) / (0.5 * domain[1] - 0.5 * domain[0])
    };
    fraction.is_finite().then_some(fraction)
}

fn split_homogeneous_bezier_span(
    span: &HomogeneousBezierSpan,
    cut: f64,
) -> Option<(HomogeneousBezierSpan, HomogeneousBezierSpan)> {
    if !cut.is_finite() || cut <= span.domain[0] || cut >= span.domain[1] {
        return None;
    }
    let parameter = span_fraction(cut, span.domain)?;
    if !parameter.is_finite() || parameter <= 0.0 || parameter >= 1.0 {
        return None;
    }
    // De Casteljau's levels, keeping only the level ends the halves use.
    let mut level = span.controls.clone();
    let mut left = Vec::new();
    let mut right = Vec::new();
    left.push(*level.first()?);
    right.push(*level.last()?);
    while level.len() > 1 {
        for index in 0..level.len() - 1 {
            let (first, second) = (level[index], level[index + 1]);
            level[index] = std::array::from_fn(|axis| {
                (1.0 - parameter) * first[axis] + parameter * second[axis]
            });
        }
        level.pop();
        if level.iter().flatten().any(|value| !value.is_finite()) {
            return None;
        }
        left.push(*level.first()?);
        right.push(*level.last()?);
    }
    right.reverse();
    Some((
        HomogeneousBezierSpan {
            domain: [span.domain[0], cut],
            controls: left,
        },
        HomogeneousBezierSpan {
            domain: [cut, span.domain[1]],
            controls: right,
        },
    ))
}

fn homogeneous_span_domain(spans: &[HomogeneousBezierSpan]) -> Option<[f64; 2]> {
    Some([spans.first()?.domain[0], spans.last()?.domain[1]])
        .filter(|domain| domain[0].is_finite() && domain[1].is_finite() && domain[0] < domain[1])
}

fn normalized_span_boundaries(
    spans: &[HomogeneousBezierSpan],
    domain: [f64; 2],
) -> Option<Vec<f64>> {
    let mut boundaries = Vec::new();
    for span in spans {
        for value in span.domain {
            let normalized = span_fraction(value, domain)?;
            if !normalized.is_finite() || !(0.0..=1.0).contains(&normalized) {
                return None;
            }
            boundaries.push(normalized);
        }
    }
    boundaries.sort_by(f64::total_cmp);
    boundaries.dedup();
    (boundaries.first() == Some(&0.0) && boundaries.last() == Some(&1.0)).then_some(boundaries)
}

fn partition_homogeneous_spans(
    spans: &[HomogeneousBezierSpan],
    domain: [f64; 2],
    boundaries: &[f64],
) -> Option<Vec<HomogeneousBezierSpan>> {
    let mut partitioned = Vec::new();
    for span in spans {
        let start = span_fraction(span.domain[0], domain)?;
        let end = span_fraction(span.domain[1], domain)?;
        if !start.is_finite() || !end.is_finite() || start >= end {
            return None;
        }
        let interior = boundaries.get(
            boundaries.partition_point(|boundary| *boundary <= start)
                ..boundaries.partition_point(|boundary| *boundary < end),
        )?;
        if interior.iter().any(|boundary| {
            cadmpeg_ir::math::interpolate(domain[0], domain[1], *boundary).is_none()
        }) {
            return None;
        }
        let controls = span.controls.clone();
        let mut current = HomogeneousBezierSpan {
            domain: span.domain,
            controls,
        };
        for boundary in interior.iter().copied() {
            let cut = cadmpeg_ir::math::interpolate(domain[0], domain[1], boundary)
                .map(cadmpeg_ir::scalar::FiniteReal::get)?;
            let (left, right) = split_homogeneous_bezier_span(&current, cut)?;

            partitioned.push(left);
            current = right;
        }

        partitioned.push(current);
    }
    Some(partitioned)
}

fn aligned_homogeneous_spans(
    first: &NurbsCurve,
    second: &NurbsCurve,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<(HomogeneousBezierSpan, HomogeneousBezierSpan)>>, CodecError> {
    let Some(first_extraction) = homogeneous_bezier_spans(first, ctx)? else {
        return Ok(None);
    };
    let first_spans = &*first_extraction;
    let Some(second_extraction) = homogeneous_bezier_spans(second, ctx)? else {
        return Ok(None);
    };
    let second_spans = &*second_extraction;
    let (Some(first_domain), Some(second_domain)) = (
        homogeneous_span_domain(first_spans),
        homogeneous_span_domain(second_spans),
    ) else {
        return Ok(None);
    };
    let Some(mut boundaries) = normalized_span_boundaries(first_spans, first_domain) else {
        return Ok(None);
    };
    let Some(second_boundaries) = normalized_span_boundaries(second_spans, second_domain) else {
        return Ok(None);
    };

    boundaries.extend(second_boundaries);
    boundaries.sort_by(f64::total_cmp);
    boundaries.dedup();
    let Some(first_spans) = partition_homogeneous_spans(first_spans, first_domain, &boundaries)
    else {
        return Ok(None);
    };
    let Some(second_spans) = partition_homogeneous_spans(second_spans, second_domain, &boundaries)
    else {
        return Ok(None);
    };
    if first_spans.len() != second_spans.len() {
        return Ok(None);
    }
    let mut pairs = Vec::new();
    pairs.extend(first_spans.into_iter().zip(second_spans));
    Ok(Some(pairs))
}

fn projectively_shared_weights(
    first: &NurbsCurve,
    second: &NurbsCurve,
) -> Result<Option<Vec<NonZeroReal>>, CodecError> {
    let count = first.pole_count();
    if count == 0 || count != second.pole_count() {
        return Ok(None);
    }
    let weight_at = |curve: &NurbsCurve, index| curve.pole_rows().weight_at(index).unwrap_or(1.0);
    let scale = weight_at(second, 0) / weight_at(first, 0);
    if !scale.is_finite()
        || scale <= 0.0
        || (0..count).any(|index| {
            let first_weight = weight_at(first, index);
            let second_weight = weight_at(second, index);
            first_weight <= 0.0 || second_weight <= 0.0 || first_weight * scale != second_weight
        })
    {
        return Ok(None);
    }
    let mut weights = Vec::new();
    for index in 0..count {
        let weight = NonZeroReal::new(weight_at(first, index))
            .ok_or_else(|| CodecError::malformed("ruled rail weight is zero"))?;
        weights.push(weight);
    }
    Ok(Some(weights))
}

fn same_basis_ruled_surface(
    first: &NurbsCurve,
    second: &NurbsCurve,
    weights: &[NonZeroReal],
) -> Result<NurbsSurface, CodecError> {
    let mut pole_rows = Vec::new();
    for index in 0..first.pole_count() {
        let first_point = first
            .pole_rows()
            .point_at(index)
            .ok_or_else(|| CodecError::malformed("ruled first rail pole is missing"))?;
        let second_point = second
            .pole_rows()
            .point_at(index)
            .ok_or_else(|| CodecError::malformed("ruled second rail pole is missing"))?;
        let row = vec![first_point, second_point];
        pole_rows.push(row);
    }
    let weight_rows = if weights.iter().all(|weight| weight.get() == 1.0) {
        None
    } else {
        let mut rows = Vec::new();
        for weight in weights {
            let row = vec![*weight, *weight];
            rows.push(row);
        }
        Some(rows)
    };
    let poles =
        pair_admitted_surface_poles(pole_rows, weight_rows).map_err(CodecError::malformed)?;
    let u_knots = first.knots().to_vec();
    let v_knots = vec![0.0, 0.0, 1.0, 1.0];
    NurbsSurface::new(
        NurbsSurfaceAxis::new(
            first.degree(),
            u_knots,
            first.periodic() && second.periodic(),
        ),
        NurbsSurfaceAxis::new(1, v_knots, false),
        poles,
        false,
    )
    .map_err(CodecError::malformed)
}

/// Refuses a ruled carrier whose pole count exceeds the projection limit.
///
/// The caller reports the refusal as a geometry loss for the ruled entity.
fn admit_surface_pole_count(pole_count: usize) -> Result<(), CodecError> {
    if pole_count > MAX_SURFACE_POLES {
        return Err(CodecError::NotImplemented(format!(
            "IGES ruled carrier has {pole_count} poles; the projection limit is {MAX_SURFACE_POLES}"
        )));
    }
    Ok(())
}

/// Whether a revolution grid from this generatrix and angular basis exceeds
/// [`MAX_SURFACE_POLES`], including when the product overflows `usize`.
fn revolution_pole_count_exceeds_limit(generatrix_count: usize, angular_controls: usize) -> bool {
    generatrix_count
        .checked_mul(angular_controls)
        .is_none_or(|count| count > MAX_SURFACE_POLES)
}

fn ruled_surface_carrier(
    first: &NurbsCurve,
    second: &NurbsCurve,
    ctx: &DecodeContext<'_>,
) -> Result<Option<NurbsSurface>, cadmpeg_core::CodecError> {
    if first.degree() == second.degree()
        && first.knots() == second.knots()
        && first.pole_count() == second.pole_count()
    {
        if let Some(weights) = projectively_shared_weights(first, second)? {
            let Some(pole_count) = first.pole_count().checked_mul(2) else {
                return Ok(None);
            };
            admit_surface_pole_count(pole_count)?;
            return same_basis_ruled_surface(first, second, &weights).map(Some);
        }
    }
    let lanes = ruled_surface_span_lanes(first, second, ctx)?;
    let Some((degree, u_knots, control_points, weights)) = lanes else {
        return Ok(None);
    };
    let mut pole_rows = Vec::new();
    for points in control_points.chunks(2) {
        let row = points.to_vec();
        pole_rows.push(row);
    }
    let weight_rows = if let Some(weights) = weights {
        let mut rows = Vec::new();
        for weights in weights.chunks(2) {
            let mut row = Vec::new();
            row.extend(weights.iter().copied().map(NonZeroReal::from));
            rows.push(row);
        }
        Some(rows)
    } else {
        None
    };
    let v_knots = vec![0.0, 0.0, 1.0, 1.0];
    let poles =
        pair_admitted_surface_poles(pole_rows, weight_rows).map_err(CodecError::malformed)?;
    Ok(Some(
        NurbsSurface::new(
            NurbsSurfaceAxis::new(degree, u_knots, first.periodic() && second.periodic()),
            NurbsSurfaceAxis::new(1, v_knots, false),
            poles,
            false,
        )
        .map_err(cadmpeg_core::CodecError::malformed)?,
    ))
}

/// The ruled carrier, the text of the geometry loss when the rails state
/// none, or the decode resource refusal that stopped the projection.
fn ruled_carrier_or_loss(
    carrier: Result<Option<NurbsSurface>, CodecError>,
) -> Result<Result<NurbsSurface, String>, CodecError> {
    Ok(match carrier {
        Ok(Some(surface)) => Ok(surface),
        Ok(None) => Err("ruled rails do not have a finite exact NURBS carrier".to_owned()),
        Err(error) => Err(format!(
            "ruled rails state no NURBS carrier: {}",
            super::non_resource_error(error)?
        )),
    })
}

type RuledSpanLanes = (u32, Vec<f64>, Vec<FinitePoint3>, Option<Vec<PositiveReal>>);

/// The span lanes of a ruled carrier, or `None` when the rails state none.
///
/// Resource refusals from span extraction and pole admission remain distinct
/// from a carrier that the two rails do not define.
fn ruled_surface_span_lanes(
    first: &NurbsCurve,
    second: &NurbsCurve,
    ctx: &DecodeContext<'_>,
) -> Result<Option<RuledSpanLanes>, CodecError> {
    let (Ok(first_degree), Ok(second_degree)) = (
        usize::try_from(first.degree()),
        usize::try_from(second.degree()),
    ) else {
        return Ok(None);
    };
    let Some(degree) = first_degree.checked_add(second_degree) else {
        return Ok(None);
    };
    if degree == 0 {
        return Ok(None);
    }
    // Each rail contributes its span boundaries to the shared partition, and
    // every aligned span costs about `(degree + 1)²` blends in splits and
    // products.
    let aligned_spans =
        rail_span_count(first, first_degree) + rail_span_count(second, second_degree) - 1;
    if bezier_blends(aligned_spans, degree).is_none_or(|blends| blends > MAX_BEZIER_BLENDS) {
        return Err(CodecError::NotImplemented(format!(
            "IGES ruled carrier of degree {degree} aligns up to {aligned_spans} Bézier spans, which exceeds MAX_BEZIER_BLENDS"
        )));
    }
    let Some(spans) = aligned_homogeneous_spans(first, second, ctx)? else {
        return Ok(None);
    };
    let first_binomials = bernstein_binomial_row(first_degree);
    let second_binomials = bernstein_binomial_row(second_degree);
    let product_binomials = bernstein_binomial_row(degree);
    let Some(u_count) = spans
        .len()
        .checked_mul(degree)
        .and_then(|count| count.checked_add(1))
    else {
        return Ok(None);
    };
    let Some(pole_count) = u_count.checked_mul(2) else {
        return Ok(None);
    };
    admit_surface_pole_count(pole_count)?;
    let mut homogeneous = Vec::new();
    let (Some(first_control_count), Some(second_control_count)) =
        (first_degree.checked_add(1), second_degree.checked_add(1))
    else {
        return Ok(None);
    };
    let mut u_knots = Vec::new();
    for (span_index, (first_span, second_span)) in spans.iter().enumerate() {
        if first_span.controls.len() != first_control_count
            || second_span.controls.len() != second_control_count
        {
            return Ok(None);
        }
        if span_index == 0 {
            u_knots.extend(std::iter::repeat_with(|| first_span.domain[0]).take(degree + 1));
        } else {
            u_knots.extend(std::iter::repeat_with(|| first_span.domain[0]).take(degree));
        }
        let start = usize::from(span_index > 0);
        for index in 0..=degree {
            let Some(first_times_second) = homogeneous_product_control(
                (&first_span.controls, &first_binomials),
                (&second_span.controls, &second_binomials),
                &product_binomials,
                index,
            ) else {
                return Ok(None);
            };
            let Some(second_times_first) = homogeneous_product_control(
                (&second_span.controls, &second_binomials),
                (&first_span.controls, &first_binomials),
                &product_binomials,
                index,
            ) else {
                return Ok(None);
            };
            if index >= start {
                homogeneous.extend([first_times_second, second_times_first]);
            }
        }
        if span_index + 1 == spans.len() {
            u_knots.extend(std::iter::repeat_with(|| first_span.domain[1]).take(degree + 1));
        }
    }
    if homogeneous.len() != pole_count || u_knots.len() != u_count + degree + 1 {
        return Ok(None);
    }
    let mut control_points = Vec::new();
    let mut weights = Vec::new();
    for control in homogeneous {
        let weight = control[3];
        let Some(weight) = PositiveReal::new(weight) else {
            return Ok(None);
        };
        let point = Point3::new(
            control[0] / weight.get(),
            control[1] / weight.get(),
            control[2] / weight.get(),
        );
        let Some(point) = FinitePoint3::new(point) else {
            return Ok(None);
        };
        control_points.push(point);
        weights.push(weight);
    }
    let weights = if weights.iter().all(|weight| weight.get() == 1.0) {
        None
    } else {
        Some(weights)
    };
    let Ok(degree) = u32::try_from(degree) else {
        return Ok(None);
    };
    Ok(Some((degree, u_knots, control_points, weights)))
}

fn homogeneous_curve_boundary_matches(
    first: &NurbsCurve,
    second: &NurbsCurve,
    range: [f64; 2],
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<bool>, CodecError> {
    if !resolution.is_finite()
        || resolution < 0.0
        || !range[0].is_finite()
        || !range[1].is_finite()
        || range[0] >= range[1]
    {
        return Ok(None);
    }
    let Some(first_extraction) = homogeneous_bezier_spans(first, ctx)? else {
        return Ok(None);
    };
    let first_spans = &*first_extraction;
    let Some(second_extraction) = homogeneous_bezier_spans(second, ctx)? else {
        return Ok(None);
    };
    let second_spans = &*second_extraction;
    if first.degree() != second.degree()
        || first.knots() != second.knots()
        || first_spans.len() != second_spans.len()
    {
        return Ok(None);
    }
    for (first_span, second_span) in first_spans.iter().zip(second_spans) {
        if first_span.domain[1] <= range[0] || first_span.domain[0] >= range[1] {
            continue;
        }
        if first_span.domain != second_span.domain {
            return Ok(None);
        }
        let Some(within_resolution) =
            boundaries_within_resolution(&first_span.controls, &second_span.controls, resolution)
        else {
            return Ok(None);
        };
        if !within_resolution {
            return Ok(Some(false));
        }
    }
    Ok(Some(true))
}

pub(crate) fn surface_boundary_is_closed(
    ctx: &DecodeContext<'_>,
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
    homogeneous_curve_boundary_matches(&first, &second, varying_range, resolution, ctx)
}

fn rotate(vector: Vector3, axis: Vector3, angle: f64) -> Vector3 {
    let cosine = angle.cos();
    let sine = angle.sin();
    let parallel = axis.scale(axis.dot(vector));
    let perpendicular = vector - parallel;
    let tangent = axis.cross(perpendicular);
    parallel + perpendicular.scale(cosine) + tangent.scale(sine)
}

struct AngularBasis {
    knots: Vec<f64>,
    controls: Vec<(f64, f64)>,
}

fn angular_basis(start: f64, end: f64) -> Option<AngularBasis> {
    let sweep = end - start;
    if !sweep.is_finite()
        || sweep <= 0.0
        || sweep > std::f64::consts::TAU + super::curve_conversion::ANGULAR_TOLERANCE
    {
        return None;
    }
    let sweep = sweep.min(std::f64::consts::TAU);
    let end = start + sweep;
    let segment_count = super::curve_conversion::quarter_turn_spans(sweep)?;
    let segment_count_real = cadmpeg_core::convert::f64_from_index(segment_count)?;
    let segment_angle = sweep / segment_count_real;
    let mut knots = vec![start; 3];
    let mut controls = Vec::new();
    controls.push((start, 1.0));
    for segment in 0..segment_count {
        let segment_real = cadmpeg_core::convert::f64_from_index(segment)?;
        let segment_start = start + segment_real * segment_angle;
        let midpoint = segment_start + segment_angle / 2.0;
        let segment_end = segment_start + segment_angle;
        controls.push((midpoint, (segment_angle / 2.0).cos()));
        controls.push((segment_end, 1.0));
        if segment + 1 < segment_count {
            knots.extend([segment_end; 2]);
        }
    }
    knots.extend([end; 3]);
    Some(AngularBasis { knots, controls })
}

fn offset_analytic(geometry: &SurfaceGeometry, distance: f64) -> Option<SurfaceGeometry> {
    let offset = match geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => {
            let origin = plane.origin().get();
            let origin =
                FinitePoint3::new(origin.translated(*plane.frame().axis().as_raw(), distance))?;
            SolvedSurfaceGeometry::Plane(cadmpeg_ir::geometry::analytic::PlaneSurface::new(
                origin,
                *plane.frame(),
            ))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => {
            let radius = cylinder.radius().get();
            let radius = PositiveLength::new(radius + distance)?;
            SolvedSurfaceGeometry::Cylinder(cadmpeg_ir::geometry::analytic::CylinderSurface::new(
                cylinder.origin(),
                *cylinder.frame(),
                radius,
            ))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere)) => {
            let radius = sphere.radius().get();
            let radius = NonZeroLength::new(radius + distance)?;
            SolvedSurfaceGeometry::Sphere(cadmpeg_ir::geometry::analytic::SphereSurface::new(
                sphere.center(),
                *sphere.frame(),
                radius,
            ))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)) => {
            let minor_radius = torus.minor_radius().get();
            let minor_radius = NonZeroLength::new(minor_radius + distance)?;
            SolvedSurfaceGeometry::Torus(cadmpeg_ir::geometry::analytic::TorusSurface::new(
                torus.center(),
                *torus.frame(),
                torus.major_radius(),
                minor_radius,
            ))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) if cone.ratio().get() == 1.0 => {
            let origin = cone.origin().get();
            let radius = cone.radius().get();
            let half_angle = cone.half_angle().get();
            let origin = FinitePoint3::new(
                origin.translated(*cone.frame().axis().as_raw(), -distance * half_angle.sin()),
            )?;
            let radius = NonNegativeLength::new(radius + distance * half_angle.cos())?;
            SolvedSurfaceGeometry::Cone(cadmpeg_ir::geometry::analytic::ConeSurface::new(
                origin,
                *cone.frame(),
                radius,
                cone.ratio(),
                cone.half_angle(),
            ))
        }
        SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Cone(_)
            | SolvedSurfaceGeometry::Nurbs(_)
            | SolvedSurfaceGeometry::Polygonal(_)
            | SolvedSurfaceGeometry::Transformed(_)
            | SolvedSurfaceGeometry::Unknown { .. },
        )
        | SurfaceGeometry::Procedural { .. } => return None,
    };
    Some(SurfaceGeometry::Solved(offset))
}

fn offset_indicator_parameters(bounds: Option<cadmpeg_ir::geometry::RecordBounds>) -> [f64; 2] {
    bounds
        .and_then(|bounds| match bounds.get() {
            [Some(u0), Some(u1), Some(v0), Some(v1)] => Some([u0.midpoint(u1), v0.midpoint(v1)]),
            _ => None,
        })
        .unwrap_or([0.0, 0.0])
}

fn indicator_normal(
    ir: &CadIr,
    surface: &SurfaceId,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vector3>, CodecError> {
    let constructions: Vec<_> = ir
        .geometry
        .surfaces
        .iter()
        .filter(|candidate| candidate.id == *surface)
        .filter_map(|candidate| candidate.geometry.procedural_construction())
        .collect();
    let procedural = ir.geometry.procedural_surfaces.iter().find(|procedural| {
        constructions.contains(&&procedural.id)
            && ir.geometry.procedural_surface_owner(&procedural.id) == Some(surface)
    });
    let parameters =
        procedural.map(|procedural| offset_indicator_parameters(procedural.record_bounds()));
    let parameters = parameters.unwrap_or([0.0, 0.0]);
    let partials = match procedural {
        Some(_) => {
            let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
            finite_or_refusal(cadmpeg_ir::eval::model_surface_partials_by_id(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
                &index,
                surface,
                parameters[0],
                parameters[1],
            ))?
        }
        None => {
            // A support with no procedural entry takes `model_surface_mapping`'s
            // direct arm: `surface_partials` on the carrier geometry with zero
            // offset and unit scales. Building the whole `ModelIndex` to serve
            // that one arena lookup is the bulk of this function's cost, so the
            // carrier is resolved here instead. The reverse scan is deliberate:
            // the index maps an arena through a `HashMap` where a repeated
            // identity is won by the last entry, and directory sequence numbers
            // come straight from the card, so duplicate ids are not excluded.
            let Some(carrier) = ir
                .geometry
                .surfaces
                .iter()
                .rev()
                .find(|carrier| carrier.id == *surface)
            else {
                return Ok(None);
            };
            finite_or_refusal(cadmpeg_ir::eval::surface_partials(
                ctx,
                &carrier.geometry,
                parameters[0],
                parameters[1],
            ))?
        }
    };
    Ok(partials.and_then(|partials| unit_vector(partials.du.cross(partials.dv.get()))))
}

fn indicator_orientation(
    record: &ParameterRecord,
    indicator: Vector3,
    normal: Vector3,
    global: &ProjectedGlobal,
) -> Option<f64> {
    let precision = global.real_precision();
    let values = [indicator.x, indicator.y, indicator.z];
    let contains = |candidate: Vector3| {
        [candidate.x, candidate.y, candidate.z]
            .into_iter()
            .enumerate()
            .all(|(offset, component)| {
                super::geometry::DeclaredInterval::around(
                    values[offset],
                    record.number_uncertainty(offset + 1, values[offset], precision),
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

const TYPE128_PARALLEL_THRESHOLD: usize = 64;
const TYPE128_CHUNK: usize = 16;

struct StagedType128 {
    sequence: u32,
    surface_id: SurfaceId,
    surface: Surface,
    procedural: ProceduralSurface,
}

fn stage_type128_entry(
    entry: &DirectoryEntry,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    global: &ProjectedGlobal,
    ctx: &DecodeContext<'_>,
) -> Result<(Vec<LossNote>, Option<StagedType128>), CodecError> {
    let mut losses = Vec::new();
    let factor = global.length_factor_mm();
    let Some(record) = records.get(&entry.sequence).copied() else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("Parameter Data record is missing"),
        );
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
    let flags: [Option<i64>; 5] = std::array::from_fn(|offset| record.integer(5 + offset));
    if flags.iter().any(|flag| !matches!(flag, Some(0 | 1))) {
        super::push_attributed_loss(
            &mut losses,
            entry,
            crate::loss::IgesLossCode::SplineClaimRecovered,
            format_args!("one or more surface flags are not 0 or 1"),
        );
    }
    let (Some(u_count), Some(v_count)) = (k1.checked_add(1), k2.checked_add(1)) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface pole count overflows"),
        );
        return Ok((losses, None));
    };
    let (Ok(_), Ok(_)) = (u32::try_from(u_count), u32::try_from(v_count)) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Undecoded,
            format_args!("surface pole dimensions exceed u32"),
        );
        return Ok((losses, None));
    };
    let Some(pole_count) = u_count.checked_mul(v_count) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface pole grid size overflows"),
        );
        return Ok((losses, None));
    };
    if pole_count > MAX_SURFACE_POLES {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Undecoded,
            format_args!("surface pole count exceeds {MAX_SURFACE_POLES}"),
        );
        return Ok((losses, None));
    }
    let Some(u_knot_count) = u_count
        .checked_add(u_degree_usize)
        .and_then(|value| value.checked_add(1))
    else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("u-knot count overflows"),
        );
        return Ok((losses, None));
    };
    let Some(v_knot_count) = v_count
        .checked_add(v_degree_usize)
        .and_then(|value| value.checked_add(1))
    else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("v-knot count overflows"),
        );
        return Ok((losses, None));
    };
    let u_knot_start = 10_usize;
    let Some(v_knot_start) = u_knot_start.checked_add(u_knot_count) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("v-knot offset overflows"),
        );
        return Ok((losses, None));
    };
    let Some(weight_start) = v_knot_start.checked_add(v_knot_count) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface weight offset overflows"),
        );
        return Ok((losses, None));
    };
    let Some(pole_start) = weight_start.checked_add(pole_count) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface pole offset overflows"),
        );
        return Ok((losses, None));
    };
    let Some(pole_value_count) = pole_count.checked_mul(3) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface pole value count overflows"),
        );
        return Ok((losses, None));
    };
    let Some(range_start) = pole_start.checked_add(pole_value_count) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface parameter-range offset overflows"),
        );
        return Ok((losses, None));
    };
    let collect_numbers = |start: usize, count: usize| -> Option<Vec<FiniteReal>> {
        let end = start.checked_add(count)?;
        (start..end)
            .map(|index| record.number(index).and_then(FiniteReal::new))
            .collect()
    };
    let Some(finite_u_knots) = collect_numbers(u_knot_start, u_knot_count) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("u-knot vector is truncated or non-finite"),
        );
        return Ok((losses, None));
    };
    let Some(finite_v_knots) = collect_numbers(v_knot_start, v_knot_count) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("v-knot vector is truncated or non-finite"),
        );
        return Ok((losses, None));
    };
    let u_domain = [finite_u_knots[u_degree_usize], finite_u_knots[u_count]];
    let v_domain = [finite_v_knots[v_degree_usize], finite_v_knots[v_count]];
    let raw_u_knots = finite_u_knots.into_iter().map(FiniteReal::get).collect();
    let raw_v_knots = finite_v_knots.into_iter().map(FiniteReal::get).collect();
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
    let Some(native_weights) = collect_numbers(weight_start, pole_count) else {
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
    let equal_within_significance =
        |left_index: usize, left: f64, right_index: usize, right: f64| {
            (left - right).abs() <= uncertainty(left_index, left) + uncertainty(right_index, right)
        };
    let equal_weights = native_weights.first().is_some_and(|first| {
        native_weights.iter().enumerate().all(|(offset, weight)| {
            equal_within_significance(
                weight_start,
                first.get(),
                weight_start + offset,
                weight.get(),
            )
        })
    });
    let declared_polynomial = flags[2] == Some(1);
    if declared_polynomial && !equal_weights {
        super::push_attributed_loss(
            &mut losses,
            entry,
            crate::loss::IgesLossCode::SplineClaimRecovered,
            format_args!("polynomial surface has unequal weights"),
        );
    }
    if !declared_polynomial && equal_weights {
        super::push_attributed_loss(
            &mut losses,
            entry,
            crate::loss::IgesLossCode::SplineClaimRecovered,
            format_args!("rational surface has equal weights but PROP3 declares rational"),
        );
    }
    let polynomial = native_weights.first().is_some_and(|first| {
        native_weights
            .iter()
            .all(|weight| weight.get() == first.get())
    });
    let Some(native_poles) = collect_numbers(pole_start, pole_value_count) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("surface poles are truncated or non-finite"),
        );
        return Ok((losses, None));
    };
    let Some(ranges) = collect_numbers(range_start, 4) else {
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
                       domain: [FiniteReal; 2]|
     -> Option<IncreasingParameterInterval> {
        let mut clamped = values;
        for (offset, bound) in clamped.iter_mut().enumerate() {
            let uncertainty =
                record.number_uncertainty(start_index + offset, bound.get(), precision);
            if bound.get() < domain[0].get()
                && super::geometry::DeclaredInterval::around(bound.get(), uncertainty)
                    .contains(domain[0].get())
            {
                *bound = domain[0];
            } else if bound.get() > domain[1].get()
                && super::geometry::DeclaredInterval::around(bound.get(), uncertainty)
                    .contains(domain[1].get())
            {
                *bound = domain[1];
            }
        }
        IncreasingParameterInterval::between(clamped[0], clamped[1])
            .filter(|_| clamped[0].get() >= domain[0].get() && clamped[1].get() <= domain[1].get())
    };
    let Some(u_range) = clamp_range(range_start, [ranges[0], ranges[1]], u_domain) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("u parameter range is empty or lies outside its knot domain"),
        );
        return Ok((losses, None));
    };
    let Some(v_range) = clamp_range(range_start + 2, [ranges[2], ranges[3]], v_domain) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("v parameter range is empty or lies outside its knot domain"),
        );
        return Ok((losses, None));
    };
    let transform = match resolve_transform(
        entry.transform,
        entries,
        records,
        factor,
        global.real_precision(),
        &mut BTreeSet::new(),
        ctx,
    ) {
        Ok(transform) => transform,
        Err(error) => {
            let message = error.non_resource()?;
            super::push_geometry_loss_needing(
                &mut losses,
                entry,
                message.needs(),
                message.cause(),
                format_args!("{message}"),
            );
            return Ok((losses, None));
        }
    };
    let mut control_points = Vec::new();
    let mut weights = if polynomial { None } else { Some(Vec::new()) };
    for u in 0..u_count {
        for v in 0..v_count {
            let native_index = v * u_count + u;
            let point = &native_poles[native_index * 3..native_index * 3 + 3];
            control_points.push(
                transform
                    .apply_point(Point3::new(
                        point[0].get() * factor,
                        point[1].get() * factor,
                        point[2].get() * factor,
                    ))
                    .ok_or_else(|| {
                        CodecError::malformed("placement produces a non-finite surface pole")
                    })?,
            );
            if let Some(weights) = &mut weights {
                weights.push(NonZeroReal::from(native_weights[native_index]));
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
    let surface = match construction {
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
            ctx,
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
    }
    let surface_id = crate::ids::surface(&crate::ids::Stem::directory(entry.sequence));

    ctx.charge_entities(1, "iges_geometry_surfaces")?;
    let surface = Surface {
        id: surface_id.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
        source_object: Some(source_object(entry)?),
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
    // This scope appends carriers and preserves their identity and construction links.
    let mut procedural_admission =
        cadmpeg_ir::document::procedural::ProceduralAdmission::new(&ir.geometry);

    let records = crate::parameter::by_directory(parameters);
    let entries = crate::directory::by_sequence(directory);

    // Only ruled, revolved and tabulated surfaces read their curves through
    // the index.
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
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let coefficients = [
            record.number(1),
            record.number(2),
            record.number(3),
            record.number(4),
        ];
        let [Some(a), Some(b), Some(c), Some(d)] = coefficients else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("plane coefficients are not numeric"),
            );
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
        let boundary_pointer = u32::try_from(boundary)
            .ok()
            .filter(|sequence| sequence % 2 == 1);
        let boundary_sequence = boundary_pointer.filter(|sequence| entries.contains_key(sequence));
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
        let transform = match resolve_transform(
            entry.transform,
            &entries,
            &records,
            factor,
            global.real_precision(),
            &mut BTreeSet::new(),
            ctx,
        ) {
            Ok(transform) => transform,
            Err(error) => {
                let message = error.non_resource()?;
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    message.needs(),
                    message.cause(),
                    format_args!("{message}"),
                );
                continue;
            }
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
        let origin = transform
            .apply_point(local_origin)
            .ok_or_else(|| CodecError::malformed("plane placement produces a non-finite origin"))?;
        let frame = OrthonormalFrame3::from_units(normal, u_axis).ok_or_else(|| {
            CodecError::malformed("PlaneSurface.normal/u_axis must form an orthonormal frame")
        })?;
        sequences.record_surface(
            &crate::ids::surface(&crate::ids::Stem::directory(entry.sequence)),
            entry.sequence,
        );

        ctx.charge_entities(1, "iges_geometry_surfaces")?;
        ir.geometry.surfaces.push(Surface {
            id: crate::ids::surface(&crate::ids::Stem::directory(entry.sequence)),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::new(origin, frame),
            )),
            source_object: Some(source_object(entry)?),
        });
        decoded.insert(entry.sequence);
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 118 && matches!(entry.form, 0 | 1))
    {
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let Some(first_sequence) = record
            .integer(1)
            .and_then(|value| u32::try_from(value).ok())
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("first rail pointer is invalid"),
            );
            continue;
        };
        let Some(second_sequence) = record
            .integer(2)
            .and_then(|value| u32::try_from(value).ok())
        else {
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
        let developable_claim_usable = record
            .integer(4)
            .is_some_and(|value| matches!(value, 0 | 1));
        if entry.transform != 0 {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("placed ruled surfaces require transformed child-carrier projection"),
            );
            continue;
        }
        let mut first_storage = [0_u8; 64];
        let mut second_storage = [0_u8; 64];
        let first_id = crate::ids::directory_lookup_key(
            "iges:model:curve#D",
            first_sequence,
            &mut first_storage,
        );
        let second_id = crate::ids::directory_lookup_key(
            "iges:model:curve#D",
            second_sequence,
            &mut second_storage,
        );
        let first_curve = ir
            .geometry
            .curves
            .iter()
            .find(|curve| Some(curve.id.as_str()) == first_id);
        let second_curve = ir
            .geometry
            .curves
            .iter()
            .find(|curve| Some(curve.id.as_str()) == second_id);
        let missing_rail = match (first_curve, second_curve) {
            (None, _) => Some(first_sequence),
            (_, None) => Some(second_sequence),
            _ => None,
        };
        let rails = (
            match first_curve {
                Some(curve) => bounded_nurbs(ir, &curve.id, ctx, &composite_index),
                None => Ok(None),
            },
            match second_curve {
                Some(curve) => bounded_nurbs(ir, &curve.id, ctx, &composite_index),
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
        let (Some((first, first_interval)), Some((mut second, second_interval))) = rails else {
            super::push_geometry_loss_needing(
                &mut losses,
                entry,
                missing_rail,
                Cause::Undecoded,
                format_args!("rail curves do not have bounded polynomial or NURBS carriers"),
            );
            continue;
        };
        if entry.form == 0
            && !equal_arc_length_parameterization(
                ir,
                [first_sequence, second_sequence],
                first_interval,
                second_interval,
                &records,
                global,
            )?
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
        if direction_flag == 1 {
            let knot_sum = second.knots()[0] + second.knots()[second.knots().len() - 1];
            second.reverse_parameterization();
            if second
                .edit_knots(|knots| {
                    for knot in knots {
                        *knot += knot_sum;
                    }
                })
                .is_err()
            {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("reversed second rail knots are non-finite"),
                );
                continue;
            }
        }
        let carrier = ruled_surface_carrier(&first, &second, ctx);
        let surface = match ruled_carrier_or_loss(carrier)? {
            Ok(surface) => surface,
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
        let surface_id = crate::ids::surface(&crate::ids::Stem::directory(entry.sequence));
        sequences.record_surface(&surface_id, entry.sequence);

        ctx.charge_entities(1, "iges_geometry_surfaces")?;
        ir.geometry.surfaces.push(Surface {
            id: surface_id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
            source_object: Some(source_object(entry)?),
        });

        ctx.charge_entities(1, "iges_geometry_surfaces")?;
        let _attached = procedural_admission.add_surface(
            &mut ir.geometry,
            &surface_id,
            ProceduralSurface::new(
                crate::ids::procedural_surface(&crate::ids::Stem::directory(entry.sequence)),
                ProceduralSurfaceDefinition::Ruled {
                    first: crate::ids::curve(&crate::ids::Stem::directory(first_sequence)),
                    second: crate::ids::curve(&crate::ids::Stem::directory(second_sequence)),
                    cache: None,
                },
                Some(
                    RecordBounds::try_new([
                        Some(first_interval[0]),
                        Some(first_interval[1]),
                        Some(second_interval[0]),
                        Some(second_interval[1]),
                    ])
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                ),
            ),
        )?;
        super::push_attributed_loss(
            &mut losses,
            entry,
            if developable_claim_usable {
                IgesLossCode::RuledDevelopabilityNotTransferred
            } else {
                IgesLossCode::RuledDevelopabilityRecovered
            },
            format_args!(
                "{}",
                if developable_claim_usable {
                    "Type 118 developability is retained only in the native entity record"
                } else {
                    "Type 118 developability claim is unusable; retained the surface defined by its readable rails and direction"
                }
            ),
        );
        decoded.insert(entry.sequence);
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 122 && entry.form == 0)
    {
        let factor = global.length_factor_mm();
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let Some(directrix_sequence) = record
            .integer(1)
            .and_then(|value| u32::try_from(value).ok())
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("directrix pointer is invalid"),
            );
            continue;
        };
        let Some(directrix_entry) = entries.get(&directrix_sequence).copied() else {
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
        let coordinates = [record.number(2), record.number(3), record.number(4)];
        let [Some(x), Some(y), Some(z)] = coordinates else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("generatrix endpoint is not numeric"),
            );
            continue;
        };
        let transform = match resolve_transform(
            entry.transform,
            &entries,
            &records,
            factor,
            global.real_precision(),
            &mut BTreeSet::new(),
            ctx,
        ) {
            Ok(transform) => transform,
            Err(error) => {
                let message = error.non_resource()?;
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    message.needs(),
                    message.cause(),
                    format_args!("{message}"),
                );
                continue;
            }
        };
        let Some(directrix_id) = curve_carrier_id(directrix_sequence, &entries, &records) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("directrix model-space carrier pointer is invalid"),
            );
            continue;
        };
        let directrix_carrier = match bounded_nurbs(ir, &directrix_id, ctx, &composite_index) {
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
                        .then(|| curve_carrier_sequence(directrix_sequence, &entries, &records))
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
            let Some(target) =
                transform.apply_point(Point3::new(x * factor, y * factor, z * factor))
            else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("placement produces a non-finite point"),
                );
                continue;
            };
            let Some(direction) =
                FiniteVector3::new(target.get().vector_from(start.get())).filter(|direction| {
                    let length = direction.get().norm();
                    length.is_finite() && length > 0.0
                })
            else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("tabulated direction is zero or non-finite"),
                );
                continue;
            };
            let placed_solved = (entry.transform != 0).then(|| directrix_solved.clone());
            let procedural_directrix = if let Some(placed_solved) = placed_solved {
                let placed_id = crate::ids::curve(
                    &crate::ids::Stem::directory(entry.sequence)
                        .tail(crate::ids::Word::PlacedDirectrix),
                );
                sequences.record_curve(&placed_id, entry.sequence);

                ctx.charge_entities(1, "iges_geometry_surfaces")?;
                ir.geometry.curves.push(Curve {
                    parameter_range: None,
                    id: placed_id.clone(),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Transformed(
                        cadmpeg_ir::geometry::PlacedCurve::try_new(
                            Box::new(placed_solved),
                            transform,
                        )
                        .map_err(CodecError::malformed)?,
                    )),
                    source_object: Some(source_object(entry)?),
                });
                placed_id
            } else {
                directrix_id
            };
            let surface_id = crate::ids::surface(&crate::ids::Stem::directory(entry.sequence));
            let procedural_id =
                crate::ids::procedural_surface(&crate::ids::Stem::directory(entry.sequence));
            sequences.record_surface(&surface_id, entry.sequence);

            ctx.charge_entities(1, "iges_geometry_surfaces")?;
            ir.geometry.surfaces.push(Surface {
                id: surface_id.clone(),
                geometry: SurfaceGeometry::Procedural {
                    construction: procedural_id.clone(),
                    cache: None,
                },
                source_object: Some(source_object(entry)?),
            });
            let parameter_interval = FiniteVector::new(source_interval).ok_or_else(|| {
                CodecError::malformed(
                    cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
                        "Extrusion.parameter_interval is not finite",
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
            let _attached = procedural_admission.add_surface(&mut ir.geometry, &surface_id, ProceduralSurface::new(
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
        let Some(target) = transform.apply_point(Point3::new(x * factor, y * factor, z * factor))
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("placement produces a non-finite point"),
            );
            continue;
        };
        let Some(direction) =
            FiniteVector3::new(target.get().vector_from(start.get())).filter(|direction| {
                let length = direction.get().norm();
                length.is_finite() && length > 0.0
            })
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("tabulated direction is zero or non-finite"),
            );
            continue;
        };
        let pole_count = placed_directrix.pole_count();
        let Ok(_) = u32::try_from(pole_count) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("directrix pole count exceeds u32"),
            );
            continue;
        };
        let mut pole_rows = Vec::new();
        let mut finite_poles = true;
        for index in 0..pole_count {
            let point = placed_directrix
                .pole_rows()
                .point_at(index)
                .ok_or_else(|| CodecError::malformed("tabulated directrix pole is missing"))?;
            let mut row = Vec::new();
            let Some(translated) = FinitePoint3::new(point.get().translated(direction.get(), 1.0))
            else {
                finite_poles = false;
                break;
            };
            row.extend([point, translated]);
            pole_rows.push(row);
        }
        if !finite_poles {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!(
                    "tabulated-cylinder carrier cardinalities are inconsistent: {}",
                    NurbsError::Structure("control_points contains a non-finite point".into())
                ),
            );
            continue;
        }
        let weights = if placed_directrix.pole_rows().weight_at(0).is_some() {
            let mut rows = Vec::new();
            for index in 0..pole_count {
                let weight = placed_directrix
                    .pole_rows()
                    .weight_at(index)
                    .and_then(NonZeroReal::new)
                    .ok_or_else(|| {
                        CodecError::malformed("tabulated directrix weight is missing")
                    })?;
                let row = vec![weight, weight];
                rows.push(row);
            }
            Some(rows)
        } else {
            None
        };
        let procedural_directrix = if entry.transform == 0 {
            directrix_id
        } else {
            let placed_id = crate::ids::curve(
                &crate::ids::Stem::directory(entry.sequence)
                    .tail(crate::ids::Word::PlacedDirectrix),
            );
            sequences.record_curve(&placed_id, entry.sequence);
            placed_id
        };
        let surface_id = crate::ids::surface(&crate::ids::Stem::directory(entry.sequence));
        let u_knots = placed_directrix.knots().to_vec();
        let v_knots = vec![0.0, 0.0, 1.0, 1.0];
        let paired = pair_admitted_surface_poles(pole_rows, weights);
        let construction = paired.and_then(|poles| {
            NurbsSurface::new(
                NurbsSurfaceAxis::new(
                    placed_directrix.degree(),
                    u_knots,
                    placed_directrix.periodic(),
                ),
                NurbsSurfaceAxis::new(1, v_knots, false),
                poles,
                false,
            )
        });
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
        if entry.transform != 0 {
            ctx.charge_entities(1, "iges_geometry_surfaces")?;
            ir.geometry.curves.push(Curve {
                parameter_range: None,
                id: procedural_directrix.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(placed_directrix)),
                source_object: Some(source_object(entry)?),
            });
        }
        sequences.record_surface(&surface_id, entry.sequence);

        ctx.charge_entities(1, "iges_geometry_surfaces")?;
        ir.geometry.surfaces.push(Surface {
            id: surface_id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
            source_object: Some(source_object(entry)?),
        });
        let parameter_interval = FiniteVector::new(source_interval).ok_or_else(|| {
            CodecError::malformed(
                cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
                    "Extrusion.parameter_interval is not finite",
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
        let _attached = procedural_admission.add_surface(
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
        let factor = global.length_factor_mm();
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let Some(axis_sequence) = record
            .integer(1)
            .and_then(|value| u32::try_from(value).ok())
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("revolution axis pointer is invalid"),
            );
            continue;
        };
        let Some(generatrix_sequence) = record
            .integer(2)
            .and_then(|value| u32::try_from(value).ok())
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("revolution generatrix pointer is invalid"),
            );
            continue;
        };
        let (Some(start_angle), Some(end_angle)) = (record.number(3), record.number(4)) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("revolution angles are not numeric"),
            );
            continue;
        };
        let Some(AngularBasis {
            knots: v_knots,
            controls: angular_controls,
        }) = angular_basis(start_angle, end_angle)
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("revolution angular interval is not in (0, 2*pi]"),
            );
            continue;
        };
        let transform = match resolve_transform(
            entry.transform,
            &entries,
            &records,
            factor,
            global.real_precision(),
            &mut BTreeSet::new(),
            ctx,
        ) {
            Ok(transform) => transform,
            Err(error) => {
                let message = error.non_resource()?;
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    message.needs(),
                    message.cause(),
                    format_args!("{message}"),
                );
                continue;
            }
        };
        let axis_id = crate::ids::curve(&crate::ids::Stem::directory(axis_sequence));
        let Some(axis_curve) = ir.geometry.curves.iter().find(|curve| curve.id == axis_id) else {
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
        let axis_direction = *admitted_axis.1.as_raw();
        let Some(generatrix_id) = curve_carrier_id(generatrix_sequence, &entries, &records) else {
            super::push_geometry_loss_needing(
                &mut losses,
                entry,
                (!entries.contains_key(&generatrix_sequence)).then_some(generatrix_sequence),
                Cause::Unreadable,
                format_args!("revolution model-space carrier pointer is invalid"),
            );
            continue;
        };
        let generatrix_carrier = match bounded_nurbs(ir, &generatrix_id, ctx, &composite_index) {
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
                        .then(|| curve_carrier_sequence(generatrix_sequence, &entries, &records))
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
                procedural_directrix = crate::ids::curve(
                    &crate::ids::Stem::directory(entry.sequence)
                        .tail(crate::ids::Word::PlacedGeneratrix),
                );
                sequences.record_curve(&procedural_directrix, entry.sequence);

                ctx.charge_entities(1, "iges_geometry_surfaces")?;
                ir.geometry.curves.push(Curve {
                    parameter_range: None,
                    id: procedural_directrix.clone(),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Transformed(
                        cadmpeg_ir::geometry::PlacedCurve::try_new(
                            Box::new(placed_solved),
                            transform,
                        )
                        .map_err(CodecError::malformed)?,
                    )),
                    source_object: Some(source_object(entry)?),
                });
                let placed_origin =
                    transform
                        .apply_point(admitted_axis.0.get())
                        .ok_or_else(|| {
                            CodecError::malformed(
                                "placement produces a non-finite revolution origin",
                            )
                        })?;
                let Some(placed_direction) = transform
                    .apply_vector(axis_direction)
                    .and_then(|direction| unit_vector(direction.get()))
                    .and_then(|direction| UnitVector3::new(direction.scale(orientation)))
                else {
                    super::push_geometry_loss(
                        &mut losses,
                        entry,
                        Cause::Undecoded,
                        format_args!("placement collapses the revolution axis"),
                    );
                    continue;
                };
                procedural_axis = (placed_origin, placed_direction);
            }
            let surface_id = crate::ids::surface(&crate::ids::Stem::directory(entry.sequence));
            let procedural_id =
                crate::ids::procedural_surface(&crate::ids::Stem::directory(entry.sequence));
            sequences.record_surface(&surface_id, entry.sequence);

            ctx.charge_entities(1, "iges_geometry_surfaces")?;
            ir.geometry.surfaces.push(Surface {
                id: surface_id.clone(),
                geometry: SurfaceGeometry::Procedural {
                    construction: procedural_id.clone(),
                    cache: None,
                },
                source_object: Some(source_object(entry)?),
            });

            ctx.charge_entities(1, "iges_geometry_surfaces")?;
            let _attached = procedural_admission.add_surface(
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
        let Ok(_) = u32::try_from(angular_controls.len()) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("angular pole count exceeds u32"),
            );
            continue;
        };
        if revolution_pole_count_exceeds_limit(generatrix_count, angular_controls.len()) {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("revolution pole count exceeds {MAX_SURFACE_POLES}"),
            );
            continue;
        }
        let mut control_points = Vec::new();
        let mut weights = Vec::new();
        for u_index in 0..generatrix_count {
            let point = generatrix
                .pole_rows()
                .point_at(u_index)
                .ok_or_else(|| CodecError::malformed("generatrix pole is missing"))?;
            let delta = point.vector_from(axis_origin);
            let axis_point = axis_origin.translated(axis_direction, delta.dot(axis_direction));
            let radial = point.vector_from(axis_point);
            let u_weight = generatrix.pole_rows().weight_at(u_index).unwrap_or(1.0);
            for (angle, angular_weight) in &angular_controls {
                let rotated = rotate(radial, axis_direction, *angle);
                let radial_control = rotated.scale(1.0 / angular_weight);
                control_points.push(
                    transform
                        .apply_point(axis_point.translated(radial_control, 1.0))
                        .ok_or_else(|| {
                            CodecError::malformed("placement produces a non-finite revolution pole")
                        })?,
                );
                weights.push(u_weight * angular_weight);
            }
        }
        let u_knots = generatrix.knots().to_vec();
        let mut pole_rows = Vec::new();
        for points in control_points.chunks(angular_controls.len()) {
            let row = points.to_vec();
            pole_rows.push(row);
        }
        let mut weight_rows = Vec::new();
        for weights in weights.chunks(angular_controls.len()) {
            let row = weights.to_vec();
            weight_rows.push(row);
        }
        let surface_id = crate::ids::surface(&crate::ids::Stem::directory(entry.sequence));
        let paired = pair_admitted_surface_poles(pole_rows, Some(weight_rows));
        let construction = paired.and_then(|poles| {
            NurbsSurface::new(
                NurbsSurfaceAxis::new(generatrix.degree(), u_knots, generatrix.periodic()),
                NurbsSurfaceAxis::new(
                    2,
                    v_knots,
                    super::curve_conversion::angularly_equal(
                        end_angle - start_angle,
                        std::f64::consts::TAU,
                    ),
                ),
                poles,
                false,
            )
        });
        let surface = match construction {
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
        sequences.record_surface(&surface_id, entry.sequence);

        ctx.charge_entities(1, "iges_geometry_surfaces")?;
        ir.geometry.surfaces.push(Surface {
            id: surface_id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
            source_object: Some(source_object(entry)?),
        });
        let mut procedural_directrix =
            crate::ids::curve(&crate::ids::Stem::directory(generatrix_sequence));
        let mut procedural_axis = admitted_axis;
        let procedural_is_exact = if entry.transform == 0 {
            true
        } else if let Some(orientation) = similarity_orientation(transform) {
            // This arm is the transformed route, so the generatrix is placed
            // here rather than carried past the untransformed one.
            let mut placed_generatrix = generatrix;
            let Ok(()) = placed_generatrix
                .try_map_control_points(|_, point| transform.apply_point(point.get()).ok_or(()))
            else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("placement produces non-finite generatrix poles"),
                );
                continue;
            };
            procedural_directrix = crate::ids::curve(
                &crate::ids::Stem::directory(entry.sequence)
                    .tail(crate::ids::Word::PlacedGeneratrix),
            );
            sequences.record_curve(&procedural_directrix, entry.sequence);

            ctx.charge_entities(1, "iges_geometry_surfaces")?;
            ir.geometry.curves.push(Curve {
                parameter_range: None,
                id: procedural_directrix.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(placed_generatrix)),
                source_object: Some(source_object(entry)?),
            });
            let placed_origin = transform
                .apply_point(admitted_axis.0.get())
                .ok_or_else(|| {
                    CodecError::malformed("placement produces a non-finite revolution origin")
                })?;
            let Some(placed_direction) = transform
                .apply_vector(axis_direction)
                .and_then(|direction| unit_vector(direction.get()))
                .and_then(|direction| UnitVector3::new(direction.scale(orientation)))
            else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("placement collapses the revolution axis"),
                );
                continue;
            };
            procedural_axis = (placed_origin, placed_direction);
            true
        } else {
            false
        };
        if procedural_is_exact {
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
                        Some(carrier_interval[0]),
                        Some(carrier_interval[1]),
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
            let _attached =
                procedural_admission.add_surface(&mut ir.geometry, &surface_id, procedural)?;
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
                let _attached = procedural_admission.add_surface(
                    &mut ir.geometry,
                    &staged.surface_id,
                    staged.procedural,
                )?;
                decoded.insert(staged.sequence);
            }
            Ok(())
        };
    if type128_entries.len() < TYPE128_PARALLEL_THRESHOLD {
        for entry in type128_entries {
            let (entry_losses, staged) =
                stage_type128_entry(entry, &entries, &records, global, ctx)?;
            commit_type128(entry_losses, staged)?;
        }
    } else {
        let chunks: Vec<&[&DirectoryEntry]> = type128_entries.chunks(TYPE128_CHUNK).collect();
        let results = ctx.map_ordered(&chunks, |ctx, chunk| {
            chunk
                .iter()
                .map(|entry| stage_type128_entry(entry, &entries, &records, global, ctx))
                .collect::<Result<Vec<_>, CodecError>>()
        });
        for chunk_result in results {
            for (entry_losses, staged) in chunk_result? {
                commit_type128(entry_losses, staged)?;
            }
        }
    }

    // No `ModelIndex` can be hoisted out of this loop: every accepted offset
    // surface appends to `ir.model`, and an offset may serve as the support
    // of a later one in the same pass, so an index built up front would miss
    // surfaces that must be resolvable by the time they are referenced.
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 140 && entry.form == 0)
    {
        let factor = global.length_factor_mm();
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let components = [record.number(1), record.number(2), record.number(3)];
        let [Some(x), Some(y), Some(z)] = components else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("offset indicator is not numeric"),
            );
            continue;
        };
        let indicator = Vector3::new(x, y, z);
        let Some(indicator) = declared_unit_vector(record, 1, indicator, global.real_precision())
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("offset indicator is not a unit vector"),
            );
            continue;
        };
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
        let Some(support_sequence) = record
            .integer(5)
            .and_then(|value| u32::try_from(value).ok())
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("offset support pointer is invalid"),
            );
            continue;
        };
        if entry.transform != 0 {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("placed offset surfaces require transformed support projection"),
            );
            continue;
        }
        let support_id = crate::ids::surface(&crate::ids::Stem::directory(support_sequence));
        let Some(support) = ir
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == support_id)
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
        let distance = distance * factor;
        let Some(normal) = indicator_normal(ir, &support_id, ctx)? else {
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
        let Some(orientation) = indicator_orientation(record, indicator, normal, global) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!(
                    "offset indicator is not the support normal at the designated parameters"
                ),
            );
            continue;
        };
        let signed_distance = distance * orientation;
        let Some(geometry) = offset_analytic(&support.geometry, signed_distance) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("support surface has no exact analytic offset carrier"),
            );
            continue;
        };
        let regular = match &geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_)) => true,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface)) => {
                let radius = sphere_surface.radius().get();
                radius > 0.0
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)) => {
                torus_surface.minor_radius().get() > 0.0
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)) => {
                let radius = cone_surface.radius().get();
                radius > 0.0
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)) => true,
            SurfaceGeometry::Solved(
                SolvedSurfaceGeometry::Nurbs(_)
                | SolvedSurfaceGeometry::Polygonal(_)
                | SolvedSurfaceGeometry::Transformed(_)
                | SolvedSurfaceGeometry::Unknown { .. },
            )
            | SurfaceGeometry::Procedural { .. } => false,
        };
        if !regular {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("offset collapses or reverses the analytic carrier"),
            );
            continue;
        }
        let surface_id = crate::ids::surface(&crate::ids::Stem::directory(entry.sequence));
        sequences.record_surface(&surface_id, entry.sequence);

        ctx.charge_entities(1, "iges_geometry_surfaces")?;
        ir.geometry.surfaces.push(Surface {
            id: surface_id.clone(),
            geometry,
            source_object: Some(source_object(entry)?),
        });

        ctx.charge_entities(1, "iges_geometry_surfaces")?;
        let admitted_payload =
            cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                support_id,
                cadmpeg_ir::scalar::FiniteReal::new(signed_distance).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("offset distance is not finite")
                })?,
            );
        let procedural = ProceduralSurface::new(
            crate::ids::procedural_surface(&crate::ids::Stem::directory(entry.sequence)),
            ProceduralSurfaceDefinition::Offset(admitted_payload),
            None,
        );
        let _attached =
            procedural_admission.add_surface(&mut ir.geometry, &surface_id, procedural)?;
        decoded.insert(entry.sequence);
    }

    Ok(ProjectionOutcome { decoded, losses })
}

#[cfg(test)]
mod tests;
