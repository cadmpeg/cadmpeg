// SPDX-License-Identifier: Apache-2.0
//! The poses and the assumed-poses loss of a scope whose operation tables
//! state the poses of a placed instance (`f3d.md` §1.4, "Occurrence poses
//! through the timeline").

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::assembly::Place;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{Anchor, OccurrencePath, PathStep, Picks, Selection, StepRef};
use cadmpeg_ir::ids::{Identity, OccurrenceId};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::transform::Transform;

use cadmpeg_ir::design::ops::shared::{JointConnector, JointKind};

use super::*;
use crate::design_v11::records::Records;
use crate::design_v11::state_poses;
use crate::xref::operation_pose::{agree, PoseEntry, PoseHistory, StreamPoseHistories};

/// The native id, the record, and the number of the placed occurrence.
const NATIVE: &str = "f3d:design:occurrence#500";
const RECORD: u64 = 500;
const NUMBER: u32 = 7;

const STATES: &[i64] = &[1, 2, 3, 4];

type Items<'a> = &'a [(&'a str, FeatureOperation)];

fn occurrence() -> OccurrenceId {
    OccurrenceId::mint("f3d:model:occurrence#part").expect("identity grammar")
}

/// The rows of a translation of `x` along X.
fn shifted(x: f64) -> [[f64; 4]; 4] {
    [
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// A translation of `x` millimetres along X.
fn millimetres(x: f64) -> Transform {
    let [first, second, third, _] = shifted(x);
    Transform::affine([first, second, third]).expect("an affine transform")
}

/// A body feature, which stores a history state.
fn extrude() -> FeatureOperation {
    operation("extrude")
}

fn native(kind: &str) -> FeatureOperation {
    FeatureOperation::Native {
        kind: CodecName::new(&cadmpeg_ir::codec_id!("f3d"), kind).expect("a codec name"),
        marker: None,
        geometry: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }
}

/// The item of kind `item_kind` that names the occurrence.
fn place(item_kind: &str) -> FeatureOperation {
    place_of(occurrence(), item_kind)
}

fn place_of(occurrence: OccurrenceId, item_kind: &str) -> FeatureOperation {
    let item_kind = NonBlankString::new(item_kind).expect("a kind");
    FeatureOperation::Place(Box::new(Place {
        source_settings: BTreeMap::from([(
            cadmpeg_ir::codec_name!("f3d:item_kind"),
            NativeOption::Text(Dimension::Literal(item_kind)),
        )]),
        ..Place::new(occurrence)
    }))
}

/// The document of the timeline `items` with the evaluations of its states
/// before the operation tables are read. The last item holds the current
/// state.
fn evaluated(items: Items<'_>) -> (Design, Outcome) {
    let names = items.iter().map(|(name, _)| *name).collect::<Vec<_>>();
    let last = *names.last().expect("an item");
    let mut design = design(&names, last, Vec::new());
    let mut kinds = Vec::new();
    let mut state = 0;
    for (feature, (_, operation)) in design.ir.design.features.iter_mut().zip(items) {
        feature.definition.operation = operation.clone();
        kinds.push(if role(operation) == Role::Geometry {
            state += 1;
            bound(0, state, (state > 1).then_some(state - 1))
        } else {
            Kind::NoState
        });
    }
    let at = |state: i64| points(vec![point(&format!("p{state}"), 0.0)]);
    let stored = kinds
        .iter()
        .filter(|kind| matches!(kind, Kind::Bound { .. }))
        .count();
    let outcome = run(
        &design,
        kinds,
        &[Stored {
            name: "BREP.x",
            states: &STATES[..stored],
        }],
        &[Ok(read(
            state,
            at(state),
            (1..state)
                .rev()
                .map(|state| (want(state, &[]), Ok(records(at(state)))))
                .collect(),
        ))],
        &[Consumed::default()],
        &no_fidelity(),
    );
    (design, outcome)
}

/// The evaluations and the assumed-poses loss after the operation tables are
/// read.
struct Posed {
    evaluations: Vec<Evaluation>,
    loss: Option<String>,
    /// The losses of the states with the pose of a table that is not used.
    unproven: Vec<String>,
    /// The loss of the entries with the flag pair `00 00`.
    flags: Option<String>,
}

/// Reads one operation table, whose entries give the occurrence the X
/// translations `entries` in millimetres at the named items, into the states
/// of `items`. The last entry is the current placement.
fn posed(evaluated: (Design, Outcome), entries: &[(&str, f64)]) -> Posed {
    let (_, current) = entries.last().expect("an entry");
    posed_at(evaluated, Some(entries), *current, None)
}

/// [`posed_with`] where every entry has the flag pair `01 00`.
fn posed_at(
    evaluated: (Design, Outcome),
    entries: Option<&[(&str, f64)]>,
    current: f64,
    inner: Option<Inner<'_>>,
) -> Posed {
    posed_with(evaluated, entries, current, inner, &[])
}

/// The entries of the table of an occurrence inside the placed one, in the
/// root frame, and its current local placement, in millimetres along X.
type Inner<'a> = (&'a [(&'a str, f64)], f64);

fn inner_occurrence() -> OccurrenceId {
    OccurrenceId::mint("f3d:model:occurrence#inner").expect("identity grammar")
}

/// [`posed`] with the current placement `current` in millimetres, a table only
/// where `entries` has one, and an occurrence `inner` inside the placed one.
/// The entries of the items `unsettled` have the flag pair `00 00`.
fn posed_with(
    evaluated: (Design, Outcome),
    entries: Option<&[(&str, f64)]>,
    current: f64,
    inner: Option<Inner<'_>>,
    unsettled: &[&str],
) -> Posed {
    posed_beside(evaluated, entries, current, inner, unsettled, None)
}

/// [`posed_with`] with the operation table `further` after the others.
fn posed_beside(
    (mut design, outcome): (Design, Outcome),
    entries: Option<&[(&str, f64)]>,
    current: f64,
    inner: Option<Inner<'_>>,
    unsettled: &[&str],
    further: Option<PoseHistory>,
) -> Posed {
    const INNER_NATIVE: &str = "f3d:design:occurrence#501";
    let part = ProductDefinitionId::mint("test:design:definition#part").expect("identity grammar");
    let mut root = ProductDefinition::new(design.scope.definition.clone(), Storage::Embedded);
    root.occurrences = vec![occurrence()];
    let mut placed = Occurrence::new(occurrence(), part.clone(), Some(millimetres(current)));
    placed.native_ref = Some(Identity::new(NATIVE).expect("identity grammar"));
    let mut part = ProductDefinition::new(part, Storage::Embedded);
    design.ir.model.occurrences = vec![placed];
    if let Some((_, local)) = inner {
        let leaf =
            ProductDefinitionId::mint("test:design:definition#leaf").expect("identity grammar");
        let mut placed =
            Occurrence::new(inner_occurrence(), leaf.clone(), Some(millimetres(local)));
        placed.native_ref = Some(Identity::new(INNER_NATIVE).expect("identity grammar"));
        design.ir.model.occurrences.push(placed);
        part.occurrences = vec![inner_occurrence()];
        design.ir.model.product_definitions = vec![ProductDefinition::new(leaf, Storage::Embedded)];
    }
    design.ir.model.product_definitions.extend([root, part]);

    let history = |path_numbers: Vec<u32>, entries: &[(&str, f64)]| PoseHistory {
        path_record_indices: Vec::new(),
        path_numbers,
        cursor: entries.len().checked_sub(1),
        entries: entries
            .iter()
            .map(|(name, x)| {
                let (_, record) = &design.scope.items[&feature_id(name)];
                // The table stores centimetres.
                let entry = PoseEntry::of_operation(*record, shifted(x / 10.0));
                if unsettled.contains(name) {
                    entry.with_unsettled_flags()
                } else {
                    entry
                }
            })
            .collect(),
    };
    let mut tables = Records::default();
    tables.pose_histories.insert(
        STREAM.to_owned(),
        StreamPoseHistories {
            histories: entries
                .map(|entries| history(vec![NUMBER], entries))
                .into_iter()
                .chain(inner.map(|(entries, _)| history(vec![NUMBER, NUMBER + 1], entries)))
                .chain(further)
                .collect(),
            unread: 0,
            numbers: BTreeMap::from([(NUMBER, RECORD), (NUMBER + 1, RECORD + 1)]),
            occurrences: BTreeMap::from([
                (RECORD, NATIVE.to_owned()),
                (RECORD + 1, INNER_NATIVE.to_owned()),
            ]),
        },
    );

    let assumed = F3dLossCode::HistoryStatePosesAssumed.kind();
    let before = outcome.evaluations;
    let mut losses = outcome.losses;
    assert_eq!(
        losses.iter().filter(|loss| loss.code == assumed).count(),
        1,
        "{losses:#?}"
    );
    let others = losses
        .iter()
        .filter(|loss| loss.code != assumed)
        .cloned()
        .collect::<Vec<_>>();
    design.ir.design.evaluations.clone_from(&before);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("a context");
    state_poses::state(
        &ctx,
        &mut design.ir,
        &tables,
        (&design.scope, &outcome.pose_gap),
        &mut losses,
    );

    let evaluations = design.ir.design.evaluations;
    let mut unposed = evaluations.clone();
    for evaluation in &mut unposed {
        let content = evaluation.content.as_mut().expect("a stored state");
        content.delta.poses.clear();
    }
    assert_eq!(unposed, before, "the tables change the poses alone");
    let (found, kept) = losses
        .into_iter()
        .partition::<Vec<_>, _>(|loss| loss.code == assumed);
    let (mut flags, kept) = kept
        .into_iter()
        .partition::<Vec<_>, _>(|loss| loss.code == F3dLossCode::OperationPoseFlagsAssumed.kind());
    assert_eq!(kept, others);
    let flags_loss = flags.pop().map(|loss| loss.message);
    assert!(flags.is_empty(), "{flags:#?}");
    let (mut found, unproven) = found
        .into_iter()
        .map(|loss| loss.message)
        .partition::<Vec<_>, _>(|message| message.contains("take the current membership"));
    let loss = found.pop();
    assert!(found.is_empty(), "{found:#?}");
    Posed {
        evaluations,
        loss,
        unproven,
        flags: flags_loss,
    }
}

impl Posed {
    fn evaluation(&self, name: &str) -> &Evaluation {
        self.evaluations
            .iter()
            .find(|evaluation| evaluation.of == after(name))
            .unwrap_or_else(|| panic!("no evaluation after {name}"))
    }

    /// The poses that the state of `evaluation` holds.
    fn poses(&self, evaluation: &Evaluation) -> BTreeMap<OccurrencePath, Transform> {
        let (base, delta) = content(evaluation);
        let mut poses = match base {
            StateBase::Evaluation(base) => self.poses(
                self.evaluations
                    .iter()
                    .find(|evaluation| evaluation.id == *base)
                    .expect("the base evaluation"),
            ),
            StateBase::Current(_) | StateBase::Empty => BTreeMap::new(),
        };
        for (path, pose) in &delta.poses {
            match pose {
                Some(pose) => {
                    poses.insert(path.clone(), *pose);
                }
                None => {
                    assert!(poses.remove(path).is_some(), "removes no pose of its base");
                }
            }
        }
        poses
    }

    /// Checks that the state after each item of `expected` holds this pose of
    /// the occurrence, or none where the occurrence stands at its current
    /// placement or does not exist.
    fn assert_poses(&self, expected: &[(&str, Option<f64>)]) {
        let path = OccurrencePath(vec![PathStep::new(StepRef::Occurrence(occurrence()))]);
        for (name, expected) in expected {
            let found = self.poses(self.evaluation(name));
            assert_eq!(
                found.len(),
                usize::from(expected.is_some()),
                "after {name}: {found:?}"
            );
            if let Some(x) = expected {
                assert!(
                    agree(found[&path], millimetres(*x)),
                    "after {name}: {found:?}, expected {x}"
                );
            }
        }
    }

    /// Checks that the loss names `item` as the one item whose change is not
    /// read.
    fn assert_unread(&self, item: &str) {
        let loss = self.loss.as_ref().expect("the assumed-poses loss");
        assert!(
            loss.contains(&format!(": features {} after them", feature_id(item))),
            "{loss}"
        );
    }
}

/// The states of a timeline where `operation` moves the occurrence from 50 to
/// 4 mm hold each pose, with no loss.
fn assert_moves(operation: FeatureOperation) {
    let posed = posed(
        evaluated(&[
            ("part", place("NewComponent")),
            ("a", extrude()),
            ("moved", operation),
            ("b", extrude()),
            ("c", extrude()),
        ]),
        &[("part", 50.0), ("moved", 4.0)],
    );
    posed.assert_poses(&[("a", Some(50.0)), ("moved", None), ("b", None)]);
    assert_eq!(posed.loss, None);
}

#[test]
fn an_entry_with_the_flag_pair_00_00_gives_its_pose_and_charges_the_pair() {
    let items = [
        ("part", place("NewComponent")),
        ("a", extrude()),
        ("moved", operation("joint")),
        ("b", extrude()),
        ("c", extrude()),
    ];
    let entries: &[(&str, f64)] = &[("part", 50.0), ("moved", 4.0)];
    let posed = posed_with(evaluated(&items), Some(entries), 4.0, None, &["part"]);
    posed.assert_poses(&[("a", Some(50.0)), ("moved", None), ("b", None)]);
    assert_eq!(posed.loss, None);
    let flags = posed.flags.expect("the loss of the flag pair");
    assert!(
        flags.starts_with("1 of the operation-table entries"),
        "{flags}"
    );

    // The states take no pose of a table that is not used: no table states the
    // poses of the occurrence that contains the inner one.
    let inner = Some((entries, 4.0));
    let unused = posed_with(evaluated(&items), None, 9.0, inner, &["part"]);
    assert_eq!(unused.flags, None);
    let settled = posed_with(evaluated(&items), Some(entries), 4.0, None, &[]);
    assert_eq!(settled.flags, None);

    // No state takes an entry that another one follows before the occurrence
    // exists.
    let items = [
        ("early", operation("joint")),
        ("part", place("NewComponent")),
        ("a", extrude()),
        ("moved", operation("joint")),
        ("b", extrude()),
        ("c", extrude()),
    ];
    let entries: &[(&str, f64)] = &[("early", 60.0), ("part", 50.0), ("moved", 4.0)];
    let taken = |unsettled: &[&str]| {
        let posed = posed_with(evaluated(&items), Some(entries), 4.0, None, unsettled);
        posed.assert_poses(&[("a", Some(50.0))]);
        posed.flags.is_some()
    };
    assert!(taken(&["part"]));
    assert!(!taken(&["early"]));
}

/// A second table of an instance leaves its poses open, also where the second
/// table states no pose that a state can take.
#[test]
fn a_second_table_of_the_occurrence_keeps_the_current_pose_and_the_loss() {
    let (design, outcome) = evaluated(&[
        ("part", place("NewComponent")),
        ("a", extrude()),
        ("moved", operation("joint")),
        ("b", extrude()),
        ("c", extrude()),
    ]);
    let (_, record) = &design.scope.items[&feature_id("moved")];
    let further = PoseHistory {
        path_record_indices: Vec::new(),
        path_numbers: vec![NUMBER],
        cursor: None,
        entries: vec![PoseEntry::of_operation(*record, shifted(0.9))],
    };
    let entries: &[(&str, f64)] = &[("part", 50.0), ("moved", 4.0)];
    let posed = posed_beside(
        (design, outcome),
        Some(entries),
        4.0,
        None,
        &[],
        Some(further),
    );
    posed.assert_poses(&[("a", None), ("moved", None), ("b", None)]);
    posed.assert_unread("moved");
}

#[test]
fn a_joint_moves_the_occurrence_from_its_item_on() {
    assert_moves(operation("joint"));
    let pick = || JointConnector::Entity(Selection::new(Anchor::Input, Picks::Unread));
    assert_moves(FeatureOperation::Joint(Box::new(Joint::new(
        [pick(), pick()],
        JointKind::Concentric,
    ))));
}

#[test]
fn a_geometric_relationship_moves_the_occurrence_from_its_item_on() {
    assert_moves(native("GeometricRelationship"));
}

#[test]
fn a_suppressed_capture_position_changes_no_pose_and_keeps_the_loss() {
    // A suppressed item has no entry in the table.
    let posed = posed(
        evaluated(&[
            ("part", place("NewComponent")),
            ("a", extrude()),
            ("position", native("Position")),
            ("b", extrude()),
            ("suppressed", native("Position")),
            ("c", extrude()),
        ]),
        &[("part", 50.0), ("position", 60.0)],
    );
    posed.assert_poses(&[
        ("a", Some(50.0)),
        ("position", None),
        ("b", None),
        ("suppressed", None),
    ]);
    posed.assert_unread("suppressed");
}

#[test]
fn a_component_made_after_a_body_has_no_pose_before_its_item() {
    for item_kind in ["NewComponent", "CopyPaste"] {
        let posed = posed(
            evaluated(&[
                ("a", extrude()),
                ("part", place(item_kind)),
                ("b", extrude()),
                ("joint", operation("joint")),
                ("c", extrude()),
            ]),
            &[("part", 50.0), ("joint", 4.0)],
        );
        posed.assert_poses(&[
            ("a", None),
            ("part", Some(50.0)),
            ("b", Some(50.0)),
            ("joint", None),
        ]);
        assert_eq!(posed.loss, None, "{item_kind}");
    }
}

#[test]
fn a_body_moved_to_a_new_component_keeps_its_owner_in_each_state() {
    // The item of the move stores the history state of its Base Feature. The
    // state before it names the root component as the owner of the body.
    let (design, mut outcome) = evaluated(&[
        ("part", place("NewComponent")),
        ("a", extrude()),
        ("transfer", native("BaseFeature")),
        ("joint", operation("joint")),
        ("c", extrude()),
    ]);
    let owners = BTreeMap::from([(body("1", None).id, Some(design.scope.definition.clone()))]);
    outcome
        .evaluations
        .iter_mut()
        .find(|evaluation| evaluation.of == after("a"))
        .and_then(|evaluation| evaluation.content.as_mut())
        .expect("the state before the move")
        .delta
        .owners
        .clone_from(&owners);
    let posed = posed((design, outcome), &[("part", 50.0), ("joint", 4.0)]);
    posed.assert_poses(&[("a", Some(50.0)), ("transfer", Some(50.0)), ("joint", None)]);
    assert_eq!(content(posed.evaluation("a")).1.owners, owners);
    assert_eq!(posed.loss, None);
}

#[test]
fn a_body_transfer_that_stores_no_history_state_keeps_the_loss() {
    let posed = posed(
        evaluated(&[
            ("part", place("NewComponent")),
            ("a", extrude()),
            ("transfer", native("BodyToComponent")),
            ("joint", operation("joint")),
            ("c", extrude()),
        ]),
        &[("part", 50.0), ("joint", 4.0)],
    );
    posed.assert_unread("transfer");
}

#[test]
fn a_cut_and_paste_keeps_the_loss() {
    // The item gives the occurrence another owner, which no table states.
    for cut in [place("CutPaste"), native("CutPaste")] {
        let posed = posed(
            evaluated(&[
                ("part", place("NewComponent")),
                ("a", extrude()),
                ("cut", cut),
                ("b", extrude()),
                ("joint", operation("joint")),
                ("c", extrude()),
            ]),
            &[("part", 50.0), ("cut", 60.0), ("joint", 4.0)],
        );
        posed.assert_unread("cut");
    }
}

#[test]
fn a_cut_and_paste_that_is_the_first_item_of_its_occurrence_keeps_the_loss() {
    let posed = posed(
        evaluated(&[
            ("a", extrude()),
            ("cut", place("CutPaste")),
            ("b", extrude()),
            ("joint", operation("joint")),
            ("c", extrude()),
        ]),
        &[("cut", 60.0), ("joint", 4.0)],
    );
    posed.assert_unread("cut");
}

/// Checks that the one loss of `posed` beside that of the earlier states names
/// the states after the items `named` and none of the others, for `reason`.
fn assert_unproven(posed: &Posed, named: &[&str], reason: &str) {
    let [message] = posed.unproven.as_slice() else {
        panic!("one loss: {:#?}", posed.unproven);
    };
    for name in ["a", "joint", "b", "c"] {
        assert_eq!(
            message.contains(feature_id(name).as_str()),
            named.contains(&name),
            "{name}: {message}"
        );
    }
    assert!(message.contains(reason), "{message}");
}

#[test]
fn a_move_that_no_item_holds_changes_the_current_state_alone() {
    const MOVED: &str = "in a move that no item holds";
    let items = [
        ("part", place("NewComponent")),
        ("inner", place_of(inner_occurrence(), "NewComponent")),
        ("a", extrude()),
        ("joint", operation("joint")),
        ("b", extrude()),
        ("c", extrude()),
    ];
    let outer: &[_] = &[("part", 50.0), ("joint", 4.0)];
    let inner: &[_] = &[("inner", 55.0), ("joint", 9.0)];
    let outer_path = vec![PathStep::new(StepRef::Occurrence(occurrence()))];
    let mut inner_path = outer_path.clone();
    inner_path.push(PathStep::new(StepRef::Occurrence(inner_occurrence())));
    let paths = [outer_path, inner_path].map(OccurrencePath);
    let assert_held = |posed: &Posed, name: &str, expected: [Option<f64>; 2]| {
        let found = posed.poses(posed.evaluation(name));
        for (path, expected) in paths.iter().zip(expected) {
            match (found.get(path), expected) {
                (None, None) => {}
                (Some(pose), Some(x)) => {
                    assert!(agree(*pose, millimetres(x)), "after {name}: {pose:?}");
                }
                (pose, expected) => panic!("after {name}: {pose:?}, expected {expected:?}"),
            }
        }
    };

    // The last entry of the placed occurrence states 4 mm, and it stands at 9.
    let pending = posed_at(evaluated(&items), Some(outer), 9.0, None);
    pending.assert_poses(&[("a", Some(50.0)), ("joint", Some(4.0)), ("b", Some(4.0))]);
    // The item of the current state has no evaluation.
    assert!(pending
        .evaluations
        .iter()
        .all(|found| found.of != after("c")));
    let held = &["a", "joint", "b"];
    assert_unproven(&pending, held, MOVED);
    // The occurrence inside it moves with it, or alone.
    let carried = posed_at(evaluated(&items), Some(outer), 9.0, Some((inner, 5.0)));
    assert_held(&carried, "a", [Some(50.0), None]);
    assert_held(&carried, "b", [Some(4.0), None]);
    assert_eq!(carried.loss, None);
    assert_unproven(&carried, held, MOVED);
    let alone = posed_at(evaluated(&items), Some(outer), 4.0, Some((inner, 7.0)));
    assert_held(&alone, "a", [Some(50.0), Some(5.0)]);
    assert_held(&alone, "b", [None, Some(5.0)]);
    assert_unproven(&alone, held, MOVED);
    // Without a table of the placed occurrence, the inner one is not compared.
    let unread = posed_at(evaluated(&items), None, 4.0, Some((inner, 5.0)));
    assert_held(&unread, "b", [None, None]);
    let loss = unread
        .loss
        .as_ref()
        .expect("the loss of the earlier states");
    assert!(loss.contains(feature_id("joint").as_str()), "{loss}");
    assert_unproven(&unread, &["joint", "b"], "is not compared with that pose");

    let captured = posed_at(evaluated(&items), Some(outer), 4.0, Some((inner, 5.0)));
    assert!(captured.unproven.is_empty(), "{:#?}", captured.unproven);
    assert_eq!(captured.loss, None);
}
