// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::body::tests::{group, names, scope, Document};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::identity::{Located, ReferenceRun};
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::report::loss::LossNote;

const TRANSFORM_RECORD: u32 = 200;
const GROUP_RECORD: u32 = 100;

/// A Move Face scope whose ordered reference table is `table`, marking
/// `GROUP_RECORD` as its face group and `TRANSFORM_RECORD` as its transform.
fn move_scope(rows: [[f64; 4]; 4], table: &[u32]) -> DesignParameterScope {
    let mut scope = scope(DesignFeatureKind::MoveFace);
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(table.to_vec());
            draft.layout_fixture_frame();
        })
        .unwrap();
    let DesignScopePayloadMut::MoveFace(slot) = scope.payload_mut() else {
        panic!("move face scope")
    };
    *slot = Some(DesignMoveOperation {
        transform: json::from_value(cadmpeg_core::json!(rows)).unwrap(),
        transform_record_index: TRANSFORM_RECORD,
        face_group: Some(Located {
            value: GROUP_RECORD,
            offset: 0,
        }),
        ..DesignMoveOperation::default()
    });
    scope
}

fn stated(rows: [[f64; 4]; 4], table: &[u32]) -> (MoveFaces, bool, Vec<LossNote>) {
    let stated = Document::new([move_scope(rows, table)])
        .groups([group(
            0,
            GROUP_RECORD,
            &[101, 102],
            DesignOperandRole::ROLE_0X10,
        )])
        .stated();
    let FeatureOperation::MoveFaces(ref moved) = stated.operation else {
        panic!("expected a face move")
    };
    ((**moved).clone(), stated.marked, stated.losses)
}

const IDENTITY: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

#[test]
fn a_pure_translation_states_its_direction_and_distance_in_millimetres() {
    let mut rows = IDENTITY;
    rows[0][3] = 0.3;
    rows[1][3] = 0.4;
    let (moved, marked, losses) = stated(rows, &[GROUP_RECORD, 101, 102, TRANSFORM_RECORD]);
    assert!(!marked);
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [
            F3dLossCode::FeatureMoveFaceSelectionUnbound.kind(),
            F3dLossCode::FeatureMoveFaceMatrixAssumed.kind(),
            F3dLossCode::FeatureDesignOperandNative.kind(),
        ]
    );
    assert_eq!(names(&moved.faces), [101, 102]);
    let [TransformStep::Translate {
        direction,
        distance: Some(Dimension::Literal(distance)),
    }] = moved.transformation.steps.as_slice()
    else {
        panic!("expected one translation")
    };
    let direction = *direction.resolved.expect("resolved direction").as_raw();
    assert!((direction.x - 0.6).abs() < 1e-12 && (direction.y - 0.8).abs() < 1e-12);
    assert!(direction.z.abs() < 1e-12);
    assert!((distance.get() - 5.0).abs() < 1e-9);
    let resolved = moved.transformation.resolved.expect("composed transform");
    assert!((resolved.affine_rows()[0][3] - 3.0).abs() < 1e-9);
    assert!((resolved.affine_rows()[1][3] - 4.0).abs() < 1e-9);
}

#[test]
fn a_quarter_turn_about_a_line_states_its_axis_and_angle() {
    // A quarter turn about the z axis through the point (1, 0, 0) cm.
    let rows = [
        [0.0, -1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, -1.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let (moved, marked, losses) = stated(rows, &[GROUP_RECORD, 101, 102, TRANSFORM_RECORD]);
    assert!(!marked);
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [
            F3dLossCode::FeatureMoveFaceSelectionUnbound.kind(),
            F3dLossCode::FeatureMoveFaceMatrixAssumed.kind(),
            F3dLossCode::FeatureDesignOperandNative.kind(),
        ]
    );
    let [TransformStep::Rotate {
        axis,
        angle: Some(Dimension::Literal(angle)),
    }] = moved.transformation.steps.as_slice()
    else {
        panic!("expected one rotation")
    };
    let axis = axis.resolved.as_ref().expect("resolved axis");
    let direction = *axis.direction.as_raw();
    assert!(direction.x.abs() < 1e-12 && direction.y.abs() < 1e-12);
    assert!((direction.z.abs() - 1.0).abs() < 1e-12);
    assert!((angle.get().abs() - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    let origin = axis.origin.get();
    assert!((origin.x - 10.0).abs() < 1e-9 && origin.y.abs() < 1e-9);
}

#[test]
fn a_half_turn_about_a_negative_axis_states_its_axis_and_angle() {
    // 180 degrees about -Z through the point (1, 2, 0) cm, with the sine that
    // `sin(PI)` leaves.
    let (sine, cosine) = std::f64::consts::PI.sin_cos();
    let rows = [
        [cosine, sine, 0.0, 2.0],
        [-sine, cosine, 0.0, 4.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let (moved, _, _) = stated(rows, &[GROUP_RECORD, 101, 102, TRANSFORM_RECORD]);
    let [TransformStep::Rotate {
        axis,
        angle: Some(Dimension::Literal(angle)),
    }] = moved.transformation.steps.as_slice()
    else {
        panic!("expected one rotation")
    };
    let axis = axis.resolved.as_ref().expect("resolved axis");
    assert!((axis.direction.as_raw().z.abs() - 1.0).abs() < 1e-12);
    assert!((angle.get().abs() - std::f64::consts::PI).abs() < 1e-9);
    let origin = axis.origin.get();
    assert!((origin.x - 10.0).abs() < 1e-9 && (origin.y - 20.0).abs() < 1e-9);
}

#[test]
fn a_motion_that_is_neither_a_translation_nor_a_turn_stays_a_fixed_matrix() {
    // A turn about the z axis whose translation has a component along the axis.
    let rows = [
        [0.0, -1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.2],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let (moved, _, _) = stated(rows, &[GROUP_RECORD, 101, 102, TRANSFORM_RECORD]);
    let [TransformStep::Fixed(transform)] = moved.transformation.steps.as_slice() else {
        panic!("expected a fixed matrix")
    };
    assert!((transform.affine_rows()[2][3] - 2.0).abs() < 1e-9);
}

#[test]
fn a_reflection_is_not_a_step_and_leaves_the_motion_unread() {
    let mut rows = IDENTITY;
    rows[0][0] = -1.0;
    let (moved, _, losses) = stated(rows, &[GROUP_RECORD, 101, 102, TRANSFORM_RECORD]);
    assert!(matches!(
        moved.transformation.steps.as_slice(),
        [TransformStep::Native(_)]
    ));
    assert!(moved.transformation.resolved.is_none());
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [
            F3dLossCode::FeatureMoveFaceSelectionUnbound.kind(),
            F3dLossCode::FeatureDesignOperandNative.kind(),
            F3dLossCode::FeatureDesignOperandOmitted.kind(),
        ]
    );
}

#[test]
fn the_faces_that_the_history_selects_are_the_moved_faces_with_their_geometry() {
    use crate::history_records::{AsmHistoricalFaceSample, HistoricalFaceSurface};
    use cadmpeg_ir::design::selection::{Anchor, PickTarget};
    let mut rows = IDENTITY;
    rows[2][3] = 0.1;
    let table = [GROUP_RECORD, 101, 102, TRANSFORM_RECORD];
    let document = Document::new([move_scope(rows, &table)]).groups([group(
        0,
        GROUP_RECORD,
        &[101, 102],
        DesignOperandRole::ROLE_0X10,
    )]);
    let feature = document.id();
    let prefix = crate::ids::feature_input_prefix(&feature, 7);
    let plane = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 1.0),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let geometry = |slot| AsmHistoricalFaceSample {
        face: slot,
        surface: HistoricalFaceSurface::Plane(plane),
        reversed: false,
    };
    let geometry = [geometry(3), geometry(5), geometry(9)];
    let mut selection = crate::design_v11::selections::selection(
        [3, 5]
            .into_iter()
            .map(|slot| {
                let mut pick =
                    crate::design_v11::read::named(PickTarget::Native { within: None }, slot);
                pick.witness = geometry
                    .iter()
                    .find(|sample| sample.face == slot)
                    .map(crate::design_v11::selections::face_witness);
                pick
            })
            .collect(),
    )
    .unwrap();
    selection.at = Anchor::Native(cadmpeg_ir::design::names::NativeName::text(
        cadmpeg_ir::codec_id!("f3d"),
        NonBlankString::new(crate::ids::history_input_state_id(&prefix).as_str()).unwrap(),
    ));
    selection.native = Some(vec!["native".to_owned()].try_into().unwrap());
    let stated = document
        .held_operation(FeatureOperation::Offset(Box::new(
            cadmpeg_ir::design::ops::dressup::Offset {
                sets: vec![cadmpeg_ir::design::ops::dressup::OffsetSet {
                    faces: selection,
                    distance: Some(Dimension::Literal(
                        cadmpeg_ir::scalar::Length::new(1.0).unwrap(),
                    )),
                }],
                result: cadmpeg_ir::design::ops::dressup::OffsetResult::Move {},
                join: None,
                face_meeting: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            },
        )))
        .stated();
    let FeatureOperation::MoveFaces(ref moved) = stated.operation else {
        panic!("expected a face move")
    };
    let picks = crate::design_v11::body::tests::picks(&moved.faces);
    assert_eq!(picks.len(), 2);
    assert!(picks.iter().all(|pick| pick.witness.is_some()));
    assert!(!stated.lost("the moved faces"));
}
