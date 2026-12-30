use crate::container;
use crate::om::reference_value::{DirectReference, RecordReference};
use crate::test_support::decode_prt;
use crate::test_support::test_bytes::zlib_compress;
use crate::test_support::test_prt::prt_with_named_payloads;
use crate::test_support::test_prt::rmfastload_prt;
use crate::test_support::test_streams::partition_stream;
use cadmpeg_core::decode::ResourceDimension;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::CodecError;
fn native_fastload_result(
    adjust: impl FnOnce(&mut cadmpeg_core::decode::DecodePolicy),
) -> Result<
    Option<(
        super::super::RmFastLoadObjectIdTable,
        Vec<super::super::RmFastLoadObjectId>,
    )>,
    CodecError,
> {
    let file = rmfastload_prt();

    cadmpeg_core::decode::test_support::with_decode_context_over(&file, adjust, |ctx| {
        let container = container::scan_bytes(file.as_slice())?;
        super::super::rmfastload_object_id_table(ctx, &container)
    })
}

fn assert_fastload_limit(error: &CodecError, dimension: ResourceDimension, operation: &str) {
    let CodecError::ResourceLimit(limit) = error else {
        panic!("FastLoad must return a resource refusal: {error}");
    };
    assert_eq!(limit.dimension, dimension);
    assert_eq!(limit.operation, operation);
}

#[test]
fn decode_rejects_ambiguous_nx_arrangement_table_atomically() {
    for arrangements in [
        br#"<Arrangements><Arrangement Default="YES" Name="Model"/><Arrangement Default="YES" Name="Exploded"/></Arrangements>"#.as_slice(),
        br#"<Arrangements><Arrangement Default="YES" Name="Model"/><Arrangement Default="NO" Name="Model"/></Arrangements>"#.as_slice(),
    ] {
        let file = prt_with_named_payloads(&[
            ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
            ("/Root/part/arrangements", arrangements.to_vec()),
        ]);
        let result = decode_prt(file);
        assert!(result.ir().native.namespace_any("nx").is_none_or(|namespace| {
            namespace
                .arena_as::<super::super::Configuration>("configurations")
                .expect("required invariant")
                .is_empty()
        }));
        assert!(result.ir().design.arrangements.is_empty());
    }
}

#[test]
fn decode_rejects_duplicate_nx_configuration_stream_paths_atomically() {
    let arrangements =
        br#"<Arrangements><Arrangement Default="YES" Name="Model"/></Arrangements>"#.to_vec();
    let attributes = br#"<UgAttributes version="4"><Attribute owner="part" pdmBased="false" utf8title="NX_Arrangement" utf8value="Model" version="3" type="StringAttributeType"/></UgAttributes>"#.to_vec();
    let file = prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
        ("/Root/part/arrangements", arrangements.clone()),
        ("/Root/part/arrangements", arrangements.clone()),
        ("/Root/part/attrs", attributes.clone()),
    ]);
    let result = decode_prt(file);
    assert!(result.ir().design.arrangements.is_empty());

    let file = prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
        ("/Root/part/arrangements", arrangements),
        ("/Root/part/attrs", attributes.clone()),
        ("/Root/part/attrs", attributes),
    ]);
    let result = decode_prt(file);
    assert_eq!(result.ir().design.arrangements.len(), 1);
    assert!(result.ir().design.scopes[0].active_arrangements.is_empty());
    assert!(result
        .ir()
        .native
        .namespace_any("nx")
        .is_none_or(|namespace| {
            namespace
                .arena_as::<super::super::PartAttribute>("part_attributes")
                .expect("required invariant")
                .is_empty()
        }));
}

#[test]
fn native_external_references_keep_empty_strings_at_their_ordinals() {
    let own = crate::test_support::test_streams::external_reference_stream_with_strings(&[
        "own.prt",
        "",
        "dirB",
        "",
        "child.prt",
    ]);
    let mut child = own.clone();
    // Slot zero of record 6 follows its count and marker.
    child[58] = 4;
    let file = prt_with_named_payloads(&[
        ("/Root/ExternalReferences", child),
        ("/Root/UG_PART/ExternalReferences", own),
    ]);
    let container = crate::container::scan_bytes(file.as_slice())
        .expect("indexed external-reference container");
    let references = super::super::external_references(&container).expect("external references");
    assert_eq!(
        references
            .iter()
            .map(|reference| (reference.ordinal, reference.path.as_str()))
            .collect::<Vec<_>>(),
        [
            (0, "own.prt"),
            (1, ""),
            (2, "dirB"),
            (3, ""),
            (4, "child.prt")
        ]
        .repeat(2)
    );
    let records =
        super::super::external_reference_records(&container).expect("external-reference records");
    let uses = super::super::external_reference_record_string_uses(&records, &references)
        .expect("external-reference string uses");
    assert_eq!(
        uses.iter()
            .map(|use_| use_.string_index)
            .collect::<Vec<_>>(),
        [4, 1, 2, 3, 0, 1, 2, 3]
    );
    let children = super::super::external_reference_record_children(&records, &references, &uses);
    // The record whose slot zero names the part itself states no child.
    assert_eq!(children.len(), 1);
    assert_eq!(children[0].external_record, records[0].id);
}

#[test]
fn persistent_handle_identity_bridges_om_and_external_records() {
    let reference = super::super::ObjectReference {
        id: "nx:test:reference#0".into(),
        record: "nx:test:om-record#0".into(),
        object_id: 1,
        ordinal: 0,
        reference: RecordReference::Direct(DirectReference::PersistentHandle(0x1020_3040)),
        source_entry: "om".into(),
        source_offset: 0,
    };
    let external = super::super::ExternalReferenceRecord {
        id: "nx:test:external-record#6".into(),
        record_id: 6,
        entry_ordinal: 0,
        declared_count: 1,
        id_slots: [0; 4],
        handles: crate::container::extref_handles::ExtrefHandles::new(vec![
            0x1020_3040,
            0x1020_3040,
        ])
        .unwrap(),
        tail_byte_len: 0,
        source_entry: "external".into(),
        source_offset: 10,
    };
    let control = super::super::DataBlockControlReference {
        id: "nx:test:control-reference#0".into(),
        data_block: "nx:test:control-block#0".into(),
        ordinal: 0,
        reference: DirectReference::PersistentHandle(0x1020_3040),
        source_offset: 20,
    };

    let tail_pair = super::super::ExternalReferenceTailReferencePair {
        id: "nx:test:tail-pair#0".into(),
        handle_set_record: external.id.clone(),
        ordinal: 0,
        persistent_handle: 0x5060_7080,
        tagged_reference: crate::om::reference_value::Tagged28::try_from(7).unwrap(),
        source_offset: 30,
    };

    let handles =
        super::super::persistent_handles(&[reference], &[control], &[external], &[tail_pair])
            .unwrap();

    assert_eq!(handles.len(), 2);
    assert_eq!(handles[0].records, ["nx:test:om-record#0"]);
    assert_eq!(handles[0].occurrence_count, 2);
    assert_eq!(handles[0].data_blocks, ["nx:test:control-block#0"]);
    assert_eq!(handles[0].external_records, ["nx:test:external-record#6"]);
    assert_eq!(handles[0].external_occurrence_count, 2);
    assert_eq!(handles[1].value, 0x5060_7080);
    assert_eq!(handles[1].external_records, ["nx:test:external-record#6"]);
    assert_eq!(handles[1].external_occurrence_count, 1);
}

#[test]
fn nx_control_handle_pairs_require_maximal_runs_of_exactly_two() {
    let reference = |ordinal: u32, offset: u64| super::super::DataBlockControlReference {
        id: format!("reference#{ordinal}"),
        data_block: "block#0".into(),
        ordinal,
        reference: DirectReference::PersistentHandle(ordinal + 100),
        source_offset: offset,
    };
    let references = [
        reference(0, 10),
        reference(1, 15),
        reference(2, 30),
        reference(3, 35),
        reference(4, 40),
    ];
    let pairs = crate::test_support::with_decode_context(|ctx| {
        super::super::data_block_control_handle_pairs(ctx, &references)
    })
    .unwrap();
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].id, "nx:om-data-block-control:handle-pair#10");
    assert_eq!(pairs[0].first_reference, "reference#0");
    assert_eq!(pairs[0].second_reference, "reference#1");
    assert_eq!(pairs[0].first_handle, 100);
    assert_eq!(pairs[0].second_handle, 101);
}

#[test]
fn nx_object_record_handle_pairs_do_not_cross_records_or_long_runs() {
    let reference = |record: &str, ordinal: u32, offset: u64| super::super::ObjectReference {
        id: format!("{record}:reference#{ordinal}"),
        record: record.into(),
        object_id: 7,
        ordinal,
        reference: RecordReference::Direct(DirectReference::PersistentHandle(ordinal + 100)),
        source_entry: "om".into(),
        source_offset: offset,
    };
    let references = [
        reference("record#0", 0, 10),
        reference("record#0", 1, 15),
        reference("record#0", 2, 30),
        reference("record#0", 3, 35),
        reference("record#0", 4, 40),
        reference("record#1", 5, 20),
        reference("record#1", 6, 25),
    ];

    let pairs = super::super::object_record_handle_pairs(&references);
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0].record, "record#0");
    assert_eq!(pairs[0].first_reference, "record#0:reference#0");
    assert_eq!(pairs[0].second_reference, "record#0:reference#1");
    assert_eq!(pairs[0].object_id, 7);
    assert_eq!(pairs[1].record, "record#1");
    assert_eq!(pairs[1].source_offset, 20);
}

#[test]
fn fastload_native_records_refuse_entity_limit_before_creation() {
    let adjust_policy = |policy: &mut cadmpeg_core::decode::DecodePolicy| {
        policy.limits.max_entities = 50;
    };
    let error = native_fastload_result(adjust_policy)
        .expect_err("fifty members and table need fifty-one entities");
    assert_fastload_limit(
        &error,
        ResourceDimension::Entities,
        "admit NX FastLoad native entities",
    );
}

#[test]
fn data_block_column_index_tables_require_complete_mode_and_target_sequence() {
    use super::super::data_block_column_index_tables;
    use crate::native::om::column_row::{DataBlockLinkedIndexRow, DataBlockTargetIndexRow};
    use crate::om::column_row::{LinkedRow, TargetRow};
    use crate::om::compact::CompactIndexTarget;

    let linked = |id: &str, target: u32, mode, offset: u64| DataBlockLinkedIndexRow {
        id: id.into(),
        section_ordinal: 2,
        ordinal: 0,
        frame: LinkedRow::<String, u64>::new(
            crate::om::compact::CompactIndexAtom::from_wire(20, &[128, 20]).unwrap(),
            crate::om::discriminators::LinkedIndexDiscriminator::Form16,
            CompactIndexTarget {
                atom: crate::om::compact::CompactIndexAtom::from_wire(
                    target,
                    &[u8::try_from(target).expect("fixture value fits u8")],
                )
                .unwrap(),
                target: format!("block#{target}"),
            },
            [5, 6, 7].map(|value| CompactIndexTarget {
                atom: crate::om::compact::CompactIndexAtom::read(&[value]).unwrap(),
                target: format!("block#{value}"),
            }),
            crate::om::discriminators::LinkedIndexFlag::Form03,
            mode,
            offset,
        )
        .unwrap(),
        source_entry: "entry".into(),
        opening_data_block: format!("opening-block-{id}"),
        opening_block_offset: 8,
    };
    let target = |id: &str, index: u32, mode, offset: u64| DataBlockTargetIndexRow {
        id: id.into(),
        section_ordinal: 2,
        ordinal: 0,
        frame: TargetRow::<String, u64>::new(
            CompactIndexTarget {
                atom: crate::om::compact::CompactIndexAtom::from_wire(
                    index,
                    &[u8::try_from(index).expect("fixture value fits u8")],
                )
                .unwrap(),
                target: format!("block#{index}"),
            },
            [5, 6, 7].map(|value| CompactIndexTarget {
                atom: crate::om::compact::CompactIndexAtom::read(&[value]).unwrap(),
                target: format!("block#{value}"),
            }),
            mode,
            offset,
        )
        .unwrap(),
        source_entry: "entry".into(),
        opening_data_block: format!("opening-block-{id}"),
        opening_block_offset: 8,
    };
    let linked_rows = [
        linked(
            "opening",
            63,
            crate::om::discriminators::IndexRowMode::Form07,
            100,
        ),
        linked(
            "linked-59",
            59,
            crate::om::discriminators::IndexRowMode::Form04,
            200,
        ),
        linked(
            "linked-58",
            58,
            crate::om::discriminators::IndexRowMode::Form04,
            225,
        ),
    ];
    let target_rows = [
        target(
            "target-62",
            62,
            crate::om::discriminators::IndexRowMode::Form07,
            125,
        ),
        target(
            "target-61",
            61,
            crate::om::discriminators::IndexRowMode::Form07,
            150,
        ),
        target(
            "target-60",
            60,
            crate::om::discriminators::IndexRowMode::Form04,
            175,
        ),
    ];

    let tables = data_block_column_index_tables(&linked_rows, &target_rows);
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].id, "nx:om-data-block-column-index-tables:table#2");
    assert_eq!(tables[0].opening_linked_row, "opening");
    assert_eq!(
        tables[0].rows.target_rows(),
        ["target-62", "target-61", "target-60"]
    );
    assert_eq!(tables[0].rows.linked_rows(), ["linked-59", "linked-58"]);
    assert_eq!(
        json::to_value(&tables[0]).unwrap()["first_target_index"],
        63
    );
    assert_eq!(tables[0].rows.last_target_index(), 58);
    assert_eq!(tables[0].source_offset, 100);

    let mut gap = target_rows.clone();
    gap[1] = target(
        "target-61",
        60,
        crate::om::discriminators::IndexRowMode::Form07,
        150,
    );
    assert!(data_block_column_index_tables(&linked_rows, &gap).is_empty());
    let mut incomplete_mode = target_rows.clone();
    incomplete_mode[2] = target(
        "target-60",
        60,
        crate::om::discriminators::IndexRowMode::Form07,
        175,
    );
    assert!(data_block_column_index_tables(&linked_rows, &incomplete_mode).is_empty());
}

#[test]
fn external_reference_record_slots_resolve_atomically_in_the_same_stream() {
    use super::super::{
        external_reference_record_children, external_reference_record_string_uses,
        ExternalReference, ExternalReferenceRecord,
    };

    let references = (0..4)
        .map(|ordinal| ExternalReference {
            id: format!("reference#{ordinal}"),
            ordinal,
            path: format!("value-{ordinal}"),
            source_entry: "stream".into(),
            source_offset: 100 + u64::from(ordinal),
        })
        .collect::<Vec<_>>();
    let record = ExternalReferenceRecord {
        id: "nx:external-reference-record:stream#7".into(),
        record_id: 7,
        entry_ordinal: 0,
        declared_count: 2,
        id_slots: [3, 0, 1, 2],
        handles: crate::container::extref_handles::ExtrefHandles::new(vec![10, 20, 20]).unwrap(),
        tail_byte_len: 5,
        source_entry: "stream".into(),
        source_offset: 20,
    };
    let uses = external_reference_record_string_uses(std::slice::from_ref(&record), &references)
        .expect("complete string use lane");
    assert_eq!(uses.len(), 4);
    assert_eq!(
        uses[0].id,
        "nx:external-reference-record-string-use:stream#7-0"
    );
    assert_eq!(
        uses.iter()
            .map(|use_| u8::from(use_.slot))
            .collect::<Vec<_>>(),
        [0, 1, 2, 3]
    );
    assert_eq!(
        uses.iter()
            .map(|use_| use_.string_index)
            .collect::<Vec<_>>(),
        [3, 0, 1, 2]
    );
    assert_eq!(uses[1].external_reference, "reference#0");
    assert_eq!(uses[1].source_offset, 31);
    let mut child_references = references.clone();
    child_references[3].path = "child.prt".into();
    let child_uses =
        external_reference_record_string_uses(std::slice::from_ref(&record), &child_references)
            .expect("complete child string use lane");
    let children = external_reference_record_children(
        std::slice::from_ref(&record),
        &child_references,
        &child_uses,
    );
    assert_eq!(children.len(), 1);
    assert_eq!(children[0].external_record, record.id);
    assert_eq!(children[0].name_reference, "reference#3");
    assert_eq!(children[0].directory_reference, "reference#1");
    assert!(
        external_reference_record_children(std::slice::from_ref(&record), &references, &uses)
            .is_empty()
    );
    let mut other_stream_references = references.clone();
    for reference in &mut other_stream_references {
        reference.source_entry = "/Root/other".into();
    }
    let mut all_references = references.clone();
    all_references.extend(other_stream_references);
    let mut other_record = record.clone();
    other_record.id = "nx:external-reference-record:/Root/other#7".into();
    other_record.source_entry = "/Root/other".into();
    let both =
        external_reference_record_string_uses(&[record.clone(), other_record], &all_references)
            .expect("two streams that reuse a record id");
    let ids = both
        .iter()
        .map(|use_| use_.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), 8);
    assert!(ids.iter().all(|id| cadmpeg_ir::ids::is_valid_identity(id)));

    let mut out_of_range = record.clone();
    out_of_range.id_slots[2] = 4;
    assert!(
        external_reference_record_string_uses(&[out_of_range], &references)
            .expect("unresolved slot")
            .is_empty()
    );
    let mut duplicate = references.clone();
    duplicate.push(references[0].clone());
    assert!(external_reference_record_string_uses(&[record], &duplicate)
        .expect("duplicate slot")
        .is_empty());
}

#[test]
fn duplicate_external_reference_directory_entries_have_distinct_ids() {
    let stream = crate::test_support::test_streams::external_reference_stream();
    let file = prt_with_named_payloads(&[
        ("/Root/UG_PART/ExternalReferences", stream.clone()),
        ("/Root/UG_PART/ExternalReferences", stream),
    ]);
    let container = container::scan_bytes(file.as_slice()).expect("duplicate extref container");
    let records = super::super::external_reference_records(&container).expect("extref records");
    assert_eq!(records.len(), 2);
    let record_ids = records
        .iter()
        .map(|record| record.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(record_ids.len(), records.len());
    let indexed =
        super::super::external_reference_indexed_records(&container, &records, &mut Vec::new());
    assert_eq!(indexed.len(), 4);
    let indexed_ids = indexed
        .iter()
        .map(|record| record.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(indexed_ids.len(), indexed.len());
    let linked = indexed
        .iter()
        .filter_map(|record| record.handle_set_record.as_deref())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        linked, record_ids,
        "every duplicate-named external reference record must link its own indexed record: {indexed:#?}"
    );
    for rec in &records {
        let matching = indexed
            .iter()
            .filter(|idx| idx.handle_set_record.as_deref() == Some(rec.id.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            matching.len(),
            1,
            "expected one indexed record linked to {}",
            rec.id
        );
        assert_eq!(matching[0].record_id, rec.record_id);
        assert_eq!(
            matching[0]
                .id
                .strip_prefix("nx:external-reference-indexed-record:"),
            rec.id.strip_prefix("nx:external-reference-record:"),
            "indexed record and decoded record must share the same disambiguated key"
        );
    }
}

#[test]
fn decode_refuses_duplicate_or_invalid_material_texture_catalog() {
    let tiff = vec![b'I', b'I', 42, 0, 8, 0, 0, 0, 0, 0];
    let catalog = |unmapped: &str| {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><folderContents><folderProperties location="materialsTif/a" unmappedLocation="materialsTif/{unmapped}"><createTime>t1</createTime><modifyTime>t2</modifyTime></folderProperties></folderContents>"#
        )
        .into_bytes()
    };
    let duplicate = prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
        ("/Root/materialsTif/a", tiff.clone()),
        ("/Root/qafmetadata", catalog("First")),
        ("/Root/qafmetadata", catalog("Second")),
    ]);
    let result = decode_prt(duplicate);
    assert!(result
        .ir()
        .native
        .namespace_any("nx")
        .is_none_or(|namespace| {
            namespace
                .arena_as::<super::super::MaterialTextureCatalogEntry>(
                    "material_texture_catalog_entries",
                )
                .expect("catalog arena")
                .is_empty()
        }));
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
                && loss.message.contains("/Root/qafmetadata")
        }),
        "expected record.unreadable loss for duplicate /Root/qafmetadata, got: {:?}",
        result.report().losses
    );

    let missing_asset = prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
        ("/Root/qafmetadata", catalog("Missing")),
    ]);
    let result = decode_prt(missing_asset);
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
                && loss.message.contains("/Root/qafmetadata")
        }),
        "expected record.unreadable loss for invalid /Root/qafmetadata, got: {:?}",
        result.report().losses
    );
}

#[test]
fn decode_reports_unreadable_part_attributes() {
    let invalid_attr = br#"<?xml version="1.0" encoding="UTF-8"?><UgAttributes version="4"><Attribute owner="part" utf8title="A" utf8value="1" version="3" type="StringAttributeType"/></UgAttributes>"#.to_vec();
    let valid_attr = br#"<?xml version="1.0" encoding="UTF-8"?><UgAttributes version="4"><Attribute owner="part" pdmBased="false" utf8title="A" utf8value="1" version="3" type="StringAttributeType"/></UgAttributes>"#.to_vec();
    for (label, entries) in [
        (
            "missing pdmBased",
            vec![
                ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
                ("/Root/part/attrs", invalid_attr),
            ],
        ),
        (
            "duplicate stream",
            vec![
                ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
                ("/Root/part/attrs", valid_attr.clone()),
                ("/Root/part/attrs", valid_attr),
            ],
        ),
    ] {
        let result = decode_prt(prt_with_named_payloads(&entries));
        assert!(
            result.report().losses.iter().any(|loss| {
                loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
                    && loss.message.contains("/Root/part/attrs")
            }),
            "{label}: expected record.unreadable loss for /Root/part/attrs, got: {:?}",
            result.report().losses
        );
    }
}

#[test]
fn plain_qafmetadata_without_unmapped_location_has_no_loss() {
    let plain = br#"<?xml version="1.0" encoding="UTF-8"?><folderContents><folderProperties location="images/preview"><createTime>t1</createTime><modifyTime>t2</modifyTime></folderProperties><folderProperties location="materialsTif/a"><createTime>t3</createTime><modifyTime>t4</modifyTime></folderProperties></folderContents>"#.to_vec();
    let file = prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
        ("/Root/qafmetadata", plain),
    ]);
    let result = decode_prt(file);
    assert!(result
        .ir()
        .native
        .namespace_any("nx")
        .is_none_or(|namespace| {
            namespace
                .arena_as::<super::super::MaterialTextureCatalogEntry>(
                    "material_texture_catalog_entries",
                )
                .expect("catalog arena")
                .is_empty()
        }));
    assert!(
        !result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("/Root/qafmetadata")),
        "unexpected loss for plain /Root/qafmetadata: {:?}",
        result.report().losses
    );
    assert!(
        !result
            .ir()
            .native_unknowns("nx")
            .unwrap_or_default()
            .iter()
            .any(|u| u.id.as_str().contains("asset-catalog")),
        "unexpected retained record for plain /Root/qafmetadata"
    );

    let broken = prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
        ("/Root/qafmetadata", b"<folderContents><broken".to_vec()),
    ]);
    let result = decode_prt(broken);
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
                && loss.message.contains("/Root/qafmetadata")
        }),
        "expected record.unreadable loss for broken /Root/qafmetadata, got: {:?}",
        result.report().losses
    );
}

#[test]
fn decode_part_attributes_versions_empty_and_undeclared_xsi() {
    let v3 = br#"<?xml version="1.0" encoding="UTF-8"?><UgAttributes version="3" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><Attribute owner="part" pdmBased="false" title="k" utf8title="Key" value="v" utf8value="Val" version="3" xsi:type="StringAttributeType"/></UgAttributes>"#.to_vec();
    let result = decode_prt(prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
        ("/Root/part/attrs", v3),
    ]));
    let attrs = result
        .ir()
        .native
        .namespace_any("nx")
        .expect("nx namespace")
        .arena_as::<super::super::PartAttribute>("part_attributes")
        .expect("part_attributes arena");
    assert_eq!(attrs.len(), 1);
    assert_eq!(attrs[0].title, "Key");
    assert_eq!(attrs[0].value, "Val");
    assert_eq!(attrs[0].value_type, "StringAttributeType");
    assert!(
        !result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("/Root/part/attrs")),
        "unexpected loss for v3 /Root/part/attrs: {:?}",
        result.report().losses
    );

    for empty in [
        br#"<?xml version="1.0" encoding="UTF-8"?><UgAttributes/>"#.to_vec(),
        br#"<?xml version="1.0" encoding="UTF-8"?><UgAttributes version="3"/>"#.to_vec(),
    ] {
        let result = decode_prt(prt_with_named_payloads(&[
            ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
            ("/Root/part/attrs", empty),
        ]));
        assert!(result
            .ir()
            .native
            .namespace_any("nx")
            .is_none_or(|namespace| {
                namespace
                    .arena_as::<super::super::PartAttribute>("part_attributes")
                    .expect("part_attributes arena")
                    .is_empty()
            }));
        assert!(
            !result
                .report()
                .losses
                .iter()
                .any(|loss| loss.message.contains("/Root/part/attrs")),
            "unexpected loss for empty /Root/part/attrs: {:?}",
            result.report().losses
        );
    }

    let undeclared_xsi = br#"<?xml version="1.0" encoding="UTF-8"?><UgAttributes><Attribute owner="part" pdmBased="false" title="Title" value="Value" version="3" xsi:type="StringAttributeType"/></UgAttributes>"#.to_vec();
    let result = decode_prt(prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
        ("/Root/part/attrs", undeclared_xsi),
    ]));
    let attrs = result
        .ir()
        .native
        .namespace_any("nx")
        .expect("nx namespace")
        .arena_as::<super::super::PartAttribute>("part_attributes")
        .expect("part_attributes arena");
    assert_eq!(attrs.len(), 1);
    assert_eq!(attrs[0].title, "Title");
    assert_eq!(attrs[0].value, "Value");
    assert_eq!(attrs[0].value_type, "StringAttributeType");
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == crate::loss::NxLossCode::PartAttributesSchemaAssumed.kind()
                && loss.message.contains("missing UgAttributes version")
                && loss.message.contains("undeclared xsi namespace prefix")
        }),
        "expected PartAttributesSchemaAssumed loss, got: {:?}",
        result.report().losses
    );
    assert!(
        !result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()),
        "did not expect record.unreadable loss, got: {:?}",
        result.report().losses
    );
}

#[test]
fn incomplete_part_attribute_keeps_valid_siblings_and_reports_loss() {
    let mixed = br#"<?xml version="1.0" encoding="UTF-8"?><UgAttributes version="4"><Other/><Attribute owner="part" utf8title="Bad" utf8value="0" version="3" type="StringAttributeType"/><Attribute owner="part" pdmBased="false" utf8title="Good" utf8value="1" version="3" type="StringAttributeType"/></UgAttributes>"#.to_vec();
    let result = decode_prt(prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
        ("/Root/part/attrs", mixed),
    ]));
    let attrs = result
        .ir()
        .native
        .namespace_any("nx")
        .expect("nx namespace")
        .arena_as::<super::super::PartAttribute>("part_attributes")
        .expect("part_attributes arena");
    assert_eq!(attrs.len(), 1);
    assert_eq!(attrs[0].title, "Good");
    assert_eq!(attrs[0].value, "1");
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
                && loss.message.contains("/Root/part/attrs")
                && loss.message.contains("'Other'")
        }),
        "expected record.unreadable loss for non-Attribute child 'Other', got: {:?}",
        result.report().losses
    );
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
                && loss.message.contains("/Root/part/attrs")
                && loss.message.contains("#1")
        }),
        "expected record.unreadable loss for incomplete Attribute #1, got: {:?}",
        result.report().losses
    );
}

#[test]
fn undeclared_xsi_skips_comments_pis_and_unrelated_errors() {
    let with_preamble = br#"<?xml version="1.0" encoding="UTF-8"?><!-- <UgAttributes --><UgAttributes><Attribute owner="part" pdmBased="false" title="Title" value="Value" version="3" xsi:type="StringAttributeType"/></UgAttributes>"#.to_vec();
    let with_pi = br#"<?xml version="1.0" encoding="UTF-8"?><?pi <UgAttributes ?><!-- <UgAttributes --><UgAttributes><Attribute owner="part" pdmBased="false" title="Title" value="Value" version="3" xsi:type="StringAttributeType"/></UgAttributes>"#.to_vec();
    for payload in [with_preamble, with_pi] {
        let result = decode_prt(prt_with_named_payloads(&[
            ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
            ("/Root/part/attrs", payload),
        ]));
        let attrs = result
            .ir()
            .native
            .namespace_any("nx")
            .expect("nx namespace")
            .arena_as::<super::super::PartAttribute>("part_attributes")
            .expect("part_attributes arena");
        assert_eq!(attrs.len(), 1);
        assert_eq!(attrs[0].title, "Title");
        assert_eq!(attrs[0].value, "Value");
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::NxLossCode::PartAttributesSchemaAssumed.kind()));
    }

    let unrelated =
        br#"<?xml version="1.0" encoding="UTF-8"?><UgAttributes><Attribute bad='xsi'</UgAttributes>"#
            .to_vec();
    let result = decode_prt(prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
        ("/Root/part/attrs", unrelated),
    ]));
    assert!(
        !result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::NxLossCode::PartAttributesSchemaAssumed.kind()),
        "unrelated malformed XML mentioning 'xsi' must not trigger namespace injection: {:?}",
        result.report().losses
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()));
}

#[test]
fn versionless_part_attributes_keep_entry_without_pdm_based_or_version() {
    let legacy = br#"<?xml version="1.0" encoding="UTF-8"?>
<UgAttributes><Attribute owner="part" title="T" value="V" xsi:type="StringAttributeType" utf8title="UT" utf8value="UV"/>
</UgAttributes>"#
        .to_vec();
    let result = decode_prt(prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", zlib_compress(&partition_stream())),
        ("/Root/part/attrs", legacy),
    ]));
    let attrs = result
        .ir()
        .native
        .namespace_any("nx")
        .expect("nx namespace")
        .arena_as::<super::super::PartAttribute>("part_attributes")
        .expect("part_attributes arena");
    assert_eq!(attrs.len(), 1);
    assert_eq!(attrs[0].title, "UT");
    assert_eq!(attrs[0].value, "UV");
    assert_eq!(attrs[0].value_type, "StringAttributeType");
    assert_eq!(attrs[0].pdm_based, None);
    assert_eq!(attrs[0].version, None);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == crate::loss::NxLossCode::PartAttributesSchemaAssumed.kind()
            && loss.message.contains("missing Attribute pdmBased")
            && loss.message.contains("missing Attribute version")
    }));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()));
}

#[test]
fn unreadable_expression_entry_and_extref_tail_charge_losses() {
    let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", Vec::new())]);
    let mut container = container::scan_bytes(file.as_slice()).unwrap();
    let oob = cadmpeg_core::decode::u64_from_index(container.data.len()) + 512;
    container.entries.push(container::DirEntry {
        name: "/Root/BadExpr".to_owned(),
        region: container::Region::Header,
        body: container::DirEntryBody::File {
            offset: oob,
            len: 8,
        },
    });
    let mut losses = Vec::new();
    let _ = super::super::expressions(&container, &[], &mut losses).unwrap();
    assert!(
        losses.iter().any(|loss| {
            loss.code == crate::loss::NxLossCode::ContainerNoncanonical.kind()
                && loss.message.contains("/Root/BadExpr")
        }),
        "expected ContainerNoncanonical for unreadable expression entry, got: {losses:?}"
    );

    // Out-of-bounds external_reference_empty_records entry charges a loss.
    let mut extref_losses = Vec::new();
    let bad_indexed = [super::super::ExternalReferenceIndexedRecord {
        id: "nx:external-reference-indexed-record:bad#1".to_owned(),
        record_id: 1,
        byte_len: 8,
        sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(&[]),
        handle_set_record: None,
        source_entry: "/Root/UG_PART/ExternalReferences".to_owned(),
        source_offset: oob,
    }];
    assert!(super::super::external_reference_empty_records(
        &container,
        &bad_indexed,
        &mut extref_losses
    )
    .is_empty());
    assert!(extref_losses.iter().any(|loss| {
        loss.code == crate::loss::NxLossCode::ContainerNoncanonical.kind()
            && loss.message.contains("bad#1")
    }));

    // Overflowing / out-of-bounds external_reference_tail_reference_pairs entry charges a loss.
    let mut tail_losses = Vec::new();
    let bad_records = [super::super::ExternalReferenceRecord {
        id: "nx:external-reference-record:bad#1".to_owned(),
        record_id: 1,
        entry_ordinal: 0,
        declared_count: 1,
        id_slots: [0; 4],
        handles: crate::container::extref_handles::ExtrefHandles::new(vec![1]).unwrap(),
        tail_byte_len: 8,
        source_entry: "/Root/UG_PART/ExternalReferences".to_owned(),
        source_offset: u64::MAX,
    }];
    assert!(super::super::external_reference_tail_reference_pairs(
        &container,
        &bad_records,
        &mut tail_losses
    )
    .unwrap()
    .is_empty());
    assert!(tail_losses.iter().any(|loss| {
        loss.code == crate::loss::NxLossCode::ContainerNoncanonical.kind()
            && loss.message.contains("bad#1")
    }));
}
