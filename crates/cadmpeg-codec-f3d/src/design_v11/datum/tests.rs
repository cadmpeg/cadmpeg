// SPDX-License-Identifier: Apache-2.0
use super::super::body::tests::{scope, Document};
use super::*;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignJointOriginReference, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::identity::ReferenceRun;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::math::{Point3, Vector3};
mod offset_work_plane;
const ROWS: [[f64; 4]; 4] = [
    [0.0, -1.0, 0.0, 1.0],
    [1.0, 0.0, 0.0, -2.0],
    [0.0, 0.0, 1.0, 3.0],
    [0.0, 0.0, 0.0, 1.0],
];
fn origin_scope(rows: [[f64; 4]; 4], reference: Option<u32>) -> DesignParameterScope {
    let mut scope = scope(DesignFeatureKind::JointOrigin);
    let DesignScopePayloadMut::JointOrigin(stored) = scope.payload_mut() else {
        panic!("joint origin scope")
    };
    *stored = Some(DesignJointOriginTransform {
        joint_origin_transform: SketchPlacementMatrix::try_from(rows).unwrap(),
        joint_origin_transform_offset: 60,
        reference: reference.map(|record| DesignJointOriginReference {
            joint_origin_reference: record,
            joint_origin_reference_offset: 46,
        }),
        carrier: None,
    });
    scope
}
fn with_members(mut scope: DesignParameterScope, members: Vec<u32>) -> DesignParameterScope {
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(members);
            draft.layout_fixture_references();
        })
        .unwrap();
    scope
}

fn codes(losses: &[LossNote]) -> Vec<&str> {
    let native = F3dLossCode::FeatureDesignOperandNative.kind();
    let losses = losses.iter().filter(|loss| loss.code != native);
    losses.map(|loss| loss.code.local_code()).collect()
}

mod compact_angle_plane;
mod derivation_datums;
mod edge_reference_list;
mod foreign_offset_parent;
mod line_angle_plane;
mod one_selection_work_plane;
mod path_work_plane;
mod sketch_normal_axis;
mod sketch_points;
mod three_point_plane;
mod work_point_origin_plane;
mod work_point_rules;

/// f3d.md: the plane entity stores the plane in the component of the feature.
#[test]
fn a_work_plane_states_the_frame_of_its_plane_entity() {
    let mut scope = scope(DesignFeatureKind::WorkPlane);
    scope.with_work_plane_transform(SketchPlacementMatrix::IDENTITY);
    scope
        .work_plane_frame_mut()
        .unwrap()
        .work_plane_component_transform = Some(SketchPlacementMatrix::try_from(ROWS).unwrap());
    let FeatureOperation::Datum(datum) = Document::new([scope]).stated().operation else {
        panic!("expected a datum")
    };
    let DatumElement::Plane(plane) = datum.element else {
        panic!("expected a plane")
    };
    let resolved = plane.resolved.expect("the plane has a frame");
    assert_eq!(resolved.origin.get(), Point3::new(10.0, -20.0, 30.0));
    assert_eq!(*resolved.normal.as_raw(), Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(*resolved.x_axis.as_raw(), Vector3::new(0.0, 1.0, 0.0));
}

#[test]
fn a_joint_origin_states_its_frame_and_leaves_its_input_unread() {
    let scope = with_members(origin_scope(ROWS, Some(42)), vec![11, 12]);
    let stated = Document::new([scope]).stated();
    assert!(!stated.marked);
    assert_eq!(
        codes(&stated.losses),
        ["feature.coordinate-system-construction-native"]
    );
    let FeatureOperation::Datum(datum) = stated.operation else {
        panic!("expected a datum")
    };
    for (key, record) in [("f3d:reference:0", 11), ("f3d:reference:1", 12)] {
        assert_eq!(
            datum.native_options[key],
            NativeOption::Integer(Dimension::Literal(record))
        );
    }
    let DatumElement::Frame(frame) = datum.element else {
        panic!("expected a frame")
    };
    let resolved = frame.resolved.unwrap();
    assert_eq!(resolved.origin.get(), Point3::new(10.0, -20.0, 30.0));
    assert_eq!(*resolved.x_axis.as_raw(), Vector3::new(0.0, 1.0, 0.0));
    assert_eq!(*resolved.y_axis.as_raw(), Vector3::new(-1.0, 0.0, 0.0));
    assert_eq!(*resolved.z_axis.as_raw(), Vector3::new(0.0, 0.0, 1.0));
    let [input] = frame.inputs.as_slice() else {
        panic!("one input")
    };
    assert!(input.role.is_none());
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("a selection")
    };
    assert!(matches!(selection.picks, Picks::Unread));
}

#[test]
fn a_joint_origin_without_a_right_handed_frame_is_not_stated() {
    let mut mirrored = ROWS;
    mirrored[2][2] = -1.0;
    for scope in [
        scope(DesignFeatureKind::JointOrigin),
        origin_scope(mirrored, Some(42)),
    ] {
        let stated = Document::new([scope]).stated();
        assert_eq!(
            codes(&stated.losses),
            ["feature.coordinate-system-frame-unresolved"]
        );
        assert!(matches!(
            stated.operation,
            FeatureOperation::Unresolved { .. }
        ));
    }
}

#[test]
fn a_bound_work_plane_states_its_frame_and_an_unbound_one_stays_unresolved() {
    use crate::design::decode::placement_construction::work_planes::bind;

    let placement = crate::test_support::work_plane::placements().remove(0);
    for admitted in [true, false] {
        let mut scopes = vec![crate::test_support::work_plane::scope(&placement)];
        let placements = if admitted {
            vec![placement.clone()]
        } else {
            Vec::new()
        };
        let losses = bind(&mut scopes, &placements);
        assert_eq!(losses.len(), usize::from(!admitted));
        if !admitted {
            assert_eq!(losses[0].code, F3dLossCode::WorkPlaneFrameUnbound.kind());
        }
        let stated = Document::new(scopes).stated();
        if admitted {
            let FeatureOperation::Datum(datum) = stated.operation else {
                panic!("a work plane")
            };
            let DatumElement::Plane(plane) = datum.element else {
                panic!("a plane")
            };
            assert!(plane.resolved.is_some());
        } else {
            assert!(matches!(
                stated.operation,
                FeatureOperation::Unresolved { .. }
            ));
        }
    }
}

#[test]
fn an_angle_work_plane_states_its_origin_axis_and_its_angle_to_the_origin_plane() {
    use crate::design::decode::placement_construction::work_planes::bind;
    use crate::design_v11::parameters::OwnerPlace;
    use cadmpeg_f3d_native::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
    use cadmpeg_f3d_native::records::feature::path_features::pipe::{RECIPE_GUID, SELECTION_BASE};
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignWorkPlaneInput, DesignWorkPlaneInputSelection,
    };
    use cadmpeg_f3d_native::records::placement_construction::PlacementReference;
    use cadmpeg_ir::design::construction::InputRole;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    use cadmpeg_ir::scalar::FiniteReal;

    type Roles = &'static [(Relation, i64, bool)];
    enum Expect {
        Compact,
        Roles(Roles, Option<&'static str>),
        Reason(&'static str),
    }
    #[derive(Clone, Copy, PartialEq)]
    enum Stored {
        Turned,
        Negated,
        Reversed,
        Moved,
        Tilted(f64),
        Swung(f64),
        Fixture,
    }
    #[derive(Clone, Copy, PartialEq)]
    enum Alter {
        Compact,
        Nothing,
        PlaneReferences,
        EdgeReferences,
        FrameReference,
        PlacementFirst,
        ValueTarget,
        ExtraOffsetUnowned,
        ExtraOffsetOtherOwner,
        ExtraOffsetNamed,
        OneInput,
        Flip,
        TwoRegistrations,
        InputVersion,
        InputBase,
        DuplicateSelection,
        RecipeVersion,
        RecipeBase,
        RecipeTwice,
    }
    struct Case {
        selections: Option<[u64; 2]>,
        input_guid: &'static str,
        recipes: [bool; 2],
        rotate: Option<f64>,
        extra: f64,
        values: bool,
        table_extra: bool,
        alter: Alter,
        stored: Stored,
        angular: Option<f64>,
        expect: Expect,
    }

    const ROTATE: u32 = 408;
    const FIRST: u32 = 410;
    const SECOND: u32 = 415;
    const EXTRA: u32 = 427;
    const SELECTION_GUID: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";
    const ORIGIN: u64 = 500;
    const Y_AXIS: u64 = ORIGIN + 1;
    const X_AXIS: u64 = ORIGIN;
    const Z_AXIS: u64 = ORIGIN + 2;
    const XY_PLANE: u64 = ORIGIN + 3;
    const XZ_PLANE: u64 = ORIGIN + 4;
    const YZ_PLANE: u64 = ORIGIN + 5;
    const OTHER_EXTRA: u32 = 430;
    const AXIS_FIRST: Roles = &[
        (Relation::Coincident, 410, false),
        (Relation::Angle, 415, true),
    ];
    const PLANE_FIRST: Roles = &[
        (Relation::Angle, 410, true),
        (Relation::Coincident, 415, false),
    ];
    const NOT_ORIGIN: &str =
        "an input is neither a recipe selection nor an entity selection of one origin axis or plane";
    const TABLE: &str = "its reference table is not the RotateAngle owner";
    const REFERENCES: &str = "its placement names references that the rule does not read";
    const NOT_IN_PLANE: &str = "its origin axis does not lie in its origin plane";
    const FRAME: Option<&str> =
        Some("but its solved frame does not hold its origin axis at the RotateAngle value");
    const CHECKED: Option<&str> = None;
    const OTHER_PAIR: Option<&str> =
        Some("the sign of the turn for its origin axis and plane is open");
    const UNSIGNED: Option<&str> = Some("its normal is not the turn of the origin plane's normal");
    const RECIPE: Option<&str> = Some("does not resolve its recipe-selection inputs");

    let base = |expect: Expect| Case {
        selections: Some([Y_AXIS, XY_PLANE]),
        input_guid: SELECTION_GUID,
        recipes: [false, false],
        rotate: Some(110.0_f64.to_radians()),
        extra: 0.0,
        values: true,
        table_extra: true,
        alter: Alter::Nothing,
        stored: Stored::Turned,
        angular: None,
        expect,
    };
    let altered = |alter: Alter, expect: Expect| Case {
        alter,
        ..base(expect)
    };
    let local = |record: u32| {
        let mut bytes = vec![1];
        bytes.extend_from_slice(&u64::from(record).to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        PlacementReference::new(0, bytes).unwrap()
    };
    let cases = [
        base(Expect::Roles(AXIS_FIRST, CHECKED)),
        Case {
            rotate: Some(-40.0_f64.to_radians()),
            ..base(Expect::Roles(AXIS_FIRST, CHECKED))
        },
        Case {
            selections: Some([XY_PLANE, Y_AXIS]),
            ..base(Expect::Roles(PLANE_FIRST, CHECKED))
        },
        Case {
            selections: Some([Y_AXIS, Z_AXIS]),
            ..base(Expect::Reason(
                "its inputs are not one origin axis and one origin plane",
            ))
        },
        Case {
            selections: Some([Y_AXIS, 999]),
            ..base(Expect::Reason(NOT_ORIGIN))
        },
        Case {
            selections: None,
            ..base(Expect::Reason(NOT_ORIGIN))
        },
        Case {
            recipes: [true, true],
            ..base(Expect::Roles(AXIS_FIRST, RECIPE))
        },
        Case {
            selections: Some([X_AXIS, XY_PLANE]),
            recipes: [false, true],
            ..base(Expect::Roles(AXIS_FIRST, RECIPE))
        },
        Case {
            recipes: [true, false],
            ..base(Expect::Roles(AXIS_FIRST, RECIPE))
        },
        Case {
            recipes: [true, false],
            stored: Stored::Fixture,
            ..base(Expect::Roles(AXIS_FIRST, RECIPE))
        },
        Case {
            selections: Some([XY_PLANE, Y_AXIS]),
            recipes: [false, true],
            ..base(Expect::Roles(PLANE_FIRST, RECIPE))
        },
        Case {
            selections: Some([Y_AXIS, Z_AXIS]),
            recipes: [true, false],
            ..base(Expect::Roles(PLANE_FIRST, RECIPE))
        },
        Case {
            recipes: [false, true],
            alter: Alter::RecipeVersion,
            ..base(Expect::Reason(NOT_ORIGIN))
        },
        Case {
            recipes: [true, true],
            alter: Alter::RecipeBase,
            ..base(Expect::Reason(NOT_ORIGIN))
        },
        Case {
            recipes: [false, true],
            alter: Alter::RecipeTwice,
            ..base(Expect::Reason(NOT_ORIGIN))
        },
        Case {
            recipes: [true, true],
            rotate: None,
            ..base(Expect::Reason(
                "its placement value names no evaluated RotateAngle parameter",
            ))
        },
        Case {
            input_guid: "00000000-0000-0000-0000-000000000000",
            recipes: [false, true],
            ..base(Expect::Reason(NOT_ORIGIN))
        },
        Case {
            rotate: None,
            ..base(Expect::Reason(
                "its placement value names no evaluated RotateAngle parameter",
            ))
        },
        Case {
            values: false,
            ..base(Expect::Reason(
                "its placement names no single RotateAngle owner",
            ))
        },
        Case {
            extra: 1.0,
            ..base(Expect::Reason(
                "an ExtraOffset parameter of the plane is not an evaluated zero",
            ))
        },
        Case {
            table_extra: false,
            ..base(Expect::Reason(TABLE))
        },
        Case {
            selections: Some([Z_AXIS, XZ_PLANE]),
            ..base(Expect::Roles(AXIS_FIRST, CHECKED))
        },
        Case {
            selections: Some([YZ_PLANE, Z_AXIS]),
            ..base(Expect::Roles(PLANE_FIRST, OTHER_PAIR))
        },
        Case {
            selections: Some([X_AXIS, XZ_PLANE]),
            ..base(Expect::Roles(AXIS_FIRST, OTHER_PAIR))
        },
        Case {
            selections: Some([X_AXIS, XZ_PLANE]),
            stored: Stored::Fixture,
            ..base(Expect::Roles(AXIS_FIRST, FRAME))
        },
        Case {
            selections: Some([X_AXIS, XZ_PLANE]),
            stored: Stored::Moved,
            ..base(Expect::Roles(AXIS_FIRST, FRAME))
        },
        Case {
            rotate: Some(1.0e-8),
            ..base(Expect::Roles(AXIS_FIRST, CHECKED))
        },
        Case {
            selections: Some([X_AXIS, XY_PLANE]),
            rotate: Some(40.0_f64.to_radians()),
            ..base(Expect::Roles(AXIS_FIRST, CHECKED))
        },
        Case {
            selections: Some([YZ_PLANE, Y_AXIS]),
            rotate: Some(120.0_f64.to_radians()),
            ..base(Expect::Roles(PLANE_FIRST, CHECKED))
        },
        Case {
            stored: Stored::Negated,
            ..base(Expect::Roles(AXIS_FIRST, UNSIGNED))
        },
        Case {
            stored: Stored::Reversed,
            ..base(Expect::Roles(AXIS_FIRST, UNSIGNED))
        },
        Case {
            stored: Stored::Tilted(1.0e-12),
            ..base(Expect::Roles(AXIS_FIRST, CHECKED))
        },
        Case {
            stored: Stored::Tilted(1.0e-6),
            ..base(Expect::Roles(AXIS_FIRST, FRAME))
        },
        Case {
            stored: Stored::Tilted(1.0e-6),
            angular: Some(1.0e-5),
            ..base(Expect::Roles(AXIS_FIRST, CHECKED))
        },
        Case {
            stored: Stored::Moved,
            ..base(Expect::Roles(AXIS_FIRST, FRAME))
        },
        Case {
            selections: Some([Y_AXIS, XY_PLANE]),
            rotate: Some(40.0_f64.to_radians()),
            stored: Stored::Swung(1.0e-3),
            ..base(Expect::Roles(AXIS_FIRST, FRAME))
        },
        Case {
            stored: Stored::Fixture,
            ..base(Expect::Roles(AXIS_FIRST, FRAME))
        },
        Case {
            selections: Some([Z_AXIS, XY_PLANE]),
            ..base(Expect::Reason(NOT_IN_PLANE))
        },
        Case {
            selections: Some([XZ_PLANE, Y_AXIS]),
            ..base(Expect::Reason(NOT_IN_PLANE))
        },
        Case {
            selections: Some([X_AXIS, YZ_PLANE]),
            ..base(Expect::Reason(NOT_IN_PLANE))
        },
        Case {
            selections: Some([XY_PLANE, XZ_PLANE]),
            ..base(Expect::Reason(
                "its inputs are not one origin axis and one origin plane",
            ))
        },
        altered(Alter::ExtraOffsetNamed, Expect::Roles(AXIS_FIRST, CHECKED)),
        altered(Alter::PlaneReferences, Expect::Reason(REFERENCES)),
        altered(Alter::EdgeReferences, Expect::Reason(REFERENCES)),
        altered(
            Alter::FrameReference,
            Expect::Reason("its frame names a reference record"),
        ),
        altered(Alter::Compact, Expect::Compact),
        Case {
            alter: Alter::Compact,
            rotate: None,
            ..base(Expect::Reason(
                "its placement value names no evaluated RotateAngle parameter",
            ))
        },
        Case {
            alter: Alter::Compact,
            extra: 1.0,
            ..base(Expect::Reason(
                "an ExtraOffset parameter of the plane is not an evaluated zero",
            ))
        },
        altered(Alter::PlacementFirst, Expect::Reason(TABLE)),
        altered(Alter::ValueTarget, Expect::Reason(TABLE)),
        altered(
            Alter::ExtraOffsetUnowned,
            Expect::Reason("its extraOffset names no ExtraOffset parameter of the plane"),
        ),
        altered(
            Alter::ExtraOffsetOtherOwner,
            Expect::Reason("its extraOffset names no ExtraOffset owner of its reference table"),
        ),
        altered(
            Alter::OneInput,
            Expect::Reason("its two inputs are one record"),
        ),
        altered(
            Alter::Flip,
            Expect::Reason("its placement has no checked solved frame"),
        ),
        altered(Alter::TwoRegistrations, Expect::Reason(NOT_ORIGIN)),
        altered(Alter::InputVersion, Expect::Reason(NOT_ORIGIN)),
        altered(Alter::InputBase, Expect::Reason(NOT_ORIGIN)),
        altered(Alter::DuplicateSelection, Expect::Reason(NOT_ORIGIN)),
    ];
    let angle = ValueKind::Quantity(Quantity::ANGLE);
    let length = ValueKind::Quantity(Quantity::LENGTH);
    for case in cases {
        let mut placement = crate::test_support::work_plane::placements().remove(0);
        placement.fields.ref_type.value = 3;
        placement.fields.extra_offset = None;
        placement.fields.values.count.value = u32::from(case.values);
        placement.fields.values.members = match (case.values, case.alter) {
            (false, _) => Vec::new(),
            (true, Alter::ValueTarget) => vec![local(999)],
            (true, _) => vec![local(ROTATE)],
        };
        placement.fields.extra_offset = match case.alter {
            Alter::ExtraOffsetUnowned => Some(local(999)),
            Alter::ExtraOffsetOtherOwner => Some(local(OTHER_EXTRA)),
            Alter::ExtraOffsetNamed => Some(local(EXTRA)),
            _ => None,
        };
        if case.alter == Alter::PlaneReferences {
            placement.fields.plane_references.count.value = 1;
        }
        if let Some(edges) = placement.fields.edge_references.as_mut() {
            edges.count.value = u32::from(case.alter == Alter::EdgeReferences);
        }
        let second_input = if case.alter == Alter::OneInput {
            FIRST
        } else {
            SECOND
        };
        let mut members = vec![
            u64::from(ROTATE),
            placement.record_index,
            u64::from(FIRST),
            u64::from(second_input),
        ];
        if case.alter == Alter::Compact {
            members = vec![u64::from(ROTATE), u64::from(FIRST), placement.record_index];
        }
        if case.alter == Alter::PlacementFirst {
            members.swap(0, 1);
        }
        if case.table_extra && case.alter != Alter::Compact {
            members.push(u64::from(EXTRA));
        }
        if let (Some([first, second]), Some(rotate), false) =
            (case.selections, case.rotate, case.stored == Stored::Fixture)
        {
            use cadmpeg_ir::math::portable::Portable;
            use cadmpeg_ir::math::Vector3;
            let ordinals = [first, second].map(|identity| identity.checked_sub(ORIGIN));
            let pair = match ordinals {
                [Some(axis @ 0..=2), Some(plane @ 3..=5)]
                | [Some(plane @ 3..=5), Some(axis @ 0..=2)] => Some((axis, plane)),
                _ => None,
            };
            if let Some((axis, plane)) = pair.filter(|(axis, plane)| *axis != 5 - plane) {
                let unit = |ordinal: u64| match ordinal {
                    0 => Vector3::new(1.0, 0.0, 0.0),
                    1 => Vector3::new(0.0, 1.0, 0.0),
                    _ => Vector3::new(0.0, 0.0, 1.0),
                };
                let (turn, canonical) = (unit(axis), unit(5 - plane));
                let angle = match case.stored {
                    Stored::Negated => -rotate,
                    Stored::Tilted(delta) => rotate + delta,
                    _ => rotate,
                };
                let (sin, cos) = angle.portable_sin_cos();
                let turned = canonical.scale(cos) + turn.cross(canonical).scale(sin);
                let normal = if case.stored == Stored::Reversed {
                    turned.scale(-1.0)
                } else {
                    turned
                };
                let (turn, normal) = match case.stored {
                    Stored::Swung(swing) => {
                        let (sin, cos) = swing.portable_sin_cos();
                        let about = |vector: Vector3| {
                            vector.scale(cos)
                                + canonical.cross(vector).scale(sin)
                                + canonical.scale(canonical.dot(vector) * (1.0 - cos))
                        };
                        (about(turn), about(normal))
                    }
                    _ => (turn, normal),
                };
                let y = normal.cross(turn);
                let origin = if case.stored == Stored::Moved {
                    normal
                } else {
                    Vector3::new(0.0, 0.0, 0.0)
                };
                placement
                    .fields
                    .matrix
                    .as_mut()
                    .expect("the fixture placement stores a matrix")
                    .value = [
                    [turn.x, y.x, normal.x, origin.x],
                    [turn.y, y.y, normal.y, origin.y],
                    [turn.z, y.z, normal.z, origin.z],
                    [0.0, 0.0, 0.0, 1.0],
                ]
                .try_into()
                .unwrap();
            }
        }
        let mut scopes = vec![crate::test_support::work_plane::scope_referencing(&members)];
        assert!(bind(&mut scopes, std::slice::from_ref(&placement)).is_empty());
        if case.alter == Alter::FrameReference {
            scopes[0].work_plane_frame_mut().unwrap().reference = Some(
                cadmpeg_f3d_native::records::feature::scope::DesignWorkPlaneReference {
                    work_plane_reference: 99,
                    work_plane_reference_offset: 0,
                },
            );
        }
        if case.alter == Alter::Flip {
            placement.fields.z_flip.value = 1;
        }
        if let Some([first, second]) = case.selections {
            let mut selections = [(FIRST, first), (SECOND, second)]
                .into_iter()
                .zip(case.recipes)
                .filter(|(_, recipe)| !recipe)
                .map(|((record_index, primary_identity), _)| {
                    DesignWorkPlaneInput::Entity(DesignWorkPlaneInputSelection {
                        record_index,
                        primary_identity,
                        primary_identity_offset: 0,
                    })
                })
                .collect::<Vec<_>>();
            if case.alter == Alter::DuplicateSelection {
                selections.push(DesignWorkPlaneInput::Entity(
                    DesignWorkPlaneInputSelection {
                        record_index: FIRST,
                        primary_identity: first,
                        primary_identity_offset: 0,
                    },
                ));
            }
            scopes[0].work_plane_frame_mut().unwrap().input_selections = Some(selections);
        }
        let list = (
            cadmpeg_f3d_native::ids::native_stream(&scopes[0].id)
                .unwrap()
                .to_owned(),
            scopes[0].record_index,
        );
        let mut document = Document::new(scopes);
        if let Some(angular) = case.angular {
            document.ir.tolerances =
                cadmpeg_ir::units::Tolerances::new(document.ir.tolerances.linear.get(), angular)
                    .unwrap();
        }
        document
            .records
            .design_placement_constructions
            .push(placement);
        let design_type = |offset: u64,
                           guid: &str,
                           base: Option<&str>,
                           module: &str,
                           version: u32,
                           entities: Vec<u64>| {
            SegmentType::try_new(
                format!("f3d:Design/MetaStream.dat:design-type#{offset}"),
                SegmentTypeData {
                    byte_offset: offset,
                    type_guid: guid.to_owned().try_into().unwrap(),
                    type_guid_offset: 0,
                    base_type_guid: base.map_or(BaseTypeGuid::Absent, |base| BaseTypeGuid::Guid {
                        value: base.to_owned().try_into().unwrap(),
                        offset: 0,
                    }),
                    version,
                    version_offset: 0,
                    module: module.into(),
                    entities: cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(
                        entities,
                    ),
                },
            )
            .unwrap()
        };
        let input_version = if case.alter == Alter::InputVersion {
            2
        } else {
            1
        };
        let input_base = (case.alter != Alter::InputBase).then_some(SELECTION_BASE);
        let registered = |recipe: bool| {
            [FIRST, SECOND]
                .into_iter()
                .zip(case.recipes)
                .filter(|(_, input_recipe)| *input_recipe == recipe)
                .map(|(record, _)| u64::from(record))
                .collect::<Vec<_>>()
        };
        document.records.design_types = vec![
            design_type(
                0,
                case.input_guid,
                input_base,
                "Fusion",
                input_version,
                registered(false),
            ),
            design_type(
                50,
                RECIPE_GUID,
                (case.alter != Alter::RecipeBase).then_some(SELECTION_BASE),
                "Fusion",
                if case.alter == Alter::RecipeVersion {
                    1
                } else {
                    3
                },
                registered(true),
            ),
            design_type(
                100,
                "19031004-3AB6-4D13-ABBF-C51EE214688D",
                None,
                "Geometry",
                1,
                vec![ORIGIN, ORIGIN + 1, ORIGIN + 2],
            ),
            design_type(
                200,
                "8D424E29-DE23-4B1F-A3AD-84C52A497D1A",
                None,
                "Geometry",
                1,
                vec![ORIGIN + 3, ORIGIN + 4, ORIGIN + 5],
            ),
            design_type(
                300,
                "7D5CB2CD-0000-4000-8000-000000000001",
                Some("21F379C8-CAFD-4985-B461-767673A4C502"),
                "Component",
                1,
                vec![1],
            ),
        ];
        if case.alter == Alter::RecipeTwice {
            document.records.design_types.push(design_type(
                450,
                RECIPE_GUID,
                Some(SELECTION_BASE),
                "Fusion",
                2,
                registered(true),
            ));
        }
        if case.alter == Alter::TwoRegistrations {
            document.records.design_types.push(design_type(
                400,
                SELECTION_GUID,
                Some(SELECTION_BASE),
                "Fusion",
                1,
                vec![u64::from(FIRST)],
            ));
        }
        let mut owners = vec![(EXTRA, "ExtraOffset", Some(case.extra), length.clone())];
        if case.values || case.rotate.is_none() {
            owners.push((ROTATE, "RotateAngle", case.rotate, angle.clone()));
        }
        if case.alter == Alter::ExtraOffsetOtherOwner {
            owners.push((OTHER_EXTRA, "ExtraOffset", Some(0.0), length.clone()));
        }
        for (ordinal, (owner, role, value, kind)) in owners.into_iter().enumerate() {
            document = document.parameter(
                role,
                kind,
                ParameterValue::Number(FiniteReal::new(value.unwrap_or(0.0)).unwrap()),
            );
            if value.is_none() {
                document.parameters[ordinal].value = None;
            }
            let native = format!("f3d:Design/BulkStream.dat:design-parameter#{owner}");
            document.parameters[ordinal].native_ref =
                cadmpeg_ir::native::native_record_id(native.clone());
            document.places.insert(
                native,
                OwnerPlace {
                    list: list.clone(),
                    ordinal: u32::try_from(ordinal).unwrap(),
                    owner_index: owner,
                    evaluated: FiniteReal::new(value.unwrap_or(0.0)).unwrap(),
                },
            );
        }
        let rotate_id = document
            .parameters
            .get(1)
            .map(|parameter| parameter.id.clone());
        let stated = document.stated();
        let FeatureOperation::Datum(datum) = stated.operation else {
            panic!("a work plane")
        };
        let DatumElement::Plane(plane) = datum.element else {
            panic!("a plane")
        };
        let note = |code: F3dLossCode| {
            stated
                .losses
                .iter()
                .find(|loss| loss.code == code.kind())
                .map(|loss| loss.message.clone())
        };
        let unchecked = note(F3dLossCode::WorkPlaneInputRolesUnchecked);
        let unread = note(F3dLossCode::WorkPlaneConstructionUnread);
        match case.expect {
            Expect::Roles(roles, checked) => {
                use cadmpeg_ir::design::selection::PrincipalEntity;
                let principal = |identity: u64| match identity - ORIGIN {
                    0 => PrincipalEntity::XAxis,
                    1 => PrincipalEntity::YAxis,
                    2 => PrincipalEntity::ZAxis,
                    3 => PrincipalEntity::XyPlane,
                    4 => PrincipalEntity::XzPlane,
                    _ => PrincipalEntity::YzPlane,
                };
                let targets = plane
                    .inputs
                    .iter()
                    .map(|input| match &input.reference {
                        Some(InputReference::Picks(selection)) => match &selection.picks {
                            Picks::Named(members) => members
                                .as_slice()
                                .iter()
                                .map(|pick| pick.target.clone())
                                .collect::<Vec<_>>(),
                            _ => Vec::new(),
                        },
                        _ => Vec::new(),
                    })
                    .collect::<Vec<_>>();
                let expected_targets = case.selections.expect("read selections").map(|identity| {
                    vec![PickTarget::Principal {
                        entity: principal(identity),
                        container: None,
                    }]
                });
                assert_eq!(targets.len(), 2);
                for ((target, expected), recipe) in
                    targets.iter().zip(&expected_targets).zip(case.recipes)
                {
                    if recipe {
                        assert!(
                            matches!(target.as_slice(), [target] if !matches!(target, PickTarget::Principal { .. })),
                            "{target:?}"
                        );
                    } else {
                        assert_eq!(target, expected);
                    }
                }
                let stated_roles = plane
                    .inputs
                    .iter()
                    .map(|input| {
                        let record = match &input.reference {
                            Some(InputReference::Picks(selection)) => match &selection.picks {
                                Picks::Named(members) => {
                                    members.as_slice().iter().find_map(|pick| {
                                        match &pick.native.as_ref()?.value {
                                            NativeNameValue::Integers(values) => {
                                                values.first().copied()
                                            }
                                            _ => None,
                                        }
                                    })
                                }
                                _ => None,
                            },
                            _ => None,
                        };
                        let carries_angle = matches!(
                            &input.value,
                            Some(ScalarDimension::Angle(Dimension::Parameter(parameter)))
                                if Some(parameter) == rotate_id.as_ref()
                        );
                        (input.role.clone(), record, carries_angle)
                    })
                    .collect::<Vec<_>>();
                let expected = roles
                    .iter()
                    .map(|(relation, record, carries_angle)| {
                        (
                            Some(InputRole {
                                subject: Subject::Whole,
                                relation: relation.clone(),
                            }),
                            Some(*record),
                            *carries_angle,
                        )
                    })
                    .collect::<Vec<_>>();
                assert_eq!(stated_roles, expected);
                assert!(unread.is_none());
                match checked {
                    None => assert!(unchecked.is_none(), "{unchecked:?}"),
                    Some(part) => assert!(
                        unchecked.as_ref().is_some_and(|text| {
                            text.contains("refType 3") && text.contains(part)
                        }),
                        "{unchecked:?}"
                    ),
                }
            }
            Expect::Compact => {
                let [axis, input] = plane.inputs.as_slice() else {
                    panic!("one axis and one angle input")
                };
                assert_eq!(axis.role.as_ref().unwrap().relation, Relation::Coincident);
                assert_eq!(input.role.as_ref().unwrap().relation, Relation::Angle);
                assert!(
                    matches!(&input.value, Some(ScalarDimension::Angle(Dimension::Parameter(id))) if Some(id) == rotate_id.as_ref())
                );
                assert!(
                    matches!(&input.reference, Some(InputReference::Picks(picks)) if matches!(picks.picks, Picks::Unread))
                );
                assert!(unread.is_none());
                assert!(
                    unchecked.as_ref().is_some_and(
                        |note| note.contains("compact table stores one entity selection")
                    )
                );
            }
            Expect::Reason(reason) => {
                let [input] = plane.inputs.as_slice() else {
                    panic!("one unread input")
                };
                assert!(input.role.is_none() && unchecked.is_none());
                let unread = unread.expect("the unread construction is named");
                assert!(unread.contains(reason), "{unread}");
            }
        }
    }
}

#[test]
fn offset_parent_witness_subtracts_signed_distance_along_the_normal() {
    use cadmpeg_ir::geometry::InlineSurface;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
    let plane = PlaneValue {
        origin: FinitePoint3::new(Point3::new(4.0, 20.0, 6.0)).unwrap(),
        normal: UnitVector3::new(Vector3::new(0.0, 1.0, 0.0)).unwrap(),
        x_axis: UnitVector3::new(Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    };
    for (distance, y) in [(20.0, 0.0), (-10.0, 30.0)] {
        let witness = super::offset_parent_witness(&plane, distance).unwrap();
        let Some(InlineSurface::Plane(parent)) = witness.surface else {
            panic!("parent plane")
        };
        assert_eq!(parent.origin().get(), Point3::new(4.0, y, 6.0));
        assert_eq!(*parent.frame().axis(), UnitVector3::Y_AXIS);
    }
}
