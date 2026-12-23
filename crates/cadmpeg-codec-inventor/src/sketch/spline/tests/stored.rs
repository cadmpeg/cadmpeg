// SPDX-License-Identifier: Apache-2.0

use super::super::*;
use super::open::{assert_cubic_projects, index, mutate_spline};
use crate::pmdc::{PmDcListMetadata, PmDcReference, PmDcU32List};
use crate::test_support::sketch_curves::{
    open_cubic_entities, stored_spline_bytes, stored_spline_entities,
};
use crate::test_support::truncation::assert_exact_frame;

fn order_list(values: Vec<u32>) -> PmDcU32List {
    let metadata = if values.is_empty() {
        None
    } else {
        Some(PmDcListMetadata::U32([2, 0]))
    };
    PmDcU32List::new(2, metadata, values).expect("point values")
}

#[test]
fn stored_spline_projects_its_primary_block_through_the_order_list() {
    assert_cubic_projects(&stored_spline_entities(), "stored spline");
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
fn stored_spline_refuses_end_points_of_another_sketch_or_version() {
    let mut entities = stored_spline_entities();
    entities[0].edit(|payload| {
        payload.sketch = PmDcReference::from_packed(9);
    });
    assert!(resolved_curve(&entities[2], &index(&entities)).is_none());

    let mut entities = stored_spline_entities();
    entities[0].edit(|payload| payload.save_version_major = 23);
    assert!(resolved_curve(&entities[2], &index(&entities)).is_none());
}

#[test]
fn open_cubic_without_reference_flags_projects_through_the_stored_curve() {
    let mut entities = open_cubic_entities();
    entities[2].edit(|payload| payload.entity_flags = 0);
    let sources = index(&entities);
    let curve = resolved_curve(&entities[2], &sources).expect("stored curve");
    assert_eq!(curve.degree(), 3);
    assert!(!curve.periodic());
    assert_eq!(curve.knots().as_slice(), &[0., 0., 0., 0., 1., 1., 1., 1.]);
    assert!(crate::sketch::curve::native_losses(&entities).is_empty());
}

#[test]
fn stored_spline_payload_refuses_every_truncation_and_suffix() {
    assert_exact_frame(&stored_spline_bytes(), |bytes| {
        crate::test_support::test_fixtures::parse(bytes, |ctx, source| {
            parse(ctx, source, 29).is_err()
        })
    });
}

#[test]
fn stored_spline_payload_refuses_a_gate_beyond_one() {
    let bytes = crate::test_support::sketch_curves::stored_spline_bytes_with_gate(2);
    crate::test_support::test_fixtures::parse(&bytes, |ctx, source| {
        assert!(parse(ctx, source, 29).is_err());
    });
}

#[test]
fn a_closed_point_order_proves_the_stored_spline_periodic() {
    let entities = crate::test_support::sketch_curves::closed_stored_spline_entities();
    let curve = resolved_curve(&entities[2], &index(&entities)).expect("closed stored spline");
    assert!(curve.periodic());
    assert_eq!(
        curve.control_points().first(),
        curve.control_points().last()
    );
    assert!(crate::sketch::curve::native_losses(&entities).is_empty());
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
