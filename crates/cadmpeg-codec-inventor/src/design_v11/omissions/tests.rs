// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design_v11::project_history;
use crate::feature::history_states::{Binding, FeatureHistoryState, StateRef};
use crate::feature::node::{Node, NodeKind, Nodes};
use crate::test_support::root_part_ir;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::ids::{EvaluationId, FeatureId};
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::topology::Body;

fn output_losses(kind: &str, role: Option<Role>, delta_body: bool) -> Vec<LossNote> {
    output_losses_keyed(kind, role, delta_body, None, &[], true, None)
}

fn output_losses_keyed(
    kind: &str,
    role: Option<Role>,
    delta_body: bool,
    result_key: Option<i64>,
    asm_keys: &[u64],
    bound: bool,
    sole_part_key: Option<u64>,
) -> Vec<LossNote> {
    let mut ir = root_part_ir();
    let nodes = ["earlier", kind, "later"].map(|key| Node {
        id: FeatureId::mint(format!("inventor:design:feature#{key}")).expect("feature"),
        record: format!("inventor:pmdc:feature#{key}"),
        ordinal: if key == "earlier" {
            0
        } else if key == "later" {
            2
        } else {
            1
        },
        name: None,
        suppressed: Some(false),
        placed: true,
        below_end: false,
        flat_pattern: false,
        holder: crate::feature::history::WorkGeometryHolder::User,
        inputs: Vec::new(),
        shown: None,
        kind: NodeKind::Feature(kind.to_owned()),
    });
    let reads = Reads {
        nodes: Nodes {
            nodes: &nodes,
            operations: &crate::feature::operation::NO_OPERATIONS,
        },
        ..Reads::EMPTY
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    project_history(&ctx, &mut ir, reads, false, &mut Vec::new()).expect("history");
    let body: Body = json::from_value(cadmpeg_core::json!({
        "id": "inventor:brep:entity#7", "kind": "solid"
    }))
    .expect("body");
    let base = EvaluationId::mint("inventor:test:evaluation#later").expect("evaluation");
    for (feature, id, state_base, holds_body) in [
        (&nodes[2].id, base.clone(), StateBase::Empty, true),
        (
            &nodes[1].id,
            EvaluationId::mint("inventor:test:evaluation#tested").expect("evaluation"),
            StateBase::Evaluation(base),
            delta_body,
        ),
    ] {
        let mut delta = StateDelta::default();
        if holds_body {
            delta.records.bodies.push(body.clone());
        }
        ir.design.evaluations.push(Evaluation {
            id,
            scope: ir.model.product_definitions[0].id.clone(),
            configuration: None,
            of: Evaluated::State(Position::After(Member::Feature(feature.clone()))),
            status: EvaluationStatus::Current,
            content: Some(StateContent {
                base: state_base,
                delta,
            }),
            native_ref: None,
        });
    }
    let mut held = role
        .map(|role| HeldBody {
            id: Identity::new("inventor:history-body:nest#test").expect("identity"),
            feature: nodes[1].id.clone(),
            role,
            result_key_absent: false,
            slot: body.id.clone(),
            ordinal: 1,
            identifier: 1,
            stated: false,
        })
        .into_iter()
        .collect::<Vec<_>>();
    held.push(HeldBody {
        id: Identity::new("inventor:history-body:nest#earlier").expect("identity"),
        feature: nodes[0].id.clone(),
        role: Role::Result,
        result_key_absent: false,
        slot: body.id.clone(),
        ordinal: 0,
        identifier: 0,
        stated: false,
    });
    let wrapper = "inventor:native:body#result";
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("inventor"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("pm_dc_feature_properties"),
            vec![cadmpeg_ir::native::NativeRecord::new(
                Identity::new(wrapper).expect("identity"),
                serde_json::Map::new(),
            )
            .expect("record")],
        );
    let result = FeatureResult {
        output_of: nodes[1].id.clone(),
        bodies: vec![cadmpeg_core::text::NonBlankString::new(wrapper.to_owned()).expect("wrapper")],
        edges: Vec::new(),
        native_ref: wrapper.to_owned(),
    };
    let history = result_key
        .map(|key| FeatureHistoryState {
            id: format!("inventor:pmdc:feature-history-state#{}", nodes[1].record),
            feature: nodes[1].record.clone(),
            source_index: 1,
            kind: kind.to_owned(),
            state_after: Some(StateRef {
                ordinal: 1,
                state_id: 1,
            }),
            state_before: Some(0),
            body_key: None,
            result_key: Some(key),
            binding: if bound {
                Binding::Bound
            } else {
                Binding::Unbound {
                    reason: crate::feature::history_states::UnboundReason::NoTag,
                }
            },
        })
        .into_iter()
        .collect::<Vec<_>>();
    let keys = asm_keys
        .iter()
        .enumerate()
        .map(|(index, key)| cadmpeg_asm::brep::records::BodyNativeKey {
            source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                cadmpeg_asm::asm_format!("inventor"),
            ),
            record_index: u32::try_from(index).expect("key index"),
            body: body.id.clone(),
            body_ordinal: 0,
            source_brep: Some("Bseg:record:0".into()),
            asm_body_key: Some(*key),
        })
        .collect::<Vec<_>>();
    let mut losses = Vec::new();
    charge(
        cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
        &ir,
        reads,
        (&[result], &HashMap::from([(wrapper.to_owned(), body.id)])),
        &held,
        ResultKeys {
            history: &history,
            body_keys: &keys,
            sole_part_key,
        },
        &mut losses,
    );
    losses
}

#[test]
fn inherited_body_does_not_credit_later_dressup_features() {
    for kind in ["Fillet", "Chamfer", "Hole"] {
        let losses = output_losses(kind, None, false);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            InventorLossCode::FeatureOutputNotStated.note("").code
        );
        assert_eq!(losses[0].message, format!(
            "Feature inventor:design:feature#{kind} names output bodies inventor:brep:entity#7 that no design state identifies as its results."
        ));
    }
}

#[test]
fn sole_body_result_keeps_resolved_state_credit() {
    assert!(output_losses("Fillet", Some(Role::Result), false).is_empty());
}

#[test]
fn delta_body_keeps_feature_credit() {
    assert!(output_losses("Fillet", None, true).is_empty());
}

#[test]
fn stated_result_key_identifies_the_current_body() {
    assert!(output_losses_keyed("Fillet", None, false, Some(7), &[7], true, None).is_empty());
}

#[test]
fn a_different_body_key_stays_unstated() {
    let losses = output_losses_keyed("Fillet", None, false, Some(9), &[7], true, None);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        InventorLossCode::FeatureOutputNotStated.note("").code
    );
}

#[test]
fn several_body_keys_stay_unstated() {
    let losses = output_losses_keyed("Fillet", None, false, Some(7), &[7, 8], true, None);
    assert_eq!(losses.len(), 1);
}

#[test]
fn an_unbound_result_key_stays_unstated() {
    let losses = output_losses_keyed("Fillet", None, false, Some(7), &[7], false, None);
    assert_eq!(losses.len(), 1);
}

#[test]
fn the_sole_part_solid_identifies_a_body_with_no_result_key() {
    assert!(output_losses_keyed("Extrude", None, false, None, &[7], true, Some(7)).is_empty());
}

#[test]
fn a_different_part_solid_stays_unstated() {
    let losses = output_losses_keyed("Extrude", None, false, None, &[7], true, Some(9));
    assert_eq!(losses.len(), 1);
}

#[test]
fn a_result_key_disagreement_is_not_overridden_by_the_part_solid() {
    let losses = output_losses_keyed("Extrude", None, false, Some(9), &[7], true, Some(7));
    assert_eq!(losses.len(), 1);
}
