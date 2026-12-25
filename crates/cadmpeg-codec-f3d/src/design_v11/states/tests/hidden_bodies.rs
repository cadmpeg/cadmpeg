// SPDX-License-Identifier: Apache-2.0
//! Bodies of a history's head that the current geometry omits and that no
//! timeline item consumes.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::StateContent;
use cadmpeg_ir::design::options::NativeOption;

use super::super::{design_null_keys, evaluation_id, omitted, unheld, unresolved_consumers};
use super::*;

fn with_bodies(names: &[&str]) -> Topology {
    Topology {
        bodies: names.iter().map(|name| body(name, None)).collect(),
        ..Topology::default()
    }
}

/// [`run`] of the history `BREP.x`, which stores `x_states` and reads `x`,
/// beside the history `BREP.y`, whose states 1 and 2 hold the point `y` at the
/// place of their state id. The items consume `x_consumed` of `BREP.x`.
fn run_beside_y(
    design: &Design,
    kinds: Vec<Kind>,
    x_states: &'static [i64],
    x: Result<HistoryRead, String>,
    x_consumed: Consumed,
) -> Outcome {
    let in_y = |at| points(vec![point("y", at)]);
    run(
        design,
        kinds,
        &[
            Stored {
                name: "BREP.x",
                states: x_states,
            },
            Stored {
                name: "BREP.y",
                states: &[1, 2],
            },
        ],
        &[
            x,
            Ok(read(
                2,
                in_y(2.0),
                vec![(want(1, &[]), Ok(records(in_y(1.0))))],
            )),
        ],
        &[x_consumed, Consumed::default()],
        &no_fidelity(),
    )
}

#[test]
fn a_body_of_the_head_that_no_body_map_pair_names_is_in_each_state_that_holds_it() {
    let design = design(&["a", "b", "c", "d"], "d", vec![body("1", None)]);
    let mut x = read(
        2,
        with_bodies(&["1"]),
        vec![
            (want(2, &[]), Ok(records(with_bodies(&["1", "hidden"])))),
            (want(1, &[]), Ok(records(with_bodies(&["1"])))),
        ],
    );
    x.read.head_unnamed = BTreeSet::from([body("hidden", None).id]);
    let outcome = run_beside_y(
        &design,
        vec![
            bound(0, 1, None),
            bound(0, 2, Some(1)),
            bound(1, 1, None),
            bound(1, 2, Some(1)),
        ],
        &[1, 2],
        Ok(x),
        Consumed::default(),
    );
    let [c, b, a] = evaluations_after(&outcome, ["c", "b", "a"]);
    assert_eq!(content(c).1.records.bodies, [body("hidden", None)]);
    assert!(content(b).1.records.bodies.is_empty());
    assert!(!content(b)
        .1
        .removed
        .contains(&RecordRef::Body(body("hidden", None).id)));
    assert!(content(a)
        .1
        .removed
        .contains(&RecordRef::Body(body("hidden", None).id)));
    let [loss] = outcome.losses.as_slice() else {
        panic!("one loss: {:#?}", outcome.losses);
    };
    assert_eq!(loss.code, F3dLossCode::HistoryStateOwnerAssumed.kind());
    assert!(
        loss.message.contains("f3d:brep:entity#hidden")
            && loss.message.contains(design.scope.definition.as_str()),
        "{}",
        loss.message
    );
}

#[test]
fn a_consumed_body_that_no_item_consumes_is_in_each_state_that_holds_it() {
    let design = design(&["a", "b", "c"], "c", vec![body("1", None)]);
    let head = Topology {
        bodies: vec![body("1", None)],
        ..Topology::default()
    };
    let with_hidden = Topology {
        bodies: vec![body("1", None), body("hidden", None)],
        ..Topology::default()
    };
    let consumed = Consumed {
        placed: BTreeMap::from([(7, None)]),
        owners: BTreeMap::from([(7, (design.scope.definition.clone(), Rule::Assumed))]),
        ..Consumed::default()
    };
    let mut stored = read(
        3,
        head.clone(),
        vec![
            (want(2, &[]), Ok(records(with_hidden.clone()))),
            (want(1, &[]), Ok(records(head))),
        ],
    );
    stored.read.head_consumed = BTreeMap::from([(7, body("hidden", None).id)]);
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
    let [b, a] = outcome.evaluations.as_slice() else {
        panic!("two evaluations: {:#?}", outcome.evaluations);
    };
    assert_eq!([&b.of, &a.of], [&after("b"), &after("a")]);
    assert_eq!(content(b).1.records.bodies, [body("hidden", None)]);
    assert_eq!(
        content(a).1.removed,
        [RecordRef::Body(body("hidden", None).id)]
    );
    let [loss] = outcome.losses.as_slice() else {
        panic!("one loss: {:#?}", outcome.losses);
    };
    assert_eq!(loss.code, F3dLossCode::HistoryStateOwnerAssumed.kind());
    assert!(
        loss.message.contains("f3d:brep:entity#hidden"),
        "{}",
        loss.message
    );
}

#[test]
fn a_head_state_with_unnamed_bodies_that_is_not_read_keeps_the_current_state_and_charges_a_loss() {
    let definition =
        ProductDefinitionId::mint("test:design:definition#root").expect("identity grammar");
    let mut head = read(
        3,
        Topology::default(),
        vec![(
            want(3, &[]),
            Err("the state work bound is reached".to_owned()),
        )],
    );
    head.read.head_unnamed = BTreeSet::from([body("loose", None).id]);
    let [loss] = omitted(
        &definition,
        "BREP.x",
        &Consumed::default(),
        &head.read,
        Some(&definition),
    )
    .try_into()
    .expect("one loss");
    assert_eq!(loss.code, F3dLossCode::HistoryStateBodyOmitted.kind());
    assert!(
        loss.message.contains("f3d:brep:entity#loose")
            && loss.message.contains("the state work bound is reached"),
        "{}",
        loss.message
    );
}

#[test]
fn a_working_body_charges_one_loss_with_and_without_an_owner() {
    let definition =
        ProductDefinitionId::mint("test:design:definition#root").expect("identity grammar");
    let consumed = Consumed::default();
    let mut head = read(3, Topology::default(), Vec::new());
    let null = BTreeSet::from([body("null", None).id]);
    for (owner, key_lost, code) in [
        (None, false, F3dLossCode::HistoryKernelWorkingBodyOmitted),
        (
            Some(&definition),
            false,
            F3dLossCode::HistoryKernelWorkingBodyOmitted,
        ),
        (None, true, F3dLossCode::HistoryStateBodyOmitted),
        (
            Some(&definition),
            true,
            F3dLossCode::HistoryStateBodyOmitted,
        ),
    ] {
        head.read.head_working = null.iter().filter(|_| !key_lost).cloned().collect();
        head.read.head_key_lost = null.iter().filter(|_| key_lost).cloned().collect();
        let mut losses = omitted(&definition, "BREP.x", &consumed, &head.read, owner);
        losses.extend(unheld(
            &definition,
            "BREP.x",
            &consumed,
            &head.read,
            owner,
            &[],
        ));
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:#?}");
        };
        assert_eq!(loss.code, code.kind());
        assert!(
            loss.message.contains("f3d:brep:entity#null"),
            "{}",
            loss.message
        );
    }
}

/// Whether a null key can be that of a body of the Design in the histories
/// `BREP.x` and `BREP.y`. The state of a Base Feature with the one body
/// entity suffix 50 lies in `BREP.y`, whose body map holds `binding`.
fn null_keys_beside_a_base_feature(binding: Option<(u64, bool)>) -> Vec<bool> {
    let mut design = design(&["a"], "a", Vec::new());
    let suffix = NativeOption::Integer(Dimension::Literal(50));
    design.ir.design.features[0].definition.operation = FeatureOperation::Native {
        kind: CodecName::new(&cadmpeg_ir::codec_id!("f3d"), "Base Feature").expect("a codec name"),
        marker: None,
        native_options: BTreeMap::from([(
            cadmpeg_ir::codec_name!("f3d:body_entity_suffixes"),
            NativeOption::List(vec![suffix]),
        )]),
        source_settings: BTreeMap::new(),
    };
    let feature = feature_id("a");
    let entry = Entry {
        feature: &feature,
        stream: PAIR_STREAM,
        record: 10,
        position: 0,
        stateless: false,
        moves: Moves::No,
        role: Role::Geometry,
        current: false,
        deleted_in: None,
        open: None,
        kind: bound(1, 2, Some(1)),
        state_of: StateOf::Item,
        creates: false,
    };
    let bindings = binding
        .map(|(entity_suffix, ordinal)| {
            let wire = cadmpeg_core::json!({
                "id": format!("{PAIR_STREAM}:design-body-binding#100"),
                "stream": PAIR_STREAM.strip_prefix("f3d:").expect("an F3D stream"),
                "pair_count": 1,
                "pair_ordinal": 0,
                "asm_body_key": 7,
                "asm_body_key_offset": 100,
                "entity_suffix": entity_suffix,
                "entity_suffix_offset": 108,
                "blob_name": "BREP.y",
                "blob_name_offset": 132,
                "history_only": true,
                "selector_ordinal": ordinal,
            });
            cadmpeg_core::serde_erase::json::from_value(wire).expect("a wire-valid pair")
        })
        .into_iter()
        .collect::<Vec<crate::records::bodies::DesignBodyBinding>>();
    design_null_keys(
        &design.ir,
        &bindings,
        crate::ids::document_prefix(PAIR_STREAM),
        &["BREP.x", "BREP.y"],
        &[entry],
    )
}

#[test]
fn a_null_key_can_be_that_of_a_base_feature_result_without_a_pair() {
    assert_eq!(null_keys_beside_a_base_feature(None), [false, true]);
    let other = Some((51, false));
    assert_eq!(null_keys_beside_a_base_feature(other), [false, true]);
    let named = Some((50, false));
    assert_eq!(null_keys_beside_a_base_feature(named), [false, false]);
    let ordinal = Some((50, true));
    assert_eq!(null_keys_beside_a_base_feature(ordinal), [false, true]);
}

#[test]
fn a_hidden_body_that_no_stated_state_holds_charges_a_loss() {
    let definition =
        ProductDefinitionId::mint("test:design:definition#root").expect("identity grammar");
    let consumed = Consumed {
        placed: BTreeMap::from([(5, Some(1)), (7, None), (8, None)]),
        ..Consumed::default()
    };
    let mut head = read(3, Topology::default(), Vec::new());
    head.read.head_consumed = BTreeMap::from([
        (5, body("consumed", None).id),
        (7, body("stated", None).id),
        (8, body("late", None).id),
    ]);
    head.read.head_unnamed = BTreeSet::from([body("loose", None).id]);
    let evaluation = Evaluation {
        id: evaluation_id(STREAM, 10).expect("an evaluation id"),
        scope: definition.clone(),
        configuration: None,
        of: after("a"),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Current(Position::After(Member::Feature(feature_id("a")))),
            delta: StateDelta {
                records: Topology {
                    bodies: vec![body("stated", None)],
                    ..Topology::default()
                },
                ..StateDelta::default()
            },
        }),
        native_ref: None,
    };
    let loss = unheld(
        &definition,
        "BREP.x",
        &consumed,
        &head.read,
        Some(&definition),
        std::slice::from_ref(&evaluation),
    )
    .expect("a loss");
    assert_eq!(loss.code, F3dLossCode::HistoryStateBodyOmitted.kind());
    assert!(
        loss.message.contains("f3d:brep:entity#late")
            && loss.message.contains("f3d:brep:entity#loose")
            && !loss.message.contains("f3d:brep:entity#stated")
            && !loss.message.contains("f3d:brep:entity#consumed"),
        "{}",
        loss.message
    );
    let loss = unheld(
        &definition,
        "BREP.x",
        &consumed,
        &head.read,
        None,
        &[evaluation],
    )
    .expect("a loss");
    assert!(
        !loss.message.contains("f3d:brep:entity#loose"),
        "{}",
        loss.message
    );
}

/// The Design stream of the body map of [`consumed_pair`].
const PAIR_STREAM: &str = "f3d:Design/BulkStream.dat";

/// The scope records `consumers` select the body of a history-only pair, and
/// the timeline holds the records 10 and 11. A body without a known owner is
/// in no state.
#[test]
fn a_consumed_body_whose_scopes_no_item_owns_stays_in_the_states_and_charges_a_loss() {
    const REMOVAL: u64 = 40;
    let mut design = design(&["a", "b"], "b", vec![body("1", None)]);
    for (stream, _) in design.scope.items.values_mut() {
        PAIR_STREAM.clone_into(stream);
    }
    let evaluation = |bodies: Vec<Body>| Evaluation {
        id: evaluation_id(STREAM, 10).expect("an evaluation id"),
        scope: design.scope.definition.clone(),
        configuration: None,
        of: after("a"),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Current(design.scope.at.clone()),
            delta: StateDelta {
                records: Topology {
                    bodies,
                    ..Topology::default()
                },
                ..StateDelta::default()
            },
        }),
        native_ref: None,
    };
    let stating = [evaluation(vec![body("hidden", None)])];
    let silent = [evaluation(Vec::new())];
    for (consumers, owned, evaluations, placed, unlisted_scope, charged) in [
        (&[REMOVAL][..], true, &stating, Some(None), true, true),
        (&[REMOVAL][..], true, &silent, Some(None), true, false),
        (&[REMOVAL][..], false, &silent, None, true, false),
        (
            &[11, REMOVAL][..],
            true,
            &stating,
            Some(Some(1)),
            true,
            false,
        ),
        (&[11][..], true, &stating, Some(Some(1)), false, false),
        (&[][..], true, &stating, Some(None), false, false),
    ] {
        let consumed = consumed_pair(&design, consumers, owned);
        assert_eq!(consumed.placed.get(&7).copied(), placed, "{consumers:?}");
        assert_eq!(consumed.unlisted_scope, unlisted_scope, "{consumers:?}");
        let mut head = read(2, Topology::default(), Vec::new());
        head.read.head_consumed = BTreeMap::from([(7, body("hidden", None).id)]);
        let owner = owned.then_some(&design.scope.definition);
        let omissions = omitted(
            &design.scope.definition,
            "BREP.x",
            &consumed,
            &head.read,
            owner,
        );
        assert_eq!(omissions.is_empty(), owned, "{omissions:#?}");
        let losses = unresolved_consumers(
            &design.scope.definition,
            "BREP.x",
            &consumed,
            &head.read,
            evaluations,
        );
        assert_eq!(losses.len(), usize::from(charged), "{consumers:?}");
        for loss in losses {
            assert_eq!(
                loss.code,
                F3dLossCode::HistoryStateBodyConsumerUnresolved.kind()
            );
            assert_eq!(
                loss.message,
                format!(
                    "scope {}: the states after its timeline items keep the bodies f3d:brep:entity#hidden whose removal has no one known timeline item: the head of BREP.x holds them, and the consuming scopes record 40 of f3d:Design/BulkStream.dat select them.",
                    design.scope.definition
                )
            );
        }
    }
    let scopes = BTreeSet::from([
        (PAIR_STREAM.to_owned(), REMOVAL),
        (PAIR_STREAM.to_owned(), 41),
    ]);
    let consumed = Consumed {
        placed: BTreeMap::from([(7, None), (8, None)]),
        scopes: BTreeMap::from([(7, scopes.clone()), (8, scopes)]),
        ..Consumed::default()
    };
    let mut head = read(2, Topology::default(), Vec::new());
    head.read.head_consumed =
        BTreeMap::from([(7, body("hidden", None).id), (8, body("other", None).id)]);
    let losses = unresolved_consumers(
        &design.scope.definition,
        "BREP.x",
        &consumed,
        &head.read,
        &[evaluation(vec![body("hidden", None), body("other", None)])],
    );
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(
        loss.message,
        format!(
            "scope {}: the states after its timeline items keep the bodies f3d:brep:entity#hidden, f3d:brep:entity#other whose removal has no one known timeline item: the head of BREP.x holds them, and the consuming scopes record 40 of f3d:Design/BulkStream.dat, record 41 of f3d:Design/BulkStream.dat select them.",
            design.scope.definition
        )
    );
}

#[test]
fn a_part_of_an_item_consumes_at_the_item_that_holds_it() {
    let mut design = design(&["a", "b", "c"], "c", vec![body("1", None)]);
    for (stream, _) in design.scope.items.values_mut() {
        PAIR_STREAM.clone_into(stream);
    }
    // The item 11 holds the linked scope 40.
    let parts = std::collections::HashMap::from([((PAIR_STREAM, 40), 11)]);
    for (consumers, placed) in [
        (&[40][..], Some(1)),
        (&[12, 40][..], Some(1)),
        (&[12][..], Some(2)),
        (&[41][..], None),
    ] {
        let consumed = consumed_pair_with(&design, consumers, true, &parts);
        assert_eq!(consumed.placed, BTreeMap::from([(7, placed)]));
        assert_eq!(
            consumed.nodes.first().copied(),
            placed.map(|position| (position, 7, 50))
        );
    }
}

/// [`consumed_pair_with`] of a timeline whose items have no parts.
fn consumed_pair(design: &Design, consumers: &[u64], owned: bool) -> Consumed {
    consumed_pair_with(design, consumers, owned, &std::collections::HashMap::new())
}

/// The consumed bodies of the one history of `design`, whose body map has one
/// history-only pair of key 7 that `consumers` select. The current bodies of
/// the history have one owner where `owned`. `parts` gives the item that holds
/// each linked scope.
fn consumed_pair_with(
    design: &Design,
    consumers: &[u64],
    owned: bool,
    parts: &std::collections::HashMap<(&str, u64), u64>,
) -> Consumed {
    let mut wire = cadmpeg_core::json!({
        "id": format!("{PAIR_STREAM}:design-body-binding#100"),
        "stream": PAIR_STREAM.strip_prefix("f3d:").expect("an F3D stream"),
        "pair_count": 1,
        "pair_ordinal": 0,
        "asm_body_key": 7,
        "asm_body_key_offset": 100,
        "entity_suffix": 50,
        "entity_suffix_offset": 108,
        "blob_name": "BREP.x",
        "blob_name_offset": 132,
        "history_only": true,
    });
    if !consumers.is_empty() {
        wire["consumers"] = cadmpeg_core::json!(consumers);
    }
    let bindings = [cadmpeg_core::serde_erase::json::from_value::<
        crate::records::bodies::DesignBodyBinding,
    >(wire)
    .expect("a wire-valid history-only pair")];
    let current = design
        .ir
        .resolved_current_state(&design.scope.definition, &design.scope.at)
        .expect("the current state");
    let histories = histories(&[Stored {
        name: "BREP.x",
        states: &[1, 2],
    }]);
    let fidelity = no_fidelity();
    let tails = Tails::new();
    let pairs = std::collections::HashMap::new();
    let shared_ids = crate::design_v11::states::SharedDocumentIds::new(
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
    );
    let mut losses = Vec::new();
    let mut head_consumed = BTreeMap::new();
    crate::test_support::with_decode_context(|ctx| {
        let reader = Reader {
            pose_gap: &mut None,
            workers: 1,
            projected_ends: 0,
            ctx,
            ir: &design.ir,
            fidelity: &fidelity,
            scope: &design.scope,
            tails: &tails,
            owned: &crate::design_v11::states::owned::Items::default(),
            unread: &mut BTreeMap::new(),
            pairs: &pairs,
            bindings: &bindings,
            body_states: &BTreeSet::new(),
            shared_ids: &shared_ids,
            digests: crate::design_v11::states::DigestCache::default(),
            losses: &mut losses,
            head_consumed: &mut head_consumed,
        };
        reader
            .consumed(
                &histories,
                &[owned.then(|| design.scope.definition.clone())],
                parts,
                &current,
            )
            .into_iter()
            .next()
            .expect("one history")
    })
}

#[test]
fn an_unread_plain_head_state_leaves_an_earlier_state_and_charges_a_loss_for_its_unnamed_bodies() {
    let design = design(&["a", "b", "c", "d"], "d", vec![body("1", None)]);
    let x = || {
        let mut x = read(
            2,
            Topology {
                bodies: vec![body("1", None)],
                ..Topology::default()
            },
            vec![
                (
                    want(2, &[]),
                    Err("its records do not transfer: test".to_owned()),
                ),
                (want(1, &[]), Ok(records(Topology::default()))),
            ],
        );
        x.read.head_unnamed = BTreeSet::from([body("hidden", None).id]);
        x
    };
    let outcome = run_beside_y(
        &design,
        vec![
            bound(0, 1, None),
            bound(0, 2, Some(1)),
            bound(1, 1, None),
            bound(1, 2, Some(1)),
        ],
        &[1, 2],
        Ok(x()),
        Consumed::default(),
    );
    let [c, _, a] = evaluations_after(&outcome, ["c", "b", "a"]);
    assert!(content(c).1.records.bodies.is_empty());
    assert!(content(a)
        .1
        .removed
        .contains(&RecordRef::Body(body("1", None).id)));
    let [loss] = omitted(
        &design.scope.definition,
        "BREP.x",
        &Consumed::default(),
        &x().read,
        Some(&design.scope.definition),
    )
    .try_into()
    .expect("one loss");
    assert_eq!(loss.code, F3dLossCode::HistoryStateBodyOmitted.kind());
    assert!(
        loss.message.contains("f3d:brep:entity#hidden")
            && loss.message.contains("its records do not transfer: test"),
        "{}",
        loss.message
    );
}

/// The result of `read` on a reader of `design` with `workers` workers, which
/// has no tail, pair, binding or body state and adds its losses to `losses`.
fn with_reader<T>(
    ctx: &DecodeContext<'_>,
    design: &Design,
    workers: usize,
    losses: &mut Vec<LossNote>,
    read: impl FnOnce(&Reader<'_, '_>) -> T,
) -> T {
    let shared_ids = crate::design_v11::states::SharedDocumentIds::new(
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
    );
    read(&Reader {
        pose_gap: &mut None,
        workers,
        projected_ends: 0,
        ctx,
        ir: &design.ir,
        fidelity: &no_fidelity(),
        scope: &design.scope,
        tails: &Tails::new(),
        owned: &crate::design_v11::states::owned::Items::default(),
        unread: &mut BTreeMap::new(),
        pairs: &std::collections::HashMap::new(),
        bindings: &[],
        body_states: &BTreeSet::new(),
        shared_ids: &shared_ids,
        digests: crate::design_v11::states::DigestCache::default(),
        losses,
        head_consumed: &mut BTreeMap::new(),
    })
}

/// The reads of the history `stored`, whose current bodies are `held`,
/// where each of two items wants its head state.
fn head_reads(
    design: &Design,
    stored: &Stored,
    held: BTreeSet<BodyId>,
    consumed: Consumed,
) -> Vec<Result<Walk, String>> {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).expect("a context");
    let histories = histories(std::slice::from_ref(stored));
    let heads = heads(&histories);
    let current = design
        .ir
        .resolved_current_state(&design.scope.definition, &design.scope.at)
        .expect("the current state");
    let head = heads[0].map(|state| want(state, &[]));
    with_reader(&ctx, design, 4, &mut Vec::new(), |reader| {
        reader
            .reads(
                &histories,
                &[held],
                &heads,
                &[consumed],
                &[vec![head.clone()], vec![head]],
                &current,
            )
            .expect("no ceiling")
    })
}

#[test]
fn a_history_whose_items_all_want_its_head_is_read_where_its_current_bodies_have_one_owner() {
    let design = design(&["a", "b", "c"], "c", vec![body("1", None)]);
    let stored = Stored {
        name: "BREP.x",
        states: &[1],
    };
    let reads = head_reads(
        &design,
        &stored,
        design.scope.bodies.clone(),
        Consumed::default(),
    );
    let [owned] = reads.as_slice() else {
        panic!("one read");
    };
    assert_eq!(
        owned.as_ref().err().map(String::as_str),
        Some("the blob has no ASM header")
    );
    let reads = head_reads(&design, &stored, BTreeSet::new(), Consumed::default());
    let [unowned] = reads.as_slice() else {
        panic!("one read");
    };
    assert_eq!(
        unowned.as_ref().err().map(String::as_str),
        Some("its states are not read")
    );
}

/// The head is read for the hidden bodies that no body-map pair names, also
/// where a timeline item owns the scope that selects the consumed body.
#[test]
fn a_history_with_a_body_that_an_unlisted_scope_selects_is_read() {
    let design = design(&["a", "b", "c"], "c", vec![body("1", None)]);
    let stored = Stored {
        name: "BREP.x",
        states: &[1],
    };
    for (unlisted_scope, reason) in [
        (false, "its states are not read"),
        (true, "the blob has no ASM header"),
    ] {
        let consumed = Consumed {
            placed: BTreeMap::from([(7, Some(0))]),
            unlisted_scope,
            ..Consumed::default()
        };
        let reads = head_reads(&design, &stored, BTreeSet::new(), consumed);
        let [read] = reads.as_slice() else {
            panic!("one read");
        };
        assert_eq!(read.as_ref().err().map(String::as_str), Some(reason));
    }
}

#[test]
fn a_hidden_body_of_a_history_whose_items_all_want_its_head_is_in_each_state() {
    let design = design(&["a", "b", "c"], "c", vec![body("1", None)]);
    let mut x = read(
        1,
        with_bodies(&["1"]),
        vec![(want(1, &[]), Ok(records(with_bodies(&["1", "hidden"]))))],
    );
    x.read.head_unnamed = BTreeSet::from([body("hidden", None).id]);
    let outcome = run_beside_y(
        &design,
        vec![bound(0, 1, None), bound(1, 1, None), bound(1, 2, Some(1))],
        &[1],
        Ok(x),
        Consumed::default(),
    );
    let [b, a] = evaluations_after(&outcome, ["b", "a"]);
    assert_eq!(content(b).1.records.bodies, [body("hidden", None)]);
    assert!(!content(a)
        .1
        .removed
        .contains(&RecordRef::Body(body("hidden", None).id)));
    let [loss] = outcome.losses.as_slice() else {
        panic!("one loss: {:#?}", outcome.losses);
    };
    assert_eq!(loss.code, F3dLossCode::HistoryStateOwnerAssumed.kind());
    assert!(
        loss.message.contains("f3d:brep:entity#hidden")
            && loss.message.contains(design.scope.definition.as_str()),
        "{}",
        loss.message
    );
}

#[test]
fn a_history_with_an_unconsumed_body_whose_read_fails_leaves_the_other_states() {
    let design = design(&["a", "b", "c"], "c", vec![body("1", None)]);
    let consumed = Consumed {
        placed: BTreeMap::from([(7, None)]),
        owners: BTreeMap::from([(7, (design.scope.definition.clone(), Rule::Assumed))]),
        ..Consumed::default()
    };
    let outcome = run_beside_y(
        &design,
        vec![bound(0, 1, None), bound(1, 1, None), bound(1, 2, Some(1))],
        &[1],
        Err("its head is not read (a test)".to_owned()),
        consumed,
    );
    let [b, _] = evaluations_after(&outcome, ["b", "a"]);
    assert_eq!(content(b).1.records.points, [point("y", 1.0)]);
}

#[test]
fn parallel_walks_retry_the_same_history_at_the_entity_limit() {
    let design = design(&["a", "b"], "b", Vec::new());
    let current = design
        .ir
        .resolved_current_state(&design.scope.definition, &design.scope.at)
        .unwrap();
    let bytes = crate::test_support::history_stream::DesignScale {
        states: 2,
        bodies: 2,
        faces_per_body: 1,
        updates_per_state: 1,
    }
    .history_smbh();
    let histories = (0..19)
        .map(|_| History {
            blob: HistoryBlob {
                stream: "BREP.x",
                width: RefWidth::Eight,
                namespace: None,
                history_boundary: 0,
                source: BlobSource::Bytes(&bytes),
            },
            name: "BREP.x",
            space: "f3d:brep:".to_owned(),
            states: BTreeMap::new(),
        })
        .collect::<Vec<_>>();
    let count = histories.len();
    let held = vec![BTreeSet::new(); count];
    let consumed = (0..count).map(|_| Consumed::default()).collect::<Vec<_>>();
    let heads = vec![Some(3); count];
    let wants = vec![vec![Some(want(2, &[])); count], vec![None; count]];
    let run = |workers, limit| {
        let mut policy = DecodePolicy::desktop();
        policy.limits.max_entities = limit;
        crate::test_support::with_decode_policy(&policy, |ctx| {
            let outcomes = with_reader(ctx, &design, workers, &mut Vec::new(), |reader| {
                reader
                    .reads(&histories, &held, &heads, &consumed, &wants, &current)
                    .unwrap()
                    .into_iter()
                    .map(|walk| {
                        walk.map(|w| (w.read.head, w.steps.changes.len(), w.steps.stops_at))
                    })
                    .collect::<Vec<_>>()
            });
            assert_eq!(ctx.resource_refusal(), None);
            (outcomes, ctx.usage().entities)
        })
    };
    let full = run(1, u64::MAX);
    assert!(full.1 > 0);
    assert!(full.0.iter().all(Result::is_ok));
    assert_eq!(run(4, u64::MAX), full);
    let short = run(1, full.1 - 1);
    assert_ne!(short, full);
    assert_eq!(run(4, full.1 - 1), short);
}

#[test]
fn parallel_walks_match_serial_when_reach_shrinks_mid_wave() {
    let design = design(&["a", "b"], "b", Vec::new());
    let current = design
        .ir
        .resolved_current_state(&design.scope.definition, &design.scope.at)
        .unwrap();
    let bytes = crate::test_support::history_stream::DesignScale {
        states: 4,
        bodies: 4,
        faces_per_body: 1,
        updates_per_state: 1,
    }
    .history_smbh();
    let histories = (0..12)
        .map(|_| History {
            blob: HistoryBlob {
                stream: "BREP.x",
                width: RefWidth::Eight,
                namespace: None,
                history_boundary: 0,
                source: BlobSource::Bytes(&bytes),
            },
            name: "BREP.x",
            space: "f3d:brep:".to_owned(),
            states: BTreeMap::new(),
        })
        .collect::<Vec<_>>();
    let count = histories.len();
    let held = vec![BTreeSet::new(); count];
    let consumed = (0..count).map(|_| Consumed::default()).collect::<Vec<_>>();
    // History 1 stops at the first want (head mismatch), shrinking `reach` inside the wave.
    let mut heads = vec![Some(5); count];
    heads[1] = Some(999);
    let wants = vec![
        vec![Some(want(4, &[])); count],
        vec![Some(want(3, &[])); count],
    ];
    let run = |workers| {
        let policy = DecodePolicy::desktop();
        crate::test_support::with_decode_policy(&policy, |ctx| {
            with_reader(ctx, &design, workers, &mut Vec::new(), |reader| {
                reader
                    .reads(&histories, &held, &heads, &consumed, &wants, &current)
                    .unwrap()
                    .into_iter()
                    .map(|walk| {
                        walk.map(|w| (w.read.head, w.steps.changes.len(), w.steps.stops_at))
                    })
                    .collect::<Vec<_>>()
            })
        })
    };
    let serial = run(1);
    assert!(serial[0].is_ok());
    assert!(serial[1].is_err());
    for workers in [2, 4, 8] {
        assert_eq!(run(workers), serial);
    }
}

#[test]
fn nested_worker_pool_decodes_light_histories_with_many_states_matching_serial() {
    let bytes = crate::test_support::history_stream::DesignScale {
        states: 12,
        bodies: 12,
        faces_per_body: 1,
        updates_per_state: 1,
    }
    .history_smbh();
    assert!(bytes.len() <= (8 << 20));

    let state_ids: Vec<i64> =
        crate::test_support::with_decode_policy(&DecodePolicy::desktop(), |ctx| {
            let cadmpeg_asm::history::ChainFraming::Framed(chain) =
                cadmpeg_asm::history::frame_history_chain(ctx, &bytes, RefWidth::Eight)
                    .expect("framed chain")
            else {
                panic!("expected framed chain");
            };
            chain
                .views(&bytes)
                .into_iter()
                .map(|s| s.state_id)
                .collect()
        });
    assert!(state_ids.len() >= 10);

    let names: Vec<String> = (0..state_ids.len()).map(|i| format!("f{i}")).collect();
    let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let tip = name_refs.last().copied().unwrap();
    let design = design(&name_refs, tip, Vec::new());
    let current = design
        .ir
        .resolved_current_state(&design.scope.definition, &design.scope.at)
        .unwrap();

    let count = 6_usize;
    let histories = (0..count)
        .map(|i| History {
            blob: HistoryBlob {
                stream: Box::leak(format!("BREP.{i}").into_boxed_str()),
                width: RefWidth::Eight,
                namespace: None,
                history_boundary: 0,
                source: BlobSource::Bytes(&bytes),
            },
            name: "BREP.x",
            space: "f3d:brep:".to_owned(),
            states: BTreeMap::new(),
        })
        .collect::<Vec<_>>();
    let held = vec![BTreeSet::new(); count];
    let consumed = (0..count).map(|_| Consumed::default()).collect::<Vec<_>>();
    let heads = vec![state_ids.first().copied(); count];
    let wants: Vec<Vec<Option<Want>>> = state_ids
        .iter()
        .rev()
        .map(|&sid| vec![Some(want(sid, &[])); count])
        .collect();
    assert!(wants.len() >= 8);

    let run_workers = |workers: usize| {
        let policy = DecodePolicy::desktop();
        crate::test_support::with_decode_policy(&policy, |ctx| {
            let mut losses = Vec::new();
            let walks = with_reader(ctx, &design, workers, &mut losses, |reader| {
                reader
                    .reads(&histories, &held, &heads, &consumed, &wants, &current)
                    .unwrap()
            });
            let summary: Vec<_> = walks
                .into_iter()
                .map(|w| w.map(|w| (w.read.head, w.steps.changes.len(), w.steps.stops_at)))
                .collect();
            (summary, losses, ctx.resource_refusal())
        })
    };

    let serial = run_workers(1);
    assert!(serial.0.iter().all(Result::is_ok));
    assert_eq!(run_workers(16), serial);
}
