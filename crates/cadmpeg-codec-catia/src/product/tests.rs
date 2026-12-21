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
fn an_instance_frame_without_a_root_marker_transfers_its_instances() {
    let (root, instances) = names(&[
        "catalogManager",
        "catalogLinks",
        "Bracket",
        "_InstanceName",
        "Bracket.1",
        "Pin",
        "_InstanceName",
        "Pin.2",
        "Coincidence.3",
        "_PartNumber",
        "_Reps",
    ]);
    assert!(root.is_none());
    assert_eq!(
        instances,
        vec![
            ("Bracket.1".to_owned(), "Bracket".to_owned()),
            ("Pin.2".to_owned(), "Pin".to_owned()),
        ]
    );
}

#[test]
fn an_assembly_frame_wins_over_a_larger_instance_frame() {
    let mut bytes = frame(&[
        "catalogLinks",
        "Bolt",
        "_InstanceName",
        "Bolt.1",
        "_PartNumber",
        "_Reps",
        "Washer",
        "_InstanceName",
        "Washer.1",
        "_Position",
        "PRDREP",
    ]);
    bytes.extend(frame(&[
        "ASMPRODUCT",
        "Housing",
        "Housing",
        "_InstanceName",
        "Housing.1",
        "_PartNumber",
    ]));
    let structure = read(&bytes).expect("structure pool");
    assert_eq!(structure.root_name.as_deref(), Some("Housing"));
    assert_eq!(
        structure
            .instances
            .iter()
            .map(|instance| instance.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Housing.1"]
    );
}

#[test]
fn an_empty_assembly_frame_does_not_read_another_instance_frame() {
    let mut bytes = frame(&["ASMPRODUCT", "_InstanceName", "_PartNumber", "_Reps"]);
    bytes.extend(frame(&[
        "Bolt",
        "_InstanceName",
        "Bolt.1",
        "_PartNumber",
        "_Reps",
    ]));
    assert!(read(&bytes).is_none());
}

#[test]
fn a_frame_without_a_product_marker_transfers_nothing() {
    let bytes = frame(&["Point.1", "Format.2", "CONNECTOR", "CONNECTION", "Widget.4"]);
    assert!(read(&bytes).is_none());
}

#[test]
fn one_vocabulary_token_is_not_a_pool() {
    assert!(read(&frame(&["Bracket", "_InstanceName", "Bracket.1"])).is_none());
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

fn inclusive(text: &str) -> Vec<u8> {
    let mut bytes = vec![u8::try_from(text.len() + 1).expect("fixture text")];
    bytes.extend_from_slice(text.as_bytes());
    bytes
}

fn identity_run(intervals: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (index, payload) in intervals.iter().enumerate() {
        bytes.push(0xea);
        let entity_id = u32::try_from(index + 1).expect("fixture identity");
        bytes.extend_from_slice(&entity_id.to_le_bytes());
        bytes.push(0x81);
        bytes.extend_from_slice(payload);
    }
    bytes.extend_from_slice(b"\xde\x04\xfe\xfe\x12CATCatalogManager");
    bytes
}

fn reference_interval(name: &str) -> Vec<u8> {
    let mut bytes = vec![0xfe, 0xfe, 0xfe, 0x00];
    bytes.extend(inclusive(name));
    bytes.push(0x80);
    bytes
}

fn instance_interval(name: &str) -> Vec<u8> {
    let mut bytes = vec![0xe8, 0x00, 0x12, 0x01];
    bytes.extend(inclusive(name));
    bytes.push(0xfe);
    bytes
}

fn identity_names(bytes: &[u8]) -> Vec<(String, String)> {
    read(bytes)
        .expect("identity instances")
        .instances
        .into_iter()
        .map(|instance| (instance.name, instance.part_number))
        .collect()
}

#[test]
fn identity_run_pairs_an_instance_with_the_preceding_reference_name() {
    let bytes = identity_run(&[
        b"catalogLinks".to_vec(),
        reference_interval("Housing"),
        instance_interval("Body.1"),
        instance_interval("Body.2"),
    ]);
    assert_eq!(
        identity_names(&bytes),
        vec![
            ("Body.1".to_owned(), "Housing".to_owned()),
            ("Body.2".to_owned(), "Housing".to_owned()),
        ]
    );
}

#[test]
fn identity_run_reads_the_e9_text_opener() {
    let mut instance = vec![0xe9, 0x00, 0x12, 0x04, 0x01];
    instance.extend(inclusive("Bracket.1"));
    instance.push(0xfe);
    let bytes = identity_run(&[
        b"catalogLinks".to_vec(),
        reference_interval("Bracket"),
        instance,
    ]);
    assert_eq!(
        identity_names(&bytes),
        vec![("Bracket.1".to_owned(), "Bracket".to_owned())]
    );
}

#[test]
fn identity_run_uses_a_stored_stem_when_the_preceding_interval_has_no_reference() {
    let bytes = identity_run(&[
        b"catalogLinks".to_vec(),
        reference_interval("Wheel"),
        b"Shape 1".to_vec(),
        instance_interval("Wheel.1"),
    ]);
    assert_eq!(
        identity_names(&bytes),
        vec![("Wheel.1".to_owned(), "Wheel".to_owned())]
    );
}

#[test]
fn identity_constraint_text_is_not_an_instance() {
    let bytes = identity_run(&[
        b"catalogLinks".to_vec(),
        reference_interval("Housing"),
        instance_interval("Coincidence.1"),
    ]);
    assert!(read(&bytes).is_none());
}

#[test]
fn a_framed_instance_pool_is_not_replaced_by_an_identity_run() {
    let mut bytes = frame(&[
        "ASMPRODUCT",
        "Asm",
        "Bolt",
        "_InstanceName",
        "Bolt.1",
        "_PartNumber",
    ]);
    bytes.extend(identity_run(&[
        b"catalogLinks".to_vec(),
        reference_interval("Housing"),
        instance_interval("Body.1"),
    ]));
    let structure = read(&bytes).expect("framed pool");
    assert_eq!(
        structure
            .instances
            .iter()
            .map(|instance| instance.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Bolt.1"]
    );
}

#[test]
fn an_identity_instance_without_a_reference_name_is_not_transferred() {
    let bytes = identity_run(&[
        b"catalogLinks".to_vec(),
        b"catalogLinks".to_vec(),
        instance_interval("Loose.1"),
    ]);
    assert!(read(&bytes).is_none());
}
