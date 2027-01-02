// SPDX-License-Identifier: Apache-2.0

mod reference_edges;

use super::*;
use crate::design_v11::body::tests::{
    edge_at, entity, face_operand_draft, group, names, picks, reference, scope, scope_at, state,
    Document, Stated, SCOPE, STREAM,
};
use crate::test_support::design_type_row;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::dimensions::DesignRecipeReference;
use cadmpeg_f3d_native::records::feature::direction_frame::DesignDirectionFrame;
use cadmpeg_f3d_native::records::feature::hole::{
    DesignHoleEdge, DesignHoleExtent, DesignHoleFaceSelection, DesignHolePlane, DesignHoleStandard,
    DesignPlacementFace,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::feature::thread::DesignThreadConstruction;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::topology::body_recipe::{
    DesignBodyRecipeOperand, DesignBodyRecipeOperandDraft, DesignBodyRecipeReference,
    DesignOperandGroup, DesignOperandOwner,
};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::face::{DesignFaceOperand, DesignFaceOperandDraft};
use cadmpeg_f3d_native::records::topology::historical_context::DesignHistoricalFaceSupportContext;
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

fn located<T>(value: T) -> Located<T> {
    Located { value, offset: 0 }
}

fn extent() -> DesignHoleExtent {
    DesignHoleExtent {
        leading_word: Some(located(HOLE_TAP_SIMPLE)),
        extent_control: Some(0),
        saved_non_distance_depth: None,
        direction_control: Some(located(0)),
        standard: None,
        hole_type: Some(located(0)),
    }
}

fn hole_scope(extent: DesignHoleExtent) -> DesignParameterScope {
    let mut scope = scope(DesignFeatureKind::Hole);
    let DesignScopePayloadMut::Hole(slot) = scope.payload_mut() else {
        panic!("hole scope")
    };
    slot.extent = Some(extent);
    slot.point = Some(
        json::from_value(cadmpeg_core::json!({
            "point_record_index": 1, "point_record_byte_offset": 2,
            "position": [1.0, 2.0, 3.0], "position_offset": 3,
            "direction": [0.0, 0.0, 1.0], "direction_offset": 4,
            "point_parameters": [0.0, 0.0], "point_parameter_offsets": [5, 6],
            "reference_type": 19, "reference_type_offset": 7,
            "input_record_indices": [8], "input_record_offsets": [9],
            "locations": [{
                "record_index": 5, "position": [1.0, 2.0, 3.0],
                "position_offset": 6, "reference_type": 17
            }]
        }))
        .unwrap(),
    );
    scope
}

fn face() -> DesignFaceOperand {
    face_at(
        70,
        0,
        cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::BoundedFace,
    )
}

fn face_at(
    record: u32,
    ordinal: u32,
    recipe_kind: cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind,
) -> DesignFaceOperand {
    DesignFaceOperand::try_new(DesignFaceOperandDraft {
        recipe_kind,
        next_record_index: 90,
        ..face_operand_draft(record, ordinal)
    })
    .unwrap()
}

fn number(value: f64) -> ParameterValue {
    ParameterValue::Number(FiniteReal::new(value).unwrap())
}

const LENGTH: ValueKind = ValueKind::Quantity(Quantity::LENGTH);
const ANGLE: ValueKind = ValueKind::Quantity(Quantity::ANGLE);

fn document(extent: DesignHoleExtent) -> Document {
    let mut document = Document::new([hole_scope(extent)]);
    document.records.design_face_operands.push(face());
    document
        .groups([group(1, 80, &[81], DesignOperandRole::BODIES_A)])
        .parameter("HoleDiameter", LENGTH, number(4.0))
        .parameter("HoleDepth", LENGTH, number(10.0))
        .parameter("TipAngle", ANGLE, number(std::f64::consts::PI))
}

fn hole(stated: &Stated) -> &Hole {
    let FeatureOperation::Hole(hole) = &stated.operation else {
        panic!("expected a hole")
    };
    hole
}

fn bore(stated: &Stated) -> &Bore {
    let HoleShape::Bore(bore) = &hole(stated).shape else {
        panic!("expected a bore")
    };
    bore
}

#[test]
fn a_simple_hole_states_its_point_travel_diameter_and_depth() {
    let stated = document(extent()).stated();
    assert!(stated.complete(), "{:?}", stated.losses);
    let held = hole(&stated);
    assert_eq!(names(held.start.as_ref().unwrap()), [70]);
    let HolePositions::Placed(points) = &held.positions else {
        panic!("expected a placed point")
    };
    assert_eq!(
        points[0].resolved,
        FinitePoint3::new(Point3::new(10.0, 20.0, 30.0))
    );
    assert_eq!(
        held.direction.as_ref().unwrap().resolved,
        UnitVector3::new(Vector3::new(0.0, 0.0, -1.0))
    );
    assert!(matches!(
        held.extent,
        Some(Limit::Amount(Dimension::Parameter(_)))
    ));
    let bore = bore(&stated);
    assert!(matches!(bore.diameter, Some(Dimension::Parameter(_))));
    assert_eq!(bore.head, Some(HoleHead::Plain));
    assert_eq!(bore.bottom, Some(HoleBottom::Flat));
    let Some(Targets::Selected(targets)) = &held.targets else {
        panic!("expected selected bodies")
    };
    assert_eq!(targets.at, Anchor::Input);
    assert_eq!(names(targets), [81]);
}

fn target_records(
    groups: Vec<DesignConstructionOperandGroup>,
    row: Option<cadmpeg_f3d_native::records::entity_header::SegmentType>,
) -> (Option<Vec<i64>>, Vec<LossNote>) {
    let mut document = Document::new([hole_scope(extent())])
        .groups(groups)
        .parameter("HoleDiameter", LENGTH, number(4.0))
        .parameter("HoleDepth", LENGTH, number(10.0))
        .parameter("TipAngle", ANGLE, number(std::f64::consts::PI));
    document.records.design_face_operands.push(face());
    document.records.design_types.extend(row);
    let stated = document.stated();
    let targets = hole(&stated).targets.as_ref().unwrap();
    let records = if *targets == Targets::unread(Anchor::Input) {
        assert!(stated.lost("the target bodies"));
        None
    } else {
        let Targets::Selected(selection) = targets else {
            panic!("expected selected bodies")
        };
        assert!(stated.complete(), "{:?}", stated.losses);
        Some(names(selection))
    };
    (records, stated.losses)
}

fn unverified(losses: &[LossNote]) -> bool {
    let code = F3dLossCode::HoleParticipantBodyUnverified.kind();
    losses.iter().any(|loss| loss.code == code)
}

#[test]
fn a_hole_names_every_member_of_its_body_group_as_a_target() {
    use cadmpeg_f3d_native::records::feature::path_features::pipe::BODY_GUID;
    for (registered, unregistered) in [(&[81, 91, 101][..], false), (&[81, 91][..], true)] {
        let read = |ordinal, role| {
            target_records(
                vec![group(ordinal, 80, &[81, 91, 101], role)],
                Some(design_type_row(BODY_GUID, 1, "Fusion", registered)),
            )
        };
        let first = read(0, DesignOperandRole::BODIES_A);
        assert_eq!(first.0, Some(vec![81, 91, 101]));
        assert_eq!(unverified(&first.1), unregistered);
        assert_eq!(read(4, DesignOperandRole::BODIES_B), first);
    }
}

#[test]
fn a_hole_without_one_group_of_whole_bodies_keeps_its_targets_unread() {
    use cadmpeg_f3d_native::records::feature::path_features::pipe::BODY_GUID;
    let bodies = |ordinal, record, role| group(ordinal, record, &[record + 1], role);
    let one = || vec![bodies(1, 80, DesignOperandRole::BODIES_A)];
    let other = "5662F619-2281-4AD9-93DC-1FCFDA1062E7";
    for (groups, row) in [
        (Vec::new(), None),
        (vec![bodies(1, 80, DesignOperandRole::ROLE_0X5)], None),
        (
            vec![
                bodies(1, 80, DesignOperandRole::BODIES_A),
                bodies(2, 90, DesignOperandRole::BODIES_B),
            ],
            Some(design_type_row(BODY_GUID, 1, "Fusion", &[81, 91])),
        ),
        (one(), Some(design_type_row(other, 1, "Fusion", &[81]))),
        (one(), Some(design_type_row(BODY_GUID, 2, "Fusion", &[81]))),
        (
            vec![bodies(1, 80, DesignOperandRole::BODIES_B)],
            Some(design_type_row(other, 1, "Fusion", &[81])),
        ),
    ] {
        let (records, losses) = target_records(groups, row);
        assert_eq!(records, None);
        assert!(!unverified(&losses));
    }
}

const META: &str = "f3d:Design/MetaStream.dat";

fn plane_point_document(
    identity: u64,
    secondary: Option<u64>,
    others: impl IntoIterator<Item = DesignParameterScope>,
    rows: impl IntoIterator<Item = cadmpeg_f3d_native::records::entity_header::SegmentType>,
) -> Document {
    let mut selection = cadmpeg_core::json!({
        "record_index": 80, "byte_offset": 0, "class_tag": "333",
        "asset_id": "53aa8ab4-194a-434b-bd52-8c6d761dc147", "asset_id_offset": 0,
        "context_id": "8e685642-4d68-4909-96d0-0dd4437491b6", "context_id_offset": 0,
        "identity_record_index": 83, "identity_record_offset": 0,
        "primary_identity": identity, "primary_identity_offset": 0,
        "next_record_index": 84, "next_byte_offset": 0
    });
    if let Some(secondary) = secondary {
        selection["secondary_identity"] = secondary.into();
        selection["secondary_identity_offset"] = 0.into();
    }
    let mut scope = hole_scope(extent());
    let DesignScopePayloadMut::Hole(slot) = scope.payload_mut() else {
        panic!("hole scope")
    };
    slot.point = Some(
        json::from_value(cadmpeg_core::json!({
            "point_record_index": 1, "point_record_byte_offset": 2,
            "position": [0.0, 0.0, 0.0], "position_offset": 3,
            "direction": [0.0, 0.0, 1.0], "direction_offset": 4,
            "point_parameters": [0.0, 0.0], "point_parameter_offsets": [5, 6],
            "reference_type": 14, "reference_type_offset": 7,
            "input_record_indices": [80], "input_record_offsets": [9],
            "plane_selection": selection,
            "locations": [{
                "record_index": 5, "position": [1.0, 2.0, 3.0],
                "position_offset": 6, "reference_type": 12
            }]
        }))
        .unwrap(),
    );
    let mut document = Document::new(std::iter::once(scope).chain(others).collect::<Vec<_>>());
    document.records.design_types =
        crate::test_support::origin_types::origin_design_types(META, 40);
    document.records.design_types.extend(rows);
    document
        .records
        .design_types
        .push(crate::test_support::origin_types::component_row(META, [1]));
    document
        .groups([group(1, 80, &[81], DesignOperandRole::BODIES_A)])
        .parameter("HoleDiameter", LENGTH, number(4.0))
        .parameter("HoleDepth", LENGTH, number(10.0))
        .parameter("TipAngle", ANGLE, number(std::f64::consts::PI))
}

#[test]
fn a_hole_on_a_construction_plane_starts_on_the_plane_that_its_selection_names() {
    use crate::design_v11::body::tests::{datum, picks, work_plane};
    use crate::test_support::origin_types::{other_type_row, plane_row};
    let stated = plane_point_document(72, None, [work_plane(73)], [plane_row(META, 72)]).stated();
    assert!(stated.complete(), "{:?}", stated.losses);
    assert_eq!(
        picks(hole(&stated).start.as_ref().unwrap())[0].target,
        datum(&work_plane(73))
    );
    let mut away = work_plane(75);
    away.work_plane_frame_mut().unwrap().work_plane_entity = Some(72);
    let away =
        plane_point_document(72, None, [work_plane(74), away], [plane_row(META, 72)]).stated();
    assert_eq!(
        picks(hole(&away).start.as_ref().unwrap())[0].target,
        datum(&work_plane(75))
    );
    let origin = plane_point_document(43, None, [work_plane(44)], []).stated();
    assert!(origin.complete(), "{:?}", origin.losses);
    assert_eq!(
        picks(hole(&origin).start.as_ref().unwrap())[0].target,
        cadmpeg_ir::design::selection::PickTarget::Principal {
            entity: cadmpeg_ir::design::selection::PrincipalEntity::XyPlane,
            container: None,
        }
    );
    let cases: [fn() -> Document; 8] = [
        || plane_point_document(72, Some(5), [work_plane(73)], [plane_row(META, 72)]),
        || plane_point_document(43, Some(5), [work_plane(44)], []),
        || plane_point_document(40, None, [work_plane(41)], []),
        || {
            let mut two_components = plane_point_document(43, None, [work_plane(44)], []);
            two_components
                .records
                .design_types
                .push(crate::test_support::origin_types::component_row(META, [2]));
            two_components
        },
        || {
            plane_point_document(
                72,
                None,
                [work_plane(73)],
                [plane_row(META, 72), other_type_row(META, 72)],
            )
        },
        || plane_point_document(72, None, [work_plane(73)], [other_type_row(META, 72)]),
        || plane_point_document(72, None, [work_plane(74)], [plane_row(META, 72)]),
        || {
            plane_point_document(
                72,
                None,
                [scope_at(DesignFeatureKind::Extrude, 73)],
                [plane_row(META, 72)],
            )
        },
    ];
    for case in cases {
        assert!(case().stated().lost("the start face"));
    }
    let mut faced = plane_point_document(72, None, [work_plane(73)], [plane_row(META, 72)]);
    faced.records.design_face_operands.push(face());
    assert_eq!(names(hole(&faced.stated()).start.as_ref().unwrap()), [70]);
}

#[test]
fn an_older_hole_charges_only_its_travel_along_the_normal() {
    for (word, control, z, assumed) in [
        (None, 0, -1.0, false),
        (None, 1, 1.0, true),
        (Some(located(HOLE_TAP_SIMPLE)), 1, 1.0, false),
    ] {
        let stated = document(DesignHoleExtent {
            leading_word: word,
            direction_control: Some(located(control)),
            ..extent()
        })
        .stated();
        assert!(!stated.lost("the drilling direction"));
        let held = hole(&stated);
        assert_eq!(
            held.direction,
            Some(Construction::new(
                Vec::new(),
                UnitVector3::normalized(Vector3::new(0.0, 0.0, z))
            ))
        );
        assert!(held.native_options.is_empty());
        assert_eq!(
            stated.noted(F3dLossCode::HoleDirectionControlAssumed),
            assumed
        );
    }
}

#[test]
fn the_hole_type_states_the_head() {
    let stated = document(DesignHoleExtent {
        hole_type: Some(located(1)),
        ..extent()
    })
    .parameter("CBDiameter", LENGTH, number(8.0))
    .parameter("CBDepth", LENGTH, number(2.0))
    .stated();
    assert!(stated.complete());
    assert!(matches!(
        bore(&stated).head,
        Some(HoleHead::Counterbore {
            diameter: Some(_),
            depth: Some(_)
        })
    ));
    let stated = document(DesignHoleExtent {
        hole_type: Some(located(2)),
        ..extent()
    })
    .parameter("CSDiameter", LENGTH, number(8.0))
    .stated();
    assert!(stated.marked && stated.lost("a size of the countersink"));
    assert!(matches!(
        &bore(&stated).head,
        Some(HoleHead::Countersink(Cone {
            diameter: Some(_),
            angle: None,
            ..
        }))
    ));
}

#[test]
fn a_clearance_hole_states_its_standard_and_a_tapped_one_marks_its_thread() {
    let standard = DesignHoleStandard {
        offset: 0,
        standard: "ISO".to_owned(),
        fit: "Normal".to_owned(),
        size: "M4".to_owned(),
        fastener: "Socket Head".to_owned(),
    };
    let stated = document(DesignHoleExtent {
        leading_word: Some(located(HOLE_TAP_CLEARANCE)),
        standard: Some(standard.clone()),
        ..extent()
    })
    .stated();
    assert!(stated.complete());
    let stated_standard = hole(&stated).standard.as_ref().unwrap();
    assert_eq!(stated_standard.standard.as_str(), "ISO");
    assert_eq!(
        stated_standard.class.as_ref().map(NonBlankString::as_str),
        Some("Normal")
    );
    let stated = document(DesignHoleExtent {
        leading_word: Some(located(2)),
        standard: Some(standard),
        ..extent()
    })
    .stated();
    assert!(stated.marked && stated.lost("the thread"));
    assert_eq!(hole(&stated).standard, None);
}

#[test]
fn a_hole_size_without_a_standard_name_stays_in_native_options() {
    let stated = document(DesignHoleExtent {
        leading_word: Some(located(HOLE_TAP_CLEARANCE)),
        standard: Some(DesignHoleStandard {
            offset: 0,
            standard: String::new(),
            fit: "Normal".to_owned(),
            size: "M4".to_owned(),
            fastener: "Socket Head".to_owned(),
        }),
        ..extent()
    })
    .stated();
    assert_eq!(hole(&stated).standard, None);
    for name in ["f3d:hole_fit", "f3d:hole_size", "f3d:hole_fastener"] {
        assert!(
            hole(&stated)
                .native_options
                .keys()
                .any(|key| key.as_str() == name),
            "{name}: {:?}",
            hole(&stated).native_options
        );
    }
}

#[test]
fn the_thread_of_a_tapped_hole_states_its_tap_type_and_internal_side() {
    let names = [
        cadmpeg_ir::codec_name!("f3d:hole_tap_type"),
        cadmpeg_ir::codec_name!("f3d:external"),
    ];
    let options = |stated: &Stated| {
        names
            .each_ref()
            .map(|name| hole(stated).native_options.contains_key(name))
    };
    let m4 = || hole_thread(0.41095, 0.3645, 0.3332);
    let internal = tapped(HOLE_TAP_TAPPED, Some(m4()));
    assert!(hole(&internal).thread.is_some());
    assert_eq!(options(&internal), [false, false]);
    assert!(!internal.native("f3d:hole_tap_type") && !internal.native("f3d:external"));

    let mut external = m4();
    external.extended.as_mut().unwrap().external = true;
    assert_eq!(
        options(&tapped(HOLE_TAP_TAPPED, Some(external))),
        [false, true]
    );

    let mut unread_side = m4();
    unread_side.extended = None;
    assert_eq!(
        options(&tapped(HOLE_TAP_TAPPED, Some(unread_side))),
        [false, false]
    );

    assert_eq!(options(&tapped(HOLE_TAP_TAPPED, None)), [true, false]);
    assert_eq!(
        options(&tapped(HOLE_TAP_TAPER_TAPPED, Some(m4()))),
        [true, false]
    );
    assert_eq!(options(&tapped(HOLE_TAP_CLEARANCE, None)), [false, false]);
    for tap in [HOLE_TAP_SIMPLE, HOLE_TAP_CLEARANCE, 4] {
        assert_eq!(options(&tapped(tap, Some(m4()))), [true, false], "{tap}");
    }

    let mut external = m4();
    external.extended.as_mut().unwrap().external = true;
    assert_eq!(
        options(&tapped(HOLE_TAP_TAPER_TAPPED, Some(external))),
        [true, true]
    );

    let threaded = |word: Option<u32>, records: &[u32]| {
        let mut document = document(DesignHoleExtent {
            leading_word: word.map(located),
            ..extent()
        });
        for &record in records {
            document.records.design_parameter_scopes.push(scope_at(
                cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::Thread(Some(m4())),
                record,
            ));
        }
        document.stated()
    };
    let unworded = threaded(None, &[40]);
    assert!(hole(&unworded).thread.is_some());
    assert_eq!(options(&unworded), [false, false]);
    let two = threaded(Some(HOLE_TAP_TAPPED), &[40, 50]);
    assert!(hole(&two).thread.is_none());
    assert_eq!(options(&two), [true, false]);
}

#[test]
fn a_reference_edge_fixes_the_point_by_its_distance() {
    let edge = |record: u32| group(record, record, &[record + 1], DesignOperandRole::ROLE_0X21);
    let one = document(extent())
        .groups([edge(50)])
        .parameter("RefDim1", LENGTH, number(6.0))
        .stated();
    assert!(one.complete());
    let HolePositions::Placed(points) = &hole(&one).positions else {
        panic!("expected a placed point")
    };
    let input = &points[0].inputs[0];
    assert_eq!(names(reference(input)), [51]);
    assert_eq!(input.role.as_ref().unwrap().relation, Relation::Offset);
    assert!(matches!(
        input.value,
        Some(ScalarDimension::Length(Dimension::Parameter(_)))
    ));
    let two_document = document(extent())
        .groups([edge(50), edge(60)])
        .parameter("RefDim1", LENGTH, number(6.0))
        .parameter("RefDim2", LENGTH, number(7.0));
    let two = two_document.stated();
    assert!(two.complete());
    let HolePositions::Placed(points) = &hole(&two).positions else {
        panic!("expected a placed point")
    };
    let distances = points[0]
        .inputs
        .iter()
        .map(|input| {
            assert_eq!(input.role.as_ref().unwrap().relation, Relation::Offset);
            let Some(ScalarDimension::Length(Dimension::Parameter(distance))) = &input.value else {
                panic!("expected a distance")
            };
            (names(reference(input)), distance.clone())
        })
        .collect::<Vec<_>>();
    let [(first_edge, first), (second_edge, second)] = distances.as_slice() else {
        panic!("expected two distances")
    };
    assert_eq!(
        (first_edge.as_slice(), second_edge.as_slice()),
        ([51].as_slice(), [61].as_slice())
    );
    let [.., ref_dim_1, ref_dim_2] = two_document.parameters.as_slice() else {
        panic!("expected the two distance parameters")
    };
    assert_eq!((first, second), (&ref_dim_1.id, &ref_dim_2.id));
    let reversed = document(extent())
        .groups([
            group(1, 50, &[51], DesignOperandRole::ROLE_0X21),
            group(0, 60, &[61], DesignOperandRole::ROLE_0X21),
        ])
        .parameter("RefDim2", LENGTH, number(7.0))
        .parameter("RefDim1", LENGTH, number(6.0));
    let reversed_stated = reversed.stated();
    let HolePositions::Placed(points) = &hole(&reversed_stated).positions else {
        panic!("expected a placed point")
    };
    let [.., ref_dim_2, ref_dim_1] = reversed.parameters.as_slice() else {
        panic!("expected the two distance parameters")
    };
    let paired = points[0]
        .inputs
        .iter()
        .map(|input| {
            let Some(ScalarDimension::Length(Dimension::Parameter(distance))) = &input.value else {
                panic!("expected a distance")
            };
            (names(reference(input)), distance.clone())
        })
        .collect::<Vec<_>>();
    assert_eq!(
        paired,
        [
            (vec![61], ref_dim_1.id.clone()),
            (vec![51], ref_dim_2.id.clone())
        ]
    );
    for unpaired in [
        document(extent())
            .groups([edge(50)])
            .parameter("RefDim1", LENGTH, number(6.0))
            .parameter("RefDim2", LENGTH, number(7.0))
            .stated(),
        document(extent())
            .groups([edge(50), edge(60)])
            .parameter("RefDim1", LENGTH, number(6.0))
            .stated(),
        document(extent())
            .parameter("RefDim1", LENGTH, number(6.0))
            .stated(),
    ] {
        assert!(unpaired.marked && unpaired.lost("the distances of a position"));
    }
}

fn edge_document(reference_type: u32, fraction: Option<f64>) -> Document {
    let mut document = document(extent());
    let DesignScopePayloadMut::Hole(slot) =
        document.records.design_parameter_scopes[0].payload_mut()
    else {
        panic!("hole scope")
    };
    let locations = &mut slot.point.as_mut().unwrap().locations;
    let mut location = locations[0].clone();
    location.reference_type = reference_type;
    location.edge = Some(DesignHoleEdge {
        record_index: 90,
        fraction: fraction.map(|value| located(FiniteReal::new(value).unwrap())),
    });
    locations.push(location);
    document
}

#[test]
fn a_point_record_on_an_edge_states_the_edge_and_the_place_on_it() {
    let input = |stated: &Stated| {
        let HolePositions::Placed(points) = &hole(stated).positions else {
            panic!("expected a placed point")
        };
        assert_eq!(
            points[0].resolved,
            FinitePoint3::new(Point3::new(10.0, 20.0, 30.0))
        );
        let [input] = points[0].inputs.as_slice() else {
            panic!("expected one input")
        };
        assert_eq!(names(reference(input)), [90]);
        (
            input.role.as_ref().unwrap().relation.clone(),
            input.value.clone(),
        )
    };
    for (fraction, assumed) in [(0.0, false), (0.5, true), (1.0, false)] {
        let stated = edge_document(11, Some(fraction)).stated();
        assert!(stated.complete());
        assert_eq!(stated.noted(F3dLossCode::HoleEdgeFractionAssumed), assumed);
        let ratio = Dimension::Literal(FiniteReal::new(fraction).unwrap());
        assert_eq!(
            input(&stated),
            (Relation::AtParameter, Some(ScalarDimension::Ratio(ratio)))
        );
    }
    let center = edge_document(5, None).stated();
    assert!(center.complete());
    assert_eq!(input(&center), (Relation::Center, None));
    for fraction in [None, Some(1.5)] {
        let stated = edge_document(11, fraction).stated();
        assert!(stated.marked && stated.lost("the place of a position on its edge"));
        assert_eq!(input(&stated), (Relation::Coincident, None));
    }
}

/// f3d.md: the Hole enters at the carrier position, and the axis of the edge
/// goes through it.
#[test]
fn an_edge_center_off_the_face_states_the_axis_of_its_edge() {
    for (height, relation) in [
        (3.0, Relation::Center),
        (2.5, Relation::AxisOf),
        (3.5, Relation::AxisOf),
    ] {
        let mut document = edge_document(5, None);
        let DesignScopePayloadMut::Hole(slot) =
            document.records.design_parameter_scopes[0].payload_mut()
        else {
            panic!("hole scope")
        };
        slot.point.as_mut().unwrap().locations[1].position =
            crate::test_support::reals([1.0, 2.0, height]);
        let stated = document.stated();
        assert!(stated.complete());
        let HolePositions::Placed(points) = &hole(&stated).positions else {
            panic!("expected a placed point")
        };
        assert_eq!(
            points[0].resolved,
            FinitePoint3::new(Point3::new(10.0, 20.0, 30.0))
        );
        let [input] = points[0].inputs.as_slice() else {
            panic!("expected one input")
        };
        assert_eq!(input.role.as_ref().unwrap().relation, relation);
    }
}

fn place_between(fraction: f64, ends: [f64; 2]) -> (Option<ScalarDimension>, Option<bool>, bool) {
    let mut document = edge_document(11, Some(fraction));
    document.records.design_parameter_scopes[0]
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(4);
            draft.layout_fixture_tail();
        })
        .unwrap();
    document.records.design_entity_selection_operands = vec![entity(90, 900, Some(7))];
    let point = |x: f64| FinitePoint3::new(Point3::new(x, 20.0, 30.0)).unwrap();
    let mut side = edge_at(7, point(0.5 * (ends[0] + ends[1])));
    side.witness.endpoints = Some(ends.map(point));
    document.records.design_parameter_scopes[0].input_states = vec![state(4, vec![side])];
    let stated = document.stated();
    let HolePositions::Placed(points) = &hole(&stated).positions else {
        panic!("expected a placed point")
    };
    let [input] = points[0].inputs.as_slice() else {
        panic!("expected one input")
    };
    (
        input.value.clone(),
        input.reversed,
        stated.noted(F3dLossCode::HoleEdgeFractionAssumed),
    )
}

/// f3d.md: the place is `0` at the start of the edge and `1` at its end, and
/// between them a fraction of the length of a straight edge.
#[test]
fn a_place_on_an_edge_is_compared_with_the_ends_of_the_edge() {
    for (fraction, ends, reversed, assumed) in [
        (0.5, [0.0, 20.0], None, false),
        (0.5, [0.0, 24.0], None, true),
        (0.0, [10.0, 50.0], None, false),
        (1.0, [-30.0, 10.0], None, false),
        (0.0, [10.0, 10.0], None, false),
        (0.0, [50.0, 10.0], Some(true), true),
        (1.0, [10.0, -30.0], Some(true), true),
        (0.25, [40.0, 0.0], Some(true), true),
        (0.0, [0.0, 50.0], None, true),
        (1.0, [0.0, 50.0], None, true),
    ] {
        let ratio = Dimension::Literal(FiniteReal::new(fraction).unwrap());
        assert_eq!(
            place_between(fraction, ends),
            (Some(ScalarDimension::Ratio(ratio)), reversed, assumed),
            "{fraction} {ends:?}"
        );
    }
}

pub(in crate::design_v11) fn body_recipe(
    record: u32,
    ordinal: u32,
    faces: &[u32],
) -> DesignBodyRecipeOperand {
    body_recipe_with(record, ordinal, &[faces])
}

fn body_recipe_with(record: u32, ordinal: u32, references: &[&[u32]]) -> DesignBodyRecipeOperand {
    let width = 12 * u64::try_from(references.len()).unwrap();
    DesignBodyRecipeOperand::try_new(DesignBodyRecipeOperandDraft {
        id: format!("{STREAM}:body-recipe#{record}"),
        scope_record_index: SCOPE,
        owner: DesignOperandOwner::ScopeReference {
            scope_reference_ordinal: ordinal,
        },
        record_index: record,
        byte_offset: 0,
        class_tag: "312".to_owned().try_into().unwrap(),
        asset_id: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 44 + width,
        context_id: "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e"
            .to_owned()
            .try_into()
            .unwrap(),
        context_id_offset: 132,
        selector_tail: None,
        references: references
            .iter()
            .zip(0u64..)
            .map(|(faces, index)| DesignBodyRecipeReference {
                design_reference: 301 + index,
                design_reference_offset: 25 + 12 * index,
                form: 33,
                form_offset: 33 + 12 * index,
                candidate_faces: face_ids(faces),
                preceding_candidate_faces: face_ids(faces),
                preceding_body_slots: vec![1],
            })
            .collect(),
        nested_record_index: u64::from(record + 3),
        nested_record_index_offset: 26 + width,
        recipe_id: format!("{STREAM}:recipe#{record}"),
        resolved_face_slot: None,
        resolved_body_state_id: None,
        resolved_body_slot: None,
        resolved_body_face_slots: Vec::new(),
        next_record_index: record + 4,
        next_byte_offset: 300,
    })
    .unwrap()
}

fn face_ids(faces: &[u32]) -> Vec<FaceId> {
    faces
        .iter()
        .map(|face| FaceId::mint(format!("f3d:brep:entity#{face}")).unwrap())
        .collect()
}

fn through_all(
    references: &[u32],
    faces: Vec<DesignFaceOperand>,
    members: &[u32],
    groups: Vec<DesignConstructionOperandGroup>,
    bodies: Vec<DesignBodyRecipeOperand>,
) -> (Option<Limit<Length>>, bool, bool) {
    let scope = crate::design_v11::body::tests::referring(
        hole_scope(DesignHoleExtent {
            extent_control: Some(1),
            saved_non_distance_depth: Some(located(FiniteReal::new(1.0).unwrap())),
            ..extent()
        }),
        references,
    );
    let mut document = Document::new([scope])
        .groups([group(8, 28, members, DesignOperandRole::ROLE_0X5)])
        .groups(groups)
        .parameter("HoleDiameter", LENGTH, number(4.0))
        .parameter("TipAngle", ANGLE, number(std::f64::consts::PI));
    document.records.design_face_operands.extend(faces);
    document.records.design_body_recipe_operands.extend(bodies);
    let stated = document.stated();
    (
        hole(&stated).extent.clone(),
        stated.noted(F3dLossCode::HoleThroughAllBodyFaceAssumed),
        stated.noted(F3dLossCode::HoleThroughAllAssumed),
    )
}

#[test]
fn a_through_all_hole_skips_the_unnamed_face_after_its_role_0x5_body() {
    use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::{BoundedFace, Face};
    let references = [20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 33];
    let start = || {
        vec![
            face_at(22, 2, Face),
            face_at(23, 3, BoundedFace),
            face_at(24, 4, BoundedFace),
            face_at(25, 5, BoundedFace),
        ]
    };
    let with = |extra: Vec<DesignFaceOperand>| start().into_iter().chain(extra).collect::<Vec<_>>();
    let unexplained = (Some(Limit::ThroughAll), false, true);
    let unread = (Some(Limit::Unread), false, false);
    let through = (Some(Limit::ThroughAll), false, false);
    let follower = || face_at(33, 10, BoundedFace);
    let body = || vec![body_recipe(29, 9, &[])];
    assert_eq!(
        through_all(
            &references,
            with(vec![follower()]),
            &[29],
            Vec::new(),
            body()
        ),
        through
    );
    assert_eq!(
        through_all(
            &references,
            with(vec![follower()]),
            &[29],
            Vec::new(),
            Vec::new()
        ),
        unread
    );
    assert_eq!(
        through_all(
            &references,
            with(vec![follower()]),
            &[29, 30],
            Vec::new(),
            body()
        ),
        unread
    );
    assert_eq!(
        through_all(
            &references,
            with(vec![face_at(33, 10, Face)]),
            &[29],
            Vec::new(),
            body()
        ),
        unexplained
    );
    let mut named = follower();
    named.recipe_references.push(DesignRecipeReference {
        selector: 1,
        selector_offset: 61,
        token: "3".into(),
        token_integer: 0,
        discriminator: 0,
        token_offset: 62,
        design_reference: 303,
        design_reference_offset: 63,
        candidate_faces: Vec::new(),
        candidate_edges: Vec::new(),
        alternate_selector_faces: Vec::new(),
        alternate_selector_edges: Vec::new(),
        operand_offset: None,
    });
    let mut discriminated = named.clone();
    discriminated.recipe_references[0].discriminator = 0x0400_0200;
    let mut joined = discriminated.clone();
    joined.recipe_references[0].candidate_faces = face_ids(&[3]);
    for (operand, expected) in [
        (named, &unexplained),
        (discriminated, &through),
        (joined, &unexplained),
    ] {
        assert_eq!(
            &through_all(&references, with(vec![operand]), &[29], Vec::new(), body()),
            expected
        );
    }
    assert_eq!(
        through_all(
            &references,
            with(vec![face_at(26, 6, BoundedFace), follower()]),
            &[29],
            Vec::new(),
            body()
        ),
        unexplained
    );
    assert_eq!(
        through_all(
            &references,
            with(vec![follower()]),
            &[29],
            vec![group(7, 27, &[26], DesignOperandRole::ROLE_0X5)],
            body()
        ),
        unread
    );
    let start_after_body = [20, 21, 28, 29, 33, 34];
    assert_eq!(
        through_all(
            &start_after_body,
            vec![face_at(33, 4, BoundedFace), face_at(34, 5, BoundedFace)],
            &[29],
            Vec::new(),
            body()
        ),
        through
    );
}

fn support_context(slot: i64) -> DesignHistoricalFaceSupportContext {
    DesignHistoricalFaceSupportContext {
        active_face_slot: slot,
        surface_slot: slot + 1,
        preceding_face_slots: vec![slot],
        preceding_face_boundaries: Vec::new(),
        changed_preceding_face_slots: Vec::new(),
        preceding_surface: None,
    }
}

#[test]
fn a_through_all_hole_skips_the_face_after_its_body_that_names_the_body() {
    use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::{BoundedFace, Face};
    let references = [20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 33];
    let unexplained = (Some(Limit::ThroughAll), false, true);
    let assumed = (Some(Limit::ThroughAll), true, false);
    let body = [8, 13, 19];
    let extent = |edit: &dyn Fn(&mut DesignFaceOperand),
                  members: &[u32],
                  bodies: Vec<DesignBodyRecipeOperand>| {
        let mut follower = face_at(33, 10, BoundedFace);
        follower.candidate_faces = face_ids(&body);
        follower.unreferenced_candidate_faces = face_ids(&body);
        follower.preceding_candidate_faces = face_ids(&body);
        follower.changed_candidate_faces = face_ids(&[13, 19]);
        follower.historical_support_contexts = body
            .iter()
            .map(|&face| support_context(face.into()))
            .collect();
        edit(&mut follower);
        through_all(
            &references,
            vec![
                face_at(22, 2, Face),
                face_at(23, 3, BoundedFace),
                face_at(24, 4, BoundedFace),
                face_at(25, 5, BoundedFace),
                follower,
            ],
            &[29],
            vec![group(0, 20, members, DesignOperandRole::BODIES_A)],
            bodies,
        )
    };
    let bodies = || vec![body_recipe(21, 1, &body), body_recipe(29, 9, &body)];
    assert_eq!(extent(&|_| {}, &[21], bodies()), assumed);
    assert_eq!(
        extent(
            &|_| {},
            &[21],
            vec![body_recipe(21, 1, &body), body_recipe(29, 9, &[1, 2, 3])]
        ),
        assumed
    );
    assert_eq!(
        extent(&|_| {}, &[21], vec![body_recipe(29, 9, &body)]),
        unexplained
    );
    assert_eq!(
        extent(
            &|_| {},
            &[21, 26],
            vec![
                body_recipe(21, 1, &body),
                body_recipe(26, 6, &body),
                body_recipe(29, 9, &body)
            ]
        ),
        unexplained
    );
    assert_eq!(
        extent(
            &|_| {},
            &[21],
            vec![body_recipe(21, 1, &[8, 13]), body_recipe(29, 9, &body)]
        ),
        unexplained
    );
    assert_eq!(
        extent(
            &|_| {},
            &[21],
            vec![
                body_recipe_with(21, 1, &[&body, &[]]),
                body_recipe(29, 9, &body)
            ]
        ),
        unexplained
    );
    let mut replaced = body_recipe(21, 1, &body);
    for reference in replaced.reference_bindings_mut() {
        *reference.candidate_faces = face_ids(&[8, 19, 40]);
    }
    assert_eq!(
        extent(&|_| {}, &[21], vec![replaced, body_recipe(29, 9, &body)]),
        assumed
    );
    let two_faces = |follower: &mut DesignFaceOperand| {
        follower.candidate_faces = face_ids(&[8, 13]);
        follower.unreferenced_candidate_faces = face_ids(&[8, 13]);
        follower.preceding_candidate_faces = face_ids(&[8, 13]);
        follower.changed_candidate_faces = face_ids(&[13]);
        follower.historical_support_contexts = vec![support_context(8), support_context(13)];
    };
    assert_eq!(
        extent(
            &two_faces,
            &[21],
            vec![body_recipe(21, 1, &[8, 13]), body_recipe(29, 9, &[8, 13])]
        ),
        assumed
    );
    let one_face = |follower: &mut DesignFaceOperand| {
        follower.candidate_faces = face_ids(&[8]);
        follower.unreferenced_candidate_faces = face_ids(&[8]);
        follower.preceding_candidate_faces = face_ids(&[8]);
        follower.changed_candidate_faces.clear();
        follower.historical_support_contexts = vec![support_context(8)];
    };
    assert_eq!(
        extent(
            &one_face,
            &[21],
            vec![body_recipe(21, 1, &[8]), body_recipe(29, 9, &[8])]
        ),
        unexplained
    );
    assert_eq!(
        extent(
            &|follower| follower.candidate_faces = face_ids(&[8, 8, 13, 19]),
            &[21],
            bodies()
        ),
        assumed
    );
    let unslotted = || {
        let mut faces = face_ids(&body);
        faces[0] = FaceId::mint("f3d:brep:entity#top").unwrap();
        faces
    };
    let mut unslotted_body = body_recipe(21, 1, &body);
    for reference in unslotted_body.reference_bindings_mut() {
        *reference.preceding_candidate_faces = unslotted();
    }
    let unslotted_follower = |follower: &mut DesignFaceOperand| {
        follower.candidate_faces = unslotted();
        follower.unreferenced_candidate_faces = unslotted();
        follower.preceding_candidate_faces = unslotted();
        follower.historical_support_contexts.remove(0);
    };
    assert_eq!(
        extent(
            &unslotted_follower,
            &[21],
            vec![unslotted_body, body_recipe(29, 9, &body)]
        ),
        unexplained
    );
    let refused: [&dyn Fn(&mut DesignFaceOperand); 15] = [
        &|follower| {
            follower.candidate_faces = face_ids(&[8, 13, 19, 40]);
            follower.unreferenced_candidate_faces = face_ids(&[8, 13, 19, 40]);
        },
        &|follower| {
            follower
                .historical_support_contexts
                .push(support_context(40));
        },
        &|follower| follower.historical_support_contexts[0].preceding_face_slots = vec![40],
        &|follower| {
            follower.historical_support_contexts[0].changed_preceding_face_slots = vec![40];
        },
        &|follower| follower.preceding_candidate_faces.clear(),
        &|follower| follower.preceding_candidate_faces = face_ids(&[8, 13]),
        &|follower| follower.first_reference_support_contexts = vec![support_context(8)],
        &|follower| follower.candidate_faces = face_ids(&[8, 13]),
        &|follower| follower.unreferenced_candidate_faces = face_ids(&[8, 13]),
        &|follower| follower.preceding_candidate_faces = face_ids(&[8, 40]),
        &|follower| follower.changed_candidate_faces = face_ids(&[40]),
        &|follower| follower.alternate_selector_candidate_faces = face_ids(&[8]),
        &|follower| follower.resolved_face_slots = vec![8],
        &|follower| follower.resolved_active_face = face_ids(&[8]).pop(),
        &|follower| {
            follower.group = Some(DesignOperandGroup {
                group_record_index: 27,
                group_member_ordinal: 0,
            });
        },
    ];
    for (case, edit) in refused.iter().enumerate() {
        assert_eq!(extent(*edit, &[21], bodies()), unexplained, "case {case}");
    }
    let unnamed = |follower: &mut DesignFaceOperand| {
        follower.candidate_faces.clear();
        follower.unreferenced_candidate_faces.clear();
        follower.preceding_candidate_faces.clear();
        follower.changed_candidate_faces.clear();
        follower.historical_support_contexts.clear();
    };
    for lane in 0..8 {
        let edit = |follower: &mut DesignFaceOperand| {
            unnamed(follower);
            match lane {
                0 => follower.candidate_faces = face_ids(&[8]),
                1 => follower.unreferenced_candidate_faces = face_ids(&[8]),
                2 => follower.preceding_candidate_faces = face_ids(&[8]),
                3 => follower.changed_candidate_faces = face_ids(&[8]),
                4 => follower.historical_support_contexts = vec![support_context(8)],
                5 => follower.first_reference_support_contexts = vec![support_context(8)],
                6 => follower.alternate_selector_candidate_faces = face_ids(&[8]),
                _ => follower.resolved_face_slots = vec![8],
            }
        };
        assert_eq!(extent(&edit, &[21], bodies()), unexplained, "lane {lane}");
    }
    assert_eq!(
        extent(&unnamed, &[21], bodies()),
        (Some(Limit::ThroughAll), false, false)
    );
}

#[test]
fn a_hole_to_a_face_names_the_face_of_its_extent() {
    let saved = DesignHoleExtent {
        saved_non_distance_depth: Some(located(FiniteReal::new(1.0).unwrap())),
        ..extent()
    };
    let build = |extent: DesignHoleExtent| {
        Document::new([hole_scope(extent)])
            .groups([group(0, 100, &[101], DesignOperandRole::ROLE_0X5)])
            .parameter("HoleDiameter", LENGTH, number(4.0))
            .parameter("TipAngle", ANGLE, number(std::f64::consts::PI))
            .stated()
    };
    let to_face = build(saved.clone());
    let Some(Limit::ToGeometry { target, .. }) = &hole(&to_face).extent else {
        panic!("expected a face")
    };
    assert_eq!(names(target), [101]);
    let through = build(DesignHoleExtent {
        extent_control: Some(1),
        ..saved
    });
    assert_eq!(hole(&through).extent, Some(Limit::ThroughAll));
    let unread = build(extent());
    assert!(!unread.marked && unread.lost("the extent"));
    assert_eq!(hole(&unread).extent, Some(Limit::Unread));
    assert!(unread.noted(F3dLossCode::HoleTerminationUnresolved));
}

#[test]
fn a_hole_to_a_construction_plane_ends_at_the_plane_that_its_selection_names() {
    use crate::design_v11::body::tests::{entity, work_plane};
    let build = |identity: u64, plane_entity: Option<u32>| {
        let extent = DesignHoleExtent {
            saved_non_distance_depth: Some(located(FiniteReal::new(1.0).unwrap())),
            ..extent()
        };
        let mut plane = work_plane(40);
        plane.work_plane_frame_mut().unwrap().work_plane_entity = plane_entity;
        Document::new([hole_scope(extent), plane])
            .groups([group(0, 100, &[101], DesignOperandRole::ROLE_0X5)])
            .entities([entity(101, identity, None)])
            .parameter("HoleDiameter", LENGTH, number(4.0))
            .parameter("TipAngle", ANGLE, number(std::f64::consts::PI))
            .stated()
    };
    let to_plane = build(39, Some(39));
    assert!(!to_plane.noted(F3dLossCode::FeatureRevolvePlaneWorkPlaneAssumed));
    let unreferenced = build(39, None);
    assert!(unreferenced.noted(F3dLossCode::FeatureRevolvePlaneWorkPlaneAssumed));
    assert_eq!(hole(&unreferenced).extent, hole(&to_plane).extent);
    let away = build(37, Some(37));
    assert!(!away.noted(F3dLossCode::FeatureRevolvePlaneWorkPlaneAssumed));
    assert_eq!(hole(&away).extent, hole(&to_plane).extent);
    assert!(matches!(
        hole(&build(39, Some(37))).extent,
        Some(Limit::ToGeometry { .. })
    ));
    let Some(Limit::ToPlane(plane)) = &hole(&to_plane).extent else {
        panic!("expected a plane: {:?}", hole(&to_plane).extent)
    };
    assert_eq!(names(reference(&plane.inputs[0])), [101]);
    assert_eq!(
        plane.resolved.as_ref().unwrap().origin.get(),
        cadmpeg_ir::math::Point3::new(5.0, 0.0, 0.0)
    );
    assert!(matches!(
        hole(&build(50, Some(39))).extent,
        Some(Limit::ToGeometry { .. })
    ));
}

fn hole_thread(major: f64, pitch_diameter: f64, minor: f64) -> DesignThreadConstruction {
    let mut thread: DesignThreadConstruction = json::from_value(cadmpeg_core::json!({
        "form": "standard_extended", "class": "6H", "designation_offset": 100,
        "designation": "M4x0.7", "nominal_size_text": "4", "nominal_size": 4.0,
        "profile": "ISO Metric profile", "major_diameter": major,
        "minor_diameter": minor, "pitch_diameter": pitch_diameter, "pitch": 0.07,
        "modeled": false, "angle": 60.0, "face_group_record_indices": [],
        "extended": {"external": false, "right_handed": true}
    }))
    .unwrap();
    thread.form = cadmpeg_f3d_native::records::feature::thread::DesignThreadForm::CompactExtended(
        located(std::num::NonZeroU32::new(SCOPE).unwrap()),
    );
    thread
}

fn tapped(tap: u32, thread: Option<DesignThreadConstruction>) -> Stated {
    let mut document = document(DesignHoleExtent {
        leading_word: Some(located(tap)),
        ..extent()
    });
    if let Some(thread) = thread {
        document.records.design_parameter_scopes.push(scope_at(
            cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::Thread(Some(thread)),
            40,
        ));
    }
    document.stated()
}

#[test]
fn a_tapped_hole_keeps_its_stored_bore_beside_its_thread_minor_diameter() {
    let m4 = || Some(hole_thread(0.41095, 0.3645, 0.3332));
    let drill = Some(Dimension::Parameter(
        ParameterId::mint("f3d:model:parameter#0").unwrap(),
    ));
    let minor = |stated: &Stated| {
        hole(stated)
            .thread
            .as_ref()
            .and_then(|thread| match thread.minor_diameter {
                Some(Dimension::Literal(minor)) => Some(minor.get()),
                _ => None,
            })
    };

    let stated = tapped(HOLE_TAP_TAPPED, m4());
    assert_eq!(bore(&stated).diameter, drill);
    assert!(minor(&stated).is_some_and(|minor| (minor - 3.332).abs() < 1e-9));
    assert!(!stated.noted(F3dLossCode::HoleTappedDiameterStored));

    let unthreaded = tapped(HOLE_TAP_TAPPED, None);
    assert_eq!(bore(&unthreaded).diameter, drill);
    assert!(unthreaded.noted(F3dLossCode::HoleTappedDiameterStored));

    let unread_minor = tapped(
        HOLE_TAP_TAPPED,
        Some(hole_thread(1.7e308, 1.6e308, 1.5e308)),
    );
    assert!(hole(&unread_minor).thread.is_some() && minor(&unread_minor).is_none());
    assert!(unread_minor.noted(F3dLossCode::HoleTappedDiameterStored));

    let taper = tapped(HOLE_TAP_TAPER_TAPPED, m4());
    assert_eq!(bore(&taper).diameter, drill);
    assert!(!taper.noted(F3dLossCode::HoleTappedDiameterStored));
    assert!(taper.noted(F3dLossCode::HoleTaperTappedBoreCylindrical));
}

#[test]
fn a_hole_thread_length_is_its_thread_depth_parameter() {
    use cadmpeg_ir::design::ops::dressup::ThreadLength;
    let mut thread: cadmpeg_f3d_native::records::feature::thread::DesignThreadConstruction =
        json::from_value(cadmpeg_core::json!({
            "form": "standard_extended", "class": "6H", "designation_offset": 100,
            "designation": "M4x0.7", "nominal_size_text": "4", "nominal_size": 4.0,
            "profile": "ISO Metric profile", "major_diameter": 0.41095,
            "minor_diameter": 0.3332, "pitch_diameter": 0.3645, "pitch": 0.07,
            "modeled": false, "angle": 60.0, "face_group_record_indices": [],
            "extended": {"external": false, "right_handed": true}
        }))
        .unwrap();
    thread.form = cadmpeg_f3d_native::records::feature::thread::DesignThreadForm::CompactExtended(
        located(std::num::NonZeroU32::new(SCOPE).unwrap()),
    );
    let listed = |depth: Option<f64>, list: u32, role: &str| {
        let mut document = document(DesignHoleExtent {
            leading_word: Some(located(2)),
            ..extent()
        });
        document
            .records
            .design_parameter_scopes
            .push(crate::design_v11::body::tests::referring(
                scope_at(
                    cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::Thread(Some(
                        thread.clone(),
                    )),
                    40,
                ),
                &[41],
            ));
        document.records.design_parameter_owners.push(
            cadmpeg_f3d_native::records::parameters::DesignParameterOwner::try_from(
                cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire {
                    id: format!("{STREAM}:design-parameter-owner#41"),
                    byte_offset: 120,
                    frame_length: 104,
                    class_tag: "292".to_owned().try_into().unwrap(),
                    record_index: 41,
                    scope_record_index: 40,
                    local_ordinal: 1,
                    evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(0.4).unwrap(),
                    evaluated_value_offset: 160,
                    parameter_record_index: 40,
                    owned_ordinal: 0,
                    variant: Some(0),
                    companion_record_index: 42,
                },
            )
            .unwrap(),
        );
        if let Some(depth) = depth {
            document = document.parameter(role, LENGTH, number(depth));
            let native = format!("{STREAM}:design-parameter#40");
            document.parameters[3].native_ref =
                cadmpeg_ir::native::native_record_id(native.clone());
            document.places.insert(
                native,
                crate::design_v11::parameters::OwnerPlace {
                    list: (STREAM.to_owned(), list),
                    ordinal: 1,
                    owner_index: 41,
                    evaluated: FiniteReal::new(depth / 10.0).unwrap(),
                },
            );
        }
        let stated = document.stated();
        let length = hole(&stated)
            .thread
            .as_ref()
            .and_then(|thread| thread.length.clone());
        (
            length,
            stated.noted(F3dLossCode::HoleParametersIndependentAssumed),
        )
    };
    let length = |depth: Option<f64>, list: u32| listed(depth, list, "ThreadDepth");
    let literal = Some(ThreadLength::Blind(Dimension::Literal(
        cadmpeg_ir::scalar::PositiveLength::new(4.0).unwrap(),
    )));
    assert_eq!(
        length(Some(4.0), 40),
        (
            Some(ThreadLength::Blind(Dimension::Parameter(
                ParameterId::mint("f3d:model:parameter#3").unwrap()
            ))),
            false
        )
    );
    assert_eq!(length(None, 40), (literal.clone(), false));
    assert_eq!(length(Some(6.0), 40).0, literal);
    assert_eq!(length(Some(-4.0), 40).0, literal);
    assert_eq!(length(Some(4.0), SCOPE), (literal.clone(), true));
    assert!(!listed(Some(4.0), 40, "ThreadOffset").1);
    assert!(listed(Some(4.0), 40, "ThreadPitch").1);
}

#[test]
fn a_hole_notes_what_its_sizes_are_read_from() {
    let standard = || DesignHoleStandard {
        offset: 0,
        standard: "ISO".to_owned(),
        fit: "Normal".to_owned(),
        size: "M4".to_owned(),
        fastener: "Socket Head".to_owned(),
    };
    let tapped = |tap, standard| {
        document(DesignHoleExtent {
            leading_word: Some(located(tap)),
            standard,
            ..extent()
        })
        .stated()
    };
    let notes = [
        F3dLossCode::HoleTappedDiameterStored,
        F3dLossCode::HoleTaperTappedBoreCylindrical,
        F3dLossCode::HoleExtentLeadingWordAssumed,
        F3dLossCode::HoleStandardSizingAssumed,
    ];
    for (tap, standard, expected) in [
        (HOLE_TAP_SIMPLE, None, None),
        (HOLE_TAP_CLEARANCE, Some(standard()), None),
        (HOLE_TAP_SIMPLE, Some(standard()), Some(notes[3])),
        (HOLE_TAP_TAPPED, None, Some(notes[0])),
        (HOLE_TAP_TAPER_TAPPED, None, Some(notes[1])),
        (9, None, Some(notes[2])),
    ] {
        let stated = tapped(tap, standard);
        for note in notes {
            assert_eq!(stated.noted(note), expected == Some(note), "{tap}");
        }
    }

    let independent = F3dLossCode::HoleParametersIndependentAssumed;
    assert!(!document(extent()).stated().noted(independent));
    let other = document(extent()).parameter("CBDepth", LENGTH, number(2.0));
    assert!(other.stated().noted(independent));
    let repeated = document(extent()).parameter("HoleDepth", LENGTH, number(2.0));
    assert!(repeated.stated().noted(independent));
}

fn extent_lost(stated: &Stated) -> bool {
    stated
        .losses
        .iter()
        .any(|loss| loss.message.contains("the extent"))
}

#[test]
fn a_blind_pointed_hole_measures_its_depth_to_the_shoulder() {
    let mut document = Document::new([hole_scope(extent())]);
    document.records.design_face_operands.push(face());
    let stated = document
        .groups([group(1, 80, &[81], DesignOperandRole::BODIES_A)])
        .parameter("HoleDiameter", LENGTH, number(4.0))
        .parameter("HoleDepth", LENGTH, number(10.0))
        .parameter("TipAngle", ANGLE, number(118f64.to_radians()))
        .stated();
    assert!(stated.complete(), "{:?}", stated.losses);
    assert!(matches!(
        hole(&stated).extent,
        Some(Limit::Amount(Dimension::Parameter(_)))
    ));
    assert!(matches!(
        bore(&stated).bottom,
        Some(HoleBottom::DrillPoint {
            angle: Some(Dimension::Parameter(_)),
            depth_to: Some(DepthTo::Shoulder),
        })
    ));
}

#[test]
fn a_control_one_hole_whose_extent_group_holds_a_whole_body_is_through_all() {
    let build = |control: u8, saved: bool, whole_body: bool| {
        let mut document = document(DesignHoleExtent {
            extent_control: Some(control),
            saved_non_distance_depth: saved.then(|| located(FiniteReal::new(1.0).unwrap())),
            ..extent()
        })
        .groups([group(8, 100, &[101], DesignOperandRole::ROLE_0X5)]);
        if whole_body {
            document
                .records
                .design_body_recipe_operands
                .push(body_recipe(101, 8, &[7]));
        }
        document.stated()
    };
    let through = build(1, false, true);
    assert_eq!(hole(&through).extent, Some(Limit::ThroughAll));
    assert!(through.noted(F3dLossCode::HoleThroughAllAssumed));
    assert!(!extent_lost(&through), "{:?}", through.losses);

    for (saved, whole_body) in [(false, false), (true, true)] {
        let unproven = build(1, saved, whole_body);
        assert_eq!(hole(&unproven).extent, Some(Limit::Unread));
        assert!(extent_lost(&unproven));
        assert!(!unproven.noted(F3dLossCode::HoleThroughAllAssumed));
    }

    for whole_body in [false, true] {
        let distance = build(0, false, whole_body);
        assert!(matches!(hole(&distance).extent, Some(Limit::Amount(_))));
        assert!(!distance.noted(F3dLossCode::HoleThroughAllAssumed));
    }
}

const PLACED: DesignPlacementFace = DesignPlacementFace {
    slot: 3,
    drilled: false,
    replaced: false,
    named: false,
};

fn selecting_document(placement: Option<DesignPlacementFace>) -> Document {
    let mut scope = hole_scope(extent());
    let DesignScopePayloadMut::Hole(slot) = scope.payload_mut() else {
        panic!("hole scope")
    };
    let construction = slot.point.as_mut().unwrap();
    let selection = cadmpeg_core::json!({
            "record_index": 100, "byte_offset": 0, "class_tag": "333",
            "asset_id": "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA", "asset_id_offset": 0,
            "context_id": "BBBBBBBB-BBBB-4BBB-8BBB-BBBBBBBBBBBB", "context_id_offset": 0,
            "identity_record_index": 103, "identity_record_offset": 0,
            "primary_identity": 18044, "primary_identity_offset": 0,
            "next_record_index": 104, "next_byte_offset": 0
    });
    let mut selection: DesignHoleFaceSelection = json::from_value(selection).unwrap();
    selection.placement_face = placement;
    construction.face_selection = Some(selection);
    Document::new([scope])
}

#[test]
fn a_start_face_that_only_the_placement_selects_is_noted() {
    let note = |placement| {
        let placed = selecting_document(Some(placement)).stated();
        assert_eq!(names(hole(&placed).start.as_ref().unwrap()), [100]);
        let code = F3dLossCode::HoleStartFaceAssumed.kind();
        let mut notes = placed.losses.iter().filter(|loss| loss.code == code);
        let note = notes.next().map(|loss| loss.message.clone());
        assert!(notes.next().is_none());
        note
    };
    assert_eq!(
        note(DesignPlacementFace {
            drilled: true,
            ..PLACED
        }),
        None
    );
    let updated = note(PLACED).unwrap();
    let replaced = note(DesignPlacementFace {
        replaced: true,
        ..PLACED
    })
    .unwrap();
    assert_ne!(updated, replaced);
    let named = note(DesignPlacementFace {
        named: true,
        ..PLACED
    })
    .unwrap();
    assert!(named != updated && named != replaced);
    let unplaced = selecting_document(None).stated();
    assert!(!unplaced.noted(F3dLossCode::HoleStartFaceAssumed));
}

fn sketch_selecting_document(identity: u64) -> Document {
    use cadmpeg_f3d_native::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
    };
    let mut document = selecting_document(Some(PLACED));
    document
        .records
        .design_sketch_placements
        .push(DesignSketchPlacement {
            frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
            id: format!("{STREAM}:placement#42"),
            scope_record_index: None,
            entity_id: format!("0_{identity}").try_into().unwrap(),
            visibility: None,
            class_tag: "256".to_owned().try_into().unwrap(),
            record_index: 42,
            paired_class_tag: "257".to_owned().try_into().unwrap(),
            display_name: None,
        });
    crate::design_v11::extrude::tests::add_sketch(&mut document);
    document
}

#[test]
fn a_face_selection_that_names_a_sketch_starts_the_hole_on_the_plane_of_the_sketch() {
    let placed = sketch_selecting_document(18044).stated();
    let start = hole(&placed).start.as_ref().unwrap();
    let picks = format!("{:?}", start.picks);
    assert!(picks.contains("SketchFrame"), "{picks}");
    assert!(picks.contains("XyPlane"), "{picks}");
    assert_eq!(names(start), [100]);
    assert!(!placed.noted(F3dLossCode::HoleStartFaceAssumed));
    assert!(!placed.lost("the start face"));
}

#[test]
fn an_unproven_direct_face_keeps_the_carriers_sketch_plane() {
    let mut document = sketch_selecting_document(18044);
    document.records.design_face_operands.push(face());
    let stated = document.stated();
    let start = hole(&stated).start.as_ref().unwrap();
    assert!(format!("{:?}", start.picks).contains("SketchFrame"));
    assert_eq!(names(start), [100]);
    assert!(!stated.noted(F3dLossCode::HoleStartFaceAssumed));
    assert!(!stated.lost("the start face"));
}

#[test]
fn a_proven_direct_face_keeps_precedence_over_the_carriers_sketch_plane() {
    let mut document = sketch_selecting_document(18044);
    let mut direct = face();
    direct.resolved_face_slots = vec![3];
    document.records.design_face_operands.push(direct);
    let stated = document.stated();
    let start = hole(&stated).start.as_ref().unwrap();
    assert_eq!(names(start), [70]);
    assert!(!format!("{:?}", start.picks).contains("SketchFrame"));
}

/// The hole of [`document`] whose carrier and point record have the frame
/// `frame`: its position, its direction, and the losses that name a frame.
fn framed(document: &mut Document, frame: &DesignDirectionFrame) -> ([f64; 3], [f64; 3], usize) {
    let DesignScopePayloadMut::Hole(slot) =
        document.records.design_parameter_scopes[0].payload_mut()
    else {
        panic!("hole scope")
    };
    let point = slot.point.as_mut().unwrap();
    point.frame = frame.clone();
    point.locations[0].frame = frame.clone();
    let stated = document.stated();
    let held = hole(&stated);
    let HolePositions::Placed(points) = &held.positions else {
        panic!("expected a placed point")
    };
    let at = points[0].resolved.unwrap().get();
    let along = Vector3::from(held.direction.as_ref().unwrap().resolved.unwrap());
    let charged = stated
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureDirectionFrameAssumed.kind())
        .count();
    ([at.x, at.y, at.z], [along.x, along.y, along.z], charged)
}

#[test]
fn a_hole_at_an_entity_of_another_component_has_the_frame_of_its_own() {
    use crate::test_support::direction_frame::{
        assumed_direction, located_direction, own_direction,
    };
    let unplaced = DesignDirectionFrame::Unplaced {
        owner: 140,
        source: 141,
    };
    let stored = ([10.0, 20.0, 30.0], [0.0, 0.0, -1.0]);
    let turned = ([80.0, -10.0, -20.0], [-1.0, 0.0, 0.0]);
    for (frame, expected, charged) in [
        (DesignDirectionFrame::Owner, stored, 0),
        (located_direction(), turned, 0),
        (assumed_direction(), turned, 2),
        (own_direction(), stored, 0),
        (unplaced, stored, 2),
        (DesignDirectionFrame::Unstated, stored, 2),
        (DesignDirectionFrame::Unread, stored, 2),
    ] {
        let (at, along, losses) = framed(&mut document(extent()), &frame);
        for (value, expected) in at
            .into_iter()
            .chain(along)
            .zip(expected.0.into_iter().chain(expected.1))
        {
            assert!((value - expected).abs() < 1.0e-9, "{frame:?} {at:?}");
        }
        assert_eq!(losses, charged, "{frame:?}");
    }
}

/// The point record names a reconstructed plane, and the carrier has another
/// position, so the plane decides that the point places the hole.
#[test]
fn a_hole_on_a_reconstructed_plane_of_another_component_is_charged() {
    use crate::test_support::direction_frame::{
        assumed_direction, located_direction, own_direction,
    };
    let reals = crate::test_support::reals::<3>;
    for (frame, charged) in [
        (DesignDirectionFrame::Owner, 0),
        (own_direction(), 0),
        (located_direction(), 1),
        // The frames of the direction and of the position are assumed.
        (assumed_direction(), 2),
    ] {
        let mut document = document(extent());
        let DesignScopePayloadMut::Hole(slot) =
            document.records.design_parameter_scopes[0].payload_mut()
        else {
            panic!("hole scope")
        };
        let point = slot.point.as_mut().unwrap();
        point.position = reals([4.0, 5.0, 6.0]);
        point.locations[0].plane = Some(DesignHolePlane {
            selection_record_index: 60,
            record_index: 61,
            origin: reals([0.0, 0.0, 3.0]),
            origin_offset: 62,
            u_axis: reals([1.0, 0.0, 0.0]),
            v_axis: reals([0.0, 1.0, 0.0]),
        });
        let (_, _, losses) = framed(&mut document, &frame);
        assert_eq!(losses, charged, "{frame:?}");
    }
}

#[test]
fn a_hole_without_a_face_operand_starts_on_the_reconstructed_plane_of_its_point() {
    use cadmpeg_ir::geometry::InlineSurface;
    let reals = crate::test_support::reals::<3>;
    let mut document = document(extent());
    let DesignScopePayloadMut::Hole(slot) =
        document.records.design_parameter_scopes[0].payload_mut()
    else {
        panic!("hole scope")
    };
    let point = slot.point.as_mut().unwrap();
    point.position = reals([4.0, 5.0, 6.0]);
    point.locations[0].plane = Some(DesignHolePlane {
        selection_record_index: 60,
        record_index: 61,
        origin: reals([0.0, 0.0, 3.0]),
        origin_offset: 62,
        u_axis: reals([1.0, 0.0, 0.0]),
        v_axis: reals([0.0, 1.0, 0.0]),
    });
    let with_face = document.stated();
    assert_eq!(names(hole(&with_face).start.as_ref().unwrap()), [70]);

    document.records.design_face_operands.clear();
    let stated = document.stated();
    assert!(!stated.lost("the start face"));
    let start = hole(&stated).start.as_ref().unwrap();
    assert_eq!(names(start), [60]);
    let [pick] = picks(start) else {
        panic!("one pick: {start:?}")
    };
    let Some(InlineSurface::Plane(plane)) = pick.witness.as_ref().unwrap().surface.as_ref() else {
        panic!("a plane: {pick:?}")
    };
    assert_eq!(plane.origin().get(), Point3::new(0.0, 0.0, 30.0));
    assert_eq!(*plane.frame().axis().as_raw(), Vector3::new(0.0, 0.0, 1.0));
}

#[test]
fn a_hole_record_without_locators_is_not_charged_in_a_design_with_one_component() {
    use crate::test_support::origin_types::component_row;
    for (components, charged) in [(vec![1], 0), (vec![1, 60], 2)] {
        let mut document = document(extent());
        let row = component_row("f3d:Design/MetaStream.dat", components);
        document.records.design_types.push(row);
        let (_, _, losses) = framed(&mut document, &DesignDirectionFrame::Unstated);
        assert_eq!(losses, charged);
    }
}

#[test]
fn a_standard_without_its_name_is_charged() {
    let blank = |standard: &str| {
        document(DesignHoleExtent {
            leading_word: Some(located(HOLE_TAP_CLEARANCE)),
            standard: Some(DesignHoleStandard {
                offset: 0,
                standard: standard.to_owned(),
                fit: "Normal".to_owned(),
                size: "M4".to_owned(),
                fastener: "Socket Head".to_owned(),
            }),
            ..extent()
        })
        .stated()
    };
    let stated = blank(" ");
    assert_eq!(hole(&stated).standard, None);
    assert!(stated.marked && stated.lost("the standard size"));
    assert!(!blank("ISO").lost("the standard size"));
}

#[test]
fn a_hole_whose_sketch_point_resolves_to_no_entity_keeps_its_position_with_a_loss() {
    let mut scope = hole_scope(extent());
    let DesignScopePayloadMut::Hole(slot) = scope.payload_mut() else {
        panic!("hole scope")
    };
    slot.point = Some(
        json::from_value(cadmpeg_core::json!({
            "point_record_index": 1, "point_record_byte_offset": 2,
            "position": [0.0, 0.0, 0.0], "position_offset": 3,
            "direction": [0.0, 0.0, 1.0], "direction_offset": 4,
            "point_parameters": [0.0, 0.0], "point_parameter_offsets": [5, 6],
            "reference_type": 13, "reference_type_offset": 7,
            "input_record_indices": [8], "input_record_offsets": [9],
            "locations": [{
                "record_index": 5, "position": [1.0, 2.0, 3.0],
                "position_offset": 6, "reference_type": 10
            }]
        }))
        .unwrap(),
    );
    let stated = Document::new([scope]).stated();
    assert!(stated.marked && stated.lost("the sketch point of a position"));
    let HolePositions::Placed(placed) = &hole(&stated).positions else {
        panic!("a stored position: {:?}", hole(&stated).positions)
    };
    assert_eq!(placed.len(), 1);

    let other = Document::new([hole_scope(extent())]).stated();
    assert!(!other.lost("the sketch point of a position"));
}

#[test]
fn a_hole_states_the_sketch_point_whose_record_its_vertex_input_names() {
    use cadmpeg_f3d_native::records::sketch_geometry as geometry;
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchEntity};
    use cadmpeg_ir::math::Point2;
    const POINT: u32 = 640;
    let mut scope = hole_scope(extent());
    let DesignScopePayloadMut::Hole(slot) = scope.payload_mut() else {
        panic!("hole scope")
    };
    slot.point = Some(
        json::from_value(cadmpeg_core::json!({
            "point_record_index": 1, "point_record_byte_offset": 2,
            "position": [0.0, 0.0, 0.0], "position_offset": 3,
            "direction": [0.0, 0.0, 1.0], "direction_offset": 4,
            "point_parameters": [0.0, 0.0], "point_parameter_offsets": [5, 6],
            "reference_type": 13, "reference_type_offset": 7,
            "input_record_indices": [8], "input_record_offsets": [9],
            "locations": [{
                "record_index": 5, "position": [1.0, 2.0, 3.0],
                "position_offset": 6, "reference_type": 10,
                "vertex_input": {"record_index": 11, "reference_offset": 12},
                "vertex_record": POINT
            }]
        }))
        .unwrap(),
    );
    let drawn = SketchEntityId::mint("synthetic:test:sketch-entity#point").unwrap();
    let stated = |record_index: u32| {
        let id = format!("{STREAM}:sketch-point#{record_index}");
        let mut document = Document::new([scope.clone()]);
        document.sketches.entities.push(SketchEntity {
            native_ref: cadmpeg_ir::native::native_record_id(&id),
            ..SketchEntity::new(
                drawn.clone(),
                SketchId::mint("synthetic:test:sketch#one").unwrap(),
                EntityDefinition::Free(PlanarCurve::Point(
                    cadmpeg_ir::scalar::FinitePoint2::new(Point2::new(1.0, 2.0)).unwrap(),
                )),
            )
        });
        let point = geometry::SketchPoint::try_from(geometry::SketchPointDraft {
            id,
            record_index,
            owner_reference: Some(600),
            geometry_group: None,
            class_tag: "256".to_owned().try_into().unwrap(),
            byte_offset: 20,
            coordinate_offset: 141,
            companion: geometry::SketchPointCompanion {
                incident_curves: Vec::new(),
            },
            record_form: geometry::SketchPointRecordForm::version11(
                std::num::NonZeroU64::new(7).unwrap(),
                geometry::SketchPointClosure::Selector0State0,
                Some(2),
                0.0,
            ),
            paired_reference: 0,
            coordinates: Point2::new(0.1, 0.2),
        })
        .unwrap();
        document.records.sketch_points.push(point);
        document.stated()
    };
    let named = stated(POINT);
    assert!(!named.lost("the sketch point of a position"));
    let HolePositions::Points { points, .. } = &hole(&named).positions else {
        panic!("a sketch point: {:?}", hole(&named).positions)
    };
    let [pick] = crate::design_v11::body::tests::picks(points) else {
        panic!("one pick")
    };
    assert_eq!(
        pick.target,
        cadmpeg_ir::design::selection::PickTarget::SketchEntity(drawn.clone())
    );
    assert!(stated(POINT + 1).lost("the sketch point of a position"));
}

#[test]
fn a_start_face_among_operands_without_a_start_face_form_is_charged() {
    use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::{BoundedFace, Face};
    let references = [20, 21, 22, 23, 24, 25, 28, 29, 33];
    let assumed = |references: &[u32], faces: Vec<DesignFaceOperand>| {
        let scope = crate::design_v11::body::tests::referring(hole_scope(extent()), references);
        let mut document =
            Document::new([scope]).groups([group(6, 28, &[29], DesignOperandRole::ROLE_0X5)]);
        document.records.design_face_operands.extend(faces);
        document
            .records
            .design_body_recipe_operands
            .push(body_recipe(29, 7, &[]));
        document.stated().noted(F3dLossCode::HoleStartFaceAssumed)
    };
    let four = || {
        vec![
            face_at(20, 0, Face),
            face_at(21, 1, BoundedFace),
            face_at(22, 2, BoundedFace),
            face_at(23, 3, BoundedFace),
        ]
    };
    let follower = || face_at(33, 8, BoundedFace);
    let pair = |second| vec![face_at(20, 0, BoundedFace), second];

    assert!(!assumed(&references, four()));
    let mut followed = four();
    followed.push(follower());
    assert!(!assumed(&references, followed));
    assert!(!assumed(&references, pair(face_at(21, 1, BoundedFace))));
    assert!(!assumed(&references, pair(follower())));
    assert!(!assumed(&references, vec![face_at(20, 0, Face)]));
    assert!(!assumed(
        &[20, 21, 22, 23, 24, 28, 29, 33, 34],
        vec![face_at(33, 7, BoundedFace), face_at(34, 8, BoundedFace)]
    ));

    let mut gap = four();
    gap[3] = face_at(25, 5, BoundedFace);
    assert!(assumed(&references, gap));
    assert!(assumed(&references, pair(face_at(21, 1, Face))));
    assert!(assumed(&references, pair(face_at(21, 0, BoundedFace))));
    assert!(assumed(&references, pair(face_at(75, 1, BoundedFace))));
    let swapped = [33, 21, 22, 23, 24, 25, 28, 29, 20];
    assert!(assumed(
        &swapped,
        vec![face_at(33, 0, BoundedFace), face_at(20, 8, Face)]
    ));
}
