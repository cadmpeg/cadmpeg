// SPDX-License-Identifier: Apache-2.0

use crate::compact_matrix::CompactMatrix;
use crate::feature::maps::BodyDecision;
use crate::feature::motion::*;
use crate::feature::operation::{operands::FaceRead, Operation};
use crate::feature::tests::{test_feature, test_header};
use crate::feature::{parse_face_item, FACE_COLLECTION_TYPE};
use crate::pmdc::class_offsets::FACE_ITEM_TYPE;
use crate::pmdc::{PmDcListMetadata, PmDcReferenceList, PmDcU32List};
use crate::record_identity::{Located, RecordTypeId};
use crate::sketch::PmDcTransformPayload;
use crate::test_support::reference_list::{counted_list, reference_list_bytes};
use crate::test_support::test_fixtures::{content_at, parse};
use cadmpeg_test_support::ids::mint;

fn reference(index: u32) -> PmDcReference {
    PmDcReference::new(index, true).expect("valid synthetic motion")
}

fn list(indices: &[u32]) -> PmDcReferenceList {
    counted_list(2, indices.iter().copied().map(reference).collect())
}

fn property(ordinal: u32, kind: PmDcFeaturePropertyKind) -> PmDcFeatureProperty {
    let type_id = match &kind {
        PmDcFeaturePropertyKind::References { family, .. } => match family {
            PmDcFeatureReferenceFamily::ObjectCollection => crate::feature::OBJECT_COLLECTION_TYPE,
            PmDcFeatureReferenceFamily::TransformList => TRANSFORM_LIST_TYPE,
            PmDcFeatureReferenceFamily::BodySelection => BODY_SELECTION_TYPE,
            PmDcFeatureReferenceFamily::FaceCollection => FACE_COLLECTION_TYPE,
            PmDcFeatureReferenceFamily::FeatureDimensions => {
                crate::pmdc::class_offsets::FEATURE_DIMENSIONS_TYPE
            }
            _ => panic!("unused fixture family"),
        },
        PmDcFeaturePropertyKind::SurfaceBody { .. } => crate::feature::SURFACE_BODY_TYPE,
        PmDcFeaturePropertyKind::Boolean { .. } => crate::feature::BOOLEAN_TYPE,
        PmDcFeaturePropertyKind::FaceItem { .. } => FACE_ITEM_TYPE,
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::Motion,
            ..
        } => MOTION_MODE_TYPE,
        _ => panic!("unused fixture kind"),
    };
    Located::new(
        crate::feature::PmDcFeaturePropertyPayload {
            save_version_major: 19,
            header: test_header(),
            kind,
        },
        RecordTypeId::from_bytes(type_id),
        test_feature(0, 0, &[]).identity.segment_token.clone(),
        ordinal,
    )
}

fn matrix(rows: [[f64; 4]; 4]) -> PmDcTransform {
    Located::new(
        PmDcTransformPayload {
            save_version_major: 19,
            header: test_header(),
            prefix_present: false,
            matrix: CompactMatrix::try_from_rows(0, 0, rows).expect("valid synthetic motion"),
        },
        RecordTypeId::from_bytes(crate::pmdc::inventor_id(0x9087_4d18)),
        test_feature(0, 0, &[]).identity.segment_token.clone(),
        9,
    )
}

fn properties() -> Vec<PmDcFeatureProperty> {
    vec![
        property(
            1,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::ObjectCollection,
                items: list(&[4, 5]),
            },
        ),
        property(
            2,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::TransformList,
                items: list(&[10]),
            },
        ),
        property(
            3,
            PmDcFeaturePropertyKind::SurfaceBody {
                body: reference(101),
            },
        ),
        property(
            4,
            PmDcFeaturePropertyKind::SurfaceBody {
                body: reference(102),
            },
        ),
        property(
            8,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FeatureDimensions,
                items: list(&[]),
            },
        ),
    ]
}

fn decode_fixture<'a>(
    source: &PmDcFeature,
    properties: &'a [PmDcFeatureProperty],
    transforms: &[PmDcTransform],
) -> Option<Motion<'a>> {
    let properties = crate::record_identity::record_index(properties);
    let transforms = crate::record_identity::record_index(transforms);
    decode(source, &properties, &transforms)
}

#[test]
fn one_transform_moves_every_selected_persistent_body_in_millimetres() {
    let source = test_feature(0, 3, &[(0, 1), (1, 2), (2, 8)]);
    let props = properties();
    let transforms = [matrix([
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, -2.0],
        [0.0, 0.0, 1.0, 3.0],
        [0.0, 0.0, 0.0, 1.0],
    ])];
    let motion = decode_fixture(&source, &props, &transforms).expect("valid synthetic motion");
    let Operation::MoveBody {
        bodies,
        translation,
        rotation,
        copies,
    } = motion.operation
    else {
        panic!("body move")
    };
    let BodyDecision::Local { names, native } = bodies.decision else {
        panic!("local bodies")
    };
    assert_eq!(names, [props[2].id(), props[3].id()]);
    assert_eq!(native, props[0].id());
    assert_eq!(translation.get(), Vector3::new(10.0, -20.0, 30.0));
    assert!(rotation.is_none());
    assert_eq!(copies, 0);
}

fn apply_motion(point: Vector3, translation: FiniteVector3, rotation: &Turn) -> Vector3 {
    let a = rotation.direction.get();
    let angle = rotation.angle.get();
    let c = angle.cos();
    let s = angle.sin();
    let dot = a.x * point.x + a.y * point.y + a.z * point.z;
    Vector3::new(
        c * point.x
            + s * (a.y * point.z - a.z * point.y)
            + (1.0 - c) * dot * a.x
            + translation.get().x,
        c * point.y
            + s * (a.z * point.x - a.x * point.z)
            + (1.0 - c) * dot * a.y
            + translation.get().y,
        c * point.z
            + s * (a.x * point.y - a.y * point.x)
            + (1.0 - c) * dot * a.z
            + translation.get().z,
    )
}

#[test]
fn axis_angle_and_translation_preserve_rotation_about_an_offset_axis() {
    let (translation, rotation) = rigid_motion([
        [0.0, -1.0, 0.0, 2.0],
        [1.0, 0.0, 0.0, -2.0],
        [0.0, 0.0, 1.0, 1.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .expect("valid synthetic motion");
    let rotation = rotation.expect("valid synthetic motion");
    assert_eq!(rotation.origin, FinitePoint3::ZERO);
    assert!((rotation.angle.get() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    let reached = apply_motion(Vector3::new(10.0, 20.0, 30.0), translation, &rotation);
    assert!((reached.x - 0.0).abs() < 1e-12);
    assert!((reached.y + 10.0).abs() < 1e-12);
    assert!((reached.z - 40.0).abs() < 1e-12);
}

#[test]
fn half_turns_and_small_rotations_do_not_lose_the_axis() {
    for axis in 0..3 {
        let mut rows = Transform::identity().rows();
        for (row, values) in rows.iter_mut().enumerate().take(3) {
            if row != axis {
                values[row] = -1.0;
            }
        }
        let (_, rotation) = rigid_motion(rows).expect("valid synthetic motion");
        let rotation = rotation.expect("valid synthetic motion");
        assert!((rotation.angle.get() - std::f64::consts::PI).abs() < 1e-12);
        let expected = [0, 1, 2].map(|i| if i == axis { 1.0 } else { 0.0 });
        let actual = rotation.direction.get();
        assert_eq!([actual.x, actual.y, actual.z], expected);
    }
    let angle = 1e-12_f64;
    let (c, s) = (angle.cos(), angle.sin());
    let (_, rotation) = rigid_motion([
        [c, -s, 0.0, 0.0],
        [s, c, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .expect("valid synthetic motion");
    assert!((rotation.expect("valid synthetic motion").angle.get() - angle).abs() < 1e-24);
}

#[test]
fn non_rigid_non_affine_and_overflowing_motions_stay_native() {
    for rows in [
        [
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        [
            [2.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0, 1.0],
        ],
        [
            [1.0, 0.0, 0.0, f64::MAX],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    ] {
        assert!(rigid_motion(rows).is_none());
    }
}

#[test]
fn face_items_require_minus_one_only_after_nonempty_lists() {
    for indices in [vec![], vec![71]] {
        let mut bytes = content_at(5, 25, &[-1, 7]);
        bytes.extend(reference_list_bytes(&indices));
        assert_eq!(
            parse(&bytes, |ctx, view| parse_face_item(ctx, view, 25)).is_ok(),
            indices.is_empty()
        );
        for terminal in [i32::MIN, -2, 0, 1, i32::MAX, -1] {
            let mut with_terminal = bytes.clone();
            with_terminal.extend(terminal.to_le_bytes());
            assert_eq!(
                parse(&with_terminal, |ctx, view| parse_face_item(ctx, view, 25)).is_ok(),
                !indices.is_empty() && terminal == -1
            );
        }
    }
}

#[test]
fn a_face_translation_keeps_the_face_selection_and_affected_body_distinct() {
    let source = test_feature(0, 13, &[(0, 1), (1, 2), (8, 5), (9, 8), (11, 6), (12, 9)]);
    let mut props = properties();
    props[0] = property(
        1,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::FaceCollection,
            items: list(&[8]),
        },
    );
    props[1] = property(
        2,
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::Motion,
            type_value: 2,
            value: 2,
        },
    );
    props.extend([
        property(
            5,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::BodySelection,
                items: list(&[4]),
            },
        ),
        property(
            6,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: true,
            },
        ),
        property(
            7,
            PmDcFeaturePropertyKind::FaceItem {
                index_references: PmDcU32List::new(
                    2,
                    Some(PmDcListMetadata::U32([1, 0x1000_0000])),
                    vec![71],
                )
                .expect("valid synthetic motion"),
            },
        ),
    ]);
    let transforms = [matrix([
        [1.0, 0.0, 0.0, 2.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])];
    let motion = decode_fixture(&source, &props, &transforms).expect("valid synthetic motion");
    assert_eq!(motion.bodies, [props[2].id()]);
    let Operation::MoveFaces {
        faces: FaceRead::Native(native),
        distance,
        direction,
    } = motion.operation
    else {
        panic!("face translation")
    };
    assert_eq!(native, props[0].id());
    assert_eq!(distance.get(), 20.0);
    assert_eq!(*direction.as_raw(), Vector3::new(1.0, 0.0, 0.0));
    let face_item = props.pop().expect("synthetic face item");
    props.push(property(
        7,
        PmDcFeaturePropertyKind::FaceItem {
            index_references: PmDcU32List::new(2, None, vec![])
                .expect("valid empty native selection"),
        },
    ));
    assert!(decode_fixture(&source, &props, &transforms).is_none());
    props.pop();
    props.push(face_item);
    props[1] = property(
        2,
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::Motion,
            type_value: 2,
            value: 3,
        },
    );
    assert!(decode_fixture(&source, &props, &transforms).is_none());
}

#[test]
fn quaternion_branches_preserve_a_non_coordinate_rotation_axis() {
    let a = Vector3::from(
        UnitVector3::normalized(Vector3::new(1.0, 2.0, 3.0)).expect("valid synthetic motion"),
    );
    for angle in [
        1e-12,
        0.3,
        std::f64::consts::PI - 1e-8,
        std::f64::consts::PI,
        std::f64::consts::PI + 1e-8,
        4.0,
        -0.7,
    ] {
        let (s, c) = angle.sin_cos();
        let k = 1.0 - c;
        let rows = [
            [
                c + a.x * a.x * k,
                a.x * a.y * k - a.z * s,
                a.x * a.z * k + a.y * s,
                1.0,
            ],
            [
                a.y * a.x * k + a.z * s,
                c + a.y * a.y * k,
                a.y * a.z * k - a.x * s,
                -2.0,
            ],
            [
                a.z * a.x * k - a.y * s,
                a.z * a.y * k + a.x * s,
                c + a.z * a.z * k,
                3.0,
            ],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let (translation, rotation) = rigid_motion(rows).expect("valid synthetic motion");
        let rotation = rotation.expect("valid synthetic motion");
        let reached = apply_motion(Vector3::new(2.0, -3.0, 5.0), translation, &rotation);
        let expected =
            rows.map(|r| r[0] * 2.0 - r[1] * 3.0 + r[2] * 5.0 + r[3] * crate::units::MM_PER_CM);
        for (actual, expected) in [reached.x, reached.y, reached.z].into_iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-10);
        }
    }
}

#[test]
fn each_body_motion_class_resolves_the_same_wrapper_join() {
    let source = test_feature(0, 3, &[(0, 1), (1, 2), (2, 8)]);
    let props = properties();
    let transforms = [matrix([
        [0.0, -1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 2.0],
        [0.0, 0.0, 1.0, 3.0],
        [0.0, 0.0, 0.0, 1.0],
    ])];
    let index = crate::feature::tests::test_projection_index(
        &props,
        &[],
        &[],
        &[],
        &[],
        &[],
        &transforms,
        &[],
    );
    let first = mint::<cadmpeg_ir::ids::BodyId>("test:model:body#first");
    let second = mint::<cadmpeg_ir::ids::BodyId>("test:model:body#second");
    let joins = [
        (props[2].id(), first.clone()),
        (props[3].id(), second.clone()),
    ]
    .into();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("decode context");
    for class in [MOVE_CLASS_ID, MOVE_BODY_CLASS_ID, ROTATE_CLASS_ID] {
        let label = crate::feature::tests::test_label(0, 1, class, &[]);
        let mut losses = Vec::new();
        let result = crate::feature::motion::project(&ctx, &source, &label, &index, &mut losses)
            .expect("admitted body motion")
            .expect("project body motion");
        assert!(losses.is_empty());
        let mut operation = decode_fixture(&source, &props, &transforms)
            .expect("body motion")
            .operation;
        operation.resolve(&joins, &std::collections::HashSet::new(), None, false);
        let Operation::MoveBody {
            bodies, rotation, ..
        } = operation
        else {
            panic!("resolved body motion")
        };
        let BodyDecision::Named { bodies, native } = bodies.decision else {
            panic!("named bodies")
        };
        assert_eq!(bodies, [first.clone(), second.clone()]);
        assert_eq!(native, props[0].id());
        assert!(rotation.is_some());
        assert_eq!(
            result
                .bodies
                .iter()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                .collect::<Vec<_>>(),
            [props[2].id(), props[3].id()]
        );
    }
}

#[test]
fn refused_motion_emits_loss_note() {
    let source = test_feature(0, 3, &[(0, 1), (1, 2), (2, 8)]);
    let props = properties();
    let index =
        crate::feature::tests::test_projection_index(&props, &[], &[], &[], &[], &[], &[], &[]);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("decode context");
    let label = crate::feature::tests::test_label(0, 1, MOVE_CLASS_ID, &[]);
    let mut losses = Vec::new();
    assert!(crate::feature::motion::project(&ctx, &source, &label, &index, &mut losses).is_none());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::InventorLossCode::FeatureMotionOperandsNative.kind()
    );
}
