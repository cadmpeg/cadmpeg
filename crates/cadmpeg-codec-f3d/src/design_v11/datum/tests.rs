// SPDX-License-Identifier: Apache-2.0
use super::super::body::tests::{scope, Document};
use super::*;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignJointOriginReference, DesignScopePayloadMut,
};
use crate::records::identity::ReferenceRun;
use crate::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::math::{Point3, Vector3};
mod offset_work_plane;
/// A quarter turn about z at (1, -2, 3) cm.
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

/// The codes of `losses` but for that of the operands in the terms of the
/// source.
fn codes(losses: &[LossNote]) -> Vec<&str> {
    let native = F3dLossCode::FeatureDesignOperandNative.kind();
    let losses = losses.iter().filter(|loss| loss.code != native);
    losses.map(|loss| loss.code.local_code()).collect()
}

mod compact_angle_plane;
mod path_work_plane;
mod work_point_origin_plane;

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
fn a_joint_origin_without_a_construction_record_has_an_unread_input() {
    let stated = Document::new([origin_scope(ROWS, None)]).stated();
    assert_eq!(
        codes(&stated.losses),
        ["feature.coordinate-system-construction-native"]
    );
    let FeatureOperation::Datum(datum) = stated.operation else {
        panic!("expected a datum")
    };
    let DatumElement::Frame(frame) = datum.element else {
        panic!("expected a frame")
    };
    assert!(frame.resolved.is_some());
    assert!(matches!(
        frame.inputs[0].reference,
        Some(InputReference::Picks(ref selection)) if matches!(selection.picks, Picks::Unread)
    ));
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
fn a_work_axis_names_the_sketch_point_that_its_selection_identifies() {
    use crate::bytes::reference_fields::ReadField;
    use crate::records::feature::work_axes::{
        AxisReference, AxisReferenceRun, DesignWorkAxisCandidate, DesignWorkAxisConstruction,
        DesignWorkAxisSketchPoint, DesignWorkAxisSource,
    };
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchEntity};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::FiniteReal;

    let point_native_id = "f3d:Design/BulkStream.dat:sketch-point#7";
    let real = |value: f64| ReadField::Value(FiniteReal::new(value).unwrap());
    let input = |record: u32| AxisReference {
        complete: true,
        present: ReadField::Value(1),
        target: ReadField::Value(u64::from(record)),
        inline_type_guid: ReadField::Absent,
        cross_document: ReadField::Value(0),
        different_segment: ReadField::Value(0),
        segment: ReadField::Absent,
        asset_guid: ReadField::Absent,
        same_document: ReadField::Absent,
        target_type_guid: ReadField::Absent,
        link_name: ReadField::Absent,
        versioned: ReadField::Absent,
        version_key_guid: ReadField::Absent,
        version_urn: ReadField::Absent,
    };
    let entity =
        cadmpeg_ir::design::ids::SketchEntityId::mint("synthetic:test:sketch-entity#point")
            .unwrap();
    for (named, targets) in [
        (
            Some(43),
            [
                PickTarget::Native { within: None },
                PickTarget::SketchEntity(entity.clone()),
            ],
        ),
        (None, [(); 2].map(|()| PickTarget::Native { within: None })),
    ] {
        let mut scope = scope(DesignFeatureKind::WorkAxis);
        let DesignScopePayloadMut::WorkAxis(slot) = scope.payload_mut() else {
            panic!("axis payload")
        };
        *slot = Some(DesignWorkAxisConstruction {
            candidates: vec![DesignWorkAxisCandidate {
                origin: [real(1.0), real(2.0), real(0.0)],
                displacement: [real(0.0), real(0.0), real(1.0)],
                source: Some(DesignWorkAxisSource::PointDirection {
                    bounding_box_index: ReadField::Value(8),
                    point_parameters: [real(0.0), real(0.0)],
                    reference_type: ReadField::Value(18),
                    tangent_prefix: ReadField::Value(0),
                    tangent: [real(0.0), real(0.0), real(0.0)],
                    inputs: AxisReferenceRun {
                        declared: ReadField::Value(2),
                        references: vec![input(42), input(43)],
                    },
                }),
                ..Default::default()
            }],
            sketch_points: named
                .map(|record_index| DesignWorkAxisSketchPoint {
                    record_index,
                    point_native_id: point_native_id.to_owned(),
                })
                .into_iter()
                .collect(),
            ..Default::default()
        });
        let mut document = Document::new([scope]);
        document.sketches.entities.push(SketchEntity {
            id: entity.clone(),
            sketch: cadmpeg_ir::design::ids::SketchId::mint("synthetic:test:sketch#one").unwrap(),
            definition: EntityDefinition::Free(PlanarCurve::Point(
                cadmpeg_ir::units::FinitePoint2::new(Point2::new(10.0, 20.0)).unwrap(),
            )),
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: cadmpeg_ir::native::native_record_id(point_native_id),
        });
        let FeatureOperation::Datum(datum) = document.stated().operation else {
            panic!("expected a datum")
        };
        let DatumElement::Axis(axis) = datum.element else {
            panic!("expected an axis")
        };
        let found: Vec<_> = axis
            .inputs
            .iter()
            .map(|input| {
                let Some(InputReference::Picks(selection)) = &input.reference else {
                    panic!("a selection")
                };
                let Picks::Named(picks) = &selection.picks else {
                    panic!("a named pick")
                };
                picks.as_slice()[0].target.clone()
            })
            .collect();
        assert_eq!(found, targets);
    }
}

#[test]
fn a_work_point_names_the_planar_or_spatial_sketch_point() {
    use crate::layout::work_point_sketch_point_identity as layout;
    use crate::records::feature::work_geometry::{
        DesignWorkPointConstruction, DesignWorkPointInput, DesignWorkPointInputCarrier,
        DesignWorkPointRule, DesignWorkPointRuleForm, DesignWorkPointSketchPointIdentityForm,
        DesignWorkPointSketchPointSelection, DesignWorkPointSketchPointSelectionDraft,
    };
    use cadmpeg_core::decode::u64_from_index;
    use cadmpeg_ir::design::ops::sketch::{
        EntityDefinition, PlanarCurve, SketchEntity, SpatialCurve,
    };
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::units::FinitePoint2;
    let point_native_id = "f3d:Design/BulkStream.dat:sketch-point#7";
    let record_index = 42;
    let identity_offset = 100;
    let selection = DesignWorkPointSketchPointSelection::try_new(
        record_index,
        DesignWorkPointSketchPointSelectionDraft {
            class_tag: crate::records::references::DesignClassTag::try_from("264".to_owned())
                .unwrap(),
            asset_id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
                .to_owned()
                .try_into()
                .unwrap(),
            asset_id_offset: 10,
            context_id: "ffffffff-eeee-4ddd-8ccc-bbbbbbbbbbbb"
                .to_owned()
                .try_into()
                .unwrap(),
            context_id_offset: 50,
            serialization_form:
                crate::records::topology::entity_selection::SelectionSerializationForm::Zero,
            identity_record_index: record_index + 3,
            identity_record_offset: identity_offset,
            identity_form: DesignWorkPointSketchPointIdentityForm::default(),
            sketch_record_index: 11,
            sketch_record_index_offset: identity_offset
                + u64_from_index(layout::SKETCH_RECORD_INDEX),
            point_persistent_id: 7,
            point_persistent_id_offset: identity_offset
                + u64_from_index(layout::POINT_PERSISTENT_ID),
            point_native_id: point_native_id.to_owned(),
            next_record_index: record_index + 4,
            next_byte_offset: identity_offset + u64_from_index(layout::LEN),
        },
    )
    .unwrap();
    let input = DesignWorkPointInput::try_new(
        record_index,
        0,
        Some(Box::new(DesignWorkPointInputCarrier::SketchPoint {
            selection,
        })),
    )
    .unwrap();
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        DesignFeatureKind::WorkPoint,
        10,
    );
    if let DesignScopePayloadMut::WorkPoint(slot) = scope.payload_mut() {
        *slot = Some(DesignWorkPointConstruction {
            point_record_index: 41,
            point_record_byte_offset: 0,
            position: crate::test_support::reals([1.0, 2.0, 3.0]),
            position_offset: 0,
            rule: DesignWorkPointRule::try_from(DesignWorkPointRuleForm::Vertex { input }).unwrap(),
            reference_type_offset: 0,
        });
    }

    let planar =
        cadmpeg_ir::design::ids::SketchEntityId::mint("synthetic:test:sketch-entity#point")
            .unwrap();
    let spatial =
        cadmpeg_ir::design::ids::SpatialSketchEntityId::mint("synthetic:test:spatial-entity#point")
            .unwrap();
    for use_spatial in [false, true] {
        let mut document = Document::new([scope.clone()]);
        if use_spatial {
            document.sketches.spatial_entities.push(SketchEntity {
                id: spatial.clone(),
                sketch: cadmpeg_ir::design::ids::SpatialSketchId::mint(
                    "synthetic:test:spatial-sketch#one",
                )
                .unwrap(),
                definition: EntityDefinition::Free(SpatialCurve::Point(
                    cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).unwrap(),
                )),
                roles: Vec::new(),
                construction: None,
                centerline: None,
                native: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
                native_ref: cadmpeg_ir::native::native_record_id(point_native_id),
            });
        } else {
            document.sketches.entities.push(SketchEntity {
                id: planar.clone(),
                sketch: cadmpeg_ir::design::ids::SketchId::mint("synthetic:test:sketch#one")
                    .unwrap(),
                definition: EntityDefinition::Free(PlanarCurve::Point(
                    FinitePoint2::new(Point2::new(1.0, 2.0)).unwrap(),
                )),
                roles: Vec::new(),
                construction: None,
                centerline: None,
                native: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
                native_ref: cadmpeg_ir::native::native_record_id(point_native_id),
            });
        }
        let FeatureOperation::Datum(datum) = document.stated().operation else {
            panic!("datum")
        };
        let DatumElement::Points(points) = datum.element else {
            panic!("point")
        };
        let Some(InputReference::Picks(selection)) = &points[0].inputs[0].reference else {
            panic!("selection")
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("named selection")
        };
        let [pick] = picks.as_slice() else {
            panic!("one point")
        };
        let expected = if use_spatial {
            PickTarget::SpatialSketchEntity(spatial.clone())
        } else {
            PickTarget::SketchEntity(planar.clone())
        };
        assert_eq!(pick.target, expected);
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
fn a_work_plane_without_a_construction_relation_names_it_unread() {
    use crate::design::decode::placement_construction::work_planes::bind;

    let placement = crate::test_support::work_plane::placements().remove(0);
    for ref_type in [2, 3, 5, 8, 11, 12, 13] {
        let mut placement = placement.clone();
        placement.fields.ref_type.value = ref_type;
        let mut scopes = vec![crate::test_support::work_plane::scope(&placement)];
        assert!(bind(&mut scopes, std::slice::from_ref(&placement)).is_empty());
        let mut document = Document::new(scopes);
        document
            .records
            .design_placement_constructions
            .push(placement);
        let stated = document.stated();
        let FeatureOperation::Datum(datum) = stated.operation else {
            panic!("a work plane")
        };
        let DatumElement::Plane(plane) = datum.element else {
            panic!("a plane")
        };
        assert!(plane.resolved.is_some());
        assert!(plane.inputs.iter().all(|input| input.role.is_none()));
        let unread = F3dLossCode::WorkPlaneConstructionUnread.kind();
        assert_eq!(
            stated
                .losses
                .iter()
                .filter(|loss| loss.code == unread)
                .count(),
            1
        );
    }
}

#[test]
fn an_offset_work_plane_states_its_along_distance_as_the_offset_from_its_parent() {
    use crate::design::decode::placement_construction::work_planes::bind;
    use crate::design_v11::parameters::OwnerPlace;
    use crate::records::placement_construction::PlacementReference;
    use cadmpeg_ir::design::construction::{InputRole, Relation, ScalarDimension, Subject};
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    use cadmpeg_ir::scalar::FiniteReal;

    const ALONG: u32 = 408;
    const EXTRA: u32 = 422;
    const ALONG_ROLE: &str = "AlongDistance";
    const EXTRA_ROLE: &str = "ExtraOffset";

    #[derive(Clone, Copy, PartialEq)]
    enum Expect {
        Offset,
        Reason(&'static str),
        Generic,
    }
    struct Case {
        ref_type: u32,
        values: Vec<PlacementReference>,
        extra: Option<PlacementReference>,
        owned: Vec<(u32, &'static str, Option<f64>)>,
        extra_kind: Option<ValueKind>,
        flip: bool,
        second_placement: bool,
        expect: Expect,
    }
    let local = |record: u32| {
        let mut bytes = vec![1];
        bytes.extend_from_slice(&u64::from(record).to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        PlacementReference::new(0, bytes).unwrap()
    };
    let cross_segment = |record: u32| {
        let mut bytes = vec![1];
        bytes.extend_from_slice(&u64::from(record).to_le_bytes());
        bytes.extend_from_slice(&[0, 1]);
        bytes.extend_from_slice(&7u32.to_le_bytes());
        PlacementReference::new(0, bytes).unwrap()
    };
    let base = || Case {
        ref_type: 2,
        values: vec![local(ALONG)],
        extra: Some(local(EXTRA)),
        owned: vec![
            (ALONG, ALONG_ROLE, Some(5.0)),
            (EXTRA, EXTRA_ROLE, Some(0.0)),
        ],
        extra_kind: None,
        flip: false,
        second_placement: false,
        expect: Expect::Offset,
    };
    let length = ValueKind::Quantity(Quantity::LENGTH);
    let cases = [
        base(),
        Case {
            extra: Some(PlacementReference::null()),
            owned: vec![(ALONG, ALONG_ROLE, Some(-5.0))],
            ..base()
        },
        Case {
            extra: None,
            owned: vec![(ALONG, ALONG_ROLE, Some(5.0))],
            ..base()
        },
        Case {
            extra: None,
            ..base()
        },
        Case {
            owned: vec![
                (ALONG, ALONG_ROLE, Some(5.0)),
                (EXTRA, EXTRA_ROLE, Some(1.0)),
            ],
            expect: Expect::Reason(
                "an ExtraOffset parameter of the plane is not an evaluated zero",
            ),
            ..base()
        },
        Case {
            extra: Some(PlacementReference::null()),
            owned: vec![
                (ALONG, ALONG_ROLE, Some(5.0)),
                (EXTRA, EXTRA_ROLE, Some(1.0)),
            ],
            expect: Expect::Reason(
                "an ExtraOffset parameter of the plane is not an evaluated zero",
            ),
            ..base()
        },
        Case {
            extra: None,
            owned: vec![
                (ALONG, ALONG_ROLE, Some(5.0)),
                (EXTRA, EXTRA_ROLE, Some(1.0)),
            ],
            expect: Expect::Reason(
                "an ExtraOffset parameter of the plane is not an evaluated zero",
            ),
            ..base()
        },
        Case {
            extra: Some(PlacementReference::null()),
            owned: vec![
                (ALONG, ALONG_ROLE, Some(5.0)),
                (EXTRA, EXTRA_ROLE, Some(1.0)),
            ],
            extra_kind: Some(ValueKind::Native(
                cadmpeg_core::text::NonBlankString::new("furlong").unwrap(),
            )),
            expect: Expect::Reason(
                "an ExtraOffset parameter of the plane is not an evaluated zero",
            ),
            ..base()
        },
        Case {
            extra: Some(PlacementReference::null()),
            owned: vec![
                (ALONG, ALONG_ROLE, Some(5.0)),
                (EXTRA, EXTRA_ROLE, Some(1.0)),
            ],
            extra_kind: Some(ValueKind::Quantity(Quantity::REAL)),
            expect: Expect::Reason(
                "an ExtraOffset parameter of the plane is not an evaluated zero",
            ),
            ..base()
        },
        Case {
            extra: Some(PlacementReference::null()),
            extra_kind: Some(ValueKind::Quantity(Quantity::REAL)),
            ..base()
        },
        Case {
            extra: Some(PlacementReference::null()),
            owned: vec![(ALONG, ALONG_ROLE, Some(5.0)), (EXTRA, EXTRA_ROLE, None)],
            extra_kind: Some(ValueKind::Native(
                cadmpeg_core::text::NonBlankString::new("furlong").unwrap(),
            )),
            expect: Expect::Reason(
                "an ExtraOffset parameter of the plane is not an evaluated zero",
            ),
            ..base()
        },
        Case {
            owned: vec![(ALONG, ALONG_ROLE, Some(5.0)), (EXTRA, EXTRA_ROLE, None)],
            expect: Expect::Reason(
                "an ExtraOffset parameter of the plane is not an evaluated zero",
            ),
            ..base()
        },
        Case {
            owned: vec![(ALONG, ALONG_ROLE, Some(5.0))],
            expect: Expect::Reason("its extraOffset names no ExtraOffset parameter"),
            ..base()
        },
        Case {
            owned: vec![
                (ALONG, ALONG_ROLE, Some(5.0)),
                (EXTRA, ALONG_ROLE, Some(0.0)),
            ],
            expect: Expect::Reason("its extraOffset names no ExtraOffset parameter"),
            ..base()
        },
        Case {
            values: vec![],
            expect: Expect::Reason("names no single AlongDistance owner"),
            ..base()
        },
        Case {
            values: vec![local(ALONG), local(ALONG)],
            expect: Expect::Reason("names no single AlongDistance owner"),
            ..base()
        },
        Case {
            values: vec![local(EXTRA)],
            expect: Expect::Reason("its placement value names no evaluated AlongDistance"),
            ..base()
        },
        Case {
            values: vec![cross_segment(ALONG)],
            expect: Expect::Reason("its placement value names no evaluated AlongDistance"),
            ..base()
        },
        Case {
            owned: vec![(ALONG, ALONG_ROLE, None), (EXTRA, EXTRA_ROLE, Some(0.0))],
            expect: Expect::Reason("its placement value names no evaluated AlongDistance"),
            ..base()
        },
        Case {
            flip: true,
            expect: Expect::Reason("its placement has no checked solved frame"),
            ..base()
        },
        Case {
            second_placement: true,
            expect: Expect::Generic,
            ..base()
        },
        Case {
            ref_type: 3,
            expect: Expect::Generic,
            ..base()
        },
    ];
    for case in cases {
        let mut placement = crate::test_support::work_plane::placements().remove(0);
        placement.fields.ref_type.value = case.ref_type;
        placement.fields.values.count.value = u32::try_from(case.values.len()).unwrap();
        placement.fields.values.members = case.values;
        placement.fields.extra_offset = case.extra;
        let mut scopes = vec![crate::test_support::work_plane::scope(&placement)];
        assert!(bind(&mut scopes, std::slice::from_ref(&placement)).is_empty());
        if case.flip {
            placement.fields.z_flip.value = 1;
        }
        let list = (
            crate::ids::native_stream(&scopes[0].id).unwrap().to_owned(),
            scopes[0].record_index,
        );
        let mut document = Document::new(scopes);
        if case.second_placement {
            let mut other = placement.clone();
            other.id = format!("{}-other", other.id);
            document.records.design_placement_constructions.push(other);
        }
        document
            .records
            .design_placement_constructions
            .push(placement);
        for (record, role, value) in &case.owned {
            let ordinal = document.parameters.len();
            let kind = match &case.extra_kind {
                Some(kind) if *role == EXTRA_ROLE => kind.clone(),
                _ => length.clone(),
            };
            document = document.parameter(
                role,
                kind,
                ParameterValue::Number(FiniteReal::new(value.unwrap_or(0.0)).unwrap()),
            );
            if value.is_none() {
                document.parameters[ordinal].value = None;
            }
            let native = format!("f3d:Design/BulkStream.dat:design-parameter#{record}");
            document.parameters[ordinal].native_ref =
                cadmpeg_ir::native::native_record_id(native.clone());
            document.places.insert(
                native,
                OwnerPlace {
                    list: list.clone(),
                    ordinal: u32::try_from(ordinal).unwrap(),
                    owner_index: *record,
                    evaluated: FiniteReal::new(value.unwrap_or(0.0)).unwrap(),
                },
            );
        }
        let distance = document
            .parameters
            .first()
            .map(|parameter| parameter.id.clone());
        let stated = document.stated();
        let FeatureOperation::Datum(datum) = stated.operation else {
            panic!("a work plane")
        };
        let DatumElement::Plane(plane) = datum.element else {
            panic!("a plane")
        };
        assert!(plane.resolved.is_some());
        let [input] = plane.inputs.as_slice() else {
            panic!("one input")
        };
        let note = |code: F3dLossCode| {
            stated
                .losses
                .iter()
                .find(|loss| loss.code == code.kind())
                .map(|loss| loss.message.clone())
        };
        let parent = note(F3dLossCode::WorkPlaneOffsetParentUnread);
        let unread = note(F3dLossCode::WorkPlaneConstructionUnread);
        match case.expect {
            Expect::Offset => {
                assert!(matches!(
                    &input.reference,
                    Some(InputReference::Picks(selection)) if matches!(
                        &selection.picks, Picks::Named(picks)
                            if picks.as_slice().len() == 1 && picks.as_slice()[0].witness.is_some()
                    )
                ));
                assert_eq!(
                    input.role,
                    Some(InputRole {
                        subject: Subject::Whole,
                        relation: Relation::Offset,
                    })
                );
                assert!(matches!(
                    &input.value,
                    Some(ScalarDimension::Length(Dimension::Parameter(parameter)))
                        if Some(parameter) == distance.as_ref()
                ));
                assert!(parent.is_none() && unread.is_none());
                assert!(note(F3dLossCode::WorkPlaneOffsetParentInferred).is_some());
            }
            Expect::Reason(reason) => {
                assert!(input.role.is_none() && input.value.is_none() && parent.is_none());
                let unread = unread.expect("the unread construction is named");
                assert!(unread.contains(reason), "{unread}");
            }
            Expect::Generic => {
                assert!(input.role.is_none() && input.value.is_none() && parent.is_none());
                let unread = unread.expect("the unread construction is named");
                assert!(!unread.contains("offset"), "{unread}");
            }
        }
    }
}

#[test]
fn a_work_plane_rule_states_the_roles_of_its_two_recipe_selections() {
    use crate::design::decode::placement_construction::work_planes::bind;
    use crate::design_v11::parameters::OwnerPlace;
    use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
    use crate::records::feature::path_features::pipe::{RECIPE_GUID, SELECTION_BASE};
    use crate::records::feature::scope::{
        DesignWorkPlaneInput, DesignWorkPlaneRecipeInput, DesignWorkPlaneReference,
    };
    use crate::records::placement_construction::PlacementReference;
    use crate::records::recipes::ConstructionRecipeKind;
    use cadmpeg_ir::design::construction::InputRole;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    use cadmpeg_ir::scalar::FiniteReal;

    /// Each input's relation and the records its picks name.
    type Roles = &'static [(Relation, &'static [i64])];
    enum Expect {
        Roles(Roles),
        Reason(&'static str),
    }
    /// The type rows of the two inputs.
    #[derive(Clone, Copy)]
    enum Types {
        Recipe,
        OtherSecond,
        AmbiguousSecond,
        OldVersion,
    }
    /// The one stored fact a case changes from the rule's form.
    #[derive(Clone, Copy, PartialEq)]
    enum Alter {
        Nothing,
        PlacementSecond,
        Values,
        PlaneReferences,
        FrameReference,
        Flip,
    }
    struct Case {
        ref_type: u32,
        recipes: &'static [(u32, ConstructionRecipeKind)],
        alter: Alter,
        inputs: Vec<u32>,
        owners: Vec<(u32, f64, ValueKind)>,
        table_owner: Option<u32>,
        extra: Option<u32>,
        types: Types,
        edge_references: Option<u32>,
        expect: Expect,
    }

    const FIRST: u32 = 410;
    const SECOND: u32 = 415;
    const OWNER: u32 = 426;
    const OTHER_OWNER: u32 = 430;
    const OTHER_GUID: &str = "69EE2FA7-BCC7-449E-9CA9-976CEFDFED44";
    const MIDWAY: Roles = &[(Relation::Midway, &[410, 415])];
    const EDGES: Roles = &[
        (Relation::Coincident, &[410]),
        (Relation::Coincident, &[415]),
    ];
    const TABLE: &str = "its reference table is not the placement and two inputs";
    const NONZERO: &str = "an ExtraOffset parameter of the plane is not an evaluated zero";
    const COUNTS: &str = "its placement names references or values";
    const NOT_RECIPE: &str = "an input is not a recipe selection with one registered type";
    const TABLE_OWNER: &str = "its extraOffset names no ExtraOffset owner of its reference table";
    const TANGENT: Roles = &[(Relation::Tangent, &[410]), (Relation::Coincident, &[415])];
    const TWO_FACES: &str = "both of its inputs hold a face recipe";
    const NO_VERTEX: &str =
        "its input other than the face holds no vertex recipe that the reader reads";
    const NO_FACE: &str = "neither of its inputs holds a face recipe that the reader reads";
    const FACE_VERTEX: &[(u32, ConstructionRecipeKind)] = &[
        (FIRST, ConstructionRecipeKind::Face),
        (SECOND, ConstructionRecipeKind::Vertex),
    ];

    let length = ValueKind::Quantity(Quantity::LENGTH);
    let real = ValueKind::Quantity(Quantity::REAL);
    let base = |ref_type: u32, expect: Expect| Case {
        ref_type,
        recipes: if ref_type == 11 { FACE_VERTEX } else { &[] },
        alter: Alter::Nothing,
        inputs: vec![FIRST, SECOND],
        owners: if ref_type == 5 {
            Vec::new()
        } else {
            vec![(OWNER, 0.0, length.clone())]
        },
        table_owner: (ref_type != 5).then_some(OWNER),
        extra: None,
        types: Types::Recipe,
        edge_references: Some(0),
        expect,
    };
    let local = |record: u32| {
        let mut bytes = vec![1];
        bytes.extend_from_slice(&u64::from(record).to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        PlacementReference::new(0, bytes).unwrap()
    };
    let cases = [
        base(5, Expect::Roles(MIDWAY)),
        base(8, Expect::Roles(EDGES)),
        Case {
            extra: Some(OWNER),
            ..base(8, Expect::Roles(EDGES))
        },
        Case {
            inputs: vec![SECOND, FIRST],
            ..base(
                8,
                Expect::Roles(&[
                    (Relation::Coincident, &[415]),
                    (Relation::Coincident, &[410]),
                ]),
            )
        },
        Case {
            owners: vec![(OWNER, 1.0, length.clone())],
            ..base(8, Expect::Reason(NONZERO))
        },
        Case {
            owners: vec![(OWNER, 1.0, real.clone())],
            ..base(8, Expect::Reason(NONZERO))
        },
        Case {
            owners: vec![(OWNER, 0.0, real.clone())],
            extra: Some(OWNER),
            ..base(
                8,
                Expect::Reason("its extraOffset names no ExtraOffset parameter"),
            )
        },
        Case {
            extra: Some(999),
            ..base(
                8,
                Expect::Reason("its extraOffset names no ExtraOffset parameter"),
            )
        },
        Case {
            owners: vec![
                (OWNER, 0.0, length.clone()),
                (OTHER_OWNER, 0.0, length.clone()),
            ],
            extra: Some(OTHER_OWNER),
            ..base(8, Expect::Reason(TABLE_OWNER))
        },
        Case {
            owners: vec![(OWNER, 0.0, length.clone())],
            extra: Some(OWNER),
            ..base(5, Expect::Reason(TABLE_OWNER))
        },
        Case {
            owners: vec![(OWNER, 0.0, length.clone())],
            table_owner: Some(OWNER),
            ..base(5, Expect::Reason(TABLE))
        },
        Case {
            owners: Vec::new(),
            table_owner: None,
            ..base(8, Expect::Reason(TABLE))
        },
        Case {
            table_owner: Some(OTHER_OWNER),
            ..base(8, Expect::Reason(TABLE))
        },
        Case {
            inputs: vec![FIRST],
            ..base(5, Expect::Reason(TABLE))
        },
        Case {
            inputs: vec![FIRST, SECOND, 500],
            ..base(5, Expect::Reason(TABLE))
        },
        Case {
            alter: Alter::PlacementSecond,
            ..base(5, Expect::Reason(TABLE))
        },
        Case {
            inputs: vec![FIRST, FIRST],
            ..base(5, Expect::Reason("its two inputs are one record"))
        },
        Case {
            types: Types::OtherSecond,
            ..base(8, Expect::Reason(NOT_RECIPE))
        },
        Case {
            types: Types::AmbiguousSecond,
            ..base(8, Expect::Reason(NOT_RECIPE))
        },
        Case {
            types: Types::OldVersion,
            ..base(5, Expect::Reason(NOT_RECIPE))
        },
        Case {
            alter: Alter::Values,
            ..base(5, Expect::Reason(COUNTS))
        },
        Case {
            alter: Alter::PlaneReferences,
            ..base(8, Expect::Reason(COUNTS))
        },
        Case {
            edge_references: Some(1),
            ..base(8, Expect::Reason(COUNTS))
        },
        Case {
            edge_references: None,
            ..base(5, Expect::Reason(COUNTS))
        },
        Case {
            alter: Alter::FrameReference,
            ..base(5, Expect::Reason("its frame names a reference record"))
        },
        Case {
            alter: Alter::Flip,
            ..base(
                8,
                Expect::Reason("its placement has no checked solved frame"),
            )
        },
        base(11, Expect::Roles(TANGENT)),
        Case {
            extra: Some(OWNER),
            ..base(11, Expect::Roles(TANGENT))
        },
        Case {
            recipes: &[
                (FIRST, ConstructionRecipeKind::Vertex),
                (SECOND, ConstructionRecipeKind::Face),
            ],
            ..base(
                11,
                Expect::Roles(&[(Relation::Tangent, &[415]), (Relation::Coincident, &[410])]),
            )
        },
        Case {
            recipes: &[
                (FIRST, ConstructionRecipeKind::Face),
                (SECOND, ConstructionRecipeKind::Face),
            ],
            ..base(11, Expect::Reason(TWO_FACES))
        },
        Case {
            recipes: &[
                (FIRST, ConstructionRecipeKind::Face),
                (SECOND, ConstructionRecipeKind::Edge),
            ],
            ..base(11, Expect::Reason(NO_VERTEX))
        },
        Case {
            recipes: &[(FIRST, ConstructionRecipeKind::Face)],
            ..base(11, Expect::Reason(NO_VERTEX))
        },
        Case {
            recipes: &[(SECOND, ConstructionRecipeKind::Face)],
            ..base(11, Expect::Reason(NO_VERTEX))
        },
        Case {
            recipes: &[(FIRST, ConstructionRecipeKind::Vertex)],
            ..base(11, Expect::Reason(NO_FACE))
        },
        Case {
            recipes: &[],
            ..base(11, Expect::Reason(NO_FACE))
        },
        Case {
            recipes: &[
                (FIRST, ConstructionRecipeKind::Face),
                (SECOND, ConstructionRecipeKind::Vertex),
                (SECOND, ConstructionRecipeKind::Vertex),
            ],
            ..base(11, Expect::Reason(NO_VERTEX))
        },
        Case {
            recipes: FACE_VERTEX,
            ..base(8, Expect::Roles(EDGES))
        },
        Case {
            owners: Vec::new(),
            table_owner: None,
            ..base(11, Expect::Reason(TABLE))
        },
        Case {
            types: Types::OtherSecond,
            ..base(11, Expect::Reason(NOT_RECIPE))
        },
        Case {
            alter: Alter::Flip,
            ..base(
                11,
                Expect::Reason("its placement has no checked solved frame"),
            )
        },
    ];
    for case in cases {
        let mut placement = crate::test_support::work_plane::placements().remove(0);
        placement.fields.ref_type.value = case.ref_type;
        placement.fields.extra_offset = case.extra.map(local);
        let values = case.alter == Alter::Values;
        placement.fields.values.count.value = u32::from(values);
        placement.fields.values.members = if values {
            vec![local(OWNER)]
        } else {
            Vec::new()
        };
        placement.fields.plane_references.count.value =
            u32::from(case.alter == Alter::PlaneReferences);
        match (
            case.edge_references,
            placement.fields.edge_references.as_mut(),
        ) {
            (Some(count), Some(edges)) => edges.count.value = count,
            (None, _) => placement.fields.edge_references = None,
            (Some(_), None) => panic!("the fixture placement stores edge references"),
        }
        let mut members = case
            .inputs
            .iter()
            .map(|input| u64::from(*input))
            .collect::<Vec<_>>();
        members.insert(
            usize::from(case.alter == Alter::PlacementSecond),
            placement.record_index,
        );
        members.extend(case.table_owner.map(u64::from));
        let mut scopes = vec![crate::test_support::work_plane::scope_referencing(&members)];
        assert!(bind(&mut scopes, std::slice::from_ref(&placement)).is_empty());
        if case.alter == Alter::FrameReference {
            let DesignScopePayloadMut::WorkPlane(Some(frame)) = scopes[0].payload_mut() else {
                panic!("a bound work plane")
            };
            frame.reference = Some(DesignWorkPlaneReference {
                work_plane_reference: 99,
                work_plane_reference_offset: 0,
            });
        }
        if case.alter == Alter::Flip {
            placement.fields.z_flip.value = 1;
        }
        if !case.recipes.is_empty() {
            scopes[0].work_plane_frame_mut().unwrap().input_selections = Some(
                case.recipes
                    .iter()
                    .map(|(record_index, recipe_kind)| {
                        DesignWorkPlaneInput::Recipe(DesignWorkPlaneRecipeInput {
                            record_index: *record_index,
                            recipe_id: format!(
                                "f3d:Design/BulkStream.dat:construction-recipe#{record_index}"
                            ),
                            recipe_kind: *recipe_kind,
                        })
                    })
                    .collect(),
            );
        }
        let list = (
            crate::ids::native_stream(&scopes[0].id).unwrap().to_owned(),
            scopes[0].record_index,
        );
        let mut document = Document::new(scopes);
        document
            .records
            .design_placement_constructions
            .push(placement);
        let design_type = |offset: u64, guid: &str, version: u32, entities: Vec<u64>| {
            SegmentType::try_new(
                format!("f3d:Design/MetaStream.dat:design-type#{offset}"),
                SegmentTypeData {
                    byte_offset: offset,
                    type_guid: guid.to_owned().try_into().unwrap(),
                    type_guid_offset: 0,
                    base_type_guid: BaseTypeGuid::Guid {
                        value: SELECTION_BASE.to_owned().try_into().unwrap(),
                        offset: 0,
                    },
                    version,
                    version_offset: 0,
                    module: "Fusion".into(),
                    entities: crate::records::identity::ReferenceRun::unlocated(entities),
                },
            )
            .unwrap()
        };
        let (first, second) = (u64::from(FIRST), u64::from(SECOND));
        document.records.design_types = match case.types {
            Types::Recipe => vec![design_type(0, RECIPE_GUID, 3, vec![first, second])],
            Types::OtherSecond => vec![
                design_type(0, RECIPE_GUID, 3, vec![first]),
                design_type(100, OTHER_GUID, 3, vec![second]),
            ],
            Types::AmbiguousSecond => vec![
                design_type(0, RECIPE_GUID, 3, vec![first, second]),
                design_type(100, OTHER_GUID, 3, vec![second]),
            ],
            Types::OldVersion => vec![design_type(0, RECIPE_GUID, 1, vec![first, second])],
        };
        for (ordinal, (owner, value, kind)) in case.owners.into_iter().enumerate() {
            document = document.parameter(
                "ExtraOffset",
                kind,
                ParameterValue::Number(FiniteReal::new(value).unwrap()),
            );
            let native = format!("f3d:Design/BulkStream.dat:design-parameter#{owner}");
            document.parameters[ordinal].native_ref =
                cadmpeg_ir::native::native_record_id(native.clone());
            document.places.insert(
                native,
                OwnerPlace {
                    list: list.clone(),
                    ordinal: u32::try_from(ordinal).unwrap(),
                    owner_index: owner,
                    evaluated: FiniteReal::new(value).unwrap(),
                },
            );
        }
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
            Expect::Roles(roles) => {
                assert!(plane.resolved.is_some());
                let stated_roles = plane
                    .inputs
                    .iter()
                    .map(|input| {
                        let records = match &input.reference {
                            Some(InputReference::Picks(selection)) => match &selection.picks {
                                Picks::Named(members) => members
                                    .as_slice()
                                    .iter()
                                    .filter_map(|pick| match &pick.native.as_ref()?.value {
                                        NativeNameValue::Integers(values) => {
                                            values.first().copied()
                                        }
                                        _ => None,
                                    })
                                    .collect(),
                                _ => Vec::new(),
                            },
                            _ => Vec::new(),
                        };
                        (input.role.clone(), records)
                    })
                    .collect::<Vec<_>>();
                let expected = roles
                    .iter()
                    .map(|(relation, records)| {
                        (
                            Some(InputRole {
                                subject: Subject::Whole,
                                relation: relation.clone(),
                            }),
                            records.to_vec(),
                        )
                    })
                    .collect::<Vec<_>>();
                assert_eq!(stated_roles, expected, "refType {}", case.ref_type);
                assert!(
                    unchecked
                        .is_some_and(|text| text.contains(&format!("refType {}", case.ref_type)))
                        && unread.is_none()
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
fn an_angle_work_plane_states_its_origin_axis_and_its_angle_to_the_origin_plane() {
    use crate::design::decode::placement_construction::work_planes::bind;
    use crate::design_v11::parameters::OwnerPlace;
    use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
    use crate::records::feature::path_features::pipe::{RECIPE_GUID, SELECTION_BASE};
    use crate::records::feature::scope::{DesignWorkPlaneInput, DesignWorkPlaneInputSelection};
    use crate::records::placement_construction::PlacementReference;
    use cadmpeg_ir::design::construction::InputRole;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    use cadmpeg_ir::scalar::FiniteReal;

    /// Each input's relation, the record its pick names, and whether it
    /// carries the angle.
    type Roles = &'static [(Relation, i64, bool)];
    /// The roles, and a part of the unchecked note where the plane does not
    /// prove them from its solved frame; or why the roles are not stated.
    enum Expect {
        Compact,
        Roles(Roles, Option<&'static str>),
        Reason(&'static str),
    }
    /// The solved frame that a case's placement stores.
    #[derive(Clone, Copy, PartialEq)]
    enum Stored {
        /// The origin plane turned by the signed `RotateAngle` about the axis.
        Turned,
        /// That plane turned by the negated value.
        Negated,
        /// The turned plane with the opposite normal.
        Reversed,
        /// The turned plane moved off the design origin along its normal.
        Moved,
        /// The origin plane turned by the value plus this many radians.
        Tilted(f64),
        /// The turned plane turned again by this many radians about the
        /// origin plane's normal, so that it meets the origin plane at the
        /// value but does not hold the axis.
        Swung(f64),
        /// The fixture placement's frame.
        Fixture,
    }
    /// The one stored fact a case changes from the rule's form.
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
            scopes[0].work_plane_frame_mut().unwrap().reference =
                Some(crate::records::feature::scope::DesignWorkPlaneReference {
                    work_plane_reference: 99,
                    work_plane_reference_offset: 0,
                });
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
            crate::ids::native_stream(&scopes[0].id).unwrap().to_owned(),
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
                    entities: crate::records::identity::ReferenceRun::unlocated(entities),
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
    use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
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
