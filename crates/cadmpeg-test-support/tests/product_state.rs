// SPDX-License-Identifier: Apache-2.0
//! The resolvers of `cadmpeg-ir`, on documents whose product is written out by
//! hand.

#![cfg(test)]

use std::collections::BTreeMap;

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
use cadmpeg_ir::queries::presence::{Absence, Presence};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::product_state::{
    body, configuration, definition, documents, ordered, pairs, shown, Instance, State,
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
