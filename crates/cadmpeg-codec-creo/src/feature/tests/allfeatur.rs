// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::{wire, EditableDecodeResult};

use crate::test_support::allfeatur_row;
use crate::test_support::assert_annotation;
use crate::test_support::build_prt;
use crate::test_support::test_design as design;
use crate::test_support::visibgeom_payload;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::Exactness;

use crate::container::{self};
use crate::CreoCodec;

#[test]
fn scan_binds_allfeatur_mixed_entity_table_to_known_feature() {
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    let allfeatur = allfeatur_row(
        4,
        [0xeb, 0x04],
        917,
        &[
            0xf8, 2, 0xf7, 0x1d, 0xfb, 0xe3, // two mixed entity references
            7, 0x80, 0xc8, 1, 0, 0xe3, // a materialized surface id
            0xf7, 0x1e, 9, 0x80, 0xc8, 2, 0, 0xe3, // a prefixed non-surface entity id
        ],
    );
    let data = build_prt(
        "c",
        &[
            ("VisibGeom", geometry),
            ("AllFeatur", allfeatur),
            ("MdlStatus", b"Protrusion id 4\0".to_vec()),
        ],
    );
    let scan = container::scan_bytes_ok(data.clone());

    assert_eq!(scan.features.entity_tables.len(), 1);
    let table = &scan.features.entity_tables[0];
    assert_eq!(table.feature_id, 4);
    assert_eq!(table.table_class_id, 29);
    assert_eq!(table.entry_ids(), vec![7, 9]);
    assert_eq!(table.entries.len(), 2);
    assert!(!table.entries[0].prefixed);
    assert!(table.entries[1].prefixed);
    assert_eq!(table.entries[0].entity_id, 7);
    assert_eq!(table.entries[1].entity_id, 9);
    assert_eq!(table.entries[0].class_id(), 200);
    assert_eq!(table.entries[1].class_id(), 200);
    assert_eq!(table.entries[0].source_entity_id(), Some(1));
    assert_eq!(table.entries[1].source_entity_id(), Some(2));
    assert_eq!(table.entries[0].end_offset, table.entries[1].offset - 2);
    assert_eq!(table.surface_ids(), vec![7]);
    assert_eq!(table.non_surface_entity_ids(), vec![9]);

    let result = EditableDecodeResult::from(crate::test_support::decode_prt(&data));
    let feature = design::feature(result.ir(), 4);
    assert_eq!(
        design::integers(feature, "generated_entities"),
        [7, 1, 200, 9, 2, 200]
    );
    let tables =
        &result.ir().native.namespace_any("creo").unwrap().arenas()["feature_entity_tables"];
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].fields().unwrap()["owner_feature_id"], 4);
    assert_eq!(tables[0].fields().unwrap()["table_class_id"], 29);
    assert_eq!(tables[0].fields().unwrap()["entry_ids"][0], 7);
    assert_eq!(tables[0].fields().unwrap()["entry_ids"][1], 9);
    assert_eq!(tables[0].fields().unwrap()["entries"][0]["class_id"], 200);
    assert_eq!(
        tables[0].fields().unwrap()["entries"][0]["source_entity_id"],
        1
    );
    assert_eq!(tables[0].fields().unwrap()["entries"][1]["prefixed"], true);
    assert_annotation(
        &result.source_fidelity().annotations,
        tables[0].id(),
        "creo:AllFeatur",
        cadmpeg_core::decode::u64_from_index(table.offset),
        "feature_entity_table",
        Exactness::ByteExact,
    );
}

#[test]
fn scan_rejects_feature_entity_table_that_crosses_the_next_feature_row() {
    let mut geometry = visibgeom_payload(2, 0);
    geometry.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    geometry.extend_from_slice(&[8, 0x22, 9, 0x01, 0, 0]);
    let mut allfeatur = allfeatur_row(
        4,
        [0xeb, 0x04],
        917,
        &[0xf8, 2, 0xf7, 0x1d, 0xfb, 0xe3, 7, 0x80, 0xc8, 1, 0, 0xe3],
    );
    // The second declared entry is absent before feature 9 starts.
    allfeatur.extend(allfeatur_row(9, [0x90, 0x01], 913, &[8, 0xe3]));
    let scan = container::scan_bytes_ok(build_prt(
        "c",
        &[("VisibGeom", geometry), ("AllFeatur", allfeatur)],
    ));

    assert!(scan.features.entity_tables.is_empty());
}

#[test]
fn scan_decodes_complete_allfeatur_loop_history_rosters() {
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    let allfeatur = allfeatur_row(
        4,
        [0xeb, 0x04],
        917,
        b"\xe0\x00lo_id_tab_ptr\0\xf8\x02\xf7\x60\xfb\xe3\
        \xe0\x01lo_hist\0\xf8\x06\x2a\x01\xf6\xe5\x02\xf1\xf7\x60\xe3\
        \x2b\x03\x04\xe4\xf6\x05\xe0\x00next\0",
    );
    let data = build_prt("c", &[("VisibGeom", geometry), ("AllFeatur", allfeatur)]);
    let scan = container::scan_bytes_ok(data.clone());

    assert_eq!(scan.features.loop_history_entries.len(), 2);
    assert_eq!(scan.features.loop_history_entries[0].feature_id, 4);
    assert_eq!(scan.features.loop_history_entries[0].ordinal, 0);
    assert_eq!(scan.features.loop_history_entries[0].loop_id, 42);
    assert_eq!(scan.features.loop_history_entries[1].ordinal, 1);
    assert_eq!(scan.features.loop_history_entries[1].loop_id, 43);

    let result = EditableDecodeResult::from(crate::test_support::decode_prt(&data));
    let records =
        &result.ir().native.namespace_any("creo").unwrap().arenas()["feature_loop_history_entries"];
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].fields().unwrap()["owner_feature_id"], 4);
    assert_eq!(records[0].fields().unwrap()["ordinal"], 0);
    assert_eq!(records[0].fields().unwrap()["loop_id"], 42);
    assert_eq!(
        crate::test_support::native_bytes(&records[0].fields().unwrap()["field_bytes"][0])[0],
        1
    );
    assert_eq!(
        records[0].fields().unwrap()["boundary"],
        "reference_continue"
    );
    assert_eq!(records[0].fields().unwrap()["boundary_reference"], 96);
    assert_eq!(records[1].fields().unwrap()["ordinal"], 1);
    assert_eq!(records[1].fields().unwrap()["loop_id"], 43);
    assert_eq!(
        records[1].fields().unwrap()["field_bytes"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    assert_eq!(records[1].fields().unwrap()["boundary"], "named_record");
    assert_eq!(records[0].fields().unwrap()["lo_subtype"], 1);
    assert_eq!(
        records[0].fields().unwrap()["operands"],
        cadmpeg_core::json!([null, 0, 0])
    );
    assert_eq!(records[0].fields().unwrap()["lo_type"], 2);
    assert_eq!(records[1].fields().unwrap()["lo_subtype"], 3);
    assert_eq!(
        records[1].fields().unwrap()["operands"],
        cadmpeg_core::json!([4, 1, null])
    );
    assert_eq!(records[1].fields().unwrap()["lo_type"], 5);
    assert_annotation(
        &result.source_fidelity().annotations,
        records[0].id(),
        "creo:AllFeatur",
        cadmpeg_core::decode::u64_from_index(scan.features.loop_history_entries[0].offset),
        "feature_loop_history_entry",
        Exactness::ByteExact,
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::DECODED_FEATURE_LOOP_HISTORY_ENTRY_COUNT.as_str()
        ),
        2
    );
}

#[test]
fn scan_decodes_allfeatur_loop_restore_direction_compact_integers() {
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    let allfeatur = allfeatur_row(
        4,
        [0xeb, 0x04],
        1104,
        b"lo_restore\0\xe0\x01direction\0\x00\
        \xe0\x01direction2\0\x80\xa7\xe0\x01direction\0\x01",
    );
    let data = build_prt("c", &[("VisibGeom", geometry), ("AllFeatur", allfeatur)]);
    let scan = container::scan_bytes_ok(data.clone());

    assert_eq!(scan.features.loop_restore_directions.len(), 3);
    assert_eq!(scan.features.loop_restore_directions[0].value, 0);
    assert_eq!(scan.features.loop_restore_directions[1].value, 167);
    assert_eq!(scan.features.loop_restore_directions[2].value, 1);
    let result = crate::test_support::decode_prt(&data);
    let records = &result.ir().native.namespace_any("creo").unwrap().arenas()
        ["feature_loop_restore_directions"];
    assert_eq!(records[0].fields().unwrap()["value"], 0);
    assert_eq!(records[1].fields().unwrap()["value"], 167);
    assert_eq!(records[2].fields().unwrap()["value"], 1);
    let feature = design::feature(result.ir(), 4);
    assert_eq!(design::integers(feature, "loop_restore.direction"), [0, 1]);
    assert_eq!(design::integers(feature, "loop_restore.direction2"), [167]);
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_TYPED_FEATURE_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_NATIVE_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("retain only source-native semantics")));
}

#[test]
fn scan_distinguishes_null_and_referenced_family_tables() {
    let null_data = build_prt(
        "c",
        &[(
            "FamilyInf",
            b"Sld_FamilyInfo\0drv_tbl_ptr\0\xe1\xf1".to_vec(),
        )],
    );
    let null = container::scan_bytes_ok(null_data.clone());
    assert_eq!(
        null.framing.family_table.unwrap().pointer,
        crate::container::FamilyTablePointer::Null
    );
    let decoded = CreoCodec
        .decode(&mut Cursor::new(null_data), &DecodeOptions::default())
        .expect("decode null family table");
    let configuration =
        &decoded.ir().native.namespace_any("creo").unwrap().arenas()["configuration"];
    assert_eq!(configuration.len(), 1);
    assert_eq!(configuration[0].id(), "creo:family_info:driver_table#root");
    assert_eq!(configuration[0].fields().unwrap()["pointer_kind"], "null");
    assert!(configuration[0].fields().unwrap()["table_entity_id"].is_null());
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_CONFIGURATION_DRIVER_TABLE_REFERENCE_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::TRANSFERRED_CONFIGURATION_DRIVER_TABLE_COUNT.as_str()
        ),
        0
    );
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("configuration")));
    let referenced_data = build_prt(
        "c",
        &[(
            "FamilyInf",
            b"Sld_FamilyInfo\0drv_tbl_ptr\0\xf7\x81\x23\xf1".to_vec(),
        )],
    );
    let referenced = container::scan_bytes_ok(referenced_data.clone());
    assert_eq!(
        referenced.framing.family_table.unwrap().pointer,
        crate::container::FamilyTablePointer::Entity(0x0123)
    );
    let decoded = CreoCodec
        .decode(&mut Cursor::new(referenced_data), &DecodeOptions::default())
        .expect("decode referenced family table");
    let configuration =
        &decoded.ir().native.namespace_any("creo").unwrap().arenas()["configuration"];
    assert_eq!(
        configuration[0].fields().unwrap()["pointer_kind"],
        "entity_reference"
    );
    assert_eq!(
        configuration[0].fields().unwrap()["table_entity_id"],
        0x0123
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_CONFIGURATION_DRIVER_TABLE_REFERENCE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::TRANSFERRED_CONFIGURATION_DRIVER_TABLE_COUNT.as_str()
        ),
        0
    );
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code.category() == cadmpeg_ir::report::loss::LossCategory::DesignIntent
            && loss.severity == cadmpeg_ir::report::Severity::Warning
            && loss
                .message
                .contains("1 referenced configuration driver table(s) retain unresolved")
    }));
}
