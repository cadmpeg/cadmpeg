// SPDX-License-Identifier: Apache-2.0
//! Configuration-switch tests.

use super::*;
use crate::edit::Editor;
use cadmpeg_ir::design::refs::RecordRef;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};

#[test]
fn switching_at_an_unstated_rollback_uses_the_end_when_no_exact_state_is_held() {
    let mut document = configured();
    let Container::Ordered { rollback, .. } = &mut document.design.containers[0] else {
        panic!("ordered");
    };
    *rollback = None;
    document.design.scopes[0].current[0].at =
        Position::After(Member::Container(id("container", 1)));
    document
        .design
        .evaluations
        .retain(|evaluation| evaluation.id != id("evaluation", 6));
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_active_configuration(&definition(), &configuration(2))
    .unwrap();
    assert_eq!(
        document.design.scopes[0].current[0].bodies,
        vec![id::<BodyId>("body", 2)]
    );
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_active_configuration(&definition(), &configuration(1))
    .unwrap();
    assert_eq!(
        document.design.scopes[0].current[0].bodies,
        vec![id::<BodyId>("body", 1)]
    );
}

#[test]
fn switching_at_an_unstated_rollback_preserves_both_states() {
    let mut document = configured();
    let at = Position::After(Member::Container(id("container", 1)));
    let Container::Ordered { rollback, .. } = &mut document.design.containers[0] else {
        panic!("ordered");
    };
    *rollback = None;
    document.design.scopes[0].current[0].at = at.clone();
    document
        .design
        .evaluations
        .retain(|evaluation| evaluation.id != id("evaluation", 6));
    document.design.evaluations.push(evaluation(
        7,
        Evaluated::State(at.clone()),
        Some(configuration(2)),
        Some(with_bodies(&[3])),
    ));
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_active_configuration(&definition(), &configuration(2))
    .unwrap();
    assert_eq!(
        document.design.scopes[0].current[0].bodies,
        vec![id::<BodyId>("body", 3)]
    );
    let saved = document
        .design
        .evaluations
        .iter()
        .find(|evaluation| {
            evaluation.configuration == Some(configuration(1))
                && evaluation.of == Evaluated::State(at.clone())
        })
        .unwrap();
    assert_eq!(
        document.resolved(&saved.id).unwrap().records.bodies[0].id,
        id::<BodyId>("body", 1)
    );
    assert!(!document
        .design
        .evaluations
        .iter()
        .any(
            |evaluation| evaluation.configuration == Some(configuration(2))
                && evaluation.of == Evaluated::State(at.clone())
        ));
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_active_configuration(&definition(), &configuration(1))
    .unwrap();
    assert_eq!(
        document.design.scopes[0].current[0].bodies,
        vec![id::<BodyId>("body", 1)]
    );
    let saved = document
        .design
        .evaluations
        .iter()
        .find(|evaluation| {
            evaluation.configuration == Some(configuration(2))
                && evaluation.of == Evaluated::State(at.clone())
        })
        .unwrap();
    assert_eq!(
        document.resolved(&saved.id).unwrap().records.bodies[0].id,
        id::<BodyId>("body", 3)
    );
}

#[test]
fn switching_configurations_exchanges_instance_body_entries() {
    use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
    use cadmpeg_ir::products::{InstanceBodies, Occurrence, ProductDefinition, Storage};

    let mut document = configured();
    document
        .design
        .evaluations
        .retain(|evaluation| evaluation.id != id("evaluation", 6));
    let occurrence_id: OccurrenceId = id("occurrence", 1);
    let prototype: ProductDefinitionId = id("product-definition", 2);
    let path = OccurrencePath(vec![PathStep::new(StepRef::Occurrence(
        occurrence_id.clone(),
    ))]);
    document.model.occurrences.push(Occurrence::new(
        occurrence_id.clone(),
        prototype.clone(),
        None,
    ));
    document.model.product_definitions[0]
        .occurrences
        .push(occurrence_id);
    document.model.product_definitions[0].bodies.clear();
    document.design.scopes[0].unproduced.insert(id("body", 9));
    document.model.product_definitions[0]
        .instance_bodies
        .push(InstanceBodies {
            bodies: vec![id("body", 1), id("body", 9)],
            ..InstanceBodies::new(path.clone())
        });
    document
        .model
        .product_definitions
        .push(ProductDefinition::new(prototype, Storage::Embedded));
    document
        .design
        .evaluations
        .iter_mut()
        .find(|evaluation| evaluation.id == id("evaluation", 5))
        .unwrap()
        .content
        .as_mut()
        .unwrap()
        .delta
        .instance_bodies
        .insert(path.clone(), Some(vec![id("body", 2)]));

    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_active_configuration(&definition(), &configuration(2))
    .unwrap();
    assert_eq!(
        document.model.product_definitions[0].instance_bodies[0].bodies,
        vec![id::<BodyId>("body", 9), id::<BodyId>("body", 2)]
    );
    let outgoing = document
        .design
        .evaluations
        .iter()
        .find(|evaluation| {
            evaluation.configuration == Some(configuration(1))
                && evaluation.of == Evaluated::State(after(3))
        })
        .unwrap();
    assert_eq!(
        outgoing
            .content
            .as_ref()
            .unwrap()
            .delta
            .instance_bodies
            .get(&path),
        Some(&Some(vec![id::<BodyId>("body", 1)]))
    );
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_active_configuration(&definition(), &configuration(1))
    .unwrap();
    assert_eq!(
        document.model.product_definitions[0].instance_bodies[0].bodies,
        vec![id::<BodyId>("body", 9), id::<BodyId>("body", 1)]
    );
}

#[test]
fn switching_configurations_retargets_model_objects_and_tessellations() {
    use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
    use cadmpeg_ir::design::refs::StateRef;
    use cadmpeg_ir::references::InstanceTarget;
    use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};

    let mut document = configured();
    document
        .design
        .evaluations
        .retain(|evaluation| evaluation.id != id("evaluation", 6));
    let incoming = StateRef {
        configuration: Some(configuration(2)),
        ..StateRef::new(Evaluated::State(after(3)))
    };
    let outgoing = StateRef {
        configuration: Some(configuration(1)),
        ..StateRef::new(Evaluated::State(after(3)))
    };
    let appearance: Appearance =
        json::from_value(json!({"id": "test:edit:appearance#1", "properties": {}, "textures": []}))
            .unwrap();
    document.model.appearances.push(appearance);
    for (key, state) in [(1, None), (2, Some(incoming.clone()))] {
        document.model.appearance_bindings.push(AppearanceBinding {
            id: id("appearance-binding", key),
            target: InstanceTarget {
                entity: AppearanceTarget::Body(id("body", key)),
                path: None,
                state,
            },
            appearance: id("appearance", 1),
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: BTreeMap::new(),
            native_ref: None,
        });
    }
    for (key, state) in [(1, None), (2, Some(incoming.clone()))] {
        let mut mesh = Tessellation::new(
            id("tessellation", key),
            TessellationMesh::List {
                vertices: Vec::new(),
                triangles: Vec::new(),
            },
            Vec::new(),
        )
        .unwrap()
        .with_of(Meshed::Body {
            body: id("body", key),
            faces: Vec::new(),
        });
        mesh.state = state;
        document.model.tessellations.push(mesh);
    }
    document.model.tessellations.push(
        Tessellation::new(
            id("tessellation", 3),
            TessellationMesh::List {
                vertices: Vec::new(),
                triangles: Vec::new(),
            },
            Vec::new(),
        )
        .unwrap()
        .with_of(Meshed::definition(definition())),
    );

    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_active_configuration(&definition(), &configuration(2))
    .unwrap();
    assert_eq!(
        document.model.appearance_bindings[0].target.state,
        Some(outgoing.clone())
    );
    assert_eq!(document.model.appearance_bindings[1].target.state, None);
    assert_eq!(
        document.model.tessellations[0].state,
        Some(outgoing.clone())
    );
    assert_eq!(document.model.tessellations[1].state, None);
    assert_eq!(document.model.tessellations[2].state, Some(outgoing));
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_active_configuration(&definition(), &configuration(1))
    .unwrap();
    assert_eq!(document.model.appearance_bindings[0].target.state, None);
    assert_eq!(
        document.model.appearance_bindings[1].target.state,
        Some(incoming.clone())
    );
    assert_eq!(document.model.tessellations[0].state, None);
    assert_eq!(document.model.tessellations[1].state, Some(incoming));
    assert_eq!(document.model.tessellations[2].state, None);
}

/// How an arrangement comes into force for an occurrence.
#[derive(Debug, Clone, Copy)]
enum InForce {
    Used,
    NamedAbove,
    NamedByScope,
}

/// [`configured`] with the definition of its body placed by occurrence 1 of
/// the rig, which occurrence 2 of a root places. A binding names the body at
/// that instance. Arrangement 9 of the rig is in force there.
fn arranged(way: InForce) -> CadIr {
    use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
    use cadmpeg_ir::design::configuration::NestedArrangement;
    use cadmpeg_ir::design::selection::OccurrencePath;
    use cadmpeg_ir::references::InstanceTarget;

    let mut document = configured();
    let evaluations = &mut document.design.evaluations;
    evaluations.retain(|evaluation| evaluation.id != id("evaluation", 6));
    // The id that a switch gives the state of configuration 2 that it stores.
    let stored = (evaluations.iter_mut())
        .find(|evaluation| evaluation.configuration == Some(configuration(2)))
        .unwrap();
    stored.id = "test:edit:evaluation#2/3".to_owned().try_into().unwrap();
    let (root, rig): (ProductDefinitionId, ProductDefinitionId) =
        (id("product-definition", 3), id("product-definition", 2));
    let (outer, inner): (OccurrenceId, OccurrenceId) = (id("occurrence", 2), id("occurrence", 1));
    for (owner, placed, prototype) in [(&root, &outer, &rig), (&rig, &inner, &definition())] {
        let model = &mut document.model;
        model
            .occurrences
            .push(Occurrence::new(placed.clone(), prototype.clone(), None));
        model.product_definitions.push(ProductDefinition {
            occurrences: vec![placed.clone()],
            ..ProductDefinition::new(owner.clone(), Storage::Embedded)
        });
    }
    let mut partial = arrangement(9, BTreeMap::new());
    partial.scope = rig.clone();
    let reference = ArrangementRef::Local(partial.id.clone());
    document.scope_entry(&rig);
    match way {
        InForce::Used => {
            let uses = OccurrenceDesign {
                arrangements: vec![reference],
                ..OccurrenceDesign::default()
            };
            let scope = document.scope_entry(&root);
            scope.occurrences.insert(outer.clone(), uses);
        }
        InForce::NamedAbove => {
            let mut above = arrangement(8, BTreeMap::new());
            above.scope = root.clone();
            above.nested.push(NestedArrangement {
                path: OccurrencePath::from_iter([outer.clone()]),
                arrangement: reference,
            });
            let scope = document.scope_entry(&root);
            scope.active_arrangements.insert(above.id.clone());
            document.design.arrangements.push(above);
        }
        InForce::NamedByScope => {
            let scope = document.scope_entry(&rig);
            scope.active_arrangements.insert(partial.id.clone());
        }
    }
    document.design.arrangements.push(partial);
    let appearance: Appearance =
        json::from_value(json!({"id": "test:edit:appearance#1", "properties": {}, "textures": []}))
            .unwrap();
    document.model.appearances.push(appearance);
    document.model.appearance_bindings.push(AppearanceBinding {
        id: id("appearance-binding", 1),
        target: InstanceTarget {
            path: Some(OccurrencePath::from_iter([outer, inner])),
            ..InstanceTarget::new(AppearanceTarget::Body(id("body", 1)))
        },
        appearance: id("appearance", 1),
        precedence: None,
        source_entity_id: None,
        visible: None,
        channels: BTreeMap::new(),
        native_ref: None,
    });
    document
}

/// The first switch moves the binding into the state that it leaves, and the
/// second one moves it back (§4, `set_active_configuration`), also where the
/// arrangement in force at its instance is marked.
#[test]
fn a_switch_and_back_gives_the_same_document_below_an_arrangement() {
    use cadmpeg_ir::design::refs::StateRef;
    use cadmpeg_ir::topology::Unstated;

    for way in [InForce::Used, InForce::NamedAbove, InForce::NamedByScope] {
        for unstated in [None, Some(Unstated::Members)] {
            let case = format!("{way:?}, {unstated:?}");
            let mut document = arranged(way);
            let partial = (document.design.arrangements.iter_mut())
                .find(|held| held.id == id("arrangement", 9))
                .unwrap();
            partial.unstated = unstated;
            document.finalize();
            let before = document.clone();
            let switch = |document: &mut CadIr, key: u32| {
                let strictness = cadmpeg_ir::report::strictness::Strictness::default();
                let edited = Editor::new(document, &strictness)
                    .unwrap()
                    .set_active_configuration(&definition(), &configuration(key));
                assert_eq!(edited, Ok(()), "{case}");
            };
            switch(&mut document, 2);
            assert_eq!(
                document.model.appearance_bindings[0].target.state,
                Some(StateRef {
                    configuration: Some(configuration(1)),
                    ..StateRef::new(Evaluated::State(after(3)))
                }),
                "{case}"
            );
            switch(&mut document, 1);
            assert_eq!(document, before, "{case}");
        }
    }
}

#[test]
fn switching_the_active_configuration_exchanges_each_extent() {
    let mut document = configured();
    let chained = document.resolved(&id("evaluation", 6)).unwrap();
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_active_configuration(&definition(), &configuration(2))
    .unwrap();

    let bodies: Vec<BodyId> = document
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    assert_eq!(bodies, vec![id("body", 2), id("body", 9)]);
    assert!(document.geometry.regions.is_empty());
    let scope = &document.design.scopes[0];
    assert_eq!(scope.active_configuration, Some(configuration(2)));
    assert_eq!(scope.current[0].bodies, vec![id("body", 2)]);
    assert_eq!(
        document
            .design
            .names
            .entries()
            .keys()
            .cloned()
            .collect::<Vec<_>>(),
        vec![EntityRef::Body(id("body", 2))]
    );
    let listed = &document.model.product_definitions[0].bodies;
    assert_eq!(listed, &vec![id::<BodyId>("body", 2)]);
    assert!(document
        .design
        .evaluations
        .iter()
        .all(|evaluation| evaluation.id != id("evaluation", 5)));
    let written = document
        .design
        .evaluations
        .iter()
        .find(|evaluation| {
            evaluation.configuration == Some(configuration(1))
                && evaluation.of == Evaluated::State(after(3))
        })
        .unwrap();
    let content = written.content.as_ref().unwrap();
    assert_eq!(content.base, StateBase::Empty);
    assert_eq!(content.delta.records.bodies, vec![body(1)]);
    assert_eq!(content.delta.records.regions.len(), 1);
    assert!(content
        .delta
        .names
        .contains_key(&EntityRef::Body(id("body", 1))));
    let rebased = document
        .design
        .evaluations
        .iter()
        .find(|evaluation| evaluation.id == id("evaluation", 6))
        .unwrap();
    assert_eq!(
        rebased.content.as_ref().unwrap().base,
        StateBase::Evaluation(written.id.clone())
    );
    assert_eq!(document.resolved(&id("evaluation", 6)).unwrap(), chained);

    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_active_configuration(&definition(), &configuration(1))
    .unwrap();
    let bodies: Vec<BodyId> = document
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    assert_eq!(bodies, vec![id("body", 1), id("body", 9)]);
    assert_eq!(document.geometry.regions.len(), 1);
    assert_eq!(document.resolved(&id("evaluation", 6)).unwrap(), chained);
}

#[test]
fn switching_replaces_an_alias_of_the_outgoing_current_state() {
    let mut document = configured();
    let alias: cadmpeg_ir::design::ids::EvaluationId = id("evaluation", 8);
    document.design.evaluations.push(evaluation(
        8,
        Evaluated::State(after(3)),
        Some(configuration(1)),
        Some(StateContent {
            base: StateBase::Current(after(3)),
            delta: StateDelta::default(),
        }),
    ));
    let dependent = document
        .design
        .evaluations
        .iter_mut()
        .find(|evaluation| evaluation.id == id("evaluation", 6))
        .unwrap();
    dependent.content.as_mut().unwrap().base = StateBase::Evaluation(alias.clone());
    let chained = document.resolved(&id("evaluation", 6)).unwrap();
    for active in [2, 1, 2] {
        Editor::new(
            &mut document,
            &cadmpeg_ir::report::strictness::Strictness::default(),
        )
        .unwrap()
        .set_active_configuration(&definition(), &configuration(active))
        .unwrap();
        assert!(document
            .design
            .evaluations
            .iter()
            .all(|evaluation| evaluation.id != alias));
        let written: Vec<_> = document
            .design
            .evaluations
            .iter()
            .filter(|evaluation| {
                evaluation.configuration == Some(configuration(1))
                    && evaluation.of == Evaluated::State(after(3))
            })
            .collect();
        assert_eq!(written.len(), usize::from(active == 2));
        for evaluation in written {
            assert_eq!(
                document.resolved(&evaluation.id).unwrap().records.bodies,
                vec![body(1)]
            );
        }
        assert_eq!(document.resolved(&id("evaluation", 6)).unwrap(), chained);
    }
}

#[test]
fn switching_exchanges_every_current_state_of_the_scope() {
    let mut document = configured();
    document
        .design
        .evaluations
        .retain(|evaluation| evaluation.id != id("evaluation", 6));
    document.geometry.bodies.push(body(3));
    document.model.product_definitions[0]
        .bodies
        .push(id("body", 3));
    document.design.containers.push(Container::Ordered {
        name: None,
        id: id("container", 2),
        kind: OrderedKind::Body,
        members: vec![Member::Feature(feature(4))],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    document.design.scopes[0].roots.push(id("container", 2));
    document.design.features.push(unresolved(4));
    document.design.scopes[0].current.push(CurrentState {
        bodies: vec![id("body", 3)],
        ..CurrentState::new(after(4), EvaluationStatus::Current)
    });
    document.design.evaluations.push(evaluation(
        7,
        Evaluated::State(after(4)),
        Some(configuration(2)),
        Some(with_bodies(&[4])),
    ));
    document.finalize();
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_active_configuration(&definition(), &configuration(2))
    .unwrap();
    let bodies: Vec<BodyId> = document
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    assert_eq!(bodies, vec![id("body", 2), id("body", 4), id("body", 9)]);
    let current = &document.design.scopes[0].current;
    assert_eq!(current[0].bodies, vec![id("body", 2)]);
    assert_eq!(current[1].bodies, vec![id("body", 4)]);
    let written: Vec<_> = document
        .design
        .evaluations
        .iter()
        .filter(|evaluation| evaluation.configuration == Some(configuration(1)))
        .map(|evaluation| evaluation.of.clone())
        .collect();
    assert_eq!(written.len(), 2);
    assert!(written.contains(&Evaluated::State(after(4))));
    assert!(written.contains(&Evaluated::State(after(3))));
}

#[test]
fn switching_to_a_configuration_with_no_state_keeps_the_geometry() {
    let mut document = configured();
    document
        .design
        .evaluations
        .retain(|evaluation| evaluation.id != id("evaluation", 5));
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_active_configuration(&definition(), &configuration(2))
    .unwrap();
    assert_eq!(document.geometry.bodies.len(), 2);
    let scope = &document.design.scopes[0];
    assert_eq!(scope.current[0].status, EvaluationStatus::Stale);
    assert_eq!(scope.current[0].bodies, vec![id("body", 1)]);
    assert!(document
        .design
        .evaluations
        .iter()
        .any(
            |evaluation| evaluation.configuration == Some(configuration(1))
                && evaluation.of == Evaluated::State(after(3))
        ));
    assert_eq!(
        Editor::new(
            &mut document,
            &cadmpeg_ir::report::strictness::Strictness::default()
        )
        .unwrap()
        .set_active_configuration(&definition(), &configuration(7)),
        Err(EditError::UnknownConfiguration(configuration(7)))
    );
}

#[test]
fn switching_through_an_unevaluated_configuration_preserves_nested_body_owner() {
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
    let mut document = configured();
    document
        .design
        .evaluations
        .retain(|evaluation| evaluation.id != id("evaluation", 5));
    let child: ProductDefinitionId = id("product-definition", 2);
    let occurrence: OccurrenceId = id("occurrence", 1);
    document.model.product_definitions[0].bodies.clear();
    document.model.product_definitions[0]
        .occurrences
        .push(occurrence.clone());
    let mut nested = ProductDefinition::new(child.clone(), Storage::Embedded);
    nested.bodies.push(id("body", 1));
    document.model.product_definitions.push(nested);
    document
        .model
        .occurrences
        .push(Occurrence::new(occurrence, child, None));
    for config in [2, 1] {
        Editor::new(
            &mut document,
            &cadmpeg_ir::report::strictness::Strictness::default(),
        )
        .unwrap()
        .set_active_configuration(&definition(), &configuration(config))
        .unwrap();
    }
    assert_eq!(
        document.model.product_definitions[1].bodies,
        vec![id::<BodyId>("body", 1)]
    );
    assert!(document.model.product_definitions[0].bodies.is_empty());
}

#[test]
fn setting_a_configuration_when_none_is_active_installs_its_state() {
    let mut document = configured();
    document.design.scopes[0].active_configuration = None;
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_active_configuration(&definition(), &configuration(2))
    .unwrap();
    assert_eq!(
        document.design.scopes[0].active_configuration,
        Some(configuration(2))
    );
    assert_eq!(
        document.design.scopes[0].current[0].bodies,
        vec![id::<BodyId>("body", 2)]
    );
}

fn configured_with_a_child_that_owns_the_body() -> (CadIr, ProductDefinitionId) {
    let mut document = configured();
    let child: ProductDefinitionId = id("product-definition", 2);
    let occurrence: OccurrenceId = id("occurrence", 1);
    document.model.product_definitions[0]
        .occurrences
        .push(occurrence.clone());
    document
        .model
        .product_definitions
        .push(ProductDefinition::new(child.clone(), Storage::Embedded));
    document
        .model
        .occurrences
        .push(Occurrence::new(occurrence, child.clone(), None));
    let mut stored = with_bodies(&[1]);
    stored.delta.owners = BTreeMap::from([(id("body", 1), Some(child.clone()))]);
    document
        .design
        .evaluations
        .iter_mut()
        .find(|evaluation| evaluation.id == id("evaluation", 5))
        .unwrap()
        .content = Some(stored);
    (document, child)
}

fn switched(document: &mut CadIr, key: u32) {
    Editor::new(
        document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_active_configuration(&definition(), &configuration(key))
    .unwrap();
}

#[test]
fn a_switch_and_back_lists_a_body_at_its_first_owner() {
    let (mut document, _) = configured_with_a_child_that_owns_the_body();
    let listed = |document: &CadIr| {
        document
            .model
            .product_definitions
            .iter()
            .map(|definition| definition.bodies.clone())
            .collect::<Vec<_>>()
    };
    let first = listed(&document);
    assert_eq!(first, [vec![id::<BodyId>("body", 1)], Vec::new()]);
    for (key, expected) in [
        (2, vec![Vec::new(), vec![id::<BodyId>("body", 1)]]),
        (1, first),
    ] {
        switched(&mut document, key);
        assert_eq!(listed(&document), expected, "configuration {key}");
    }
}

#[test]
fn a_switch_that_moves_a_body_keeps_the_owner_that_each_stored_state_gives_it() {
    let (mut document, child) = configured_with_a_child_that_owns_the_body();
    let without_the_body = document
        .design
        .evaluations
        .iter_mut()
        .find(|evaluation| evaluation.id == id("evaluation", 6))
        .unwrap();
    let delta = &mut without_the_body.content.as_mut().unwrap().delta;
    delta.removed.push(RecordRef::Body(id("body", 1)));
    delta.names = BTreeMap::from([(EntityRef::Body(id("body", 1)), None)]);
    document.design.evaluations.push(evaluation(
        8,
        Evaluated::State(after(2)),
        Some(configuration(2)),
        Some(with_bodies(&[1])),
    ));
    let owner = |document: &CadIr, key: u32, at: u32| {
        let evaluation = document
            .design
            .evaluations
            .iter()
            .find(|evaluation| {
                evaluation.configuration == Some(configuration(key))
                    && evaluation.of == Evaluated::State(after(at))
            })
            .unwrap();
        document
            .resolved_evaluation_state(
                &evaluation.id,
                &cadmpeg_core::decode::ResourceLimits::desktop(),
            )
            .unwrap()
            .owners()
            .get(&id::<BodyId>("body", 1))
            .cloned()
    };

    switched(&mut document, 2);

    assert_eq!(owner(&document, 1, 3), Some(definition()));
    assert_eq!(owner(&document, 1, 2), None);
    assert_eq!(owner(&document, 2, 2), Some(definition()));

    switched(&mut document, 1);

    assert_eq!(owner(&document, 2, 3), Some(child));
    assert_eq!(owner(&document, 1, 2), None);
    assert_eq!(owner(&document, 2, 2), Some(definition()));
}

#[test]
fn switching_to_a_status_only_failed_evaluation_keeps_its_status_and_consumes_it() {
    let mut document = configured();
    document
        .design
        .evaluations
        .retain(|evaluation| evaluation.id != id("evaluation", 5));
    let at = document.design.scopes[0].current[0].at.clone();
    let mut failed = evaluation(9, Evaluated::State(at), Some(configuration(2)), None);
    failed.status = EvaluationStatus::Failed;
    document.design.evaluations.push(failed);

    switched(&mut document, 2);

    assert_eq!(
        document.design.scopes[0].current[0].status,
        EvaluationStatus::Failed
    );
    assert!(!document
        .design
        .evaluations
        .iter()
        .any(|evaluation| evaluation.id == id("evaluation", 9)));
}

#[test]
fn switching_to_an_exact_content_evaluation_keeps_unapplied_fallback_status_evaluation() {
    let mut document = configured();
    let at = Position::After(Member::Container(id("container", 1)));
    let fallback = after(3);
    let Container::Ordered { rollback, .. } = &mut document.design.containers[0] else {
        panic!("ordered");
    };
    *rollback = None;
    document.design.scopes[0].current[0].at = at.clone();
    document
        .design
        .evaluations
        .retain(|evaluation| evaluation.id != id("evaluation", 5));
    document.design.evaluations.push(evaluation(
        7,
        Evaluated::State(at.clone()),
        Some(configuration(2)),
        Some(with_bodies(&[3])),
    ));
    let mut unapplied = evaluation(9, Evaluated::State(fallback), Some(configuration(2)), None);
    unapplied.status = EvaluationStatus::Failed;
    document.design.evaluations.push(unapplied);

    switched(&mut document, 2);

    assert_eq!(
        document.design.scopes[0].current[0].status,
        EvaluationStatus::Current
    );
    assert_eq!(
        document.design.scopes[0].current[0].bodies,
        vec![id::<BodyId>("body", 3)]
    );
    assert!(
        document
            .design
            .evaluations
            .iter()
            .any(|evaluation| evaluation.id == id("evaluation", 9)),
        "unapplied status-only fallback evaluation must not be deleted"
    );
}

#[test]
fn switching_with_exact_status_only_and_fallback_content_applies_exact_status() {
    let mut document = configured();
    let at = Position::After(Member::Container(id("container", 1)));
    let Container::Ordered { rollback, .. } = &mut document.design.containers[0] else {
        panic!("ordered");
    };
    *rollback = None;
    document.design.scopes[0].current[0].at = at.clone();
    let mut exact_failed = evaluation(9, Evaluated::State(at), Some(configuration(2)), None);
    exact_failed.status = EvaluationStatus::Failed;
    document.design.evaluations.push(exact_failed);

    switched(&mut document, 2);

    assert_eq!(
        document.design.scopes[0].current[0].status,
        EvaluationStatus::Failed
    );
    assert_eq!(
        document.design.scopes[0].current[0].bodies,
        vec![id::<BodyId>("body", 1)]
    );
    assert!(
        !document
            .design
            .evaluations
            .iter()
            .any(|evaluation| evaluation.id == id("evaluation", 9)),
        "applied exact status-only evaluation should be consumed"
    );
}
