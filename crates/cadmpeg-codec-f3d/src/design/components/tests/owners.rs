// SPDX-License-Identifier: Apache-2.0

use super::{
    carrier, derived_construction, external_owner_table, nested_fixture, two_component_stream,
    BTreeSet, DesignComponentOccurrencePlacement, COMPONENT_ROOT, DOCUMENT_ROOT,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};

#[test]
fn a_single_implicit_root_keeps_document_scope_without_an_occurrence() {
    for root in [None, Some(999)] {
        let mut components = two_component_stream(root);
        components
            .get_mut(super::STREAM)
            .unwrap()
            .roots
            .remove(&159);
        let sources = super::super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[],
            occurrences: &[],
            paths: &[],
            components: &components,
            body_bindings: &[],
            bodies: None,
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        };
        let projection = super::super::project_local_components(&sources).unwrap();
        assert!(projection.definitions.is_empty());
        assert!(projection.occurrences.is_empty());
        assert!(projection.losses.is_empty());
    }
}

#[test]
fn an_unplaced_definition_retains_its_owned_body() {
    let components = two_component_stream(Some(276));
    let projection =
        super::project_carriers(&[], &components, &[super::COMPONENT_BODY, super::ROOT_BODY]);
    assert!(projection.occurrences.is_empty());
    assert_eq!(projection.definitions.len(), 2);
    for (context, body) in [
        (super::COMPONENT_CONTEXT, super::COMPONENT_BODY),
        (super::ROOT_CONTEXT, super::ROOT_BODY),
    ] {
        let id = crate::record_ids::neutral_component_id(&super::guid(context));
        let definition = projection
            .definitions
            .iter()
            .find(|definition| definition.id == id)
            .unwrap();
        assert_eq!(
            definition.bodies,
            [cadmpeg_ir::ids::BodyId::mint(body).unwrap()]
        );
    }
}

#[test]
fn an_identity_owner_carrier_places_external_members_when_body_projection_is_deferred() {
    let components = two_component_stream(Some(276));
    let carriers = [carrier(
        225,
        "00000000-0000-4000-8000-000000000225",
        DesignComponentOccurrencePlacement::Identity {
            ordinal: std::num::NonZeroU32::new(2).unwrap(),
        },
        DOCUMENT_ROOT,
    )];
    assert!(carriers[0].transform().is_none());
    let sources = super::super::LocalComponentSources {
        hidden_bodies: None,
        scopes: &[],
        occurrences: &carriers,
        paths: &[],
        components: &components,
        body_bindings: &[],
        bodies: None,
        limits: cadmpeg_core::decode::ResourceLimits::default(),
    };
    let local = super::super::project_local_components(&sources).unwrap();
    assert!(local.occurrences.is_empty());
    let projection = crate::xref_compose::project_occurrences(
        &external_owner_table(COMPONENT_ROOT),
        &sources,
        &local.occurrences,
    )
    .unwrap();
    assert!(projection.losses.is_empty());
    assert_eq!(projection.occurrences.len(), 1);
    assert_eq!(
        projection.occurrences[0].transform.unwrap().rows()[0][3],
        20.0
    );
}

#[test]
fn a_unique_owner_chain_composes_and_unresolved_owners_keep_the_root_placement() {
    for case in ["unique", "ambiguous", "unreachable", "cycle"] {
        let (mut carriers, components) = nested_fixture();
        if case != "ambiguous" {
            carriers.pop();
        }
        if case == "unreachable" {
            carriers[0].owner_entity = 999;
        }
        if case == "cycle" {
            carriers[0].owner_entity = COMPONENT_ROOT;
        }
        let bodies = BTreeSet::new();
        let sources = super::super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[],
            occurrences: &carriers,
            paths: &[],
            components: &components,
            body_bindings: &[],
            bodies: Some(&bodies),
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        };
        let projection = crate::xref_compose::project_occurrences(
            &external_owner_table(COMPONENT_ROOT),
            &sources,
            &[],
        )
        .unwrap();
        if case == "unique" {
            assert!(projection.losses.is_empty());
            assert_eq!(projection.occurrences.len(), 1);
            assert_eq!(
                projection.occurrences[0].transform.unwrap().rows(),
                [
                    [0.0, -1.0, 0.0, 30.0],
                    [1.0, 0.0, 0.0, 60.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0]
                ]
            );
        } else {
            assert_eq!(projection.occurrences.len(), 1, "{case}");
            assert_eq!(
                projection.placements,
                [(projection.occurrences[0].id.clone(), None)]
            );
            assert_eq!(
                projection.occurrences[0].transform.unwrap().rows()[0][3],
                20.0
            );
            assert_eq!(projection.losses.len(), 1, "{case}");
            assert_eq!(
                projection.losses[0].code,
                crate::loss::F3dLossCode::XrefOwnerUnresolved.kind()
            );
        }
    }
}

#[test]
fn a_chained_own_path_places_an_occurrence_whose_owner_does_not_resolve() {
    let components = two_component_stream(Some(276));
    let bodies = BTreeSet::new();
    let sources = super::super::LocalComponentSources {
        hidden_bodies: None,
        scopes: &[],
        occurrences: &[],
        paths: &[],
        components: &components,
        body_bindings: &[],
        bodies: Some(&bodies),
        limits: cadmpeg_core::decode::ResourceLimits::default(),
    };
    let rows = |x: f64| {
        let mut rows = crate::xref::IDENTITY_ROWS;
        rows[0][3] = x;
        rows
    };
    let chain = |owner: u64, x: f64| {
        crate::test_support::own_path_fixture::own_pose(
            99,
            "external-role",
            500,
            &[owner, 500],
            rows(x),
        )
    };
    let unresolved = || crate::loss::F3dLossCode::XrefOwnerUnresolved.kind();
    let current = || crate::loss::F3dLossCode::XrefPlacementCurrentPose.kind();
    let ambiguous = || crate::loss::F3dLossCode::XrefCurrentPoseAmbiguous.kind();
    let native = || crate::loss::F3dLossCode::XrefCurrentPoseNative.kind();
    for (owner, chains, alone, x, losses) in [
        (Some(999), 1, false, 40.0, vec![unresolved(), current()]),
        (Some(999), 0, true, 60.0, vec![unresolved(), current()]),
        (
            Some(999),
            1,
            true,
            40.0,
            vec![unresolved(), current(), native()],
        ),
        (Some(999), 2, false, 20.0, vec![ambiguous(), unresolved()]),
        (Some(999), 2, true, 20.0, vec![ambiguous(), unresolved()]),
        (None, 1, false, 40.0, vec![current()]),
        (None, 0, true, 60.0, vec![current()]),
        (None, 1, true, 20.0, vec![ambiguous()]),
        (None, 2, false, 20.0, vec![ambiguous()]),
        (Some(DOCUMENT_ROOT), 1, false, 20.0, Vec::new()),
        (Some(DOCUMENT_ROOT), 1, true, 60.0, vec![current()]),
    ] {
        let mut table = external_owner_table(owner.unwrap_or(DOCUMENT_ROOT));
        let reference = &mut table.references[0];
        reference.owned_poses = [chain(700, 4.0), chain(701, 5.0)][..chains].to_vec();
        reference.current_pose =
            alone.then(|| cadmpeg_f3d_native::records::xref::XrefCurrentPose {
                carrier_record_index: 98,
                frame_bytes: Vec::new().into(),
                transform: Some(rows(6.0).try_into().unwrap()),
                last_operation_record_index: None,
                superseded: false,
            });
        if owner.is_none() {
            reference.placement_source.as_mut().unwrap().owner = None;
        }
        let projection = crate::xref_compose::project_occurrences(&table, &sources, &[]).unwrap();
        let case = format!("{owner:?} {chains} {alone}");
        assert_eq!(
            projection.occurrences[0].transform.unwrap().rows()[0][3],
            x,
            "{case}"
        );
        let codes = projection.losses.into_iter().map(|loss| loss.code);
        assert_eq!(codes.collect::<Vec<_>>(), losses, "{case}");
    }
}

/// A component that only a frame with a source reference places holds an
/// external occurrence. A component path that poses the occurrence in the
/// document still places it there; without one the occurrence sits in the
/// component.
#[test]
fn a_component_path_outranks_an_owner_that_only_a_sourced_frame_places() {
    use crate::loss::F3dLossCode;
    let components = two_component_stream(Some(276));
    let bodies = BTreeSet::new();
    let plain = carrier(
        225,
        "00000000-0000-4000-8000-000000000225",
        DesignComponentOccurrencePlacement::Base,
        DOCUMENT_ROOT,
    );
    let source = std::num::NonZeroU64::new(90).unwrap();
    let sourced = plain.clone().with_source_record(source).unwrap();
    let mut rows = crate::xref::IDENTITY_ROWS;
    rows[0][3] = 6.0;
    for (owner, posed, nested, x, losses) in [
        (&plain, false, true, 20.0, vec![]),
        (
            &plain,
            true,
            true,
            20.0,
            vec![F3dLossCode::XrefCurrentPoseNative.kind()],
        ),
        (&sourced, false, true, 20.0, vec![]),
        (
            &sourced,
            true,
            false,
            60.0,
            vec![
                F3dLossCode::LocalOccurrenceCarrierAssumed.kind(),
                F3dLossCode::XrefPlacementCurrentPose.kind(),
            ],
        ),
    ] {
        let sources = super::super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[],
            occurrences: std::slice::from_ref(owner),
            paths: &[],
            components: &components,
            body_bindings: &[],
            bodies: Some(&bodies),
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        };
        let local = super::super::project_local_components(&sources).unwrap();
        let mut table = external_owner_table(COMPONENT_ROOT);
        table.references[0].current_pose =
            posed.then(|| cadmpeg_f3d_native::records::xref::XrefCurrentPose {
                carrier_record_index: 98,
                frame_bytes: Vec::new().into(),
                transform: Some(rows.try_into().unwrap()),
                last_operation_record_index: None,
                superseded: false,
            });
        let projection =
            crate::xref_compose::project_occurrences(&table, &sources, &local.occurrences).unwrap();
        let [(_, parent)] = projection.placements.as_slice() else {
            panic!("one placement: {:?}", projection.placements)
        };
        assert_eq!(parent.is_some(), nested);
        assert_eq!(projection.occurrences[0].transform.unwrap().rows()[0][3], x);
        let codes = projection.losses.into_iter().map(|loss| loss.code);
        assert_eq!(codes.collect::<Vec<_>>(), losses);
    }
}

/// Two component paths that state different world poses select none. An owner
/// that only a frame with a source reference places has an instance, so the
/// occurrence stays in it and no report says that the owner has none.
#[test]
fn paths_that_select_no_pose_leave_the_occurrence_in_its_sourced_owner() {
    use crate::test_support::own_path_fixture::own_pose;
    let components = two_component_stream(Some(276));
    let bodies = BTreeSet::new();
    let owner = carrier(
        225,
        "00000000-0000-4000-8000-000000000225",
        DesignComponentOccurrencePlacement::Base,
        DOCUMENT_ROOT,
    )
    .with_source_record(std::num::NonZeroU64::new(90).unwrap())
    .unwrap();
    let ambiguous = crate::loss::F3dLossCode::XrefCurrentPoseAmbiguous.kind();
    for (carriers, nested) in [(std::slice::from_ref(&owner), true), (&[], false)] {
        let sources = super::super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[],
            occurrences: carriers,
            paths: &[],
            components: &components,
            body_bindings: &[],
            bodies: Some(&bodies),
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        };
        let local = super::super::project_local_components(&sources).unwrap();
        let mut table = external_owner_table(COMPONENT_ROOT);
        table.references[0].owned_poses = [(98, 6.0), (99, 7.0)]
            .map(|(record, x)| {
                let mut rows = crate::xref::IDENTITY_ROWS;
                rows[0][3] = x;
                own_pose(record, "external-role", 500, &[225, 500], rows)
            })
            .into();
        let projection =
            crate::xref_compose::project_occurrences(&table, &sources, &local.occurrences).unwrap();
        let [(_, parent)] = projection.placements.as_slice() else {
            panic!("one placement: {:?}", projection.placements)
        };
        assert_eq!(parent.is_some(), nested);
        assert_eq!(
            projection.losses.iter().any(|loss| loss.code == ambiguous),
            !nested
        );
    }
}

/// A frame with a source reference elsewhere in the document does not move an
/// occurrence out of an owner that the root component does not reach.
#[test]
fn an_unreached_owner_keeps_its_occurrence_beside_a_sourced_frame() {
    let components = two_component_stream(None);
    let bodies = BTreeSet::new();
    let plain = carrier(
        225,
        "00000000-0000-4000-8000-000000000225",
        DesignComponentOccurrencePlacement::Base,
        DOCUMENT_ROOT,
    );
    let mut beside = carrier(
        226,
        "00000000-0000-4000-8000-000000000226",
        DesignComponentOccurrencePlacement::Base,
        DOCUMENT_ROOT,
    );
    beside.component_record_index = 700;
    let beside = beside
        .with_source_record(std::num::NonZeroU64::new(90).unwrap())
        .unwrap();
    let carriers = [plain, beside];
    // Without a root component, an operation places the owner.
    let mut operation = DesignParameterScope::try_empty(
        &format!("{}:design-parameter-scope#600", super::STREAM),
        DesignFeatureKind::DerivedInstance,
        600,
    )
    .unwrap();
    let DesignScopePayloadMut::DerivedInstance(slot) = operation.payload_mut() else {
        panic!("expected a derived instance")
    };
    *slot = Some(derived_construction(
        &carriers[0],
        601,
        600,
        crate::xref::IDENTITY_ROWS,
    ));
    let scopes = [operation];
    let mut rows = crate::xref::IDENTITY_ROWS;
    rows[0][3] = 6.0;
    let mut table = external_owner_table(COMPONENT_ROOT);
    table.references[0].current_pose = Some(cadmpeg_f3d_native::records::xref::XrefCurrentPose {
        carrier_record_index: 98,
        frame_bytes: Vec::new().into(),
        transform: Some(rows.try_into().unwrap()),
        last_operation_record_index: None,
        superseded: false,
    });
    let [alone, both] = [&carriers[..1], &carriers[..]].map(|occurrences| {
        let sources = super::super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &scopes,
            occurrences,
            paths: &[],
            components: &components,
            body_bindings: &[],
            bodies: Some(&bodies),
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        };
        let local = super::super::project_local_components(&sources).unwrap();
        let projection =
            crate::xref_compose::project_occurrences(&table, &sources, &local.occurrences).unwrap();
        let codes = projection.losses.iter().map(|loss| loss.code.clone());
        let nested = projection
            .placements
            .iter()
            .map(|(_, parent)| parent.is_some());
        (nested.collect::<Vec<_>>(), codes.collect::<Vec<_>>())
    });
    assert_eq!(alone.0, [true]);
    assert_eq!(both, alone);
}

fn history_only(
    offset: u64,
    suffix: u64,
) -> cadmpeg_f3d_native::records::bodies::DesignBodyBinding {
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "id": format!("{}:design-body-binding#{offset}", super::STREAM),
        "stream": "Design/BulkStream.dat",
        "pair_count": 1,
        "pair_ordinal": 0,
        "asm_body_key": 11,
        "asm_body_key_offset": offset,
        "entity_suffix": suffix,
        "entity_suffix_offset": offset + 8,
        "blob_name": "BREP.",
        "blob_name_offset": offset + 32,
        "history_only": true,
        "consumers": [7],
    }))
    .expect("a wire-valid history-only pair")
}

#[test]
fn a_history_only_pair_takes_the_live_bodies_and_definition_of_its_entity_cluster() {
    let components = two_component_stream(Some(276));
    let in_component = cadmpeg_ir::ids::BodyId::mint(super::COMPONENT_BODY).unwrap();
    let in_root = cadmpeg_ir::ids::BodyId::mint(super::ROOT_BODY).unwrap();
    let mut live_cluster = super::binding(1000, COMPONENT_ROOT + 40, super::COMPONENT_BODY);
    live_cluster.component_owner = None;
    let live_member = super::binding(2000, DOCUMENT_ROOT + 624, super::ROOT_BODY);
    let bindings = [
        live_cluster,
        live_member,
        history_only(3000, COMPONENT_ROOT + 41),
        history_only(4000, DOCUMENT_ROOT + 625),
        history_only(5000, COMPONENT_ROOT - 60),
    ];
    let bodies = BTreeSet::from([in_component.clone(), in_root.clone()]);
    let owners = super::super::history_pair_owners(&bindings, &components, Some(&bodies));
    let pair =
        |offset: u64| owners[&format!("{}:design-body-binding#{offset}", super::STREAM)].clone();
    assert_eq!(
        pair(3000),
        super::super::HistoryPairOwner {
            peers: BTreeSet::from([in_component]),
            definition: Some(crate::record_ids::neutral_component_id(&super::guid(
                super::COMPONENT_CONTEXT
            ))),
            container_owner: None,
            root_component: Some(crate::record_ids::neutral_component_id(&super::guid(
                super::ROOT_CONTEXT
            ))),
        }
    );
    assert_eq!(
        pair(4000),
        super::super::HistoryPairOwner {
            peers: BTreeSet::from([in_root]),
            definition: Some(crate::record_ids::neutral_component_id(&super::guid(
                super::ROOT_CONTEXT
            ))),
            container_owner: None,
            root_component: Some(crate::record_ids::neutral_component_id(&super::guid(
                super::ROOT_CONTEXT
            ))),
        }
    );
    assert_eq!(
        pair(5000),
        super::super::HistoryPairOwner {
            root_component: Some(crate::record_ids::neutral_component_id(&super::guid(
                super::ROOT_CONTEXT
            ))),
            ..Default::default()
        }
    );
}

fn fallback_beside_owned_body(
    placement: DesignComponentOccurrencePlacement,
    owned_binding: cadmpeg_f3d_native::records::bodies::DesignBodyBinding,
) -> super::super::LocalComponentProjection {
    let components = two_component_stream(Some(276));
    let fallback = cadmpeg_ir::ids::BodyId::mint(super::COMPONENT_BODY).unwrap();
    let owned = cadmpeg_ir::ids::BodyId::mint(super::ROOT_BODY).unwrap();
    let bodies = BTreeSet::from([fallback, owned]);
    let mut unowned = super::binding(1000, 194, super::COMPONENT_BODY);
    unowned.component_owner = None;
    let bindings = [unowned, owned_binding];
    let carriers = [carrier(
        100,
        "00000000-0000-4000-8000-000000000001",
        placement,
        DOCUMENT_ROOT,
    )];
    super::super::project_local_components(&super::super::LocalComponentSources {
        hidden_bodies: None,
        scopes: &[],
        occurrences: &carriers,
        paths: &[],
        components: &components,
        body_bindings: &bindings,
        bodies: Some(&bodies),
        limits: cadmpeg_core::decode::ResourceLimits::default(),
    })
    .unwrap()
}

fn has_loss(
    projection: &super::super::LocalComponentProjection,
    code: crate::loss::F3dLossCode,
) -> bool {
    projection
        .losses
        .iter()
        .any(|loss| loss.code == code.kind())
}

#[test]
fn candidate_owners_that_all_sit_at_the_stored_frame_place_the_fallback_body_in_its_cluster() {
    use crate::loss::F3dLossCode;
    let projection = fallback_beside_owned_body(
        DesignComponentOccurrencePlacement::Base,
        super::binding(2000, 901, super::ROOT_BODY),
    );
    assert_eq!(projection.occurrences.len(), 2);
    assert!(!has_loss(&projection, F3dLossCode::StoredFrameOccurrence));
    assert!(has_loss(
        &projection,
        F3dLossCode::ComponentBodyOwnerPlacementAgreed
    ));
    assert!(has_loss(
        &projection,
        F3dLossCode::ComponentBodyOwnerFallback
    ));
    let cluster = crate::record_ids::neutral_component_id(&super::guid(super::COMPONENT_CONTEXT));
    let definition = projection
        .definitions
        .iter()
        .find(|definition| definition.id == cluster)
        .unwrap();
    assert_eq!(definition.bodies.len(), 1);
    assert_eq!(definition.bodies[0].as_str(), super::COMPONENT_BODY);
}

#[test]
fn attach_history_container_owners_resolves_single_and_multi_component_streams() {
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::products::{ProductDefinition, Storage};
    use std::collections::BTreeMap;

    let components = two_component_stream(Some(276));
    let comp_id = crate::record_ids::neutral_component_id(&super::guid(super::COMPONENT_CONTEXT));
    let root_id = crate::record_ids::neutral_component_id(&super::guid(super::ROOT_CONTEXT));
    let history_only = |offset: u64, suffix: u64| {
        cadmpeg_core::serde_erase::json::from_value::<
            cadmpeg_f3d_native::records::bodies::DesignBodyBinding,
        >(cadmpeg_core::json!({
            "id": format!("{}:design-body-binding#{offset}", super::STREAM),
            "stream": super::STREAM.strip_prefix("f3d:").unwrap_or(super::STREAM),
            "pair_count": 1,
            "pair_ordinal": 0,
            "asm_body_key": 0,
            "asm_body_key_offset": offset,
            "entity_suffix": suffix,
            "entity_suffix_offset": offset + 8,
            "blob_name": "BREP.synthetic.smb",
            "blob_name_offset": offset + 40,
            "history_only": true
        }))
        .unwrap()
    };
    let back = BTreeMap::from([
        ((super::STREAM.to_owned(), COMPONENT_ROOT + 10), 159_u64),
        (
            (super::STREAM.to_owned(), COMPONENT_ROOT + 15),
            COMPONENT_ROOT,
        ),
        ((super::STREAM.to_owned(), COMPONENT_ROOT + 20), 9999_u64),
    ]);
    let bindings = [
        history_only(1000, COMPONENT_ROOT + 10),
        history_only(1500, COMPONENT_ROOT + 15),
        history_only(2000, COMPONENT_ROOT + 20),
    ];
    let mut owners = super::super::history_pair_owners(&bindings, &components, None);
    let definitions = vec![
        ProductDefinition::new(comp_id.clone(), Storage::Embedded),
        ProductDefinition::new(root_id, Storage::Embedded),
    ];
    super::super::attach_history_container_owners(
        &mut owners,
        &bindings,
        &back,
        &components,
        &definitions,
    );
    assert_eq!(
        owners[&format!("{}:design-body-binding#1000", super::STREAM)].container_owner,
        Some(comp_id.clone())
    );
    assert_eq!(
        owners[&format!("{}:design-body-binding#1500", super::STREAM)].container_owner,
        Some(comp_id)
    );
    assert_eq!(
        owners[&format!("{}:design-body-binding#2000", super::STREAM)].container_owner,
        None
    );

    let mut unheld = super::super::history_pair_owners(&bindings, &components, None);
    let back_to_root = BTreeMap::from([
        ((super::STREAM.to_owned(), COMPONENT_ROOT + 10), 276_u64),
        ((super::STREAM.to_owned(), COMPONENT_ROOT + 15), 159_u64),
    ]);
    super::super::attach_history_container_owners(
        &mut unheld,
        &bindings,
        &back_to_root,
        &components,
        &[],
    );
    assert_eq!(
        unheld[&format!("{}:design-body-binding#1000", super::STREAM)].container_owner,
        Some(crate::record_ids::neutral_component_id(&super::guid(
            super::ROOT_CONTEXT
        )))
    );
    assert_eq!(
        unheld[&format!("{}:design-body-binding#1500", super::STREAM)].container_owner,
        None
    );

    let mut unnamed = two_component_stream(None);
    for stream in unnamed.values_mut() {
        stream.roots.retain(|record, _| *record == 159);
    }
    let root = ProductDefinitionId::mint("f3d:model:product-definition#root").unwrap();
    let other = ProductDefinitionId::mint("f3d:model:product-definition#other").unwrap();
    for (ids, expected) in [
        (vec![root.clone()], Some(root.clone())),
        (vec![root, other], None),
    ] {
        let definitions = ids
            .into_iter()
            .map(|id| ProductDefinition::new(id, Storage::Embedded))
            .collect::<Vec<_>>();
        let mut owners = super::super::history_pair_owners(&bindings[..1], &unnamed, None);
        super::super::attach_history_container_owners(
            &mut owners,
            &bindings[..1],
            &back,
            &unnamed,
            &definitions,
        );
        assert_eq!(owners[bindings[0].id()].container_owner, expected);
    }

    let single_components = BTreeMap::from([(
        super::STREAM.to_owned(),
        crate::design::decode::components::StreamComponents::default(),
    )]);
    let doc_root =
        cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:product-definition#root").unwrap();
    let single_defs = vec![ProductDefinition::new(doc_root.clone(), Storage::Embedded)];
    let mut single_owners =
        super::super::history_pair_owners(&bindings[..1], &single_components, None);
    super::super::attach_history_container_owners(
        &mut single_owners,
        &bindings[..1],
        &back,
        &single_components,
        &single_defs,
    );
    assert_eq!(
        single_owners[&format!("{}:design-body-binding#1000", super::STREAM)].container_owner,
        Some(doc_root.clone())
    );

    let no_components = BTreeMap::new();
    let mut no_comp_owners =
        super::super::history_pair_owners(&bindings[..1], &no_components, None);
    super::super::attach_history_container_owners(
        &mut no_comp_owners,
        &bindings[..1],
        &back,
        &no_components,
        &[],
    );
    assert_eq!(
        no_comp_owners[&format!("{}:design-body-binding#1000", super::STREAM)].container_owner,
        Some(doc_root)
    );
}

fn through_roster(
    mut binding: cadmpeg_f3d_native::records::bodies::DesignBodyBinding,
    component: Option<u64>,
) -> cadmpeg_f3d_native::records::bodies::DesignBodyBinding {
    let reference = |target: u64| {
        let mut bytes = [0; 11];
        bytes[0] = 1;
        bytes[1..9].copy_from_slice(&target.to_le_bytes());
        cadmpeg_ir::native::bytes::NativeBytes::new(bytes)
    };
    let body = binding.entity_suffix;
    let component = component.unwrap_or_else(|| {
        binding
            .component_owner
            .as_ref()
            .and_then(|owner| owner.component_for(body))
            .unwrap()
    });
    binding.component_owner = Some(cadmpeg_f3d_native::records::body_ownership::BodyOwnership {
        container_record_index: 900,
        byte_offset: 0,
        byte_end: 26,
        body_count: 1,
        body_ordinal: 0,
        references:
            cadmpeg_f3d_native::records::body_ownership::BodyOwnershipReferences::LocalSingle {
                body: reference(body),
                owner: reference(950),
            },
        roster: Some(
            cadmpeg_f3d_native::records::body_ownership::roster::OwnerRoster {
                record_index: 960,
                owner: reference(950),
                component: reference(component),
            },
        ),
    });
    binding
}

#[test]
fn an_assumed_owner_is_no_candidate_owner_of_a_fallback_body() {
    use crate::loss::F3dLossCode;
    let projection = fallback_beside_owned_body(
        DesignComponentOccurrencePlacement::Base,
        through_roster(super::binding(2000, 901, super::ROOT_BODY), None),
    );
    assert!(has_loss(&projection, F3dLossCode::StoredFrameOccurrence));
    assert!(!has_loss(
        &projection,
        F3dLossCode::ComponentBodyOwnerPlacementAgreed
    ));
}

#[test]
fn a_body_owned_through_a_roster_takes_its_definition_with_an_assumed_owner() {
    use crate::loss::F3dLossCode;
    let components = two_component_stream(Some(276));
    let body = cadmpeg_ir::ids::BodyId::mint(super::COMPONENT_BODY).unwrap();
    let bodies = BTreeSet::from([body.clone()]);
    let direct = super::binding(1000, 194, super::COMPONENT_BODY);
    let through_roster = through_roster(direct.clone(), None);
    let mut transform = crate::xref::IDENTITY_ROWS;
    transform[0][3] = 20.0;
    let carriers = [carrier(
        100,
        "00000000-0000-4000-8000-000000000001",
        super::placed(1, transform),
        DOCUMENT_ROOT,
    )];
    let project = |binding: cadmpeg_f3d_native::records::bodies::DesignBodyBinding| {
        super::super::project_local_components(&super::super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[],
            occurrences: &carriers,
            paths: &[],
            components: &components,
            body_bindings: &[binding],
            bodies: Some(&bodies),
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        })
        .unwrap()
    };
    let (direct, through_roster) = (project(direct), project(through_roster));
    assert_eq!(through_roster.definitions, direct.definitions);
    assert_eq!(through_roster.occurrences, direct.occurrences);
    assert!(through_roster
        .definitions
        .iter()
        .any(|definition| definition.bodies.contains(&body)));
    for (projection, assumed) in [(&direct, false), (&through_roster, true)] {
        assert_eq!(
            has_loss(projection, F3dLossCode::ComponentBodyOwnerRosterAssumed),
            assumed
        );
        assert!(!has_loss(
            projection,
            F3dLossCode::ComponentBodyOwnerUnresolved
        ));
        assert!(!has_loss(
            projection,
            F3dLossCode::ComponentBodyOwnerFallback
        ));
    }
}

#[test]
fn a_roster_body_that_the_definition_of_its_component_does_not_hold_stays_unresolved() {
    use crate::loss::F3dLossCode;
    const SECOND: &str = "f3d:Second/BulkStream.dat";
    let mut components = two_component_stream(Some(276));
    components.extend(
        two_component_stream(Some(276))
            .into_values()
            .map(|stream| (SECOND.to_owned(), stream)),
    );
    let [first, second] = [super::COMPONENT_BODY, super::ROOT_BODY]
        .map(|body| cadmpeg_ir::ids::BodyId::mint(body).unwrap());
    let bodies = BTreeSet::from([first.clone(), second.clone()]);
    let bindings = [
        super::binding(1000, 194, super::COMPONENT_BODY),
        through_roster(super::binding_in(SECOND, 1000, 194, super::ROOT_BODY), None),
    ];
    let projection = super::super::project_local_components(&super::super::LocalComponentSources {
        hidden_bodies: None,
        scopes: &[],
        occurrences: &[],
        paths: &[],
        components: &components,
        body_bindings: &bindings,
        bodies: Some(&bodies),
        limits: cadmpeg_core::decode::ResourceLimits::default(),
    })
    .unwrap();
    let holders = |body| {
        projection
            .definitions
            .iter()
            .filter(|definition| definition.bodies.contains(body))
            .map(|definition| definition.id.clone())
            .collect::<Vec<_>>()
    };
    let context = super::guid(super::COMPONENT_CONTEXT);
    assert_eq!(
        holders(&first),
        [crate::record_ids::neutral_component_id(&context)]
    );
    assert_eq!(holders(&second).len(), 1);
    assert_ne!(holders(&second), holders(&first));
    assert!(has_loss(
        &projection,
        F3dLossCode::ComponentBodyOwnerUnresolved
    ));
    assert!(!has_loss(
        &projection,
        F3dLossCode::ComponentBodyOwnerRosterAssumed
    ));
}

#[test]
fn owner_placement_prefers_non_superseded_current_pose() {
    let (mut carriers, components) = nested_fixture();
    carriers.pop();
    let mut rows = crate::xref::IDENTITY_ROWS;
    rows[0][3] = 42.0;
    carriers[0].current_pose = Some(cadmpeg_f3d_native::records::xref::XrefCurrentPose {
        carrier_record_index: 900,
        frame_bytes: Vec::new().into(),
        transform: Some(rows.try_into().unwrap()),
        superseded: false,
        last_operation_record_index: None,
    });
    let sources = super::super::LocalComponentSources {
        hidden_bodies: None,
        scopes: &[],
        occurrences: &carriers,
        paths: &[],
        components: &components,
        body_bindings: &[],
        bodies: None,
        limits: cadmpeg_core::decode::ResourceLimits::default(),
    };
    let placed = super::super::owners::placement(&sources, super::STREAM, COMPONENT_ROOT).unwrap();
    assert_eq!(placed.rows()[0][3], 420.0);
}

#[test]
fn owner_placement_keeps_the_stored_placement_of_a_nested_carrier_with_a_current_pose() {
    let (mut carriers, components) = nested_fixture();
    carriers.pop();
    let place = |carriers: &[cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence]| {
        let sources = super::super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[],
            occurrences: carriers,
            paths: &[],
            components: &components,
            body_bindings: &[],
            bodies: None,
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        };
        super::super::owners::placement(&sources, super::STREAM, COMPONENT_ROOT).unwrap()
    };
    let stored = place(&carriers);
    let mut rows = crate::xref::IDENTITY_ROWS;
    rows[0][3] = 42.0;
    carriers[1].current_pose = Some(cadmpeg_f3d_native::records::xref::XrefCurrentPose {
        carrier_record_index: 900,
        frame_bytes: Vec::new().into(),
        transform: Some(rows.try_into().unwrap()),
        superseded: false,
        last_operation_record_index: None,
    });
    assert_eq!(place(&carriers).rows(), stored.rows());
}
