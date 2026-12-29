// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::serde_erase::json;

use crate::design::decode::operands::construction_groups::parse_construction_operand_dual_transform;
use crate::design::decode::operands::construction_groups::parse_construction_operand_path;
use crate::design::decode::operands::construction_groups::parse_construction_operand_transform;
use crate::design::decode::operands::construction_groups::parse_construction_tracking_path;

use crate::test_support::indexed_header;
use crate::test_support::push_marked_reference;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;

#[test]
fn source_trailing_transforms_preserve_nonconsecutive_following_records() {
    use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandTransform;
    use cadmpeg_ir::native::bytes::NativeBytes;

    for fixture in [
        crate::test_support::verification::text(
            "construction_transforms/translation.json",
            include_str!("../../../../test_support/construction_transforms/translation.json"),
        ),
        crate::test_support::verification::text(
            "construction_transforms/rotation.json",
            include_str!("../../../../test_support/construction_transforms/rotation.json"),
        ),
        crate::test_support::verification::text(
            "construction_transforms/identity.json",
            include_str!("../../../../test_support/construction_transforms/identity.json"),
        ),
        crate::test_support::verification::text(
            "construction_transforms/offset-three.json",
            include_str!("../../../../test_support/construction_transforms/offset-three.json"),
        ),
        crate::test_support::verification::text(
            "construction_transforms/offset-four.json",
            include_str!("../../../../test_support/construction_transforms/offset-four.json"),
        ),
    ] {
        let fixture: serde_json::Value = serde_json::from_str(&fixture).unwrap();
        let raw: NativeBytes<Vec<u8>> = json::from_value(fixture["source_bytes"].clone()).unwrap();
        let expected: DesignConstructionOperandTransform =
            json::from_value(fixture["native"].clone()).unwrap();
        let mut bytes = vec![0; 17];
        bytes.extend_from_slice(&raw);
        let header = DesignRecordHeader {
            id: "f3d:Design/BulkStream.dat:source-transform".into(),
            byte_offset: 17,
            record_index: expected.record_index(),
            class_tag: expected.class_tag.clone(),
        };
        let actual = parse_construction_operand_transform(&bytes, &header)
            .expect("source transform with an independent following index");
        assert_eq!(actual, expected);
        let wire = json::to_value(&actual).unwrap();
        assert_eq!(
            json::from_value::<DesignConstructionOperandTransform>(wire).unwrap(),
            actual
        );
        bytes[176..180].copy_from_slice(&header.record_index.to_le_bytes());
        assert!(parse_construction_operand_transform(&bytes, &header).is_none());
    }
}

#[test]
fn construction_operand_trailing_transform_has_exact_affine_frame() {
    let record_index = 300u32;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"339");
    bytes.extend_from_slice(&record_index.to_le_bytes());
    bytes.extend_from_slice(&[0; 11]);
    let transform = [
        [0.0_f64, -1.0, 0.0, 12.5],
        [1.0, 0.0, 0.0, -4.0],
        [0.0, 0.0, 1.0, 3.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for value in transform.into_iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[1, 0]);
    let following_at = bytes.len();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"432");
    bytes.extend_from_slice(&(record_index + 1).to_le_bytes());
    let header = DesignRecordHeader {
        id: "f3d:Design/BulkStream.dat:record#300".into(),
        byte_offset: 0,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "339".to_owned(),
        )
        .unwrap(),
        record_index,
    };

    let parsed = parse_construction_operand_transform(&bytes, &header)
        .expect("exact construction-operand transform");
    assert_eq!(parsed.transform, transform.try_into().unwrap());
    assert_eq!(parsed.transform_offset(), 22);
    assert_eq!(parsed.following_record_index(), 301);
    assert_eq!(parsed.following_byte_offset(), u64_from_index(following_at));
    assert_eq!(parsed.following_class_tag.as_str(), "432");

    bytes[150] = 0;
    assert!(parse_construction_operand_transform(&bytes, &header).is_none());

    let secondary = [
        [1.0_f64, 0.0, 0.0, 2.0],
        [0.0, 1.0, 0.0, 3.0],
        [0.0, 0.0, 1.0, 4.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let mut dual = bytes[..21].to_vec();
    for value in transform.into_iter().flatten() {
        dual.extend_from_slice(&value.to_le_bytes());
    }
    for value in secondary.into_iter().flatten() {
        dual.extend_from_slice(&value.to_le_bytes());
    }
    dual.push(0);
    let dual_following_at = dual.len();
    dual.extend_from_slice(&3u32.to_le_bytes());
    dual.extend_from_slice(b"432");
    dual.extend_from_slice(&(record_index + 1).to_le_bytes());
    let parsed = parse_construction_operand_dual_transform(&dual, &header)
        .expect("exact dual construction-operand transform");
    assert_eq!(parsed.first_transform, transform.try_into().unwrap());
    assert_eq!(parsed.first_transform_offset, 21);
    assert_eq!(parsed.second_transform, secondary.try_into().unwrap());
    assert_eq!(parsed.second_transform_offset, 149);
    assert_eq!(dual_following_at, 278);
}

#[test]
fn construction_operand_auxiliary_paths_decode_the_extended_prefix() {
    use cadmpeg_f3d_native::records::topology::construction::{
        DesignConstructionOperandPath, DesignConstructionPathPlacement,
    };
    fn extended_path(placement: &[u8], prefix_value: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"390", 3349);
        bytes.extend_from_slice(&[0; 28]);
        bytes.extend_from_slice(&prefix_value.to_le_bytes());
        bytes.extend_from_slice(&[0; 13]);
        bytes.push(1);
        bytes.extend_from_slice(&55u64.to_le_bytes());
        bytes.extend_from_slice(placement);
        push_marked_reference(&mut bytes, 2339);
        push_marked_reference(&mut bytes, 3351);
        bytes.extend_from_slice(&[0; 6]);
        indexed_header(&mut bytes, *b"295", 3350);
        bytes
    }
    let header = DesignRecordHeader {
        id: "f3d:Design/BulkStream.dat:record#3349".into(),
        byte_offset: 0,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "390".to_owned(),
        )
        .unwrap(),
        record_index: 3349,
    };
    let compact = parse_construction_operand_path(&extended_path(&[0, 0, 1, 0], 3), 2339, &header)
        .expect("extended compact path");
    assert_eq!(compact.entity_ref, 55);
    assert_eq!(compact.scope_record_index_offset(), 70);
    assert_eq!(compact.nested_record_index(), 3351);
    assert_eq!(compact.nested_record_index_offset(), 81);
    assert_eq!(compact.following_record_index(), 3350);
    assert_eq!(compact.following_byte_offset(), 97);

    let mut transform = vec![0; 3];
    for value in [
        1.0_f64, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -25.0, 0.0, 0.0, 1.0, 16.0, 0.0, 0.0, 0.0, 1.0,
    ] {
        transform.extend_from_slice(&value.to_le_bytes());
    }
    transform.push(0);
    let transformed = parse_construction_operand_path(&extended_path(&transform, 3), 2339, &header)
        .expect("extended transform path");
    assert!(matches!(
        transformed.clone().into_draft().placement,
        DesignConstructionPathPlacement::Transform(_)
    ));
    assert_eq!(transformed.scope_record_index_offset(), 198);
    assert_eq!(transformed.following_byte_offset(), 225);

    let wire = json::to_value(&transformed).unwrap();
    assert_eq!(wire["entity_ref_offset"], 57);
    assert_eq!(wire["transform_offset"], 68);
    let restored: DesignConstructionOperandPath = json::from_value(wire).unwrap();
    assert_eq!(restored.following_byte_offset(), 225);

    assert_eq!(
        parse_construction_operand_path(&extended_path(&[0, 0, 1, 0], 2), 2339, &header)
            .expect("extended path with prefix word 2")
            .entity_ref,
        55
    );
    assert!(
        parse_construction_operand_path(&extended_path(&[0, 0, 1, 0], 4), 2339, &header).is_none()
    );
}

#[test]
fn construction_tracking_path_decodes_absent_and_present_related_identities() {
    fn tracking_path(first: Option<u64>, second: Option<u64>) -> Vec<u8> {
        let wrapper_record_index = 300u32;
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"361", wrapper_record_index);
        bytes.extend_from_slice(&[0; 10]);
        bytes.push(1);
        bytes.extend_from_slice(&u64::from(wrapper_record_index + 1).to_le_bytes());
        bytes.extend_from_slice(&[0; 3]);
        indexed_header(&mut bytes, *b"363", wrapper_record_index + 1);
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&268u64.to_le_bytes());
        bytes.extend_from_slice(&0u64.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&1i32.to_le_bytes());
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&0u64.to_le_bytes());
        for identity in [first, second] {
            bytes.extend_from_slice(&u32::from(identity.is_some()).to_le_bytes());
            if let Some(identity) = identity {
                bytes.extend_from_slice(&identity.to_le_bytes());
            }
        }
        indexed_header(&mut bytes, *b"301", wrapper_record_index + 2);
        bytes
    }

    for (selector, kind) in [(-1i32, 3u32), (0, 3), (4, 3), (1, 0)] {
        let mut bytes = tracking_path(None, None);
        bytes[90..94].copy_from_slice(&selector.to_le_bytes());
        bytes[94..98].copy_from_slice(&kind.to_le_bytes());
        assert!(parse_construction_tracking_path(
            &bytes,
            0,
            300,
            &cadmpeg_f3d_native::records::references::DesignClassTag::try_from("361".to_owned())
                .unwrap(),
        )
        .is_none());
    }
    let mut wide_predecessor = tracking_path(None, None);
    drop(wide_predecessor.splice(20..20, [1, 0, 0, 0]));
    assert!(parse_construction_tracking_path(
        &wide_predecessor,
        0,
        300,
        &cadmpeg_f3d_native::records::references::DesignClassTag::try_from("361".to_owned())
            .unwrap(),
    )
    .is_none());

    let absent = tracking_path(None, None);
    let absent = parse_construction_tracking_path(
        &absent,
        0,
        300,
        &cadmpeg_f3d_native::records::references::DesignClassTag::try_from("361".to_owned())
            .unwrap(),
    )
    .expect("tracking path without related identities");
    assert_eq!(absent.carrier_record_index(), 301);
    assert_eq!(absent.carrier_byte_offset(), 33);
    assert_eq!(absent.primary_identity, 268);
    assert_eq!(absent.primary_identity_offset(), 70);
    assert_eq!(absent.selector, 1);
    assert_eq!(absent.kind, 3);
    assert_eq!(absent.first_related_identity(), None);
    assert_eq!(absent.second_related_identity(), None);
    assert_eq!(absent.following_record_index(), 302);
    assert_eq!(absent.following_byte_offset(), 114);

    let present = tracking_path(Some(113), Some(119));
    let present = parse_construction_tracking_path(
        &present,
        0,
        300,
        &cadmpeg_f3d_native::records::references::DesignClassTag::try_from("361".to_owned())
            .unwrap(),
    )
    .expect("tracking path with related identities");
    assert_eq!(
        present
            .first_related_identity()
            .map(|identity| identity.value),
        Some(113)
    );
    assert_eq!(
        present
            .first_related_identity()
            .map(|identity| identity.offset),
        Some(110)
    );
    assert_eq!(
        present
            .second_related_identity()
            .map(|identity| identity.value),
        Some(119)
    );
    assert_eq!(
        present
            .second_related_identity()
            .map(|identity| identity.offset),
        Some(122)
    );
    assert_eq!(present.following_byte_offset(), 130);
}

#[test]
fn tracking_path_headers_are_named_by_the_path_after_unrelated_wrappers() {
    use cadmpeg_f3d_native::records::{
        references::DesignClassTag,
        topology::construction::{
            DesignConstructionOperandIdentity, DesignConstructionOperandIdentityDraft,
            DesignConstructionTrackingPath, DesignConstructionTrackingPathDraft,
            DesignIdentityWrapper,
        },
    };
    let tag = |tag: &str| DesignClassTag::try_from(tag.to_owned()).unwrap();
    let path = DesignConstructionTrackingPath::try_new(DesignConstructionTrackingPathDraft {
        wrapper_record_index: 2947,
        wrapper_byte_offset: 1_024,
        wrapper_class_tag: tag("354"),
        carrier_record_index: 2948,
        carrier_byte_offset: 1_057,
        carrier_class_tag: tag("412"),
        primary_identity: 246,
        primary_identity_offset: 1_094,
        selector: 1,
        selector_offset: 1_114,
        kind: 1,
        kind_offset: 1_118,
        first_related_identity: None,
        second_related_identity: None,
        following_record_index: 2949,
        following_byte_offset: 1_138,
        following_class_tag: tag("354"),
    })
    .unwrap();
    let identity =
        DesignConstructionOperandIdentity::try_new(DesignConstructionOperandIdentityDraft {
            id: "f3d:Design/BulkStream.dat:operand-identity#1000".into(),
            group_record_index: 1116,
            wrappers: vec![DesignIdentityWrapper {
                record_index: 2936,
                byte_offset: 1_000,
                class_tag: tag("329"),
            }],
            following_record_index: 2949,
            following_byte_offset: 1_138,
            following_class_tag: tag("354"),
            tracking_path: Some(path),
            persistent_identity: None,
        })
        .unwrap();
    assert_eq!(
        crate::design::decode::operands::entity_selections::tracking_path_record_indices(&[
            identity
        ])
        .collect::<Vec<_>>(),
        vec![
            ("f3d:Design/BulkStream.dat", 2947),
            ("f3d:Design/BulkStream.dat", 2948),
            ("f3d:Design/BulkStream.dat", 2949),
        ]
    );
}

#[test]
fn an_untyped_tracking_path_loss_names_its_operand_group() {
    use crate::design::decode::operands::construction_groups::untyped_tracking_path_loss;
    use crate::loss::named_records::NamedRecords;
    let group = "f3d:Design/BulkStream.dat:design-construction-operand-group#7";
    let loss = untyped_tracking_path_loss(&NamedRecords::from_iter([group])).unwrap();
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::ConstructionTrackingPathUntyped.kind()
    );
    assert!(loss.message.contains(group), "{}", loss.message);
    assert!(untyped_tracking_path_loss(&NamedRecords::default()).is_none());
}
