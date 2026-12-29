// SPDX-License-Identifier: Apache-2.0
//! Arc selection after the existing interval rules have no result.

use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::eval::edge_range::{
    arc_runs_forward, conic_angle, forward_arc, sampled_arc_runs_forward,
};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedSurfaceGeometry, Surface};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;

use crate::curve::TwoChartPcurveSamples;
use crate::decode::analytic::edges::{conic_frame, orient_periodic_conic_edge_carrier_within};
use crate::decode::analytic::pcurves::ModelSurfacePositions;
use crate::decode::analytic::stored_samples::{self, EPS_STORED_SAMPLE};
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::decode::surfaces::intersection_resolve::curve_contains_stored_sample;
use crate::loss::CreoLossCode;
use crate::vecmath::points_agree_within;

/// Angle, in radians, by which one sample may step back along its arc.
const EPS_SAMPLE_ORDER: f64 = 1.0e-9;

fn ordered_range(
    geometry: &CurveGeometry,
    samples: &[[f64; 3]],
    endpoints: [[f64; 3]; 2],
) -> Option<[f64; 2]> {
    let [first, interior @ .., last] = samples else {
        return None;
    };
    if interior.is_empty()
        || !curve_contains_stored_sample(geometry, endpoints, EPS_STORED_SAMPLE)
        || !samples
            .iter()
            .all(|point| curve_contains_stored_sample(geometry, [*point; 2], EPS_STORED_SAMPLE))
    {
        return None;
    }
    let forward = points_agree_within(*first, endpoints[0], EPS_STORED_SAMPLE)
        && points_agree_within(*last, endpoints[1], EPS_STORED_SAMPLE);
    let reversed = points_agree_within(*first, endpoints[1], EPS_STORED_SAMPLE)
        && points_agree_within(*last, endpoints[0], EPS_STORED_SAMPLE);
    if forward == reversed {
        return None;
    }
    let conic = geometry.solved()?;
    let angle = |point: [f64; 3]| conic_angle(conic, Point3::from(point));
    let ends = [angle(endpoints[0])?, angle(endpoints[1])?];
    let mut angles = interior
        .iter()
        .map(|&point| angle(point))
        .collect::<Option<Vec<_>>>()?;
    if reversed {
        angles.reverse();
    }
    let positive =
        sampled_arc_runs_forward(ends, &angles, std::f64::consts::TAU, EPS_SAMPLE_ORDER)?;
    let frame = conic_frame(geometry).filter(|frame| frame.is_periodic())?;
    let scale = samples
        .iter()
        .flatten()
        .copied()
        .map(f64::abs)
        .fold(frame.scales.into_iter().fold(1.0, f64::max), f64::max);
    let clearance =
        EPS_STORED_SAMPLE * scale / frame.scales.into_iter().fold(f64::INFINITY, f64::min);
    angles
        .iter()
        .any(|&angle| arc_runs_forward(ends[0], ends[1], angle, clearance) == Some(positive))
        .then_some(())?;
    forward_arc(if positive { ends } else { [ends[1], ends[0]] })
}

/// The parameter range of the selected arc, with the loss that an assumed
/// selection charges.
pub(in crate::decode) type SelectedArc = ([f64; 2], Option<LossNote>);

pub(in crate::decode) fn parameter_range(
    ctx: &DecodeContext<'_>,
    records: &[&TwoChartPcurveSamples],
    geometry: &mut CurveGeometry,
    (surfaces, positions): (&[Surface], &ModelSurfacePositions),
    endpoints: [[f64; 3]; 2],
    carriers: &SourceUnitCarriers,
) -> Result<Option<SelectedArc>, CodecError> {
    let [record] = records else {
        return Ok(None);
    };
    if record.samples.len() < 3 {
        return Ok(None);
    }
    let charts = record.faces.map(|face| {
        positions
            .unique(surfaces, face)
            .map(|s| carriers.surface_geometry(s))
            .filter(|s| !matches!(s.solved(), Some(SolvedSurfaceGeometry::Unknown { .. })))
    });
    let count = cadmpeg_core::decode::bounded_len(
        cadmpeg_core::decode::u64_from_index(record.samples.len()),
        1,
        record.samples.len(),
    );
    let Some(count) = count else {
        return Ok(None);
    };
    let (samples, single) = match charts {
        [Some(first), Some(second)] => {
            let mut twins = ctx.alloc_filled(count, [0.0; 3], "Creo companion arc samples")?;
            let Some(samples) =
                stored_samples::record_points(ctx, record, [first, second], |index, [a, b]| {
                    *twins.get_mut(index)? = b;
                    points_agree_within(a, b, EPS_STORED_SAMPLE).then_some(a)
                })?
            else {
                return Ok(None);
            };
            let Some(first_range) = ordered_range(geometry, &samples, endpoints) else {
                return Ok(None);
            };
            if ordered_range(geometry, &twins, endpoints) != Some(first_range) {
                return Ok(None);
            }
            (samples, None)
        }
        [Some(surface), None] | [None, Some(surface)] => {
            let chart = usize::from(charts[0].is_none());
            let mut samples = ctx.alloc_filled(count, [0.0; 3], "Creo single chart arc samples")?;
            for (sample, point) in record.samples.iter().zip(&mut samples) {
                let Some(mapped) = stored_samples::chart_point(
                    ctx,
                    surface,
                    *sample
                        .get(chart)
                        .ok_or_else(|| CodecError::malformed("invalid chart index"))?,
                )?
                else {
                    return Ok(None);
                };
                *point = mapped;
            }
            (samples, record.faces.get(chart).copied())
        }
        [None, None] => return Ok(None),
    };
    let Some(range) = ordered_range(geometry, &samples, endpoints) else {
        return Ok(None);
    };
    let Some(range) = orient_periodic_conic_edge_carrier_within(
        ctx,
        geometry,
        range,
        endpoints,
        EPS_STORED_SAMPLE,
    )?
    else {
        return Ok(None);
    };
    let loss = single.map(|face| CreoLossCode::ConicIntervalSingleChart.note(format!(
        "Curve {} at byte {} assumes the arc from ordered samples on face {face}; the other chart has no admitted carrier",
        record.curve_id, record.offset,
    )));
    Ok(Some((range, loss)))
}

#[cfg(test)]
mod tests;
