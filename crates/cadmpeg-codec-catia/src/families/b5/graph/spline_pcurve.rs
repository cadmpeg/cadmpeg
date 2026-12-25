// SPDX-License-Identifier: Apache-2.0
//! Class-`21` B-spline pcurves of an object stream.

use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::units::FiniteVector;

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
    let mut at = 1;
    let surface = wire::tokens::object_ref(payload, &mut at)?;
    (payload.get(at) == Some(&0x01)).then_some(())?;
    at += 1;
    let degree = wire::bytes::compact_int(payload, &mut at)?;
    ((1..=5).contains(&degree) && payload.get(at..at + 2) == Some(&[0x01, 0x01])).then_some(())?;
    at += 2;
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
    for index in 0..knot_count {
        let multiplicity = wire::bytes::compact_int(payload, &mut at)?;
        let admitted = if index == 0 || index + 1 == knot_count {
            multiplicity == degree + 1
        } else {
            (1..=degree).contains(&multiplicity)
        };
        admitted.then_some(())?;
        expanded = expanded.checked_add(usize::try_from(multiplicity).ok()?)?;
        multiplicities.push(multiplicity);
    }
    let pole_count = expanded.checked_sub(usize::try_from(degree).ok()? + 1)?;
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
    at += 32;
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

/// Whether up to two end-extension descriptors and the terminal fill the
/// payload from `at`.
fn extensions_end(payload: &[u8], at: usize) -> bool {
    matches!(
        payload.get(at..),
        Some([0x00, 0x07] | [0x01, _, 0x00, 0x07] | [0x01, _, 0x01, _, 0x07])
    )
}

#[cfg(test)]
mod tests {
    use super::parse;
    use crate::families::b5::graph::{
        evaluate_pcurve, pcurve_parameter_domain, B5PcurveParameterization, B5Record,
    };
    use cadmpeg_ir::scalar::FiniteReal;

    /// A cubic with knots 1, 2, 4 and an interior multiplicity of two, which
    /// has six poles, over the limits that `ordinals` and `offsets` state.
    fn record(family: u8, ordinals: [u8; 2], offsets: [f64; 2], end: &[u8]) -> B5Record {
        let mut payload = vec![0x81, 0x87, 0x01, 0x0d, 0x01, 0x01, 0x0d, 0x01];
        for knot in [1.0_f64, 2.0, 4.0] {
            payload.extend_from_slice(&knot.to_le_bytes());
        }
        payload.extend_from_slice(&[0x11, 0x09, 0x11]);
        for [u, v] in [
            [0.0_f64, 0.0],
            [1.0, 2.0],
            [2.0, 2.0],
            [4.0, 2.0],
            [6.0, 0.0],
            [7.0, -1.0],
        ] {
            payload.extend_from_slice(&u.to_le_bytes());
            payload.extend_from_slice(&v.to_le_bytes());
        }
        payload.extend_from_slice(&ordinals);
        for value in [offsets[0], offsets[1], 1.0, 0.0] {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        payload.extend_from_slice(end);
        B5Record {
            offset: 0,
            family,
            class: 0x21,
            object_id: 9,
            payload,
        }
    }

    #[test]
    fn poles_are_interleaved_and_limits_count_from_knots() {
        for family in [0xa8, 0xb5] {
            let pcurve = parse(&record(
                family,
                [0x05, 0x09],
                [0.25, 1.5],
                &[0x01, 0x11, 0x00, 0x07],
            ))
            .expect("cubic pcurve");
            assert_eq!(pcurve.surface, 7);
            assert_eq!(pcurve.degree, 3);
            assert_eq!(pcurve.multiplicities, [4, 2, 4]);
            assert_eq!(pcurve.control_points.len(), 6);
            assert_eq!(
                pcurve.parameterization,
                B5PcurveParameterization::Arcs { origin: 0 }
            );
            assert_eq!(
                pcurve_parameter_domain(&pcurve).map(|range| range.map(FiniteReal::get)),
                Some([1.25, 3.5])
            );
            let ends = [1.0, 4.0].map(|parameter| {
                crate::test_support::with_service_context(|ctx| {
                    evaluate_pcurve(ctx, &pcurve, parameter)
                })
                .expect("evaluate")
                .expect("end")
            });
            assert_eq!(ends, [[0.0, 0.0], [7.0, -1.0]]);
        }
    }

    #[test]
    fn extension_descriptors_fill_the_frame() {
        for end in [
            &[0x00, 0x07][..],
            &[0x01, 0x11, 0x00, 0x07],
            &[0x01, 0x11, 0x01, 0x05, 0x07],
        ] {
            assert!(parse(&record(0xa8, [0x05, 0x09], [0.0, 2.0], end)).is_some());
        }
        for end in [&[0x07][..], &[0x01, 0x11, 0x07], &[0x00, 0x07, 0x00]] {
            assert!(parse(&record(0xa8, [0x05, 0x09], [0.0, 2.0], end)).is_none());
        }
        assert!(parse(&record(0xa8, [0x05, 0x09], [0.0, 2.5], &[0x00, 0x07])).is_none());
    }
}
