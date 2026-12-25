// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::decode::body_reference_tails::TailBodyNodes;
use crate::records::feature::combine::DesignCombineBodyNode;

/// The body-map pair of the target.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetPair {
    /// The pair names a current body.
    Current,
    /// The pair is history-only, and the read history head holds its body.
    Consumed,
    /// The pair is history-only, and no history head is read.
    Unread,
    /// As `Unread`, and the only read history is of another blob.
    OtherBlob,
}

fn fixture(ambiguous: bool, bound: bool, pair: TargetPair) -> (CadIr, Vec<LossNote>, FeatureId) {
    fixture_with_body(ambiguous, bound, pair, 600)
}

/// The creator inserts the body in slot 6 beside the one in slot 9, and the pair
/// names the body `slot`.
fn fixture_with_body(
    ambiguous: bool,
    bound: bool,
    pair: TargetPair,
    slot: u32,
) -> (CadIr, Vec<LossNote>, FeatureId) {
    let (ir, _, losses, creator) = targets_fixture(ambiguous, bound, pair, slot, &[101]);
    (ir, losses, creator)
}

/// As [`fixture_with_body`], where the targets are the operands `targets`. Only
/// operand 101 has a creator.
fn targets_fixture(
    ambiguous: bool,
    bound: bool,
    pair: TargetPair,
    slot: u32,
    targets: &[u32],
) -> (CadIr, Vec<Mark>, Vec<LossNote>, FeatureId) {
    let targets = targets.iter().copied().map(native).collect::<Vec<_>>();
    let creator = tail_bodies::with_states(
        scope_at(DesignFeatureKind::Extrude, tail_bodies::CREATOR),
        1,
        0,
    );
    let consumer = scope_at(DesignFeatureKind::Extrude, SCOPE);
    let creator_id = crate::record_ids::neutral_feature_id(&creator);
    let consumer_id = crate::record_ids::neutral_feature_id(&consumer);
    let operation = json::from_value(cadmpeg_core::json!({
        "kind":"extrude", "value":{
            "profile":{"at":{"kind":"input"},"picks":{"kind":"unread"}},
            "direction":{"kind":"profile_normal"},
            "origin":{"kind":"profile_plane"},
            "span":{"kind":"between","start":{"kind":"at_origin"},
                "end":{"kind":"amount","value":{"kind":"literal","value":1.0}}},
            "output":{"body":{"kind":"solid"},"boolean":{
                "kind":"apply","op":{"kind":"cut"},"targets":{
                    "kind":"selected","at":{"kind":"input"},"picks":{"kind":"named","value":targets}
                }
            }},"native_options":{},"source_settings":{}
        }
    }))
    .unwrap();
    let target = format!("f3d:brep/a.smbh/brep:entity#{slot}");
    let target = target.as_str();
    let mut topology = Topology::default();
    for slot in BTreeSet::from([slot, 9]) {
        let mut body = cadmpeg_ir::examples::unit_cube()
            .unwrap()
            .geometry
            .bodies
            .remove(0);
        body.id = BodyId::mint(format!("f3d:brep/a.smbh/brep:entity#{slot}")).unwrap();
        topology.bodies.push(body);
    }
    let features = vec![
        feature(
            creator_id.as_str(),
            Some(&creator.id),
            FeatureOperation::unresolved(OperationFamily::Extrude),
        ),
        feature(consumer_id.as_str(), Some(&consumer.id), operation),
    ];
    let (mut ir, definition) = base_ir(features, Some((&consumer_id, topology)));
    let mut records = Records {
        design_parameter_scopes: vec![creator, consumer],
        design_body_bindings: vec![tail_bodies::pair(
            0,
            7,
            (pair == TargetPair::Current).then_some(target),
            pair != TargetPair::Current,
        )],
        histories: vec![tail_bodies::history(&[9], &[6, 9])],
        ..Records::default()
    };
    if pair == TargetPair::OtherBlob {
        records.histories[0].id = "f3d:asset/Breps.BlobParts/BREP.b.smbh:asm-history#1".into();
    }
    let tails = [TailBodyNodes {
        tail_id: format!("{STREAM}:design-body-reference-tail#40"),
        tail_record_index: 101,
        nodes: vec![DesignCombineBodyNode {
            record_index: 30,
            body_entity_suffix: 7,
            creating_scope_record_index: tail_bodies::CREATOR,
        }],
    }];
    if ambiguous {
        let mut other = records.histories[0].clone();
        other.id = "f3d:asset/Breps.BlobParts/BREP.b.smbh:asm-history#2".into();
        records.histories.push(other);
    }
    let mut scope_histories = HashMap::new();
    if bound {
        scope_histories.insert(
            records.design_parameter_scopes[0].id.clone(),
            records.histories[0].id.clone(),
        );
    }
    let mut head_consumed = BTreeMap::new();
    if pair == TargetPair::Consumed {
        head_consumed.insert(("BREP.a.smbh".to_owned(), 9), BodyId::mint(target).unwrap());
    }
    let mut marks = Vec::new();
    let mut losses = Vec::new();
    resolve_with_head_consumed(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &scope_histories,
            body_tails: &tails,
            bound_move_faces: &BTreeSet::new(),
        },
        &head_consumed,
        &mut marks,
        &mut losses,
    )
    .unwrap();
    (ir, marks, losses, creator_id)
}

fn target(ir: &CadIr) -> &cadmpeg_ir::design::selection::Picked {
    let FeatureOperation::Extrude(extrude) = &ir.design.features[1].definition.operation else {
        panic!("extrude")
    };
    let Some(cadmpeg_ir::design::options::Boolean::Apply {
        targets: Some(cadmpeg_ir::design::options::Targets::Selected(selection)),
        ..
    }) = &extrude.output.boolean
    else {
        panic!("body targets")
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("named target")
    };
    &picks.as_slice()[0]
}

#[test]
fn an_uncached_body_target_names_its_single_body_creator() {
    for pair in [
        TargetPair::Current,
        TargetPair::Consumed,
        TargetPair::Unread,
    ] {
        let (ir, losses, creator_id) = fixture(false, false, pair);
        let pick = target(&ir);
        assert_eq!(
            pick.target,
            cadmpeg_ir::design::selection::PickTarget::Entity(
                cadmpeg_ir::design::names::TopoName::Generated {
                    kind: cadmpeg_ir::design::names::NameKind::Body,
                    feature: creator_id,
                    role: None,
                    generator: None,
                    index: None,
                }
            )
        );
        assert!(pick.resolved.is_none());
        assert!(pick.native.is_some());
        assert!(losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::FeatureBodyDesignLinkAssumed.kind()));
        assert!(unstored::pick_errors(&ir).is_empty());
    }
}

#[test]
fn a_creator_that_inserts_the_body_of_the_pair_charges_no_assumption() {
    for (slot, pair, assumed) in [
        (6, TargetPair::Current, false),
        // The body that the creator keeps.
        (9, TargetPair::Current, true),
        (600, TargetPair::Current, true),
        (6, TargetPair::Unread, true),
    ] {
        let (ir, losses, creator) = fixture_with_body(false, false, pair, slot);
        assert!(matches!(&target(&ir).target,
            cadmpeg_ir::design::selection::PickTarget::Entity(cadmpeg_ir::design::names::TopoName::Generated { feature, .. }) if *feature == creator));
        assert_eq!(
            losses
                .iter()
                .any(|loss| loss.code == F3dLossCode::FeatureBodyDesignLinkAssumed.kind()),
            assumed,
            "slot {slot}"
        );
        assert!(unstored::pick_errors(&ir).is_empty());
    }
}

#[test]
fn a_mark_follows_the_target_that_its_creator_moves_in_the_selection() {
    let (ir, marks, _, _) = targets_fixture(false, false, TargetPair::Current, 6, &[100, 101]);
    let first = target(&ir);
    assert!(matches!(
        first.target,
        cadmpeg_ir::design::selection::PickTarget::Entity(_)
    ));
    assert_eq!(super::super::integer_native_record(first), Some(101));
    let fields = marks
        .iter()
        .map(|mark| mark.field.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        fields,
        ["value.output.boolean.targets.picks.value.0.target"]
    );
}

#[test]
fn a_history_of_another_blob_names_no_creator_of_an_unread_body() {
    for bound in [false, true] {
        let (ir, losses, _) = fixture(false, bound, TargetPair::OtherBlob);
        let pick = target(&ir);
        assert_eq!(
            pick.target,
            cadmpeg_ir::design::selection::PickTarget::Native { within: None }
        );
        assert!(pick.resolved.is_none());
        assert!(losses
            .iter()
            .all(|loss| loss.code != F3dLossCode::FeatureBodyDesignLinkAssumed.kind()));
    }
}

#[test]
fn shared_numeric_states_without_a_bound_history_keep_the_target_native() {
    let (ir, losses, _) = fixture(true, false, TargetPair::Current);
    let pick = target(&ir);
    assert_eq!(
        pick.target,
        cadmpeg_ir::design::selection::PickTarget::Native { within: None }
    );
    assert!(pick.resolved.is_none());
    assert!(pick.native.is_some());
    assert!(!losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureBodyDesignLinkAssumed.kind()));
    assert!(unstored::pick_errors(&ir).is_empty());
}

#[test]
fn a_bound_creator_history_disambiguates_shared_numeric_states() {
    let (ir, _, creator) = fixture(true, true, TargetPair::Current);
    assert!(matches!(&target(&ir).target,
        cadmpeg_ir::design::selection::PickTarget::Entity(cadmpeg_ir::design::names::TopoName::Generated { feature, .. }) if *feature == creator));
    assert!(target(&ir).resolved.is_none());
    assert!(unstored::pick_errors(&ir).is_empty());
}
