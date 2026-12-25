// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;
use std::io::{Cursor, Write};

use super::super::parameter_scope::{decode_parameter_scopes, ParameterScopeSources};
use super::fill_identity_joint_origins;
use crate::layout::{
    joint_origin_direct_carrier_369 as carrier, joint_origin_direct_carrier_v16 as counted,
    joint_origin_identity_carrier_v16 as identity, joint_origin_scope_carrier_separation,
};
use crate::loss::F3dLossCode;
use crate::records::entity_header::SegmentType;
use crate::records::feature::assembly::{
    DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
    DesignAssemblyOperandQualifier, DesignQualifiedAssemblyOperand,
};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignJointOriginTransform, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::identity::Located;
use crate::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};
use crate::records::sketch_placement::SketchPlacementMatrix;
use crate::test_support::manifest_fixture::write_synthetic_manifests;
use crate::test_support::zip_fixture::with_scan;
use crate::test_support::{
    indexed_header, lp_utf16, push_marked_reference, write_marked_reference,
};
use cadmpeg_core::decode::u64_from_index;

const ASSEMBLY: u32 = 3;
const CONSTRUCTION: u32 = 90;
const ORIGIN: u32 = 91;
const CARRIER: u32 = ORIGIN + 1;
const ASSEMBLY_LENGTH: usize = 604;
const ORIGIN_LENGTH: usize = 315;
const BULK: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
const META: &str = "FusionAssetName[Active]/Design1/MetaStream.dat";
const LOSS_CODE: &str = "assembly.joint-origin-envelope-matrix-discarded";
const MARKER_LOSS_CODE: &str = "assembly.joint-origin-identity-marker-discarded";

fn write_scope_tail(bytes: &mut Vec<u8>, end: usize, kind: &str, ordinal: u32, members: &[u32]) {
    const TAIL_LENGTH: usize = 78;
    let kind_length = 4 + 2 * kind.encode_utf16().count();
    bytes.resize(end - TAIL_LENGTH - kind_length - 8 - members.len() * 11, 0);
    bytes.extend_from_slice(&u32::try_from(members.len()).unwrap().to_le_bytes());
    for &member in members {
        push_marked_reference(bytes, member);
    }
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    lp_utf16(bytes, kind);
    let mut tail = [0; TAIL_LENGTH];
    tail[..4].copy_from_slice(&ordinal.to_le_bytes());
    tail[31..35].copy_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&tail);
}

/// A frame whose origin has the X coordinate `x`.
fn shifted(x: f64) -> impl Iterator<Item = [u8; 8]> {
    let mut matrix = SketchPlacementMatrix::IDENTITY.rows();
    matrix[0][3] = x;
    matrix.into_iter().flatten().map(f64::to_le_bytes)
}

/// The envelope scope with the X coordinate `envelope_x`, and its origin with
/// a carrier that has the X coordinate `carrier_x`, or the identity marker for
/// `None`.
fn scope_bytes(
    owners: &[DesignParameterOwner],
    envelope_x: f64,
    carrier_x: Option<f64>,
) -> (Vec<u8>, u64) {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"276", ASSEMBLY);
    bytes.resize(24, 0);
    push_marked_reference(&mut bytes, CONSTRUCTION);
    bytes.push(0);
    bytes.extend(shifted(envelope_x).flatten());
    push_marked_reference(&mut bytes, ORIGIN);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    let assembly_members: Vec<_> = [CONSTRUCTION, ORIGIN]
        .into_iter()
        .chain(owners.iter().map(DesignParameterOwner::record_index))
        .collect();
    write_scope_tail(
        &mut bytes,
        ASSEMBLY_LENGTH,
        "Assemble",
        1,
        &assembly_members,
    );
    indexed_header(&mut bytes, *b"258", ASSEMBLY);

    let origin_end = bytes.len() + ORIGIN_LENGTH;
    indexed_header(&mut bytes, *b"276", ORIGIN);
    write_scope_tail(&mut bytes, origin_end, "JointOrigin", 2, &[CARRIER]);
    indexed_header(&mut bytes, *b"258", ORIGIN);
    let start = origin_end + joint_origin_scope_carrier_separation::LEN;
    bytes.resize(start, 0);
    indexed_header(&mut bytes, *b"153", CARRIER);
    let (construction_at, frame_at, backlink) = match carrier_x {
        Some(_) => (
            carrier::CONSTRUCTION_REFERENCE,
            carrier::MATRIX,
            carrier::SCOPE_BACKLINK,
        ),
        None => (
            counted::CONSTRUCTION_REFERENCE,
            identity::IDENTITY_MARKER,
            identity::INPUT_COUNT + 92,
        ),
    };
    bytes.resize(start + backlink, 0);
    push_marked_reference(&mut bytes, ORIGIN);
    indexed_header(&mut bytes, *b"249", CARRIER);
    indexed_header(&mut bytes, *b"301", CONSTRUCTION);
    write_marked_reference(&mut bytes, start + construction_at, CONSTRUCTION);
    let matrix_at = start + frame_at;
    if let Some(x) = carrier_x {
        for (lane, value) in bytes[matrix_at..].chunks_exact_mut(8).zip(shifted(x)) {
            lane.copy_from_slice(&value);
        }
    } else {
        bytes[start + counted::PREFIX_MARKER] = 1;
        bytes[matrix_at] = 1;
        bytes[start + identity::INPUT_COUNT] = 1;
        write_marked_reference(&mut bytes, start + identity::INPUT_COUNT + 4, CONSTRUCTION);
    }

    (bytes, u64_from_index(matrix_at))
}

fn scope_archive(bytes: &[u8]) -> Vec<u8> {
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file(BULK, stored).unwrap();
    zip.write_all(bytes).unwrap();
    zip.finish().unwrap().into_inner()
}

#[test]
fn assembly_envelope_keeps_a_registered_joint_origin_with_each_carrier() {
    const EPS: f64 = 1.0e-12;
    let types = |carrier_version| {
        [
            ("02E8AA49-08B8-439C-A8C7-221BE20143D8", 2, ORIGIN),
            (
                "7B6C3C2D-4096-4E6D-B225-699E8C2D9355",
                carrier_version,
                CARRIER,
            ),
        ]
        .into_iter()
        .enumerate()
        .map(|(ordinal, (guid, version, record))| {
            let mut row = crate::design::test_support::design_type(
                guid,
                None,
                version,
                "Fusion",
                vec![u64::from(record)],
            );
            row.byte_offset = u64_from_index(ordinal) * 100;
            row.type_guid_offset = row.byte_offset + 4;
            row.version_offset = row.byte_offset + 44;
            SegmentType::try_new(
                crate::ids::native_design_type_id(META, row.byte_offset),
                row,
            )
            .unwrap()
        })
        .collect::<Vec<_>>()
    };
    let owners: Vec<_> = (0..8)
        .map(|ordinal| {
            let record_index = 50 + ordinal * 3;
            let byte_offset = 2048 + 104 * u64::from(ordinal);
            DesignParameterOwner::try_from(DesignParameterOwnerWire {
                id: crate::design::decode::text::design_record_id(
                    BULK,
                    ":design-parameter-owner#",
                    byte_offset,
                ),
                byte_offset,
                frame_length: 104,
                class_tag: "457".to_owned().try_into().unwrap(),
                record_index,
                scope_record_index: ASSEMBLY,
                local_ordinal: ordinal,
                evaluated_value: 0.0,
                evaluated_value_offset: byte_offset + 40,
                parameter_record_index: record_index + 1,
                owned_ordinal: ordinal,
                variant: Some(0),
                companion_record_index: record_index + 2,
            })
            .unwrap()
        })
        .collect();
    for (envelope_x, carrier_x, expected_losses) in [
        (0.0, Some(0.0), [0, 0]),
        (0.0, Some(2.0), [1, 0]),
        (0.0, None, [0, 0]),
        (2.0, None, [0, 1]),
    ] {
        let types = types(if carrier_x.is_some() { 6 } else { 16 });
        let sources = ParameterScopeSources {
            types: &types,
            parameter_owners: &owners,
            ..Default::default()
        };
        let x = carrier_x.unwrap_or(envelope_x);
        let (bytes, matrix_at) = scope_bytes(&owners, envelope_x, carrier_x);
        let archive = scope_archive(&bytes);
        let decoded = with_scan(&archive, |scan| {
            decode_parameter_scopes(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                scan,
                &sources,
            )
            .unwrap()
        });
        let assembly = decoded
            .scopes
            .iter()
            .find(|scope| scope.record_index == ASSEMBLY)
            .unwrap();
        let origin = decoded
            .scopes
            .iter()
            .find(|scope| scope.record_index == ORIGIN)
            .unwrap();
        assert_eq!(
            assembly
                .assembly_alignment()
                .unwrap()
                .joint_origin_scope_record_index(),
            Some(ORIGIN),
            "carrier X = {carrier_x:?}"
        );
        assert_eq!(
            origin.joint_origin_transform_offset() == Some(matrix_at),
            carrier_x.is_some()
        );
        assert_eq!(origin.joint_origin_reference(), Some(CONSTRUCTION));
        let actual_x = origin.joint_origin_transform().unwrap().rows()[0][3];
        assert!((actual_x - x).abs() < EPS);
        let losses = [LOSS_CODE, MARKER_LOSS_CODE].map(|code| {
            let notes = decoded.losses.iter();
            notes.filter(|note| note.code.local_code() == code).count()
        });
        assert_eq!(losses, expected_losses);

        let mut scopes = decoded.scopes;
        let origin = scopes
            .iter_mut()
            .find(|scope| scope.record_index == ORIGIN)
            .unwrap();
        let offset = origin.byte_offset();
        let DesignScopePayloadMut::JointOrigin(slot) = origin.payload_mut() else {
            panic!("a JointOrigin payload");
        };
        *slot = None;
        let identity_origins = HashMap::from([(offset, identity_frame())]);
        fill_identity_joint_origins(&bytes, &mut scopes, identity_origins, &mut Vec::new());
        let filled = scopes
            .iter()
            .find(|scope| scope.record_index == ORIGIN)
            .unwrap()
            .joint_origin_transform();
        assert_eq!(filled.is_some(), envelope_x == 0.0, "envelope {envelope_x}");
    }
}

fn identity_frame() -> DesignJointOriginTransform {
    DesignJointOriginTransform {
        joint_origin_transform: SketchPlacementMatrix::IDENTITY,
        joint_origin_transform_offset: 7,
        reference: None,
        carrier: None,
    }
}

#[test]
fn an_identity_carrier_fills_an_origin_that_no_joint_places_elsewhere() {
    let mut moved = SketchPlacementMatrix::IDENTITY.rows();
    moved[1][3] = 2.5;
    let moved = SketchPlacementMatrix::try_from(moved).unwrap();
    let identity = SketchPlacementMatrix::IDENTITY;
    for (kind, named, transform, member, present, filled) in [
        (
            DesignFeatureKind::AsBuilt,
            ORIGIN,
            moved,
            None,
            Some(identity),
            true,
        ),
        (
            DesignFeatureKind::Assemble,
            ORIGIN,
            identity,
            None,
            None,
            true,
        ),
        (
            DesignFeatureKind::Assemble,
            ORIGIN,
            moved,
            None,
            None,
            false,
        ),
        (DesignFeatureKind::AsBuilt, ORIGIN, moved, None, None, false),
        (
            DesignFeatureKind::AsBuilt,
            ORIGIN + 9,
            moved,
            Some(moved),
            None,
            false,
        ),
        (
            DesignFeatureKind::AsBuilt,
            ORIGIN + 9,
            moved,
            Some(identity),
            None,
            true,
        ),
        (
            DesignFeatureKind::Assemble,
            ORIGIN + 9,
            moved,
            None,
            None,
            true,
        ),
        (
            DesignFeatureKind::Assemble,
            ORIGIN,
            identity,
            None,
            Some(moved),
            false,
        ),
    ] {
        let frame = |reference_record_index, transform| DesignAssemblyOperandFrame {
            reference_record_index,
            reference_offset: 1,
            transform,
            transform_offset: 2,
        };
        let located = |value| Located { value, offset: 1 };
        let mut alignment = DesignAssemblyAlignment::try_new(
            0.0,
            [0.0; 3],
            vec![located(90), located(91)],
            Some(DesignAssemblyAlignmentForm::Frames {
                frames: [frame(ORIGIN + 20, moved), frame(named, transform)],
            }),
        )
        .unwrap();
        let members = member.map(|transform| DesignQualifiedAssemblyOperand {
            frame: frame(ORIGIN, transform),
            qualifier: DesignAssemblyOperandQualifier::JointOrigin {
                scope_record_index: ORIGIN,
                class_tag: "307".to_owned().try_into().unwrap(),
                byte_offset: 0,
                paired_class_tag: "264".to_owned().try_into().unwrap(),
                paired_byte_offset: 366,
            },
        });
        alignment.additional_members = members.into_iter().collect();
        let mut joint = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#3",
            kind,
            ASSEMBLY,
        );
        if let DesignScopePayloadMut::Assemble(slot) | DesignScopePayloadMut::AsBuilt(slot) =
            joint.payload_mut()
        {
            *slot = Some(alignment);
        }
        let mut origin = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#91",
            DesignFeatureKind::JointOrigin,
            ORIGIN,
        );
        if let DesignScopePayloadMut::JointOrigin(slot) = origin.payload_mut() {
            *slot = present.map(|joint_origin_transform| DesignJointOriginTransform {
                joint_origin_transform,
                ..identity_frame()
            });
        }
        let identity_origins = HashMap::from([(origin.byte_offset(), identity_frame())]);
        let mut scopes = [joint, origin];
        let mut losses = Vec::new();
        fill_identity_joint_origins(&[], &mut scopes, identity_origins, &mut losses);
        let expected = if filled { Some(identity) } else { present };
        assert_eq!(scopes[1].joint_origin_transform(), expected);
        let discarded = F3dLossCode::AssemblyJointOriginIdentityMarkerDiscarded.kind();
        let expected_losses = usize::from(!filled);
        assert_eq!(losses.len(), expected_losses);
        assert!(losses.iter().all(|note| note.code == discarded));
    }
}
