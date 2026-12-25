// SPDX-License-Identifier: Apache-2.0
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::trivially_copy_pass_by_ref,
    clippy::uninlined_format_args
)]
use super::exact_surface_trim_operation;
use crate::design::decode::deleted_members::timestamp_table_spans_by_owner;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::surface_ops::DesignSurfaceTrimOperation;
use crate::test_support::indexed_header;

fn surface_trim_carrier(
    owner: u32,
    table_class: [u8; 3],
    entries: &[(u32, u64)],
    total: u32,
) -> (Vec<u8>, DesignParameterScope) {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"344", 811);
    bytes.extend_from_slice(&[0; 10]);
    indexed_header(&mut bytes, *b"288", 815);
    bytes.extend_from_slice(&[0; 14]);
    bytes.extend_from_slice(&[1, 1]);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for record_index in [801u32, 808, owner] {
        bytes.push(1);
        bytes.extend_from_slice(&record_index.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        bytes.extend_from_slice(&1_700_000_000_000_000u64.to_le_bytes());
    }
    bytes.extend_from_slice(&[0; 8]);
    indexed_header(&mut bytes, *b"271", 816);
    bytes.extend_from_slice(&[0; 10]);
    indexed_header(&mut bytes, table_class, 817);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
    for (record_index, ordinal) in entries {
        bytes.push(1);
        bytes.extend_from_slice(&record_index.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        bytes.extend_from_slice(&ordinal.to_le_bytes());
    }
    bytes.extend_from_slice(&total.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    indexed_header(&mut bytes, *b"257", 817);
    indexed_header(&mut bytes, *b"286", 819);
    indexed_header(&mut bytes, *b"351", 820);

    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#800",
        crate::records::feature::scope::DesignFeatureKind::SurfaceTrim,
        800,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members =
                crate::records::identity::ReferenceRun::unlocated(vec![801, 804, 808, 811]);
            draft.layout_fixture_frame();
        })
        .unwrap();
    (bytes, scope)
}

fn surface_trim_selection_and_cell_table() -> (Vec<u8>, DesignParameterScope) {
    surface_trim_carrier(800, *b"325", &[(819, 1), (820, 4)], 5)
}

fn decode(bytes: &[u8], scope: &DesignParameterScope) -> Option<DesignSurfaceTrimOperation> {
    exact_surface_trim_operation(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        &timestamp_table_spans_by_owner(bytes),
        scope,
    )
}

#[test]
fn surface_trim_decodes_timestamp_chain_and_cell_table() {
    let (bytes, scope) = surface_trim_selection_and_cell_table();
    let operation = decode(&bytes, &scope).expect("exact SurfaceTrim cell carrier");

    assert_eq!(
        operation
            .chain_records
            .iter()
            .map(|record| (
                record.record_index,
                record.class_tag.as_str(),
                record.frame_length
            ))
            .collect::<Vec<_>>(),
        vec![(815, "288", 96), (816, "271", 21)]
    );
    assert_eq!(operation.cell_table_record_index, 817);
    assert_eq!(operation.cell_table_class_tag.as_str(), "325");
    assert_eq!(operation.cell_table_paired_class_tag.as_str(), "257");
    assert_eq!(
        operation
            .cell_entries()
            .iter()
            .map(|entry| (entry.record_index, entry.ordinal))
            .collect::<Vec<_>>(),
        vec![(819, 1), (820, 4)]
    );
    assert_eq!(operation.trailing_value, 5);
    assert_eq!(
        operation.trailing_zero_offset,
        operation.trailing_value_offset + 4
    );
}

#[test]
fn surface_trim_rejects_cell_ordinal_outside_partition() {
    let (bytes, scope) = surface_trim_carrier(800, *b"325", &[(819, 6), (820, 4)], 5);
    assert!(decode(&bytes, &scope).is_none());
}

/// The header of the scope at record 800, a run of the piece lists `lists`, and
/// the reference to its tool group.
fn scope_with_lists(property_flag: u8, lists: &[u32]) -> (Vec<u8>, DesignParameterScope) {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"344", 800);
    bytes.extend_from_slice(&[0; 9]);
    bytes.push(property_flag);
    if property_flag != 0 {
        bytes.extend_from_slice(&0u32.to_le_bytes());
    }
    references(&mut bytes, lists);
    references(&mut bytes, &[804]);
    let (_, scope) = surface_trim_selection_and_cell_table();
    (bytes, scope)
}

fn references(bytes: &mut Vec<u8>, records: &[u32]) {
    bytes.extend_from_slice(&u32::try_from(records.len()).unwrap().to_le_bytes());
    for record in records {
        bytes.push(1);
        bytes.extend_from_slice(&record.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
    }
}

fn piece_list(bytes: &mut Vec<u8>, record: u32, recipes: &[u32]) {
    indexed_header(bytes, *b"367", record);
    bytes.extend_from_slice(&[0; 10]);
    references(bytes, recipes);
    indexed_header(bytes, *b"260", record);
    bytes.extend_from_slice(&[0; 9]);
}

fn removed(bytes: &[u8], scope: &DesignParameterScope) -> Option<Vec<(u32, u32, u32)>> {
    let pieces = super::removed_pieces(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        scope,
    )?;
    assert!(pieces
        .iter()
        .all(|piece| piece.token == "6" && piece.design_references == [304]));
    Some(
        pieces
            .iter()
            .map(|piece| (piece.region_ordinal, piece.record_index, piece.number.get()))
            .collect(),
    )
}

#[test]
fn the_first_of_several_names_numbers_a_piece() {
    let (mut bytes, scope) = scope_with_lists(0, &[820]);
    piece_list(&mut bytes, 820, &[830]);
    indexed_header(&mut bytes, *b"411", 830);
    bytes.extend_from_slice(&[0; 10]);
    for word in [1u32, 3, 1, 2] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    for number in [1u32, 2] {
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.push(b'6');
        for word in [number, 1, 304, 0] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
    }
    indexed_header(&mut bytes, *b"319", 840);
    assert_eq!(removed(&bytes, &scope), Some(vec![(0, 830, 1)]));
}
