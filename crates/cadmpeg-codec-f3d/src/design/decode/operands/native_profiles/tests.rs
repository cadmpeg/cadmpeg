// SPDX-License-Identifier: Apache-2.0

use std::sync::LazyLock;

use super::{
    charge_native_profiles, charge_unheld_profiles, unstated_sweep_profile_losses, MemberRecords,
    SketchOperands,
};
use crate::design::decode::operands::lost_references::LostReferences;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::new_body;
use crate::test_support::history::{
    bounded_face_member, four_face_bounded_operand, operand_group_wire,
};
use crate::test_support::lost_reference_records::lost_selection;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::path_features::DesignSweepConstruction;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayload, DesignScopePayloadMut,
    DesignSweepScope,
};
use cadmpeg_f3d_native::records::topology::body_recipe::{
    DesignBodyRecipeOperand, DesignBodyRecipeOperandDraft,
};
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand;
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignEntitySelectionOperand, DesignEntitySelectionOperandDraft,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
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
    DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#42"),
        DesignFeatureKind::Extrude,
        42,
    )
    .unwrap()
}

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

fn entity(record: u32) -> DesignEntitySelectionOperand {
    let guid = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned();
    DesignEntitySelectionOperand::try_new(DesignEntitySelectionOperandDraft {
        context_id: guid.try_into().unwrap(),
        ..crate::design::test_support::entity_selection_draft(
            format!("{STREAM}:entity#{record}"),
            42,
            record,
            7,
        )
    })
    .unwrap()
}

static NONE_LOST: LazyLock<LostReferences> = LazyLock::new(LostReferences::default);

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
        lost: &NONE_LOST,
    }
}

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
fn a_stated_reason_has_no_second_one() {
    let groups = [group(&[110])];
    let faces = [face(110, 0, &[], true)];
    let records = records(&groups, &faces, &[]);
    let id = &groups[0].id;

    let own = format!("{}: 1 operand names no Sketch.", feature());
    let feature_id = crate::record_ids::neutral_feature_id(&scope());
    let absent = F3dLossCode::FeatureExtrudeProfileSketchAbsent
        .note(own.clone())
        .about(&feature_id);
    assert_eq!(charged(id, &records, vec![absent]), [own]);

    let disputed = format!("Extrude profile group {id} stays native: a cap cannot be read.");
    for code in [
        F3dLossCode::FeatureExtrudeProfileFaceSetDisputed,
        F3dLossCode::FeatureExtrudeProfileFaceSearchCapped,
    ] {
        assert_eq!(
            charged(id, &records, vec![code.note(disputed.clone()).about(id)]),
            [format!("{}: {disputed}", feature())]
        );
    }

    let other = F3dLossCode::FeatureProfileRegionUnresolved
        .note(format!("{} is not the subject.", feature()))
        .about(format!("{feature_id}1"));
    let longer = F3dLossCode::FeatureExtrudeProfileFaceSetDisputed
        .note(format!("Extrude profile group {id} is not the subject."))
        .about(format!("{id}1"));
    assert_eq!(charged(id, &records, vec![other, longer]).len(), 3);
}

#[test]
fn a_member_that_uses_cached_geometry_has_its_own_reason() {
    let groups = [group(&[110, 111])];
    let faces = [face(110, 0, &[], true), face(111, 1, &[], false)];
    let lost = lost_selection(STREAM, 110, "ENTITY_REFERENCE_LOST_USE_CACHE");
    let records = MemberRecords {
        lost: &lost,
        ..records(&groups, &faces, &[])
    };
    let [reason] = charged(&groups[0].id, &records, Vec::new())
        .try_into()
        .expect("one reason");
    assert!(reason.contains("cached for its members [110]"), "{reason}");
    assert!(reason.contains("its members [111] store"), "{reason}");
}

fn body(record: u32, face: Option<i64>) -> DesignBodyRecipeOperand {
    DesignBodyRecipeOperand::try_new(DesignBodyRecipeOperandDraft {
        resolved_face_slot: face,
        ..crate::design::test_support::body_recipe_operand_draft(STREAM, 42, record)
    })
    .unwrap()
}

fn edge(record: u32) -> DesignEdgeOperand {
    crate::design::test_support::edge_operand_with(
        &format!("{STREAM}:edge-operand#{record}"),
        42,
        record,
        "376",
        &format!("{STREAM}:recipe#{record}"),
        &[-1, -1, 2],
        &cadmpeg_core::json!({ "scope_reference_ordinal": 1 }),
    )
}

fn sweep(stream: &str, construction: bool) -> DesignParameterScope {
    DesignParameterScope::try_empty(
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
                guide_faces: None,
                chain_selection: None,
                solid_flag: None,
            }),
            sweep_profile: None,
        })),
        42,
    )
    .unwrap()
}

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
            let header_index =
                crate::design::decode::operands::face_sources::indexed_operand_headers(&[]);
            let operands = SketchOperands {
                scan,
                headers: &header_index,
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
            let header_index =
                crate::design::decode::operands::face_sources::indexed_operand_headers(&headers);
            let operands = SketchOperands {
                scan,
                headers: &header_index,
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
fn a_guide_surface_sweep_names_the_section_beside_its_carrier_group() {
    let (archive, ..) = crate::test_support::multiple_profiles::fixture(1);
    let mut carrier = section(STREAM, 20);
    carrier.record_index = 91;
    let mut guide = section(STREAM, 21);
    guide.record_index = 92;
    guide.operand_role = DesignConstructionOperandRole::Other(DesignOperandRole::FACES);
    let groups = [carrier, section(STREAM, 111), guide];
    let faces = [face(111, 0, &[], true)];
    let mut scope = sweep(STREAM, true);
    let DesignScopePayloadMut::Sweep(Some(payload)) = scope.payload_mut() else {
        panic!("Sweep scope");
    };
    payload.sweep_profile = Some(crate::test_support::history::sketch_profile_operand(20));
    let losses = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let header_index =
            crate::design::decode::operands::face_sources::indexed_operand_headers(&[]);
        let operands = SketchOperands {
            scan,
            headers: &header_index,
            entities: &[],
        };
        unstated_sweep_profile_losses(
            std::slice::from_ref(&scope),
            &records(&groups, &faces, &[]),
            &operands,
        )
        .unwrap()
    });
    let [loss] = losses.as_slice() else {
        panic!("one note: {losses:?}")
    };
    assert_eq!(loss.code.local_code(), "feature.profile-region-unresolved");
}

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
        F3dLossCode::FeatureProfileRegionUnresolved
            .note(region.to_owned())
            .about(&features[2].id),
        F3dLossCode::FeaturePickStateUnstored
            .note(unstored.to_owned())
            .about(&features[3].id),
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

    let count = losses.len();
    charge_unheld_profiles(&features, &mut losses);
    assert_eq!(losses.len(), count);
}

#[test]
fn a_surface_along_its_sketch_curves_has_no_unresolved_region() {
    let picks = |targets: &[&str]| {
        let picks = targets
            .iter()
            .enumerate()
            .map(|(index, target)| match *target {
                "curve" => cadmpeg_core::json!({
                    "target": {
                        "kind": "sketch_entity",
                        "value": format!("f3d:model:sketch-entity#{index}")
                    }
                }),
                _ => pick(110, None),
            })
            .collect::<Vec<_>>();
        cadmpeg_core::json!({"kind": "named", "value": picks})
    };
    let shaped = |number: u32, body: &str, targets: &[&str]| {
        let mut feature = json::to_value(extrude(number, &picks(targets))).unwrap();
        feature["definition"]["operation"]["value"]["output"]["body"]["kind"] = body.into();
        json::from_value::<Feature>(feature).unwrap()
    };
    let features = [
        shaped(1, "sheet", &["curve", "curve"]),
        shaped(2, "sheet", &["curve", "record"]),
        shaped(3, "solid", &["curve"]),
    ];
    let mut losses = features
        .iter()
        .map(|feature| {
            F3dLossCode::FeatureProfileRegionUnresolved
                .note(format!("Feature {}: a reason.", feature.id))
                .with_entity(feature.id.as_str())
        })
        .collect::<Vec<_>>();
    charge_unheld_profiles(&features, &mut losses);
    let charged = losses.iter().map(|loss| loss.entity.as_deref().unwrap());
    assert_eq!(
        charged.collect::<Vec<_>>(),
        [features[1].id.as_str(), features[2].id.as_str()]
    );
}
