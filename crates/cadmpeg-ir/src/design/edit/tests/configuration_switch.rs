// SPDX-License-Identifier: Apache-2.0
//! Configuration-switch tests.

use super::*;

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
    document
        .edit(&crate::report::strictness::Strictness::default())
        .unwrap()
        .set_active_configuration(&definition(), &configuration(2))
        .unwrap();
    assert_eq!(
        document.design.scopes[0].current[0].bodies,
        vec![id::<BodyId>("body", 2)]
    );
    document
        .edit(&crate::report::strictness::Strictness::default())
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
    // Keep the end evaluation before the exact one to check lookup precedence.
    document.design.evaluations.push(evaluation(
        7,
        Evaluated::State(at.clone()),
        Some(configuration(2)),
        Some(with_bodies(&[3])),
    ));
    document
        .edit(&crate::report::strictness::Strictness::default())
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
    document
        .edit(&crate::report::strictness::Strictness::default())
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
    use crate::design::selection::{OccurrencePath, PathStep, StepRef};
    use crate::products::{InstanceBodies, Occurrence, ProductDefinition, Storage};

    let mut document = configured();
    document
        .design
        .evaluations
        .retain(|evaluation| evaluation.id != id("evaluation", 6));
    let occurrence_id: OccurrenceId = id("occurrence", 1);
    let prototype: ProductDefinitionId = id("product-definition", 2);
    let path = OccurrencePath(vec![PathStep {
        occurrence: StepRef::Occurrence(occurrence_id.clone()),
        configuration: None,
    }]);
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
            occurrence: path.clone(),
            bodies: vec![id("body", 1), id("body", 9)],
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

    document
        .edit(&crate::report::strictness::Strictness::default())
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
    document
        .edit(&crate::report::strictness::Strictness::default())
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
    use crate::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
    use crate::design::refs::StateRef;
    use crate::references::InstanceTarget;
    use crate::tessellation::{Meshed, Tessellation, TessellationMesh};

    let mut document = configured();
    document
        .design
        .evaluations
        .retain(|evaluation| evaluation.id != id("evaluation", 6));
    let incoming = StateRef {
        configuration: Some(configuration(2)),
        of: Evaluated::State(after(3)),
    };
    let outgoing = StateRef {
        configuration: Some(configuration(1)),
        of: Evaluated::State(after(3)),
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
            object_type: None,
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

    document
        .edit(&crate::report::strictness::Strictness::default())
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
    document
        .edit(&crate::report::strictness::Strictness::default())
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
