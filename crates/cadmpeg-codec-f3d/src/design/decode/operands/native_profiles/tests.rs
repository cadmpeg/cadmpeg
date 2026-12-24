// SPDX-License-Identifier: Apache-2.0

use super::{charge_native_profiles, members, MemberRecords, Members};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::entity_selection::{
    DesignEntitySelectionOperand, DesignEntitySelectionOperandDraft, SelectionSerializationForm,
};
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::extrusion::new_body;
use crate::test_support::history::{
    bounded_face_member, four_face_bounded_operand, operand_group_wire,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::report::loss::LossNote;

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

/// The entity selection `record` of the group.
fn entity(record: u32) -> DesignEntitySelectionOperand {
    let guid = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned();
    DesignEntitySelectionOperand::try_new(DesignEntitySelectionOperandDraft {
        id: format!("{STREAM}:entity#{record}"),
        scope_record_index: 42,
        group_record_index: 100,
        group_member_ordinal: 0,
        record_index: record,
        byte_offset: 0,
        class_tag: "267".to_owned().try_into().unwrap(),
        asset_id: guid.clone().try_into().unwrap(),
        asset_id_offset: 32,
        context_id: guid.try_into().unwrap(),
        context_id_offset: 108,
        serialization_form: SelectionSerializationForm::Zero,
        identity_record_index: record + 2,
        identity_record_offset: 200,
        primary_identity: 7,
        primary_identity_offset: 221,
        secondary: None,
        historical_edge_candidates: Vec::new(),
        historical_face_candidates: Vec::new(),
        resolved_edge_slot: None,
        next_record_index: record + 3,
        next_byte_offset: 229,
    })
    .unwrap()
}

fn records<'a>(
    groups: &'a [DesignConstructionOperandGroup],
    faces: &'a [DesignFaceOperand],
    entities: &'a [DesignEntitySelectionOperand],
) -> MemberRecords<'a> {
    MemberRecords {
        groups,
        faces,
        curves: &[],
        entities,
        placements: &[],
    }
}

/// The messages after the native profile `native` of `scope` is charged beside
/// `losses`.
fn charged(native: &str, records: &MemberRecords<'_>, mut losses: Vec<LossNote>) -> Vec<String> {
    let scope = scope();
    let native = ProfileRef::Planar(PlanarProfileRef::Native(native.to_owned()));
    let extrusion = new_body(&scope, native);
    charge_native_profiles(std::slice::from_ref(&extrusion), records, &mut losses);
    losses.into_iter().map(|loss| loss.message).collect()
}

fn feature() -> String {
    format!(
        "Feature {}",
        crate::record_ids::neutral_feature_id(&scope())
    )
}

#[test]
fn each_member_without_a_face_has_a_cause() {
    let group = group(&[110, 111, 112, 113, 114, 115]);
    let mut alternate = face(114, 4, &[], true);
    for reference in &mut alternate.recipe_references {
        reference.alternate_selector_faces = std::mem::take(&mut reference.candidate_faces);
    }
    let faces = [
        face(110, 0, &[7], true),
        face(111, 1, &[], true),
        face(112, 2, &[], false),
        alternate,
    ];
    let entities = [entity(115)];
    let groups = std::slice::from_ref(&group);
    let found = members(
        &scope(),
        STREAM,
        &[&group],
        &records(groups, &faces, &entities),
    );
    assert_eq!(
        found,
        Members {
            faces: vec![110],
            absent: vec![112],
            open: vec![111, 114],
            curves: Vec::new(),
            entities: vec![115],
            unread: vec![113],
        }
    );
    let reason = found.reason();
    for members in ["[111, 114]", "[112]", "[113]", "[115]"] {
        assert!(reason.contains(members), "{reason}");
    }
    assert!(!reason.contains("110"), "{reason}");
}

#[test]
fn a_native_profile_names_its_feature_and_a_resolved_one_has_no_note() {
    let groups = [group(&[110])];
    for slots in [&[][..], &[7]] {
        let faces = [face(110, 0, slots, true)];
        let messages = charged(&groups[0].id, &records(&groups, &faces, &[]), Vec::new());
        let [message] = messages.as_slice() else {
            panic!("one note: {messages:?}")
        };
        let start = format!("{} keeps its profile as a native pick: ", feature());
        assert!(message.starts_with(&start), "{message}");
    }

    let scope = scope();
    let faces = PlanarProfileRef::historical_faces(1, vec![7], vec![groups[0].id.clone()]);
    let extrusion = new_body(&scope, ProfileRef::Planar(faces.unwrap()));
    let mut losses = Vec::new();
    charge_native_profiles(
        std::slice::from_ref(&extrusion),
        &records(&groups, &[], &[]),
        &mut losses,
    );
    assert!(losses.is_empty());
}

#[test]
fn a_surface_extrude_group_of_another_role_has_a_reason() {
    let mut wire = operand_group_wire(&format!("{STREAM}:group#100"), 42, &[115]);
    wire["record_index"] = 100.into();
    wire["role"] = 0x43_0000_0000_u64.into();
    let group: DesignConstructionOperandGroup = json::from_value(wire).unwrap();
    assert_eq!(group.extrude_role(), None);
    let groups = [group];
    let messages = charged(
        &groups[0].id,
        &records(&groups, &[], &[entity(115)]),
        Vec::new(),
    );
    assert_eq!(messages.len(), 1);
    assert!(messages[0].contains("its members [115] select entities"));
}

#[test]
fn a_stated_reason_has_no_second_one() {
    let groups = [group(&[110])];
    let faces = [face(110, 0, &[], true)];
    let records = records(&groups, &faces, &[]);
    let id = &groups[0].id;

    let own = format!("{}: 1 operand names no Sketch.", feature());
    let absent = F3dLossCode::FeatureExtrudeProfileSketchAbsent.note(own.clone());
    assert_eq!(charged(id, &records, vec![absent]), [own]);

    // The loss of the profile group takes the feature.
    let disputed = format!("Extrude profile group {id} stays native: a cap cannot be read.");
    for code in [
        F3dLossCode::FeatureExtrudeProfileFaceSetDisputed,
        F3dLossCode::FeatureExtrudeProfileFaceSearchCapped,
    ] {
        assert_eq!(
            charged(id, &records, vec![code.note(disputed.clone())]),
            [format!("{}: {disputed}", feature())]
        );
    }

    // The losses of another feature and of another group give no reason.
    let other = F3dLossCode::FeatureProfileRegionUnresolved.note(format!(
        "{}1 keeps its profile as a native pick.",
        feature()
    ));
    let longer = F3dLossCode::FeatureExtrudeProfileFaceSetDisputed
        .note(format!("Extrude profile group {id}1 stays native."));
    assert_eq!(charged(id, &records, vec![other, longer]).len(), 3);
}
