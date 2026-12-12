// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the part structure of an occurrence tree.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{
    ExternalDocument, Occurrence, ProductDefinition, ProductDefinitionKind, Storage,
};
use cadmpeg_ir::transform::Transform;

use super::{
    part_structure, rigid_factor, InstancePart, OccurrenceAssumption, OccurrenceOmission,
    PartTarget, IDENTITY_PLACEMENT,
};

fn definition(name: &str, bodies: Vec<BodyId>) -> ProductDefinition {
    let mut definition = ProductDefinition::new(
        ProductDefinitionId::mint(format!("test:model:product#{name}")).unwrap(),
        Storage::Embedded,
    );
    definition.kind = Some(ProductDefinitionKind::Part);
    definition.bodies = bodies;
    definition
}

/// One occurrence with the occurrence whose prototype owns it, `None` for
/// a root occurrence, and its position among the owner's occurrences.
type Placed = (Occurrence, Option<OccurrenceId>, u32);

fn occurrence(
    name: &str,
    definition: &ProductDefinition,
    parent: Option<&str>,
    ordinal: u32,
    transform: Transform,
) -> Placed {
    (
        Occurrence::new(occurrence_id(name), definition.id.clone(), Some(transform)),
        parent.map(occurrence_id),
        ordinal,
    )
}

/// States `rows` in `ir`: a root occurrence belongs to the root definition,
/// and a child occurrence to the prototype of its parent occurrence. A child
/// whose parent the model does not hold belongs to no definition.
fn state(ir: &mut CadIr, mut rows: Vec<Placed>) {
    rows.sort_by_key(|(_, _, ordinal)| *ordinal);
    if rows.iter().any(|(_, parent, _)| parent.is_none()) {
        ir.model.product_definitions.push(ProductDefinition::root(
            ProductDefinitionId::mint("test:model:product#file").unwrap(),
            ExternalDocument::default(),
        ));
    }
    let prototypes: Vec<(OccurrenceId, ProductDefinitionId)> = rows
        .iter()
        .map(|(occurrence, _, _)| (occurrence.id.clone(), occurrence.prototype.clone()))
        .collect();
    for (occurrence, parent, _) in rows {
        let owner = match parent {
            None => ir
                .model
                .product_definitions
                .iter_mut()
                .find(|definition| definition.is_root()),
            Some(parent) => {
                prototypes
                    .iter()
                    .find(|(id, _)| *id == parent)
                    .and_then(|(_, prototype)| {
                        ir.model
                            .product_definitions
                            .iter_mut()
                            .find(|definition| &definition.id == prototype)
                    })
            }
        };
        if let Some(owner) = owner {
            owner.occurrences.push(occurrence.id.clone());
        }
        ir.model.occurrences.push(occurrence);
    }
}

fn occurrence_id(name: &str) -> OccurrenceId {
    OccurrenceId::mint(format!("test:model:occurrence#{name}")).unwrap()
}

fn shifted(x: f64) -> Transform {
    Transform::affine([
        [0.0, -1.0, 0.0, x],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap()
}

/// The unit cube with its one body and the cube part definition.
fn cube() -> (CadIr, ProductDefinition) {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let body = ir.geometry.bodies[0].id.clone();
    (ir, definition("cube", vec![body]))
}

#[test]
fn a_root_part_with_the_identity_states_one_assembly_of_its_body() {
    let (mut ir, part) = cube();
    let body = ir.geometry.bodies[0].id.clone();
    let root = occurrence("root", &part, None, 0, Transform::identity());
    ir.model.product_definitions.push(part);
    state(&mut ir, vec![root]);
    let parts = part_structure(&ir);
    assert!(parts.omitted.is_empty());
    assert!(parts.assumed.is_empty());
    assert_eq!(parts.assemblies.len(), 1);
    assert_eq!(parts.assemblies[0].instances.len(), 1);
    assert_eq!(
        parts.assemblies[0].instances[0].part,
        PartTarget::Body(body)
    );
    assert_eq!(parts.assemblies[0].instances[0].placement, None);
}

#[test]
fn an_assembly_places_one_body_twice_and_shares_equal_subassemblies() {
    let (mut ir, part) = cube();
    let body = ir.geometry.bodies[0].id.clone();
    let top = definition("top", Vec::new());
    let sub = definition("sub", Vec::new());
    let occurrences = vec![
        occurrence("top", &top, None, 0, Transform::identity()),
        occurrence("sub-a", &sub, Some("top"), 0, shifted(5.0)),
        occurrence("sub-b", &sub, Some("top"), 1, shifted(9.0)),
        occurrence("cube-a", &part, Some("sub-a"), 0, shifted(1.0)),
    ];
    ir.model.product_definitions.extend([part, top, sub]);
    state(&mut ir, occurrences);
    let parts = part_structure(&ir);
    assert!(parts.omitted.is_empty());
    assert!(parts.assumed.is_empty());
    assert_eq!(parts.assemblies.len(), 2);
    let [sub, top] = [&parts.assemblies[0], &parts.assemblies[1]];
    assert_eq!(sub.instances.len(), 1);
    assert_eq!(sub.instances[0].part, PartTarget::Body(body));
    assert_eq!(top.instances.len(), 2);
    assert!(top
        .instances
        .iter()
        .all(|instance| instance.part == PartTarget::Assembly(0)));
    let placement = top.instances[1].placement.unwrap();
    assert_eq!(placement.translation, [9.0, 0.0, 0.0]);
    assert_eq!(placement.scale, 1.0);
}

#[test]
fn a_placed_root_part_states_one_assembly_that_places_it() {
    let (mut ir, part) = cube();
    let body = ir.geometry.bodies[0].id.clone();
    let root = occurrence("root", &part, None, 0, shifted(2.0));
    ir.model.product_definitions.push(part);
    state(&mut ir, vec![root]);
    let parts = part_structure(&ir);
    assert!(parts.assumed.is_empty());
    assert_eq!(parts.assemblies.len(), 1);
    let [instance] = parts.assemblies[0].instances.as_slice() else {
        panic!("one INSTANCE places the root part");
    };
    assert_eq!(instance.part, PartTarget::Body(body));
    assert_eq!(instance.placement.unwrap().translation, [2.0, 0.0, 0.0]);
}

/// `occurrence` of a definition stored in the external `document`.
fn external(
    ir: &mut CadIr,
    name: &str,
    document: ExternalDocument,
    ordinal: u32,
    x: f64,
) -> Placed {
    let mut prototype = definition(name, Vec::new());
    prototype.storage = Storage::External(document);
    let placed = occurrence(name, &prototype, Some("root"), ordinal, shifted(x));
    ir.model.product_definitions.push(prototype);
    placed
}

fn document(path: &str) -> ExternalDocument {
    ExternalDocument::path(path)
}

#[test]
fn external_components_place_empty_assemblies_shared_by_document() {
    let root = definition("root", Vec::new());
    let mut ir = CadIr::empty();
    let occurrences = vec![
        occurrence("root", &root, None, 0, Transform::identity()),
        external(&mut ir, "a", document("part.prt"), 0, 1.0),
        external(&mut ir, "b", document("part.prt"), 1, 2.0),
        external(&mut ir, "c", document("other.prt"), 2, 3.0),
        external(&mut ir, "d", ExternalDocument::default(), 3, 4.0),
        external(&mut ir, "e", ExternalDocument::default(), 4, 5.0),
    ];
    ir.model.product_definitions.push(root);
    state(&mut ir, occurrences);
    let parts = part_structure(&ir);
    assert!(parts.omitted.is_empty());
    assert_eq!(parts.assumed.len(), 5);
    assert!(parts
        .assumed
        .iter()
        .all(|assumed| assumed.cause == OccurrenceAssumption::PrototypeNotLocal));
    assert_eq!(parts.assemblies.len(), 5);
    let top = &parts.assemblies[4];
    let targets: Vec<_> = top
        .instances
        .iter()
        .map(|instance| instance.part.clone())
        .collect();
    assert_eq!(targets, [0, 0, 1, 2, 3].map(PartTarget::Assembly).to_vec());
    assert!(parts.assemblies[..4]
        .iter()
        .all(|assembly| assembly.instances.is_empty()));
    let translations: Vec<f64> = top
        .instances
        .iter()
        .map(|instance| instance.placement.unwrap().translation[0])
        .collect();
    assert_eq!(translations, [1.0, 2.0, 3.0, 4.0, 5.0]);
}

#[test]
fn a_bodiless_root_states_one_empty_assembly() {
    let root = definition("root", Vec::new());
    let mut ir = CadIr::empty();
    ir.model.product_definitions.push(root.clone());
    state(
        &mut ir,
        vec![occurrence("root", &root, None, 0, Transform::identity())],
    );
    let parts = part_structure(&ir);
    assert!(parts.omitted.is_empty() && parts.assumed.is_empty());
    assert_eq!(parts.assemblies.len(), 1);
    assert!(parts.assemblies[0].instances.is_empty());
}

#[test]
fn an_orphan_child_is_omitted() {
    let (mut ir, part) = cube();
    let child = occurrence("child", &part, Some("absent"), 0, Transform::identity());
    ir.model.product_definitions.push(part);
    state(&mut ir, vec![child]);
    let parts = part_structure(&ir);
    assert!(parts.is_empty());
    assert_eq!(parts.omitted[0].cause, OccurrenceOmission::ParentNotWritten);
}

#[test]
fn a_uniformly_scaled_rotation_factors_into_rotation_and_scale() {
    let (rotation, scale) = rigid_factor([0.0, -2.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 2.0]).unwrap();
    assert_eq!(scale, 2.0);
    assert_eq!(rotation, [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
    assert!(rigid_factor([1.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0]).is_none());
}

#[test]
fn an_identity_root_that_names_one_body_twice_instances_it_by_assumption() {
    let (mut ir, _) = cube();
    let body = ir.geometry.bodies[0].id.clone();
    let pair = definition("pair", vec![body.clone(), body]);
    let root = occurrence("root", &pair, None, 0, Transform::identity());
    ir.model.product_definitions.push(pair);
    state(&mut ir, vec![root]);
    let parts = part_structure(&ir);
    assert_eq!(parts.assemblies.len(), 1);
    assert_eq!(parts.assemblies[0].instances.len(), 2);
    assert_eq!(
        parts.assumed[0].cause,
        OccurrenceAssumption::BodiesInstanced(2)
    );
}

#[test]
fn an_identity_root_with_one_placed_child_places_its_assembly_by_an_identity_transform() {
    let (mut ir, part) = cube();
    let body = ir.geometry.bodies[0].id.clone();
    let top = definition("top", Vec::new());
    let occurrences = vec![
        occurrence("top", &top, None, 0, Transform::identity()),
        occurrence("cube", &part, Some("top"), 0, shifted(3.0)),
    ];
    ir.model.product_definitions.extend([part, top]);
    state(&mut ir, occurrences);
    let parts = part_structure(&ir);
    assert_eq!(parts.assemblies.len(), 2);
    let [child] = parts.assemblies[0].instances.as_slice() else {
        panic!("one child INSTANCE: {:?}", parts.assemblies[0]);
    };
    assert_eq!(child.part, PartTarget::Body(body));
    assert_eq!(
        child.placement.map(|placement| placement.translation),
        Some([3.0, 0.0, 0.0])
    );
    assert_eq!(
        parts.assemblies[1].instances,
        [InstancePart {
            part: PartTarget::Assembly(0),
            placement: Some(IDENTITY_PLACEMENT),
        }]
    );
    assert!(parts.assumed.is_empty());
}

#[test]
fn an_identity_root_with_one_identity_body_child_places_both_by_identity_transforms() {
    let (mut ir, part) = cube();
    let body = ir.geometry.bodies[0].id.clone();
    let top = definition("top", Vec::new());
    let occurrences = vec![
        occurrence("top", &top, None, 0, Transform::identity()),
        occurrence("cube", &part, Some("top"), 0, Transform::identity()),
    ];
    ir.model.product_definitions.extend([part, top]);
    state(&mut ir, occurrences);
    let parts = part_structure(&ir);
    assert_eq!(
        parts
            .assemblies
            .iter()
            .map(|row| &row.instances)
            .collect::<Vec<_>>(),
        [
            &vec![InstancePart {
                part: PartTarget::Body(body),
                placement: Some(IDENTITY_PLACEMENT),
            }],
            &vec![InstancePart {
                part: PartTarget::Assembly(0),
                placement: Some(IDENTITY_PLACEMENT),
            }],
        ]
    );
    assert!(parts.assumed.is_empty());
}

#[test]
fn an_identity_root_with_distinct_bodies_states_them_without_assumption() {
    let (mut ir, part) = cube();
    let body = ir.geometry.bodies[0].id.clone();
    let mut second = ir.geometry.bodies[0].clone();
    second.id =
        cadmpeg_ir::ids::BodyId::mint("test:model:entity#second-body").expect("identity grammar");
    let pair = definition("pair", vec![body, second.id.clone()]);
    ir.geometry.bodies.push(second);
    let root = occurrence("root", &pair, None, 0, Transform::identity());
    ir.model.product_definitions.extend([part, pair]);
    state(&mut ir, vec![root]);
    let parts = part_structure(&ir);
    assert_eq!(parts.assemblies.len(), 1);
    assert_eq!(parts.assemblies[0].instances.len(), 2);
    assert!(parts.assumed.is_empty());
}

#[test]
fn an_identity_root_places_child_bodies_by_an_identity_transform() {
    let (mut ir, part) = cube();
    let top = definition("top", Vec::new());
    let occurrences = vec![
        occurrence("top", &top, None, 0, Transform::identity()),
        occurrence("first", &part, Some("top"), 0, Transform::identity()),
        occurrence("second", &part, Some("top"), 1, Transform::identity()),
    ];
    ir.model.product_definitions.extend([part, top]);
    state(&mut ir, occurrences);
    let parts = part_structure(&ir);
    assert!(parts.assumed.is_empty());
    assert_eq!(parts.assemblies.len(), 1);
    assert_eq!(parts.assemblies[0].instances.len(), 2);
    assert!(parts.assemblies[0]
        .instances
        .iter()
        .all(|instance| instance.placement.is_some()));
}

/// The cube model with one more body that copies the cube body under `name`.
fn with_body_copy(ir: &mut CadIr, name: &str) -> BodyId {
    let mut copy = ir.geometry.bodies[0].clone();
    copy.id = BodyId::mint(format!("test:model:entity#{name}")).expect("identity grammar");
    let id = copy.id.clone();
    ir.geometry.bodies.push(copy);
    id
}

#[test]
fn a_placed_two_body_part_holds_its_bodies_by_null_transforms_without_assumption() {
    let (mut ir, _) = cube();
    let first = with_body_copy(&mut ir, "first");
    let second = with_body_copy(&mut ir, "second");
    let top = definition("top", Vec::new());
    let pair = definition("pair", vec![first.clone(), second.clone()]);
    let occurrences = vec![
        occurrence("top", &top, None, 0, Transform::identity()),
        occurrence("pair-a", &pair, Some("top"), 0, shifted(4.0)),
        occurrence("pair-b", &pair, Some("top"), 1, shifted(8.0)),
    ];
    ir.model.product_definitions.extend([top, pair]);
    state(&mut ir, occurrences);
    let parts = part_structure(&ir);
    assert!(parts.omitted.is_empty());
    assert!(parts.assumed.is_empty(), "{:?}", parts.assumed);
    assert_eq!(parts.assemblies.len(), 2);
    let held: Vec<_> = parts.assemblies[0]
        .instances
        .iter()
        .map(|instance| (instance.part.clone(), instance.placement))
        .collect();
    assert_eq!(
        held,
        [
            (PartTarget::Body(first), None),
            (PartTarget::Body(second), None)
        ]
    );
    assert!(parts.assemblies[1]
        .instances
        .iter()
        .all(|instance| instance.part == PartTarget::Assembly(0)));
}

#[test]
fn a_held_body_that_another_instance_places_charges_bodies_instanced() {
    let (mut ir, part) = cube();
    let body = ir.geometry.bodies[0].id.clone();
    let second = with_body_copy(&mut ir, "second");
    let top = definition("top", Vec::new());
    let pair = definition("pair", vec![body, second]);
    let occurrences = vec![
        occurrence("top", &top, None, 0, Transform::identity()),
        occurrence("pair", &pair, Some("top"), 0, shifted(4.0)),
        occurrence("cube", &part, Some("top"), 1, shifted(8.0)),
    ];
    ir.model.product_definitions.extend([part, top, pair]);
    state(&mut ir, occurrences);
    let parts = part_structure(&ir);
    let assumed: Vec<_> = parts
        .assumed
        .iter()
        .map(|row| (row.occurrence.clone(), row.cause))
        .collect();
    assert_eq!(
        assumed,
        [(
            occurrence_id("pair"),
            OccurrenceAssumption::BodiesInstanced(2)
        )]
    );
}

#[test]
fn a_placed_part_places_a_child_body_at_the_identity_by_an_identity_transform() {
    let (mut ir, part) = cube();
    let top = definition("top", Vec::new());
    let sub = definition("sub", Vec::new());
    let occurrences = vec![
        occurrence("top", &top, None, 0, Transform::identity()),
        occurrence("sub-a", &sub, Some("top"), 0, shifted(4.0)),
        occurrence("sub-b", &sub, Some("top"), 1, shifted(9.0)),
        occurrence("cube-a", &part, Some("sub-a"), 0, Transform::identity()),
    ];
    ir.model.product_definitions.extend([part, top, sub]);
    state(&mut ir, occurrences);
    let parts = part_structure(&ir);
    assert!(parts.assumed.is_empty(), "{:?}", parts.assumed);
    let [instance] = parts.assemblies[0].instances.as_slice() else {
        panic!("one INSTANCE places the cube in the shared sub-assembly");
    };
    let placement = instance.placement.expect("an identity TRANSFORM");
    assert_eq!(
        placement.rotation,
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
    );
    assert_eq!(placement.translation, [0.0; 3]);
    assert_eq!(placement.scale, 1.0);
}
