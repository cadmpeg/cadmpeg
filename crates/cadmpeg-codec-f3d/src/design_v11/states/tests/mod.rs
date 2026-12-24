// SPDX-License-Identifier: Apache-2.0
//! The change between two stored states of one blob, the placement of the
//! state after each timeline item, and the evaluations and losses of the
//! items of a scope.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides};
use cadmpeg_ir::design::evaluation::{
    CurrentState, Evaluation, EvaluationStatus, StateBase, StateDelta,
};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::names::NameEntry;
use cadmpeg_ir::design::ops::assembly::RigidGroup;
use cadmpeg_ir::design::ops::shared::{Coupling, Joint, JointConnector, JointKind};
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position, RecordRef};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::{BodyId, PointId, ProductDefinitionId, SurfaceId, UnknownId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Body, BodyKind, Point};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::SourceFidelity;

use crate::geometry_admission::Note;
use crate::history::stored_states::{Read, Sink, StateRecords, Want};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignScopeTailFlags;
use crate::test_support::zip_fixture::f3d_with_smbh;

use super::steps::{step, Current, Stepper, Versions};
use super::{
    attach_bound, bind, body_starts, bridged, contest, creates, held, history_owners, holding,
    inherited_bodies, linked, mark_current, marked, omitted, parts, placed, plan, poses_assumed,
    project, resolve, role, stopped, tails_assumed, targets, unresolved, unstated, unstated_starts,
    wants, BlobSource, CarryStop, Chain, Consumed, Entry, History, HistoryBlob, Kind, Marks, Moves,
    Plan, Planned, Reach, Reader, Role, Rule, Scope, StateOf, Tail, Tails, Walk,
};

mod consumed_owners;
mod gaps_and_stops;
mod held_states;
mod helix_axes;
mod hidden_bodies;
mod independent_stops;
mod item_tails;
mod linked_scopes;
mod member_bindings;
mod native_carry;
mod revision_changes;
mod starts;
mod suppressed_groups;
mod tail_states;

fn point(name: &str, x: f64) -> Point {
    Point::new(
        PointId::mint(format!("f3d:brep:entity#{name}")).expect("identity grammar"),
        FinitePoint3::new(Point3::new(x, 0.0, 0.0)).expect("a finite point"),
        None,
    )
}

fn points(points: Vec<Point>) -> Topology {
    Topology {
        points,
        ..Topology::default()
    }
}

fn body(name: &str, label: Option<&str>) -> Body {
    Body {
        id: BodyId::mint(format!("f3d:brep:entity#{name}")).expect("identity grammar"),
        kind: BodyKind::Solid,
        transform: None,
        name: label.map(str::to_owned),
        color: None,
        visible: None,
        unstated: None,
    }
}

#[test]
fn a_step_adds_the_changed_and_new_records_and_removes_the_absent_ones() {
    let before = points(vec![point("1", 0.0), point("2", 1.0), point("4", 4.0)]);
    let after = points(vec![point("1", 0.0), point("2", 2.0), point("3", 3.0)]);
    let head = points(vec![point("3", 3.0)]);
    let current = points(vec![point("3", 5.0)]);
    let mut delta = StateDelta::default();
    let versions = Versions::new(&head, &Current::new(&current));
    step(
        &before, &after, &head, &current, &versions, None, &mut delta,
    )
    .expect("the step");
    assert_eq!(delta.records.points, [point("2", 2.0), point("3", 5.0)]);
    assert_eq!(delta.removed, [RecordRef::Point(point("4", 0.0).id)]);
}

#[test]
fn a_step_between_equal_states_is_empty() {
    let state = points(vec![point("1", 0.0), point("2", 1.0)]);
    let mut delta = StateDelta::default();
    let current = Topology::default();
    let versions = Versions::new(&state, &Current::new(&current));
    step(
        &state, &state, &state, &current, &versions, None, &mut delta,
    )
    .expect("the step");
    assert_eq!(delta, StateDelta::default());
}

#[test]
fn a_head_differs_from_the_current_geometry_where_their_records_in_its_space_differ() {
    let named = |id: &str| {
        Point::new(
            PointId::mint(id.to_owned()).expect("identity grammar"),
            FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("a finite point"),
            None,
        )
    };
    let current = points(vec![
        named("f3d:brep/b:entity#1"),
        named("f3d:brep/a:entity#2"),
        named("f3d:brep/a:entity#1"),
        named("f3d:brep/ab:entity#1"),
        named("f3d:other:entity#1"),
    ]);
    let current = Current::new(&current);
    let names = std::collections::HashSet::new();
    let differs = |space: &'static str, head: &[&str]| {
        let mut stepper = Stepper::new(vec![None], false, &current, &names, space);
        stepper.head(points(head.iter().map(|id| named(id)).collect()), 0);
        stepper.head_differs()
    };
    let a = ["f3d:brep/a:entity#1", "f3d:brep/a:entity#2"];
    assert!(!differs("f3d:brep/a:", &a));
    assert!(differs("f3d:brep/a:", &a[..1]));
    assert!(differs("f3d:brep/a", &a));
    assert!(!differs(
        "f3d:brep/a",
        &[a[0], a[1], "f3d:brep/ab:entity#1"]
    ));
    assert!(!differs("f3d:brep/c:", &[]));
    assert!(differs("f3d:brep/c:", &["f3d:brep/c:entity#1"]));
}

/// The Design stream of the timeline items of [`design`].
const STREAM: &str = "f3d:timeline";

fn feature_id(name: &str) -> FeatureId {
    FeatureId::mint(format!("test:design:feature#{name}")).expect("identity grammar")
}

/// A root scope and its document.
struct Design {
    ir: CadIr,
    scope: Scope,
}

/// The operation of the fixture feature `name`: a joint, the placement of the
/// occurrence that the name gives up to a `.`, a body move, a body removal, a
/// rigid group, or a new component where its name starts with that word, else
/// an extrude.
fn operation(name: &str) -> FeatureOperation {
    let family = FeatureOperation::unresolved;
    match name {
        _ if name.starts_with("joint") => family(OperationFamily::Joint),
        _ if name.starts_with("place") => {
            let (occurrence, _) = name.split_once('.').unwrap_or((name, ""));
            FeatureOperation::PlaceSet(Box::new(cadmpeg_ir::design::ops::assembly::PlaceSet {
                occurrences: vec![cadmpeg_ir::ids::OccurrenceId::mint(format!(
                    "test:model:occurrence#{occurrence}"
                ))
                .expect("identity grammar")],
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            }))
        }
        _ if name.starts_with("move") => family(OperationFamily::TransformBodies),
        _ if name.starts_with("group") => family(OperationFamily::RigidGroup),
        _ if name.starts_with("remove") => family(OperationFamily::DeleteBodies),
        _ if name.starts_with("cut") => FeatureOperation::Native {
            kind: CodecName::new(&cadmpeg_ir::codec_id!("f3d"), "CutPaste").expect("a codec name"),
            marker: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        },
        _ if name.starts_with("component") => FeatureOperation::Native {
            kind: CodecName::new(&cadmpeg_ir::codec_id!("f3d"), "NewComponent")
                .expect("a codec name"),
            marker: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        },
        _ => family(OperationFamily::Extrude),
    }
}

/// A root scope whose timeline holds the features `names`, of the
/// operations that [`operation`] gives them, with scope records 10 onward,
/// whose current state is after the feature `at` and holds `bodies`.
fn design(names: &[&str], at: &str, bodies: Vec<Body>) -> Design {
    let mut ir = CadIr::empty();
    let mut members = Vec::new();
    let mut items = BTreeMap::new();
    for (record, name) in (10..).zip(names) {
        let id = feature_id(name);
        ir.design.features.push(Feature {
            unstated: None,
            id: id.clone(),
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation: operation(name),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: None,
        });
        members.push(Member::Feature(id.clone()));
        items.insert(id, (STREAM.to_owned(), record));
    }
    let definition =
        ProductDefinitionId::mint("test:design:definition#root").expect("identity grammar");
    let at = Position::After(Member::Feature(feature_id(at)));
    ir.design.scopes.push(DesignScope {
        definition: definition.clone(),
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: vec![CurrentState {
            at: at.clone(),
            bodies: bodies.iter().map(|body| body.id.clone()).collect(),
            poses: BTreeMap::new(),
            status: EvaluationStatus::Current,
            native_ref: None,
        }],
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    let held = bodies.iter().map(|body| body.id.clone()).collect();
    ir.geometry.bodies = bodies;
    Design {
        ir,
        scope: Scope {
            definition,
            at,
            bodies: held,
            members,
            items,
        },
    }
}

/// The tail of the item `record` that stores `state` and the no-result flag
/// `s0` of a rolled-back item.
fn rolled_back(record: u64, state: i64) -> Tails<'static> {
    let flags = DesignScopeTailFlags {
        suppression: [false; 2],
        unevaluated: false,
        wide_state: None,
        state_offset: 0,
        no_result: true,
        rolled_back: true,
        no_result_offset: 0,
        envelope_offset: None,
    };
    Tails::from([(
        (STREAM, record),
        Tail {
            state: Some(state),
            previous: None,
            flags: Some(flags),
            history: None,
            linked: &[],
            item: None,
        },
    )])
}

/// The losses of the states of `design` in an archive with no model blob,
/// after the evaluations go to its document.
fn project_without_blobs(design: &mut Design, tails: &Tails<'_>) -> Vec<LossNote> {
    project_blob(design, tails, &[], &[])
}

/// The losses of the states of `design` in an archive with the model blob
/// `smbh`, whose states `body_states` hold a body, after the evaluations go to
/// its document.
fn project_blob(
    design: &mut Design,
    tails: &Tails<'_>,
    smbh: &[u8],
    body_states: &[i64],
) -> Vec<LossNote> {
    let bytes = f3d_with_smbh(smbh);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("the archive opens");
    let scan = crate::container::scan(&ctx, root).expect("the archive scans");
    let fidelity = SourceFidelity::new(Sha256Digest::digest(b""));
    let scope_histories = std::collections::HashMap::new();
    let history_owners = std::collections::HashMap::new();
    let walk = super::super::Walk {
        histories: crate::design_v11::states::HistorySource::Member(&scan),
        scope_histories: &scope_histories,
        history_owners: &history_owners,
        fidelity: &fidelity,
    };
    let body_states = super::histories(walk.histories)
        .expect("the archive reads")
        .unwrap_or_default()
        .iter()
        .flat_map(|history| {
            body_states
                .iter()
                .filter_map(move |state| history.states.get(state).cloned())
        })
        .collect();
    let records = super::super::records::Records {
        body_states,
        ..Default::default()
    };
    let mut losses = Vec::new();
    let carried = project(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &mut design.ir,
        (&records, &walk),
        &design.scope,
        tails,
        &mut losses,
    )
    .expect("the states project")
    .carried;
    assert!(carried.is_empty());
    losses
}

/// The tails of the items `records` that store no state id.
fn stateless_tails(records: &[u64]) -> Tails<'static> {
    records
        .iter()
        .map(|record| {
            (
                (STREAM, *record),
                Tail {
                    state: None,
                    previous: None,
                    flags: None,
                    history: None,
                    linked: &[],
                    item: None,
                },
            )
        })
        .collect()
}

#[test]
fn a_built_item_with_no_state_id_has_no_evaluation_and_a_loss_names_it() {
    let mut design = design(&["first", "second"], "second", Vec::new());
    let message = unread_message(&mut design, &[10, 11]);
    assert!(
        message.contains(feature_id("first").as_str())
            && message.contains("they store no history state"),
        "{message}"
    );
}

#[test]
fn a_new_component_with_no_scope_tail_stores_no_history_state() {
    let mut design = design(&["component", "second"], "second", Vec::new());
    let message = unread_message(&mut design, &[11]);
    assert!(
        message.contains(feature_id("component").as_str())
            && message.contains("they store no history state")
            && !message.contains("scope tail"),
        "{message}"
    );
}

#[test]
fn an_item_with_no_scope_tail_has_no_evaluation_and_a_loss_names_it() {
    let mut design = design(&["first", "second"], "second", Vec::new());
    let message = unread_message(&mut design, &[11]);
    assert!(
        message.contains(feature_id("first").as_str())
            && message.contains("its scope tail is not read"),
        "{message}"
    );
}

#[test]
fn a_rolled_back_item_whose_state_is_not_stored_has_no_evaluation_and_no_loss() {
    let mut design = design(&["first", "second"], "first", Vec::new());
    let losses = project_without_blobs(&mut design, &rolled_back(11, 7));
    assert!(design.ir.design.evaluations.is_empty());
    assert!(losses.is_empty(), "{losses:#?}");
}

#[test]
fn a_scope_with_configurations_and_no_active_one_states_no_evaluation() {
    let mut design = design(&["first", "second"], "first", Vec::new());
    let definition = design.scope.definition.clone();
    design.ir.design.configurations.push(DesignConfiguration {
        id: ConfigurationId::mint("test:design:configuration#large").expect("identity grammar"),
        scope: definition.clone(),
        name: cadmpeg_core::text::NonBlankString::new("Large".to_owned()),
        parent: None,
        position: None,
        comment: None,
        overrides: Overrides::default(),
        active_arrangements: BTreeSet::new(),
        materials: Vec::new(),
        native_ref: None,
        unstated: None,
    });
    let losses = project_without_blobs(&mut design, &rolled_back(11, 7));
    assert!(design.ir.design.evaluations.is_empty());
    assert_eq!(losses.len(), 1, "{losses:#?}");
    assert_eq!(losses[0].code, F3dLossCode::HistoryStatesUnread.kind());
    assert!(
        losses[0].message.contains(definition.as_str()),
        "{}",
        losses[0].message
    );
}

/// One stored history of a fixture: its blob name and stored state ids.
struct Stored {
    name: &'static str,
    states: &'static [i64],
}

fn histories(stored: &[Stored]) -> Vec<History<'static>> {
    stored
        .iter()
        .map(|stored| History {
            blob: HistoryBlob {
                stream: stored.name,
                width: RefWidth::Eight,
                namespace: None,
                history_boundary: 0,
                source: BlobSource::Bytes(&[]),
            },
            name: stored.name,
            space: "f3d:brep:".to_owned(),
            states: stored
                .states
                .iter()
                .map(|state| (*state, format!("f3d:asm:state#{state}")))
                .collect(),
        })
        .collect()
}

/// A bound item of history `history` whose state is `state` and whose state
/// before it is `previous`.
fn bound(history: usize, state: i64, previous: Option<i64>) -> Kind {
    Kind::Bound {
        history,
        state,
        previous,
    }
}

/// The heads of `histories`.
fn heads(histories: &[History<'_>]) -> Vec<Option<i64>> {
    histories
        .iter()
        .map(|history| history.states.keys().next_back().copied())
        .collect()
}

/// The entries of the members of `design`, of kinds `kinds`, after the walk
/// binds the states it places among the histories `stored` and marks the
/// current position; and each state so placed.
fn walk<'d>(
    design: &'d Design,
    kinds: Vec<Kind>,
    stored: &[Stored],
) -> (Vec<Entry<'d>>, Vec<(usize, String)>) {
    walk_deleting(design, kinds, &[], stored)
}

/// `walk`, where the item at position `n` deletes bodies of the history
/// `deleted[n]`.
fn walk_deleting<'d>(
    design: &'d Design,
    kinds: Vec<Kind>,
    deleted: &[Option<usize>],
    stored: &[Stored],
) -> (Vec<Entry<'d>>, Vec<(usize, String)>) {
    let mut placed = std::collections::HashSet::new();
    let mut entries = design
        .scope
        .members
        .iter()
        .zip(kinds)
        .enumerate()
        .map(|(position, (member, kind))| {
            let Member::Feature(feature) = member else {
                panic!("a feature member");
            };
            let (stream, record) = &design.scope.items[feature];
            let role = role(
                &design
                    .ir
                    .feature_definition_in(feature, None)
                    .expect("a definition")
                    .operation,
            )
            .settled(match kind {
                Kind::Tailless => None,
                Kind::NoState => Some(false),
                _ => Some(true),
            });
            Entry {
                feature,
                stream,
                record: *record,
                position,
                stateless: role == Role::Inert,
                moves: Moves::of(role, &kind, !stored.is_empty()),
                role,
                current: false,
                deleted_in: deleted.get(position).copied().flatten(),
                kind,
                state_of: StateOf::Item,
                creates: creates(&design.ir, feature, None, &mut placed),
                item: None,
                unused: None,
                derives: false,
            }
        })
        .collect::<Vec<_>>();
    let histories = histories(stored);
    let heads = heads(&histories);
    contest(&mut entries, &histories);
    let inferred = resolve(&mut entries, &heads, &histories);
    let Position::After(at) = &design.scope.at else {
        panic!("a position after a member");
    };
    let end = design
        .scope
        .members
        .iter()
        .position(|member| member == at)
        .expect("the member at the current position");
    mark_current(&mut entries, &heads, &[], end);
    (entries, inferred)
}

/// The plan of the walk of `walk` over the histories `stored`.
fn plan_of(entries: &[Entry<'_>], stored: &[Stored]) -> Plan {
    let names = stored.iter().map(|stored| stored.name).collect::<Vec<_>>();
    plan(entries, &heads(&histories(stored)), &names)
}

/// A read history: its head state, the records of its head, and its
/// stored states as the walk reads them.
struct HistoryRead {
    read: Read,
    head_records: Topology,
    states: Vec<(Want, Result<StateRecords, String>)>,
}

/// A read history whose head `head` holds `records`, with the stored
/// `states`.
fn read(
    head: i64,
    records: Topology,
    states: Vec<(Want, Result<StateRecords, String>)>,
) -> HistoryRead {
    let head_unread = states.iter().find_map(|(found, records)| {
        records
            .as_ref()
            .err()
            .filter(|_| *found == want(head, &[]))
            .cloned()
    });
    HistoryRead {
        read: Read {
            head,
            head_consumed: BTreeMap::new(),
            head_unnamed: BTreeSet::new(),
            head_unread,
        },
        head_records: records,
        states,
    }
}

/// What a walk checks of the native records of each step, to take no
/// state after a step that the evaluations stop at.
struct Stopping<'r, 'c> {
    ctx: &'r DecodeContext<'c>,
    ir: &'r CadIr,
    fidelity: &'r SourceFidelity,
}

/// The walks of `reads` along the targets of `wants`, whose states keep
/// the unnamed bodies of the head of each history with one of `owners` and
/// the bodies of the keys of `consumed` that no item consumes. With
/// `stopping`, a walk takes no state after a step that the evaluations
/// stop at, nor a target past the item that the walks before it show the
/// chain stops at, as the reader's walks do.
#[allow(clippy::too_many_arguments)]
fn walks(
    stopping: Option<&Stopping<'_, '_>>,
    reads: &[Result<HistoryRead, String>],
    histories: &[History<'_>],
    wants: &[Vec<Option<Want>>],
    heads: &[Option<i64>],
    owners: &[Option<ProductDefinitionId>],
    consumed: &[Consumed],
    current: &cadmpeg_ir::design::edit::state_view::ResolvedState,
) -> Vec<Result<Walk, String>> {
    let names = current
        .names()
        .keys()
        .map(EntityRef::id)
        .collect::<std::collections::HashSet<_>>();
    let records = Current::new(current.records());
    let shared_ids =
        super::SharedDocumentIds::new(cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec));
    let mut reach = Reach::default();
    let mut out = Vec::new();
    for (at, read) in reads.iter().enumerate() {
        let head = heads[at].map(|state| want(state, &[]));
        let projected = owners[at].is_some() || !consumed[at].unconsumed().is_empty();
        let (targets, items) = if stopping.is_some() {
            reach.targets(head.as_ref(), wants, at, projected)
        } else {
            targets(head.clone(), wants, at, projected)
        };
        let walk = read.as_ref().map_err(Clone::clone).map(|fixture| {
            let mut stepper =
                Stepper::new(targets, projected, &records, &names, &histories[at].space);
            if let Some(stopping) = stopping {
                stepper.set_stop(Box::new(CarryStop {
                    ctx: stopping.ctx,
                    ir: stopping.ir,
                    fidelity: stopping.fidelity,
                    shared_ids: &shared_ids,
                    carried: std::collections::HashMap::new(),
                    digests: super::DigestCache::default(),
                }));
            }
            stepper.head(fixture.head_records.clone(), 0);
            for (found, records) in &fixture.states {
                if stopping.is_some() && stepper.done() {
                    break;
                }
                let records = records
                    .as_ref()
                    .map_err(Clone::clone)
                    .map(|records| StateRecords {
                        projected_ends: records.projected_ends,
                        records: records.records.clone(),
                        unknowns: records.unknowns.clone(),
                        notes: records.notes.clone(),
                        helix_axes_assumed: records.helix_axes_assumed,
                        sequence: 0,
                        dirty: None,
                        prior: None,
                    });
                stepper.state(found, records);
            }
            Walk {
                read: Read {
                    head: fixture.read.head,
                    head_consumed: fixture.read.head_consumed.clone(),
                    head_unnamed: fixture.read.head_unnamed.clone(),
                    head_unread: fixture.read.head_unread.clone(),
                },
                steps: stepper.finish(),
            }
        });
        reach.walked(&walk, &items, head.as_ref(), wants, at);
        out.push(walk);
    }
    out
}

fn want(state: i64, consumed: &[u64]) -> Want {
    Want {
        state,
        consumed: consumed.iter().copied().collect(),
    }
}

fn records(records: Topology) -> StateRecords {
    StateRecords {
        projected_ends: 0,
        records,
        unknowns: Vec::new(),
        notes: Vec::new(),
        helix_axes_assumed: 0,
        sequence: 0,
        dirty: None,
        prior: None,
    }
}

/// What the evaluations of a fixture state.
struct Outcome {
    evaluations: Vec<Evaluation>,
    carried: Vec<UnknownRecord>,
    losses: Vec<LossNote>,
    /// The decode context holds a resource refusal after the walk.
    refused: bool,
    /// The number of steps of each walk.
    steps: Vec<usize>,
}

/// The evaluations of the items of `design`, of kinds `kinds`, from the
/// `reads` of the histories `stored` with the consumed bodies `consumed`.
fn run(
    design: &Design,
    kinds: Vec<Kind>,
    stored: &[Stored],
    reads: &[Result<HistoryRead, String>],
    consumed: &[Consumed],
    fidelity: &SourceFidelity,
) -> Outcome {
    run_under(
        &DecodePolicy::default(),
        design,
        kinds,
        stored,
        reads,
        consumed,
        fidelity,
    )
}

/// [`run`] in a decode under `policy`.
fn run_under(
    policy: &DecodePolicy,
    design: &Design,
    kinds: Vec<Kind>,
    stored: &[Stored],
    reads: &[Result<HistoryRead, String>],
    consumed: &[Consumed],
    fidelity: &SourceFidelity,
) -> Outcome {
    run_stopping(
        true, policy, design, kinds, stored, reads, consumed, fidelity,
    )
}

/// [`run_under`], with walks that take each state of `reads` where
/// `stopping` does not hold.
#[allow(clippy::too_many_arguments)]
fn run_stopping(
    stopping: bool,
    policy: &DecodePolicy,
    design: &Design,
    kinds: Vec<Kind>,
    stored: &[Stored],
    reads: &[Result<HistoryRead, String>],
    consumed: &[Consumed],
    fidelity: &SourceFidelity,
) -> Outcome {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy).expect("a context");
    let histories = histories(stored);
    let (entries, inferred) = walk(design, kinds, stored);
    let heads = heads(&histories);
    let Plan {
        planned,
        gaps,
        stop,
    } = plan_of(&entries, stored);
    let definition = &design.scope.definition;
    let mut losses = unstated(definition, &entries, &planned)
        .into_iter()
        .chain(unresolved(definition, &entries, &histories))
        .chain(gaps.iter().filter_map(|gap| bridged(definition, gap)))
        .chain(stop.iter().filter_map(|stop| stopped(definition, stop)))
        .collect::<Vec<_>>();
    if !planned.is_empty() {
        losses.extend(placed(definition, &entries, &histories, &inferred));
        losses.extend(
            tails_assumed(
                definition,
                &entries,
                &histories,
                |index| reads.get(index).is_some_and(Result::is_ok),
                |_, _| Ok(false),
            )
            .expect("the tails"),
        );
    }
    let wants = wants(&entries, &planned, consumed);
    let current = design
        .ir
        .resolved_current_state(&design.scope.definition, &design.scope.at)
        .expect("the current state");
    let held = vec![design.scope.bodies.clone(); histories.len()];
    let owners = history_owners(&held, &current);
    let stops = Stopping {
        ctx: &ctx,
        ir: &design.ir,
        fidelity,
    };
    let mut walks = walks(
        stopping.then_some(&stops),
        reads,
        &histories,
        &wants,
        &heads,
        &owners,
        consumed,
        &current,
    );
    let steps = walks
        .iter()
        .map(|walk| walk.as_ref().map_or(0, |walk| walk.steps.changes.len()))
        .collect();
    let chain = Chain {
        entries: &entries,
        planned: &planned,
        wants: &wants,
        histories: &histories,
        heads: &heads,
        held: &held,
        owners: &owners,
        consumed,
        current: &current,
    };
    let tails = Tails::new();
    let pairs = std::collections::HashMap::new();
    let mut evaluations = Vec::new();
    let mut carried = Vec::new();
    let mut stops = Vec::new();
    let mut marks = Marks::new();
    let mut head_consumed = BTreeMap::new();
    let shared_ids =
        super::SharedDocumentIds::new(cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec));
    let mut reader = Reader {
        workers: 1,
        projected_ends: 0,
        ctx: &ctx,
        ir: &design.ir,
        fidelity,
        scope: &design.scope,
        tails: &tails,
        pairs: &pairs,
        bindings: &[],
        body_states: &BTreeSet::new(),
        shared_ids: &shared_ids,
        digests: crate::design_v11::states::DigestCache::default(),
        losses: &mut losses,
        head_consumed: &mut head_consumed,
    };
    stops.extend(
        reader
            .emit(
                &chain,
                &mut walks,
                None,
                &mut marks,
                &mut evaluations,
                &mut carried,
            )
            .expect("the states emit"),
    );
    losses.extend(
        stops
            .into_iter()
            .filter_map(|stop| stopped(definition, &stop)),
    );
    losses.extend(marked(definition, &histories, &marks));
    let emitted = super::emitted_planned(&planned, &entries, &evaluations);
    losses.extend(poses_assumed(definition, &entries, &planned[..emitted]));
    losses.extend(holding(definition, &entries, &planned[..emitted]));
    Outcome {
        evaluations,
        carried,
        losses,
        refused: ctx.resource_refusal().is_some(),
        steps,
    }
}

fn no_fidelity() -> SourceFidelity {
    SourceFidelity::new(Sha256Digest::digest(b""))
}

fn after(name: &str) -> Evaluated {
    Evaluated::State(Position::After(Member::Feature(feature_id(name))))
}

fn content(evaluation: &Evaluation) -> (&StateBase, &StateDelta) {
    let content = evaluation.content.as_ref().expect("the state's content");
    (&content.base, &content.delta)
}

/// The evaluations of `outcome`, which are the states after the features `of`.
#[track_caller]
fn evaluations_after<'o, const N: usize>(
    outcome: &'o Outcome,
    of: [&str; N],
) -> &'o [Evaluation; N] {
    let Ok(evaluations) = <&[Evaluation; N]>::try_from(outcome.evaluations.as_slice()) else {
        panic!("evaluations after {of:?}: {:#?}", outcome.evaluations);
    };
    assert_eq!(
        evaluations
            .each_ref()
            .map(|evaluation| evaluation.of.clone()),
        of.map(after)
    );
    evaluations
}

/// [`run`] where no item consumes a body and no record has a source fidelity.
fn run_unconsumed(
    design: &Design,
    kinds: Vec<Kind>,
    stored: &[Stored],
    reads: &[Result<HistoryRead, String>],
) -> Outcome {
    let consumed = stored
        .iter()
        .map(|_| Consumed::default())
        .collect::<Vec<_>>();
    run(design, kinds, stored, reads, &consumed, &no_fidelity())
}

/// The one history `BREP.x` of the states 1 and 2, and its read, where each
/// state holds the point `p` at the place of its state id.
fn two_state_fixture() -> (Vec<Stored>, Vec<Result<HistoryRead, String>>) {
    let stored = vec![Stored {
        name: "BREP.x",
        states: &[1, 2],
    }];
    let reads = vec![Ok(read(
        2,
        points(vec![point("p", 2.0)]),
        vec![(want(1, &[]), Ok(records(points(vec![point("p", 1.0)]))))],
    ))];
    (stored, reads)
}

/// The message of the one unread-state loss of [`project_without_blobs`],
/// which projects no evaluation, where the items `stateless` store no state id.
#[track_caller]
fn unread_message(design: &mut Design, stateless: &[u64]) -> String {
    let losses = project_without_blobs(design, &stateless_tails(stateless));
    assert!(design.ir.design.evaluations.is_empty());
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(loss.code, F3dLossCode::HistoryStateUnread.kind());
    loss.message.clone()
}

#[test]
fn a_later_feature_that_changes_an_earlier_body_gives_each_earlier_state_its_own_records() {
    let design = design(&["a", "b", "c"], "c", vec![body("1", None)]);
    let head = Topology {
        bodies: vec![body("1", None)],
        points: vec![point("p", 3.0)],
        ..Topology::default()
    };
    let state = |x| Topology {
        bodies: vec![body("1", None)],
        points: vec![point("p", x)],
        ..Topology::default()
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
            head,
            vec![
                (want(2, &[]), Ok(records(state(2.0)))),
                (want(1, &[]), Ok(records(state(1.0)))),
            ],
        ))],
        &[Consumed::default()],
        &no_fidelity(),
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    let [b, a] = outcome.evaluations.as_slice() else {
        panic!("two evaluations: {:#?}", outcome.evaluations);
    };
    assert_eq!(b.of, after("b"));
    assert_eq!(a.of, after("a"));
    assert_eq!(
        b.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str),
        Some("f3d:asm:state#2")
    );
    assert_eq!(
        a.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str),
        Some("f3d:asm:state#1")
    );
    let (base, delta) = content(b);
    assert_eq!(*base, StateBase::Current(design.scope.at.clone()));
    assert!(delta.records.bodies.is_empty());
    assert_eq!(delta.records.points, [point("p", 2.0)]);
    let (base, delta) = content(a);
    assert_eq!(*base, StateBase::Evaluation(b.id.clone()));
    assert_eq!(delta.records.points, [point("p", 1.0)]);
    assert!(delta.removed.is_empty());
}

#[test]
fn the_state_before_a_combine_holds_its_tool_body() {
    let design = design(&["a", "combine", "c"], "c", vec![body("1", None)]);
    let head = Topology {
        bodies: vec![body("1", None)],
        ..Topology::default()
    };
    let consumed = Consumed {
        placed: BTreeMap::from([(77, Some(1))]),
        ..Consumed::default()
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
            head.clone(),
            vec![
                (want(2, &[]), Ok(records(head.clone()))),
                (
                    want(1, &[77]),
                    Ok(records(Topology {
                        bodies: vec![body("1", None), body("tool", None)],
                        ..Topology::default()
                    })),
                ),
            ],
        ))],
        &[consumed],
        &no_fidelity(),
    );
    let [combine, a] = outcome.evaluations.as_slice() else {
        panic!("two evaluations: {:#?}", outcome.evaluations);
    };
    assert_eq!(combine.of, after("combine"));
    assert_eq!(*content(combine).1, StateDelta::default());
    assert_eq!(a.of, after("a"));
    assert_eq!(content(a).1.records.bodies, [body("tool", None)]);
    let [loss] = outcome.losses.as_slice() else {
        panic!("one loss: {:#?}", outcome.losses);
    };
    assert_eq!(loss.code, F3dLossCode::HistoryStateOwnerAssumed.kind());
    assert!(
        loss.message.contains("f3d:brep:entity#tool")
            && loss.message.contains(design.scope.definition.as_str())
            && !loss.message.contains("f3d:brep:entity#1"),
        "{}",
        loss.message
    );
}

#[test]
fn the_states_before_the_first_consumer_of_a_body_want_it_and_the_read_keeps_a_body_that_no_item_consumes(
) {
    let design = design(&["a", "b", "c", "d"], "d", Vec::new());
    let stored = [Stored {
        name: "BREP.x",
        states: &[1, 2, 3, 4],
    }];
    let (entries, _) = walk(
        &design,
        vec![
            bound(0, 1, None),
            bound(0, 2, Some(1)),
            bound(0, 3, Some(2)),
            bound(0, 4, Some(3)),
        ],
        &stored,
    );
    let Plan { planned, stop, .. } = plan_of(&entries, &stored);
    assert_eq!(stop, None);
    let consumed = Consumed {
        placed: BTreeMap::from([(5, Some(1)), (6, Some(2)), (7, None)]),
        ..Consumed::default()
    };
    assert_eq!(consumed.unconsumed(), BTreeSet::from([7]));
    assert_eq!(
        wants(&entries, &planned, &[consumed]),
        [
            vec![Some(want(3, &[]))],
            vec![Some(want(2, &[6]))],
            vec![Some(want(1, &[5, 6]))],
        ]
    );
}

#[test]
fn a_body_of_the_head_with_an_owner_that_no_item_consumes_charges_no_omission() {
    let definition =
        ProductDefinitionId::mint("test:design:definition#root").expect("identity grammar");
    let consumed = Consumed {
        placed: BTreeMap::from([(5, Some(1)), (7, None)]),
        unowned: BTreeSet::from([8]),
        ..Consumed::default()
    };
    let mut head = read(3, Topology::default(), Vec::new());
    head.read.head_consumed = BTreeMap::from([
        (5, body("consumed", None).id),
        (7, body("hidden", None).id),
        (8, body("unowned", None).id),
    ]);
    let [loss] = omitted(
        &definition,
        "BREP.x",
        &consumed,
        &head.read,
        Some(&definition),
    )
    .try_into()
    .expect("one loss");
    assert_eq!(loss.code, F3dLossCode::HistoryStateBodyOmitted.kind());
    assert!(
        loss.message.contains("f3d:brep:entity#unowned")
            && !loss.message.contains("f3d:brep:entity#hidden")
            && !loss.message.contains("f3d:brep:entity#consumed"),
        "{}",
        loss.message
    );
}

#[test]
fn each_item_steps_the_history_that_stores_its_state() {
    let design = design(&["a", "b", "c", "d"], "d", Vec::new());
    let in_x = |at| points(vec![point("x", at)]);
    let in_y = |at| points(vec![point("y", at)]);
    let outcome = run_unconsumed(
        &design,
        vec![
            bound(0, 1, None),
            bound(1, 2, None),
            bound(0, 3, Some(1)),
            bound(1, 4, Some(2)),
        ],
        &[
            Stored {
                name: "BREP.x",
                states: &[1, 3],
            },
            Stored {
                name: "BREP.y",
                states: &[2, 4],
            },
        ],
        &[
            Ok(read(
                3,
                in_x(3.0),
                vec![(want(1, &[]), Ok(records(in_x(1.0))))],
            )),
            Ok(read(
                4,
                in_y(4.0),
                vec![(want(2, &[]), Ok(records(in_y(2.0))))],
            )),
        ],
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    let [c, b, a] = evaluations_after(&outcome, ["c", "b", "a"]);
    assert_eq!(content(c).1.records.points, [point("y", 2.0)]);
    assert_eq!(content(b).1.records.points, [point("x", 1.0)]);
    assert!(content(a).1.records.points.is_empty());
    assert_eq!(content(a).1.removed, [RecordRef::Point(point("y", 0.0).id)]);
}

#[test]
fn a_body_before_the_first_item_of_a_history_is_charged() {
    let design = design(&["a", "b"], "b", vec![body("1", None)]);
    let stored = [Stored {
        name: "BREP.x.smbh",
        states: &[12, 13, 14],
    }];
    let (entries, _) = walk(
        &design,
        vec![bound(0, 13, Some(12)), bound(0, 14, Some(13))],
        &stored,
    );
    let losses = |held: &[i64]| {
        let held = held
            .iter()
            .map(|state| format!("f3d:asm:state#{state}"))
            .collect();
        let histories = histories(&stored);
        let starts = body_starts(&entries, &histories, &held);
        unstated_starts(&design.scope.definition, &entries, &histories, &starts)
    };
    assert!(losses(&[13, 14]).is_empty());
    let [loss] = losses(&[12, 13, 14]).try_into().expect("one loss");
    assert_eq!(loss.code, F3dLossCode::HistoryStateUnread.kind());
    for named in [
        design.scope.definition.as_str(),
        feature_id("a").as_str(),
        "state 12 of BREP.x.smbh",
    ] {
        assert!(loss.message.contains(named), "{}", loss.message);
    }
}

#[test]
fn a_first_item_whose_preceding_state_is_its_state_charges_no_body_before_it() {
    let design = design(&["a", "b", "c"], "c", vec![body("1", None)]);
    let stored = [
        Stored {
            name: "BREP.x.smbh",
            states: &[1, 2],
        },
        Stored {
            name: "BREP.y.smbh",
            states: &[4, 5],
        },
    ];
    let (entries, _) = walk(
        &design,
        vec![
            bound(0, 1, Some(1)),
            bound(1, 5, Some(4)),
            bound(0, 2, Some(1)),
        ],
        &stored,
    );
    let held = ["f3d:asm:state#1", "f3d:asm:state#4"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let histories = histories(&stored);
    let starts = body_starts(&entries, &histories, &held);
    let [loss] = unstated_starts(&design.scope.definition, &entries, &histories, &starts)
        .try_into()
        .expect("one loss");
    assert_eq!(loss.code, F3dLossCode::HistoryStateUnread.kind());
    assert!(
        loss.message.contains(&format!(
            "the state before feature {} is not stated: state 4 of BREP.y.smbh holds a body",
            feature_id("b")
        )),
        "{}",
        loss.message
    );
}

#[test]
fn a_state_that_several_histories_store_lies_in_the_history_its_scope_binds() {
    let histories = histories(&[
        Stored {
            name: "BREP.x",
            states: &[1, 2, 5],
        },
        Stored {
            name: "BREP.y",
            states: &[3, 5],
        },
    ]);
    let tail = |history| Tail {
        state: Some(5),
        previous: Some(3),
        flags: None,
        history,
        linked: &[],
        item: None,
    };
    assert_eq!(
        bind(&histories, &tail(Some("f3d:Breps/BREP.y:asm-history")), 5),
        bound(1, 5, Some(3))
    );
    assert_eq!(
        bind(&histories, &tail(Some("f3d:Breps/BREP.x:asm-history")), 5),
        bound(0, 5, Some(2))
    );
    assert_eq!(
        bind(&histories, &tail(None), 5),
        Kind::Ambiguous {
            state: 5,
            stored: vec![0, 1],
            previous: Some(3),
            contested: None,
        }
    );
    assert_eq!(bind(&histories, &tail(None), 2), bound(0, 2, Some(1)));
    assert!(matches!(
        bind(&histories, &tail(None), 4),
        Kind::Unresolved(_)
    ));
}

#[test]
fn a_stored_state_before_a_stateless_suffix_keeps_its_feature_key() {
    let (stored, reads) = two_state_fixture();
    let design = design(&["a", "b", "group"], "group", Vec::new());
    let outcome = run_unconsumed(
        &design,
        vec![bound(0, 1, None), bound(0, 2, Some(1)), Kind::NoState],
        &stored,
        &reads,
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    let [b, _] = evaluations_after(&outcome, ["b", "a"]);
    assert_eq!(content(b).0, &StateBase::Current(design.scope.at.clone()));
    let design = self::design(&["a", "u", "group"], "group", Vec::new());
    let outcome = run_unconsumed(
        &design,
        vec![bound(0, 1, None), Kind::NoState, Kind::NoState],
        &stored,
        &reads,
    );
    assert_eq!(outcome.evaluations.len(), 1);
    let [unread, tail] = outcome.losses.as_slice() else {
        panic!("two losses: {:#?}", outcome.losses);
    };
    assert_eq!(unread.code, F3dLossCode::HistoryStateUnread.kind());
    assert!(
        unread.message.contains(&feature_id("u").to_string()),
        "{unread:#?}"
    );
    assert_eq!(tail.code, F3dLossCode::HistoryStateTailAssumed.kind());
}

#[test]
fn the_one_item_with_no_scope_tail_between_two_items_whose_states_do_not_meet_takes_the_gap() {
    let design = design(&["a", "holes", "c"], "c", Vec::new());
    let at = |x| points(vec![point("p", x)]);
    let outcome = run(
        &design,
        vec![bound(0, 1, None), Kind::Tailless, bound(0, 3, Some(2))],
        &[Stored {
            name: "BREP.x",
            states: &[1, 2, 3],
        }],
        &[Ok(read(
            3,
            at(3.0),
            vec![
                (want(2, &[]), Ok(records(at(2.0)))),
                (want(1, &[]), Ok(records(at(1.0)))),
            ],
        ))],
        &[Consumed::default()],
        &no_fidelity(),
    );
    let [holes, a] = outcome.evaluations.as_slice() else {
        panic!("two evaluations: {:#?}", outcome.evaluations);
    };
    assert_eq!([&holes.of, &a.of], [&after("holes"), &after("a")]);
    assert_eq!(
        holes
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some("f3d:asm:state#2")
    );
    assert_eq!(content(holes).1.records.points, [point("p", 2.0)]);
    assert_eq!(content(a).1.records.points, [point("p", 1.0)]);
    let [loss] = outcome.losses.as_slice() else {
        panic!("one loss: {:#?}", outcome.losses);
    };
    assert_eq!(loss.code, F3dLossCode::HistoryStateInferred.kind());
    assert!(
        loss.message.contains(&format!(
            "the state after feature {} is taken to be state 2 of BREP.x",
            feature_id("holes")
        )),
        "{}",
        loss.message
    );
}

#[test]
fn the_one_item_with_no_scope_tail_after_the_last_item_of_a_history_takes_its_head() {
    let design = design(&["a", "holes"], "holes", Vec::new());
    let (entries, inferred) = walk(
        &design,
        vec![bound(0, 1, None), Kind::Tailless],
        &[Stored {
            name: "BREP.x",
            states: &[1, 2],
        }],
    );
    assert_eq!(entries[1].kind, bound(0, 2, Some(1)));
    assert!(entries[1].current && !entries[0].current);
    let [(1, why)] = inferred.as_slice() else {
        panic!("one placed state: {inferred:#?}");
    };
    assert!(why.contains("its state is the head"), "{why}");
}

#[test]
fn the_states_a_history_stores_above_its_last_item_put_the_current_position_at_the_scopes() {
    let design = design(&["a", "b", "c", "group"], "group", Vec::new());
    let stored = [
        Stored {
            name: "BREP.x",
            states: &[1, 2, 3],
        },
        Stored {
            name: "BREP.y",
            states: &[5],
        },
    ];
    let (entries, inferred) = walk(
        &design,
        vec![
            bound(0, 1, None),
            bound(0, 2, Some(1)),
            bound(1, 5, None),
            Kind::NoState,
        ],
        &stored,
    );
    assert!(inferred.is_empty());
    assert!(entries[3].current && entries[..3].iter().all(|entry| !entry.current));
    let Plan { planned, stop, .. } = plan_of(&entries, &stored);
    assert!(stop.is_none());
    assert_eq!(
        planned
            .iter()
            .map(|planned| planned.entry)
            .collect::<Vec<_>>(),
        [2, 1, 0]
    );
    assert_eq!(planned[0].targets, [Some(3), Some(5)]);
}

#[test]
fn two_items_with_no_scope_tail_in_one_gap_keep_the_states_around_it() {
    let design = design(&["a", "h", "i", "d"], "d", Vec::new());
    let stored = [Stored {
        name: "BREP.x",
        states: &[1, 2, 3, 4],
    }];
    let (entries, inferred) = walk(
        &design,
        vec![
            bound(0, 1, None),
            Kind::Tailless,
            Kind::Tailless,
            bound(0, 4, Some(3)),
        ],
        &stored,
    );
    assert!(inferred.is_empty());
    let Plan {
        planned,
        gaps,
        stop,
    } = plan_of(&entries, &stored);
    assert_eq!(stop, None);
    assert_eq!(
        planned,
        [Planned {
            entry: 0,
            targets: vec![Some(1)],
        }]
    );
    assert!(gaps.iter().all(|gap| gap.features.is_empty()));
    assert_eq!(
        unresolved(&design.scope.definition, &entries, &histories(&stored)).len(),
        2
    );
}

#[test]
fn a_grounding_and_a_rigid_group_change_no_state() {
    let native = |kind| FeatureOperation::Native {
        kind: CodecName::new(&cadmpeg_ir::codec_id!("f3d"), kind).expect("a codec name"),
        marker: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };
    for kind in ["Ground", "MotionLink", "Canvas"] {
        assert_eq!(role(&native(kind)), Role::Inert, "{kind}");
    }
    assert_eq!(role(&operation("group")), Role::Inert);
    let frame = role(&native("CoordinateSystem"));
    assert_eq!(frame.settled(None), Role::Inert);
    assert_eq!(frame.settled(Some(false)), Role::Inert);
    assert_eq!(frame.settled(Some(true)), Role::Geometry);
    for kind in ["RemoveInstance", "ExternalDerived"] {
        let existence = role(&native(kind));
        let stays = if kind == "ExternalDerived" {
            Role::Derive
        } else {
            Role::Existence
        };
        assert_eq!(existence.settled(None), stays, "{kind}");
        assert_eq!(existence.settled(Some(false)), Role::Assembly, "{kind}");
        assert_eq!(existence.settled(Some(true)), stays, "{kind}");
        for kind in [Kind::Tailless, bound(0, 1, None)] {
            assert_eq!(Moves::of(existence, &kind, true), Moves::Yes);
        }
    }
    assert_eq!(role(&native("NewComponent")), Role::Assembly);
    assert_eq!(role(&operation("joint")), Role::Assembly);
    assert_eq!(role(&operation("move")), Role::Move);
    assert!(Role::Move.moves(&Kind::NoState) && !Role::Move.moves(&bound(0, 1, None)));
    assert_eq!(role(&operation("extrude")), Role::Geometry);
}

#[test]
fn a_stated_joint_and_a_stated_rigid_group_keep_the_roles_of_their_families() {
    let pick = || {
        JointConnector::Entity(Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        })
    };
    let joint = FeatureOperation::Joint(Box::new(Joint {
        connectors: [pick(), pick()],
        kind: JointKind::Concentric,
        alignment: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    let group = FeatureOperation::RigidGroup(Box::new(RigidGroup {
        members: BTreeSet::new(),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    assert_eq!(role(&joint), role(&operation("joint")));
    let link = FeatureOperation::Joint(Box::new(Joint {
        connectors: [pick(), pick()],
        kind: JointKind::Coupling {
            coupling: Coupling::Gear {
                ratio: None,
                radii: [None, None],
            },
            joints: None,
        },
        alignment: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    assert_eq!(role(&link), Role::Inert);
    assert_eq!(role(&group), role(&operation("group")));
}

#[test]
fn the_attach_bound_covers_the_text_of_each_native_record() {
    let id = |name: &str| UnknownId::mint(format!("f3d:asm:record#{name}")).expect("an id");
    let records = vec![
        UnknownRecord::retained(id("plain"), 0, vec![1], Vec::new()),
        UnknownRecord::retained(
            id("linked"),
            0,
            vec![2],
            vec![
                "f3d:asm:record#plain".to_owned(),
                "f3d:brep:a\"b".to_owned(),
            ],
        ),
    ];
    let bound = attach_bound(&records).expect("a bound");
    let text = records
        .iter()
        .map(|record| {
            cadmpeg_core::json!({"id": record.id().as_str(), "links": record.links()})
                .to_string()
                .len()
        })
        .sum::<usize>();
    assert!(
        u64::try_from(text).expect("a length") <= bound,
        "{text} {bound}"
    );
    assert_eq!(attach_bound(&[]), Some(0));
}

#[test]
fn a_state_keeps_the_current_name_of_a_changed_entity_and_drops_that_of_a_removed_one() {
    let mut design = design(&["a", "b", "c"], "c", vec![body("1", None)]);
    let named = EntityRef::Body(body("1", None).id);
    let entry = NameEntry {
        name: None,
        native: None,
    };
    design.ir.design.names = BTreeMap::from([(named.clone(), entry)]).into();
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
            Topology {
                bodies: vec![body("1", None)],
                ..Topology::default()
            },
            vec![
                (
                    want(2, &[]),
                    Ok(records(Topology {
                        bodies: vec![body("1", Some("earlier"))],
                        ..Topology::default()
                    })),
                ),
                (want(1, &[]), Ok(records(Topology::default()))),
            ],
        ))],
        &[Consumed::default()],
        &no_fidelity(),
    );
    let [b, a] = outcome.evaluations.as_slice() else {
        panic!("two evaluations: {:#?}", outcome.evaluations);
    };
    assert!(content(b).1.names.is_empty());
    assert_eq!(content(a).1.names, BTreeMap::from([(named.clone(), None)]));
    let [loss] = outcome.losses.as_slice() else {
        panic!("one loss: {:#?}", outcome.losses);
    };
    assert_eq!(loss.code, F3dLossCode::HistoryStateNameInherited.kind());
    assert!(
        loss.message.contains(b.id.as_str()) && loss.message.contains(named.id()),
        "{}",
        loss.message
    );
}

/// A design whose one earlier state holds a surface whose record is the
/// native record `spline`, which the state holds with `bytes`.
fn surface_state(bytes: Vec<u8>) -> (Design, Vec<Result<HistoryRead, String>>, UnknownRecord) {
    let design = design(&["a", "c"], "c", Vec::new());
    let spline = UnknownId::mint("f3d:brep:spline#5").expect("identity grammar");
    let surface = Surface {
        id: SurfaceId::mint("f3d:brep:entity#s").expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: Some(spline.clone()),
        }),
        source_object: None,
    };
    let unknown = UnknownRecord::retained(spline, 0, bytes, Vec::new());
    let unreferenced = UnknownRecord::retained(
        UnknownId::mint("f3d:brep:spline#6").expect("identity grammar"),
        0,
        vec![9],
        Vec::new(),
    );
    let reads = vec![Ok(read(
        2,
        Topology::default(),
        vec![(
            want(1, &[]),
            Ok(StateRecords {
                projected_ends: 0,
                records: Topology {
                    surfaces: vec![surface],
                    ..Topology::default()
                },
                unknowns: vec![unknown.clone(), unreferenced],
                notes: Vec::new(),
                helix_axes_assumed: 0,
                sequence: 0,
                dirty: None,
                prior: None,
            }),
        )],
    ))];
    (design, reads, unknown)
}

#[test]
fn a_state_carries_the_native_records_its_records_reference() {
    let (design, reads, unknown) = surface_state(vec![1, 2, 3]);
    let outcome = run(
        &design,
        vec![bound(0, 1, None), bound(0, 2, Some(1))],
        &[Stored {
            name: "BREP.x",
            states: &[1, 2],
        }],
        &reads,
        &[Consumed::default()],
        &no_fidelity(),
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    assert_eq!(outcome.evaluations.len(), 1);
    assert_eq!(outcome.carried, [unknown]);
}

#[test]
fn a_state_whose_native_record_differs_from_the_documents_is_content_qualified() {
    let (design, reads, unknown) = surface_state(vec![1, 2, 3]);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("a context");
    let mut fidelity = no_fidelity();
    let document = UnknownRecord::retained(unknown.id().clone(), 0, vec![4], Vec::new());
    fidelity
        .attach_native_unknown_records(&mut CadIr::empty(), "f3d", vec![document], &ctx)
        .expect("the document's record");
    let outcome = run(
        &design,
        vec![bound(0, 1, None), bound(0, 2, Some(1))],
        &[Stored {
            name: "BREP.x",
            states: &[1, 2],
        }],
        &reads,
        &[Consumed::default()],
        &fidelity,
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    assert_eq!(outcome.evaluations.len(), 1);
    let digest = cadmpeg_ir::hash::sha256_hex(&[1, 2, 3]);
    let expected_id =
        UnknownId::mint(format!("{}.s{}", unknown.id(), &digest[..16])).expect("identity grammar");
    assert_eq!(outcome.carried.len(), 1);
    assert_eq!(outcome.carried[0].id(), &expected_id);
    assert_eq!(outcome.carried[0].data(), Some(&[1, 2, 3][..]));
    let (_, delta) = content(&outcome.evaluations[0]);
    assert_eq!(delta.records.surfaces.len(), 1);
    assert_eq!(
        delta.records.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: Some(expected_id),
        })
    );
}

#[test]
fn a_state_whose_unavailable_native_record_differs_from_the_documents_ends_the_states() {
    let (design, mut reads, unknown) = surface_state(vec![1, 2, 3]);
    if let Ok(read) = &mut reads[0] {
        let (_, state) = &mut read.states[0];
        if let Ok(records) = state {
            records.unknowns[0] = UnknownRecord::unavailable(
                unknown.id().clone(),
                0,
                3,
                cadmpeg_ir::hash::sha256_hex(&[1, 2, 3]),
                Vec::new(),
            );
        }
    }
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("a context");
    let mut fidelity = no_fidelity();
    let document = UnknownRecord::retained(unknown.id().clone(), 0, vec![4], Vec::new());
    fidelity
        .attach_native_unknown_records(&mut CadIr::empty(), "f3d", vec![document], &ctx)
        .expect("the document's record");
    let outcome = run(
        &design,
        vec![bound(0, 1, None), bound(0, 2, Some(1))],
        &[Stored {
            name: "BREP.x",
            states: &[1, 2],
        }],
        &reads,
        &[Consumed::default()],
        &fidelity,
    );
    assert!(outcome.evaluations.is_empty());
    assert!(outcome.carried.is_empty());
    let [loss] = outcome.losses.as_slice() else {
        panic!("one loss: {:#?}", outcome.losses);
    };
    assert!(
        loss.message.contains(unknown.id().as_str()),
        "{}",
        loss.message
    );
}

#[test]
fn the_walk_of_a_history_starts_at_the_state_after_its_last_item() {
    let design = design(&["a", "b", "c", "d", "e"], "e", Vec::new());
    let at = |x| points(vec![point("p", x)]);
    let outcome = run(
        &design,
        vec![
            bound(0, 3, Some(2)),
            bound(0, 4, Some(3)),
            bound(0, 5, Some(4)),
            bound(0, 6, Some(5)),
            Kind::NoState,
        ],
        &[Stored {
            name: "BREP.x",
            states: &[2, 3, 4, 5, 6, 7],
        }],
        &[Ok(read(
            7,
            at(7.0),
            vec![
                (want(6, &[]), Ok(records(at(6.0)))),
                (want(5, &[]), Ok(records(at(5.0)))),
                (want(4, &[]), Ok(records(at(4.0)))),
                (want(3, &[]), Ok(records(at(3.0)))),
            ],
        ))],
        &[Consumed::default()],
        &no_fidelity(),
    );
    let [loss] = outcome.losses.as_slice() else {
        panic!("one loss: {:#?}", outcome.losses);
    };
    assert_eq!(loss.code, F3dLossCode::HistoryStateTailAssumed.kind());
    assert!(
        loss.message.contains("the states 7 of BREP.x")
            && loss
                .message
                .contains(&format!("after state 6 of feature {}", feature_id("d"))),
        "{}",
        loss.message
    );
    let [d, c, b, a] = outcome.evaluations.as_slice() else {
        panic!("four evaluations: {:#?}", outcome.evaluations);
    };
    assert_eq!(
        [&d.of, &c.of, &b.of, &a.of],
        [&after("d"), &after("c"), &after("b"), &after("a")]
    );
    assert_eq!(
        d.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str),
        Some("f3d:asm:state#6")
    );
    let (base, delta) = content(d);
    assert_eq!(*base, StateBase::Current(design.scope.at.clone()));
    assert_eq!(delta.records.points, [point("p", 6.0)]);
    assert_eq!(content(c).1.records.points, [point("p", 5.0)]);
    assert_eq!(content(a).1.records.points, [point("p", 3.0)]);
}

#[test]
fn the_walk_of_each_history_starts_at_the_state_after_its_last_item() {
    let design = design(&["a", "b", "c", "d"], "d", Vec::new());
    let in_x = |at| points(vec![point("x", at)]);
    let in_y = |at| points(vec![point("y", at)]);
    let outcome = run_unconsumed(
        &design,
        vec![
            bound(0, 3, Some(2)),
            bound(1, 2, None),
            bound(0, 4, Some(3)),
            bound(1, 3, Some(2)),
        ],
        &[
            Stored {
                name: "BREP.x",
                states: &[2, 3, 4, 5],
            },
            Stored {
                name: "BREP.y",
                states: &[2, 3, 4],
            },
        ],
        &[
            Ok(read(
                5,
                in_x(5.0),
                vec![(want(3, &[]), Ok(records(in_x(3.0))))],
            )),
            Ok(read(
                4,
                in_y(4.0),
                vec![(want(2, &[]), Ok(records(in_y(2.0))))],
            )),
        ],
    );
    assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
    let [c, b, a] = evaluations_after(&outcome, ["c", "b", "a"]);
    assert_eq!(content(c).1.records.points, [point("y", 2.0)]);
    assert_eq!(content(b).1.records.points, [point("x", 3.0)]);
    assert!(content(a).1.records.points.is_empty());
    assert_eq!(content(a).1.removed, [RecordRef::Point(point("y", 0.0).id)]);
}

#[test]
fn an_admission_note_of_a_record_that_a_state_states_charges_a_loss_keyed_by_its_evaluation() {
    let design = design(&["a", "b", "c"], "c", Vec::new());
    let note = |name: &str| Note::SpringPcurve {
        curve: point(name, 0.0).id.as_str().to_owned(),
    };
    let state = StateRecords {
        projected_ends: 0,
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

/// A member scope reads the histories of the member's own document, not of
/// the document whose xref table holds the member's `File` definition.
#[test]
fn a_member_scope_reads_the_histories_of_its_own_document() {
    assert_eq!(super::history_prefix("f3d:model:component#root"), "");
    assert_eq!(
        super::history_prefix("f3d:xref:product-definition#part.f3d"),
        "part.f3d@"
    );
    assert_eq!(
        super::history_prefix("f3d:outer.f3d@xref:product-definition#inner.f3d"),
        "inner.f3d@"
    );
    assert_eq!(
        super::history_prefix("f3d:outer.f3d@model:component#part"),
        "outer.f3d@"
    );
}

mod current_body;
mod geometric_relationship;
mod inert_forwarding;
