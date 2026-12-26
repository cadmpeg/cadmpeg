// SPDX-License-Identifier: Apache-2.0
//! The profile plane of an extrusion whose profile group holds curve
//! selections in place of a sketch-profile operand.

use super::*;
use crate::design_v11::body::tests::{scope_at, SCOPE};
use cadmpeg_f3d_native::records::feature::owner::DesignScopeOwner;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection;
use cadmpeg_ir::design::ops::sketch::SpatialSketch;

const TARGET: F3dLossCode = F3dLossCode::FeatureExtrudeTargetOffsetAssumed;
const DIRECTION: F3dLossCode = F3dLossCode::FeatureExtrudeTargetDirectionAssumed;
const SKETCH: u32 = 60;

type Spoil = fn(&mut Document);

fn selection(record_index: u32) -> DesignProfileCurveSelection {
    DesignProfileCurveSelection {
        id: format!("{STREAM}:design-profile-curve-selection#{record_index}"),
        scope_record_index: SCOPE,
        group_record_index: 100,
        group_member_ordinal: 0,
        record_index,
        byte_offset: 300,
        owner_text: "42".to_owned(),
        owner_text_offset: 400,
        sketch_scope_record_index: SKETCH,
        sketch_scope_offset: 500,
        scope_sketch_containers: Vec::new(),
        identity_record_offset: 600,
        identity_end_offset: 700,
        lost_reference_records: Vec::new(),
        groups: Vec::new(),
    }
}

fn past_face(z: f64, form: Form, down: bool) -> Document {
    let document = over_face_at(z, form, UP, down).groups([end(1, 120, 121)]);
    let mut document = length(document, "Side1Offset", 2.0);
    let records = &mut document.records;
    let extrusion = records.design_parameter_scopes[0].extrude_mut().unwrap();
    extrusion.extrude_profile = None;
    records.design_profile_curve_selections = vec![selection(101)];
    records.design_sketch_placements[0].scope_record_index = Some(SKETCH);
    records
        .design_parameter_scopes
        .push(scope_at(DesignFeatureKind::Sketch, SKETCH));
    document
}

fn to_face(reversed: bool) -> Form {
    Form {
        reversed,
        ..to(DesignExtrudeExtent::OneSidedToFace)
    }
}

fn second_member(document: &mut Document) -> &mut DesignProfileCurveSelection {
    let records = &mut document.records;
    records.design_construction_operand_groups[0] =
        group(0, 100, &[101, 102], DesignOperandRole::PROFILE);
    records.design_profile_curve_selections.push(selection(102));
    &mut records.design_profile_curve_selections[1]
}

#[test]
fn a_curve_selection_gives_the_plane_of_its_sketch() {
    for (down, expected) in [(false, parameter(0)), (true, negated(0))] {
        for byte in [false, true] {
            for members in [1, 2] {
                let mut document = past_face(8.0, to_face(byte), down);
                if members == 2 {
                    second_member(&mut document);
                }
                let stated = document.stated();
                let case = format!("{down} {byte} {members}");
                assert_eq!(
                    target(limits(&stated).1).1,
                    Some(&LimitOffset::Distance(expected.clone())),
                    "{case}"
                );
                assert_eq!(reversed(&stated), Some(false), "{case}");
                assert!(!stated.noted(DIRECTION), "{case}");
                assert!(!stated.noted(TARGET), "{case}");
            }
        }
    }
}

#[test]
fn a_target_behind_the_sketch_of_a_curve_selection_turns_the_travel() {
    for byte in [false, true] {
        let stated = past_face(-8.0, to_face(byte), false).stated();
        assert_eq!(reversed(&stated), Some(true), "{byte}");
        assert_eq!(
            target(limits(&stated).1).1,
            Some(&LimitOffset::Distance(negated(0))),
            "{byte}"
        );
        assert!(!stated.noted(DIRECTION), "{byte}");
    }
}

#[test]
fn selections_that_name_no_one_planar_sketch_give_no_plane() {
    let spoil: [(&str, Spoil); 6] = [
        ("another owner", |document| {
            second_member(document).owner_text = "43".to_owned();
        }),
        ("another scope", |document| {
            second_member(document).sketch_scope_record_index = 61;
        }),
        ("a member of another kind", |document| {
            second_member(document).record_index = 103;
        }),
        ("a placement of another scope", |document| {
            document.records.design_sketch_placements[0].scope_record_index = Some(61);
        }),
        ("a chain that names no container", |document| {
            document.records.design_sketch_placements[0].scope_record_index = None;
        }),
        ("a spatial sketch", |document| {
            let placement = &document.records.design_sketch_placements[0];
            document.sketches.spatial = vec![SpatialSketch {
                id: crate::record_ids::neutral_spatial_sketch_id(placement),
                owner: document.id(),
                name: None,
                solve: SketchSolve {
                    state: None,
                    status: EvaluationStatus::Current,
                },
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
                native_ref: None,
            }];
        }),
    ];
    for (case, spoil) in spoil {
        let mut document = past_face(8.0, to_face(true), false);
        spoil(&mut document);
        let stated = document.stated();
        assert_eq!(target(limits(&stated).1).1, None, "{case}");
        assert_eq!(reversed(&stated), Some(true), "{case}");
        assert!(stated.noted(DIRECTION), "{case}");
    }
}

fn past_face_of_a_container() -> Document {
    let mut document = past_face(8.0, to_face(true), false);
    let records = &mut document.records;
    records.design_sketch_placements[0].scope_record_index = None;
    records.design_profile_curve_selections[0].scope_sketch_containers = vec![41, 42];
    document
}

#[test]
fn a_chain_without_a_sketch_scope_names_the_container_of_its_sketch() {
    let document = past_face_of_a_container();
    let stated = document.stated();
    assert!(target(limits(&stated).1).1.is_some());
    assert_eq!(reversed(&stated), Some(false));
    assert!(!stated.noted(DIRECTION));
}

#[test]
fn a_sketch_of_an_unplaced_component_keeps_the_charges() {
    for byte in [false, true] {
        let mut document = past_face(8.0, to_face(byte), false);
        document.records.design_parameter_scopes[1].product_owner =
            Some(DesignScopeOwner::Document);
        let stated = document.stated();
        let expected = if byte { negated(0) } else { parameter(0) };
        assert_eq!(
            target(limits(&stated).1).1,
            Some(&LimitOffset::Distance(expected)),
            "{byte}"
        );
        assert_eq!(reversed(&stated), Some(byte));
        assert!(stated.noted(TARGET) && stated.noted(DIRECTION), "{byte}");
    }
}

fn other_sketch_of_the_scope(document: &mut Document) {
    let placements = &mut document.records.design_sketch_placements;
    let mut other = placements[0].clone();
    other.id = format!("{STREAM}:design-sketch-placement#43");
    other.entity_id = "0_43".to_owned().try_into().unwrap();
    other.scope_record_index = Some(SKETCH);
    placements.push(other);
}

#[test]
fn a_chain_record_that_does_not_name_the_sketch_alone_gives_no_plane() {
    let mut two_chains = past_face_of_a_container();
    let second = second_member(&mut two_chains);
    second.scope_sketch_containers = vec![41, 42];
    second.sketch_scope_record_index = SKETCH + 1;

    let mut other_scope = past_face_of_a_container();
    other_sketch_of_the_scope(&mut other_scope);

    let mut own_scope = past_face_of_a_container();
    own_scope.records.design_sketch_placements[0].scope_record_index = Some(SKETCH + 1);

    let mut shared_scope = past_face(8.0, to_face(true), false);
    other_sketch_of_the_scope(&mut shared_scope);

    for (case, document) in [
        ("two chain records", two_chains),
        ("the scope of another sketch", other_scope),
        ("a sketch with a scope of its own", own_scope),
        ("a scope of two sketches", shared_scope),
    ] {
        let stated = document.stated();
        assert_eq!(target(limits(&stated).1).1, None, "{case}");
        assert_eq!(reversed(&stated), Some(true), "{case}");
        assert!(stated.noted(DIRECTION), "{case}");
    }
}
