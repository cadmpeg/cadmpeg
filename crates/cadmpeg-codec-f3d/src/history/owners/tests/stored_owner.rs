// SPDX-License-Identifier: Apache-2.0
//! The component that a scope names beside the records that contradict it.

use super::*;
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
