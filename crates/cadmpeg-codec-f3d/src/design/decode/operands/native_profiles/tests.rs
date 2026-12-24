// SPDX-License-Identifier: Apache-2.0

use super::{
    members, unstated_profile_losses, unstated_sweep_profile_losses, MemberRecords, Members,
};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::DesignSweepConstruction;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayload, DesignSweepScope,
};
use crate::records::topology::body_recipe::{
    DesignBodyRecipeOperand, DesignBodyRecipeOperandDraft, DesignBodyRecipeReference,
    DesignOperandOwner,
};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::extrusion::new_body;
use crate::test_support::history::{
    bounded_face_member, four_face_bounded_operand, operand_group_wire,
};
use cadmpeg_core::serde_erase::json;

const STREAM: &str = "f3d:Design/BulkStream.dat";

fn group(members: &[u32]) -> DesignConstructionOperandGroup {
    let id = format!("{STREAM}:design-construction-operand-group#100");
    let mut wire = operand_group_wire(&id, 42, members);
    wire["record_index"] = 100.into();
    wire["scope_reference_ordinal"] = 0.into();
    wire["role"] = 279_172_874_240_u64.into();
    wire["extrude_role"] = "profile".into();
    json::from_value(wire).unwrap()
}

fn scope() -> DesignParameterScope {
    DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#42"),
        DesignFeatureKind::Extrude,
        42,
    )
}

/// The member `record` with the faces `slots` and, where `named`, with names
/// that occur in the preceding state.
fn face(record: u32, ordinal: u32, slots: &[i64], named: bool) -> DesignFaceOperand {
    let mut member = bounded_face_member(100, record, ordinal);
    member.resolved_face_slots = slots.to_vec();
    member.recipe_references = if named {
        four_face_bounded_operand().recipe_references
    } else {
        Vec::new()
    };
    member
}

fn records<'a>(
    groups: &'a [DesignConstructionOperandGroup],
    faces: &'a [DesignFaceOperand],
) -> MemberRecords<'a> {
    MemberRecords {
        groups,
        headers: &[],
        faces,
        bodies: &[],
        curves: &[],
        placements: &[],
    }
}

#[test]
fn each_member_without_a_face_has_a_cause() {
    let scope = scope();
    let groups = [group(&[110, 111, 112, 113])];
    let faces = [
        face(110, 0, &[7], true),
        face(111, 1, &[], true),
        face(112, 2, &[], false),
    ];
    let read = |sketchless: u32| {
        members(
            &scope,
            STREAM,
            &groups.iter().collect::<Vec<_>>(),
            &records(&groups, &faces),
            |record| Ok(record == sketchless),
        )
        .unwrap()
    };
    let found = read(0).unwrap();
    assert_eq!(
        found,
        Members {
            absent: vec![112],
            open: vec![111],
            bodies: Vec::new(),
            unread: vec![113],
        }
    );
    let reason = found.reason().unwrap();
    for member in ["[111]", "[112]", "[113]"] {
        assert!(reason.contains(member), "{reason}");
    }
    assert_eq!(read(113), None, "a selection without a Sketch");
    assert_eq!(Members::default().reason(), None);
}

#[test]
fn a_native_face_profile_names_its_feature_and_a_resolved_one_has_no_note() {
    let scope = scope();
    let groups = [group(&[110])];
    let archive = crate::test_support::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream(
        &[],
        &[],
        &[],
        &[],
    );
    let notes = |profile: PlanarProfileRef, slots: &[i64]| {
        let faces = [face(110, 0, slots, true)];
        let extrusion = new_body(&scope, ProfileRef::Planar(profile));
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            unstated_profile_losses(
                scan,
                std::slice::from_ref(&extrusion),
                &records(&groups, &faces),
            )
            .unwrap()
        })
    };
    let native = || PlanarProfileRef::Native(groups[0].id.clone());
    let losses = notes(native(), &[]);
    let [loss] = losses.as_slice() else {
        panic!("one note: {losses:?}")
    };
    assert_eq!(loss.code.local_code(), "feature.profile-region-unresolved");
    let feature = crate::record_ids::neutral_feature_id(&scope);
    assert!(loss.message.starts_with(&format!(
        "Feature {feature} keeps its profile as a native pick: "
    )));
    assert!(notes(native(), &[7]).is_empty());
    let faces = PlanarProfileRef::historical_faces(1, vec![7], vec![groups[0].id.clone()]);
    assert!(notes(faces.unwrap(), &[7]).is_empty());
}

fn body(record: u32) -> DesignBodyRecipeOperand {
    DesignBodyRecipeOperand::try_new(DesignBodyRecipeOperandDraft {
        id: format!("{STREAM}:design-body-recipe-operand#{record}"),
        scope_record_index: 42,
        owner: DesignOperandOwner::ScopeReference {
            scope_reference_ordinal: 0,
        },
        record_index: record,
        byte_offset: 0,
        class_tag: "312".to_owned().try_into().unwrap(),
        asset_id: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 56,
        context_id: "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e"
            .to_owned()
            .try_into()
            .unwrap(),
        context_id_offset: 132,
        selector_tail: None,
        references: vec![DesignBodyRecipeReference {
            design_reference: 301,
            design_reference_offset: 25,
            form: 33,
            form_offset: 33,
            candidate_faces: Vec::new(),
            preceding_candidate_faces: Vec::new(),
            preceding_body_slots: Vec::new(),
        }],
        nested_record_index: u64::from(record + 3),
        nested_record_index_offset: 38,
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

#[test]
fn a_native_sweep_section_names_its_feature_and_a_resolved_one_has_no_note() {
    let sweep = |construction: bool| {
        DesignParameterScope::empty(
            &format!("{STREAM}:design-parameter-scope#42"),
            DesignScopePayload::Sweep(Some(DesignSweepScope {
                construction: construction.then(|| DesignSweepConstruction {
                    operation: DesignExtrudeOperation::NewBody,
                    operation_offset: 0,
                    values: crate::test_support::reals([1.0, 0.0]).to_vec(),
                    record_indexes: vec![30, 31],
                    value_offsets: Vec::new(),
                    orientation: None,
                    profile_scaling: None,
                    solid_flag: None,
                }),
                sweep_profile: None,
            })),
            42,
        )
    };
    let group = |members: &[u32]| {
        let id = format!("{STREAM}:design-construction-operand-group#100");
        let mut wire = operand_group_wire(&id, 42, members);
        wire["record_index"] = 100.into();
        wire["role"] = 279_172_874_240_u64.into();
        json::from_value::<DesignConstructionOperandGroup>(wire).unwrap()
    };
    let notes = |construction: bool, member: u32| {
        let groups = [group(&[member])];
        let faces = [face(110, 0, &[7], true), face(111, 0, &[], true)];
        let bodies = [body(112)];
        let records = MemberRecords {
            bodies: &bodies,
            ..records(&groups, &faces)
        };
        unstated_sweep_profile_losses(&[sweep(construction)], &records)
            .unwrap()
            .into_iter()
            .map(|loss| {
                assert_eq!(loss.code.local_code(), "feature.profile-region-unresolved");
                loss.message
            })
            .collect::<Vec<_>>()
    };
    let feature = crate::record_ids::neutral_feature_id(&sweep(true));
    for (member, cause) in [
        (111, "the recipes of its members [111] name faces"),
        (112, "its members [112] select whole bodies"),
        (113, "the selections of its members [113] are not read"),
    ] {
        let losses = notes(true, member);
        let [message] = losses.as_slice() else {
            panic!("one note for {member}: {losses:?}")
        };
        assert!(
            message.starts_with(&format!(
                "Feature {feature} keeps its profile as a native pick: {cause}"
            )),
            "{message}"
        );
    }
    assert!(notes(true, 110).is_empty(), "a resolved face");
    assert!(notes(false, 111).is_empty(), "a Sweep without construction");
}
