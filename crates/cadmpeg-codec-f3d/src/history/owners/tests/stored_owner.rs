// SPDX-License-Identifier: Apache-2.0
//! The component that a scope names beside the records that contradict it.

use super::*;
use crate::records::feature::combine::{
    BooleanKind, DesignCombineBodyNode, DesignCombineBodySelection, DesignCombineDestination,
    DesignCombineForm, DesignCombineOperation, DesignCombineTools,
};

/// The extrusion 20 creates a body of the component 0. The scopes 40 and 50
/// continue its history after the naming space of the component 1.
fn continued(kind: &DesignFeatureKind) -> Document {
    let mut document = Document::new([
        (20, DesignFeatureKind::Extrude),
        (40, kind.clone()),
        (50, kind.clone()),
    ]);
    for (record, previous, state) in [(20, 1, 2), (40, 2, 3), (50, 3, 4)] {
        document
            .scope(record)
            .try_edit(|draft| {
                draft.previous_history_state_id = Some(previous);
                draft.history_state_id = Some(state);
                draft.layout_fixture_tail();
            })
            .unwrap();
    }
    document.native.asm_histories = vec![crate::test_support::history::history(
        "a".into(),
        0,
        None,
        false,
        vec![
            history_state("a", 4, 0),
            history_state("a", 3, 1),
            history_state("a", 2, 2),
            history_state("a", 1, 3),
        ],
    )];
    document
}

/// The stored owner of a kind without a settled owner is charged where the
/// position agrees with it and another component creates the body history.
#[test]
fn a_stated_owner_outranks_the_component_of_the_body_history() {
    let assumed = F3dLossCode::ScopeOwnerKindAssumed.kind();
    for (kind, codes) in [
        (DesignFeatureKind::Extrude, vec![]),
        (DesignFeatureKind::Fillet, vec![]),
        (DesignFeatureKind::Web, vec![assumed]),
    ] {
        let mut document = continued(&kind);
        assert_eq!(document.owner(40), Some(0), "{kind:?}");
        let id = document.scope(40).id.clone();
        document.components.insert(id, StoredOwner::Component(30));
        assert_eq!(document.owner(40), Some(1), "{kind:?}");
        assert_eq!(document.owner(50), Some(0), "{kind:?}");
        let losses = document.read().1;
        assert_eq!(crate::test_support::loss_codes(&losses), codes, "{kind:?}");
    }
}

/// A scope that names no component follows the creator of its body history to
/// the component that the creator names.
#[test]
fn a_scope_without_an_owner_collection_follows_the_stated_owner_of_its_history() {
    let mut document = continued(&DesignFeatureKind::Extrude);
    let creator = document.scope(20).id.clone();
    document
        .components
        .insert(creator, StoredOwner::Component(30));
    let id = document.scope(40).id.clone();
    document.components.insert(id, StoredOwner::Unnamed);
    let (owned, losses) = document.read();
    let named = &document.definitions[1].id;
    for record in [20, 40] {
        assert_eq!(document.feature(&owned, record).owner.as_ref(), Some(named));
    }
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        [F3dLossCode::ScopeOwnerPositionAssumed.kind()]
    );
}

/// A `RemoveBody` has no output body and no history state: its scope alone
/// names the component, and the last component stored before it is another one.
#[test]
fn a_body_removal_belongs_to_the_component_that_its_scope_names() {
    let mut document = Document::new([(40, DesignFeatureKind::RemoveBody)]);
    assert_eq!(document.owner(40), Some(1));
    let id = document.scope(40).id.clone();
    document.components.insert(id, StoredOwner::Component(10));
    let (owned, losses) = document.read();
    let feature = document.feature(&owned, 40);
    assert_eq!(feature.owner.as_ref(), Some(&document.definitions[0].id));
    assert!(feature.outputs.is_empty());
    assert!(losses.is_empty(), "{losses:?}");
}

/// A Base Feature keeps the owner that its scope names, whatever component holds
/// its result bodies. Without a name, the one holder of these bodies is assumed,
/// and a Base Feature without one has no owner.
#[test]
fn a_base_feature_keeps_its_stored_owner_or_takes_the_holder_of_its_bodies() {
    use crate::records::feature::base_feature::{
        DesignBaseFeatureConstruction, DesignBaseFeatureEntry,
    };
    let assumed = F3dLossCode::ScopeOwnerPositionAssumed.kind();
    let unresolved = F3dLossCode::ScopeOwnerUnresolved.kind();
    let mismatch = F3dLossCode::ScopeOutputOwnerMismatch.kind();
    for (stored, holders, owner, codes) in [
        (StoredOwner::Component(10), &[1][..], Some(0), vec![]),
        (StoredOwner::Component(10), &[0, 1][..], Some(0), vec![]),
        (StoredOwner::Component(10), &[][..], Some(0), vec![]),
        (
            StoredOwner::Unnamed,
            &[1][..],
            Some(1),
            vec![assumed.clone()],
        ),
        (StoredOwner::Unnamed, &[0][..], Some(0), vec![assumed]),
        (
            StoredOwner::Unnamed,
            &[0, 1][..],
            None,
            vec![mismatch, unresolved.clone()],
        ),
        (StoredOwner::Unnamed, &[][..], None, vec![unresolved]),
    ] {
        let mut document = Document::new([(20, DesignFeatureKind::BaseFeature)]);
        let mut entries = Vec::new();
        for (suffix, holder) in (200_u64..).zip(holders) {
            let result = body(&suffix.to_string());
            let mut binding = assumed_binding(&result);
            binding.entity_suffix = suffix;
            binding.component_owner.as_mut().unwrap().roster = None;
            document.native.design_body_bindings.push(binding);
            document.definitions[*holder].bodies.push(result);
            entries.push(DesignBaseFeatureEntry {
                value: suffix,
                offset: 0,
                field: [0; 6],
            });
        }
        let DesignScopePayloadMut::BaseFeature(slot) = document.scope(20).payload_mut() else {
            panic!("a Base Feature scope")
        };
        *slot = Some(DesignBaseFeatureConstruction::TimelineOwnedBodies {
            parameter_bodies: entries.clone(),
            bodies: entries,
            owner_record: 9,
            owner_reference_offset: 0,
            copy_sources: Vec::new(),
            owner_timeline_name: None,
            moved_bodies: Vec::new(),
        });
        let id = document.scope(20).id.clone();
        document.components.insert(id, stored);
        assert_eq!(document.owner(20), owner, "{stored:?} {holders:?}");
        let losses = document.read().1;
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            codes,
            "{stored:?} {holders:?}"
        );
    }
}

/// A `CutPaste` belongs to the component that its scope names. The component
/// stored before a `CutPaste` that names none does not own it.
#[test]
fn a_paste_without_a_stored_owner_has_no_component() {
    let unresolved = F3dLossCode::ScopeOwnerUnresolved.kind();
    for (stored, owner, codes) in [
        (StoredOwner::Component(10), Some(0), vec![]),
        (StoredOwner::Unnamed, None, vec![unresolved]),
    ] {
        let kind = DesignFeatureKind::try_from("CutPaste".to_owned()).unwrap();
        let mut document = Document::new([(40, kind)]);
        let id = document.scope(40).id.clone();
        document.components.insert(id, stored);
        assert_eq!(document.owner(40), owner, "{stored:?}");
        let losses = document.read().1;
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            codes,
            "{stored:?}"
        );
    }
}

/// The nodes of the bodies that a `Combine` creates name its results in another
/// component. A node of several bodies names none.
#[test]
fn a_created_body_that_the_scope_names_is_not_charged() {
    let mismatch = F3dLossCode::ScopeOutputOwnerMismatch.kind();
    let created = body("created");
    let other = body("other");
    for (rows, codes) in [
        (vec![(541, &created)], vec![]),
        (vec![(546, &created)], vec![mismatch.clone()]),
        (vec![(541, &created), (541, &other)], vec![mismatch.clone()]),
        (vec![], vec![mismatch]),
    ] {
        let mut document = Document::new([(20, DesignFeatureKind::Combine)]);
        let DesignScopePayloadMut::Combine(slot) = document.scope(20).payload_mut() else {
            panic!("a Combine scope")
        };
        let mut operation = combine_of(200);
        operation.created_body_nodes = vec![541];
        slot.operation = Some(operation);
        document.native.body_visibilities = rows
            .iter()
            .map(|(node, body)| visibility(body, "Design/BulkStream.dat", *node, true))
            .collect();
        document.definitions[1].bodies.push(created.clone());
        document.scope(20).output_bodies.push(created.clone());
        let id = document.scope(20).id.clone();
        document.components.insert(id, StoredOwner::Component(10));
        let losses = document.read().1;
        assert_eq!(crate::test_support::loss_codes(&losses), codes, "{rows:?}");
    }
}

/// The target node of a `Combine` names its result body in another component.
/// A loss names an output body that no record of the scope names.
#[test]
fn a_foreign_output_that_the_scope_names_is_not_charged() {
    let mismatch = F3dLossCode::ScopeOutputOwnerMismatch.kind();
    let target = body("target");
    for (suffix, output, codes) in [
        (200, target.clone(), vec![]),
        (201, target.clone(), vec![mismatch.clone()]),
        (200, body("other"), vec![mismatch]),
    ] {
        let mut document = Document::new([(20, DesignFeatureKind::Combine)]);
        let DesignScopePayloadMut::Combine(slot) = document.scope(20).payload_mut() else {
            panic!("a Combine scope")
        };
        slot.operation = Some(combine_of(suffix));
        let mut binding = assumed_binding(&target);
        binding.component_owner.as_mut().unwrap().roster = None;
        document.native.design_body_bindings.push(binding);
        document.definitions[1].bodies.push(output.clone());
        document.scope(20).output_bodies.push(output.clone());
        let id = document.scope(20).id.clone();
        document.components.insert(id, StoredOwner::Component(10));
        let (owned, losses) = document.read();
        let feature = document.feature(&owned, 20);
        assert_eq!(feature.owner.as_ref(), Some(&document.definitions[0].id));
        assert_eq!(feature.outputs, [output], "{suffix}");
        assert_eq!(crate::test_support::loss_codes(&losses), codes, "{suffix}");
    }
}

/// A scope that names its owner collection keeps that owner and every output,
/// whether another component holds all its outputs or a part of them, and
/// whether their membership is admitted. A loss names the foreign outputs.
#[test]
fn a_stated_owner_outranks_the_component_of_the_outputs() {
    for (outputs, code) in [
        (vec![1], F3dLossCode::ScopeOutputOwnerMismatch),
        (vec![0, 1], F3dLossCode::ScopeOutputOwnerMismatch),
        (vec![], F3dLossCode::ScopeOutputOwnerUnresolved),
    ] {
        let mut document = Document::extrusions();
        let bodies = outputs
            .iter()
            .map(|definition| {
                let body = body(&format!("output-{definition}"));
                document.definitions[*definition].bodies.push(body.clone());
                body
            })
            .collect::<Vec<_>>();
        let bodies = if bodies.is_empty() {
            let body = body("unadmitted");
            document
                .native
                .design_body_bindings
                .push(unadmitted_binding(&body, 0));
            vec![body]
        } else {
            bodies
        };
        document.scope(20).output_bodies.clone_from(&bodies);
        let id = document.scope(20).id.clone();
        document.components.insert(id, StoredOwner::Component(10));
        let (owned, losses) = document.read();
        assert_eq!(crate::test_support::loss_codes(&losses), [code.kind()]);
        assert_eq!(document.owner(20), Some(0), "{outputs:?}");
        super::state(&owned, &mut document.native.design_parameter_scopes);
        assert_eq!(document.scope(20).output_bodies, bodies);
    }
}

/// The stored owner of a kind without a settled owner is charged where the
/// position agrees with it and an output body lies in another component, or in
/// none that its records admit.
#[test]
fn the_stored_owner_of_an_unsettled_kind_with_foreign_outputs_is_charged() {
    let assumed = F3dLossCode::ScopeOwnerKindAssumed;
    let mismatch = F3dLossCode::ScopeOutputOwnerMismatch;
    let unresolved = F3dLossCode::ScopeOutputOwnerUnresolved;
    for (kind, outputs, codes) in [
        (
            DesignFeatureKind::Web,
            &[Some(1)][..],
            &[assumed, mismatch][..],
        ),
        (
            DesignFeatureKind::Web,
            &[Some(0), Some(1)][..],
            &[assumed, mismatch][..],
        ),
        (
            DesignFeatureKind::Web,
            &[None][..],
            &[assumed, unresolved][..],
        ),
        (DesignFeatureKind::Web, &[Some(0)][..], &[][..]),
        (DesignFeatureKind::Extrude, &[Some(1)][..], &[mismatch][..]),
    ] {
        let mut document = Document::new([(20, kind.clone())]);
        for (at, definition) in outputs.iter().enumerate() {
            let body = body(&format!("output-{at}"));
            document.scope(20).output_bodies.push(body.clone());
            match definition {
                Some(definition) => document.definitions[*definition].bodies.push(body),
                None => document
                    .native
                    .design_body_bindings
                    .push(unadmitted_binding(&body, 0)),
            }
        }
        let id = document.scope(20).id.clone();
        document.components.insert(id, StoredOwner::Component(10));
        assert_eq!(document.owner(20), Some(0), "{kind:?} {outputs:?}");
        let (owned, losses) = document.read();
        assert_eq!(document.feature(&owned, 20).outputs.len(), outputs.len());
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            codes
                .iter()
                .copied()
                .map(F3dLossCode::kind)
                .collect::<Vec<_>>(),
            "{kind:?} {outputs:?}"
        );
    }
}

/// A linked Reverse Normal scope stays in the component that it names. It keeps
/// the bodies of that component, and every body where it names none of them or
/// where the component of one is unadmitted.
#[test]
fn a_linked_reverse_normal_keeps_its_stored_owner() {
    let assumed = F3dLossCode::ScopeOwnerKindAssumed.kind();
    let unresolved = F3dLossCode::ScopeOutputOwnerUnresolved.kind();
    let mismatch = F3dLossCode::ScopeOutputOwnerMismatch.kind();
    for (outputs, kept, codes) in [
        (
            &[Some(0), Some(1)][..],
            1,
            vec![assumed.clone(), mismatch.clone()],
        ),
        (
            &[Some(0), None][..],
            2,
            vec![assumed.clone(), unresolved.clone()],
        ),
        (&[Some(1)][..], 1, vec![assumed.clone(), mismatch]),
        (&[None][..], 1, vec![assumed, unresolved]),
        (&[Some(0)][..], 1, vec![]),
    ] {
        let mut document = Document::new([(20, DesignFeatureKind::ReverseNormal)]);
        let operation = crate::test_support::reverse_normal::linked(
            20,
            Some("33333333-3333-4333-8333-333333333333"),
        );
        let DesignScopePayloadMut::ReverseNormal(slot) = document.scope(20).payload_mut() else {
            panic!("a Reverse Normal scope")
        };
        *slot = operation.reverse_normal_operation().cloned();
        for (at, definition) in outputs.iter().enumerate() {
            let body = body(&format!("output-{at}"));
            document.scope(20).output_bodies.push(body.clone());
            match definition {
                Some(definition) => document.definitions[*definition].bodies.push(body),
                None => document
                    .native
                    .design_body_bindings
                    .push(unadmitted_binding(&body, 0)),
            }
        }
        let id = document.scope(20).id.clone();
        document.components.insert(id, StoredOwner::Component(10));
        let (owned, losses) = document.read();
        let feature = document.feature(&owned, 20);
        assert_eq!(feature.owner.as_ref(), Some(&document.definitions[0].id));
        assert_eq!(feature.outputs.len(), kept, "{outputs:?}");
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            codes,
            "{outputs:?}"
        );
    }
}

/// The operation of a `Combine` whose target node names the body entity
/// `suffix`.
fn combine_of(suffix: u32) -> DesignCombineOperation {
    DesignCombineOperation {
        form: DesignCombineForm::OperandLists,
        target_record_index: 101,
        target_body_node: Some(DesignCombineBodyNode {
            record_index: 201,
            body_entity_suffix: suffix,
            creating_scope_record_index: 5,
        }),
        operation: BooleanKind::Join,
        operation_offset: 8,
        keep_tools: false,
        keep_tools_offset: 12,
        destination: DesignCombineDestination::TargetComponent,
        tools: DesignCombineTools {
            first: DesignCombineBodySelection {
                record_index: 102,
                external_identity: None,
                legacy_external_identity: None,
                body_node: None,
            },
            additional: Vec::new(),
        },
        created_body_nodes: Vec::new(),
        consumed_body_nodes: Vec::new(),
    }
}
