// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::products::{
    ExternalDocument, InstanceBodies, NestedOverride, Occurrence, ProductDefinition,
    ProductDefinitionKind, Storage,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FiniteVector3;
use cadmpeg_ir::CadIr;

use crate::compare::instances::world_instances;
use crate::compare::PlacementClass;

fn class(ir: &CadIr) -> PlacementClass {
    super::class(ir, world_instances(ir).as_ref())
}

fn definition(ir: &CadIr) -> ProductDefinition {
    let mut definition = ProductDefinition::new(
        ProductDefinitionId::mint("test:model:product#1").expect("id"),
        Storage::Embedded,
    );
    definition.kind = Some(ProductDefinitionKind::Part);
    definition.bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    definition
}

fn occurrence(n: u32, transform: Transform) -> Occurrence {
    Occurrence::new(
        OccurrenceId::mint(format!("test:model:occurrence#{n}")).expect("id"),
        ProductDefinitionId::mint("test:model:product#1").expect("id"),
        Some(transform),
    )
}

/// The cube's part, placed by `occurrences` that a root definition owns.
fn cube_with(occurrences: Vec<Occurrence>) -> CadIr {
    let mut cube = cadmpeg_ir::examples::unit_cube().expect("fixture");
    let definition = definition(&cube);
    let mut root = ProductDefinition::root(
        ProductDefinitionId::mint("test:model:product#root").expect("id"),
        ExternalDocument::default(),
    );
    root.occurrences = occurrences
        .iter()
        .map(|occurrence| occurrence.id.clone())
        .collect();
    cube.model.product_definitions = vec![definition, root];
    cube.model.occurrences = occurrences;
    cube
}

#[test]
fn a_document_without_occurrences_is_trivial() {
    let cube = cadmpeg_ir::examples::unit_cube().expect("fixture");
    assert_eq!(class(&cube), PlacementClass::Trivial);
}

#[test]
fn one_identity_occurrence_is_trivial() {
    let cube = cube_with(vec![occurrence(0, Transform::identity())]);
    assert_eq!(class(&cube), PlacementClass::Trivial);
}

#[test]
fn a_translated_occurrence_places_its_bodies() {
    let shift = FiniteVector3::new(Vector3::new(15.0, 10.0, 0.0)).expect("finite");
    let cube = cube_with(vec![occurrence(
        0,
        Transform::identity().with_translation(shift),
    )]);
    assert_eq!(class(&cube), PlacementClass::Occurrences);
}

#[test]
fn a_definition_instanced_twice_places_its_bodies() {
    let cube = cube_with(vec![
        occurrence(0, Transform::identity()),
        occurrence(1, Transform::identity()),
    ]);
    assert_eq!(class(&cube), PlacementClass::Occurrences);
}

#[test]
fn a_suppressed_occurrence_places_no_body() {
    let mut cube = cube_with(vec![occurrence(0, Transform::identity())]);
    cube.model.occurrences[0].suppressed = Some(true);
    assert_eq!(class(&cube), PlacementClass::Occurrences);
}

#[test]
fn an_inactive_definition_and_an_instance_without_its_bodies_place_none() {
    let mut inactive = cube_with(vec![occurrence(0, Transform::identity())]);
    inactive.model.product_definitions[0].active = Some(false);
    assert_eq!(class(&inactive), PlacementClass::Occurrences);

    let mut emptied = cube_with(vec![occurrence(0, Transform::identity())]);
    let path = path_to(&emptied.model.occurrences[0]);
    emptied.model.product_definitions[1]
        .instance_bodies
        .push(InstanceBodies {
            occurrence: path,
            bodies: Vec::new(),
        });
    assert_eq!(class(&emptied), PlacementClass::Occurrences);
}

fn path_to(occurrence: &Occurrence) -> OccurrencePath {
    OccurrencePath(vec![PathStep {
        occurrence: StepRef::Occurrence(occurrence.id.clone()),
        configuration: None,
    }])
}

/// The root places an assembly that places the part, each at the identity.
/// The assembly's occurrence then moves the part.
#[test]
fn a_nested_override_that_moves_a_part_places_its_bodies() {
    let mut cube = cube_with(vec![occurrence(0, Transform::identity())]);
    let model = &mut cube.model;
    let assembly = ProductDefinitionId::mint("test:model:product#assembly").expect("id");
    let mut middle = ProductDefinition::new(assembly.clone(), Storage::Embedded);
    let outer = Occurrence::new(
        OccurrenceId::mint("test:model:occurrence#outer").expect("id"),
        assembly,
        None,
    );
    let root = &mut model.product_definitions[1].occurrences;
    middle.occurrences = std::mem::replace(root, vec![outer.id.clone()]);
    model.product_definitions.push(middle);
    model.occurrences.push(outer);
    assert_eq!(class(&cube), PlacementClass::Trivial);

    let shift = FiniteVector3::new(Vector3::new(0.0, 0.0, 3.0)).expect("finite");
    let path = path_to(&cube.model.occurrences[0]);
    cube.model.occurrences[1].overrides.push(NestedOverride {
        path,
        transform: Some(Transform::identity().with_translation(shift)),
        suppressed: None,
        visible: None,
        representation: None,
    });
    assert_eq!(class(&cube), PlacementClass::Occurrences);
}
