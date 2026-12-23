// SPDX-License-Identifier: Apache-2.0

use super::{
    carrier, external_owner_table, nested_fixture, two_component_stream, BTreeSet,
    DesignComponentOccurrencePlacement, COMPONENT_ROOT, DOCUMENT_ROOT,
};

#[test]
fn a_bound_definition_retains_its_identity_without_an_occurrence() {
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
    let projection = super::super::project_local_components(&sources).unwrap();
    let id = crate::record_ids::neutral_component_id(&super::guid(super::COMPONENT_CONTEXT));
    assert!(projection.occurrences.is_empty());
    assert!(projection.losses.is_empty());
    assert_eq!(projection.definitions.len(), 2);
    let definition = projection
        .definitions
        .iter()
        .find(|definition| definition.id == id)
        .unwrap();
    assert_eq!(definition.source_name.as_deref(), Some("Bracket"));
    assert!(definition.bodies.is_empty());
}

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
    for case in [
        "unique",
        "sourced",
        "ambiguous",
        "two sourced",
        "unreachable",
        "cycle",
    ] {
        let (mut carriers, components) = nested_fixture();
        if !["ambiguous", "two sourced"].contains(&case) {
            let other = carriers.pop().unwrap();
            if case == "sourced" {
                let source = std::num::NonZeroU64::new(90).unwrap();
                carriers.push(other.with_source_record(source).unwrap());
            }
        }
        if case == "unreachable" {
            carriers[0].owner_entity = 999;
        }
        if case == "cycle" {
            carriers[0].owner_entity = COMPONENT_ROOT;
        }
        if case == "two sourced" {
            // Without the frame that states no source, none of them is taken.
            carriers = carriers
                .into_iter()
                .map(|carrier| {
                    let source = std::num::NonZeroU64::new(90).unwrap();
                    carrier.with_source_record(source).unwrap()
                })
                .collect();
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
        if ["unique", "sourced"].contains(&case) {
            if case == "sourced" {
                let [loss] = projection.losses.as_slice() else {
                    panic!("one loss: {:?}", projection.losses);
                };
                assert_eq!(
                    loss.code,
                    crate::loss::F3dLossCode::LocalOccurrenceCarrierAssumed.kind()
                );
                assert!(loss
                    .message
                    .contains(&format!("to be local occurrence {};", carriers[1].id)));
                assert!(loss.message.ends_with(&format!(": {}.", carriers[2].id)));
            } else {
                assert!(projection.losses.is_empty());
            }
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
    // The stored placement is at 20 mm, a chain of the placement alone at 60 mm.
    for (owner, chains, alone, x, losses) in [
        (Some(999), 1, false, 40.0, vec![unresolved(), current()]),
        (Some(999), 0, true, 60.0, vec![unresolved(), current()]),
        // The stated owner excludes the chain of the placement alone.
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
        // The root component holds the occurrence: a chain with owners is
        // superseded.
        (Some(DOCUMENT_ROOT), 1, false, 20.0, Vec::new()),
        (Some(DOCUMENT_ROOT), 1, true, 60.0, vec![current()]),
    ] {
        let mut table = external_owner_table(owner.unwrap_or(DOCUMENT_ROOT));
        let reference = &mut table.references[0];
        reference.owned_poses = [chain(700, 4.0), chain(701, 5.0)][..chains].to_vec();
        reference.current_pose = alone.then(|| crate::records::xref::XrefCurrentPose {
            carrier_record_index: 98,
            frame_bytes: Vec::new().into(),
            transform: Some(rows(6.0).try_into().unwrap()),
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

#[test]
fn an_unbound_fallback_body_has_a_stored_frame_definition() {
    let components = std::collections::BTreeMap::from([(
        super::STREAM.to_owned(),
        crate::design::decode::components::StreamComponents::default(),
    )]);
    let body = cadmpeg_ir::ids::BodyId::mint(super::COMPONENT_BODY).unwrap();
    let bodies = BTreeSet::from([body.clone()]);
    let mut binding = super::binding(1000, 900, super::COMPONENT_BODY);
    binding.component_owner = None;
    let bindings = [binding];
    let sources = super::super::LocalComponentSources {
        hidden_bodies: None,
        scopes: &[],
        occurrences: &[],
        paths: &[],
        components: &components,
        body_bindings: &bindings,
        bodies: Some(&bodies),
        limits: cadmpeg_core::decode::ResourceLimits::default(),
    };
    let projection = super::super::project_local_components(&sources).unwrap();
    assert!(projection.occurrences.is_empty());
    assert_eq!(projection.definitions.len(), 1);
    assert_eq!(projection.definitions[0].bodies, [body]);
    assert!(projection
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::F3dLossCode::ComponentBodyOwnerFallback.kind()));
}

/// A history-only body-map pair at `offset` whose body has the entity suffix
/// `suffix`, as the wire form states one: no body and no owner.
fn history_only(offset: u64, suffix: u64) -> crate::records::bodies::DesignBodyBinding {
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
        }
    );
    assert_eq!(pair(5000), super::super::HistoryPairOwner::default());
}

/// A fallback-owned body and an owned body of the same ASM stream, with the
/// cluster component placed by `placement` below the root.
fn fallback_beside_owned_body(
    placement: DesignComponentOccurrencePlacement,
    owned_binding: crate::records::bodies::DesignBodyBinding,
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
    // The root occurrence and the carrier: no occurrence is minted for the body.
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
fn candidate_owners_at_different_poses_keep_the_stored_frame_placement() {
    use crate::loss::F3dLossCode;
    let mut transform = super::super::IDENTITY;
    transform[0][3] = 20.0;
    let projection = fallback_beside_owned_body(
        super::placed(1, transform),
        super::binding(2000, 901, super::ROOT_BODY),
    );
    assert_eq!(projection.occurrences.len(), 3);
    assert!(has_loss(&projection, F3dLossCode::StoredFrameOccurrence));
    assert!(has_loss(
        &projection,
        F3dLossCode::ComponentBodyOwnerFallback
    ));
    assert!(!has_loss(
        &projection,
        F3dLossCode::ComponentBodyOwnerPlacementAgreed
    ));
}

#[test]
fn attach_history_container_owners_resolves_single_and_multi_component_streams() {
    use cadmpeg_ir::products::{ProductDefinition, Storage};
    use std::collections::BTreeMap;

    let components = two_component_stream(Some(276));
    let comp_id = crate::record_ids::neutral_component_id(&super::guid(super::COMPONENT_CONTEXT));
    let root_id = crate::record_ids::neutral_component_id(&super::guid(super::ROOT_CONTEXT));
    let history_only = |offset: u64, suffix: u64| {
        cadmpeg_core::serde_erase::json::from_value::<crate::records::bodies::DesignBodyBinding>(
            cadmpeg_core::json!({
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
            }),
        )
        .unwrap()
    };
    let back = BTreeMap::from([
        ((super::STREAM.to_owned(), COMPONENT_ROOT + 10), 159_u64),
        // Lookup by component_record_index (root.root_entity) when roots is
        // keyed by a separate naming-space frame entity.
        (
            (super::STREAM.to_owned(), COMPONENT_ROOT + 15),
            COMPONENT_ROOT,
        ),
        // Unmapped component record in a multi-component stream must stay None.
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

    // Single-component archive with no naming-space entry resolves to document root.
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

    // Stream with no bound naming space in a single-component archive also
    // resolves to document root when `definitions` is empty (pre-finalize).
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

#[test]
fn a_cycle_cuts_the_link_of_a_sourced_frame_before_any_other_link() {
    const EMPTY: (u64, u64) = (100, 101);
    let mut components = two_component_stream(Some(276));
    components.get_mut(super::STREAM).unwrap().roots.insert(
        EMPTY.0,
        crate::design::decode::components::ComponentDefinition {
            root_entity: EMPTY.1,
            context_uuid: super::guid("00000000-0000-4000-8000-000000000010"),
            name: None,
        },
    );
    let link = |record: u64, component: u64, owner: u64, sourced: bool| {
        let mut link = carrier(
            record,
            &format!("00000000-0000-4000-8000-{record:012}"),
            DesignComponentOccurrencePlacement::Base,
            owner,
        );
        link.component_record_index = component;
        if sourced {
            link = link
                .with_source_record(std::num::NonZeroU64::new(90).unwrap())
                .unwrap();
        }
        link
    };
    let placed = |carriers: &[_]| {
        let projection = super::project_carriers(carriers, &components, &[super::COMPONENT_BODY]);
        let cycle = crate::loss::F3dLossCode::LocalOccurrenceOwnerCycle.kind();
        (
            projection
                .occurrences
                .iter()
                .filter_map(|occurrence| occurrence.native_ref.as_ref())
                .filter_map(|id| id.as_str().rsplit('#').next()?.parse::<u64>().ok())
                .collect::<BTreeSet<_>>(),
            [
                cycle,
                crate::loss::F3dLossCode::LocalOccurrenceCarrierAssumed.kind(),
            ]
            .map(|code| projection.losses.iter().any(|loss| loss.code == code)),
        )
    };
    let bracket = link(400, 159, DOCUMENT_ROOT, false);
    // The walk starts at the bracket, so the sourced link leads it to the
    // document and then back through the plain link.
    let back = link(401, 276, COMPONENT_ROOT, true);
    let outside = link(402, EMPTY.0, DOCUMENT_ROOT, true);
    assert_eq!(
        placed(&[bracket.clone(), back, outside]),
        (BTreeSet::from([400, 402]), [true, true])
    );
    // A cycle of three links.
    let nested = link(403, EMPTY.0, COMPONENT_ROOT, true);
    let closing = link(404, 276, EMPTY.1, false);
    assert_eq!(
        placed(&[bracket.clone(), nested, closing]),
        (BTreeSet::from([400]), [true, true])
    );
    // A cycle of plain links is cut where it is cut without the sourced link,
    // which leads a walk from the first component into the cycle elsewhere.
    let closing = link(405, 276, COMPONENT_ROOT, false);
    let beside = link(406, 276, EMPTY.1, true);
    let alone = placed(&[bracket.clone(), closing.clone()]);
    assert_eq!(alone, (BTreeSet::new(), [true, false]));
    assert_eq!(placed(&[bracket.clone(), closing, beside]), alone);
    // The cut of a plain cycle also opens the cycle of a sourced link beside it.
    let closing = link(405, 276, COMPONENT_ROOT, false);
    let beside = link(401, 276, COMPONENT_ROOT, true);
    let project = |carriers: &[_]| {
        let cycle = crate::loss::F3dLossCode::LocalOccurrenceOwnerCycle.kind();
        super::project_carriers(carriers, &components, &[super::COMPONENT_BODY])
            .losses
            .into_iter()
            .filter(|loss| loss.code == cycle)
            .map(|loss| loss.message)
            .collect::<Vec<_>>()
    };
    let alone = project(&[bracket.clone(), closing.clone()]);
    assert_eq!(project(&[bracket.clone(), closing, beside]), alone);
    // Links without a cycle stay.
    let nested = link(403, EMPTY.0, COMPONENT_ROOT, true);
    assert_eq!(
        placed(&[bracket, nested]),
        (BTreeSet::from([400, 403]), [false, false])
    );
}

/// `binding` with its component definition, or `component`, named by a roster.
fn through_roster(
    mut binding: crate::records::bodies::DesignBodyBinding,
    component: Option<u64>,
) -> crate::records::bodies::DesignBodyBinding {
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
    binding.component_owner = Some(crate::records::body_ownership::BodyOwnership {
        container_record_index: 900,
        byte_offset: 0,
        byte_end: 26,
        body_count: 1,
        body_ordinal: 0,
        references: crate::records::body_ownership::BodyOwnershipReferences::LocalSingle {
            body: reference(body),
            owner: reference(950),
        },
        roster: Some(crate::records::body_ownership::roster::OwnerRoster {
            record_index: 960,
            owner: reference(950),
            component: reference(component),
        }),
    });
    binding
}

#[test]
fn a_body_whose_roster_component_has_no_definition_stays_in_the_stored_frame_group() {
    use crate::loss::F3dLossCode;
    let components = two_component_stream(Some(276));
    let body = cadmpeg_ir::ids::BodyId::mint(super::COMPONENT_BODY).unwrap();
    let bodies = BTreeSet::from([body.clone()]);
    let binding = through_roster(super::binding(1000, 194, super::COMPONENT_BODY), Some(9999));
    let projection = super::super::project_local_components(&super::super::LocalComponentSources {
        hidden_bodies: None,
        scopes: &[],
        occurrences: &[],
        paths: &[],
        components: &components,
        body_bindings: &[binding],
        bodies: Some(&bodies),
        limits: cadmpeg_core::decode::ResourceLimits::default(),
    })
    .unwrap();
    let holders = projection
        .definitions
        .iter()
        .filter(|definition| definition.bodies.contains(&body))
        .map(|definition| definition.id.as_str().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        holders,
        [format!("{}:product-definition#stored-frame", super::STREAM)]
    );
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
fn a_roster_owner_in_a_stream_without_a_naming_space_stays_unresolved() {
    use crate::loss::F3dLossCode;
    let bodies = BTreeSet::from([cadmpeg_ir::ids::BodyId::mint(super::COMPONENT_BODY).unwrap()]);
    let binding = through_roster(super::binding(1000, 194, super::COMPONENT_BODY), None);
    let projection = super::super::project_local_components(&super::super::LocalComponentSources {
        hidden_bodies: None,
        scopes: &[],
        occurrences: &[],
        paths: &[],
        components: &std::collections::BTreeMap::new(),
        body_bindings: &[binding],
        bodies: Some(&bodies),
        limits: cadmpeg_core::decode::ResourceLimits::default(),
    })
    .unwrap();
    assert!(projection.definitions.is_empty());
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
fn a_roster_component_with_the_only_naming_space_owns_its_body_as_a_direct_owner_does() {
    use crate::loss::F3dLossCode;
    let direct = super::binding(1000, 194, super::COMPONENT_BODY);
    let component = direct
        .component_owner
        .as_ref()
        .and_then(|owner| owner.component_for(194))
        .unwrap();
    let mut components = two_component_stream(Some(276));
    let roots = &mut components.get_mut(super::STREAM).unwrap().roots;
    roots.retain(|record, _| *record == component);
    assert_eq!(roots.len(), 1);
    let bodies = BTreeSet::from([cadmpeg_ir::ids::BodyId::mint(super::COMPONENT_BODY).unwrap()]);
    let project = |binding: crate::records::bodies::DesignBodyBinding| {
        super::super::project_local_components(&super::super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[],
            occurrences: &[],
            paths: &[],
            components: &components,
            body_bindings: &[binding],
            bodies: Some(&bodies),
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        })
        .unwrap()
    };
    let assumed = project(through_roster(direct.clone(), None));
    assert_eq!(assumed.definitions, project(direct).definitions);
    assert!(has_loss(
        &assumed,
        F3dLossCode::ComponentBodyOwnerRosterAssumed
    ));
    assert!(!has_loss(
        &assumed,
        F3dLossCode::ComponentBodyOwnerUnresolved
    ));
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
    let mut transform = super::super::IDENTITY;
    transform[0][3] = 20.0;
    let carriers = [carrier(
        100,
        "00000000-0000-4000-8000-000000000001",
        super::placed(1, transform),
        DOCUMENT_ROOT,
    )];
    let project = |binding: crate::records::bodies::DesignBodyBinding| {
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
fn a_roster_component_that_a_derived_occurrence_defines_by_its_record_owns_its_body() {
    use crate::loss::F3dLossCode;
    let mut scope = crate::records::feature::scope::DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#385",
        crate::records::feature::scope::DesignFeatureKind::DerivedInstance,
        385,
    );
    let native_occurrence = carrier(
        382,
        "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
        super::placed(1, super::super::IDENTITY),
        0,
    );
    if let crate::records::feature::scope::DesignScopePayloadMut::DerivedInstance(slot) =
        scope.payload_mut()
    {
        *slot = Some(super::derived_construction(
            &native_occurrence,
            383,
            385,
            super::super::IDENTITY,
        ));
    }
    let record = native_occurrence.component_record_index;
    let body = cadmpeg_ir::ids::BodyId::mint(super::COMPONENT_BODY).unwrap();
    let bodies = BTreeSet::from([body.clone()]);
    let binding = through_roster(
        super::binding(1000, 194, super::COMPONENT_BODY),
        Some(record),
    );
    let components = std::collections::BTreeMap::new();
    let projection = super::super::project_local_components(&super::super::LocalComponentSources {
        hidden_bodies: None,
        scopes: &[scope],
        occurrences: &[],
        paths: &[],
        components: &components,
        body_bindings: &[binding],
        bodies: Some(&bodies),
        limits: cadmpeg_core::decode::ResourceLimits::default(),
    })
    .unwrap();
    let definition = crate::ids::neutral_component_record_id(super::STREAM, record);
    assert!(projection
        .definitions
        .iter()
        .any(|row| row.id == definition && row.bodies.contains(&body)));
    assert!(has_loss(
        &projection,
        F3dLossCode::ComponentBodyOwnerRosterAssumed
    ));
    assert!(!has_loss(
        &projection,
        F3dLossCode::ComponentBodyOwnerUnresolved
    ));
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
