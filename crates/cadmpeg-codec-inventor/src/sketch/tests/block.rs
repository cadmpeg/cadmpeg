// SPDX-License-Identifier: Apache-2.0
//! Sketch blocks: the definition, its instances, and their member links.

use super::super::block::{attach_folders, parse_definition, DEFINITION_TYPE, FOLDER_TYPE};
use super::*;
use crate::sketch::{SketchProjection, BLOCK_GROUP_TYPE, BLOCK_MEMBER_TYPE};
use crate::test_support::reference_list::push_reference_list;
use cadmpeg_test_support::bytes::{push_fields, push_lp_utf16};

const DEFINITION: u32 = 40;
const FOLDER: u32 = 60;
const GROUP: u32 = 49;
const INSTANCE: u32 = 9;
const LINK: u32 = 51;
const TANGENT: u32 = 52;
const CIRCLE: u32 = 21;
const HOST_LINE: u32 = 6;

fn definition_bytes(members: &[u32], instances: &[u32]) -> Vec<u8> {
    let mut bytes = content(DEFINITION);
    push_fields(&mut bytes, "i32:-1 u32:8");
    bytes.extend(list(8, members));
    push_fields(&mut bytes, "u32:1 u32:2 u32:0 u32:7");
    bytes.extend(list(2, &[]));
    bytes.extend(list(2, instances));
    push_fields(&mut bytes, "u32:21 5a*16 u32:0");
    bytes
}

fn label(owner: u32, members: &[u32], name: &str) -> crate::feature::PmDcFeatureLabel {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, "u32:0 u16:0 u32:0 u32:0");
    bytes.extend_from_slice(&(owner + 1).to_le_bytes());
    push_fields(&mut bytes, "u32:0 u32:0 u32:0");
    push_reference_list(&mut bytes, members);
    push_lp_utf16(&mut bytes, name);
    push_fields(&mut bytes, "00*16");
    let parsed = parse(&bytes, |ctx, source| {
        crate::feature::parse_label(ctx, source, 22).expect("label")
    });
    located(parsed, [0; 16], owner + 1000)
}

fn group(members: &[u32]) -> PmDcSketchConstraint {
    let mut bytes = constraint_header(GROUP, 0);
    bytes.truncate(bytes.len() - 4);
    bytes.extend(list(2, members));
    let parsed = parse(&bytes, |_, source| {
        parse_constraint(SketchConstraintTag::BlockGroup, source, 22).expect("block group")
    });
    located(parsed, BLOCK_GROUP_TYPE, GROUP)
}

fn list_members(inventory: &mut SketchInventory, members: &[u32]) {
    let mut sketch = PmDcSketchPayload::clone(&inventory.sketches[0]);
    let (marker, metadata, mut references) = sketch.entities.into_parts();
    references.extend(
        members
            .iter()
            .map(|ordinal| PmDcReference::from_packed(ordinal + 1)),
    );
    sketch.entities = PmDcReferenceList::new(marker, metadata, references).expect("member list");
    inventory.sketches[0] = located(sketch, SKETCH_TYPE, 2);
}

/// One instance of a block of a circle and a line. The host sketch holds the
/// circle tangent to its own line through a member link.
pub(crate) fn stated_inventory() -> SketchInventory {
    let mut inventory = block_inventory();
    let instance = inventory
        .entities
        .iter()
        .position(|entity| entity.identity.record_ordinal == INSTANCE)
        .expect("instance");
    inventory.entities[instance] = block_instance(INSTANCE, [0x0111, 0x00ca], &[5.0, 1.0]);
    let mut link = entity_prefix(LINK, 3, 0);
    link.extend(list(2, &[0x8000_0000 | (INSTANCE + 1)]));
    link.extend_from_slice(&(CIRCLE + 1).to_le_bytes());
    let link = parse(&link, |_, source| {
        parse_entity(SketchEntityTag::BlockMember, source, 22).expect("member link")
    });
    inventory
        .entities
        .push(located(link, BLOCK_MEMBER_TYPE, LINK));
    inventory.constraints.push(group(&[INSTANCE + 1, LINK + 1]));
    let mut tangent = constraint_header(TANGENT, 0);
    tangent.extend_from_slice(&(HOST_LINE + 1).to_le_bytes());
    tangent.extend_from_slice(&(LINK + 1).to_le_bytes());
    let tangent = parse(&tangent, |_, source| {
        parse_constraint(SketchConstraintTag::Tangent, source, 22).expect("tangent")
    });
    inventory
        .constraints
        .push(located(tangent, crate::sketch::TANGENT_TYPE, TANGENT));
    list_members(&mut inventory, &[GROUP, LINK, TANGENT]);
    let definition = parse(
        &definition_bytes(&[21, 22, 23, 24, 25], &[0x8000_0000 | (INSTANCE + 1)]),
        |_, source| parse_definition(source, 22).expect("definition"),
    );
    inventory
        .block_definitions
        .push(located(definition, DEFINITION_TYPE, DEFINITION));
    inventory
        .block_folders
        .push(located((), FOLDER_TYPE, FOLDER).identity.clone());
    inventory
}

pub(crate) fn labels() -> Vec<crate::feature::PmDcFeatureLabel> {
    vec![
        label(DEFINITION, &[], "Vane"),
        label(FOLDER, &[DEFINITION + 1], "Blocks"),
    ]
}

pub(crate) fn attached(
    inventory: &SketchInventory,
    labels: &[crate::feature::PmDcFeatureLabel],
) -> SketchProjection {
    let mut projected = projection(inventory);
    assert_eq!(projected.unresolved_sketches, 0);
    attach_folders(&mut projected, inventory, labels);
    projected
}

fn native_losses(inventory: &SketchInventory, projected: &SketchProjection) -> usize {
    super::super::curve::native_losses_of(inventory, Some(&projected.stated_records)).len()
}

fn assert_no_block(inventory: &SketchInventory, labels: &[crate::feature::PmDcFeatureLabel]) {
    let projected = attached(inventory, labels);
    assert!(projected.reads.blocks.is_empty());
    assert_no_instance(inventory, &projected);
}

/// The placed curves stay in the host sketch and the instance and its member
/// link keep their losses.
fn assert_no_instance(inventory: &SketchInventory, projected: &SketchProjection) {
    assert!(projected.reads.block_instances.is_empty());
    assert!(projected.stated_records.is_empty());
    assert_eq!(native_losses(inventory, projected), 2);
    let host = &projected.reads.sketches[0].id;
    assert!(projected.reads.entities.iter().any(|entity| {
        entity.sketch == *host
            && entity
                .id
                .as_str()
                .ends_with(&format!("-{INSTANCE}-{CIRCLE}"))
    }));
}

#[test]
fn a_stated_block_leaves_no_native_record() {
    let inventory = stated_inventory();
    let projected = attached(&inventory, &labels());
    assert_eq!(projected.reads.blocks.len(), 1);
    assert_eq!(projected.reads.block_instances.len(), 1);
    assert_eq!(native_losses(&inventory, &projected), 0);
    assert_eq!(projected.unresolved_entities, 0);
    assert_eq!(projected.unresolved_constraints, 0);
}

#[test]
fn a_block_needs_exactly_one_folder() {
    let inventory = stated_inventory();
    assert_no_block(&inventory, &[label(DEFINITION, &[], "Vane")]);
    let mut twice = labels();
    twice.push(label(FOLDER, &[DEFINITION + 1], "Other"));
    assert_no_block(&inventory, &twice);
    let mut no_folder = stated_inventory();
    no_folder.block_folders.clear();
    assert_no_block(&no_folder, &labels());
}

#[test]
fn a_decode_without_the_design_does_not_report_block_records_as_native() {
    let losses = |stated| super::super::curve::native_losses_of(&stated_inventory(), stated).len();
    let none_stated = std::collections::HashSet::new();
    assert_eq!(losses(Some(&none_stated)), 2);
    assert_eq!(losses(None), 0);
}

#[test]
fn a_block_needs_every_listed_member() {
    for members in [&[21, 22, 23, 24, 25, 26][..], &[21, 22, 23, 24, 25, 25][..]] {
        let mut inventory = stated_inventory();
        let definition = parse(&definition_bytes(members, &[]), |_, source| {
            parse_definition(source, 22).expect("definition")
        });
        inventory.block_definitions[0] = located(definition, DEFINITION_TYPE, DEFINITION);
        assert_no_block(&inventory, &labels());
    }
}

#[test]
fn an_instance_needs_a_group_of_itself_and_its_links() {
    for members in [
        &[INSTANCE + 1][..],
        &[LINK + 1][..],
        &[INSTANCE + 1, LINK + 1, HOST_LINE + 1][..],
    ] {
        let mut inventory = stated_inventory();
        let at = inventory
            .constraints
            .iter()
            .position(|constraint| constraint.identity.record_ordinal == GROUP)
            .expect("group");
        inventory.constraints[at] = group(members);
        let projected = attached(&inventory, &labels());
        assert_eq!(projected.reads.blocks.len(), 1);
        assert_no_instance(&inventory, &projected);
    }
}

#[test]
fn a_definition_with_a_trailing_byte_or_a_short_list_is_refused() {
    let bytes = definition_bytes(&[21], &[]);
    let read = |bytes: &[u8]| parse(bytes, |_, source| parse_definition(source, 22).is_ok());
    assert!(read(&bytes));
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert!(!read(&trailing));
    assert!(!read(&bytes[..bytes.len() - 1]));
}
