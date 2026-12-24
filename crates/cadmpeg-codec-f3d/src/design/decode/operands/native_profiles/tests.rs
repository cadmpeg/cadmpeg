// SPDX-License-Identifier: Apache-2.0

use super::{
    charge_native_profiles, charge_unheld_profiles, members, unstated_sweep_profile_losses,
    MemberRecords, Members, SketchOperands,
};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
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
use crate::records::topology::edge_identity::DesignEdgeOperand;
use crate::records::topology::entity_selection::{
    DesignEntitySelectionOperand, DesignEntitySelectionOperandDraft, SelectionSerializationForm,
};
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::extrusion::new_body;
use crate::test_support::history::{
    bounded_face_member, four_face_bounded_operand, operand_group_wire,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::feature::Feature;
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
        edges: &[],
        bodies: &[],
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
            edges: Vec::new(),
            bodies: Vec::new(),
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

fn body(record: u32, face: Option<i64>) -> DesignBodyRecipeOperand {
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
        resolved_face_slot: face,
        resolved_body_state_id: None,
        resolved_body_slot: None,
        resolved_body_face_slots: Vec::new(),
        next_record_index: record + 4,
        next_byte_offset: 300,
    })
    .unwrap()
}

fn edge(record: u32) -> DesignEdgeOperand {
    json::from_value(cadmpeg_core::json!({
        "id": format!("{STREAM}:edge-operand#{record}"),
        "scope_record_index": 42,
        "scope_reference_ordinal": 1,
        "record_index": record,
        "byte_offset": 0,
        "class_tag": "376",
        "paired_byte_offset": 16,
        "paired_class_tag": "260",
        "recipe_record_index": record + 3,
        "recipe_record_byte_offset": 32,
        "recipe_id": format!("{STREAM}:recipe#{record}"),
        "recipe_prefix_offset": 43,
        "recipe_prefix_bytes": "",
        "recipe_references": [],
        "recipe_program_offset": 0,
        "recipe_program": [-1, -1, 2],
        "next_record_index": record + 4,
        "next_byte_offset": 160
    }))
    .unwrap()
}

/// A Sweep scope of `stream`, with a readable construction where `construction`.
fn sweep(stream: &str, construction: bool) -> DesignParameterScope {
    DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#42"),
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
}

/// The profile group of a Sweep of `stream` with one member.
fn section(stream: &str, member: u32) -> DesignConstructionOperandGroup {
    let id = format!("{stream}:design-construction-operand-group#90");
    let mut wire = operand_group_wire(&id, 42, &[member]);
    wire["record_index"] = 90.into();
    wire["role"] = 279_172_874_240_u64.into();
    json::from_value(wire).unwrap()
}

#[test]
fn a_native_sweep_section_names_its_feature_and_a_stated_one_has_no_note() {
    let (archive, ..) = crate::test_support::multiple_profiles::fixture(1);
    let notes = |construction: bool, member: u32| {
        let groups = [section(STREAM, member)];
        let faces = [face(110, 0, &[7], true), face(111, 0, &[], true)];
        let bodies = [body(112, None), body(116, Some(8))];
        let edges = [edge(114)];
        let entities = [entity(115)];
        let records = MemberRecords {
            bodies: &bodies,
            edges: &edges,
            ..records(&groups, &faces, &entities)
        };
        let scope = sweep(STREAM, construction);
        let losses = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let operands = SketchOperands {
                scan,
                headers: &[],
                entities: &[],
            };
            unstated_sweep_profile_losses(std::slice::from_ref(&scope), &records, &operands)
                .unwrap()
        });
        losses
            .into_iter()
            .map(|loss| {
                assert_eq!(loss.code.local_code(), "feature.profile-region-unresolved");
                loss.message
            })
            .collect::<Vec<_>>()
    };
    let feature = crate::record_ids::neutral_feature_id(&sweep(STREAM, true));
    for (member, cause) in [
        (111, "the recipes of its members [111] name preceding faces"),
        (112, "its members [112] select whole bodies"),
        (
            113,
            "no profile is read from the selections of its members [113]",
        ),
        (114, "its members [114] select edges"),
    ] {
        let losses = notes(true, member);
        let [message] = losses.as_slice() else {
            panic!("one note for {member}: {losses:?}")
        };
        let start = format!("Feature {feature} keeps its profile as a native pick: {cause}");
        assert!(message.starts_with(&start), "{message}");
    }
    for member in [110, 115, 116] {
        assert!(notes(true, member).is_empty(), "{member}");
    }
    assert!(notes(false, 111).is_empty(), "a Sweep without construction");
}

#[test]
fn a_sketch_operand_that_a_sweep_does_not_keep_has_its_own_cause() {
    let stream = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";
    let (archive, _, headers, entities) = crate::test_support::multiple_profiles::fixture(2);
    let groups = [section(stream, 100)];
    let scope = sweep(stream, true);
    // The operand 100 names the Sketch of the first entity header.
    for (entities, cause) in [
        (
            &entities[1..],
            "name a Sketch that the Design stream does not register",
        ),
        (
            &entities[..],
            "are Sketch operands of a feature with several",
        ),
    ] {
        let losses = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let operands = SketchOperands {
                scan,
                headers: &headers,
                entities,
            };
            let records = records(&groups, &[], &[]);
            unstated_sweep_profile_losses(std::slice::from_ref(&scope), &records, &operands)
                .unwrap()
        });
        assert_eq!(losses.len(), 1);
        let cause = format!("its members [100] {cause}.");
        assert!(losses[0].message.ends_with(&cause), "{}", losses[0].message);
    }
}

#[test]
fn a_profile_of_faces_of_the_current_model_alone_has_a_reason() {
    let groups = [group(&[110])];
    let scope = scope();
    let face = cadmpeg_ir::ids::FaceId::mint("f3d:brep:entity#7").unwrap();
    let extrusion = new_body(
        &scope,
        ProfileRef::Planar(PlanarProfileRef::Faces(vec![face])),
    );
    let mut losses = Vec::new();
    charge_native_profiles(
        std::slice::from_ref(&extrusion),
        &records(&groups, &[face_without_history()], &[]),
        &mut losses,
    );
    let [loss] = losses.as_slice() else {
        panic!("one note: {losses:?}")
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureProfileRegionUnresolved.kind()
    );
    assert!(loss.message.starts_with(&feature()), "{}", loss.message);
    assert!(
        loss.message.contains("faces of the current model"),
        "{}",
        loss.message
    );
}

fn face_without_history() -> DesignFaceOperand {
    face(110, 0, &[], true)
}

/// The Extrude `number` with the profile picks `picks`.
fn extrude(number: u32, picks: &serde_json::Value) -> Feature {
    json::from_value(cadmpeg_core::json!({
        "id": format!("f3d:model:feature#{number}"),
        "definition": {"operation": {"kind": "extrude", "value": {
            "profile": {"at": {"kind": "input"}, "picks": picks},
            "output": {"body": {"kind": "solid"}},
            "native_options": {},
            "source_settings": {}
        }}}
    }))
    .unwrap()
}

/// The pick of the operand `record`, with the face that it resolves to.
fn pick(record: u32, face: Option<&str>) -> serde_json::Value {
    let mut pick = cadmpeg_core::json!({
        "target": {"kind": "native", "value": {}},
        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [record]}}
    });
    if let Some(face) = face {
        pick["resolved"] = cadmpeg_core::json!([{"kind": "face", "value": face}]);
    }
    pick
}

#[test]
fn a_face_profile_that_no_state_holds_has_one_reason() {
    let named =
        |picks: &[serde_json::Value]| cadmpeg_core::json!({"kind": "named", "value": picks});
    let held = "f3d:brep:entity#7";
    let features = [
        extrude(1, &named(&[pick(110, Some(held)), pick(111, None)])),
        extrude(2, &named(&[pick(110, Some(held))])),
        extrude(3, &named(&[pick(110, None)])),
        extrude(4, &named(&[pick(110, None)])),
        extrude(5, &cadmpeg_core::json!({"kind": "unread"})),
        extrude(33, &named(&[pick(112, None)])),
    ];
    let region = "Feature f3d:model:feature#3 keeps its profile as a native pick: a reason.";
    let unstored = "feature f3d:model:feature#4: 1 picks resolve to entities of a state.";
    let mut losses = vec![
        F3dLossCode::FeatureProfileRegionUnresolved.note(region.to_owned()),
        F3dLossCode::FeaturePickStateUnstored.note(unstored.to_owned()),
        // This loss of the operand names no cause.
        F3dLossCode::FeatureDesignOperandNative
            .note(format!("feature {}: native.", features[0].id)),
    ];
    charge_unheld_profiles(&features, &mut losses);
    let added = losses[3..]
        .iter()
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    let [first, last] = added.as_slice() else {
        panic!("two notes: {added:?}")
    };
    assert!(first.starts_with("Feature f3d:model:feature#1 keeps"));
    assert!(first.contains("[111]"), "{first}");
    assert!(last.starts_with("Feature f3d:model:feature#33 keeps"));

    // A second call adds nothing.
    let count = losses.len();
    charge_unheld_profiles(&features, &mut losses);
    assert_eq!(losses.len(), count);
}
