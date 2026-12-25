// SPDX-License-Identifier: Apache-2.0
//! The owner that each consumed body of a head takes, and the losses of the
//! head bodies and body-map pairs that no state holds.

use crate::design::components::HistoryPairOwner;

use super::*;

/// The owner of a history-only pair placed with the current bodies
/// `peers`, in the naming space of `definition`.
fn pair(peers: &[&str], definition: Option<&ProductDefinitionId>) -> HistoryPairOwner {
    HistoryPairOwner {
        peers: peers.iter().map(|name| body(name, None).id).collect(),
        definition: definition.cloned(),
        container_owner: None,
        root_component: None,
    }
}

#[test]
fn a_consumed_body_takes_the_owner_of_its_peers_and_one_with_no_known_owner_is_omitted() {
    let mut design = design(
        &["a", "combine", "c"],
        "c",
        vec![body("1", None), body("2", None)],
    );
    let part = ProductDefinitionId::mint("test:design:definition#part").expect("identity grammar");
    let mut definition = ProductDefinition::new(part.clone(), Storage::Embedded);
    definition.bodies = vec![body("2", None).id];
    design.ir.model.product_definitions.push(definition);
    let current = design
        .ir
        .resolved_current_state(&design.scope.definition, &design.scope.at)
        .expect("the current state");
    let [history] = history_owners(&[design.scope.bodies.clone()], &current)
        .try_into()
        .expect("one history");
    assert_eq!(history, None);
    let mut consumed = Consumed {
        placed: BTreeMap::from([(77, Some(1)), (78, Some(1))]),
        ..Consumed::default()
    };
    consumed.own(
        &BTreeMap::from([(77, pair(&["2"], None)), (78, pair(&["1", "2"], None))]),
        &BTreeSet::from([&part]),
        history.as_ref(),
        &current,
    );
    assert_eq!(consumed.placed, BTreeMap::from([(77, Some(1))]));
    assert_eq!(
        consumed.owners,
        BTreeMap::from([(77, (part.clone(), Rule::Cluster))])
    );
    assert_eq!(consumed.unowned, BTreeSet::from([78]));
    let head = Topology {
        bodies: vec![body("1", None), body("2", None)],
        ..Topology::default()
    };
    let mut stored = read(
        3,
        head.clone(),
        vec![
            (want(2, &[]), Ok(records(head.clone()))),
            (
                want(1, &[77]),
                Ok(records(Topology {
                    bodies: vec![body("1", None), body("2", None), body("tool", None)],
                    ..Topology::default()
                })),
            ),
        ],
    );
    stored.read.head_consumed =
        BTreeMap::from([(77, body("tool", None).id), (78, body("other", None).id)]);
    let [loss] = omitted(
        &design.scope.definition,
        "BREP.x",
        &consumed,
        &stored.read,
        None,
    )
    .try_into()
    .expect("one loss");
    assert_eq!(loss.code, F3dLossCode::HistoryStateBodyOmitted.kind());
    assert!(
        loss.message.contains("f3d:brep:entity#other")
            && !loss.message.contains("f3d:brep:entity#tool"),
        "{}",
        loss.message
    );
    let outcome = run(
        &design,
        vec![
            bound(0, 1, None),
            bound(0, 2, Some(1)),
            bound(0, 3, Some(2)),
        ],
        &[Stored {
            name: "BREP.x",
            states: &[1, 2, 3],
        }],
        &[Ok(stored)],
        &[consumed],
        &no_fidelity(),
    );
    let [combine, a] = outcome.evaluations.as_slice() else {
        panic!("two evaluations: {:#?}", outcome.evaluations);
    };
    assert_eq!(combine.of, after("combine"));
    assert_eq!(a.of, after("a"));
    let delta = content(a).1;
    assert_eq!(delta.records.bodies, [body("tool", None)]);
    assert_eq!(
        delta.owners,
        BTreeMap::from([(body("tool", None).id, Some(part.clone()))])
    );
    let [loss] = outcome.losses.as_slice() else {
        panic!("one loss: {:#?}", outcome.losses);
    };
    assert_eq!(loss.code, F3dLossCode::ComponentBodyOwnerFallback.kind());
    assert!(
        loss.message.contains("f3d:brep:entity#tool") && loss.message.contains(part.as_str()),
        "{}",
        loss.message
    );
}

#[test]
fn a_consumed_body_with_no_current_peer_takes_its_cluster_definition_else_the_history_owner() {
    let mut design = design(&["a", "combine", "c"], "c", vec![body("1", None)]);
    let part = ProductDefinitionId::mint("test:design:definition#part").expect("identity grammar");
    let other =
        ProductDefinitionId::mint("test:design:definition#other").expect("identity grammar");
    let mut definition = ProductDefinition::new(part.clone(), Storage::Embedded);
    definition.bodies = vec![body("1", None).id];
    design.ir.model.product_definitions.push(definition);
    let current = design
        .ir
        .resolved_current_state(&design.scope.definition, &design.scope.at)
        .expect("the current state");
    let [history] = history_owners(&[design.scope.bodies.clone()], &current)
        .try_into()
        .expect("one history");
    assert_eq!(history.as_ref(), Some(&part));
    let mut consumed = Consumed {
        placed: BTreeMap::from([(76, Some(1)), (77, Some(1)), (78, None)]),
        ..Consumed::default()
    };
    consumed.own(
        &BTreeMap::from([
            (76, pair(&["gone"], Some(&other))),
            (77, pair(&[], Some(&part))),
        ]),
        &BTreeSet::from([&other]),
        history.as_ref(),
        &current,
    );
    assert_eq!(
        consumed.owners,
        BTreeMap::from([
            (76, (other.clone(), Rule::Cluster)),
            (77, (part.clone(), Rule::Assumed)),
            (78, (part.clone(), Rule::Assumed)),
        ])
    );
    let mut alone = Consumed {
        placed: BTreeMap::from([(79, None)]),
        ..Consumed::default()
    };
    alone.own(&BTreeMap::new(), &BTreeSet::new(), None, &current);
    assert!(alone.placed.is_empty() && alone.owners.is_empty());
    assert_eq!(alone.unowned, BTreeSet::from([79]));
}

/// A history-only body-map pair of the blob `BREP.x` that states `key`.
fn history_only(key: u64) -> crate::records::bodies::DesignBodyBinding {
    let offset = 1000 * key;
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "id": format!("f3d:Design/BulkStream.dat:design-body-binding#{offset}"),
        "stream": "Design/BulkStream.dat",
        "pair_count": 1,
        "pair_ordinal": 0,
        "asm_body_key": key,
        "asm_body_key_offset": offset,
        "entity_suffix": 300 + key,
        "entity_suffix_offset": offset + 8,
        "blob_name": "BREP.x",
        "blob_name_offset": offset + 32,
        "history_only": true,
        "consumers": [7],
    }))
    .expect("a wire-valid history-only pair")
}

/// The scope's root definition owns the consumed bodies of a root component
/// that the model does not hold, whether the container or the entity cluster
/// names it, also where the current bodies of the history have another owner.
/// A body of a component keeps that component, and one of a component that the
/// model does not hold takes the owner of the current bodies, if any.
#[test]
fn only_the_consumed_bodies_of_the_root_component_take_the_root_definition() {
    let mut design = design(&["a", "tessellate"], "tessellate", Vec::new());
    let id = |name: &str| {
        ProductDefinitionId::mint(format!("test:design:definition#{name}")).expect("identity")
    };
    let part = id("part");
    let root_component = id("root-component");
    let absent = id("absent");
    for held in [&design.scope.definition, &part] {
        let definition = ProductDefinition::new(held.clone(), Storage::Embedded);
        design.ir.model.product_definitions.push(definition);
    }
    let bindings = [1, 2, 3, 4, 5].map(history_only);
    let pairs = [
        (Some(&root_component), None),
        (Some(&part), None),
        (Some(&absent), None),
        (Some(&part), Some(&root_component)),
        (Some(&part), Some(&absent)),
    ]
    .into_iter()
    .zip(&bindings)
    .map(|((definition, container_owner), binding)| {
        let owner = HistoryPairOwner {
            container_owner: container_owner.cloned(),
            root_component: Some(root_component.clone()),
            ..pair(&[], definition)
        };
        (binding.id().clone(), owner)
    })
    .collect::<std::collections::HashMap<_, _>>();
    let root = design.scope.definition.clone();
    let mut stated = BTreeMap::from([
        (1, (root.clone(), Rule::Cluster)),
        (2, (part.clone(), Rule::Cluster)),
        (4, (root, Rule::Container)),
        (5, (part.clone(), Rule::Cluster)),
    ]);
    let alone = consumed_of(&design, &pairs, &bindings, None);
    assert_eq!(alone.owners, stated);
    assert_eq!(alone.unowned, BTreeSet::from([3]));
    stated.insert(3, (part.clone(), Rule::Assumed));
    let beside = consumed_of(&design, &pairs, &bindings, Some(part));
    assert_eq!(beside.owners, stated);
    assert!(beside.unowned.is_empty());
}

/// The consumed bodies of the one history `BREP.x` whose current bodies have
/// the owner `history`.
fn consumed_of(
    design: &Design,
    pairs: &std::collections::HashMap<String, HistoryPairOwner>,
    bindings: &[crate::records::bodies::DesignBodyBinding],
    history: Option<ProductDefinitionId>,
) -> Consumed {
    let current = design
        .ir
        .resolved_current_state(&design.scope.definition, &design.scope.at)
        .expect("the current state");
    let history_blob = History {
        blob: HistoryBlob {
            stream: "BREP.x",
            width: RefWidth::Eight,
            namespace: None,
            history_boundary: 0,
            source: BlobSource::Bytes(&[]),
        },
        name: "BREP.x",
        space: "f3d:brep:".to_owned(),
        states: BTreeMap::new(),
    };
    let shared_ids = crate::design_v11::states::SharedDocumentIds::new(
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
    );
    let consumed = crate::test_support::with_decode_policy(&DecodePolicy::desktop(), |ctx| {
        let reader = Reader {
            pose_gap: &mut None,
            workers: 1,
            projected_ends: 0,
            ctx,
            ir: &design.ir,
            fidelity: &no_fidelity(),
            scope: &design.scope,
            tails: &Tails::new(),
            owned: &crate::design_v11::states::owned::Items::default(),
            unread: &mut BTreeMap::new(),
            pairs,
            bindings,
            body_states: &BTreeSet::new(),
            shared_ids: &shared_ids,
            digests: crate::design_v11::states::DigestCache::default(),
            losses: &mut Vec::new(),
            head_consumed: &mut BTreeMap::new(),
        };
        reader.consumed(
            &[history_blob],
            &[history],
            &std::collections::HashMap::new(),
            &current,
        )
    });
    let [consumed] = consumed.try_into().ok().expect("one history");
    consumed
}

#[test]
fn head_bodies_with_no_owner_and_body_map_pairs_that_no_state_joins_charge_losses() {
    let definition =
        ProductDefinitionId::mint("test:design:definition#root").expect("identity grammar");
    let consumed = Consumed {
        placed: BTreeMap::from([(5, Some(1)), (6, Some(1))]),
        pairs: BTreeMap::from([
            (5, BTreeSet::from(["f3d:design:pair#5".to_owned()])),
            (6, BTreeSet::from(["f3d:design:pair#6".to_owned()])),
        ]),
        ..Consumed::default()
    };
    let mut head = read(3, Topology::default(), Vec::new());
    head.read.head_consumed = BTreeMap::from([(5, body("consumed", None).id)]);
    head.read.head_unnamed = BTreeSet::from([body("loose", None).id]);
    let [unselected] = omitted(
        &definition,
        "BREP.x",
        &consumed,
        &head.read,
        Some(&definition),
    )
    .try_into()
    .expect("one loss");
    assert!(
        !unselected.message.contains("f3d:brep:entity#loose"),
        "{}",
        unselected.message
    );
    let [unnamed, unselected] = omitted(&definition, "BREP.x", &consumed, &head.read, None)
        .try_into()
        .expect("two losses");
    assert_eq!(unnamed.code, F3dLossCode::HistoryStateBodyOmitted.kind());
    assert!(
        unnamed.message.contains("f3d:brep:entity#loose"),
        "{}",
        unnamed.message
    );
    assert_eq!(unselected.code, F3dLossCode::HistoryStateBodyOmitted.kind());
    assert!(
        unselected.message.contains("f3d:design:pair#6")
            && !unselected.message.contains("f3d:design:pair#5"),
        "{}",
        unselected.message
    );
}

#[test]
fn a_head_reads_its_keys_as_ordinals_when_one_pair_of_its_blob_does() {
    let mut consumed = Consumed::default();
    consumed.pair(1, "f3d:a".into(), false);
    assert!(!consumed.ordinal_keys);
    consumed.pair(2, "f3d:b".into(), true);
    consumed.pair(3, "f3d:c".into(), false);
    assert!(consumed.ordinal_keys);
    assert_eq!(consumed.pairs.len(), 3);
}

#[test]
fn a_consumed_body_prefers_its_proven_container_owner_without_a_fallback_loss() {
    let mut design = design(
        &["a", "combine", "c"],
        "c",
        vec![body("1", None), body("2", None)],
    );
    let part = ProductDefinitionId::mint("test:design:definition#part").expect("identity grammar");
    let other =
        ProductDefinitionId::mint("test:design:definition#other").expect("identity grammar");
    let mut definition = ProductDefinition::new(part.clone(), Storage::Embedded);
    definition.bodies = vec![body("2", None).id];
    design.ir.model.product_definitions.push(definition);
    let mut other_def = ProductDefinition::new(other.clone(), Storage::Embedded);
    other_def.bodies = vec![body("1", None).id];
    design.ir.model.product_definitions.push(other_def);
    let current = design
        .ir
        .resolved_current_state(&design.scope.definition, &design.scope.at)
        .expect("the current state");
    let mut consumed = Consumed {
        placed: BTreeMap::from([(77, Some(1))]),
        ..Consumed::default()
    };
    consumed.own(
        &BTreeMap::from([(
            77,
            HistoryPairOwner {
                peers: vec![body("2", None).id].into_iter().collect(),
                definition: Some(part.clone()),
                container_owner: Some(other.clone()),
                root_component: None,
            },
        )]),
        &BTreeSet::from([&part, &other]),
        None,
        &current,
    );
    assert_eq!(
        consumed.owners,
        BTreeMap::from([(77, (other.clone(), Rule::Container))])
    );
    let head = Topology {
        bodies: vec![body("1", None), body("2", None)],
        ..Topology::default()
    };
    let mut stored = read(
        3,
        head.clone(),
        vec![
            (want(2, &[]), Ok(records(head.clone()))),
            (
                want(1, &[77]),
                Ok(records(Topology {
                    bodies: vec![body("1", None), body("2", None), body("tool", None)],
                    ..Topology::default()
                })),
            ),
        ],
    );
    stored.read.head_consumed = BTreeMap::from([(77, body("tool", None).id)]);
    let outcome = run(
        &design,
        vec![
            bound(0, 1, None),
            bound(0, 2, Some(1)),
            bound(0, 3, Some(2)),
        ],
        &[Stored {
            name: "BREP.x",
            states: &[1, 2, 3],
        }],
        &[Ok(stored)],
        &[consumed],
        &no_fidelity(),
    );
    assert!(
        outcome.losses.is_empty(),
        "unexpected losses: {:?}",
        outcome.losses
    );
}
