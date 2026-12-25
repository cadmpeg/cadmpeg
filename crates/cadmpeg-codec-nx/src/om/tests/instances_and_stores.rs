// SPDX-License-Identifier: Apache-2.0
//! Unit and fixture tests for OM wire parsers owned by `om`.

use crate::om::indexed_sections;
use crate::om::tests::section_budget;
use crate::test_support::test_om::control_root_offset_only_indexed_om_section;
use crate::test_support::test_om::indexed_om_section;
use crate::test_support::test_om::offset_only_indexed_om_section;
use cadmpeg_core::bytes::find;
use cadmpeg_core::decode::View;

fn fixed_indexed_section_with_embedded_section(adjust_outer_bounds: bool) -> Vec<u8> {
    let outer = indexed_om_section();
    let inner = indexed_om_section();
    let table = outer
        .windows(16)
        .enumerate()
        .find_map(|(offset, window)| {
            (View::u32_le_at(window, 0) == Some(3)
                && View::u32_le_at(window, 4) == Some(0x100)
                && View::u32_le_at(window, 8) == Some(0x101)
                && View::u32_le_at(window, 12) == Some(0x102))
            .then_some(offset)
        })
        .expect("outer object-id table");
    let index_start = table - 16;
    let table_end = table + 16;
    let first_offset = usize::try_from(View::u32_le_at(&outer, index_start + 4).unwrap()).unwrap();
    let second_offset = usize::try_from(View::u32_le_at(&outer, index_start + 8).unwrap()).unwrap();
    let base = table_end - first_offset;
    let insertion_at = base + second_offset;
    let mut bytes = outer[..insertion_at].to_vec();
    bytes.extend_from_slice(&inner);
    bytes.extend_from_slice(&outer[insertion_at..]);
    if adjust_outer_bounds {
        for ordinal in 2..=3 {
            let offset = index_start + ordinal * 4;
            let value =
                cadmpeg_core::decode::index_from_u32(View::u32_le_at(&outer, offset).unwrap())
                    + inner.len();
            bytes[offset..offset + 4].copy_from_slice(
                &(u32::try_from(value).expect("fixture value fits u32")).to_le_bytes(),
            );
        }
    }
    bytes
}

#[test]
fn om_index_accepts_length_framed_root_version_text() {
    let mut bytes = indexed_om_section();
    let marker = find(&bytes, b"\x04\x01\x0eNX 2027.3102\0").expect("root record");
    bytes[marker + 2] = 0x0f;
    bytes.insert(marker + 3 + 12, b' ');
    let index = bytes
        .windows(4)
        .position(|window| window == 0u32.to_le_bytes())
        .expect("index");
    for ordinal in 2..4 {
        let at = index + ordinal * 4;
        let value = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) + 1;
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    let sections = indexed_sections(&bytes, &section_budget());
    assert_eq!(sections.len(), 1);
    assert!(sections[0].as_fixed().expect("fixed store")[0]
        .bytes
        .starts_with(b"\x04\x01\x0fNX 2027.3102 \0"));
}

#[test]
fn om_index_discards_nested_indexed_interpretation() {
    let bytes = fixed_indexed_section_with_embedded_section(true);
    let sections = indexed_sections(&bytes, &section_budget());

    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].as_fixed().expect("fixed store").len(), 2);
}

#[test]
fn om_index_retains_disjoint_indexed_sections() {
    let mut bytes = indexed_om_section();
    bytes.extend_from_slice(&indexed_om_section());

    let sections = indexed_sections(&bytes, &section_budget());

    assert_eq!(sections.len(), 2);
    assert!(sections[0].entity_index_offset < sections[1].entity_index_offset);
}

#[test]
fn om_index_retains_partially_overlapping_indexed_interpretations() {
    let bytes = fixed_indexed_section_with_embedded_section(false);
    let sections = indexed_sections(&bytes, &section_budget());

    assert_eq!(sections.len(), 2);
    assert_ne!(
        sections[0].entity_index_offset,
        sections[1].entity_index_offset
    );
}

#[test]
fn om_offset_only_index_bounds_storage_blocks() {
    let bytes = offset_only_indexed_om_section();
    let sections = indexed_sections(&bytes, &section_budget());
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].base, 0);
    let (control, column_storage, records) =
        sections[0].as_offset_only().expect("offset-only store");
    assert_eq!(control.bytes, &[0, 0, 0, 0, 0, 1, 0, 0]);
    assert_eq!(records.len(), 2);
    assert_eq!(
        column_storage,
        [records[0].bytes, records[1].bytes].concat()
    );
    assert!(records[0].bytes.starts_with(b"\x04\x01\x0eNX "));
    assert!(records[1].bytes.ends_with(b"\0"));
    let expressions = sections[0].numeric_expressions();
    assert_eq!(expressions.len(), 1);
    assert_eq!(expressions[0].name.as_str(), "length");
    assert_eq!(
        expressions[0]
            .constant_value()
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(25.0)
    );
}

#[test]
fn om_indexed_layout_materializes_both_store_forms_without_semantic_drift() {
    for bytes in [indexed_om_section(), offset_only_indexed_om_section()] {
        let section = indexed_sections(&bytes, &section_budget())
            .into_iter()
            .next()
            .expect("indexed fixture has one section");
        let source = std::sync::Arc::<[u8]>::from(bytes.as_slice());
        let layout =
            crate::om::cache::IndexedSectionLayout::from_section(&section, &source).unwrap();
        assert_eq!(layout.materialize(), section);
    }
}

#[test]
fn om_indexed_section_search_skips_candidates_past_its_registry_budget() {
    let bytes = offset_only_indexed_om_section();
    let budget = cadmpeg_core::decode::WorkBudget::new(0);

    assert!(indexed_sections(&bytes, &budget).is_empty());
    assert!(budget.exhausted());

    let budget = section_budget();
    assert_eq!(indexed_sections(&bytes, &budget).len(), 1);
    assert!(!budget.exhausted());
}

#[test]
fn om_offset_only_index_accepts_one_root_record_inside_control_block() {
    let bytes = control_root_offset_only_indexed_om_section();
    let sections = indexed_sections(&bytes, &section_budget());

    assert_eq!(sections.len(), 1);
    let (control, _, records) = sections[0].as_offset_only().expect("offset-only store");
    assert!(control
        .bytes
        .windows(b"NX 2027.3102".len())
        .any(|window| window == b"NX 2027.3102"));
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].bytes, &[0; 32]);
    assert_eq!(sections[0].numeric_expressions()[0].name.as_str(), "length");
}

#[test]
fn om_offset_only_index_ignores_product_marker_crossing_record_boundary() {
    use cadmpeg_core::decode::View;

    let mut bytes = control_root_offset_only_indexed_om_section();
    let class_name = b"UGS::ModlFeature";
    let class_start = find(&bytes, class_name).expect("class declaration");
    let index_start = class_start + class_name.len() + 1;
    let first = usize::try_from(View::u32_le_at(&bytes, index_start + 4).unwrap()).unwrap();
    let product = b"\x04\x01\x0eNX 2027.3102\0";
    let split = 3;
    bytes[first - split..first].copy_from_slice(&product[..split]);
    bytes[first..first + product.len() - split].copy_from_slice(&product[split..]);

    assert_eq!(indexed_sections(&bytes, &section_budget()).len(), 1);
}

#[test]
fn om_offset_only_index_requires_one_supported_product_record() {
    let mut duplicate = control_root_offset_only_indexed_om_section();
    let first_column = find(&duplicate, &[0; 32]).expect("zero first column");
    let duplicate_product = b"\x04\x01\x0eNX 2027.3102\0";
    duplicate[first_column..first_column + duplicate_product.len()]
        .copy_from_slice(duplicate_product);
    assert!(indexed_sections(&duplicate, &section_budget()).is_empty());

    let mut unsupported = control_root_offset_only_indexed_om_section();
    let product = find(&unsupported, b"\x05\x01\x0eNX 2027.3102\0").expect("product record");
    unsupported[product] = 0x03;
    assert!(indexed_sections(&unsupported, &section_budget()).is_empty());
}

mod numeric_expressions;

mod registry;

mod surface_branch_depth;
