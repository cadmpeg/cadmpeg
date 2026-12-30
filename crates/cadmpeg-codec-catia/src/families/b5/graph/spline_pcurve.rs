// SPDX-License-Identifier: Apache-2.0
//! Class-`21` B-spline pcurves of an object stream.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};

use super::{B5Pcurve, B5PcurveParameterization, B5Record};
use crate::families::knot_lane::KnotLane;
use crate::families::object_frames::ObjectFrame;
use crate::wire;
use crate::wire::bytes::{f64_le, read_f64_array};

/// Read the class-`21` pcurves that `a8` frames store.
pub(super) fn a8_pcurves(bytes: &[u8], frames: &[ObjectFrame]) -> Vec<B5Pcurve> {
    frames
        .iter()
        .filter(|frame| frame.family == 0xa8 && frame.class == 0x21)
        .filter_map(|frame| super::record_from_frame(bytes, frame))
        .filter_map(|record| parse(&record))
        .collect()
}

/// Read one class-`21` record.
pub(in crate::families) fn parse(record: &B5Record) -> Option<B5Pcurve> {
    (matches!(record.family, 0xa8 | 0xb5) && record.class == 0x21).then_some(())?;
    let payload = record.payload.as_slice();
    (payload.first() == Some(&0x81)).then_some(())?;
    let mut at: usize = 1;
    let surface = wire::tokens::object_ref(payload, &mut at)?;
    (payload.get(at) == Some(&0x01)).then_some(())?;
    at = at.checked_add(1)?;
    let degree = wire::bytes::compact_int(payload, &mut at)?;
    let tag_end = at.checked_add(2)?;
    ((1..=5).contains(&degree) && payload.get(at..tag_end) == Some(&[0x01, 0x01])).then_some(())?;
    at = tag_end;
    let knot_count = usize::try_from(wire::bytes::compact_int(payload, &mut at)?).ok()?;
    let first_active = usize::try_from(wire::bytes::compact_int(payload, &mut at)?).ok()?;
    let knot_end = at.checked_add(knot_count.checked_mul(8)?)?;
    (knot_count >= 2 && knot_end <= payload.len()).then_some(())?;
    let distinct_knots = (at..knot_end)
        .step_by(8)
        .map(|at| f64_le(payload, at))
        .collect::<Option<Vec<_>>>()?;
    let knots = distinct_knots
        .iter()
        .copied()
        .map(FiniteReal::get)
        .collect::<Vec<_>>();
    cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&knots).then_some(())?;
    at = knot_end;
    let mut multiplicities = Vec::new();
    let mut expanded = 0_usize;
    let last_knot = knot_count.checked_sub(1)?;
    let end_multiplicity = degree.checked_add(1)?;
    for index in 0..knot_count {
        let multiplicity = wire::bytes::compact_int(payload, &mut at)?;
        let admitted = if index == 0 || index == last_knot {
            multiplicity == end_multiplicity
        } else {
            (1..=degree).contains(&multiplicity)
        };
        admitted.then_some(())?;
        expanded = expanded.checked_add(usize::try_from(multiplicity).ok()?)?;
        multiplicities.push(multiplicity);
    }
    let pole_count = expanded.checked_sub(usize::try_from(end_multiplicity).ok()?)?;
    let pole_end = at.checked_add(pole_count.checked_mul(16)?)?;
    (pole_end <= payload.len()).then_some(())?;
    let control_points = (at..pole_end)
        .step_by(16)
        .map(|at| FiniteVector::new(read_f64_array::<2>(payload, at)?.map(FiniteReal::get)))
        .collect::<Option<Vec<_>>>()?;
    at = pole_end;
    let ordinals = [
        wire::bytes::compact_int(payload, &mut at)?,
        wire::bytes::compact_int(payload, &mut at)?,
    ];
    let [lower, upper, one, zero] = read_f64_array::<4>(payload, at)?;
    at = at.checked_add(32)?;
    (one.get() == 1.0 && zero.get() == 0.0 && extensions_end(payload, at)).then_some(())?;
    let limits = KnotLane {
        knots,
        first_active,
    }
    .limits(ordinals, [lower.get(), upper.get()])?;
    let limits = [FiniteReal::new(limits[0])?, FiniteReal::new(limits[1])?];
    Some(B5Pcurve {
        object_id: record.object_id,
        surface,
        degree,
        distinct_knots,
        multiplicities,
        control_points,
        weights: None,
        parameter_range: Some(limits),
        parameterization: B5PcurveParameterization::Arcs {
            origin: first_active,
        },
        class_21_suffix_scalar: PositiveReal::new(upper.get()),
        lifted_endpoints: None,
    })
}

fn extensions_end(payload: &[u8], at: usize) -> bool {
    matches!(
        payload.get(at..),
        Some([0x00, 0x07] | [0x01, _, 0x00, 0x07] | [0x01, _, 0x01, _, 0x07])
    )
}
