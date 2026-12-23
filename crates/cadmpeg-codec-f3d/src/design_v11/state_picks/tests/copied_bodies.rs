// SPDX-License-Identifier: Apache-2.0
//! The source bodies of a body paste.

use cadmpeg_ir::design::selection::Picked;

use super::*;
use crate::design_v11::body::tests::Document;
use crate::records::feature::scope::DesignScopePayload;

const CREATOR: u32 = 5;

fn body(slot: i64) -> BodyId {
    BodyId::mint(format!("f3d:brep/a.smbh/brep:entity#{slot}")).unwrap()
}

fn held(slots: &[i64]) -> Topology {
    let mut topology = Topology::default();
    for slot in slots {
        let mut held = cadmpeg_ir::examples::unit_cube()
            .unwrap()
            .geometry
            .bodies
            .remove(0);
        held.id = body(*slot);
        topology.bodies.push(held);
    }
    topology
}

struct Resolved {
    picks: Vec<Picked>,
    marks: Vec<Mark>,
    losses: Vec<LossNote>,
}

impl Resolved {
    fn bodies(&self) -> Vec<Option<Vec<EntityRef>>> {
        self.picks
            .iter()
            .map(|pick| pick.resolved.clone())
            .collect()
    }

    fn charges(&self, code: F3dLossCode) -> bool {
        self.losses.iter().any(|loss| loss.code == code.kind())
    }
}

/// Resolves the paste of the bodies with the suffixes 41 and 42, which the
/// body map binds to the slots 600 and 601, in a scope whose operand record 41
/// selects slot 9. `input` is the stored state before the paste.
fn paste(input: Option<Topology>) -> Resolved {
    let creator = scope_at(DesignFeatureKind::Extrude, CREATOR);
    let copies = serde_json::from_str(
        r#"{"body_group_record_index":100,"body_group_class_tag":"264","body_group_byte_offset":100,"body_operand_record_indices":[101,102],"body_operand_record_offsets":[126,137],"relation_record_index":103,"relation_class_tag":"264","relation_byte_offset":200,"source_body_entity_suffixes":[41,42],"source_body_entity_suffix_offsets":[225,255],"copied_body_entity_suffixes":[51,52],"copied_body_entity_suffix_offsets":[240,270]}"#,
    )
    .unwrap();
    let scope = scope_at(DesignScopePayload::CopyPasteBodies(Some(copies)), SCOPE);
    let operation = Document::new([scope.clone()]).stated().operation;
    let creator_id = crate::record_ids::neutral_feature_id(&creator);
    let paste_id = crate::record_ids::neutral_feature_id(&scope);
    let features = vec![
        feature(
            creator_id.as_str(),
            Some(&creator.id),
            FeatureOperation::unresolved(OperationFamily::Extrude),
        ),
        feature(paste_id.as_str(), Some(&scope.id), operation),
    ];
    let (mut ir, definition) = base_ir(features, input.map(|input| (&creator_id, input)));
    let mut records = Records {
        design_parameter_scopes: vec![creator, scope],
        design_body_recipe_operands: vec![body_recipe(41, 0, Some(9))],
        design_body_bindings: vec![
            tail_bodies::pair(0, 41, Some(body(600).as_str()), false),
            tail_bodies::pair(1, 42, Some(body(601).as_str()), false),
        ],
        ..Records::default()
    };
    records.design_body_bindings[1].asm_body_key = 10;
    let mut marks = Vec::new();
    let mut losses = vec![F3dLossCode::FeatureDesignOperandNative.note(format!(
        "feature {paste_id}: the design operation states all or part of source in the terms of the source alone."
    ))];
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &HashMap::new(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut marks,
        &mut losses,
    )
    .unwrap();
    assert!(unstored::pick_errors(&ir).is_empty());
    let FeatureOperation::Extract(extract) = &ir.design.features[1].definition.operation else {
        panic!("extract")
    };
    let Picks::Named(picks) = &extract.source.picks else {
        panic!("named sources")
    };
    Resolved {
        picks: picks.as_slice().to_vec(),
        marks,
        losses,
    }
}

#[test]
fn a_paste_source_resolves_to_the_body_of_its_suffix_in_the_input_state() {
    let resolved = paste(Some(held(&[9, 600, 601])));
    assert_eq!(
        resolved.bodies(),
        [600, 601].map(|slot| Some(vec![EntityRef::Body(body(slot))]))
    );
    assert!(resolved.picks.iter().all(|pick| pick.native.is_some()));
    assert_eq!(
        resolved
            .marks
            .iter()
            .map(|mark| (mark.field.as_str(), mark.exactness))
            .collect::<Vec<_>>(),
        [
            ("value.source.picks.value.0.resolved", Exactness::Inferred),
            ("value.source.picks.value.1.resolved", Exactness::Inferred),
        ]
    );
    assert!(resolved.charges(F3dLossCode::FeatureBodyDesignLinkAssumed));
    assert!(!resolved.charges(F3dLossCode::FeatureDesignOperandNative));
}

#[test]
fn a_paste_source_outside_the_input_state_keeps_its_native_operand() {
    let resolved = paste(Some(held(&[9, 600])));
    assert_eq!(
        resolved.bodies(),
        [Some(vec![EntityRef::Body(body(600))]), None]
    );
    assert!(resolved.charges(F3dLossCode::FeatureBodyDesignLinkAssumed));
    assert!(resolved.charges(F3dLossCode::FeatureDesignOperandNative));

    for input in [Some(held(&[9])), None] {
        let resolved = paste(input);
        assert_eq!(resolved.bodies(), [None, None]);
        assert!(resolved.marks.is_empty());
        assert!(!resolved.charges(F3dLossCode::FeatureBodyDesignLinkAssumed));
        assert!(resolved.charges(F3dLossCode::FeatureDesignOperandNative));
    }
}
