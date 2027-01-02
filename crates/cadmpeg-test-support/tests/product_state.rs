// SPDX-License-Identifier: Apache-2.0
//! The resolvers of `cadmpeg-ir`, on documents whose product is written out by
//! hand.

#![cfg(test)]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::design::evaluation::Evaluation;
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::design::nested_override::RepresentationRef;
use cadmpeg_ir::design::refs::ConfigurationRef;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::queries::placed::{placed_instances, Visited};
use cadmpeg_ir::queries::presence::{Absence, Presence};
use cadmpeg_ir::queries::{
    CurrentDefinition, CurrentOccurrence, EditError, Placement, Shows, Standing, Unsettled,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::model::translate;
use cadmpeg_test_support::product_state::{
    arrangement, body, configuration, definition, documents, mark, marked_arrangements, occurrence,
    occurrence_path, ordered, pairs, partly_stated, shown, Instance, State, StatedProduct,
};

/// An instance as the resolvers state it.
#[derive(Debug, PartialEq)]
struct Resolved {
    path: OccurrencePath,
    prototype: ProductDefinitionId,
    placement: Option<Transform>,
    visible: bool,
    absence: Option<Absence>,
}

impl From<&Instance> for Resolved {
    fn from(instance: &Instance) -> Self {
        Self {
            path: instance.occurrence_path(),
            prototype: definition(instance.prototype),
            placement: instance.placement,
            visible: instance.visible,
            absence: instance.absence,
        }
    }
}

struct Asked<'ir> {
    ir: &'ir CadIr,
    configuration: Option<&'ir ConfigurationId>,
    poses: BTreeMap<OccurrencePath, Transform>,
    owners: BTreeMap<BodyId, ProductDefinitionId>,
}

impl<'ir> Asked<'ir> {
    fn new(ir: &'ir CadIr, state: Option<&'ir State>) -> Self {
        let current = || {
            ir.model
                .product_definitions
                .iter()
                .flat_map(|held| {
                    held.bodies
                        .iter()
                        .map(|body| (body.clone(), held.id.clone()))
                })
                .collect()
        };
        let (configuration, poses, owners) = match state {
            None => (None, BTreeMap::new(), current()),
            Some(State::Configuration(id)) => (Some(id), BTreeMap::new(), current()),
            Some(State::Evaluation(id)) => {
                let evaluation: &Evaluation = ir
                    .design
                    .evaluations
                    .iter()
                    .find(|evaluation| &evaluation.id == id)
                    .expect("the evaluation");
                let state = ir
                    .resolved_evaluation_state(id, &ResourceLimits::desktop())
                    .expect("a stored state");
                (
                    evaluation.configuration.as_ref(),
                    state.poses().clone(),
                    state.owners().clone(),
                )
            }
        };
        Self {
            ir,
            configuration,
            poses,
            owners,
        }
    }

    fn resolve(&self, path: &OccurrencePath) -> Resolved {
        let levels = self
            .ir
            .resolved_occurrences(path, self.configuration)
            .expect("resolves")
            .expect("a path of the document");
        let presence = Presence::new(self.ir);
        let ids = path.occurrence_ids().expect("occurrence steps");
        let placements = levels.iter().enumerate().map(|(at, level)| {
            let posed = OccurrencePath(path.0[..=at].to_vec());
            self.poses.get(&posed).copied().or(level.transform)
        });
        Resolved {
            path: path.clone(),
            prototype: levels.last().expect("a level").prototype.clone(),
            placement: placements
                .collect::<Option<Vec<_>>>()
                .map(|steps| composed(&steps)),
            visible: levels.iter().all(|level| level.visible != Some(false)),
            absence: ids.iter().zip(&levels).find_map(|(id, level)| {
                presence.absence_of(id, &level.prototype, level.suppressed)
            }),
        }
    }

    /// Every instance below the root definition, an outer one before those
    /// inside it.
    fn instances(&self) -> Vec<Resolved> {
        let held = |id: &ProductDefinitionId| {
            self.ir
                .model
                .product_definitions
                .iter()
                .find(|definition| &definition.id == id)
                .map(|definition| definition.occurrences.clone())
                .expect("a definition")
        };
        let mut pending = below(&[], held(&definition("root")));
        let mut instances = Vec::new();
        while let Some(path) = pending.pop() {
            let resolved = self.resolve(&path);
            pending.extend(below(&path.0, held(&resolved.prototype)));
            instances.push(resolved);
        }
        instances
    }

    fn shown(&self) -> Vec<(BodyId, Transform)> {
        let placed = self
            .instances()
            .into_iter()
            .filter(|instance| instance.absence.is_none())
            .filter_map(|instance| Some((instance.prototype, instance.placement?)))
            .flat_map(|(prototype, placement)| {
                self.owners
                    .iter()
                    .filter(move |(_, owner)| **owner == prototype)
                    .map(move |(body, _)| (body.clone(), placement))
            })
            .collect();
        ordered(placed)
    }
}

/// The paths of `occurrences` inside the instance at `path`, the last first.
fn below(path: &[PathStep], occurrences: Vec<OccurrenceId>) -> Vec<OccurrencePath> {
    occurrences
        .into_iter()
        .rev()
        .map(|id| {
            let step = PathStep::new(StepRef::Occurrence(id));
            OccurrencePath([path, &[step]].concat())
        })
        .collect()
}

fn composed(steps: &[Transform]) -> Transform {
    steps
        .iter()
        .try_fold(Transform::identity(), |place, step| place.compose(*step))
        .expect("a finite placement")
}

fn errors(ir: &CadIr) -> Vec<String> {
    validate_neutral(ir)
        .expect("validation")
        .findings
        .into_iter()
        .filter(|finding| finding.severity == Severity::Error)
        .map(|finding| finding.message)
        .collect()
}

#[test]
fn the_documents_are_valid() {
    let named = documents()
        .into_iter()
        .map(|stated| (stated.name, stated.ir));
    let paired = pairs()
        .into_iter()
        .flat_map(|pair| pair.sides.map(|(ir, _)| (pair.name, ir)));
    for (name, ir) in named.chain(paired) {
        assert_eq!(errors(&ir), Vec::<String>::new(), "{name}");
    }
}

#[test]
fn a_path_resolves_to_the_product_the_document_states() {
    for stated in documents() {
        let states = std::iter::once((None, &stated.current)).chain(
            stated
                .named
                .iter()
                .map(|(state, instances)| (Some(state), instances)),
        );
        for (state, expected) in states {
            let expected: Vec<Resolved> = expected.iter().map(Resolved::from).collect();
            assert_eq!(
                Asked::new(&stated.ir, state).instances(),
                expected,
                "{} {state:?}",
                stated.name
            );
        }
    }
}

#[test]
fn the_effective_resolvers_state_the_current_product() {
    for stated in documents() {
        for instance in &stated.current {
            let at = format!("{} {:?}", stated.name, instance.path);
            let path = instance.occurrence_path();
            assert_eq!(
                stated.ir.effective_transform(&path).expect("resolves"),
                instance.placement,
                "{at}"
            );
            let target = InstanceTarget {
                path: Some(path),
                ..InstanceTarget::new(AppearanceTarget::Definition(definition(instance.prototype)))
            };
            assert_eq!(
                stated.ir.effective_visibility(&target).expect("resolves"),
                instance.visible,
                "{at}"
            );
            assert_eq!(
                stated.ir.effective_suppression(&target).expect("resolves"),
                instance.absence.is_some(),
                "{at}"
            );
        }
    }
}

/// An instance as a walk of the product visits it.
#[derive(Debug, PartialEq)]
struct Seen {
    path: Vec<OccurrenceId>,
    prototype: ProductDefinitionId,
    placement: Option<Transform>,
    visible: bool,
    absence: Option<Absence>,
    /// Empty for an absent instance, which a walk does not go into.
    bodies: Vec<BodyId>,
}

fn ids(instance: &Instance) -> Vec<OccurrenceId> {
    instance.path.iter().map(|key| occurrence(key)).collect()
}

/// The instances that a walk visits: all but those inside an absent one.
fn visited(instances: &[Instance]) -> Vec<Seen> {
    let absent: Vec<_> = instances
        .iter()
        .filter(|instance| instance.absence.is_some())
        .map(|instance| instance.path)
        .collect();
    let inside_absent = |path: &[&str]| {
        absent
            .iter()
            .any(|above| above.len() < path.len() && path.starts_with(above))
    };
    instances
        .iter()
        .filter(|instance| !inside_absent(instance.path))
        .map(|instance| Seen {
            path: ids(instance),
            prototype: definition(instance.prototype),
            placement: instance.placement,
            visible: instance.visible,
            absence: instance.absence,
            bodies: match instance.absence {
                Some(_) => Vec::new(),
                None => instance.bodies.iter().map(|key| body(key)).collect(),
            },
        })
        .collect()
}

fn settled<T>(value: Standing<'_, T>) -> T {
    match value {
        Standing::Settled(value) => value,
        Standing::Open { reason, .. } => panic!("{reason}"),
    }
}

/// The occurrences of a definition, the last first.
fn inside<'ir>(held: &CurrentDefinition<'ir>) -> Vec<CurrentOccurrence<'ir>> {
    held.occurrences.iter().rev().copied().collect()
}

/// What a walk of `ir` meets, with the records that leave some of it open.
fn walked(ir: &CadIr) -> (Vec<Seen>, BTreeSet<&str>) {
    let products = ir.current_products();
    let root = products
        .tops
        .iter()
        .map(|&top| &products.definitions[top])
        .find(|top| top.stored.is_root())
        .expect("the root definition");
    let identity = Some(Transform::identity());
    let mut pending: Vec<_> = inside(root)
        .into_iter()
        .map(|child| (Vec::new(), identity, true, child))
        .collect();
    let mut seen = Vec::new();
    let mut open = BTreeSet::new();
    while let Some((mut path, above, shown, held)) = pending.pop() {
        path.push(held.stored.id.clone());
        open.extend(held.state.reason().map(Unsettled::record));
        let held = held.state.or_as_held();
        let placement = match (above, held.placement) {
            (Some(above), Placement::At(at)) => Some(composed(&[above, at])),
            _ => None,
        };
        let visible = shown && held.visible != Some(false);
        let (absence, bodies) = match held.shows {
            Shows::Nothing(absence) => (Some(absence), Vec::new()),
            Shows::Definition(entry) => {
                let entry = &products.definitions[entry];
                assert_eq!(&entry.stored.id, held.prototype);
                pending.extend(
                    inside(entry)
                        .into_iter()
                        .map(|child| (path.clone(), placement, visible, child)),
                );
                open.extend(entry.bodies.reason().map(Unsettled::record));
                (None, entry.bodies.or_as_held().to_vec())
            }
            Shows::Unheld | Shows::Cyclic => panic!("{path:?} shows a definition"),
        };
        seen.push(Seen {
            path,
            prototype: held.prototype.clone(),
            placement,
            visible,
            absence,
            bodies,
        });
    }
    (seen, open)
}

#[test]
fn a_walk_of_the_current_products_meets_the_product_the_document_states() {
    for stated in documents() {
        let expected = (visited(&stated.current), BTreeSet::new());
        assert_eq!(walked(&stated.ir), expected, "{}", stated.name);
    }
}

/// The instances of `stated` that are in the product, as
/// [`placed_instances`] lists them, with the records that leave some of them
/// open.
fn placed(stated: &StatedProduct) -> (Vec<Seen>, BTreeSet<&str>) {
    let mut seen = Vec::new();
    let mut open = BTreeSet::new();
    let bodies = placed_instances(&stated.ir, &mut |visited| {
        open.extend(visited.reason().map(Unsettled::record));
        match visited.or_as_held() {
            Visited::Placed(placed) if placed.chain.is_empty() => {}
            Visited::Placed(placed) => seen.push(Seen {
                path: placed.chain.iter().map(|id| (*id).clone()).collect(),
                prototype: placed.definition.clone(),
                placement: match placed.placement.unstated() {
                    None => Some(placed.placement.or_from_origins()),
                    Some(_) => None,
                },
                visible: placed.visible,
                absence: None,
                bodies: Vec::new(),
            }),
            Visited::Absent { chain, absence } => {
                let path: Vec<_> = chain.iter().map(|id| (*id).clone()).collect();
                let mut of_document = stated.current.iter();
                let stated = of_document.find(|instance| ids(instance) == path);
                assert_eq!(stated.expect("an instance").absence, Some(absence));
            }
        }
    })
    .expect("the instances resolve");
    for instance in bodies {
        open.extend(instance.reason().map(Unsettled::record));
        let instance = instance.or_as_held();
        let mut holders = seen.iter_mut();
        let holder = holders.find(|held| instance.chain.iter().copied().eq(held.path.iter()));
        let holder = holder.expect("the instance of a body");
        holder.bodies.push(instance.body.clone());
    }
    (seen, open)
}

fn in_the_product(stated: &StatedProduct) -> Vec<Seen> {
    let mut expected = visited(&stated.current);
    expected.retain(|instance| instance.absence.is_none());
    expected
}

#[test]
fn the_placed_instances_are_the_product_the_document_states() {
    for stated in documents() {
        let expected = (in_the_product(&stated), BTreeSet::new());
        assert_eq!(placed(&stated), expected, "{}", stated.name);
    }
}

/// A marked record leaves values open and keeps what it states (§3.4, §5.11),
/// so the product as the records hold it is the one that the document without
/// the marks shows.
#[test]
fn a_document_with_marked_records_holds_the_product_that_they_state() {
    let root = definition("root");
    for (stated, marked) in partly_stated() {
        let at = format!("{}: {marked:?}", stated.name);
        assert_eq!(errors(&stated.ir), Vec::<String>::new(), "{at}");
        let (walk, open) = walked(&stated.ir);
        assert_eq!(walk, visited(&stated.current), "{at}");
        assert!(open.iter().all(|id| marked.contains(*id)), "{at}: {open:?}");
        let (instances, left) = placed(&stated);
        assert_eq!(instances, in_the_product(&stated), "{at}");
        assert_eq!(left, open, "{at}");
        for instance in &stated.current {
            let ids = ids(instance);
            let ids: Vec<_> = ids.iter().collect();
            let named = stated.ir.current_instance(&ids).expect("an instance");
            let reason = named.shown.reason();
            assert!(reason.is_some() || !marked.contains(root.as_str()), "{at}");
            let steps = named.shown.or_as_held().placements;
            let steps = steps.iter().map(|placement| match placement {
                Placement::At(at) => Some(*at),
                Placement::Unstated => None,
            });
            let steps: Option<Vec<_>> = steps.collect();
            let placement = steps.map(|steps| composed(&steps));
            assert_eq!(placement, instance.placement, "{at}");
            let refused = stated.ir.effective_transform(&instance.occurrence_path());
            assert_eq!(refused.err(), reason.map(EditError::from), "{at}");
        }
    }
}

fn stated_product(name: &str) -> StatedProduct {
    let mut documents = documents().into_iter();
    documents
        .find(|stated| stated.name == name)
        .expect("the document")
}

#[test]
fn an_instance_without_a_placement_names_the_occurrence_that_states_none() {
    let stated = stated_product("an unstated placement");
    let instances = placed_instances(&stated.ir, &mut |_| {}).expect("the instances resolve");
    let found: Vec<_> = instances
        .into_iter()
        .map(settled)
        .map(|instance| {
            let last = (*instance.chain.last().expect("a placed body")).clone();
            let unstated = instance.placement.unstated().cloned();
            let [x, ..] = instance.placement.or_from_origins().affine_rows();
            (last, unstated, x[3])
        })
        .collect();
    let arm = Some(occurrence("arm-1"));
    assert_eq!(
        found,
        [
            (occurrence("arm.short"), arm.clone(), 0.0),
            (occurrence("arm.tall"), arm, 40.0),
            (occurrence("short-1"), None, 0.0),
        ]
    );
}

/// The record that leaves each instance of `ir` open, by the last step of its
/// path, with whether the instance is in the product as the records hold it.
fn open_by(ir: &CadIr) -> Vec<(Vec<OccurrenceId>, bool, Option<Unsettled<'_>>)> {
    let mut seen = Vec::new();
    let bodies = placed_instances(ir, &mut |visited| {
        let reason = visited.reason();
        let (chain, held) = match visited.or_as_held() {
            Visited::Placed(placed) => (placed.chain, true),
            Visited::Absent { chain, .. } => (chain, false),
        };
        seen.push((chain.iter().copied().cloned().collect(), held, reason));
    })
    .expect("the instances resolve");
    for body in bodies {
        let of_body = body.reason();
        let chain = body.or_as_held().chain;
        let mut of_instance = seen.iter();
        let holder = of_instance
            .find(|(path, ..): &&(Vec<OccurrenceId>, _, _)| path.iter().eq(chain.iter().copied()));
        assert_eq!(holder.expect("its instance").2, of_body);
    }
    seen.sort_by(|left, right| left.0.cmp(&right.0));
    seen
}

fn path(keys: &[&str]) -> Vec<OccurrenceId> {
    keys.iter().map(|key| occurrence(key)).collect()
}

/// `arm-2` selects the marked configuration, which suppresses `arm.short`. What
/// else it states for the parts of `arm` is not known. The document settles
/// those of `arm-1` (§5.11).
#[test]
fn a_marked_configuration_leaves_open_what_resolves_through_it_alone() {
    let mut stated = stated_product("two instances in two configurations");
    mark(&mut stated.ir, "closed");
    let closed = configuration("closed");
    let open = Some(Unsettled::Configuration(&closed));
    assert_eq!(
        open_by(&stated.ir),
        [
            (path(&[]), true, None),
            (path(&["arm-1"]), true, None),
            (path(&["arm-1", "arm.short"]), true, None),
            (path(&["arm-1", "arm.tall"]), true, None),
            (path(&["arm-2"]), true, None),
            (path(&["arm-2", "arm.short"]), false, open),
            (path(&["arm-2", "arm.tall"]), true, open),
        ]
    );
    for (holder, reason) in [("arm-1", None), ("arm-2", open)] {
        let [holder, tall] = [holder, "arm.tall"].map(occurrence);
        let named = (stated.ir.current_instance(&[&holder, &tall])).expect("an instance");
        assert_eq!(named.shown.reason(), reason);
        let named = (stated.ir.current_instance(&[&holder])).expect("an instance");
        assert_eq!(named.shown.reason(), None);
        let mut inside = (named.definitions.iter()).flat_map(|held| &held.occurrences);
        assert!(inside.all(|held| held.state.reason() == reason));
    }
}

/// The arrangement can state a value for each occurrence inside the instance
/// (§5.11), in whichever way it comes into force there.
#[test]
fn a_marked_arrangement_leaves_open_what_is_inside_each_instance_it_is_in_force_in() {
    let spread = arrangement("spread");
    let marked = Unsettled::Arrangement(&spread);
    for held in marked_arrangements() {
        let (name, ir) = (held.name, &held.ir);
        assert_eq!(errors(ir), Vec::<String>::new(), "{name}");
        let products = ir.current_products();
        let found = open_by(ir);
        assert_eq!(found.len(), 16, "{name}");
        for (path, _, reason) in &found {
            let at = format!("{name}: {path:?}");
            let inside = path.len() > 1 && held.open.contains(&path[0]);
            let expected = inside.then_some(marked);
            assert_eq!(*reason, expected, "{at}");
            if path.is_empty() {
                continue;
            }
            let ids: Vec<_> = path.iter().collect();
            let walked = products.at(&ids).expect("an instance");
            assert_eq!(walked.state.reason(), expected, "{at}");
            let named = ir.current_instance(&ids).expect("an instance");
            assert_eq!(named.shown.reason(), expected, "{at}");
            let steps = path.iter().cloned().map(StepRef::Occurrence);
            let steps = OccurrencePath(steps.map(PathStep::new).collect());
            let refused = expected.map(EditError::from);
            assert_eq!(ir.effective_transform(&steps).err(), refused, "{at}");
            let resolved = ir.resolved_occurrences(&steps, None);
            assert_eq!(resolved.err(), refused, "{at}");
        }
    }
}

/// `spread` places `rig.short` at x = 30 mm, and `arm.tall` inside `arm-1` at
/// 70 mm. Beside it, `quiet` hides `rig.short` in every instance of `rig`.
#[test]
fn a_marked_arrangement_states_its_values_beside_the_others_in_force() {
    for held in marked_arrangements() {
        let products = held.ir.current_products();
        for rig in ["rig-1", "rig-2", "rig-3"].map(occurrence) {
            let at = format!("{}: {rig}", held.name);
            let spread = held.open.contains(&rig);
            let quiet = held.name == "another one replaces it";
            let (short, arm, tall) = ("rig.short", "arm-1", "arm.tall");
            let [short, arm, tall] = [short, arm, tall].map(occurrence);
            for (path, x, visible) in [
                (vec![&rig, &short], [0.0, 30.0], quiet.then_some(false)),
                (vec![&rig, &arm, &tall], [40.0, 70.0], None),
            ] {
                let state = products.at(&path).expect("an instance").state.or_as_held();
                let x = x[usize::from(spread)];
                let placement = Placement::At(translate(x, 0.0, 0.0));
                assert_eq!(state.placement, placement, "{at}");
                assert_eq!(state.visible, visible, "{at}");
            }
        }
    }
}

/// `rig-1` uses `plain` in place of the marked `spread`. The arrangement of
/// another kind that its scope names stays in force (§5.11, Arrangements in
/// force).
#[test]
fn an_arrangement_in_place_of_a_marked_one_leaves_the_others_in_force() {
    let mut marked = marked_arrangements().into_iter();
    let replaced = marked.find(|held| held.name == "another one replaces it");
    let ir = replaced.expect("the document").ir;
    let products = ir.current_products();
    let (rig, arm) = (occurrence("rig-1"), occurrence("arm-1"));
    let (short, tall) = (occurrence("rig.short"), occurrence("arm.tall"));
    for (path, x, visible) in [
        (vec![&rig, &short], 0.0, Some(false)),
        (vec![&rig, &arm, &tall], 40.0, None),
    ] {
        let state = settled(products.at(&path).expect("an instance").state);
        assert_eq!(state.placement, Placement::At(translate(x, 0.0, 0.0)));
        assert_eq!(state.visible, visible, "{path:?}");
    }
}

/// An occurrence below one that is open is open also where its own scope is
/// stated in full: whether the product holds it at all is not known.
#[test]
fn what_is_below_an_open_occurrence_is_open() {
    let mut stated = stated_product("a nested override of a configuration");
    let root = definition("root");
    let mut scopes = stated.ir.design.scopes.iter_mut();
    let scope = scopes.find(|scope| scope.definition == root);
    scope.expect("the scope of the root").unstated = Some(Unstated::Members);
    for (path, _, reason) in open_by(&stated.ir) {
        let expected = (!path.is_empty()).then_some(Unsettled::Scope(&root));
        assert_eq!(reason, expected, "{path:?}");
    }
}

/// The marked configuration can place the part that its own record suppresses.
#[test]
fn an_instance_that_is_out_of_the_product_as_held_can_be_open() {
    let mut stated = stated_product("suppressed by the active configuration");
    let tall = occurrence("tall-1");
    let mut occurrences = stated.ir.model.occurrences.iter_mut();
    let held = occurrences.find(|held| held.id == tall);
    held.expect("the occurrence").suppressed = Some(true);
    mark(&mut stated.ir, "open");
    let open = configuration("open");
    let found = open_by(&stated.ir);
    assert!(found.contains(&(vec![tall], false, Some(Unsettled::Configuration(&open)))));
    let elsewhere = stated.ir.current_products().elsewhere;
    assert_eq!(elsewhere.reason(), Some(Unsettled::Configuration(&open)));
    let elsewhere = elsewhere.or_as_held().into_iter();
    assert!(elsewhere.map(|held| &held.id).eq([&definition("tall")]));
}

/// A caller can name an instance that is out of the product.
#[test]
fn an_instance_that_a_path_names_shows_what_the_document_states() {
    for stated in documents() {
        for instance in &stated.current {
            let at = format!("{} {:?}", stated.name, instance.path);
            let ids = ids(instance);
            let (last, above) = ids.split_last().expect("a path");
            let path = stated
                .ir
                .path_from_root(above, last)
                .unwrap_or_else(|| panic!("one path: {at}"));
            assert!(path.iter().copied().eq(&ids), "{at}");
            let instance_of = stated.ir.current_instance(&path).expect("an instance");
            let held = settled(instance_of.shown);
            assert_eq!(held.prototype, &definition(instance.prototype), "{at}");
            let steps: Option<Vec<_>> = held
                .placements
                .iter()
                .map(|placement| match placement {
                    Placement::At(at) => Some(*at),
                    Placement::Unstated => None,
                })
                .collect();
            assert_eq!(
                steps.map(|steps| composed(&steps)),
                instance.placement,
                "{at}"
            );
            let entry = &instance_of.definitions[held.entry.expect("an entry")];
            let bodies: Vec<_> = instance.bodies.iter().map(|key| body(key)).collect();
            assert_eq!(settled(entry.bodies), bodies, "{at}");
        }
    }
}

#[test]
fn an_occurrence_with_two_paths_from_the_root_has_no_path() {
    let stated = stated_product("a nested override");
    let tall = occurrence("arm.tall");
    assert_eq!(stated.ir.path_from_root(&[], &tall), None);
    let path = stated.ir.path_from_root(&[occurrence("arm-2")], &tall);
    assert_eq!(path, Some(vec![&occurrence("arm-2"), &tall]));
}

/// The configuration `open` puts `alt` in place of the sub-assembly `arm`,
/// whose parts are then no parts of the product (§5.11).
#[test]
fn a_part_of_a_replaced_sub_assembly_is_gone_with_the_statements_for_it() {
    let stated = stated_product("a swapped sub-assembly");
    let ir = &stated.ir;
    let gone = occurrence_path(&["rig-1", "arm-1", "arm.tall"]);
    let [open, closed] = ["open", "closed"].map(configuration);
    let levels = |asked| ir.resolved_occurrences(&gone, asked).expect("resolves");
    assert!(levels(None).is_none());
    assert!(levels(Some(&open)).is_none());
    assert_eq!(levels(Some(&closed)).expect("the part").len(), 3);
    assert_eq!(ir.effective_transform(&gone), Ok(None));
    let target = InstanceTarget {
        path: Some(gone.clone()),
        ..InstanceTarget::new(AppearanceTarget::Definition(definition("tall")))
    };
    assert_eq!(ir.effective_suppression(&target), Ok(true));
    let walked = gone.occurrence_ids().expect("occurrence steps");
    assert!(ir.current_products().at(&walked).is_none());
    assert!(ir.current_instance(&walked).is_none());
    for (asked, entries) in [(&open, 0), (&closed, 1)] {
        let states = ir
            .configured_occurrence_states(&definition("root"), asked)
            .expect("resolves");
        for holder in ["rig-1", "arm-1"] {
            let nested = &states[&occurrence(holder)].nested;
            assert_eq!(nested.len(), entries, "{holder} in {asked:?}");
        }
    }
}

/// The states of a scope hold what no path needs: which configuration and
/// which representation of its part an occurrence shows (§5.11, §8.1).
#[test]
fn the_states_of_a_scope_agree_with_the_instances_it_places() {
    for stated in documents() {
        let root = definition("root");
        let scopes = &stated.ir.design.scopes;
        let Some(scope) = scopes.iter().find(|scope| scope.definition == root) else {
            continue;
        };
        let current = (scope.active_configuration.as_ref(), &stated.current);
        let named = stated.named.iter().filter_map(|(state, instances)| {
            let State::Configuration(id) = state else {
                return None;
            };
            Some((Some(id), instances))
        });
        for (asked, instances) in std::iter::once(current).chain(named) {
            let states = stated
                .ir
                .configured_occurrence_states(&root, asked)
                .expect("resolves");
            for instance in instances.iter().filter(|instance| instance.path.len() == 1) {
                let at = format!("{} {asked:?} {:?}", stated.name, instance.path);
                let ids = instance.occurrence_path();
                let state = &states[ids.occurrence_ids().expect("steps")[0]];
                assert_eq!(state.prototype, definition(instance.prototype), "{at}");
                assert_eq!(
                    state.configuration,
                    instance
                        .configuration
                        .map(|key| ConfigurationRef::Local(configuration(key))),
                    "{at}"
                );
                assert_eq!(
                    state.representation,
                    instance.representation.map(|name| {
                        RepresentationRef::Named(
                            NonBlankString::new(name.to_owned()).expect("a name"),
                        )
                    }),
                    "{at}"
                );
            }
        }
    }
}

/// A body shows at an instance where the state that is asked for gives it to
/// the prototype in force. A document whose instances show some bodies of
/// their prototype is out of reach of that rule.
#[test]
fn the_bodies_of_the_definitions_in_force_are_the_product() {
    for stated in documents()
        .into_iter()
        .filter(|stated| stated.pending.is_none())
    {
        assert_eq!(
            Asked::new(&stated.ir, None).shown(),
            shown(&stated.current),
            "{}",
            stated.name
        );
        for (state, instances) in &stated.named {
            assert_eq!(
                Asked::new(&stated.ir, Some(state)).shown(),
                shown(instances),
                "{} {state:?}",
                stated.name
            );
        }
    }
}

#[test]
fn a_representation_that_lists_bodies_lists_those_its_instance_shows() {
    use cadmpeg_ir::products::RepresentationContent;
    let stated = documents()
        .into_iter()
        .find(|stated| stated.pending == Some(6228))
        .expect("the document");
    let definitions = &stated.ir.model.product_definitions;
    let studio = definitions
        .iter()
        .find(|held| held.id == definition("studio"))
        .expect("the definition");
    for instance in &stated.current {
        let listed = studio
            .representations
            .iter()
            .flatten()
            .find(|held| Some(held.name.as_str()) == instance.representation)
            .expect("the representation");
        let Some(RepresentationContent::Listed(content)) = &listed.content else {
            panic!("a representation that lists no body")
        };
        let bodies: Vec<_> = instance.bodies.iter().map(|key| body(key)).collect();
        assert_eq!(content.bodies, bodies);
    }
}

#[test]
fn two_ways_to_state_a_product_show_the_same_product() {
    for pair in pairs() {
        let [left, right] = pair
            .sides
            .each_ref()
            .map(|(ir, state)| Asked::new(ir, state.as_ref()).shown());
        assert!(!left.is_empty(), "{}", pair.name);
        assert_eq!(left, right, "{}", pair.name);
    }
}
