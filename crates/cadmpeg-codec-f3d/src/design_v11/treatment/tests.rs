// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::body::tests::{
    edge_at, face_operand, group, names, noted_with, picks, place_last_parameter, referring, scope,
    state, Document, Stated, STREAM,
};
use crate::loss::F3dLossCode;
use crate::records::feature::fixed_parameters::{
    DesignFixedChamferDistance, DesignFixedChamferParameters,
};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::topology::construction::{DesignGroupEntity, DesignGroupSelection};
use crate::records::topology::fillet::DesignFilletRadiusLaw;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::selection::{Members, OrderedSelection, Picks, Propagation};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::FinitePoint3;
use serde_json::Value;

mod chamfer_groups;
mod chamfer_sides;
mod fillet_set_order;

const EDGES: DesignOperandRole = DesignOperandRole::BODIES_B;

fn fillet_scope(stored: Value) -> DesignParameterScope {
    let mut scope = scope(DesignFeatureKind::Fillet);
    let DesignScopePayloadMut::Fillet(slot) = scope.payload_mut() else {
        panic!("fillet scope")
    };
    slot.sets = Some(json::from_value(stored).unwrap());
    scope
}

fn fixed_fillet(groups: Value) -> DesignParameterScope {
    let mut scope = scope(DesignFeatureKind::Fillet);
    let DesignScopePayloadMut::Fillet(slot) = scope.payload_mut() else {
        panic!("fillet scope")
    };
    slot.fixed = Some(json::from_value(groups).unwrap());
    scope
}

fn chamfer_scope(sets: &Value) -> DesignParameterScope {
    let mut scope = scope(DesignFeatureKind::Chamfer);
    let DesignScopePayloadMut::Chamfer(slot) = scope.payload_mut() else {
        panic!("chamfer scope")
    };
    let empty = sets[0]["entry_count"] == 0;
    let entry_keys: &[u64] = if empty { &[] } else { &[1] };
    slot.sets = Some(
        json::from_value(cadmpeg_core::json!({
            "corner_type": "miter", "flag": true, "entry_keys": entry_keys, "sets": sets
        }))
        .unwrap(),
    );
    scope
}

fn fillet(stated: &Stated) -> &Fillet {
    let FeatureOperation::Fillet(fillet) = &stated.operation else {
        panic!("expected a fillet")
    };
    fillet
}

fn chamfer(stated: &Stated) -> &Chamfer {
    let FeatureOperation::Chamfer(chamfer) = &stated.operation else {
        panic!("expected a chamfer")
    };
    chamfer
}

fn section(set: &FilletSet) -> (&OrderedSelection, &FilletSection) {
    let FilletSet::Edges { edges, section, .. } = set else {
        panic!("expected an edge set")
    };
    (edges, section)
}

fn radius(value: f64) -> FilletSize {
    FilletSize::Radius(Dimension::Literal(PositiveLength::new(value).unwrap()))
}

fn seeds<O: MemberOrder>(selection: &Selection<O>) -> Vec<i64> {
    let Picks::Rule { terms, .. } = &selection.picks else {
        panic!("expected a rule")
    };
    let seeds = terms[0].seeds.as_slice().to_vec();
    names(&Selection::<O> {
        at: selection.at.clone(),
        picks: Picks::Named(Members::new(seeds).unwrap()),
        native: None,
    })
}

fn constant_set(record: u32, group: u32, owner: u32) -> Value {
    cadmpeg_core::json!({
        "record_index": record, "byte_offset": 0, "frame_length": 97,
        "group_record_index": group,
        "law": {"kind": "constant", "radius_owner_record_index": owner},
        "tangency_weight_owner_record_index": owner + 10,
        "tangent_chain": true, "curvature_continuity": true
    })
}

#[test]
fn a_fillet_states_its_sets_in_list_order_with_their_own_owners() {
    let mut document = Document::new([fillet_scope(cadmpeg_core::json!({
        "form": "current", "rolling_ball_corner": false,
        "sets": [constant_set(200, 110, 20), constant_set(201, 100, 24)]
    }))])
    .groups([
        group(0, 100, &[101], EDGES),
        group(1, 110, &[111, 112], EDGES),
    ])
    .owners([(20, 0.2), (24, 0.3), (30, 0.9), (34, 1.0)]);
    let stated = document.stated();
    assert!(stated.complete(), "{:?}", stated.losses);
    assert!(stated.noted(F3dLossCode::FilletCachedParameterAssumed));
    let held = fillet(&stated);
    assert_eq!(held.controls.corner_style, Some(CornerStyle::Setback));
    let (first, second) = (section(&held.sets[0]), section(&held.sets[1]));
    assert_eq!(seeds(first.0), [111, 112]);
    assert_eq!(seeds(second.0), [101]);
    assert_eq!(first.1.size, Some(radius(2.0)));
    assert_eq!(second.1.size, Some(radius(3.0)));
    assert_eq!(
        first.1.weight,
        Some(Dimension::Literal(PositiveReal::new(0.9).unwrap()))
    );
    assert_eq!(
        first.1.profile,
        Some(FilletProfile::CurvatureContinuous { shape: None })
    );

    document
        .records
        .design_parameter_owners
        .retain(|owner| owner.record_index() != 20);
    let unread = document.stated();
    assert!(unread.marked);
    assert!(unread.lost("the size of a set"));
    assert_eq!(section(&fillet(&unread).sets[0]).1.size, None);
}

#[test]
fn a_fillet_group_whose_every_member_is_a_lost_edge_reference_reports_it_by_ordinal() {
    let mut document = Document::new([fillet_scope(cadmpeg_core::json!({
        "form": "current", "rolling_ball_corner": false,
        "sets": [constant_set(200, 100, 20), constant_set(201, 110, 24)]
    }))])
    .groups([
        group(0, 100, &[101], EDGES),
        group(1, 110, &[111, 112], EDGES),
    ])
    .owners([(20, 0.2), (24, 0.3)]);
    let note = |stated: &Stated| {
        let code = F3dLossCode::FeatureEdgeGroupMembersLost.kind();
        stated
            .losses
            .iter()
            .find(|loss| loss.code == code)
            .map(|loss| loss.message.clone())
    };
    for (lost, expected) in [(0, None), (1, None), (2, Some(" group 1 "))] {
        document.records.design_construction_operand_groups[1].lost_edge_references = (0..lost)
            .map(|index| format!("f3d:test:lost-edge-reference#{index}"))
            .collect();
        let stated = document.stated();
        let message = note(&stated);
        assert_eq!(
            message.is_some(),
            expected.is_some(),
            "{lost} lost references"
        );
        if let (Some(message), Some(fragment)) = (message, expected) {
            assert!(message.contains(fragment), "{message}");
        }
    }

    document.records.design_construction_operand_groups[1].selected = Some(DesignGroupSelection {
        entity: DesignGroupEntity::Edge,
        state_id: 7,
        member_slots: vec![Some(3), Some(4)],
        slots: vec![3, 4],
        inferred: false,
        member_evidence: Vec::new(),
    });
    assert_eq!(note(&document.stated()), None, "a historical selection");
}

#[test]
fn a_fillet_owner_with_an_untyped_parameter_reports_the_unit_assumption() {
    let mut document = Document::new([fillet_scope(cadmpeg_core::json!({
        "form": "current", "rolling_ball_corner": false,
        "sets": [constant_set(200, 100, 20)]
    }))])
    .groups([group(0, 100, &[101], EDGES)])
    .owners([(20, 0.2)])
    .parameter("Radius", ValueKind::Integer, ParameterValue::Integer(2));
    let native = format!("{STREAM}:design-parameter#19");
    document.parameters[0].native_ref = cadmpeg_ir::native::native_record_id(native.clone());
    document.places.insert(
        native,
        super::super::parameters::OwnerPlace {
            list: (STREAM.to_owned(), crate::design_v11::body::tests::SCOPE),
            ordinal: 0,
            owner_index: 20,
            evaluated: FiniteReal::new(0.2).unwrap(),
        },
    );
    let stated = document.stated();
    assert!(stated.noted(F3dLossCode::FilletParameterUnitAssumed));
    assert!(!stated.noted(F3dLossCode::FilletCachedParameterAssumed));
}

#[test]
fn a_fillet_set_without_a_stored_law_is_marked() {
    let stated = Document::new([scope(DesignFeatureKind::Fillet)])
        .groups([group(0, 100, &[101], EDGES)])
        .stated();
    assert!(stated.marked);
    assert!(stated.lost("the size of a set"));
    let held = fillet(&stated);
    let (edges, section) = section(&held.sets[0]);
    assert_eq!(names(edges), [101]);
    assert_eq!(section.size, None);
    assert_eq!(section.profile, None);
}

#[test]
fn the_roles_of_its_parameters_give_the_law_of_the_one_set() {
    let number = |value| ParameterValue::Number(FiniteReal::new(value).unwrap());
    let stated = Document::new([scope(DesignFeatureKind::Fillet)])
        .groups([group(0, 100, &[101], EDGES)])
        .parameter(
            "StartRadius",
            ValueKind::Quantity(Quantity::LENGTH),
            number(1.0),
        )
        .parameter(
            "EndRadius",
            ValueKind::Quantity(Quantity::LENGTH),
            number(2.0),
        )
        .stated();
    assert!(stated.complete(), "{:?}", stated.losses);
    let Some(FilletSize::Variable(stations)) = &section(&fillet(&stated).sets[0]).1.size else {
        panic!("expected a variable radius")
    };
    let at = stations
        .points
        .iter()
        .map(|point| point.at.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        at,
        [0.0, 1.0].map(|value| StationAt::Parameter {
            along: Along::Chain {},
            fraction: Some(Dimension::Literal(Fraction::new(value).unwrap())),
        })
    );
    assert!(stations
        .points
        .iter()
        .all(|point| matches!(point.value, Some(Dimension::Parameter(_)))));
}

fn offsets_scope(reversed: bool) -> DesignParameterScope {
    fillet_scope(cadmpeg_core::json!({
        "form": "current", "rolling_ball_corner": true,
        "sets": [{
            "record_index": 200, "byte_offset": 0, "frame_length": 107,
            "group_record_index": 100,
            "law": {
                "kind": "asymmetric",
                "offset_one_owner_record_index": 20, "offset_two_owner_record_index": 24,
                "reversed": reversed
            },
            "tangency_weight_owner_record_index": 30,
            "tangent_chain": true, "curvature_continuity": false
        }]
    }))
}

fn offset(value: f64) -> Dimension<PositiveLength> {
    Dimension::Literal(PositiveLength::new(value).unwrap())
}

#[test]
fn a_two_offset_set_states_each_offset_on_its_support_face() {
    for (reversed, first, second) in [(false, 2.0, 3.0), (true, 3.0, 2.0)] {
        let document = Document::new([offsets_scope(reversed)])
            .groups([group(0, 100, &[101], EDGES)])
            .owners([(20, 0.2), (24, 0.3), (30, 1.0)]);
        let stated = document.stated();
        assert!(stated.complete(), "{:?}", stated.losses);
        assert!(!stated.noted(F3dLossCode::FeatureFilletOffsetSideAssumed));
        let held = fillet(&stated);
        assert_eq!(
            section(&held.sets[0]).1.size,
            Some(FilletSize::Offsets {
                first: Some(offset(first)),
                second: Some(offset(second)),
            })
        );
        assert!(held.native_options.is_empty());
    }
}

#[test]
fn a_two_offset_set_without_a_reversal_byte_is_read_as_unreversed() {
    let scope = fillet_scope(cadmpeg_core::json!({
        "form": "current", "rolling_ball_corner": true,
        "sets": [{
            "record_index": 200, "byte_offset": 0, "frame_length": 97,
            "group_record_index": 100,
            "law": {
                "kind": "asymmetric",
                "offset_one_owner_record_index": 20, "offset_two_owner_record_index": 24,
                "reversed": false
            }
        }]
    }));
    let stated = Document::new([scope])
        .groups([group(0, 100, &[101], EDGES)])
        .owners([(20, 0.2), (24, 0.3)])
        .stated();
    assert!(stated.noted(F3dLossCode::FeatureFilletOffsetSideAssumed));
    assert_eq!(
        section(&fillet(&stated).sets[0]).1.size,
        Some(FilletSize::Offsets {
            first: Some(offset(2.0)),
            second: Some(offset(3.0)),
        })
    );
}

#[test]
fn an_offset_that_is_not_positive_stays_an_option_of_its_role() {
    let document = Document::new([offsets_scope(true)])
        .groups([group(0, 100, &[101], EDGES)])
        .owners([(20, -0.2), (24, 0.3), (30, 1.0)]);
    let stated = document.stated();
    let held = fillet(&stated);
    assert_eq!(
        section(&held.sets[0]).1.size,
        Some(FilletSize::Offsets {
            first: Some(offset(3.0)),
            second: None,
        })
    );
    assert_eq!(
        held.native_options
            .get(&cadmpeg_ir::codec_name!("f3d:EdgeOffset1")),
        Some(&NativeOption::Length(Dimension::Literal(
            Length::new(-2.0).unwrap()
        )))
    );
}

#[test]
fn the_owners_of_a_radius_group_give_the_law_of_a_group_that_no_set_names() {
    let mut document = Document::new([referring(scope(DesignFeatureKind::Fillet), &[100, 20, 24])])
        .groups([group(0, 100, &[101], EDGES)])
        .owners([(20, 0.2), (24, 1.5)]);
    document
        .records
        .design_fillet_radius_groups
        .push(DesignFilletRadiusGroup {
            id: format!("{STREAM}:fillet-radius-group#100"),
            scope_record_index: crate::design_v11::body::tests::SCOPE,
            group_ordinal: 0,
            group_record_index: 100,
            edge_operand_record_indices: Vec::new(),
            law: DesignFilletRadiusLaw::Chordal {
                chord_length_parameter_record_index: 19,
            },
            tangency_weight_parameter_record_index: Some(23),
        });
    let stated = document.stated();
    assert!(stated.complete(), "{:?}", stated.losses);
    let (_, section) = section(&fillet(&stated).sets[0]);
    assert_eq!(
        section.size,
        Some(FilletSize::Chord(Dimension::Literal(
            PositiveLength::new(2.0).unwrap()
        )))
    );
    assert_eq!(
        section.weight,
        Some(Dimension::Literal(PositiveReal::new(1.5).unwrap()))
    );
}

#[test]
fn one_fixed_radius_rounds_the_edge_group_and_the_edges_of_its_face_group() {
    let fixed = || {
        fixed_fillet(cadmpeg_core::json!({"groups": [{
            "radii": [0.5], "radius_record_indexes": [10], "radius_offsets": [0]
        }]}))
    };
    let stated = Document::new([fixed()])
        .groups([
            group(0, 100, &[101], EDGES),
            group(1, 110, &[111], DesignOperandRole::ROLE_0X10),
        ])
        .stated();
    assert!(stated.complete(), "{:?}", stated.losses);
    let held = fillet(&stated);
    let (edges, faces) = (section(&held.sets[0]), section(&held.sets[1]));
    assert_eq!(names(edges.0), [101]);
    assert_eq!(seeds(faces.0), [111]);
    let Picks::Rule { terms, .. } = &faces.0.picks else {
        panic!("expected a rule")
    };
    assert_eq!(
        terms[0].rule,
        SelectionRule::Of {
            kind: NameKind::Edge
        }
    );
    assert_eq!(edges.1.size, Some(radius(5.0)));
    assert_eq!(faces.1.size, Some(radius(5.0)));

    let unpaired = Document::new([fixed()])
        .groups([group(0, 100, &[101], EDGES), group(1, 110, &[111], EDGES)])
        .stated();
    assert!(unpaired.marked);
    let sizes = fillet(&unpaired)
        .sets
        .iter()
        .map(|set| section(set).1.size.clone())
        .collect::<Vec<_>>();
    assert_eq!(sizes, [Some(radius(5.0)), None, None]);
}

fn two_lanes() -> DesignParameterScope {
    fixed_fillet(cadmpeg_core::json!({"groups": [
        {"radii": [0.5], "radius_record_indexes": [10], "radius_offsets": [0]},
        {"radii": [0.7], "radius_record_indexes": [20], "radius_offsets": [8]}
    ]}))
}

#[test]
fn fixed_radii_without_a_group_are_sets_of_unread_edges() {
    let stated = Document::new([two_lanes()]).stated();
    assert!(stated.lost("the edges of a set"));
    let held = fillet(&stated);
    let sets = held.sets.iter().map(section).collect::<Vec<_>>();
    assert!(sets
        .iter()
        .all(|(edges, _)| matches!(edges.picks, Picks::Unread)));
    assert_eq!(
        sets.iter()
            .map(|(_, section)| section.size.clone())
            .collect::<Vec<_>>(),
        [Some(radius(5.0)), Some(radius(7.0))]
    );
}

#[test]
fn fixed_radii_are_not_paired_with_groups_by_their_order() {
    let stated = Document::new([two_lanes()])
        .groups([group(0, 100, &[101], EDGES), group(1, 110, &[111], EDGES)])
        .stated();
    assert!(stated.marked && stated.lost("the size of a set"));
    let sizes = fillet(&stated)
        .sets
        .iter()
        .map(|set| {
            let (edges, section) = section(set);
            let edges = match &edges.picks {
                Picks::Unread => Vec::new(),
                _ => names(edges),
            };
            (edges, section.size.clone())
        })
        .collect::<Vec<_>>();
    assert_eq!(
        sizes,
        [
            (vec![], Some(radius(5.0))),
            (vec![], Some(radius(7.0))),
            (vec![101], None),
            (vec![111], None)
        ]
    );
}

#[test]
fn the_picks_of_a_group_carry_their_edges_and_the_edges_that_it_selects_together() {
    let mut scope = scope(DesignFeatureKind::Fillet);
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(4);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let interior = |slot: i64| {
        FinitePoint3::new(Point3::new(if slot == 7 { 7.0 } else { 8.0 }, 0.0, 0.0)).unwrap()
    };
    scope.input_states = vec![state(
        4,
        vec![edge_at(7, interior(7)), edge_at(8, interior(8))],
    )];
    let stated = |slots: Vec<i64>| {
        let mut edges = group(0, 100, &[101], EDGES);
        edges.selected = Some(DesignGroupSelection {
            entity: DesignGroupEntity::Edge,
            state_id: 4,
            member_slots: vec![Some(7)],
            slots,
            inferred: false,
            member_evidence: Vec::new(),
        });
        Document::new([scope.clone()]).groups([edges]).stated()
    };
    let alone = stated(vec![7]);
    let (edges, _) = section(&fillet(&alone).sets[0]);
    assert_eq!(
        picks(edges)[0].witness.as_ref().unwrap().point,
        Some(interior(7))
    );

    let chain = stated(vec![7, 8]);
    let (edges, _) = section(&fillet(&chain).sets[0]);
    assert_eq!(seeds(edges), [101]);
    let Picks::Rule {
        terms,
        resolved: Some(resolved),
        ..
    } = &edges.picks
    else {
        panic!("expected resolved edges")
    };
    assert_eq!(
        terms[0].rule,
        SelectionRule::Native(cadmpeg_ir::codec_name!("f3d:operand_group"))
    );
    assert_eq!(
        resolved
            .as_slice()
            .iter()
            .map(|pick| pick.witness.as_ref().unwrap().point.unwrap())
            .collect::<Vec<_>>(),
        [interior(7), interior(8)]
    );
}

fn bevel(record: u32, group: u32, spec: &Value) -> Value {
    let equal = spec["kind"] == "equal_distance";
    cadmpeg_core::json!({
        "record_index": record, "byte_offset": 0, "frame_length": if equal { 83 } else { 93 },
        "group_record_index": group, "spec": spec,
        "auxiliary_record_index": 1, "entry_count": 1,
        "tangent_chain": true, "distance_reversed": !equal,
        "no_result": false, "rolled_back": false
    })
}

#[test]
fn a_chamfer_states_the_form_the_sizes_and_the_side_of_each_set() {
    let scope = chamfer_scope(&cadmpeg_core::json!([
        bevel(
            200,
            100,
            &cadmpeg_core::json!({
                "kind": "equal_distance", "distance_owner_record_index": 20
            })
        ),
        bevel(
            201,
            110,
            &cadmpeg_core::json!({
                "kind": "two_distances",
                "first_owner_record_index": 24, "second_owner_record_index": 28
            })
        ),
        bevel(
            202,
            120,
            &cadmpeg_core::json!({
                "kind": "distance_angle",
                "distance_owner_record_index": 32, "angle_owner_record_index": 36
            })
        ),
    ]));
    let stated = Document::new([scope])
        .groups([
            group(0, 100, &[101], EDGES),
            group(1, 110, &[111], EDGES),
            group(2, 120, &[121], EDGES),
        ])
        .owners([(20, 0.1), (24, 0.2), (28, 0.3), (32, 0.4), (36, 0.5)])
        .stated();
    assert!(!stated.lost("the tangent-chain flag"));
    assert!(stated.noted(F3dLossCode::ChamferAngleReferenceAssumed));
    assert!(stated.noted(F3dLossCode::ChamferReferenceFaceAssumed));
    assert!(!stated.noted(F3dLossCode::ChamferTangentChainAssumed));
    assert!(stated.noted(F3dLossCode::ChamferParameterValueAssumed));
    let held = chamfer(&stated);
    assert_eq!(
        held.controls.corner_style,
        Some(CornerStyle::Native(cadmpeg_core::nonblank_literal!(
            "f3d:miter"
        )))
    );
    let length = |value| Dimension::Literal(PositiveLength::new(value).unwrap());
    assert_eq!(
        held.sets
            .iter()
            .map(|set| set.size.clone())
            .collect::<Vec<_>>(),
        [
            Some(ChamferSize::Distance(length(1.0))),
            Some(ChamferSize::Distances {
                first: Some(length(2.0)),
                second: Some(length(3.0)),
            }),
            Some(ChamferSize::DistanceAngle {
                distance: Some(length(4.0)),
                angle: Some(Dimension::Literal(InteriorAngle::new(0.5).unwrap())),
            }),
        ]
    );
    assert_eq!(
        held.sets
            .iter()
            .map(|set| set.flip.clone())
            .collect::<Vec<_>>(),
        [
            None,
            Some(Dimension::Literal(true)),
            Some(Dimension::Literal(true))
        ]
    );
    assert_eq!(seeds(&held.sets[0].edges), [101]);
    assert_eq!(seeds(&held.sets[1].edges), [111]);
    assert_eq!(seeds(&held.sets[2].edges), [121]);
}

#[test]
fn a_face_group_takes_the_size_of_the_one_set() {
    let scope = chamfer_scope(&cadmpeg_core::json!([bevel(
        200,
        100,
        &cadmpeg_core::json!({
            "kind": "two_distances",
            "first_owner_record_index": 20, "second_owner_record_index": 24
        })
    )]));
    let stated = Document::new([scope])
        .groups([
            group(0, 100, &[101], EDGES),
            group(1, 110, &[111], DesignOperandRole::ROLE_0X10),
        ])
        .owners([(20, 0.1), (24, 0.2)])
        .stated();
    assert!(!stated.lost("the tangent-chain flag"));
    assert!(stated.noted(F3dLossCode::ChamferReferenceFaceAssumed));
    assert!(!stated.noted(F3dLossCode::FeatureChamferSetLayoutAssumed));
    let held = chamfer(&stated);
    assert_eq!(held.sets.len(), 2);
    assert_eq!(held.sets[0].size, held.sets[1].size);
    assert_eq!(seeds(&held.sets[1].edges), [111]);
}

#[test]
fn each_set_gives_its_size_to_the_face_group_that_it_names() {
    let set = |record: u32, group: u32, face: u32, owner: u32| {
        let mut set = bevel(
            record,
            group,
            &cadmpeg_core::json!({
                "kind": "equal_distance", "distance_owner_record_index": owner
            }),
        );
        set["frame_length"] = 93.into();
        set["face_group_record_index"] = face.into();
        set
    };
    let scope = chamfer_scope(&cadmpeg_core::json!([
        set(200, 100, 110, 20),
        set(201, 120, 130, 24)
    ]));
    let stated = Document::new([scope])
        .groups([
            group(0, 100, &[101], EDGES),
            group(1, 110, &[111], DesignOperandRole::ROLE_0X10),
            group(2, 120, &[121], EDGES),
            group(3, 130, &[131], DesignOperandRole::ROLE_0X10),
        ])
        .owners([(20, 0.1), (24, 0.2)])
        .stated();
    assert!(stated.complete(), "{:?}", stated.losses);
    let held = chamfer(&stated);
    assert_eq!(held.sets.len(), 4);
    assert_eq!(held.sets[0].size, held.sets[1].size);
    assert_eq!(held.sets[2].size, held.sets[3].size);
    assert_ne!(held.sets[0].size, held.sets[2].size);
    assert_eq!(seeds(&held.sets[1].edges), [111]);
    assert_eq!(seeds(&held.sets[3].edges), [131]);
}

/// The one term of `selection`: its rule, and whether it chains its edges.
fn term<O: MemberOrder>(selection: &Selection<O>) -> (&SelectionRule, bool) {
    let Picks::Rule { terms, .. } = &selection.picks else {
        panic!("expected a rule")
    };
    let [term] = terms.as_slice() else {
        panic!("expected one term")
    };
    let chained = matches!(term.propagation, Some(Propagation::Connected { .. }));
    (&term.rule, chained)
}

#[test]
fn a_tangent_chain_keeps_the_rule_of_the_picks_that_it_extends() {
    let set = cadmpeg_core::json!({
        "kind": "equal_distance", "distance_owner_record_index": 20
    });
    let chamfer_of = |group| {
        Document::new([chamfer_scope(&cadmpeg_core::json!([bevel(200, 100, &set)]))])
            .groups([group])
            .owners([(20, 0.1)])
            .stated()
    };
    let faces = chamfer_of(group(0, 100, &[101], DesignOperandRole::ROLE_0X10));
    let of_faces = &chamfer(&faces).sets[0].edges;
    let edges_of = SelectionRule::Of {
        kind: NameKind::Edge,
    };
    assert_eq!(term(of_faces), (&edges_of, true));
    let edges = chamfer_of(group(0, 100, &[101], EDGES));
    let of_edges = &chamfer(&edges).sets[0].edges;
    assert_eq!(term(of_edges), (&SelectionRule::Explicit, true));
}

#[test]
fn the_flag_byte_of_every_set_states_the_tangent_chain() {
    let equal = cadmpeg_core::json!({
        "kind": "equal_distance", "distance_owner_record_index": 20
    });
    let distances = cadmpeg_core::json!({
        "kind": "two_distances",
        "first_owner_record_index": 20, "second_owner_record_index": 24
    });
    let angle = cadmpeg_core::json!({
        "kind": "distance_angle",
        "distance_owner_record_index": 20, "angle_owner_record_index": 24
    });
    for (spec, one_flag) in [
        (&equal, false),
        (&distances, false),
        (&angle, false),
        (&equal, true),
        (&distances, true),
        (&angle, true),
    ] {
        for tangent_chain in [false, true] {
            let mut set = bevel(200, 100, spec);
            if one_flag {
                set.as_object_mut().unwrap().remove("distance_reversed");
            }
            set["tangent_chain"] = tangent_chain.into();
            let stated = Document::new([chamfer_scope(&cadmpeg_core::json!([set]))])
                .groups([group(0, 100, &[101], EDGES)])
                .owners([(20, 0.1), (24, 0.5)])
                .stated();
            let case = format!(
                "{}, one flag {one_flag}, flag {tangent_chain}",
                spec["kind"]
            );
            assert_eq!(
                term(&chamfer(&stated).sets[0].edges),
                (&SelectionRule::Explicit, tangent_chain),
                "{case}"
            );
            assert!(!stated.lost("the tangent-chain flag"), "{case}");
            assert_eq!(
                stated.noted(F3dLossCode::ChamferTangentChainAssumed),
                one_flag,
                "{case}"
            );
        }
    }
}

#[test]
fn the_flag_byte_of_a_face_group_set_states_the_tangent_chain() {
    let mut set = bevel(
        200,
        100,
        &cadmpeg_core::json!({
            "kind": "equal_distance", "distance_owner_record_index": 20
        }),
    );
    set["frame_length"] = 93.into();
    set["face_group_record_index"] = 110.into();
    set["tangent_chain"] = true.into();
    let stated = Document::new([chamfer_scope(&cadmpeg_core::json!([set]))])
        .groups([
            group(0, 100, &[101], EDGES),
            group(1, 110, &[111], DesignOperandRole::ROLE_0X10),
        ])
        .owners([(20, 0.1)])
        .stated();
    assert_eq!(
        term(&chamfer(&stated).sets[0].edges),
        (&SelectionRule::Explicit, true)
    );
    assert!(!stated.noted(F3dLossCode::ChamferTangentChainAssumed));
}

#[test]
fn a_group_with_fewer_members_than_entries_is_an_assumed_tangent_chain() {
    let distances = cadmpeg_core::json!({
        "kind": "two_distances",
        "first_owner_record_index": 20, "second_owner_record_index": 24
    });
    let equal = cadmpeg_core::json!({
        "kind": "equal_distance", "distance_owner_record_index": 20
    });
    for (spec, frame_length) in [(&distances, 93), (&equal, 82)] {
        for (members, assumed) in [
            (&[101][..], true),
            (&[101, 102][..], false),
            (&[101, 102, 103][..], false),
        ] {
            let mut set = bevel(200, 100, spec);
            set["frame_length"] = frame_length.into();
            set["entry_count"] = 2.into();
            let stated = Document::new([chamfer_scope(&cadmpeg_core::json!([set]))])
                .groups([group(0, 100, members, EDGES)])
                .owners([(20, 0.1), (24, 0.2)])
                .stated();
            assert_eq!(
                stated.noted(F3dLossCode::ChamferTangentChainAssumed),
                assumed,
                "frame {frame_length}, {} members",
                members.len()
            );
        }
    }
}

#[test]
fn a_set_with_one_flag_and_without_its_edge_group_charges_the_assumed_tangent_chain() {
    let equal = cadmpeg_core::json!({
        "kind": "equal_distance", "distance_owner_record_index": 20
    });
    for tangent_chain in [false, true] {
        let mut set = bevel(200, 100, &equal);
        set.as_object_mut().unwrap().remove("distance_reversed");
        set["tangent_chain"] = tangent_chain.into();
        let stated = Document::new([chamfer_scope(&cadmpeg_core::json!([set]))])
            .groups([group(0, 110, &[111], DesignOperandRole::ROLE_0X10)])
            .owners([(20, 0.1)])
            .stated();
        assert!(
            stated.noted(F3dLossCode::ChamferTangentChainAssumed),
            "flag {tangent_chain}"
        );
        assert!(
            !stated.lost("the tangent-chain flag"),
            "flag {tangent_chain}"
        );
    }
}

#[test]
fn a_set_with_a_face_group_only_sizes_that_group() {
    let mut set = bevel(
        200,
        100,
        &cadmpeg_core::json!({
            "kind": "equal_distance", "distance_owner_record_index": 20
        }),
    );
    set.as_object_mut().unwrap().remove("group_record_index");
    set["face_group_record_index"] = 100.into();
    let stated = Document::new([chamfer_scope(&cadmpeg_core::json!([set]))])
        .groups([group(0, 100, &[101, 102], DesignOperandRole::ROLE_0X10)])
        .owners([(20, 0.1)])
        .stated();
    let [set] = chamfer(&stated).sets.as_slice() else {
        panic!("one set")
    };
    assert_eq!(
        set.size,
        Some(ChamferSize::Distance(Dimension::Literal(
            PositiveLength::new(1.0).unwrap()
        )))
    );
    let edges_of = SelectionRule::Of {
        kind: NameKind::Edge,
    };
    assert_eq!(term(&set.edges), (&edges_of, true));
    assert!(!stated.noted(F3dLossCode::ChamferTangentChainAssumed));
}

#[test]
fn a_face_group_that_the_only_set_does_not_name_stays() {
    let equal = cadmpeg_core::json!({
        "kind": "equal_distance", "distance_owner_record_index": 20
    });
    let faces = DesignOperandRole::ROLE_0X10;
    for (edge_group, sized) in [(Some(100), 3), (None, 1)] {
        let mut set = bevel(200, 100, &equal);
        if edge_group.is_none() {
            set.as_object_mut().unwrap().remove("group_record_index");
        }
        set["face_group_record_index"] = 110.into();
        let mut groups = vec![group(1, 110, &[111], faces), group(2, 120, &[121], faces)];
        if let Some(edge_group) = edge_group {
            groups.insert(0, group(0, edge_group, &[101], EDGES));
        }
        let count = groups.len();
        let stated = Document::new([chamfer_scope(&cadmpeg_core::json!([set]))])
            .groups(groups)
            .owners([(20, 0.1)])
            .stated();
        let sets = &chamfer(&stated).sets;
        assert_eq!(sets.len(), count, "edge group {edge_group:?}");
        assert_eq!(
            sets.iter().filter(|set| set.size.is_some()).count(),
            sized,
            "edge group {edge_group:?}"
        );
        assert_eq!(
            stated.noted(F3dLossCode::FeatureChamferSetLayoutAssumed),
            edge_group.is_some(),
            "edge group {edge_group:?}"
        );
    }
}

/// The sizes of the groups of a scope with the `Distance` parameters `sizes`,
/// whose list has a set for each of `sets`: its edge group, its face group and
/// its distance owner. The owner records are 20, 30 and so on.
fn listed_sizes(
    sets: &[(Option<u32>, Option<u32>, u32)],
    groups: Vec<DesignConstructionOperandGroup>,
    sizes: &[f64],
) -> (Vec<Option<f64>>, bool) {
    let length = ValueKind::Quantity(Quantity::LENGTH);
    let sets = sets
        .iter()
        .zip(200..)
        .map(|((edges, faces, owner), record)| {
            let mut set = bevel(
                record,
                100,
                &cadmpeg_core::json!({
                    "kind": "equal_distance", "distance_owner_record_index": *owner
                }),
            );
            let fields = set.as_object_mut().unwrap();
            fields.remove("group_record_index");
            if let Some(edges) = edges {
                fields.insert("group_record_index".into(), (*edges).into());
            }
            if let Some(faces) = faces {
                fields.insert("face_group_record_index".into(), (*faces).into());
            }
            set
        })
        .collect::<Vec<_>>();
    let records = || (0_u32..).map(|ordinal| 20 + 10 * ordinal);
    let mut document = Document::new([chamfer_scope(&cadmpeg_core::json!(sets))])
        .groups(groups)
        .owners(records().zip(sizes.iter().map(|size| size / MM_PER_CM)));
    for (size, record) in sizes.iter().zip(records()) {
        let value = ParameterValue::Number(FiniteReal::new(*size).unwrap());
        document = place_last_parameter(
            document.parameter("Distance", length.clone(), value),
            record,
            size / MM_PER_CM,
        );
    }
    let stated = document.stated();
    let sizes = chamfer(&stated)
        .sets
        .iter()
        .map(|set| match &set.size {
            Some(ChamferSize::Distance(Dimension::Literal(size))) => Some(size.get()),
            Some(ChamferSize::Distance(Dimension::Parameter(id))) => {
                let ordinal: usize = id.as_str().rsplit('#').next().unwrap().parse().unwrap();
                Some(sizes[ordinal])
            }
            _ => None,
        })
        .collect();
    (
        sizes,
        stated.noted(F3dLossCode::FeatureChamferSetLayoutAssumed),
    )
}

#[test]
fn a_group_that_the_list_does_not_size_keeps_its_size_without_the_list() {
    let faces = DesignOperandRole::ROLE_0X10;
    let edge = |ordinal, record| group(ordinal, record, &[record + 1], EDGES);
    let face = |ordinal, record| group(ordinal, record, &[record + 1], faces);
    let two = || vec![edge(0, 100), edge(1, 110)];
    // The only set names the face group.
    assert_eq!(
        listed_sizes(
            &[(None, Some(110), 20)],
            vec![edge(0, 100), face(1, 110)],
            &[1.0]
        ),
        (vec![Some(1.0); 2], true)
    );
    // The set names no owner of the scope.
    assert_eq!(
        listed_sizes(&[(Some(100), None, 99)], vec![edge(0, 100)], &[1.0]),
        (vec![Some(1.0)], true)
    );
    // The only set names one of two edge groups and not the face group.
    assert_eq!(
        listed_sizes(
            &[(Some(100), None, 20)],
            vec![edge(0, 100), face(1, 110), edge(2, 120)],
            &[1.0]
        ),
        (vec![Some(1.0), Some(1.0), None], true)
    );
    // The set names its one group as the face group.
    assert_eq!(
        listed_sizes(&[(None, Some(100), 20)], vec![edge(0, 100)], &[1.0]),
        (vec![Some(1.0)], true)
    );
    assert_eq!(
        listed_sizes(&[(None, Some(110), 20)], vec![face(0, 110)], &[1.0]),
        (vec![Some(1.0)], false)
    );
    // One set of two names no owner of the scope.
    assert_eq!(
        listed_sizes(
            &[(Some(100), None, 20), (Some(110), None, 99)],
            two(),
            &[1.0, 2.0]
        ),
        (vec![Some(1.0), Some(2.0)], true)
    );
    // The owner order gives the group the size that the other set names.
    assert_eq!(
        listed_sizes(
            &[(Some(100), None, 30), (Some(110), None, 99)],
            two(),
            &[1.0, 2.0]
        ),
        (vec![Some(2.0), None], false)
    );
    assert_eq!(
        listed_sizes(
            &[(Some(100), None, 30), (Some(110), None, 20)],
            two(),
            &[1.0, 2.0]
        ),
        (vec![Some(2.0), Some(1.0)], false)
    );
}

#[test]
fn a_distance_that_a_set_states_is_not_replaced() {
    let two = |record: u32, group: u32, first: u32, second: u32| {
        bevel(
            record,
            group,
            &cadmpeg_core::json!({
                "kind": "two_distances",
                "first_owner_record_index": first, "second_owner_record_index": second
            }),
        )
    };
    let length = ValueKind::Quantity(Quantity::LENGTH);
    let firsts = |sets: [serde_json::Value; 2]| {
        let owners = [
            (20, "Distance 1"),
            (24, "Distance 2"),
            (30, "Distance 1"),
            (34, "Distance 2"),
        ];
        let mut document = Document::new([chamfer_scope(&cadmpeg_core::json!(sets))])
            .groups([group(0, 100, &[101], EDGES), group(1, 110, &[111], EDGES)])
            .owners(owners.map(|(record, _)| (record, f64::from(record) / MM_PER_CM)));
        for (record, kind) in owners {
            let value = ParameterValue::Number(FiniteReal::new(f64::from(record)).unwrap());
            document = place_last_parameter(
                document.parameter(kind, length.clone(), value),
                record,
                f64::from(record) / MM_PER_CM,
            );
        }
        let stated = document.stated();
        let sizes = chamfer(&stated)
            .sets
            .iter()
            .map(|set| match &set.size {
                Some(ChamferSize::Distances { first, second }) => {
                    [first, second].map(|distance| match distance {
                        Some(Dimension::Parameter(id)) => {
                            let ordinal = id.as_str().rsplit('#').next().unwrap();
                            Some(owners[ordinal.parse::<usize>().unwrap()].0)
                        }
                        _ => None,
                    })
                }
                size => panic!("{size:?}"),
            })
            .collect::<Vec<_>>();
        (
            sizes,
            stated.noted(F3dLossCode::FeatureChamferSetLayoutAssumed),
        )
    };
    // The stated distances contradict the owner order.
    assert_eq!(
        firsts([two(200, 100, 30, 99), two(201, 110, 20, 98)]),
        (vec![[Some(30), None], [Some(20), None]], false)
    );
    // The stated distances agree with the owner order.
    assert_eq!(
        firsts([two(200, 100, 20, 99), two(201, 110, 30, 98)]),
        (vec![[Some(20), Some(24)], [Some(30), Some(34)]], true)
    );
}

#[test]
fn an_edge_group_that_no_set_names_takes_the_fixed_distance() {
    let mut set = bevel(
        200,
        110,
        &cadmpeg_core::json!({
            "kind": "equal_distance", "distance_owner_record_index": 20
        }),
    );
    set.as_object_mut().unwrap().remove("group_record_index");
    set["face_group_record_index"] = 110.into();
    let mut scope = chamfer_scope(&cadmpeg_core::json!([set]));
    let DesignScopePayloadMut::Chamfer(slot) = scope.payload_mut() else {
        panic!("chamfer scope")
    };
    slot.fixed = Some(DesignFixedChamferParameters::EqualDistance {
        distance: DesignFixedChamferDistance {
            value: PositiveReal::new(0.2).unwrap(),
            record_index: 20,
            value_offset: 0,
        },
    });
    let faces = DesignOperandRole::ROLE_0X10;
    let stated = Document::new([scope])
        .groups([group(0, 100, &[101], EDGES), group(1, 110, &[111], faces)])
        .stated();
    let size = Some(ChamferSize::Distance(Dimension::Literal(
        PositiveLength::new(2.0).unwrap(),
    )));
    let sets = &chamfer(&stated).sets;
    assert_eq!(sets.len(), 2);
    assert!(sets.iter().all(|set| set.size == size));
    assert!(stated.noted(F3dLossCode::FeatureChamferSetLayoutAssumed));
}

#[test]
fn a_set_list_does_not_hide_the_fixed_distance_of_its_scope() {
    let fixed = |list: Option<u32>| {
        let mut scope = list.map_or_else(
            || scope(DesignFeatureKind::Chamfer),
            |owner| {
                chamfer_scope(&cadmpeg_core::json!([bevel(
                    200,
                    100,
                    &cadmpeg_core::json!({
                        "kind": "equal_distance", "distance_owner_record_index": owner
                    })
                )]))
            },
        );
        let DesignScopePayloadMut::Chamfer(slot) = scope.payload_mut() else {
            panic!("chamfer scope")
        };
        slot.fixed = Some(DesignFixedChamferParameters::EqualDistance {
            distance: DesignFixedChamferDistance {
                value: PositiveReal::new(0.2).unwrap(),
                record_index: 20,
                value_offset: 0,
            },
        });
        scope
    };
    let faces = DesignOperandRole::ROLE_0X10;
    for (list, assumed) in [(None, false), (Some(20), false), (Some(21), true)] {
        let stated = Document::new([fixed(list)])
            .groups([group(0, 100, &[101], EDGES), group(1, 110, &[111], faces)])
            .stated();
        let sets = &chamfer(&stated).sets;
        assert_eq!(sets.len(), 2, "{list:?}");
        for set in sets {
            assert_eq!(
                set.size,
                Some(ChamferSize::Distance(Dimension::Literal(
                    PositiveLength::new(2.0).unwrap()
                ))),
                "{list:?}"
            );
        }
        assert_eq!(
            stated.noted(F3dLossCode::FeatureChamferSetLayoutAssumed),
            assumed,
            "{list:?}"
        );
        assert!(
            stated.noted(F3dLossCode::ChamferFixedFaceGroupAssumed),
            "{list:?}"
        );
    }
}

#[test]
fn a_set_keeps_the_one_fixed_scalar_that_it_names() {
    let angle = cadmpeg_core::json!({
        "kind": "distance_angle",
        "distance_owner_record_index": 20, "angle_owner_record_index": 24
    });
    let mut scope = chamfer_scope(&cadmpeg_core::json!([bevel(200, 100, &angle)]));
    let DesignScopePayloadMut::Chamfer(slot) = scope.payload_mut() else {
        panic!("chamfer scope")
    };
    slot.fixed = Some(DesignFixedChamferParameters::EqualDistance {
        distance: DesignFixedChamferDistance {
            value: PositiveReal::new(0.2).unwrap(),
            record_index: 20,
            value_offset: 0,
        },
    });
    let stated = Document::new([scope])
        .groups([group(0, 100, &[101], EDGES)])
        .stated();
    assert!(stated.marked);
    assert!(matches!(
        chamfer(&stated).sets[0].size,
        Some(ChamferSize::DistanceAngle {
            distance: Some(Dimension::Literal(_)),
            angle: None
        })
    ));
    assert!(!stated.noted(F3dLossCode::FeatureChamferSetLayoutAssumed));
}

#[test]
fn the_fixed_distance_of_a_scope_does_not_replace_another_stored_form() {
    let equal = cadmpeg_core::json!({
        "kind": "equal_distance", "distance_owner_record_index": 21
    });
    let angle = cadmpeg_core::json!({
        "kind": "distance_angle",
        "distance_owner_record_index": 21, "angle_owner_record_index": 24
    });
    let faces = DesignOperandRole::ROLE_0X10;
    let edges = group(0, 100, &[101], EDGES);
    let several = [
        edges.clone(),
        group(1, 110, &[111], faces),
        group(2, 120, &[121], EDGES),
    ];
    for (spec, groups) in [(&angle, vec![edges]), (&equal, several.to_vec())] {
        let mut scope = chamfer_scope(&cadmpeg_core::json!([bevel(200, 100, spec)]));
        let DesignScopePayloadMut::Chamfer(slot) = scope.payload_mut() else {
            panic!("chamfer scope")
        };
        slot.fixed = Some(DesignFixedChamferParameters::EqualDistance {
            distance: DesignFixedChamferDistance {
                value: PositiveReal::new(0.2).unwrap(),
                record_index: 20,
                value_offset: 0,
            },
        });
        let stated = Document::new([scope]).groups(groups).stated();
        assert!(stated.marked, "{spec:?}");
        assert!(
            chamfer(&stated).sets.iter().all(|set| matches!(
                set.size,
                None | Some(ChamferSize::DistanceAngle {
                    distance: None,
                    angle: None
                })
            )),
            "{spec:?}"
        );
        for code in [
            F3dLossCode::FeatureChamferSetLayoutAssumed,
            F3dLossCode::ChamferFixedFaceGroupAssumed,
        ] {
            assert!(!stated.noted(code), "{spec:?}");
        }
    }
}

#[test]
fn a_chamfer_group_that_no_set_names_is_a_set_of_unread_size() {
    let scope = chamfer_scope(&cadmpeg_core::json!([bevel(
        200,
        100,
        &cadmpeg_core::json!({
            "kind": "equal_distance", "distance_owner_record_index": 20
        })
    )]));
    let stated = Document::new([scope])
        .groups([group(0, 100, &[101], EDGES), group(1, 110, &[111], EDGES)])
        .owners([(20, 0.1)])
        .stated();
    assert!(stated.marked && stated.lost("the size of a set"));
    let [named, other] = chamfer(&stated).sets.as_slice() else {
        panic!("expected two sets")
    };
    assert!(named.size.is_some());
    assert_eq!(names(&other.edges), [111]);
    assert_eq!((&other.size, &other.flip), (&None, &None));
}

#[test]
fn the_side_of_a_chamfer_without_sets_is_unread() {
    let number = |value| ParameterValue::Number(FiniteReal::new(value).unwrap());
    let length = ValueKind::Quantity(Quantity::LENGTH);
    let stated = Document::new([scope(DesignFeatureKind::Chamfer)])
        .groups([group(0, 100, &[101], EDGES)])
        .parameter("Distance 1", length.clone(), number(1.0))
        .parameter("Distance 2", length, number(2.0))
        .stated();
    assert!(stated.marked && stated.lost("the side of a set"));
    let [set] = chamfer(&stated).sets.as_slice() else {
        panic!("expected one set")
    };
    assert!(matches!(set.size, Some(ChamferSize::Distances { .. })));
    assert_eq!(set.flip, None);
}

#[test]
fn a_chamfer_whose_prefix_stores_its_specification_is_not_reversed() {
    let number = |value| ParameterValue::Number(FiniteReal::new(value).unwrap());
    let length = ValueKind::Quantity(Quantity::LENGTH);
    let mut scope = scope(DesignFeatureKind::Chamfer);
    let DesignScopePayloadMut::Chamfer(slot) = scope.payload_mut() else {
        panic!("chamfer scope")
    };
    slot.specification = Some(
        json::from_value(cadmpeg_core::json!({
            "spec": {
                "kind": "two_distances",
                "first_owner_record_index": 20, "second_owner_record_index": 24
            },
            "group_record_index": 100
        }))
        .unwrap(),
    );
    let stated = Document::new([scope])
        .groups([group(0, 100, &[101], EDGES)])
        .parameter("leftDistance", length.clone(), number(1.0))
        .parameter("rightDistance", length, number(2.0))
        .stated();
    assert!(!stated.lost("the side of a set"));
    assert!(noted_with(
        &stated,
        F3dLossCode::ChamferReferenceFaceAssumed,
        "no known field for a reversal"
    ));
    let [set] = chamfer(&stated).sets.as_slice() else {
        panic!("expected one set")
    };
    assert!(matches!(set.size, Some(ChamferSize::Distances { .. })));
    assert_eq!(set.flip, Some(Dimension::Literal(false)));
}

#[test]
fn an_unread_size_or_edge_group_of_a_chamfer_is_marked() {
    let scope = chamfer_scope(&cadmpeg_core::json!([bevel(
        200,
        100,
        &cadmpeg_core::json!({
            "kind": "two_distances",
            "first_owner_record_index": 20, "second_owner_record_index": 24
        })
    )]));
    let stated = Document::new([scope.clone()])
        .groups([group(0, 100, &[101], EDGES)])
        .owners([(20, 0.1)])
        .stated();
    assert!(stated.marked);
    assert!(stated.lost("a distance of a set"));
    assert!(matches!(
        chamfer(&stated).sets[0].size,
        Some(ChamferSize::Distances {
            first: Some(_),
            second: None
        })
    ));

    let stated = Document::new([scope])
        .owners([(20, 0.1), (24, 0.2)])
        .stated();
    assert!(stated.lost("the edges of a set"));
    assert!(matches!(
        chamfer(&stated).sets[0].edges.picks,
        Picks::Unread
    ));
}

#[test]
fn the_fixed_distance_of_a_chamfer_is_its_lane() {
    let mut scope = scope(DesignFeatureKind::Chamfer);
    let DesignScopePayloadMut::Chamfer(slot) = scope.payload_mut() else {
        panic!("chamfer scope")
    };
    slot.fixed = Some(DesignFixedChamferParameters::EqualDistance {
        distance: DesignFixedChamferDistance {
            value: PositiveReal::new(0.2).unwrap(),
            record_index: 20,
            value_offset: 0,
        },
    });
    let stated = Document::new([scope])
        .groups([group(0, 100, &[101], EDGES)])
        .stated();
    assert!(stated.complete(), "{:?}", stated.losses);
    let held = chamfer(&stated);
    assert_eq!(
        held.sets[0].size,
        Some(ChamferSize::Distance(Dimension::Literal(
            PositiveLength::new(2.0).unwrap()
        )))
    );
    assert_eq!(held.sets[0].flip, None);
    assert_eq!(held.controls.corner_style, None);
}

#[test]
fn a_chamfer_without_sets_pairs_its_parameters_with_its_groups_in_owner_order() {
    let number = |value| ParameterValue::Number(FiniteReal::new(value).unwrap());
    let length = ValueKind::Quantity(Quantity::LENGTH);
    let document = || {
        Document::new([scope(DesignFeatureKind::Chamfer)])
            .groups([group(0, 100, &[101], EDGES), group(1, 110, &[111], EDGES)])
    };
    let stated = document()
        .parameter("Distance", length.clone(), number(1.0))
        .parameter("Distance", length.clone(), number(2.0))
        .stated();
    assert!(stated.complete(), "{:?}", stated.losses);
    let sizes = chamfer(&stated)
        .sets
        .iter()
        .map(|set| set.size.clone().unwrap())
        .collect::<Vec<_>>();
    assert!(matches!(
        sizes[0],
        ChamferSize::Distance(Dimension::Parameter(_))
    ));
    assert_ne!(sizes[0], sizes[1]);

    let unpaired = document()
        .parameter("Distance", length, number(1.0))
        .stated();
    assert!(unpaired.marked);
    assert!(chamfer(&unpaired).sets.iter().all(|set| set.size.is_none()));
}

#[test]
fn the_only_lane_of_a_fixed_fillet_belongs_to_its_only_group() {
    let stated = Document::new([fixed_fillet(cadmpeg_core::json!({"groups": [{
        "radii": [0.5], "radius_record_indexes": [10], "radius_offsets": [0]
    }]}))])
    .groups([group(0, 100, &[101], EDGES)])
    .stated();
    assert!(stated.complete(), "{:?}", stated.losses);
    assert!(!stated.noted(F3dLossCode::FilletCachedParameterAssumed));
    assert!(!stated.noted(F3dLossCode::FilletParameterUnitAssumed));
    let [set] = fillet(&stated).sets.as_slice() else {
        panic!("expected one set")
    };
    let (edges, section) = section(set);
    assert_eq!(names(edges), [101]);
    assert_eq!(section.size, Some(radius(5.0)));
}

/// One group of role `BODIES_A` whose one member is `member` and whose trailing
/// run names one set flag.
fn full_round_group(member: u32) -> DesignConstructionOperandGroup {
    let mut wire = json::to_value(group(0, 100, &[member], DesignOperandRole::BODIES_A)).unwrap();
    wire["frame"]["trailing_record_indices"] = cadmpeg_core::json!([225]);
    wire["frame"]["trailing_record_offsets"] = cadmpeg_core::json!([40]);
    wire["frame"]["trailing_flags"] = cadmpeg_core::json!([{
        "record_index": 225, "byte_offset": 40, "class_tag": "321",
        "value": true, "value_offset": 52
    }]);
    json::from_value(wire).unwrap()
}

#[test]
fn a_bounded_center_face_without_a_scalar_owner_is_a_full_round() {
    let document = |owned: bool, face: bool| {
        let fillet = scope(DesignFeatureKind::Fillet);
        let fillet = if owned {
            referring(fillet, &[20])
        } else {
            fillet
        };
        let mut document = Document::new([fillet]).groups([full_round_group(101)]);
        if owned {
            document = document.owners([(20, 0.5)]);
        }
        if face {
            document
                .records
                .design_face_operands
                .push(face_operand(101, 7));
        }
        document
    };
    let round = document(false, true).stated();
    let [FilletSet::FullRound {
        first,
        center,
        second,
    }] = fillet(&round).sets.as_slice()
    else {
        panic!("expected one full round")
    };
    assert!(matches!(first, RoundSide::Automatic {}));
    assert!(matches!(second, RoundSide::Automatic {}));
    assert_eq!(names(center), [101]);

    for (owned, face) in [(false, false), (true, true)] {
        let stated = document(owned, face).stated();
        assert!(
            fillet(&stated)
                .sets
                .iter()
                .all(|set| matches!(set, FilletSet::Edges { .. })),
            "owned {owned}, face {face}"
        );
    }
}

/// A Fillet scope whose prefix lists one full round for each `(group, member)`.
fn full_round_scope(rounds: &[(u32, u32)]) -> DesignParameterScope {
    let face = |record_index: u32| {
        cadmpeg_core::json!({
            "record_index": record_index,
            "byte_offset": 0,
            "recipe_record_index": record_index - 1,
            "parameters": [0.0, 0.0],
            "point": [0.0, 0.0, 0.0]
        })
    };
    let rounds = rounds
        .iter()
        .map(|(group, member)| {
            cadmpeg_core::json!({
                "record_index": group - 1,
                "byte_offset": 0,
                "group_record_index": group,
                "selection": {
                    "record_index": member,
                    "byte_offset": 0,
                    "asset_id": "00000000-0000-0000-0000-00000000000a",
                    "context_id": "00000000-0000-0000-0000-00000000000b",
                    "identity_record_indices": [],
                    "tail_record_index": 1,
                    "tail_word": 0,
                    "tail_scalar": 0.0,
                    "center": face(member + 4),
                    "sides": [face(member + 6), face(member + 8)]
                }
            })
        })
        .collect::<Vec<_>>();
    let mut scope = scope(DesignFeatureKind::Fillet);
    let DesignScopePayloadMut::Fillet(slot) = scope.payload_mut() else {
        panic!("fillet scope")
    };
    slot.full_rounds = Some(json::from_value(cadmpeg_core::json!({ "rounds": rounds })).unwrap());
    scope
}

#[test]
fn each_listed_full_round_is_one_set_in_list_order() {
    let mut document = Document::new([full_round_scope(&[(120, 121), (100, 101)])]).groups([
        group(0, 100, &[101], DesignOperandRole::BODIES_A),
        group(1, 120, &[121], DesignOperandRole::BODIES_A),
    ]);
    document
        .records
        .design_face_operands
        .extend([face_operand(101, 7), face_operand(121, 8)]);
    let stated = document.stated();
    let centers = fillet(&stated)
        .sets
        .iter()
        .map(|set| match set {
            FilletSet::FullRound {
                first: RoundSide::Automatic {},
                center,
                second: RoundSide::Automatic {},
            } => names(center),
            _ => panic!("expected full rounds with automatic sides"),
        })
        .collect::<Vec<_>>();
    assert_eq!(centers, [[121], [101]]);
    assert!(!stated.noted(F3dLossCode::FeatureFilletFullRoundGroupUnlistedAssumed));
}

#[test]
fn a_group_that_no_full_round_names_selects_nothing() {
    let mut document = Document::new([full_round_scope(&[(120, 121)])]).groups([
        group(0, 100, &[101], DesignOperandRole::BODIES_A),
        group(1, 120, &[121], DesignOperandRole::BODIES_A),
    ]);
    document
        .records
        .design_face_operands
        .extend([face_operand(101, 7), face_operand(121, 8)]);
    let stated = document.stated();
    let [FilletSet::FullRound { center, .. }] = fillet(&stated).sets.as_slice() else {
        panic!("expected one full round")
    };
    assert_eq!(names(center), [121]);
    assert!(stated.noted(F3dLossCode::FeatureFilletFullRoundGroupUnlistedAssumed));
}

#[test]
fn a_full_round_reports_a_parameter_that_its_scope_owns() {
    let stated = |owned: bool| {
        let fillet = full_round_scope(&[(100, 101)]);
        let fillet = if owned {
            referring(fillet, &[20])
        } else {
            fillet
        };
        let mut document =
            Document::new([fillet]).groups([group(0, 100, &[101], DesignOperandRole::BODIES_A)]);
        if owned {
            document = document.owners([(20, 0.5)]);
        }
        document
            .records
            .design_face_operands
            .push(face_operand(101, 7));
        document.stated()
    };
    assert!(stated(false).complete());
    let owned = stated(true);
    assert!(owned.lost("a parameter of a full round"));
    let [FilletSet::FullRound { center, .. }] = fillet(&owned).sets.as_slice() else {
        panic!("expected one full round")
    };
    assert_eq!(names(center), [101]);
}

#[test]
fn a_tangent_chained_fillet_distinguishes_explicit_seeds_from_the_evaluated_chain_and_incomplete_members(
) {
    use crate::records::topology::construction::{
        DesignMemberEvidence, DesignUnresolvedMember, DesignUnresolvedMemberReason,
    };
    use cadmpeg_ir::design::selection::{
        Continuity, PickResolution, Propagation, SelectionRule, UnresolvedPick,
        UnresolvedPickReason,
    };

    let mut scope = fillet_scope(cadmpeg_core::json!({
        "form": "current",
        "rolling_ball_corner": false,
        "sets": [constant_set(200, 100, 20)]
    }));
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(4);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let interior = |slot: i64| {
        FinitePoint3::new(Point3::new(if slot == 7 { 7.0 } else { 8.0 }, 0.0, 0.0)).unwrap()
    };
    scope.input_states = vec![state(
        4,
        vec![edge_at(7, interior(7)), edge_at(8, interior(8))],
    )];

    // Complete tangent chain: Explicit rule + G1 Connected propagation + resolved chain [7, 8].
    let mut chained_group = group(0, 100, &[101], EDGES);
    chained_group.selected = Some(DesignGroupSelection {
        entity: DesignGroupEntity::Edge,
        state_id: 4,
        member_slots: vec![Some(7)],
        slots: vec![7, 8],
        inferred: false,
        member_evidence: Vec::new(),
    });
    let complete = Document::new([scope.clone()])
        .groups([chained_group])
        .owners([(20, 0.2), (30, 0.9)])
        .stated();
    let (complete_edges, _) = section(&fillet(&complete).sets[0]);
    let Picks::Rule {
        terms,
        resolved: Some(resolved),
        ..
    } = &complete_edges.picks
    else {
        panic!("expected Rule picks with resolved tangent chain")
    };
    assert_eq!(terms[0].rule, SelectionRule::Explicit);
    assert_eq!(
        terms[0].propagation,
        Some(Propagation::Connected {
            continuity: Some(Continuity::G1),
            angle: None,
            gap: None,
        })
    );
    assert_eq!(terms[0].seeds.as_slice().len(), 1);
    assert_eq!(resolved.as_slice().len(), 2);

    // Incomplete chain: seed 101 resolved to 7, seed 102 is NotFound -> propagation stays G1 on seeds, resolved is None.
    let mut partial_group = group(0, 100, &[101, 102], EDGES);
    partial_group.selected = Some(DesignGroupSelection {
        entity: DesignGroupEntity::Edge,
        state_id: 4,
        member_slots: vec![Some(7), None],
        slots: Vec::new(),
        inferred: false,
        member_evidence: vec![
            None,
            Some(DesignMemberEvidence::Unresolved(DesignUnresolvedMember {
                reason: DesignUnresolvedMemberReason::NotFound,
                candidate_slots: Vec::new(),
            })),
        ],
    });
    let incomplete = Document::new([scope])
        .groups([partial_group])
        .owners([(20, 0.2), (30, 0.9)])
        .stated();
    let (incomplete_edges, _) = section(&fillet(&incomplete).sets[0]);
    let Picks::Rule {
        terms, resolved, ..
    } = &incomplete_edges.picks
    else {
        panic!("expected Rule picks for incomplete chained selection")
    };
    assert_eq!(terms[0].rule, SelectionRule::Explicit);
    assert_eq!(
        terms[0].propagation,
        Some(Propagation::Connected {
            continuity: Some(Continuity::G1),
            angle: None,
            gap: None,
        })
    );
    assert!(resolved.is_none());
    assert_eq!(
        terms[0].seeds.as_slice()[1].resolution,
        Some(PickResolution::Unresolved(UnresolvedPick {
            reason: UnresolvedPickReason::NotFound,
            candidates: None,
        }))
    );
}

#[test]
fn a_fixed_radius_binds_its_parameter_where_both_have_one_value() {
    // The lane stores centimetres, and the parameter states millimetres.
    for (value, bound) in [(5.0, true), (7.0, false)] {
        let document = Document::new([fixed_fillet(cadmpeg_core::json!({"groups": [{
            "radii": [0.5], "radius_record_indexes": [10], "radius_offsets": [0]
        }]}))])
        .groups([group(0, 100, &[101], EDGES)])
        .parameter(
            "Radius",
            ValueKind::Quantity(Quantity::LENGTH),
            ParameterValue::Number(FiniteReal::new(value).unwrap()),
        );
        let stated = place_last_parameter(document, 10, 0.5).stated();
        let [set] = fillet(&stated).sets.as_slice() else {
            panic!("expected one set")
        };
        let size = section(set).1.size.clone();
        assert_eq!(
            matches!(size, Some(FilletSize::Radius(Dimension::Parameter(_)))),
            bound,
            "{size:?}"
        );
        if !bound {
            assert_eq!(size, Some(radius(5.0)));
        }
    }
}
