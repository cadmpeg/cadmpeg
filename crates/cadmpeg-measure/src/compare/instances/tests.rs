// SPDX-License-Identifier: Apache-2.0

#[test]
fn an_instance_of_an_inactive_definition_places_nothing() {
    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition, Storage};

    let id = |key: &str| ProductDefinitionId::mint(format!("test:model:product#{key}")).unwrap();
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let body = ir.geometry.bodies[0].id.clone();
    let placed = OccurrenceId::mint("test:model:occurrence#part").unwrap();
    let mut assembly = ProductDefinition::root(id("assembly"), ExternalDocument::default());
    assembly.occurrences.push(placed.clone());
    let mut part = ProductDefinition::new(id("part"), Storage::Embedded);
    part.bodies.push(body.clone());
    ir.model.product_definitions = vec![assembly, part];
    ir.model.occurrences = vec![Occurrence::new(placed, id("part"), None)];
    let world = super::world_instances(&ir).unwrap();
    assert_eq!(world[body.as_str()].len(), 1);
    ir.model.product_definitions[1].active = Some(false);
    let world = super::world_instances(&ir).unwrap();
    assert!(!world.contains_key(body.as_str()), "{world:?}");
}
