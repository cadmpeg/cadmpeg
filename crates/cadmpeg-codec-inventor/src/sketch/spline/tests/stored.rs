// SPDX-License-Identifier: Apache-2.0

use super::super::*;
use super::open::{index, mutate_spline};
use crate::pmdc::{PmDcListMetadata, PmDcU32List};
use crate::test_support::sketch_curves::stored_spline_entities;

fn order_list(values: Vec<u32>) -> PmDcU32List {
    let metadata = if values.is_empty() {
        None
    } else {
        Some(PmDcListMetadata::U32([2, 0]))
    };
    PmDcU32List::new(2, metadata, values).expect("point values")
}

#[test]
fn stored_spline_refuses_broken_order_lists() {
    let changes: &[fn(&mut SplineRecord)] = &[
        |s| s.point_values = order_list(Vec::new()),
        |s| s.point_values = order_list(vec![0]),
        |s| s.point_values = order_list(vec![0, 0]),
        |s| s.point_values = order_list(vec![0, 2]),
        |s| s.point_values = order_list(vec![0, u32::MAX]),
    ];
    for (number, change) in changes.iter().enumerate() {
        let mut entities = stored_spline_entities();
        mutate_spline(&mut entities, change);
        assert!(
            resolved_curve(&entities[2], &index(&entities)).is_none(),
            "order control {number}"
        );
        let losses = crate::sketch::curve::native_losses(&entities);
        assert_eq!(losses.len(), 1, "order control {number}");
        assert_eq!(
            losses[0].code.local_code(),
            crate::loss::InventorLossCode::SketchSplineCurveNative.code()
        );
        assert!(losses[0].message.contains("spline endpoint references"));
    }
}

#[test]
fn stored_spline_refuses_a_trimmed_interval() {
    let mut entities = stored_spline_entities();
    mutate_spline(&mut entities, |data| {
        data.primary.interval[1] = FiniteReal::new(0.5).expect("interval");
        data.secondary = data.primary.clone();
    });
    assert!(resolved_curve(&entities[2], &index(&entities)).is_none());
    let losses = crate::sketch::curve::native_losses(&entities);
    assert_eq!(losses.len(), 1);
    assert!(losses[0].message.contains("trims the stored curve"));
}

#[test]
fn stored_spline_refuses_unequal_arrays_and_mismatched_ends() {
    let mut entities = stored_spline_entities();
    mutate_spline(&mut entities, |data| {
        data.secondary.poles[1][0] = FiniteReal::ONE;
    });
    assert!(resolved_curve(&entities[2], &index(&entities)).is_none());
    let losses = crate::sketch::curve::native_losses(&entities);
    assert_eq!(losses.len(), 1);
    assert!(losses[0]
        .message
        .contains("primary and secondary arrays differ"));

    let mut entities = stored_spline_entities();
    entities[1].edit(|payload| {
        let PmDcSketchEntityKind::Point { position, .. } = &mut payload.kind else {
            panic!("point");
        };
        position[0] = FiniteReal::ONE;
    });
    assert!(resolved_curve(&entities[2], &index(&entities)).is_none());
    let losses = crate::sketch::curve::native_losses(&entities);
    assert_eq!(losses.len(), 1);
    assert!(losses[0].message.contains("endpoint positions differ"));
}

#[test]
fn closed_stored_spline_requires_matching_order_poles_and_endpoint_position() {
    for change in 0..3 {
        let mut entities = crate::test_support::sketch_curves::closed_stored_spline_entities();
        match change {
            0 => mutate_spline(&mut entities, |data| {
                data.primary.poles[3][0] = FiniteReal::ONE;
                data.secondary = data.primary.clone();
            }),
            1 => mutate_spline(&mut entities, |data| {
                data.point_values = order_list(vec![0, 1]);
            }),
            _ => entities[0].edit(|payload| {
                let PmDcSketchEntityKind::Point { position, .. } = &mut payload.kind else {
                    panic!("point");
                };
                position[0] = FiniteReal::ONE;
            }),
        }
        assert!(resolved_curve(&entities[2], &index(&entities)).is_none());
    }
}

#[test]
fn two_points_at_the_common_pole_keep_the_stored_spline_periodic() {
    let mut entities = crate::test_support::sketch_curves::closed_stored_spline_entities();
    mutate_spline(&mut entities, |data| {
        data.point_values = order_list(vec![0, 1]);
    });
    let PmDcSketchEntityKind::Point { position: seam, .. } = entities[0].kind.clone() else {
        panic!("first point");
    };
    entities[1].edit(|payload| {
        let PmDcSketchEntityKind::Point { position, .. } = &mut payload.kind else {
            panic!("second point");
        };
        *position = seam;
    });
    let curve = resolved_curve(&entities[2], &index(&entities)).expect("closed stored spline");
    assert!(curve.periodic());
}
