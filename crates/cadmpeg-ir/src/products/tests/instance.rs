// SPDX-License-Identifier: Apache-2.0
//! The state of an instance below occurrences that state nested overrides.

use crate::design::selection::{OccurrencePath, PathStep, StepRef};
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::{
    instance_bodies, ExternalDocument, InstanceBodies, InstanceState, NestedOverride, Occurrence,
    ProductDefinition, Storage,
};
use crate::transform::Transform;

fn definition_id(name: &str) -> ProductDefinitionId {
    format!("test:model:product-definition#{name}")
        .try_into()
        .unwrap()
}

fn occurrence_id(name: &str) -> OccurrenceId {
    format!("test:model:occurrence#{name}").try_into().unwrap()
}

fn path(names: &[&str]) -> OccurrencePath {
    OccurrencePath(
        names
            .iter()
            .map(|name| PathStep {
                occurrence: StepRef::Occurrence(occurrence_id(name)),
                configuration: None,
            })
            .collect(),
    )
}

fn at_x(x: f64) -> Option<Transform> {
    Transform::affine([
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
}

/// An occurrence that places the definition of its own name at `x = 0`.
fn occurrence(name: &str, overrides: Vec<NestedOverride>) -> Occurrence {
    Occurrence {
        overrides,
        ..Occurrence::new(occurrence_id(name), definition_id(name), at_x(0.0))
    }
}

fn override_of(names: &[&str]) -> NestedOverride {
    NestedOverride {
        path: path(names),
        transform: None,
        suppressed: None,
        visible: None,
        representation: None,
    }
}

#[test]
fn the_outermost_override_that_states_a_field_holds() {
    let a = occurrence(
        "a",
        vec![NestedOverride {
            suppressed: Some(true),
            ..override_of(&["b", "c"])
        }],
    );
    let b = occurrence(
        "b",
        vec![NestedOverride {
            transform: at_x(5.0),
            suppressed: Some(false),
            ..override_of(&["c"])
        }],
    );
    let c = Occurrence {
        visible: Some(false),
        ..occurrence("c", Vec::new())
    };
    assert_eq!(
        InstanceState::of(&[&a, &b, &c]),
        InstanceState {
            transform: at_x(5.0),
            suppressed: Some(true),
            visible: Some(false),
        }
    );
    // Neither override names these instances.
    for path in [&[&a, &b][..], &[&b], &[&a, &c]] {
        assert_eq!(InstanceState::of(path).transform, at_x(0.0));
        assert_eq!(InstanceState::of(path).suppressed, None);
    }
    assert_eq!(InstanceState::of(&[]), InstanceState::default());
}

#[test]
fn a_path_leads_through_the_instances_above_the_one_it_names() {
    let (b, c) = (occurrence_id("b"), occurrence_id("c"));
    let steps = path(&["b", "c"]);
    assert_eq!(steps.past([]), Some(steps.0.as_slice()));
    assert_eq!(steps.past([&b]), Some(&steps.0[1..]));
    assert_eq!(steps.past([&b, &c]), Some(&[][..]));
    assert_eq!(steps.past([&c]), None);
    assert_eq!(steps.past([&b, &c, &c]), None);
    assert!(steps.names([&b, &c]));
    assert!(!steps.names([&b]));
}

#[test]
fn the_outermost_definition_lists_the_bodies_of_an_instance() {
    let listed = |name: &str, entries: &[(&[&str], &str)]| ProductDefinition {
        instance_bodies: entries
            .iter()
            .map(|(names, body)| InstanceBodies {
                occurrence: path(names),
                bodies: vec![BodyId::mint(format!("test:model:body#{body}")).unwrap()],
            })
            .collect(),
        ..ProductDefinition::new(
            definition_id(name),
            Storage::File {
                document: ExternalDocument::default(),
                source: None,
            },
        )
    };
    let root = listed("root", &[(&["a", "b"], "outer")]);
    let a = listed("a", &[(&["b"], "inner"), (&["c"], "of-c")]);
    let find = |id: &ProductDefinitionId| (id == &a.id).then_some(&a);
    let [oa, ob, oc] = ["a", "b", "c"].map(|name| occurrence(name, Vec::new()));
    let shown = |path: &[&Occurrence]| {
        instance_bodies(&root, path, find).map(|bodies| bodies[0].as_str().to_owned())
    };
    assert_eq!(shown(&[&oa, &ob]).as_deref(), Some("test:model:body#outer"));
    assert_eq!(shown(&[&oa, &oc]).as_deref(), Some("test:model:body#of-c"));
    assert_eq!(shown(&[&oa]), None);
    assert_eq!(shown(&[]), None);
}
