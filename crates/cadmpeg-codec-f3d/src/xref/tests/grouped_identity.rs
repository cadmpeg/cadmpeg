// SPDX-License-Identifier: Apache-2.0
//! Placements of grouped identity carriers (f3d.md §3.1).

use cadmpeg_test_support::bytes::{push_lp, push_lp_utf16};

const GUID: &str = "11111111-2222-4333-8444-555555555555";
const EXTERNAL_ROLE: &str =
    "11111111-2222-4333-8444-555555555555_urn:adsk.wipprod:fs.file:vf.part?version=1";

const OCCURRENCE: &str = "66666666-7777-8888-9999-aaaaaaaaaaaa";

fn grouped_carrier(class_tag: &str, role: &str, after_role: u8, repeats_identity: bool) -> Vec<u8> {
    let identity = 0x1122_3344_5566_7788_u64.to_le_bytes();
    let mut bytes = Vec::new();
    push_lp(&mut bytes, class_tag);
    bytes.extend(10_u32.to_le_bytes());
    bytes.extend([0; 8]);
    bytes.extend([1, 1, 0, 0, 0, 1]);
    bytes.extend(identity);
    bytes.extend([1, 0, 0, 0, 0]);
    let target = |bytes: &mut Vec<u8>| {
        push_lp_utf16(bytes, GUID);
        bytes.push(0);
        push_lp(bytes, GUID);
        push_lp_utf16(bytes, role);
    };
    target(&mut bytes);
    bytes.extend([0, after_role, 0, 0, 0, 0, 1, 0, 0, 0]);
    push_lp_utf16(&mut bytes, GUID);
    push_lp_utf16(&mut bytes, OCCURRENCE);
    bytes.extend([0, 1]);
    if repeats_identity {
        bytes.extend(identity);
    } else {
        bytes.extend([3, 0, 0, 0, 0, 0, 0, 0]);
    }
    bytes.extend([1, 0, 0, 0, 0]);
    target(&mut bytes);
    bytes.extend([0, 1, 0, 0, 0, 0]);
    push_lp_utf16(&mut bytes, role);
    bytes.extend([0, 1, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

#[test]
fn a_grouped_identity_carrier_reads_under_any_class_tag() {
    for (class_tag, role, after_role, repeats_identity) in [
        ("382", GUID, 1, false),
        ("300", GUID, 1, false),
        ("301", GUID, 3, false),
        ("302", EXTERNAL_ROLE, 4, false),
        ("303", EXTERNAL_ROLE, 1, true),
    ] {
        let bytes = grouped_carrier(class_tag, role, after_role, repeats_identity);
        let records = super::super::indexed_records(&bytes);
        let placements = super::super::occurrence_placements(&bytes, &records, None);
        let read = placements
            .iter()
            .map(|placement| (placement.link_names.as_slice(), placement.transform))
            .collect::<Vec<_>>();
        assert_eq!(read, [(&[role.to_owned()][..], None)], "class {class_tag}");
        let key = super::super::placement_occurrence_key(&bytes)
            .unwrap()
            .expect("an occurrence key");
        assert_eq!(key.value.as_str(), OCCURRENCE);
        assert_eq!(
            super::super::assumes_occurrence_key(&bytes).unwrap(),
            !repeats_identity,
            "class {class_tag}"
        );
        assert_eq!(key.offset, 321 + 2 * (role.len() - 36), "class {class_tag}");
    }
}

/// The relation 11 of the carrier 10 and the 271-byte identity scope 12 that
/// names it, whose head stores `head` at offset 20.
fn identity_scope(bytes: &mut Vec<u8>, head: u8) -> usize {
    use crate::test_support::{indexed_header, push_marked_reference};

    indexed_header(bytes, *b"345", 11);
    bytes.extend([0; 10]);
    push_marked_reference(bytes, 10);
    bytes.extend([0; 2]);
    push_marked_reference(bytes, 10);
    bytes.push(0);
    push_marked_reference(bytes, 12);
    indexed_header(bytes, *b"258", 11);
    let start = bytes.len();
    indexed_header(bytes, *b"426", 12);
    bytes.extend([0; 9]);
    bytes.extend([head, 0, 0, 0, 0]);
    bytes.extend(77_u64.to_le_bytes());
    bytes.extend([0; 4]);
    push_marked_reference(bytes, 11);
    bytes.extend([1, 1]);
    push_lp_utf16(bytes, "00000000-0000-0000-0000-000000000000");
    bytes.extend([0; 3]);
    bytes.extend(1_u32.to_le_bytes());
    push_marked_reference(bytes, 11);
    bytes.extend(u32::MAX.to_le_bytes());
    push_lp_utf16(bytes, "Component Insert");
    bytes.extend(1_u32.to_le_bytes());
    bytes.resize(start + 271, 0);
    indexed_header(bytes, *b"259", 12);
    start
}

#[test]
fn an_identity_insert_with_a_marked_head_names_its_grouped_carrier() {
    use crate::design::decode::scopes::component_constructions::exact_component_insert_construction;
    use cadmpeg_core::decode::u64_from_index;
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use cadmpeg_f3d_native::records::identity::{Located, ReferenceRun};

    for (head, reads) in [(1, true), (2, false)] {
        let mut bytes = grouped_carrier("303", GUID, 1, true);
        let start = u64_from_index(identity_scope(&mut bytes, head));
        let mut scope = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#12",
            DesignFeatureKind::ComponentInsert,
            12,
        )
        .unwrap();
        scope
            .try_edit(|draft| {
                draft.byte_offset = start;
                draft.frame_length = 271;
                draft.paired_byte_offset = start + 271;
                draft.reference_count_offset = start + 129;
                draft.reference_members = ReferenceRun::located(vec![Located {
                    value: 11,
                    offset: start + 134,
                }]);
                draft.kind_offset = start + 152;
                draft.feature_ordinal_offset = start + 184;
            })
            .unwrap();
        let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
        let read = exact_component_insert_construction(&bytes, &records, &scope).unwrap();
        assert_eq!(read.is_some(), reads, "head {head}");
        let Some(read) = read else { continue };
        assert_eq!(read.carrier_record_index, 10);
        assert_eq!(read.occurrence_identity, Some(77));
        assert_eq!(read.neutron_role, GUID);
        assert!(read.placement.is_none());
    }
}
