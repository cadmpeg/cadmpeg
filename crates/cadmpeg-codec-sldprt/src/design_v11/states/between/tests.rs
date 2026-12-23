// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::design::evaluation::{EvaluationStatus, HeldState, StateBase};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::NameEntry;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::{BodyId, Identity, ProductDefinitionId};
use cadmpeg_parasolid::deltas::replay::MainLine;
use cadmpeg_parasolid::records::node_type::{GROUP, POINT};
use cadmpeg_parasolid::records::{DeltasRecords, PrimaryRecords};
use cadmpeg_parasolid::test_support::replay::{partition, DeltasStream, Mark, TestNode};

use super::join::{FeatureIndex, Joined};
use super::{evaluation_id, Between, End, Held, Read, Reader, Unread};
use crate::design_v11::names::{Names, Persistent};
use crate::records::{FeatureHistory, FeatureSource};
use crate::rollback::{MarkChain, MarkRecord};

const C: Mark = Mark {
    xmt: 100,
    preceding: 101,
    identifier: 9,
};
const B: Mark = Mark {
    xmt: 101,
    preceding: 102,
    identifier: 6,
};
const A: Mark = Mark {
    xmt: 102,
    preceding: 1,
    identifier: 3,
};

/// The state at the current mark C, which the main line C, B, A replays
/// back from.
fn current() -> [TestNode; 3] {
    [
        TestNode::point(10, 11, 3),
        TestNode::point(11, 1, 1),
        TestNode::group(12, 1),
    ]
}

/// The main line from C back to the initial mark A.
fn main_line() -> Vec<u8> {
    DeltasStream::new(C)
        .delta(
            &[TestNode::point(13, 1, 7)],
            &[(11, POINT)],
            &[TestNode::point(10, 1, 1)],
        )
        .marks(&[B])
        .delta(&[], &[(10, POINT), (12, GROUP), (13, POINT)], &[])
        .marks(&[A])
        .terminator()
        .finish()
}

/// The main line from C back to B, whose step removes a node the state does
/// not hold.
fn refused_line() -> Vec<u8> {
    DeltasStream::new(C)
        .delta(&[], &[(14, POINT)], &[])
        .marks(&[Mark { preceding: 1, ..B }])
        .terminator()
        .finish()
}

/// The timeline Boss, Cut, Fillet: three features that change the state.
fn timeline_features() -> Vec<Feature> {
    ["Boss", "Cut", "Fillet"]
        .into_iter()
        .map(|name| Feature {
            unstated: None,
            id: FeatureId::mint(format!("sldprt:model:feature#{name}")).unwrap(),
            name: Some(name.to_owned()),
            suppressed: None,
            definition: FeatureDefinition {
                operation: FeatureOperation::unresolved(OperationFamily::Extrude),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: cadmpeg_ir::native::native_record_id(format!(
                "sldprt:history:feature#{name}"
            )),
        })
        .collect()
}

/// The history records of Boss, Cut and Fillet, with the object ids 100,
/// 101 and 102. The record of the feature at `imported` is an imported body.
fn history(imported: Option<usize>) -> FeatureHistory {
    FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::default(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: ["Boss", "Cut", "Fillet"]
            .into_iter()
            .zip(100..)
            .enumerate()
            .map(|(index, (name, object))| crate::records::Feature {
                id: format!("sldprt:history:feature#{name}"),
                parent: "history".into(),
                xml_tag: "Extrusion".into(),
                tree_parent: None,
                source_id: FeatureSource::from_value(object),
                ordinal: u32::try_from(index).unwrap(),
                name: name.into(),
                kind: "BossExtrude".into(),
                input_class: Some(
                    if imported == Some(index) {
                        crate::design_v11::operation::BASE_BODY_CLASS
                    } else {
                        "moExtrusion_c"
                    }
                    .into(),
                ),
                suppressed: false,
                parameters: BTreeMap::default(),
                dimension_properties: BTreeMap::default(),
                properties: BTreeMap::default(),
                text: None,
                content: Vec::new(),
            })
            .collect(),
    }
}

/// The serialized names of Boss, Cut and Fillet, each before its mark
/// record.
const NAMES: [(u64, u32); 3] = [(10, 100), (20, 101), (30, 102)];

/// The mark records of Boss at A, Cut at B and Fillet at the current mark C.
fn records() -> Vec<MarkRecord> {
    [(15, A), (25, B), (35, C)]
        .into_iter()
        .map(|(at, mark)| MarkRecord {
            at,
            mark: mark.identifier,
            valid: true,
        })
        .collect()
}

/// The table that names the one body `body` of a state.
fn named(body: &str) -> BTreeMap<EntityRef, NameEntry> {
    BTreeMap::from([(
        EntityRef::Body(BodyId::mint(format!("sldprt:brep:body#{body}")).unwrap()),
        NameEntry {
            name: None,
            native: None,
        },
    )])
}

fn with_context<T>(limit: u64, f: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_state_chain_depth = limit;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    f(&ctx)
}

fn definition() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

fn after(feature: &Feature) -> Position {
    Position::After(Member::Feature(feature.id.clone()))
}

/// The states the replay of `stream` states for `wanted`, and the features
/// whose state it decodes, in order. The current state is after Fillet and
/// names the body `fillet`; the state after feature `k` names the body `k`.
fn replayed(
    stream: &[u8],
    features: &[Feature],
    wanted: &mut Joined,
    limit: u64,
) -> (Between, Vec<u32>, Vec<cadmpeg_ir::report::loss::LossNote>) {
    replayed_on(stream, features, wanted, limit, 1)
}

/// What [`replayed`] gives, with the states read on `workers` threads.
fn replayed_on(
    stream: &[u8],
    features: &[Feature],
    wanted: &mut Joined,
    limit: u64,
    workers: usize,
) -> (Between, Vec<u32>, Vec<cadmpeg_ir::report::loss::LossNote>) {
    try_replayed_on(stream, features, wanted, limit, workers).unwrap()
}

fn try_replayed_on(
    stream: &[u8],
    features: &[Feature],
    wanted: &mut Joined,
    limit: u64,
    workers: usize,
) -> Result<(Between, Vec<u32>, Vec<cadmpeg_ir::report::loss::LossNote>), CodecError> {
    with_context(limit, |ctx| {
        let by_record = HashMap::new();
        let names = Names::new(
            Persistent {
                faces: &[],
                wrapped: &[],
                bodies: &[],
            },
            &[],
            &by_record,
        );
        let definition = definition();
        let reader = Reader {
            ctx,
            workers,
            names: &names,
            definition: &definition,
            features,
            solves: &cadmpeg_parasolid::xt::emitted::replay_solves::ReplaySolves::default(),
            caps: None,
            corner_breaks: &BTreeMap::new(),
        };
        let at = after(&features[2]);
        let latest = named("fillet");
        let geometry = Topology::default();
        let end = End {
            configuration: None,
            base: StateBase::Current(at),
            status: EvaluationStatus::Current,
            held: Held::Current {
                geometry: &geometry,
                names: &latest,
                bodies: &[],
            },
        };
        let records = DeltasRecords::read(stream).unwrap();
        let line = MainLine::read(&records).unwrap();
        let primary_bytes = partition(&current());
        let primary = PrimaryRecords::read(&primary_bytes).unwrap().unwrap();
        let read_marks = Mutex::new(Vec::new());
        let read = |_: &DecodeContext<'_>,
                    transmit: PrimaryRecords<'_>,
                    mark: u32,
                    _: &super::Prefix|
         -> Result<Result<Read, String>, CodecError> {
            assert!(transmit.is_terminated());
            read_marks.lock().unwrap().push(mark);
            Ok(Ok(Read {
                held: HeldState {
                    records: Topology::default(),
                    names: named(&mark.to_string()),
                },
                faces: Vec::new(),
                annotations: Annotations::default(),
                losses: vec![cadmpeg_ir::unknown::part::GivenUpRecord::new(
                    Identity::new("sldprt:brep:edge#4").unwrap(),
                    cadmpeg_ir::unknown::part::Cause::Undecoded,
                    "unread edge use",
                )
                .loss()],
            }))
        };
        let mut between = Between::default();
        let mut losses = Vec::new();
        let mut output = super::Output {
            between: &mut between,
            losses: &mut losses,
        };
        reader.replay(&end, &line, &primary, wanted, read, &mut output)?;
        Ok((between, read_marks.into_inner().unwrap(), losses))
    })
}

fn joined(features: &[Feature], histories: &[FeatureHistory], records: &[MarkRecord]) -> Joined {
    FeatureIndex::new(features, histories).join_objects(
        &MarkChain {
            current: C.identifier,
            main: vec![C.identifier, B.identifier, A.identifier],
        },
        records,
        NAMES,
    )
}

#[test]
fn a_configuration_selects_which_features_hold_states() {
    let features = timeline_features();
    let histories = [history(None)];
    let chain = MarkChain {
        current: C.identifier,
        main: vec![C.identifier, B.identifier, A.identifier],
    };
    let suppressed = FeatureIndex::new(&features, &histories)
        .with_stateless(vec![false, true, false])
        .join_objects(&chain, &records(), NAMES);
    assert!(suppressed.states.values().all(|id| id != &features[1].id));
    let active = FeatureIndex::new(&features, &histories)
        .with_stateless(vec![false, false, false])
        .join_objects(&chain, &records(), NAMES);
    assert_eq!(active.states.get(&B.identifier), Some(&features[1].id));
}

fn state_at(mark: u32, feature: &Feature) -> (u32, FeatureId) {
    (mark, feature.id.clone())
}

#[test]
fn each_earlier_feature_has_its_stored_state_based_on_the_next_later_state() {
    let features = timeline_features();
    let histories = [history(None)];
    let mut wanted = joined(&features, &histories, &records());
    assert_eq!(
        wanted.states,
        BTreeMap::from([state_at(6, &features[1]), state_at(3, &features[0])])
    );
    let (between, read, losses) = replayed(&main_line(), &features, &mut wanted, 10);
    assert_eq!(read, [6, 3]);
    assert_eq!(wanted.unread, Unread::default());
    assert!(wanted.unread.note(None).is_none());
    let cut = evaluation_id(None, &features[1].id);
    let [after_cut, after_boss] = between.evaluations.as_slice() else {
        panic!("two evaluations: {:#?}", between.evaluations);
    };
    assert_eq!(after_cut.id, cut);
    assert_eq!(after_cut.of, Evaluated::State(after(&features[1])));
    assert_eq!(after_cut.status, EvaluationStatus::Current);
    let content = after_cut.content.as_ref().unwrap();
    assert_eq!(content.base, StateBase::Current(after(&features[2])));
    let mut names = named("6")
        .into_iter()
        .map(|(entity, entry)| (entity, Some(entry)))
        .collect::<BTreeMap<_, _>>();
    names.extend(named("fillet").into_keys().map(|entity| (entity, None)));
    assert_eq!(content.delta.names, names);
    assert_eq!(after_boss.id, evaluation_id(None, &features[0].id));
    assert_eq!(after_boss.of, Evaluated::State(after(&features[0])));
    assert_eq!(
        after_boss.content.as_ref().unwrap().base,
        StateBase::Evaluation(cut)
    );
    assert_eq!(losses.len(), 2);
    assert!(losses[0].message.contains(after_cut.id.as_str()));
    assert!(losses[1].message.contains(after_boss.id.as_str()));
    let key = Identity::from(after_cut.id.clone()).key();
    assert!(losses[0]
        .message
        .contains(&format!("sldprt:brep:edge#4@state/{key}")));
}

#[test]
fn a_feature_without_a_main_line_mark_record_has_no_state_and_no_loss() {
    let features = timeline_features();
    let histories = [history(None)];
    let mut records = records();
    records[1].mark = 77;
    let mut wanted = joined(&features, &histories, &records);
    assert_eq!(wanted.states, BTreeMap::from([state_at(3, &features[0])]));
    let (between, read, _) = replayed(&main_line(), &features, &mut wanted, 10);
    assert_eq!(read, [3]);
    let [after_boss] = between.evaluations.as_slice() else {
        panic!("one evaluation: {:#?}", between.evaluations);
    };
    assert_eq!(after_boss.of, Evaluated::State(after(&features[0])));
    assert_eq!(
        after_boss.content.as_ref().unwrap().base,
        StateBase::Current(after(&features[2]))
    );
    assert!(wanted.unread.note(None).is_none());
}

#[test]
fn an_absent_record_does_not_assign_a_feature_to_a_mark() {
    let features = timeline_features();
    let histories = [history(None)];
    let mut records = records();
    records.remove(1);
    let wanted = joined(&features, &histories, &records);
    assert_eq!(wanted.states, BTreeMap::from([state_at(3, &features[0])]));
    assert_eq!(wanted.unread, Unread::default());
}

#[test]
fn an_unjoined_current_mark_is_already_read() {
    let features = timeline_features();
    let mut histories = [history(None)];
    histories[0].features[2].source_id = FeatureSource::from_value(103);
    let wanted = joined(&features, &histories, &records());
    assert_eq!(
        wanted.states,
        BTreeMap::from([state_at(6, &features[1]), state_at(3, &features[0])])
    );
    assert_eq!(wanted.unread, Unread::default());
}

#[test]
fn a_shared_mark_states_the_result_after_its_last_feature() {
    let features = timeline_features();
    let histories = [history(None)];
    let mut records = records();
    records[0].mark = B.identifier;
    let wanted = joined(&features, &histories, &records);
    assert_eq!(wanted.states, BTreeMap::from([state_at(6, &features[1])]));
    assert_eq!(wanted.unread, Unread::default());
}

#[test]
fn a_record_can_join_the_only_earlier_mark_of_a_partition() {
    let features = timeline_features();
    let histories = [history(None)];
    let joined = FeatureIndex::new(&features, &histories).join_objects(
        &MarkChain {
            current: C.identifier,
            main: vec![C.identifier, B.identifier],
        },
        &records()[1..],
        NAMES,
    );
    assert_eq!(
        joined.states,
        BTreeMap::from([state_at(B.identifier, &features[1])])
    );
    assert_eq!(joined.unread, Unread::default());
}

#[test]
fn an_imported_feature_has_no_state_and_no_loss() {
    let features = timeline_features();
    let histories = [history(Some(0))];
    let wanted = joined(&features, &histories, &records());
    assert_eq!(wanted.states, BTreeMap::from([state_at(6, &features[1])]));
    assert_eq!(wanted.unread, Unread::default());
}

#[test]
fn a_refused_replay_leaves_the_states_unread_and_names_them_in_the_loss() {
    let features = timeline_features();
    let histories = [history(None)];
    let mut wanted = joined(&features, &histories, &records()[1..]);
    let (between, read, _) = replayed(&refused_line(), &features, &mut wanted, 10);
    assert!(read.is_empty());
    assert!(between.evaluations.is_empty());
    assert!(wanted.states.is_empty());
    let note = wanted.unread.note(None).unwrap();
    assert_eq!(
        note.code,
        crate::loss::SldprtLossCode::HistoryStatesUnread.kind()
    );
    assert!(
        note.message.contains(features[1].id.as_str()),
        "{}",
        note.message
    );
    assert!(
        note.message.contains("the replay refuses"),
        "{}",
        note.message
    );
}

#[test]
fn mark_order_overrides_projected_order_and_bounds_the_producer_prefix() {
    let mut features = timeline_features();
    features.swap(1, 2);
    let result = joined(&features, &[history(None)], &records());
    assert_eq!(
        result.states,
        BTreeMap::from([state_at(6, &features[2]), state_at(3, &features[0])])
    );
    assert_eq!(result.tip.as_ref(), Some(&features[1].id));
    assert!(result.prefix.includes(6, &features[0].id));
    assert!(result.prefix.includes(6, &features[2].id));
    assert!(!result.prefix.includes(6, &features[1].id));
    assert_eq!(result.unread, Unread::default());
}

#[test]
fn a_cosmetic_thread_sharing_a_mark_follows_its_holder() {
    let mut features = timeline_features();
    features[0].definition.operation = FeatureOperation::unresolved(OperationFamily::Revolve);
    features[1].definition.operation = FeatureOperation::unresolved(OperationFamily::Thread);
    let result = FeatureIndex::new(&features, &[history(None)]).join_objects(
        &MarkChain {
            current: C.identifier,
            main: vec![C.identifier, A.identifier],
        },
        &[
            MarkRecord {
                at: 25,
                mark: A.identifier,
                valid: true,
            },
            MarkRecord {
                at: 35,
                mark: C.identifier,
                valid: true,
            },
        ],
        NAMES,
    );
    assert_eq!(
        result.order,
        features
            .iter()
            .map(|feature| feature.id.clone())
            .collect::<Vec<_>>()
    );
    assert!(result.prefix.includes(A.identifier, &features[1].id));
    assert_eq!(
        result.states,
        BTreeMap::from([state_at(A.identifier, &features[0])])
    );
    assert_eq!(result.tip, Some(features[2].id.clone()));
}

#[test]
fn a_thread_stays_with_its_holder_when_two_holders_share_a_mark() {
    let mut features = timeline_features();
    features[0].definition.operation = FeatureOperation::unresolved(OperationFamily::Revolve);
    features[1].definition.operation = FeatureOperation::unresolved(OperationFamily::Thread);
    let result = FeatureIndex::new(&features, &[history(None)]).join_objects(
        &MarkChain {
            current: C.identifier,
            main: vec![C.identifier],
        },
        &[
            MarkRecord {
                at: 25,
                mark: C.identifier,
                valid: true,
            },
            MarkRecord {
                at: 35,
                mark: C.identifier,
                valid: true,
            },
        ],
        NAMES,
    );
    assert_eq!(
        result.order,
        features
            .iter()
            .map(|feature| feature.id.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(result.tip, Some(features[2].id.clone()));
}

#[test]
fn a_thread_remains_ordered_when_its_holder_has_ambiguous_marks() {
    let mut features = timeline_features();
    features[0].definition.operation = FeatureOperation::unresolved(OperationFamily::Revolve);
    features[1].definition.operation = FeatureOperation::unresolved(OperationFamily::Thread);
    let result = FeatureIndex::new(&features, &[history(None)]).join_objects(
        &MarkChain {
            current: C.identifier,
            main: vec![C.identifier, B.identifier, A.identifier],
        },
        &[
            MarkRecord {
                at: 25,
                mark: A.identifier,
                valid: true,
            },
            MarkRecord {
                at: 35,
                mark: B.identifier,
                valid: true,
            },
        ],
        [(10, 100), (20, 101), (30, 100)],
    );
    assert!(result.order.contains(&features[1].id));
    assert!(!result.order.contains(&features[0].id));
}

#[test]
fn a_duplicate_id_shared_with_current_never_joins_an_earlier_state() {
    let features = timeline_features();
    let records = [MarkRecord {
        at: 25,
        mark: C.identifier,
        valid: true,
    }];
    let result = FeatureIndex::new(&features, &[history(None)]).join_objects(
        &MarkChain {
            current: C.identifier,
            main: vec![C.identifier, C.identifier, A.identifier],
        },
        &records,
        NAMES,
    );
    assert!(result.states.is_empty());
    let message = result.unread.note(None).unwrap().message;
    assert!(message.contains(features[1].id.as_str()), "{message}");
    assert!(message.contains("occurs more than once"), "{message}");
}

#[test]
fn a_malformed_record_can_establish_an_unread_state_but_bookkeeping_cannot() {
    let features = timeline_features();
    let mut records = records();
    records.remove(0);
    records[0].valid = false;
    let result = joined(&features, &[history(None)], &records);
    assert!(result.states.is_empty());
    let message = result.unread.note(None).unwrap().message;
    assert!(message.contains(features[1].id.as_str()), "{message}");
    assert!(message.contains("malformed head"), "{message}");
    assert!(!message.contains(features[0].id.as_str()), "{message}");
    assert_eq!(
        joined(&features, &[history(None)], &[]).unread,
        Unread::default()
    );
}

#[test]
fn a_valid_head_at_the_same_mark_satisfies_the_state_established_by_a_malformed_head() {
    let features = timeline_features();
    let mut records = records();
    records.insert(
        1,
        MarkRecord {
            at: 23,
            mark: B.identifier,
            valid: false,
        },
    );
    let result = joined(&features, &[history(None)], &records);
    assert_eq!(result.states.get(&B.identifier), Some(&features[1].id));
    assert_eq!(result.unread, Unread::default());
}

#[test]
fn a_replay_failure_at_the_limit_keeps_the_admitted_state() {
    let features = timeline_features();
    let bytes = DeltasStream::new(C)
        .delta(&[], &[(11, POINT)], &[])
        .marks(&[B])
        .delta(&[], &[(14, POINT)], &[])
        .marks(&[A])
        .terminator()
        .finish();
    let mut result = joined(&features, &[history(None)], &records());
    let (between, read, _) = replayed(&bytes, &features, &mut result, 1);
    assert_eq!(read, [B.identifier]);
    assert_eq!(between.evaluations.len(), 1);
    let message = result.unread.note(None).unwrap().message;
    assert!(message.contains(features[0].id.as_str()), "{message}");
    assert!(message.contains("the replay refuses"), "{message}");
}

#[test]
fn repeated_raw_topology_advances_an_evaluation_without_another_decode() {
    let features = timeline_features();
    let bytes = DeltasStream::new(C)
        .delta(&[], &[(11, POINT)], &[])
        .marks(&[B])
        .delta(&[], &[], &[])
        .marks(&[A])
        .terminator()
        .finish();
    let mut result = joined(&features, &[history(None)], &records());
    let (between, read, _) = replayed(&bytes, &features, &mut result, 10);
    assert_eq!(read, [B.identifier]);
    let [later, earlier] = between.evaluations.as_slice() else {
        panic!("expected two evaluations");
    };
    let content = earlier.content.as_ref().unwrap();
    assert_eq!(content.base, StateBase::Evaluation(later.id.clone()));
    assert_eq!(
        content.delta,
        cadmpeg_ir::design::evaluation::StateDelta::default()
    );
}

#[test]
fn states_read_on_worker_threads_are_the_states_of_the_serial_replay() {
    let features = timeline_features();
    let at_the_limit = DeltasStream::new(C)
        .delta(&[], &[(11, POINT)], &[])
        .marks(&[B])
        .delta(&[], &[(14, POINT)], &[])
        .marks(&[A])
        .terminator()
        .finish();
    for (stream, limit) in [
        (main_line(), 10),
        (refused_line(), 10),
        (at_the_limit.clone(), 10),
        (at_the_limit, 1),
    ] {
        let mut serial = joined(&features, &[history(None)], &records());
        let (serial_between, _, serial_losses) =
            replayed_on(&stream, &features, &mut serial, limit, 1);
        let mut parallel = joined(&features, &[history(None)], &records());
        let (parallel_between, _, parallel_losses) =
            replayed_on(&stream, &features, &mut parallel, limit, 4);
        assert_eq!(parallel_between.evaluations, serial_between.evaluations);
        assert_eq!(parallel_between.records, serial_between.records);
        assert_eq!(parallel_losses, serial_losses);
        assert_eq!(parallel.unread, serial.unread);
    }
}

#[test]
fn between_parallel_replay_matches_serial_and_refusal_parity() {
    const COUNT: usize = 16;
    let names_vec: Vec<String> = (0..=COUNT).map(|i| format!("F{i}")).collect();
    let features: Vec<Feature> = names_vec
        .iter()
        .map(|name| Feature {
            unstated: None,
            id: FeatureId::mint(format!("sldprt:model:feature#{name}")).unwrap(),
            name: Some(name.clone()),
            suppressed: None,
            definition: FeatureDefinition {
                operation: FeatureOperation::unresolved(OperationFamily::Extrude),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: cadmpeg_ir::native::native_record_id(format!(
                "sldprt:history:feature#{name}"
            )),
        })
        .collect();
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::default(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: names_vec
            .iter()
            .enumerate()
            .map(|(index, name)| crate::records::Feature {
                id: format!("sldprt:history:feature#{name}"),
                parent: "history".into(),
                xml_tag: "Extrusion".into(),
                tree_parent: None,
                source_id: FeatureSource::from_value(1000 + u32::try_from(index).unwrap()),
                ordinal: u32::try_from(index).unwrap(),
                name: name.clone(),
                kind: "Extrusion".into(),
                input_class: None,
                suppressed: false,
                parameters: BTreeMap::default(),
                dimension_properties: BTreeMap::default(),
                properties: BTreeMap::default(),
                text: None,
                content: Vec::new(),
            })
            .collect(),
    };
    let marks: Vec<Mark> = (0..=COUNT)
        .map(|i| {
            let xmt = 100 + u32::try_from(i).unwrap();
            let preceding = if i == COUNT { 1 } else { xmt + 1 };
            let identifier = 100 - u32::try_from(i).unwrap();
            Mark {
                xmt,
                preceding,
                identifier,
            }
        })
        .collect();
    let mut stream_builder = DeltasStream::new(marks[0]);
    for (step, mark) in marks.iter().enumerate().skip(1) {
        let new_val = u8::try_from(step).unwrap();
        stream_builder = stream_builder
            .delta(&[], &[], &[TestNode::point(10, 11, new_val)])
            .marks(&[*mark]);
    }
    let stream = stream_builder.terminator().finish();
    let name_records: Vec<(u64, u32)> = (0..=COUNT)
        .map(|i| {
            (
                u64::try_from((i + 1) * 10).unwrap(),
                1000 + u32::try_from(i).unwrap(),
            )
        })
        .collect();
    let mark_records: Vec<MarkRecord> = (0..=COUNT)
        .map(|i| MarkRecord {
            at: (i + 1) * 10 + 5,
            mark: marks[COUNT - i].identifier,
            valid: true,
        })
        .collect();
    let chain = MarkChain {
        current: marks[0].identifier,
        main: marks.iter().map(|m| m.identifier).collect(),
    };
    for limit in [64_u64, 7_u64] {
        let mut serial_joined = FeatureIndex::new(&features, std::slice::from_ref(&history))
            .join_objects(&chain, &mark_records, name_records.clone());
        let serial_res = try_replayed_on(&stream, &features, &mut serial_joined, limit, 1);
        let mut parallel_joined = FeatureIndex::new(&features, std::slice::from_ref(&history))
            .join_objects(&chain, &mark_records, name_records.clone());
        let parallel_res = try_replayed_on(&stream, &features, &mut parallel_joined, limit, 8);
        match (serial_res, parallel_res) {
            (
                Ok((serial_between, _, serial_losses)),
                Ok((parallel_between, _, parallel_losses)),
            ) => {
                assert_eq!(limit, 64);
                assert_eq!(parallel_between.evaluations, serial_between.evaluations);
                assert_eq!(parallel_between.records, serial_between.records);
                assert_eq!(parallel_losses, serial_losses);
            }
            (
                Err(CodecError::ResourceLimit(serial_err)),
                Err(CodecError::ResourceLimit(parallel_err)),
            ) => {
                assert_eq!(limit, 7);
                assert_eq!(parallel_err, serial_err);
            }
            (serial_res, parallel_res) => {
                panic!(
                    "mismatch at limit={limit}: serial_err={:?}, parallel_err={:?}",
                    serial_res.err(),
                    parallel_res.err()
                );
            }
        }
        assert_eq!(parallel_joined.unread, serial_joined.unread);
    }
}

#[test]
fn single_replay_ahead_matches_serial_and_refusal() {
    let features = timeline_features();
    let unchanged_then_changed = DeltasStream::new(C)
        .delta(&[], &[], &[])
        .marks(&[B])
        .delta(&[], &[(14, POINT)], &[])
        .marks(&[A])
        .terminator()
        .finish();
    for (stream, limit) in [
        (main_line(), 10_u64),
        (main_line(), 1_u64),
        (refused_line(), 10_u64),
        (unchanged_then_changed, 10_u64),
    ] {
        let mut serial_joined = joined(&features, &[history(None)], &records());
        let serial_res = try_replayed_on(&stream, &features, &mut serial_joined, limit, 1);
        for workers in [2_usize, 4_usize] {
            let mut parallel_joined = joined(&features, &[history(None)], &records());
            let parallel_res =
                try_replayed_on(&stream, &features, &mut parallel_joined, limit, workers);
            match (&serial_res, &parallel_res) {
                (
                    Ok((serial_between, serial_read, serial_losses)),
                    Ok((parallel_between, parallel_read, parallel_losses)),
                ) => {
                    assert_eq!(parallel_between.evaluations, serial_between.evaluations);
                    assert_eq!(parallel_between.records, serial_between.records);
                    let mut sorted_parallel = parallel_read.clone();
                    sorted_parallel.sort_unstable();
                    let mut sorted_serial = serial_read.clone();
                    sorted_serial.sort_unstable();
                    assert_eq!(sorted_parallel, sorted_serial);
                    assert_eq!(parallel_losses, serial_losses);
                }
                (
                    Err(CodecError::ResourceLimit(serial_err)),
                    Err(CodecError::ResourceLimit(parallel_err)),
                ) => {
                    assert_eq!(parallel_err, serial_err);
                }
                _ => panic!(
                    "ahead mismatch (workers={workers}, limit={limit}): serial={:?}, parallel={:?}",
                    serial_res.as_ref().err(),
                    parallel_res.as_ref().err()
                ),
            }
            assert_eq!(parallel_joined.unread, serial_joined.unread);
        }
    }
}

/// The dome of a feature that picks the face whose stored list is `values`.
fn face_pick(values: &[u32]) -> FeatureOperation {
    use cadmpeg_core::json;
    use cadmpeg_core::serde_erase::json;

    let mut value = json!({
        "faces": {
            "at": {"kind": "input"},
            "picks": {"kind": "named", "value": [{
                "target": {"kind": "native", "value": {}},
                "native": {"codec": "sldprt", "value": {"kind": "integers", "value": values}},
            }]},
        },
    });
    value["native_options"] = json!({});
    value["source_settings"] = json!({});
    json::from_value(json!({"kind": "dome", "value": value})).expect("a dome operation")
}

/// The state at B restates the list of the top face and the state at A states
/// none: the state at A rests on the state at B, so the pick of the feature
/// after it resolves through the list that state states.
#[test]
fn a_state_resolves_through_the_lists_of_the_state_it_rests_on() {
    use crate::brep::attrib::NativeIdentity;
    use cadmpeg_ir::examples::unit_cube;

    let current_list = [74, 9, 101, 0, 2];
    let restated_list = [74, 9, 101, 0, 5];
    let mut features = timeline_features();
    features[1].definition.operation = face_pick(&restated_list);
    let histories = [history(None)];
    let mut wanted = joined(&features, &histories, &records());
    with_context(10, |ctx| {
        let geometry = unit_cube().expect("the example cube").geometry;
        let top = geometry
            .faces
            .iter()
            .find(|face| face.id.as_str().ends_with("#top"))
            .expect("the cube's top face")
            .id
            .clone();
        let persistent = [NativeIdentity {
            target: top.clone(),
            values: current_list.to_vec(),
        }];
        let by_record = HashMap::new();
        let names = Names::new(
            Persistent {
                faces: &persistent,
                wrapped: &[],
                bodies: &[],
            },
            &[],
            &by_record,
        );
        let definition = definition();
        let reader = Reader {
            ctx,
            workers: 1,
            names: &names,
            definition: &definition,
            features: &features,
            solves: &cadmpeg_parasolid::xt::emitted::replay_solves::ReplaySolves::default(),
            caps: None,
            corner_breaks: &BTreeMap::new(),
        };
        let at = after(&features[2]);
        let latest = BTreeMap::new();
        let nowhere = Topology::default();
        let end = End {
            configuration: None,
            base: StateBase::Current(at),
            status: EvaluationStatus::Current,
            held: Held::Current {
                geometry: &nowhere,
                names: &latest,
                bodies: &[],
            },
        };
        let stream = main_line();
        let records = DeltasRecords::read(&stream).expect("the main line");
        let line = MainLine::read(&records).expect("the main line");
        let primary_bytes = partition(&current());
        let primary = PrimaryRecords::read(&primary_bytes)
            .expect("the primary records")
            .expect("a terminated partition");
        let read = |_: &DecodeContext<'_>,
                    transmit: PrimaryRecords<'_>,
                    mark: u32,
                    _: &super::Prefix|
         -> Result<Result<Read, String>, CodecError> {
            assert!(transmit.is_terminated());
            Ok(Ok(Read {
                held: HeldState {
                    records: unit_cube().expect("the example cube").geometry,
                    names: BTreeMap::new(),
                },
                faces: if mark == B.identifier {
                    vec![NativeIdentity {
                        target: top.clone(),
                        values: restated_list.to_vec(),
                    }]
                } else {
                    Vec::new()
                },
                annotations: Annotations::default(),
                losses: Vec::new(),
            }))
        };
        let mut between = Between::default();
        let mut losses = Vec::new();
        let mut output = super::Output {
            between: &mut between,
            losses: &mut losses,
        };
        reader
            .replay(&end, &line, &primary, &mut wanted, read, &mut output)
            .expect("the chain replays");
        let [resolved] = between.resolved.as_slice() else {
            panic!("{} resolved picks", between.resolved.len());
        };
        assert_eq!(resolved.feature, features[1].id);
        assert_eq!(resolved.at, Evaluated::State(after(&features[0])));
    });
}

#[test]
fn ahead_decoupled_in_flight_does_not_stall_on_slow_head_state() {
    use std::sync::{Condvar, Mutex};
    use std::time::Duration;

    const COUNT: usize = 20;
    let names_vec: Vec<String> = (0..=COUNT).map(|i| format!("F{i}")).collect();
    let features: Vec<Feature> = names_vec
        .iter()
        .map(|name| Feature {
            unstated: None,
            id: FeatureId::mint(format!("sldprt:model:feature#{name}")).unwrap(),
            name: Some(name.clone()),
            suppressed: None,
            definition: FeatureDefinition {
                operation: FeatureOperation::unresolved(OperationFamily::Extrude),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: cadmpeg_ir::native::native_record_id(format!(
                "sldprt:history:feature#{name}"
            )),
        })
        .collect();
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::default(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: names_vec
            .iter()
            .enumerate()
            .map(|(index, name)| crate::records::Feature {
                id: format!("sldprt:history:feature#{name}"),
                parent: "history".into(),
                xml_tag: "Extrusion".into(),
                tree_parent: None,
                source_id: FeatureSource::from_value(1000 + u32::try_from(index).unwrap()),
                ordinal: u32::try_from(index).unwrap(),
                name: name.clone(),
                kind: "Extrusion".into(),
                input_class: None,
                suppressed: false,
                parameters: BTreeMap::default(),
                dimension_properties: BTreeMap::default(),
                properties: BTreeMap::default(),
                text: None,
                content: Vec::new(),
            })
            .collect(),
    };
    let marks: Vec<Mark> = (0..=COUNT)
        .map(|i| {
            let xmt = 100 + u32::try_from(i).unwrap();
            let preceding = if i == COUNT { 1 } else { xmt + 1 };
            let identifier = 100 - u32::try_from(i).unwrap();
            Mark {
                xmt,
                preceding,
                identifier,
            }
        })
        .collect();
    let mut stream_builder = DeltasStream::new(marks[0]);
    for (step, mark) in marks.iter().enumerate().skip(1) {
        let new_val = u8::try_from(step).unwrap();
        stream_builder = stream_builder
            .delta(&[], &[], &[TestNode::point(10, 11, new_val)])
            .marks(&[*mark]);
    }
    let stream = stream_builder.terminator().finish();
    let name_records: Vec<(u64, u32)> = (0..=COUNT)
        .map(|i| {
            (
                u64::try_from((i + 1) * 10).unwrap(),
                1000 + u32::try_from(i).unwrap(),
            )
        })
        .collect();
    let mark_records: Vec<MarkRecord> = (0..=COUNT)
        .map(|i| MarkRecord {
            at: (i + 1) * 10 + 5,
            mark: marks[COUNT - i].identifier,
            valid: true,
        })
        .collect();
    let chain = MarkChain {
        current: marks[0].identifier,
        main: marks.iter().map(|m| m.identifier).collect(),
    };
    let mut serial_joined = FeatureIndex::new(&features, std::slice::from_ref(&history))
        .join_objects(&chain, &mark_records, name_records.clone());
    let (serial_between, _, serial_losses) =
        try_replayed_on(&stream, &features, &mut serial_joined, 64, 1).unwrap();

    // With workers=4, capacity=8 while done_cap=24. Holding head mark (marks[1]) until
    // marks[10] (index 9 >= capacity 8) completes proves WaitStep::Refill unblocks HoL stalls.
    let head_mark = marks[1].identifier;
    let downstream_mark = marks[10].identifier;
    let downstream_ready = (Mutex::new(false), Condvar::new());
    let mut parallel_joined = FeatureIndex::new(&features, std::slice::from_ref(&history))
        .join_objects(&chain, &mark_records, name_records);
    let (parallel_between, parallel_losses) = with_context(64, |ctx| {
        let by_record = HashMap::new();
        let names = Names::new(
            Persistent {
                faces: &[],
                wrapped: &[],
                bodies: &[],
            },
            &[],
            &by_record,
        );
        let definition = definition();
        let reader = Reader {
            ctx,
            workers: 4,
            names: &names,
            definition: &definition,
            features: &features,
            solves: &cadmpeg_parasolid::xt::emitted::replay_solves::ReplaySolves::default(),
            caps: None,
            corner_breaks: &BTreeMap::new(),
        };
        let at = after(&features[2]);
        let latest = named("fillet");
        let geometry = Topology::default();
        let end = End {
            configuration: None,
            base: StateBase::Current(at),
            status: EvaluationStatus::Current,
            held: Held::Current {
                geometry: &geometry,
                names: &latest,
                bodies: &[],
            },
        };
        let records = DeltasRecords::read(&stream).unwrap();
        let line = MainLine::read(&records).unwrap();
        let primary_bytes = partition(&current());
        let primary = PrimaryRecords::read(&primary_bytes).unwrap().unwrap();
        let read = |_: &DecodeContext<'_>,
                    transmit: PrimaryRecords<'_>,
                    mark: u32,
                    _: &super::Prefix|
         -> Result<Result<Read, String>, CodecError> {
            assert!(transmit.is_terminated());
            if mark == head_mark {
                let (lock, cvar) = &downstream_ready;
                let mut ready = lock.lock().unwrap();
                while !*ready {
                    let (guard, timeout) =
                        cvar.wait_timeout(ready, Duration::from_secs(5)).unwrap();
                    ready = guard;
                    assert!(
                        !timeout.timed_out(),
                        "HoL stall prevented downstream state refill"
                    );
                }
            } else if mark == downstream_mark {
                let (lock, cvar) = &downstream_ready;
                *lock.lock().unwrap() = true;
                cvar.notify_all();
            }
            Ok(Ok(Read {
                faces: Vec::new(),
                held: HeldState {
                    records: Topology::default(),
                    names: named(&mark.to_string()),
                },
                annotations: Annotations::default(),
                losses: vec![cadmpeg_ir::unknown::part::GivenUpRecord::new(
                    Identity::new("sldprt:brep:edge#4").unwrap(),
                    cadmpeg_ir::unknown::part::Cause::Undecoded,
                    "unread edge use",
                )
                .loss()],
            }))
        };
        let mut between = Between::default();
        let mut losses = Vec::new();
        let mut output = super::Output {
            between: &mut between,
            losses: &mut losses,
        };
        reader
            .replay(
                &end,
                &line,
                &primary,
                &mut parallel_joined,
                read,
                &mut output,
            )
            .unwrap();
        (between, losses)
    });
    assert_eq!(parallel_between.evaluations, serial_between.evaluations);
    assert_eq!(parallel_between.records, serial_between.records);
    assert_eq!(parallel_losses, serial_losses);
    assert_eq!(parallel_joined.unread, serial_joined.unread);
}

#[test]
fn ahead_refills_past_old_done_cap_and_matches_serial() {
    use std::sync::{Condvar, Mutex};
    use std::time::Duration;

    const COUNT: usize = 26;
    let names_vec: Vec<String> = (0..=COUNT).map(|i| format!("G{i}")).collect();
    let features: Vec<Feature> = names_vec
        .iter()
        .map(|name| Feature {
            unstated: None,
            id: FeatureId::mint(format!("sldprt:model:feature#{name}")).unwrap(),
            name: Some(name.clone()),
            suppressed: None,
            definition: FeatureDefinition {
                operation: FeatureOperation::unresolved(OperationFamily::Extrude),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: cadmpeg_ir::native::native_record_id(format!(
                "sldprt:history:feature#{name}"
            )),
        })
        .collect();
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::default(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: names_vec
            .iter()
            .enumerate()
            .map(|(index, name)| crate::records::Feature {
                id: format!("sldprt:history:feature#{name}"),
                parent: "history".into(),
                xml_tag: "Extrusion".into(),
                tree_parent: None,
                source_id: FeatureSource::from_value(2000 + u32::try_from(index).unwrap()),
                ordinal: u32::try_from(index).unwrap(),
                name: name.clone(),
                kind: "Extrusion".into(),
                input_class: None,
                suppressed: false,
                parameters: BTreeMap::default(),
                dimension_properties: BTreeMap::default(),
                properties: BTreeMap::default(),
                text: None,
                content: Vec::new(),
            })
            .collect(),
    };
    let marks: Vec<Mark> = (0..=COUNT)
        .map(|i| {
            let xmt = 200 + u32::try_from(i).unwrap();
            let preceding = if i == COUNT { 1 } else { xmt + 1 };
            let identifier = 200 - u32::try_from(i).unwrap();
            Mark {
                xmt,
                preceding,
                identifier,
            }
        })
        .collect();
    let mut stream_builder = DeltasStream::new(marks[0]);
    for (step, mark) in marks.iter().enumerate().skip(1) {
        let new_val = u8::try_from(step).unwrap();
        stream_builder = stream_builder
            .delta(&[], &[], &[TestNode::point(10, 11, new_val)])
            .marks(&[*mark]);
    }
    let stream = stream_builder.terminator().finish();
    let name_records: Vec<(u64, u32)> = (0..=COUNT)
        .map(|i| {
            (
                u64::try_from((i + 1) * 10).unwrap(),
                2000 + u32::try_from(i).unwrap(),
            )
        })
        .collect();
    let mark_records: Vec<MarkRecord> = (0..=COUNT)
        .map(|i| MarkRecord {
            at: (i + 1) * 10 + 5,
            mark: marks[COUNT - i].identifier,
            valid: true,
        })
        .collect();
    let chain = MarkChain {
        current: marks[0].identifier,
        main: marks.iter().map(|m| m.identifier).collect(),
    };
    let mut serial_joined = FeatureIndex::new(&features, std::slice::from_ref(&history))
        .join_objects(&chain, &mark_records, name_records.clone());
    let (serial_between, _, serial_losses) =
        try_replayed_on(&stream, &features, &mut serial_joined, 64, 1).unwrap();

    let head_mark = marks[1].identifier;
    let downstream_mark = marks[22].identifier;
    let downstream_ready = (Mutex::new(false), Condvar::new());
    let mut parallel_joined = FeatureIndex::new(&features, std::slice::from_ref(&history))
        .join_objects(&chain, &mark_records, name_records);
    let (parallel_between, parallel_losses) = with_context(64, |ctx| {
        let by_record = HashMap::new();
        let names = Names::new(
            Persistent {
                faces: &[],
                wrapped: &[],
                bodies: &[],
            },
            &[],
            &by_record,
        );
        let definition = definition();
        let reader = Reader {
            ctx,
            workers: 4,
            names: &names,
            definition: &definition,
            features: &features,
            solves: &cadmpeg_parasolid::xt::emitted::replay_solves::ReplaySolves::default(),
            caps: None,
            corner_breaks: &BTreeMap::new(),
        };
        let at = after(&features[2]);
        let latest = named("fillet");
        let geometry = Topology::default();
        let end = End {
            configuration: None,
            base: StateBase::Current(at),
            status: EvaluationStatus::Current,
            held: Held::Current {
                geometry: &geometry,
                names: &latest,
                bodies: &[],
            },
        };
        let records = DeltasRecords::read(&stream).unwrap();
        let line = MainLine::read(&records).unwrap();
        let primary_bytes = partition(&current());
        let primary = PrimaryRecords::read(&primary_bytes).unwrap().unwrap();
        let read = |_: &DecodeContext<'_>,
                    transmit: PrimaryRecords<'_>,
                    mark: u32,
                    _: &super::Prefix|
         -> Result<Result<Read, String>, CodecError> {
            assert!(transmit.is_terminated());
            if mark == head_mark {
                let (lock, cvar) = &downstream_ready;
                let mut ready = lock.lock().unwrap();
                while !*ready {
                    let (guard, timeout) =
                        cvar.wait_timeout(ready, Duration::from_secs(5)).unwrap();
                    ready = guard;
                    assert!(
                        !timeout.timed_out(),
                        "done_cap stalled before downstream mark completed"
                    );
                }
            } else if mark == downstream_mark {
                let (lock, cvar) = &downstream_ready;
                *lock.lock().unwrap() = true;
                cvar.notify_all();
            }
            Ok(Ok(Read {
                faces: Vec::new(),
                held: HeldState {
                    records: Topology::default(),
                    names: named(&mark.to_string()),
                },
                annotations: Annotations::default(),
                losses: vec![cadmpeg_ir::unknown::part::GivenUpRecord::new(
                    Identity::new("sldprt:brep:edge#4").unwrap(),
                    cadmpeg_ir::unknown::part::Cause::Undecoded,
                    "unread edge use",
                )
                .loss()],
            }))
        };
        let mut between = Between::default();
        let mut losses = Vec::new();
        let mut output = super::Output {
            between: &mut between,
            losses: &mut losses,
        };
        reader
            .replay(
                &end,
                &line,
                &primary,
                &mut parallel_joined,
                read,
                &mut output,
            )
            .unwrap();
        (between, losses)
    });
    assert_eq!(parallel_between.evaluations, serial_between.evaluations);
    assert_eq!(parallel_between.records, serial_between.records);
    assert_eq!(parallel_losses, serial_losses);
    assert_eq!(parallel_joined.unread, serial_joined.unread);
}
