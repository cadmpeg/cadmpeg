// SPDX-License-Identifier: Apache-2.0

fn append_declaration(bytes: &mut Vec<u8>, name: &[u8], tail: &[u8]) {
    bytes.push(u8::try_from(name.len() + 1).expect("synthetic declaration fits in one byte"));
    bytes.extend_from_slice(name);
    bytes.extend_from_slice(tail);
}

#[test]
fn separates_complete_reference_class_and_member_regions() {
    let mut bytes = Vec::new();
    append_declaration(&mut bytes, b"UGS::OM::Meta", &[0x02]);
    append_declaration(&mut bytes, b"UGS::Solid::Topol", &[0x19]);
    bytes.push(0x01);

    append_declaration(
        &mut bytes,
        b"UGS::OM::RootObject",
        &[
            0x38, 0x00, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80, 0x01,
        ],
    );
    append_declaration(
        &mut bytes,
        b"UGS::OM::ChildObject",
        &[
            0x80, 0xc9, 0x01, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff, 0x01, 0x23, 0x02,
        ],
    );
    bytes.push(0x02);

    let member_start = bytes.len();
    append_declaration(&mut bytes, b"first_record_area", &[0x80, 0xcf, 0x01]);
    let first_member_start = bytes.len();
    append_declaration(&mut bytes, b"m_first", &[0x78, 0x01]);
    append_declaration(&mut bytes, b"m_second", &[0x10, 0x02]);
    append_declaration(&mut bytes, b"m_tail", &[0x11, 0x03]);

    let registry = crate::om::registry::type_registry(&bytes, 0, bytes.len());
    assert_eq!(registry.definitions.len(), 2);
    assert_eq!(registry.field_owner_count, std::num::NonZeroUsize::new(2));
    assert_eq!(registry.definitions[0].name, "UGS::OM::RootObject");
    assert_eq!(registry.definitions[1].name, "UGS::OM::ChildObject");
    assert_eq!(
        crate::om::registry::class_registry_layout(registry.definitions[0].registry_tail)
            .unwrap()
            .base_class
            .map_or(0, std::num::NonZeroU32::get),
        0
    );
    assert_eq!(
        crate::om::registry::class_registry_layout(registry.definitions[1].registry_tail)
            .unwrap()
            .storage_code
            .value(),
        0xc9 + 1
    );
    assert_eq!(registry.field_start, member_start);

    let fields = crate::test_support::with_decode_context(|_ctx| {
        crate::om::registry::all_field_definitions(
            &bytes,
            registry.field_start,
            bytes.len(),
            registry.field_owner_count,
        )
    });
    assert_eq!(fields.len(), 2);
    assert_eq!(fields[0].name, "m_first");
    assert_eq!(
        crate::om::registry::field_registry_layout(fields[0].registry_tail)
            .unwrap()
            .owner_class
            .get(),
        1
    );
    assert_eq!(fields[1].name, "m_second");
    assert_eq!(
        crate::om::registry::field_registry_layout(fields[1].registry_tail)
            .unwrap()
            .owner_class
            .get(),
        2
    );
    assert!(fields.iter().all(|field| field.name != "m_tail"));

    let mut one_byte_gap = bytes;
    one_byte_gap[member_start - 1] = 0x28;
    let variant = crate::om::registry::type_registry(&one_byte_gap, 0, one_byte_gap.len());
    assert_eq!(variant.definitions.len(), 2);
    assert_eq!(variant.field_start, first_member_start);
}

#[test]
fn field_search_offset_overflow_refuses_record() {
    crate::test_support::with_decode_context(|_ctx| {
        assert!(matches!(
            super::field_definitions(&[], usize::MAX, 0, None),
            Err(cadmpeg_core::CodecError::Malformed(_))
        ));
    });
}

#[test]
fn splits_bounded_plain_declaration_with_a_different_owner() {
    let mut bytes = Vec::new();
    append_declaration(&mut bytes, b"m_displayMarker", &[0x83, 0x87, 0x80, 0xa5]);
    let plain_start = bytes.len();
    append_declaration(&mut bytes, b"first_record_area", &[0x80, 0xcf, 0x16]);
    let next_start = bytes.len();
    append_declaration(&mut bytes, b"m_next", &[0x01, 0x01]);
    let fields = crate::test_support::with_decode_context(|_ctx| {
        super::all_field_definitions(&bytes, 0, bytes.len(), std::num::NonZeroUsize::new(206))
    });
    assert_eq!(
        fields.iter().map(|field| field.name).collect::<Vec<_>>(),
        ["m_displayMarker", "first_record_area", "m_next"]
    );
    assert_eq!(fields[0].registry_tail, &[0x83, 0x87, 0x80, 0xa5]);
    assert_eq!(fields[1].offset, plain_start);
    assert_eq!(fields[1].registry_tail, &[0x80, 0xcf, 0x16]);
    assert_eq!(
        super::field_registry_layout(fields[0].registry_tail)
            .unwrap()
            .owner_class
            .get(),
        166
    );
    assert_eq!(
        super::field_registry_layout(fields[1].registry_tail)
            .unwrap()
            .owner_class
            .get(),
        22
    );
    let unproven = crate::test_support::with_decode_context(|_ctx| {
        super::all_field_definitions(&bytes, 0, bytes.len(), None)
    });
    assert_eq!(unproven.len(), 2);
    assert_eq!(
        unproven[0].registry_tail,
        &bytes[1 + b"m_displayMarker".len()..next_start]
    );
    assert_eq!(fields[2].offset, next_start);
    assert_eq!(fields[2].registry_tail, &[0x01, 0x01]);
}

#[test]
fn final_member_head_ends_after_complete_owner_without_a_pointer() {
    for tail in [
        &[0x78, 0x01][..],
        &[0x80, 0xd0, 0x26][..],
        &[0xa0, 0x37, 0xde, 0x02][..],
        &[0x83, 0x87, 0x80, 0xa5][..],
    ] {
        let mut bytes = Vec::new();
        append_declaration(&mut bytes, b"m_final", tail);
        let end = bytes.len();
        append_declaration(&mut bytes, b"first_record_area", &[0x80, 0xcf, 0x02]);
        let fields = crate::test_support::with_decode_context(|_ctx| {
            super::field_definitions(&bytes, 0, bytes.len(), std::num::NonZeroUsize::new(206))
        })
        .unwrap();
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].registry_tail, tail);
        assert_eq!(
            fields[0].offset + 1 + fields[0].name.len() + fields[0].registry_tail.len(),
            end
        );
        let mut changed_bytes = bytes.clone();
        changed_bytes[end] ^= 1;
        let changed = crate::test_support::with_decode_context(|_ctx| {
            super::field_definitions(
                &changed_bytes,
                0,
                changed_bytes.len(),
                std::num::NonZeroUsize::new(206),
            )
        })
        .unwrap();
        assert_eq!(fields, changed);
    }
}

#[test]
fn plain_registry_lane_requires_complete_frames_and_owner_joins() {
    let mut bytes = Vec::new();
    append_declaration(&mut bytes, b"arbitrary_plain_name", &[0x80, 0xcf, 0x16]);
    append_declaration(&mut bytes, b"another_name", &[0xa0, 0x27, 0x10, 0x80, 0xa5]);
    crate::test_support::with_decode_context(|_ctx| {
        assert!(super::following_field_definitions(&[1, 1, 1], 0, 3, 206).is_none());
        let fields = super::following_field_definitions(&bytes, 0, bytes.len(), 206).unwrap();
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].name, "arbitrary_plain_name");
        assert_eq!(fields[1].name, "another_name");
        assert!(super::following_field_definitions(&bytes, 0, bytes.len(), 165).is_none());
        assert!(super::following_field_definitions(&bytes, 0, bytes.len() - 1, 206).is_none());
        let mut invalid = bytes.clone();
        invalid[0] -= 1;
        assert!(super::following_field_definitions(&invalid, 0, invalid.len(), 206).is_none());
        invalid = bytes.clone();
        let first_owner = 1 + b"arbitrary_plain_name".len() + 2;
        invalid[first_owner] = 0;
        assert!(super::following_field_definitions(&invalid, 0, invalid.len(), 206).is_none());
    });
}

#[test]
fn failed_plain_split_preserves_the_original_bounded_bytes() {
    let mut bytes = Vec::new();
    append_declaration(&mut bytes, b"m_first", &[0x01, 0x01]);
    append_declaration(&mut bytes, b"unowned_name", &[0x80, 0xcf, 0x03]);
    let next = bytes.len();
    append_declaration(&mut bytes, b"m_next", &[0x01, 0x01]);
    let fields = crate::test_support::with_decode_context(|_ctx| {
        super::all_field_definitions(&bytes, 0, bytes.len(), std::num::NonZeroUsize::new(2))
    });
    assert_eq!(fields.len(), 2);
    assert_eq!(fields[0].registry_tail, &bytes[1 + b"m_first".len()..next]);
    assert_eq!(fields[1].name, "m_next");
}

#[test]
fn field_definitions_scans_past_256_bytes_of_plain_declarations() {
    let mut bytes = Vec::new();
    append_declaration(&mut bytes, b"m_first", &[0x01, 0x01]);
    for i in 0..20 {
        let name = format!("plain_field_{i:02}");
        append_declaration(&mut bytes, name.as_bytes(), &[0x01, 0x01]);
    }
    append_declaration(&mut bytes, b"m_last", &[0x01, 0x01]);
    crate::test_support::with_decode_context(|_ctx| {
        let owners = std::num::NonZeroUsize::new(2);
        let all = super::all_field_definitions(&bytes, 0, bytes.len(), owners);
        let scanned = super::field_definitions(&bytes, 0, bytes.len(), owners).unwrap();
        assert_eq!(scanned, all);
        assert_eq!(scanned.last().map(|f| f.name), Some("m_last"));
    });
}

#[test]
fn a_wide_registry_token_takes_the_low_bit_of_its_marker_and_counts_from_one() {
    for (bytes, value) in [
        ([0x90, 0x00, 0x02], 3),
        ([0xa2, 0x00, 0x02], 0x2_0003),
        ([0xf1, 0x00, 0x02], 0x1_0003),
    ] {
        let token = crate::om::registry::registry_token_at(&bytes, 0).expect("wide token");
        assert_eq!((token.value(), token.width()), (value, 3));
    }
}
