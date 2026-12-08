// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::math::{Point3, Vector3};

use super::super::body::tests::{scope, Document};
use super::*;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignJointOriginReference, DesignScopePayloadMut,
};
use crate::records::identity::ReferenceRun;
use crate::records::sketch_placement::SketchPlacementMatrix;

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

#[test]
fn a_joint_origin_states_its_frame_and_names_the_record_that_constructs_it() {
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
    let Picks::Named(picks) = &selection.picks else {
        panic!("a named pick")
    };
    let [pick] = picks.as_slice() else {
        panic!("one pick")
    };
    assert_eq!(pick.target, PickTarget::Native { within: None });
    assert_eq!(
        pick.native.as_ref().map(|name| &name.value),
        Some(&NativeNameValue::Integers(vec![42]))
    );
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
                    Some(InputReference::Picks(selection)) if matches!(selection.picks, Picks::Unread)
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
                assert!(parent.is_some_and(|text| text.contains("DR-1004")) && unread.is_none());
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
