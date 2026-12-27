// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::View;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::placement_construction::DesignPlacementConstruction;
use cadmpeg_ir::native::bytes::NativeBytes;

#[test]
fn placement_registration_requires_semantic_identity_matching_headers_and_a_paired_bound() {
    use crate::test_support::placement_construction::{frames, metadata};
    let fixture: serde_json::Value = serde_json::from_str(&frames()[0]).unwrap();
    let raw: NativeBytes<Vec<u8>> = json::from_value(fixture["source_bytes"].clone()).unwrap();
    let expected: DesignPlacementConstruction =
        json::from_value(fixture["native"].clone()).unwrap();
    let mut bytes = vec![0; 17];
    bytes.extend_from_slice(&raw);
    bytes[21..24].copy_from_slice(b"256");
    let member_end = bytes.len();
    crate::test_support::indexed_header(
        &mut bytes,
        *b"257",
        u32::try_from(expected.record_index).unwrap(),
    );
    let frame = crate::metastream::PrimaryRecordFrame {
        entity_id: expected.record_index,
        start: 17,
        member_end,
        end: bytes.len(),
    };
    for (version, type_guid, base_guid, secondary, wanted, unparsed) in [
        (14, super::TYPE_GUID, super::BASE_GUID, true, 1, 0),
        (99, super::TYPE_GUID, super::BASE_GUID, true, 0, 1),
        (14, super::BASE_GUID, super::BASE_GUID, true, 0, 0),
        (
            14,
            super::TYPE_GUID,
            "6144EA59-3ACA-4172-9F14-A6531E94D69B",
            true,
            0,
            1,
        ),
        (14, super::TYPE_GUID, super::BASE_GUID, false, 0, 1),
    ] {
        let meta = metadata(frame, version, type_guid, base_guid, secondary);
        let archive = crate::test_support::body_reference_tail_fixture::archive(&bytes, &meta);
        crate::test_support::with_decode_context(|ctx| {
            crate::test_support::zip_fixture::with_scan(&archive, |scan| {
                let decoded = super::decode(ctx, scan).unwrap();
                assert_eq!(decoded.records.len(), wanted);
                assert_eq!(decoded.unparsed.count(), unparsed);
                assert_eq!(decoded.untyped_loss().is_some(), unparsed != 0);
            });
        });
    }
    for (offset, corruption) in [
        (21, b"257".as_slice()),
        (24, &[0, 0, 0, 0][..]),
        (member_end, &[2, 0, 0, 0][..]),
        (member_end + 4, b"bad".as_slice()),
        (member_end + 7, &[0, 0, 0, 0][..]),
    ] {
        let mut corrupt = bytes.clone();
        corrupt[offset..offset + corruption.len()].copy_from_slice(corruption);
        let meta = metadata(frame, 14, super::TYPE_GUID, super::BASE_GUID, true);
        let archive = crate::test_support::body_reference_tail_fixture::archive(&corrupt, &meta);
        crate::test_support::with_decode_context(|ctx| {
            crate::test_support::zip_fixture::with_scan(&archive, |scan| {
                let decoded = super::decode(ctx, scan).unwrap();
                assert!(decoded.records.is_empty());
                assert_eq!(decoded.unparsed.count(), 1);
                let loss = decoded.untyped_loss().expect("one untyped placement");
                assert_eq!(
                    loss.code,
                    crate::loss::F3dLossCode::PlacementConstructionUntyped.kind()
                );
                assert!(
                    loss.message.contains(&format!(
                        "record {} of FusionAssetName[Active]/Design1/BulkStream.dat",
                        frame.entity_id
                    )),
                    "{}",
                    loss.message
                );
            });
        });
    }
}

#[test]
fn placement_reader_refuses_invalid_identity_and_unbounded_reference_counts() {
    let fixture: serde_json::Value =
        serde_json::from_str(&crate::test_support::placement_construction::frames()[0]).unwrap();
    let raw: NativeBytes<Vec<u8>> = json::from_value(fixture["source_bytes"].clone()).unwrap();
    let expected: DesignPlacementConstruction =
        json::from_value(fixture["native"].clone()).unwrap();
    let mut source = vec![0; 17];
    source.extend_from_slice(&raw);
    let identity = usize::try_from(expected.fields.identity.as_ref().unwrap().offset).unwrap();
    let counts = [
        expected
            .fields
            .edge_references
            .as_ref()
            .unwrap()
            .count
            .offset,
        expected.fields.plane_references.count.offset,
        expected.fields.values.count.offset,
    ];
    crate::test_support::with_decode_context(|ctx| {
        let mut invalid = source.clone();
        invalid[identity] = 2;
        let view = View::over_retained(&invalid)
            .child(17, invalid.len())
            .unwrap();
        assert!(
            super::decode_frame(ctx, expected.id.clone(), view, expected.type_version)
                .unwrap()
                .is_none()
        );
        for count in counts {
            let mut invalid = source.clone();
            let offset = usize::try_from(count).unwrap();
            invalid[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            let view = View::over_retained(&invalid)
                .child(17, invalid.len())
                .unwrap();
            assert!(
                super::decode_frame(ctx, expected.id.clone(), view, expected.type_version)
                    .unwrap()
                    .is_none()
            );
        }
    });
}

#[test]
fn placement_modern_registration_uses_the_same_version_gate_as_native_validation() {
    use crate::test_support::placement_construction::{metadata, modern_frame};
    for version in [15, 16] {
        for identity in [false, true] {
            let mut bytes = modern_frame(version, identity);
            bytes[4..7].copy_from_slice(b"256");
            let member_end = bytes.len();
            crate::test_support::indexed_header(&mut bytes, *b"257", 10);
            let frame = crate::metastream::PrimaryRecordFrame {
                entity_id: 10,
                start: 0,
                member_end,
                end: bytes.len(),
            };
            let meta = metadata(frame, version, super::TYPE_GUID, super::BASE_GUID, true);
            let archive = crate::test_support::body_reference_tail_fixture::archive(&bytes, &meta);
            crate::test_support::with_decode_context(|ctx| {
                crate::test_support::zip_fixture::with_scan(&archive, |scan| {
                    let decoded = super::decode(ctx, scan).unwrap();
                    assert_eq!(decoded.records.len(), 1);
                    assert_eq!(decoded.unparsed.count(), 0);
                    assert!(decoded.untyped_loss().is_none());
                    let record = &decoded.records[0];
                    assert_eq!(record.type_version, version);
                    assert_eq!(record.fields.identity.as_ref().unwrap().value, identity);
                });
            });
        }
    }
}

#[test]
fn a_bulk_stream_that_holds_the_placement_type_as_text_is_not_a_metastream() {
    let archive =
        crate::test_support::body_reference_tail_fixture::archive(super::TYPE_GUID.as_bytes(), &[]);
    crate::test_support::with_decode_context(|ctx| {
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let decoded = super::decode(ctx, scan).unwrap();
            assert!(decoded.records.is_empty());
            assert_eq!(decoded.unparsed.count(), 0);
        });
    });
}
