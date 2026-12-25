// SPDX-License-Identifier: Apache-2.0
//! Scopes that the stream keeps when their construction matches no form.

use std::io::{Cursor, Write};

use crate::design::decode::scopes::parameter_scope::{
    decode_parameter_scopes, DecodedParameterScopes, ParameterScopeSources,
};
use crate::design::decode::scopes::position;
use crate::loss::F3dLossCode;
use crate::records::entity_header::SegmentType;
use crate::test_support::manifest_fixture::write_synthetic_manifests;
use crate::test_support::zip_fixture::with_scan;
use crate::test_support::{indexed_header, lp_utf16, push_marked_reference};

const HOLE_TYPE: &str = "1C037A07-4A15-43F6-ABFC-BBF61B9038D4";

/// A scope whose payload ends at its reference table, which names `member`.
fn bare_scope(bytes: &mut Vec<u8>, class: [u8; 3], record: u32, kind: &str, member: u32) {
    indexed_header(bytes, class, record);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    push_marked_reference(bytes, member);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    lp_utf16(bytes, kind);
    let mut tail = [0; 78];
    tail[..4].copy_from_slice(&1u32.to_le_bytes());
    tail[31..35].copy_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&tail);
    indexed_header(bytes, *b"299", record);
}

/// The scopes of a stream whose classes 256 onward have `types`, each with
/// its version and the record that has it.
fn decoded(bytes: &[u8], types: &[(&str, u32, u64)]) -> DecodedParameterScopes {
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
        .unwrap();
    zip.write_all(bytes).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    let types = (0..)
        .zip(types)
        .map(|(ordinal, (guid, version, record))| {
            SegmentType::try_new(
                crate::ids::native_design_type_id(
                    "FusionAssetName[Active]/Design1/MetaStream.dat",
                    ordinal,
                ),
                crate::records::entity_header::SegmentTypeData {
                    byte_offset: ordinal,
                    ..crate::design::test_support::design_type(
                        guid,
                        None,
                        *version,
                        "Fusion",
                        vec![*record],
                    )
                },
            )
            .unwrap()
        })
        .collect::<Vec<_>>();
    with_scan(&archive, |scan| {
        decode_parameter_scopes(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            scan,
            &ParameterScopeSources {
                types: &types,
                ..Default::default()
            },
        )
        .unwrap()
    })
}

/// Asserts that `code` is charged one time and names scope 1, and that both
/// scopes keep their references.
fn assert_charged_beside_a_read_scope(read: &DecodedParameterScopes, code: F3dLossCode) {
    let scope = |record| {
        read.scopes
            .iter()
            .find(|scope| scope.record_index == record)
            .unwrap_or_else(|| panic!("scope {record}"))
    };
    for (record, member) in [(1, 3), (2, 4)] {
        assert_eq!(
            scope(record)
                .reference_members()
                .values()
                .copied()
                .collect::<Vec<_>>(),
            [member]
        );
    }
    let charged = read
        .losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .collect::<Vec<_>>();
    assert_eq!(charged.len(), 1, "{:?}", read.losses);
    assert!(
        charged[0].message.contains(&scope(1).id),
        "{}",
        charged[0].message
    );
}

#[test]
fn a_revolve_frame_of_no_form_is_a_loss_and_its_scope_is_kept() {
    let mut bytes = Vec::new();
    bare_scope(&mut bytes, *b"258", 1, "Revolve", 3);
    bare_scope(&mut bytes, *b"256", 2, "Hole", 4);
    let read = decoded(&bytes, &[(HOLE_TYPE, 1, 2)]);
    assert_charged_beside_a_read_scope(&read, F3dLossCode::FeatureRevolveFrameUnmatched);
    let charged = read
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::FeatureRevolveFrameUnmatched.kind())
        .unwrap();
    assert!(
        charged.message.contains("1 ordered references"),
        "{}",
        charged.message
    );
}

#[test]
fn a_position_scope_without_an_envelope_is_a_loss_and_its_scope_is_kept() {
    let mut bytes = Vec::new();
    bare_scope(&mut bytes, *b"257", 1, "Position", 3);
    bare_scope(&mut bytes, *b"256", 2, "Hole", 4);
    let read = decoded(&bytes, &[(HOLE_TYPE, 1, 2), (position::TYPE_GUID, 6, 1)]);
    assert_charged_beside_a_read_scope(&read, F3dLossCode::PositionEnvelopeUnparsed);
    assert!(read
        .scopes
        .iter()
        .all(|scope| scope.captured_positions.is_none()));
}
