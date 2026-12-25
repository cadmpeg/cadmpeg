// SPDX-License-Identifier: Apache-2.0
//! Assembly record forms at segment major version 15 unit tests.

use super::*;
use cadmpeg_test_support::bytes::push_fields;

#[test]
fn a_segment_version_15_placement_stores_no_version_words() {
    let bytes = placement_fixture(8, true, 0x8124, 0x7657, &[1.0, 2.0, 3.0]);
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic placement fits policy");
    let placement = parse_placement(&ctx, root, 15).expect("version 15 placement");
    assert_eq!(placement.occurrence_id, 8);
    assert_eq!(placement.graphics_index, 9);
    assert_eq!(placement.object_reference, 0x8000_000b);
    assert_eq!(placement.transform.rows()[0][3], 1.0);
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic placement fits policy");
    assert!(parse_placement(&ctx, root, 14).is_err());
}

#[test]
fn a_segment_version_15_grounding_reads_its_flags_without_version_words() {
    let mut bytes = Vec::new();
    push_fields(
        &mut bytes,
        "u32:0 u16:0x20 u32:0x80000078 u32:0x02000200 00*24",
    );
    let arena = DecodeArena::new();
    let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic grounding fits policy");
    let grounding = parse_grounding(root, 15).expect("version 15 grounding");
    assert_eq!(grounding.next_reference, 0x8000_0078);
    assert_eq!(grounding.flags, 0x0200_0200);
    assert_eq!(grounding.suffix.window().len(), 24);
    let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic grounding fits policy");
    let earlier = parse_grounding(root, 14).expect("version 14 grounding");
    assert_ne!(earlier.flags, 0x0200_0200);
}

#[test]
fn a_segment_version_15_representation_stores_no_version_word_after_its_kind() {
    let bytes = design_view_representation_fixture("Default", &[0x8000_0002]);
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic representation fits policy");
    let representation =
        parse_design_view_representation(&ctx, root, 15).expect("version 15 representation");
    assert_eq!(representation.name, "Default");
    assert_eq!(representation.member_references, vec![0x8000_0002]);
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic representation fits policy");
    assert!(parse_design_view_representation(&ctx, root, 14).is_err());
}
