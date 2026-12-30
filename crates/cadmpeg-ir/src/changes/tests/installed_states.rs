// SPDX-License-Identifier: Apache-2.0
//! Bodies retired from the current geometry and stored states installed in
//! it.

use super::*;
use crate::design::selection::{OccurrencePath, PathStep, StepRef};
use crate::products::{Occurrence, ProductDefinition, Storage};
use crate::topology::Shell;

#[test]
fn retiring_a_body_keeps_the_records_that_another_body_reaches() {
    let mut document = configured();
    let shell = Shell::new(id("shell", 1), id("region", 1));
    document.geometry.regions = vec![
        Region::new(id("region", 1), id("body", 1), vec![shell.id.clone()]),
        Region::new(id("region", 9), id("body", 9), vec![shell.id.clone()]),
    ];
    document.geometry.shells = vec![shell.clone()];
    let names = document.design.names.entries().clone();
    document.model.product_definitions[0].bodies = vec![id("body", 1), id("body", 9)];

    document
        .retire_bodies(&BTreeSet::from([id("body", 9)]))
        .unwrap();

    assert_eq!(document.geometry.bodies, vec![body(1)]);
    assert_eq!(document.geometry.regions.len(), 1);
    assert_eq!(document.geometry.shells, vec![shell]);
    assert_eq!(document.design.names.entries(), &names);
    assert_eq!(
        document.model.product_definitions[0].bodies,
        vec![id::<BodyId>("body", 1)]
    );

    document
        .retire_bodies(&BTreeSet::from([id("body", 1)]))
        .unwrap();

    assert_eq!(document.geometry, crate::brep::Topology::default());
    assert!(document.design.names.entries().is_empty());
    assert!(document.model.product_definitions[0].bodies.is_empty());
}

#[test]
fn an_installed_state_lists_each_body_at_its_owner_alone() {
    let mut document = configured();
    let child: ProductDefinitionId = id("product-definition", 2);
    document
        .model
        .product_definitions
        .push(ProductDefinition::new(child.clone(), Storage::Embedded));
    let mut stored = with_bodies(&[1, 2]);
    stored.delta.owners = BTreeMap::from([(id("body", 1), Some(child))]);
    document.design.evaluations.push(evaluation(
        8,
        Evaluated::State(after(1)),
        Some(configuration(1)),
        Some(stored),
    ));
    let state = document
        .resolved_evaluation_state(
            &id("evaluation", 8),
            &cadmpeg_core::decode::ResourceLimits::desktop(),
        )
        .unwrap();

    document.install_state(&definition(), state);

    assert_eq!(
        document.model.product_definitions[0].bodies,
        vec![id::<BodyId>("body", 2)]
    );
    assert_eq!(
        document.model.product_definitions[1].bodies,
        vec![id::<BodyId>("body", 1)]
    );
}

#[test]
fn an_installed_instance_body_is_listed_on_the_owner_of_its_occurrence() {
    let mut document = configured();
    let child: ProductDefinitionId = id("product-definition", 2);
    let occurrence: OccurrenceId = id("occurrence", 1);
    let mut nested = ProductDefinition::new(child.clone(), Storage::Embedded);
    nested.occurrences.push(occurrence.clone());
    document.model.product_definitions.push(nested);
    document
        .model
        .occurrences
        .push(Occurrence::new(occurrence.clone(), child, None));
    let path = OccurrencePath(vec![PathStep::new(StepRef::Occurrence(occurrence))]);
    let mut stored = with_bodies(&[1]);
    stored.delta.instance_bodies =
        BTreeMap::from([(path.clone(), Some(vec![id::<BodyId>("body", 1)]))]);
    document.design.evaluations.push(evaluation(
        8,
        Evaluated::State(after(1)),
        Some(configuration(1)),
        Some(stored),
    ));
    let state = document
        .resolved_evaluation_state(
            &id("evaluation", 8),
            &cadmpeg_core::decode::ResourceLimits::desktop(),
        )
        .unwrap();

    document.install_state(&definition(), state);

    assert!(document.model.product_definitions[0].bodies.is_empty());
    let entries = &document.model.product_definitions[1].instance_bodies;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].occurrence, path);
    assert_eq!(entries[0].bodies, vec![id::<BodyId>("body", 1)]);
}

#[test]
fn set_active_configuration_exchanges_occurrence_membership() {
    let mut document = configured();
    let child: ProductDefinitionId = id("product-definition", 2);
    let occurrence: OccurrenceId = id("occurrence", 1);
    document.model.product_definitions[0]
        .occurrences
        .push(occurrence.clone());
    let nested = ProductDefinition::new(child.clone(), Storage::Embedded);
    document.model.product_definitions.push(nested);
    document
        .model
        .occurrences
        .push(Occurrence::new(occurrence.clone(), child.clone(), None));
    let mut stored = with_bodies(&[1]);
    stored.delta.members = BTreeMap::from([(occurrence.clone(), Some(child.clone()))]);
    document.design.evaluations.push(evaluation(
        8,
        Evaluated::State(after(3)),
        Some(configuration(2)),
        Some(stored),
    ));

    document
        .set_active_configuration(&definition(), &configuration(2))
        .unwrap();
    assert!(
        document.model.product_definitions[0].occurrences.is_empty(),
        "occurrence stayed under old owner"
    );
    assert_eq!(
        document.model.product_definitions[1].occurrences,
        vec![occurrence.clone()]
    );

    document
        .set_active_configuration(&definition(), &configuration(1))
        .unwrap();
    assert_eq!(
        document.model.product_definitions[0].occurrences,
        vec![occurrence]
    );
    assert!(document.model.product_definitions[1].occurrences.is_empty());
}
