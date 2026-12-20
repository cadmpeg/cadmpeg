// SPDX-License-Identifier: Apache-2.0
//! Product-pool pairing over synthetic frames.

use super::{linked_document, read};
use crate::container::ExternalReference;

fn frame(entries: &[&str]) -> Vec<u8> {
    let mut body = Vec::new();
    let count = u32::try_from(entries.len() + 1).expect("fixture count");
    body.push(u8::try_from(0x80 + count).expect("fixture count atom"));
    for entry in entries {
        let len = u8::try_from(entry.len() + 1).expect("fixture entry");
        body.push(len);
        body.extend_from_slice(entry.as_bytes());
    }
    let total = u32::try_from(6 + body.len()).expect("fixture length");
    let mut bytes = vec![0x7c, 0x02];
    bytes.extend_from_slice(&total.to_le_bytes());
    bytes.extend_from_slice(&body);
    bytes
}

fn names(entries: &[&str]) -> (Option<String>, Vec<(String, String)>) {
    let structure = read(&frame(entries)).expect("structure pool");
    (
        structure.root_name,
        structure
            .instances
            .into_iter()
            .map(|instance| (instance.name, instance.part_number))
            .collect(),
    )
}

#[test]
fn pairing_keeps_constraints_out_of_the_instance_list() {
    let (root, instances) = names(&[
        "ASMPRODUCT",
        "Housing",
        "_Component",
        "_PartNumber",
        "Housing",
        "_InstanceName",
        "Housing.1",
        "Bolt",
        "Bolt.2",
        "Nut:1",
        "Plate",
        "_DescriptionInst",
        "Plate.4",
        "_InstanceName",
        "Coincidence.1",
        "_Position",
    ]);
    assert_eq!(root.as_deref(), Some("Housing"));
    assert_eq!(
        instances,
        vec![
            ("Housing.1".to_owned(), "Housing".to_owned()),
            ("Plate.4".to_owned(), "Plate".to_owned()),
            ("Bolt.2".to_owned(), "Bolt".to_owned()),
            ("Nut:1".to_owned(), "Nut".to_owned()),
        ]
    );
}

#[test]
fn empty_marker_pairs_the_dotted_name_and_the_root_is_not_an_instance() {
    let (root, instances) = names(&[
        "ASMPRODUCT",
        "Root.1",
        "Widget",
        "",
        "Widget.1",
        "_Position",
    ]);
    assert_eq!(root.as_deref(), Some("Root.1"));
    assert_eq!(
        instances,
        vec![("Widget.1".to_owned(), "Widget".to_owned())]
    );
}

#[test]
fn the_largest_frame_keeps_instances_that_follow_the_catalog_prefix() {
    let mut bytes = frame(&["ASMPRODUCT", "Other", "Other.1", "_Position"]);
    bytes.extend(frame(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "ASMPRODUCT",
        "Asm",
        "Part",
        "_InstanceName",
        "Part.1",
        "_Position",
        "PRDREP",
    ]));
    let structure = read(&bytes).expect("structure pool");
    assert_eq!(structure.root_name.as_deref(), Some("Asm"));
    assert_eq!(structure.instances.len(), 1);
    assert_eq!(structure.instances[0].name, "Part.1");
}

#[test]
fn schema_names_alone_transfer_nothing() {
    let bytes = frame(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "ASMPRODUCT",
        "_InstanceName",
        "_Position",
    ]);
    assert!(read(&bytes).is_none());
}

#[test]
fn a_dotted_name_without_an_adjacent_stem_uses_its_stem() {
    let (root, instances) = names(&["ASMPRODUCT", "Asm", "Widget.3", "_PartNumber"]);
    assert_eq!(root.as_deref(), Some("Asm"));
    assert_eq!(
        instances,
        vec![("Widget.3".to_owned(), "Widget".to_owned())]
    );
}

#[test]
fn the_files_own_storage_name_is_not_a_prototype_path() {
    let own_name = Some("Housing.CATProduct");
    let references = [
        ExternalReference {
            offset: 0,
            target: "Bolt.CATPart".to_owned(),
        },
        ExternalReference {
            offset: 1,
            target: "Housing.CATProduct".to_owned(),
        },
    ];
    let own = linked_document("Housing", own_name, &references);
    assert!(own.path.is_none());
    assert_eq!(own.document_id.unwrap().as_str(), "Housing");
    let child = linked_document("Bolt", own_name, &references);
    assert_eq!(child.path.unwrap().as_str(), "Bolt.CATPart");
    assert_eq!(child.document_id.unwrap().as_str(), "Bolt");
    let stem_only = linked_document("Plate", own_name, &references);
    assert!(stem_only.path.is_none());
    assert_eq!(stem_only.document_id.unwrap().as_str(), "Plate");
}

#[test]
fn undotted_names_with_constraint_stems_are_instances() {
    let (_, instances) = names(&[
        "ASMPRODUCT",
        "Asm",
        "Bracket",
        "_DescriptionInst",
        "Bracket",
        "_InstanceName",
        "Fixation",
        "AnglePlate",
        "_InstanceName",
        "AnglePlate",
        "Offset:1",
    ]);
    assert_eq!(
        instances,
        vec![
            ("Fixation".to_owned(), "Bracket".to_owned()),
            ("AnglePlate".to_owned(), "AnglePlate".to_owned()),
            ("Offset:1".to_owned(), "Offset".to_owned()),
        ]
    );
}

#[test]
fn a_dotted_description_name_leaves_the_next_instance_unconsumed() {
    let (_, instances) = names(&[
        "ASMPRODUCT",
        "Asm",
        "Plate",
        "_DescriptionInst",
        "Plate.4",
        "_InstanceName",
        "Sibling.1",
    ]);
    assert_eq!(
        instances,
        vec![
            ("Plate.4".to_owned(), "Plate".to_owned()),
            ("Sibling.1".to_owned(), "Sibling".to_owned()),
        ]
    );
}

fn object(oid: u32, suffix: &[u8], value: &[u8]) -> Vec<u8> {
    let mut definition = vec![0xea];
    definition.extend_from_slice(&oid.to_le_bytes());
    definition.extend_from_slice(suffix);
    let definition_len = u32::try_from(6 + definition.len()).expect("definition length");
    let value_len = u32::try_from(6 + value.len()).expect("value length");
    let mut bytes = vec![0x7c, 0x05, 0, 0, 0, 0, 0x00, 0x7c, 0x06];
    bytes.extend_from_slice(&definition_len.to_le_bytes());
    bytes.extend_from_slice(&definition);
    bytes.extend_from_slice(&[0x7c, 0x07]);
    bytes.extend_from_slice(&value_len.to_le_bytes());
    bytes.extend_from_slice(value);
    let total = u32::try_from(bytes.len()).expect("object length");
    bytes[2..6].copy_from_slice(&total.to_le_bytes());
    bytes
}

fn name_value(attr: u8, selector: u8) -> Vec<u8> {
    vec![attr, 0x82, 0xe8, 0xc0, 0x12, 0x37, selector, 0xfe]
}

fn identity_position(attr: u8) -> Vec<u8> {
    let mut value = vec![attr, 0xe8, 0xf4, 0x07, 0x37, 0x8d, 0x81];
    value.extend_from_slice(&[
        0xe7, 0xe8, 0xe8, 0xe8, 0xe7, 0xe8, 0xe8, 0xe8, 0xe7, 0xe8, 0xe8, 0xe8,
    ]);
    value.push(0xfe);
    value
}

fn quarter_turn(attr: u8) -> Vec<u8> {
    let mut value = vec![attr, 0xe8, 0xf4, 0x07, 0x37, 0x8d, 0x81, 0xe8, 0xe9, 0xe8];
    value.extend_from_slice(&[0xe7, 0xe8, 0xe8, 0xe8, 0xe8, 0xe7]);
    value.push(0xe6);
    value.extend_from_slice(&2.0f64.to_le_bytes());
    value.extend_from_slice(&[0xe8, 0xe8, 0xfe]);
    value
}

fn placed(entries: &[&str], objects: &[Vec<u8>]) -> Vec<Option<cadmpeg_ir::transform::Transform>> {
    let mut bytes = frame(entries);
    for object in objects {
        bytes.extend_from_slice(object);
    }
    read(&bytes)
        .expect("structure")
        .instances
        .into_iter()
        .map(|instance| instance.transform)
        .collect()
}

#[test]
fn a_unique_class_tail_link_places_that_instance_only() {
    let entries = [
        "ASMPRODUCT",
        "Housing",
        "Part",
        "_InstanceName",
        "Part.1",
        "Part.2",
        "_Position",
    ];
    let name_attr = 0x37;
    let part_one = 0x38;
    let part_two = 0x39;
    let position_attr = 0x3a;
    let transforms = placed(
        &entries,
        &[
            object(
                4,
                &[0x80, 0x11, 0, 0, 0, 0x02, 0xfd, 0x82],
                &name_value(name_attr, part_one),
            ),
            object(
                7,
                &[0x80, 0x22, 0, 0, 0, 0x02, 0xfd, 0x82],
                &name_value(name_attr, part_two),
            ),
            object(
                5,
                &[0x80, 0x11, 0, 0, 0, 0x02, 0xfd, 0x83],
                &quarter_turn(position_attr),
            ),
        ],
    );
    let placed = transforms[0].expect("Part.1 placement");
    let rows = placed.affine_rows();
    assert_eq!(rows[0], [0.0, -1.0, 0.0, 2.0]);
    assert_eq!(rows[1], [1.0, 0.0, 0.0, 0.0]);
    assert_eq!(rows[2], [0.0, 0.0, 1.0, 0.0]);
    assert!(transforms[1].is_none());
}

#[test]
fn a_prefix_class_tail_and_an_explicit_identity_are_placements() {
    let entries = [
        "ASMPRODUCT",
        "Housing",
        "Part",
        "_InstanceName",
        "Part.1",
        "_Position",
    ];
    let transforms = placed(
        &entries,
        &[
            object(
                4,
                &[
                    0xfe, 0xf6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x80, 0x01, 0, 0,
                    0x5f, 0, 0xe5, 0x2e, 0, 0, 0,
                ],
                &name_value(0x37, 0x38),
            ),
            object(
                5,
                &[0x5f, 0x80, 0x01, 0, 0, 0x5f, 0x03, 0x83],
                &identity_position(0x39),
            ),
        ],
    );
    let rows = transforms[0].expect("identity placement").affine_rows();
    assert_eq!(rows[0], [1.0, 0.0, 0.0, 0.0]);
    assert_eq!(rows[1], [0.0, 1.0, 0.0, 0.0]);
    assert_eq!(rows[2], [0.0, 0.0, 1.0, 0.0]);

    let mut bytes = frame(&entries);
    bytes.extend(object(
        4,
        &[0x5f, 0x80, 0x01, 0, 0, 0x5f, 0x03, 0x82],
        &name_value(0x37, 0x38),
    ));
    bytes.extend(object(
        5,
        &[0x5f, 0x80, 0x01, 0, 0, 0x5f, 0x03, 0x83],
        &identity_position(0x39),
    ));
    let mut losses = Vec::new();
    super::record_losses(
        &mut losses,
        super::admission(crate::V5DocumentKind::CatProduct, &bytes),
        crate::V5DocumentKind::CatProduct,
    );
    assert!(losses.iter().any(|loss| {
        loss.code == crate::loss::CatiaLossCode::AssemblyPlacementsNotTransferred.kind()
    }));
}

#[test]
fn a_shared_link_a_foreign_attribute_and_a_non_rotation_stay_unplaced() {
    let entries = [
        "ASMPRODUCT",
        "Housing",
        "Part",
        "_InstanceName",
        "Part.1",
        "Part.2",
        "_Position",
    ];
    let shared = placed(
        &entries,
        &[
            object(
                4,
                &[0x80, 0x11, 0, 0, 0, 0x02, 0xfd, 0x82],
                &name_value(0x37, 0x38),
            ),
            object(
                7,
                &[0x80, 0x11, 0, 0, 0, 0x02, 0xfd, 0x82],
                &name_value(0x37, 0x39),
            ),
            object(
                5,
                &[0x80, 0x11, 0, 0, 0, 0x02, 0xfd, 0x83],
                &identity_position(0x3a),
            ),
        ],
    );
    assert!(shared.iter().all(Option::is_none));

    let foreign = placed(
        &entries,
        &[
            object(
                4,
                &[0x80, 0x11, 0, 0, 0, 0x02, 0xfd, 0x82],
                &name_value(0x37, 0x38),
            ),
            object(
                5,
                &[0x80, 0x11, 0, 0, 0, 0x02, 0xfd, 0x83],
                &identity_position(0x50),
            ),
        ],
    );
    assert!(foreign[0].is_none());

    let mut ones = vec![0x3a, 0xe8, 0xf4, 0x07, 0x37, 0x8d, 0x81];
    ones.extend_from_slice(&[0xe7; 12]);
    ones.push(0xfe);
    let turned = placed(
        &entries,
        &[
            object(
                4,
                &[0x80, 0x11, 0, 0, 0, 0x02, 0xfd, 0x82],
                &name_value(0x37, 0x38),
            ),
            object(5, &[0x80, 0x11, 0, 0, 0, 0x02, 0xfd, 0x83], &ones),
        ],
    );
    assert!(turned[0].is_none());

    let mut trailed = quarter_turn(0x3a);
    trailed.push(0x01);
    let kept = placed(
        &entries,
        &[
            object(
                4,
                &[0x80, 0x11, 0, 0, 0, 0x02, 0xfd, 0x82],
                &name_value(0x37, 0x38),
            ),
            object(5, &[0x80, 0x11, 0, 0, 0, 0x02, 0xfd, 0x83], &trailed),
            object(9, &[0x01, 0x02], &[0x01, 0x02]),
        ],
    );
    assert!(kept[0].is_some());

    let abbreviated = vec![0x3a, 0x81, 0xe8, 0xe0, 0x1a, 0x37, 0xfe, 0xfe];
    let unread = placed(
        &entries,
        &[
            object(
                4,
                &[0x80, 0x11, 0, 0, 0, 0x02, 0xfd, 0x82],
                &name_value(0x37, 0x38),
            ),
            object(5, &[0x80, 0x11, 0, 0, 0, 0x02, 0xfd, 0x83], &abbreviated),
        ],
    );
    assert!(unread[0].is_none());
}
