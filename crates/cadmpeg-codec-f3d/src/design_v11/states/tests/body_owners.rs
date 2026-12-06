use super::*;

/// The owner of a history-only pair placed with the current bodies
/// `peers`, in the naming space of `definition`.
fn pair(peers: &[&str], definition: Option<&ProductDefinitionId>) -> HistoryPairOwner {
    HistoryPairOwner {
        peers: peers.iter().map(|name| body(name, None).id).collect(),
        definition: definition.cloned(),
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
        placed: BTreeMap::from([(77, 1), (78, 1)]),
        ..Consumed::default()
    };
    consumed.own(
        &BTreeMap::from([(77, pair(&["2"], None)), (78, pair(&["1", "2"], None))]),
        &BTreeSet::from([&part]),
        history.as_ref(),
        &current,
    );
    assert_eq!(consumed.placed, BTreeMap::from([(77, 1)]));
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
    let [loss] = omitted(&design.scope.definition, "BREP.x", &consumed, &stored.read)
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
        placed: BTreeMap::from([(76, 1), (77, 1), (78, 1)]),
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
        placed: BTreeMap::from([(79, 1)]),
        ..Consumed::default()
    };
    alone.own(&BTreeMap::new(), &BTreeSet::new(), None, &current);
    assert!(alone.placed.is_empty() && alone.owners.is_empty());
    assert_eq!(alone.unowned, BTreeSet::from([79]));
}

#[test]
fn head_bodies_and_body_map_pairs_that_no_state_joins_charge_losses() {
    let definition =
        ProductDefinitionId::mint("test:design:definition#root").expect("identity grammar");
    let consumed = Consumed {
        placed: BTreeMap::from([(5, 1), (6, 1)]),
        pairs: BTreeMap::from([
            (5, BTreeSet::from(["f3d:design:pair#5".to_owned()])),
            (6, BTreeSet::from(["f3d:design:pair#6".to_owned()])),
        ]),
        ..Consumed::default()
    };
    let mut head = read(3, Topology::default(), Vec::new());
    head.read.head_consumed = BTreeMap::from([(5, body("consumed", None).id)]);
    head.read.head_unnamed = BTreeSet::from([body("loose", None).id]);
    let [unnamed, unselected] = omitted(&definition, "BREP.x", &consumed, &head.read)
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
fn an_admission_note_of_a_record_that_a_state_states_charges_a_loss_keyed_by_its_evaluation() {
    let design = design(&["a", "b", "c"], "c", Vec::new());
    let note = |name: &str| Note::SpringPcurve {
        curve: point(name, 0.0).id.as_str().to_owned(),
    };
    let state = StateRecords {
        notes: vec![note("own"), note("held")],
        ..records(points(vec![point("own", 1.0), point("held", 2.0)]))
    };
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
        &[Ok(read(
            3,
            points(vec![point("held", 2.0)]),
            vec![
                (want(2, &[]), Ok(state)),
                (want(1, &[]), Ok(records(Topology::default()))),
            ],
        ))],
        &[Consumed::default()],
        &no_fidelity(),
    );
    let [b, _] = outcome.evaluations.as_slice() else {
        panic!("two evaluations: {:#?}", outcome.evaluations);
    };
    let [loss] = outcome.losses.as_slice() else {
        panic!("one loss: {:#?}", outcome.losses);
    };
    assert_eq!(loss.code, F3dLossCode::SpringSupportPcurveUnresolved.kind());
    assert!(
        loss.message
            .contains(&format!("{} {}", b.id, point("own", 0.0).id)),
        "{}",
        loss.message
    );
}

#[test]
fn a_current_body_in_no_history_stays_in_each_earlier_state() {
    let mesh = Body {
        id: BodyId::mint("f3d:mesh:entity#imported").expect("identity grammar"),
        ..body("mesh", None)
    };
    let design = design(&["a", "b"], "b", vec![body("1", None), mesh.clone()]);
    let outcome = run(
        &design,
        vec![bound(0, 1, None), bound(0, 2, Some(1))],
        &[Stored {
            name: "BREP.x",
            states: &[1, 2],
        }],
        &[Ok(read(
            2,
            Topology {
                bodies: vec![body("1", None)],
                ..Topology::default()
            },
            vec![(want(1, &[]), Ok(records(points(vec![point("p", 1.0)]))))],
        ))],
        &[Consumed::default()],
        &no_fidelity(),
    );
    let [a] = outcome.evaluations.as_slice() else {
        panic!("one evaluation: {:#?}", outcome.evaluations);
    };
    let (_, delta) = content(a);
    assert!(delta.removed.contains(&RecordRef::Body(body("1", None).id)));
    assert!(!delta.removed.contains(&RecordRef::Body(mesh.id.clone())));
    assert!(!delta.records.bodies.iter().any(|body| body.id == mesh.id));
}

#[test]
fn a_current_body_in_no_history_is_inherited_by_every_state_with_a_loss() {
    let definition =
        ProductDefinitionId::mint("test:design:definition#root").expect("identity grammar");
    let bodies = [
        body("kept", None).id,
        BodyId::mint("f3d:mesh:entity#imported").expect("identity grammar"),
    ]
    .into_iter()
    .collect::<BTreeSet<_>>();
    let (held, inherited) = held(&bodies, &["f3d:brep:"]);
    assert_eq!(held, vec![BTreeSet::from([body("kept", None).id])]);
    let loss = inherited_bodies(&definition, &inherited).expect("a loss");
    assert_eq!(loss.code, F3dLossCode::HistoryStateBodyInherited.kind());
    assert!(
        loss.message.contains("f3d:mesh:entity#imported")
            && !loss.message.contains("f3d:brep:entity#kept"),
        "{}",
        loss.message
    );
    assert!(inherited_bodies(&definition, &BTreeSet::new()).is_none());
}
