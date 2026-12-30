// SPDX-License-Identifier: Apache-2.0
use crate::design::decode::sketch::CURRENT_SKETCH_CONTAINER_VERSION;
use crate::design::decode::sketch::SKETCH_CONTAINER_MEMBER_BASE_TYPE_GUID;
use crate::design::decode::sketch::SKETCH_CONTAINER_MEMBER_TYPE_GUID;
use crate::design::decode::sketch::SKETCH_CONTAINER_MEMBER_VERSION;
use crate::design::decode::sketch::SKETCH_CONTAINER_TYPE_GUID;
use crate::design::decode::sketch::{
    decode_sketch_member_display_name, decode_sketch_visibility_member,
};
use cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_SKETCH;

pub(super) const ENTITY_SUFFIX: u64 = 201;
const STREAM: &str = "Design/BulkStream.dat";

fn decode_with_losses(
    bytes: &[u8],
    metadata: &crate::metastream::MetaStream,
) -> (
    Vec<(
        u64,
        cadmpeg_f3d_native::records::sketch_placement::DesignSketchVisibility,
    )>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let (visibilities, losses, _) = decode_with_given_up(bytes, metadata);
    (visibilities, losses)
}

#[track_caller]
fn assert_single_loss(
    losses: &[cadmpeg_ir::report::loss::LossNote],
    code: crate::loss::F3dLossCode,
    subject: &str,
) {
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, code.kind());
    assert!(losses[0].message.contains(subject), "{}", losses[0].message);
}

fn decode_with_given_up(
    bytes: &[u8],
    metadata: &crate::metastream::MetaStream,
) -> (
    Vec<(
        u64,
        cadmpeg_f3d_native::records::sketch_placement::DesignSketchVisibility,
    )>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
    Vec<crate::design::decode::record::GivenUpFrame>,
) {
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let visibilities = super::super::decode_sketch_visibilities_in_stream(
        bytes,
        metadata,
        STREAM,
        &mut losses,
        &mut given_up,
    )
    .unwrap()
    .into_iter()
    .map(|(id, vis, _)| (id, vis))
    .collect();
    (visibilities, losses, given_up)
}

pub(super) fn member(stream_ordinal: u32, visible: u8) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"256");
    bytes.extend_from_slice(&ENTITY_SUFFIX.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.push(1);
    bytes.extend_from_slice(&203u64.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&stream_ordinal.to_le_bytes());
    bytes.push(0);
    bytes.push(visible);
    bytes.push(1);
    bytes.extend_from_slice(&300u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    bytes
}

fn visibility_stream() -> (Vec<u8>, crate::metastream::MetaStream) {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"256");
    bytes.extend_from_slice(&ENTITY_SUFFIX.to_le_bytes());
    bytes.extend_from_slice(&[0; 5]);
    bytes.push(0);
    bytes.extend_from_slice(&5u32.to_le_bytes());
    for unit in "0_201".encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let mut visibility = member(1, 1);
    visibility[4..7].copy_from_slice(b"257");
    bytes.extend_from_slice(&visibility);

    let segment_type = |type_guid: &str,
                        base_type_guid: Option<&str>,
                        version: u32,
                        module: &str,
                        entity_ids: Vec<u64>| {
        cadmpeg_f3d_native::records::entity_header::SegmentTypeData {
            byte_offset: 0,
            type_guid: type_guid.to_owned().try_into().expect("type GUID"),
            type_guid_offset: 0,
            base_type_guid: base_type_guid.map_or(
                cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Absent,
                |value| cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Guid {
                    value: value.to_owned().try_into().expect("base GUID"),
                    offset: 0,
                },
            ),
            version,
            version_offset: 0,
            module: module.into(),
            entities: cadmpeg_f3d_native::records::identity::ReferenceRun::located(
                entity_ids
                    .into_iter()
                    .map(|value| cadmpeg_f3d_native::records::identity::Located {
                        value,
                        offset: 0,
                    })
                    .collect(),
            ),
        }
    };
    let metadata = crate::metastream::MetaStream {
        types: vec![
            segment_type(
                SKETCH_CONTAINER_TYPE_GUID,
                Some(SKETCH_CONTAINER_MEMBER_TYPE_GUID),
                CURRENT_SKETCH_CONTAINER_VERSION,
                DESIGN_MODULE_SKETCH,
                vec![ENTITY_SUFFIX],
            ),
            segment_type(
                SKETCH_CONTAINER_MEMBER_TYPE_GUID,
                Some(SKETCH_CONTAINER_MEMBER_BASE_TYPE_GUID),
                SKETCH_CONTAINER_MEMBER_VERSION,
                "Geometry",
                Vec::new(),
            ),
        ],
        records: vec![crate::metastream::RecordIndexEntry {
            entity_id: ENTITY_SUFFIX,
            bulk_offset: 0,
        }],
        secondary_records: Vec::new(),
    };

    (bytes, metadata)
}

#[test]
fn unreadable_visibility_keeps_its_sibling_visibility() {
    use crate::design::test_support::primary_record;
    use crate::test_support::lp_utf16;
    use cadmpeg_f3d_native::records::identity::ReferenceRun;
    use cadmpeg_test_support::bytes::push_lp;

    let (mut bytes, mut metadata) = visibility_stream();
    *bytes.last_mut().unwrap() = 1;
    let sibling_start = bytes.len();
    push_lp(&mut bytes, "256");
    bytes.extend_from_slice(&202u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 5]);
    bytes.push(0);
    lp_utf16(&mut bytes, "0_202");
    let mut sibling = member(2, 1);
    sibling[4..7].copy_from_slice(b"257");
    sibling[7..15].copy_from_slice(&202u64.to_le_bytes());
    bytes.extend_from_slice(&sibling);
    metadata.records.push(primary_record(202, sibling_start));
    metadata.types[0].entities = ReferenceRun::unlocated(vec![ENTITY_SUFFIX, 202]);
    let (rows, losses) = decode_with_losses(&bytes, &metadata);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, 202);
    assert!(rows[0].1.visible);
    assert_eq!(
        losses
            .iter()
            .filter(|loss| loss.code == crate::loss::F3dLossCode::SketchContainerUndecoded.kind())
            .count(),
        1
    );
}

fn collection_stream(
    named_collection: u64,
    collections: &[(u64, &[u64])],
) -> (Vec<u8>, crate::metastream::MetaStream) {
    collection_stream_version(named_collection, collections, 4)
}

fn collection_stream_version(
    named_collection: u64,
    collections: &[(u64, &[u64])],
    version: u32,
) -> (Vec<u8>, crate::metastream::MetaStream) {
    collection_stream_form(named_collection, collections, version, None)
}

fn collection_stream_form(
    named_collection: u64,
    collections: &[(u64, &[u64])],
    version: u32,
    member_type: Option<&str>,
) -> (Vec<u8>, crate::metastream::MetaStream) {
    let (mut bytes, mut metadata) = visibility_stream();
    let member_at = bytes.len() - member(1, 1).len();
    bytes[member_at + 37..member_at + 45].copy_from_slice(&named_collection.to_le_bytes());
    let mut collection_type = metadata.types[1].clone();
    collection_type.type_guid = "5275CBA4-3D7D-40DC-A651-1DFF3FC8AFBF"
        .to_owned()
        .try_into()
        .unwrap();
    collection_type.version = version;
    collection_type.entities = cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(
        collections.iter().map(|(id, _)| *id).collect(),
    );
    metadata.types.push(collection_type);
    for (id, members) in collections {
        let collection_at = bytes.len();
        cadmpeg_test_support::bytes::push_lp(&mut bytes, "258");
        bytes.extend_from_slice(&u32::try_from(*id).unwrap().to_le_bytes());
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(1);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        cadmpeg_test_support::bytes::push_lp(&mut bytes, "crv_tag_id_idx");
        cadmpeg_test_support::bytes::push_lp(&mut bytes, "IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&7u64.to_le_bytes());
        if version == 3 {
            bytes.extend_from_slice(&[0; 6]);
        }
        bytes.extend_from_slice(&u32::try_from(members.len()).unwrap().to_le_bytes());
        for target in *members {
            bytes.push(1);
            bytes.extend_from_slice(&target.to_le_bytes());
            if let Some(member_type) = member_type {
                cadmpeg_test_support::bytes::push_lp(&mut bytes, member_type);
            }
            bytes.extend_from_slice(&[0; 2]);
        }
        metadata.records.push(crate::metastream::RecordIndexEntry {
            entity_id: *id,
            bulk_offset: cadmpeg_core::decode::u64_from_index(collection_at),
        });
    }
    (bytes, metadata)
}

#[test]
fn repeated_or_conflicting_members_keep_the_direct_binding() {
    for collections in [
        vec![(300, vec![ENTITY_SUFFIX, ENTITY_SUFFIX])],
        vec![(300, vec![ENTITY_SUFFIX]), (400, vec![ENTITY_SUFFIX])],
    ] {
        let borrowed: Vec<_> = collections
            .iter()
            .map(|(id, members)| (*id, members.as_slice()))
            .collect();
        let (bytes, metadata) = collection_stream(300, &borrowed);
        let (visibilities, losses) = decode_with_losses(&bytes, &metadata);
        assert_eq!(visibilities[0].1.ordinal_collection.unwrap().get(), 300);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::SketchMembershipConflict.kind()
        );
    }
}

#[test]
fn unresolved_direct_container_drops_the_binding_and_reports_loss() {
    let (bytes, metadata) = collection_stream(400, &[(300, &[])]);
    let (visibilities, losses) = decode_with_losses(&bytes, &metadata);
    assert_eq!(visibilities[0].1.ordinal_collection, None);
    assert_single_loss(
        &losses,
        crate::loss::F3dLossCode::SketchOwnerUnresolved,
        "container 400",
    );
}

#[test]
fn unknown_collection_run_target_reports_a_loss() {
    let (bytes, metadata) = collection_stream(300, &[(300, &[ENTITY_SUFFIX, 202])]);
    let (visibilities, losses) = decode_with_losses(&bytes, &metadata);
    assert_eq!(visibilities[0].1.ordinal_collection.unwrap().get(), 300);
    assert_single_loss(
        &losses,
        crate::loss::F3dLossCode::SketchOwnerUnresolved,
        "Sketch 202 listed by container 300",
    );
}

fn append_folder(
    bytes: &mut Vec<u8>,
    metadata: &mut crate::metastream::MetaStream,
    name: &str,
    flag: u8,
    zero_count: usize,
) {
    let offset = bytes.len();
    cadmpeg_test_support::bytes::push_lp(bytes, "259");
    bytes.extend_from_slice(&500u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 9]);
    bytes.push(1);
    bytes.extend_from_slice(&[0; 5]);
    bytes.push(flag);
    bytes.extend_from_slice(&[0; 5]);
    let units: Vec<_> = name.encode_utf16().collect();
    bytes.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    for unit in units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    for target in [ENTITY_SUFFIX, 300] {
        bytes.push(1);
        bytes.extend_from_slice(&target.to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
    }
    bytes.extend(vec![0; zero_count]);
    bytes.push(1);
    bytes.extend_from_slice(&21u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    let mut folder_type = metadata.types[1].clone();
    folder_type.type_guid = "45B3FDEA-5EBA-4B33-ADF8-47041CAC3602"
        .to_owned()
        .try_into()
        .unwrap();
    folder_type.base_type_guid = cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Guid {
        value: "A193F53F-86D7-4F45-A01C-51F5ECEEFC0E"
            .to_owned()
            .try_into()
            .unwrap(),
        offset: 0,
    };
    folder_type.version = 1;
    folder_type.entities =
        cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![500]);
    metadata.types.push(folder_type);
    metadata.records.push(crate::metastream::RecordIndexEntry {
        entity_id: 500,
        bulk_offset: cadmpeg_core::decode::u64_from_index(offset),
    });
}

#[test]
fn folder_sketch_uses_parent_collection() {
    for (name, flag, zero_count) in [("Folder Name", 0, 8), ("", 1, 4)] {
        let (mut bytes, mut metadata) = collection_stream(500, &[(300, &[500])]);
        append_folder(&mut bytes, &mut metadata, name, flag, zero_count);
        let (visibilities, losses) = decode_with_losses(&bytes, &metadata);
        assert_eq!(visibilities[0].1.ordinal_collection.unwrap().get(), 300);
        assert_eq!(losses.len(), 2);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::SketchFolderUnprojected.kind()
        );
        assert_eq!(
            losses[1].code,
            crate::loss::F3dLossCode::SketchFolderClosingReference.kind()
        );
        assert!(losses[1].message.contains("record 21"));
    }
}

#[test]
fn unread_folder_charges_one_loss_for_its_sketches() {
    let (mut bytes, mut metadata) = collection_stream(500, &[(300, &[500])]);
    append_folder(&mut bytes, &mut metadata, "Folder Name", 2, 8);
    let (visibilities, losses, given_up) = decode_with_given_up(&bytes, &metadata);
    assert_eq!(visibilities.len(), 1);
    assert_eq!(visibilities[0].1.ordinal_collection, None);
    assert!(losses.is_empty(), "{losses:?}");
    // §3.3: the folder frame is given up as a part, and the give-up names
    // the folder.
    let [frame] = given_up.as_slice() else {
        panic!("one given-up folder frame: {given_up:?}");
    };
    assert_eq!(frame.span().0, STREAM);
    let (cause, text) = frame.reason();
    assert_eq!(cause, cadmpeg_ir::unknown::part::Cause::Undecoded);
    assert!(text.contains("sketch folder 500"), "{text}");
}

#[test]
fn sketch_visibility_requires_plain_nonzero_local_collection_reference() {
    let valid = member(1, 1);
    for end in 36..47 {
        assert!(decode_sketch_visibility_member(&valid[..end], 0, ENTITY_SUFFIX).is_none());
    }
    let mut null_target = valid.clone();
    null_target[37..45].fill(0);
    assert!(decode_sketch_visibility_member(&null_target, 0, ENTITY_SUFFIX).is_none());
    let mut cross_segment = valid.clone();
    cross_segment[46] = 1;
    cross_segment.extend_from_slice(&1u32.to_le_bytes());
    assert!(decode_sketch_visibility_member(&cross_segment, 0, ENTITY_SUFFIX).is_none());
    let mut typed = valid[..45].to_vec();
    cadmpeg_test_support::bytes::push_lp(&mut typed, SKETCH_CONTAINER_TYPE_GUID);
    typed.extend_from_slice(&[0; 2]);
    assert!(decode_sketch_visibility_member(&typed, 0, ENTITY_SUFFIX).is_none());
    let (mut bytes, metadata) = visibility_stream();
    bytes.truncate(bytes.len() - 10);
    let (rows, losses) = decode_with_losses(&bytes, &metadata);
    assert!(rows.is_empty());
    assert!(losses
        .iter()
        .any(|loss| loss.code == crate::loss::F3dLossCode::SketchContainerUndecoded.kind()));
}

#[test]
fn sketch_member_display_name_rejects_blank_and_control_characters() {
    for invalid in ["   ", "\t", "Outline\0Tail", "Line\nBreak"] {
        let mut bytes = member(1, 1);
        crate::test_support::lp_utf16(&mut bytes, invalid);
        assert_eq!(decode_sketch_member_display_name(&bytes, 0), None);
    }
}

#[test]
fn good_container_survives_a_neighbour_with_an_unrecognised_header() {
    let (good, mut metadata) = visibility_stream();
    let mut bad = good.clone();
    bad[7..15].copy_from_slice(&(ENTITY_SUFFIX + 1).to_le_bytes());
    bad[15] = 1;
    let good_at = bad.len();
    let mut bytes = bad;
    bytes.extend_from_slice(&good);
    metadata.types[0].entities = cadmpeg_f3d_native::records::identity::ReferenceRun::located(
        [ENTITY_SUFFIX + 1, ENTITY_SUFFIX]
            .into_iter()
            .map(|value| cadmpeg_f3d_native::records::identity::Located { value, offset: 0 })
            .collect(),
    );
    metadata.records = vec![
        crate::metastream::RecordIndexEntry {
            entity_id: ENTITY_SUFFIX + 1,
            bulk_offset: 0,
        },
        crate::metastream::RecordIndexEntry {
            entity_id: ENTITY_SUFFIX,
            bulk_offset: cadmpeg_core::decode::u64_from_index(good_at),
        },
    ];
    let (visibilities, losses) = decode_with_losses(&bytes, &metadata);
    assert_eq!(visibilities.len(), 1);
    assert_eq!(visibilities[0].0, ENTITY_SUFFIX);
    assert!(visibilities[0].1.visible);
    let unrecognised = losses
        .iter()
        .filter(|loss| {
            loss.code == crate::loss::F3dLossCode::SketchContainerHeaderUnrecognized.kind()
        })
        .collect::<Vec<_>>();
    assert_eq!(unrecognised.len(), 1);
    assert!(unrecognised[0].message.contains("202"));
}

#[test]
fn a_container_that_the_decoder_does_not_read_is_reported() {
    let (bytes, metadata) = visibility_stream();
    let mut version = metadata.clone();
    version.types[0].version = CURRENT_SKETCH_CONTAINER_VERSION + 1;
    let mut repeated = metadata.clone();
    repeated.types.push(metadata.types[0].clone());
    let mut missing = metadata;
    missing.types[0].entities =
        cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![ENTITY_SUFFIX, 777]);
    for (metadata, subject, read) in [
        (version, "201", 0),
        (repeated, "201", 0),
        (missing, "777", 1),
    ] {
        let (visibilities, losses) = decode_with_losses(&bytes, &metadata);
        assert_eq!(visibilities.len(), read);
        assert_eq!(
            losses
                .iter()
                .filter(|loss| {
                    loss.code == crate::loss::F3dLossCode::SketchContainerUndecoded.kind()
                        && loss.message.contains(subject)
                })
                .count(),
            1,
            "{losses:?}"
        );
    }
}

#[test]
fn a_collection_that_two_type_rows_register_costs_only_the_binding() {
    let (bytes, mut metadata) = collection_stream(300, &[(300, &[ENTITY_SUFFIX])]);
    metadata.types.push(metadata.types[2].clone());
    let (visibilities, losses, given_up) = decode_with_given_up(&bytes, &metadata);
    assert_eq!(visibilities.len(), 1);
    assert_eq!(visibilities[0].1.ordinal_collection, None);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].message.contains("300"), "{losses:?}");
    assert!(given_up.is_empty());
}
