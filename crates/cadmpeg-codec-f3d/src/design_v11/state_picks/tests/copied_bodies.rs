// SPDX-License-Identifier: Apache-2.0
//! The source bodies of a body paste.

use crate::design::scope_histories::ScopeHistories;
use cadmpeg_ir::design::feature::{Link, StoredOrigin};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{
    Members, OccurrencePath, PickContext, PickTarget, Picked, SetSelection,
};

use super::*;
use crate::design_v11::body::tests::Document;
use crate::design_v11::{read, selections};
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};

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
    fn new(source: &SetSelection, marks: Vec<Mark>, losses: Vec<LossNote>) -> Self {
        let Picks::Named(picks) = &source.picks else {
            panic!("named sources")
        };
        Self {
            picks: picks.as_slice().to_vec(),
            marks,
            losses,
        }
    }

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

fn paste(input: Option<Topology>) -> Resolved {
    paste_from(None, input)
}

/// [`paste`] with the context `context` of each source.
fn paste_from(context: Option<&PickContext>, input: Option<Topology>) -> Resolved {
    let creator = scope_at(DesignFeatureKind::Extrude, CREATOR);
    let copies = serde_json::from_str(
        r#"{"body_group_record_index":100,"body_group_class_tag":"264","body_group_byte_offset":100,"body_operand_record_indices":[101,102],"body_operand_record_offsets":[126,137],"relation_record_index":103,"relation_class_tag":"264","relation_byte_offset":200,"source_body_entity_suffixes":[41,42],"source_body_entity_suffix_offsets":[225,255],"copied_body_entity_suffixes":[51,52],"copied_body_entity_suffix_offsets":[240,270]}"#,
    )
    .unwrap();
    let scope = scope_at(DesignScopePayload::CopyPasteBodies(Some(copies)), SCOPE);
    let mut operation = Document::new([scope.clone()]).stated().operation;
    if let (Some(context), FeatureOperation::Extract(extract)) = (context, &mut operation) {
        let Picks::Named(picks) = &extract.source.picks else {
            panic!("named sources")
        };
        let picks = picks.as_slice().iter().map(|pick| Picked {
            context: Some(context.clone()),
            ..pick.clone()
        });
        extract.source.picks = Picks::Named(Members::new(picks.collect()).unwrap());
    }
    let (operation, marks, losses) = settled(creator, scope, operation, input);
    let FeatureOperation::Extract(extract) = &operation else {
        panic!("extract")
    };
    Resolved::new(&extract.source, marks, losses)
}

fn settled(
    creator: DesignParameterScope,
    scope: DesignParameterScope,
    operation: FeatureOperation,
    input: Option<Topology>,
) -> (FeatureOperation, Vec<Mark>, Vec<LossNote>) {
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
    let mut losses = vec![crate::design_v11::state_picks::native_operand_loss(
        &paste_id,
        &BTreeSet::from(["source".to_owned()]),
    )];
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &ScopeHistories::default(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut marks,
        &mut losses,
    )
    .unwrap();
    assert!(unstored::pick_errors(&ir).is_empty());
    let operation = ir.design.features.remove(1).definition.operation;
    (operation, marks, losses)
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

#[test]
fn the_source_of_a_moved_body_resolves_in_the_input_state() {
    use cadmpeg_f3d_native::records::feature::base_feature::{
        DesignBaseFeatureConstruction, DesignBaseFeatureEntry, DesignMovedBody,
    };
    let creator = scope_at(DesignFeatureKind::Extrude, CREATOR);
    let result = DesignBaseFeatureEntry {
        value: 51,
        offset: 0,
        field: [0; 6],
    };
    let scope = scope_at(
        DesignScopePayload::BaseFeature(Some(DesignBaseFeatureConstruction::TimelineOwnedBodies {
            parameter_bodies: vec![result],
            bodies: vec![result],
            owner_record: 40,
            owner_reference_offset: 0,
            copy_sources: Vec::new(),
            owner_timeline_name: None,
            moved_bodies: vec![DesignMovedBody::placed(
                cadmpeg_f3d_native::records::identity::Located {
                    value: 41,
                    offset: 0,
                },
                None,
            )],
        })),
        SCOPE,
    );
    let picks = vec![read::named(PickTarget::Native { within: None }, 41)];
    let operation = FeatureOperation::Stored {
        bodies: None,
        tessellations: Vec::new(),
        origin: StoredOrigin::Linked(Box::new(Link {
            source: Some(selections::selection(picks).unwrap()),
            ..Link::new()
        })),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    };
    let (operation, marks, losses) = settled(creator, scope, operation, Some(held(&[9, 600])));
    let FeatureOperation::Stored {
        origin: StoredOrigin::Linked(link),
        ..
    } = &operation
    else {
        panic!("linked bodies")
    };
    let resolved = Resolved::new(link.source.as_ref().unwrap(), marks, losses);
    assert_eq!(resolved.bodies(), [Some(vec![EntityRef::Body(body(600))])]);
    assert_eq!(
        resolved.marks[0].field,
        "value.origin.source.picks.value.0.resolved"
    );
    assert!(resolved.charges(F3dLossCode::FeatureBodyDesignLinkAssumed));
}

/// The context of a source names the component that holds its body.
#[test]
fn a_paste_source_with_a_context_keeps_its_body() {
    let context = PickContext::Occurrence(OccurrencePath(Vec::new()));
    let resolved = paste_from(Some(&context), Some(held(&[9, 600, 601])));
    assert_eq!(
        resolved.bodies(),
        [600, 601].map(|slot| Some(vec![EntityRef::Body(body(slot))]))
    );
    let mut picks = resolved.picks.iter();
    assert!(picks.all(|pick| pick.context.as_ref() == Some(&context)));
}
