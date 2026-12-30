// SPDX-License-Identifier: Apache-2.0

use crate::pmdc::class_offsets::type_id;

#[test]
fn a_record_issue_of_a_class_offset_version_is_removed_and_counted() {
    use crate::rse::{RecordFrameState, RegistryJoin, SegmentBulkState, SegmentKind};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

    let payload = [0_u8; 31];
    for (version, removed) in [(13, 1), (16, 0)] {
        let bytes = crate::test_support::test_fixtures::primary_envelope_fixture();
        let arena = DecodeArena::new();
        let (ctx, source) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("envelope view");
        let mut container =
            crate::container::InventorContainer::open(&ctx, source).expect("framed envelope");
        let segment = &mut container.rse.segments[0];
        segment.kind = SegmentKind::PmDc;
        segment.registry = Some(RegistryJoin {
            version_major: version,
        });
        let SegmentBulkState::Framed(bulk) = &mut segment.bulk else {
            panic!("framed bulk fixture");
        };
        let RecordFrameState::Framed(table) = &mut bulk.records else {
            panic!("framed record fixture");
        };
        table.records[0].type_id = type_id("3b2477a4d1118f96000826bd0663dc09");
        table.records[0].payload = View::over_retained(&payload);
        let mut inventory = crate::test_support::features(&ctx, &container.rse).expect("inventory");
        assert_eq!(inventory.issues.len(), 1, "version {version}");
        assert_eq!(
            super::super::take_derived_issues(&container.rse, &mut inventory.issues),
            removed,
            "version {version}"
        );
        assert_eq!(inventory.issues.len(), 1 - removed, "version {version}");
    }
}
