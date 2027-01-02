// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::disallowed_methods)]
use cadmpeg_test_support::EditableDecodeResult;

use cadmpeg_ir::subd;
use cadmpeg_test_support::wire;

use super::{
    decode, decode_mesh_proxy, read_symmetry, DecodedSubd, MeshProxyFingerprint, SubdDecodeOptions,
    SubdEnumDiagnostic, SubdError, ANONYMOUS, EMPTY_CONTENT_SHA1, SUBD_MESH_PROXY_USERDATA,
};
use crate::chunks::{ArchiveVersion, BoundedReader, FramingError};
use crate::class_wrapper::ClassUserdata;
use crate::loss::Diagnostics;
use crate::settings::MillimeterScale;
use crate::test_support::test_dump::{
    minimal_document, object_record_with_payload, set_test_units, table,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::Severity;
use std::ops::Range;

#[derive(Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent fixture toggles model orthogonal archive mutations"
)]
struct Fixture {
    archive: ArchiveVersion,
    minor: i32,
    reversed_edge: bool,
    open_ring: bool,
    bad_pointer_type: bool,
    mistyped_pointer: bool,
    null_endpoint: bool,
    omit_vertex_edge: bool,
    vertex_tag: u8,
    edge_tag: u8,
    start_sharpness: f64,
    end_sharpness: f64,
    level_count: usize,
    level_minor: i32,
    render_mesh: bool,
    future_additions: bool,
    saved_limit_points: bool,
    symmetry_type: u8,
    symmetry_coordinate_system: u8,
}

impl Default for Fixture {
    fn default() -> Self {
        Self {
            archive: ArchiveVersion::V5,
            minor: 0,
            reversed_edge: false,
            open_ring: false,
            bad_pointer_type: false,
            mistyped_pointer: false,
            null_endpoint: false,
            omit_vertex_edge: false,
            vertex_tag: 1,
            edge_tag: 1,
            start_sharpness: 0.0,
            end_sharpness: 0.0,
            level_count: 1,
            level_minor: 1,
            render_mesh: false,
            future_additions: false,
            saved_limit_points: false,
            symmetry_type: 0,
            symmetry_coordinate_system: 0,
        }
    }
}

fn anonymous(body: &[u8]) -> Vec<u8> {
    crate::test_support::test_dump::crc_chunk(ArchiveVersion::V5, ANONYMOUS, body)
}

fn anonymous_mixed(body: &[u8], children: &[Range<usize>]) -> Vec<u8> {
    crate::test_support::test_dump::crc_chunk_excluding(
        ArchiveVersion::V5,
        ANONYMOUS,
        body,
        children,
    )
}

fn rotate_symmetry(symmetry_type: u8, include_legacy_plane: bool) -> Vec<u8> {
    rotate_symmetry_with_coordinate(symmetry_type, include_legacy_plane, 0)
}

fn rotate_symmetry_with_coordinate(
    symmetry_type: u8,
    include_legacy_plane: bool,
    coordinate_system: u8,
) -> Vec<u8> {
    let mut transform = 1_i32.to_le_bytes().to_vec();
    transform.extend(2_i32.to_le_bytes());
    for value in [0.0_f64, 0.0, 0.0, 0.0, 0.0, 1.0] {
        transform.extend(value.to_le_bytes());
    }
    if include_legacy_plane {
        for _ in 0..4 {
            transform.extend(f64::NAN.to_le_bytes());
        }
    }
    let mut body = 1_i32.to_le_bytes().to_vec();
    body.extend(2_i32.to_le_bytes());
    body.push(symmetry_type);
    body.extend(0_u32.to_le_bytes());
    body.extend(0_u32.to_le_bytes());
    body.extend([0_u8; 16]);
    body.extend(anonymous(&transform));
    body.push(coordinate_system);
    anonymous(&body)
}

#[test]
fn unknown_symmetry_enums_map_to_unset_without_dropping_the_chunk() {
    let mut diagnostics = Vec::new();
    let bytes = rotate_symmetry(6, false);
    let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("bounded symmetry reader");
    read_symmetry(
        &mut reader,
        ArchiveVersion::V5,
        &mut diagnostics,
        &mut Diagnostics::new(),
    )
    .expect("unknown symmetry type is recoverable");
    assert_eq!(reader.remaining(), 0);
    assert_eq!(diagnostics, vec![SubdEnumDiagnostic::SymmetryType(6)]);

    let bytes = rotate_symmetry_with_coordinate(2, true, 7);
    let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("bounded symmetry reader");
    diagnostics.clear();
    read_symmetry(
        &mut reader,
        ArchiveVersion::V5,
        &mut diagnostics,
        &mut Diagnostics::new(),
    )
    .expect("unknown symmetry coordinate system is recoverable");
    assert_eq!(reader.remaining(), 0);
    assert_eq!(
        diagnostics,
        vec![SubdEnumDiagnostic::SymmetryCoordinateSystem(7)]
    );
}

fn pointer(bytes: &mut Vec<u8>, id: u32, flags: u8) {
    bytes.extend_from_slice(&id.to_le_bytes());
    bytes.push(flags);
}

fn base(bytes: &mut Vec<u8>, fixture: Fixture, archive_id: u32, level: u16) {
    bytes.extend_from_slice(&archive_id.to_le_bytes());
    bytes.extend_from_slice(&(archive_id + 100).to_le_bytes());
    bytes.extend_from_slice(&level.to_le_bytes());
    if fixture.archive.value() < 70 {
        bytes.extend([0, 0]);
    } else {
        bytes.extend([0, 0, 0]);
        if fixture.future_additions {
            bytes.push(254);
            bytes.extend(anonymous(&[1, 0, 0, 0]));
            bytes.push(3);
            bytes.extend([7, 8, 9]);
        }
        bytes.push(255);
    }
}

fn record_end(bytes: &mut Vec<u8>, fixture: Fixture) {
    bytes.push(if fixture.archive.value() < 70 { 0 } else { 255 });
}

fn vertex(
    bytes: &mut Vec<u8>,
    fixture: Fixture,
    archive_id: u32,
    point_value: [f64; 3],
    edges: &[u32],
    level: u16,
) {
    base(bytes, fixture, archive_id, level);
    bytes.push(fixture.vertex_tag);
    for value in point_value {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    let serialized_edges = if fixture.omit_vertex_edge && archive_id == 1 {
        &edges[1..]
    } else {
        edges
    };
    bytes.extend_from_slice(
        &u16::try_from(serialized_edges.len())
            .expect("edge count")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    if fixture.saved_limit_points && archive_id == 1 {
        bytes.push(4);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        for value in 0..12 {
            bytes.extend_from_slice(&(f64::from(value)).to_le_bytes());
        }
        pointer(bytes, 9, 0);
    } else {
        bytes.push(0);
    }
    bytes.extend_from_slice(
        &u16::try_from(serialized_edges.len())
            .expect("edge count")
            .to_le_bytes(),
    );
    for edge in serialized_edges {
        pointer(bytes, *edge, 0);
    }
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    pointer(bytes, 9, 0);
    record_end(bytes, fixture);
}

fn edge(bytes: &mut Vec<u8>, fixture: Fixture, archive_id: u32, endpoints: [u32; 2], level: u16) {
    base(bytes, fixture, archive_id, level);
    bytes.push(fixture.edge_tag);
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&0.125_f64.to_le_bytes());
    bytes.extend_from_slice(&0.875_f64.to_le_bytes());
    bytes.extend_from_slice(&fixture.start_sharpness.to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    let first = if fixture.null_endpoint && archive_id == 5 {
        0
    } else if fixture.mistyped_pointer && archive_id == 5 {
        9
    } else {
        endpoints[0]
    };
    pointer(bytes, first, 0);
    pointer(
        bytes,
        endpoints[1],
        if fixture.bad_pointer_type && archive_id == 5 {
            0x2
        } else {
            0
        },
    );
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    pointer(bytes, 9, 0);
    if fixture.archive.value() < 70 {
        bytes.push(0);
    } else {
        if fixture.archive.value() >= 80 {
            bytes.push(8);
            bytes.extend_from_slice(&fixture.end_sharpness.to_le_bytes());
        }
        bytes.push(255);
    }
}

fn face(bytes: &mut Vec<u8>, fixture: Fixture, level: u16) {
    base(bytes, fixture, 9, level);
    bytes.extend_from_slice(&9_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&4_u16.to_le_bytes());
    bytes.extend_from_slice(&4_u16.to_le_bytes());
    pointer(bytes, 5, 0);
    pointer(bytes, 6, u8::from(fixture.reversed_edge));
    pointer(bytes, 7, 0);
    pointer(bytes, if fixture.open_ring { 5 } else { 8 }, 0);
    record_end(bytes, fixture);
}

fn level(fixture: Fixture, level: u16) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&1_i32.to_le_bytes());
    body.extend_from_slice(&fixture.level_minor.to_le_bytes());
    body.extend_from_slice(&level.to_le_bytes());
    body.extend([4, 4, 4]);
    for value in [0.0_f64, 0.0, 0.0, 1.0, 1.0, 0.0] {
        body.extend_from_slice(&value.to_le_bytes());
    }
    for partition in [1_u32, 5, 9, 10] {
        body.extend_from_slice(&partition.to_le_bytes());
    }
    vertex(&mut body, fixture, 1, [0.0, 0.0, 0.0], &[5, 8], level);
    vertex(&mut body, fixture, 2, [1.0, 0.0, 0.0], &[5, 6], level);
    vertex(&mut body, fixture, 3, [1.0, 1.0, 0.0], &[6, 7], level);
    vertex(&mut body, fixture, 4, [0.0, 1.0, 0.0], &[7, 8], level);
    edge(&mut body, fixture, 5, [1, 2], level);
    edge(
        &mut body,
        fixture,
        6,
        if fixture.reversed_edge {
            [3, 2]
        } else {
            [2, 3]
        },
        level,
    );
    edge(&mut body, fixture, 7, [3, 4], level);
    edge(&mut body, fixture, 8, [4, 1], level);
    face(&mut body, fixture, level);
    if fixture.level_minor >= 1 {
        body.push(u8::from(fixture.render_mesh));
    }
    anonymous(&body)
}

fn symmetry_record(fixture: Fixture) -> Vec<u8> {
    if fixture.symmetry_type == 0 {
        let mut symmetry = Vec::new();
        symmetry.extend_from_slice(&1_i32.to_le_bytes());
        symmetry.extend_from_slice(&4_i32.to_le_bytes());
        symmetry.push(0);
        anonymous(&symmetry)
    } else {
        rotate_symmetry_with_coordinate(
            fixture.symmetry_type,
            fixture.symmetry_type == 2,
            fixture.symmetry_coordinate_system,
        )
    }
}

fn payload(fixture: Fixture) -> Vec<u8> {
    payload_with(fixture, &symmetry_record(fixture))
}

fn payload_with(fixture: Fixture, symmetry: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    let mut children = Vec::new();
    body.extend_from_slice(&1_i32.to_le_bytes());
    body.extend_from_slice(&fixture.minor.to_le_bytes());
    body.extend_from_slice(
        &u32::try_from(fixture.level_count)
            .expect("level count")
            .to_le_bytes(),
    );
    body.extend_from_slice(&9_u32.to_le_bytes());
    body.extend_from_slice(&9_u32.to_le_bytes());
    body.extend_from_slice(&9_u32.to_le_bytes());
    for value in [0.0_f64, 0.0, 0.0, 1.0, 1.0, 0.0] {
        body.extend_from_slice(&value.to_le_bytes());
    }
    for level_index in 0..fixture.level_count {
        let child = level(fixture, u16::try_from(level_index).expect("level index"));
        children.push(body.len()..body.len() + child.len());
        body.extend(child);
    }
    if fixture.minor >= 1 {
        body.push(0);
        let mut mapping = Vec::new();
        mapping.extend_from_slice(&1_i32.to_le_bytes());
        mapping.extend_from_slice(&0_i32.to_le_bytes());
        mapping.extend([0; 16]);
        mapping.extend_from_slice(&0_i32.to_le_bytes());
        for index in 0..16 {
            mapping.extend_from_slice(&(if index % 5 == 0 { 1.0_f64 } else { 0.0 }).to_le_bytes());
        }
        let child = anonymous(&mapping);
        children.push(body.len()..body.len() + child.len());
        body.extend(child);
    }
    if fixture.minor >= 2 {
        children.push(body.len()..body.len() + symmetry.len());
        body.extend(symmetry);
    }
    if fixture.minor >= 3 {
        body.extend_from_slice(&42_u64.to_le_bytes());
    }
    if fixture.minor >= 4 {
        body.push(0);
        body.extend([0; 16]);
        body.push(0);
        let mut hash = Vec::new();
        hash.extend_from_slice(&1_i32.to_le_bytes());
        hash.extend_from_slice(&1_i32.to_le_bytes());
        hash.push(1);
        let child = anonymous(&hash);
        children.push(body.len()..body.len() + child.len());
        body.extend(child);
    }
    let mut payload = vec![1];
    payload.extend(anonymous_mixed(&body, &children));
    payload
}

pub(crate) fn quad_payload(archive: ArchiveVersion) -> Vec<u8> {
    payload(Fixture {
        archive,
        ..Fixture::default()
    })
}

fn options(writer_version: Option<i64>, scale: MillimeterScale) -> SubdDecodeOptions {
    SubdDecodeOptions {
        writer_version,
        scale,
        id: "rhino:test:subd#0".try_into().expect("valid identity"),
    }
}

fn decode_fixture(
    fixture: Fixture,
    scale: crate::settings::MillimeterScale,
) -> Result<Option<DecodedSubd>, SubdError> {
    let bytes = payload(fixture);
    decode(
        &bytes,
        0..bytes.len(),
        fixture.archive,
        options(None, scale),
    )
}

#[track_caller]
fn decode_surface(fixture: Fixture, scale: MillimeterScale) -> subd::SubdSurface {
    let Some(DecodedSubd { surface, .. }) =
        decode_fixture(fixture, scale).expect("required invariant")
    else {
        panic!("expected surface");
    };
    surface
}

fn proxy_userdata(
    embedded: &[u8],
    fingerprint: MeshProxyFingerprint,
    transform_identity: bool,
) -> (Vec<u8>, ClassUserdata) {
    let mut bytes = Vec::new();
    for index in 0..16 {
        bytes.extend_from_slice(
            &(if transform_identity && index % 5 == 0 {
                1.0_f64
            } else {
                0.0_f64
            })
            .to_le_bytes(),
        );
    }
    let transform_range = 0..bytes.len();
    let mut body = Vec::new();
    body.extend_from_slice(&1_i32.to_le_bytes());
    body.extend_from_slice(&1_i32.to_le_bytes());
    body.push(1);
    let embedded_start = body.len();
    body.extend_from_slice(embedded);
    let embedded_end = body.len();
    body.extend_from_slice(
        &i32::try_from(fingerprint.face_count)
            .expect("proxy face count")
            .to_le_bytes(),
    );
    body.extend_from_slice(
        &i32::try_from(fingerprint.vertex_count)
            .expect("proxy vertex count")
            .to_le_bytes(),
    );
    let mut children = Vec::with_capacity(3);
    if embedded_end - embedded_start > 1 {
        children.push((embedded_start + 1)..embedded_end);
    }
    for digest in [fingerprint.face_sha1, fingerprint.vertex_sha1] {
        let mut hash = Vec::new();
        hash.extend_from_slice(&1_i32.to_le_bytes());
        hash.extend_from_slice(&0_i32.to_le_bytes());
        hash.extend_from_slice(&digest);
        let start = body.len();
        body.extend_from_slice(&anonymous(&hash));
        children.push(start..body.len());
    }
    let payload_start = bytes.len();
    bytes.extend_from_slice(&anonymous_mixed(&body, &children));
    let payload_range = payload_start..bytes.len();
    let descriptor = ClassUserdata {
        range: payload_range.clone(),
        version: (2, 2),
        class_uuid: SUBD_MESH_PROXY_USERDATA,
        item_uuid: SUBD_MESH_PROXY_USERDATA,
        copy_count: 1,
        transform_range,
        application_uuid: None,
        save_context: Some(crate::class_wrapper::UserdataSaveContext {
            last_saved_as_goo: false,
            archive_version: 50,
            writer_version: 202_401_010,
        }),
        payload_range,
    };
    (bytes, descriptor)
}

#[test]
fn mesh_proxy_requires_identity_and_parent_fingerprint() {
    let fingerprint = MeshProxyFingerprint {
        face_count: 4,
        vertex_count: 4,
        face_sha1: [0x11; 20],
        vertex_sha1: [0x22; 20],
    };
    let embedded = payload(Fixture::default());
    let (bytes, descriptor) = proxy_userdata(&embedded, fingerprint, true);
    let mut warnings = crate::loss::Diagnostics::new();
    let decoded = decode_mesh_proxy(
        &bytes,
        &descriptor,
        ArchiveVersion::V5,
        options(None, MillimeterScale::IDENTITY),
        fingerprint,
        &mut warnings,
    )
    .expect("valid proxy framing");
    assert!(matches!(decoded, Some(DecodedSubd { .. })));
    assert!(warnings.is_empty(), "{warnings:?}");

    let mut wrong_hash = fingerprint;
    wrong_hash.face_sha1[0] ^= 1;
    let (bytes, descriptor) = proxy_userdata(&embedded, fingerprint, true);
    let mut warnings = crate::loss::Diagnostics::new();
    assert!(decode_mesh_proxy(
        &bytes,
        &descriptor,
        ArchiveVersion::V5,
        options(None, MillimeterScale::IDENTITY),
        wrong_hash,
        &mut warnings,
    )
    .expect("wrong hash is an admission rejection")
    .is_none());

    let empty_parent = MeshProxyFingerprint {
        face_count: 0,
        vertex_count: 0,
        face_sha1: EMPTY_CONTENT_SHA1,
        vertex_sha1: EMPTY_CONTENT_SHA1,
    };
    let (bytes, descriptor) = proxy_userdata(&embedded, empty_parent, true);
    let mut warnings = crate::loss::Diagnostics::new();
    assert!(decode_mesh_proxy(
        &bytes,
        &descriptor,
        ArchiveVersion::V5,
        options(None, MillimeterScale::IDENTITY),
        empty_parent,
        &mut warnings,
    )
    .expect("empty parent is an admission rejection")
    .is_none());

    let (bytes, descriptor) = proxy_userdata(&embedded, fingerprint, false);
    let mut warnings = crate::loss::Diagnostics::new();
    assert!(decode_mesh_proxy(
        &bytes,
        &descriptor,
        ArchiveVersion::V5,
        options(None, MillimeterScale::IDENTITY),
        fingerprint,
        &mut warnings,
    )
    .expect("nonidentity userdata transform is an admission rejection")
    .is_none());
}

#[test]
fn mesh_proxy_checks_nested_anonymous_checksums() {
    let fingerprint = MeshProxyFingerprint {
        face_count: 4,
        vertex_count: 4,
        face_sha1: [0x11; 20],
        vertex_sha1: [0x22; 20],
    };
    let embedded = payload(Fixture::default());
    let (mut bad_sha1, descriptor) = proxy_userdata(&embedded, fingerprint, true);
    let last_sha1_crc = bad_sha1.len() - 5;
    bad_sha1[last_sha1_crc] ^= 1;
    let mut warnings = crate::loss::Diagnostics::new();
    let _ = decode_mesh_proxy(
        &bad_sha1,
        &descriptor,
        ArchiveVersion::V5,
        options(None, MillimeterScale::IDENTITY),
        fingerprint,
        &mut warnings,
    )
    .expect("bad SHA-1 CRC stays framed");
    assert_eq!(
        warnings
            .iter()
            .filter(|w| w.code == Some(crate::loss::RhinoLossCode::IntegrityFailure))
            .count(),
        1
    );

    let (mut bad_outer, descriptor) = proxy_userdata(&embedded, fingerprint, true);
    let last = bad_outer.len() - 1;
    bad_outer[last] ^= 1;
    let mut warnings = crate::loss::Diagnostics::new();
    let _ = decode_mesh_proxy(
        &bad_outer,
        &descriptor,
        ArchiveVersion::V5,
        options(None, MillimeterScale::IDENTITY),
        fingerprint,
        &mut warnings,
    )
    .expect("bad outer CRC stays framed");
    assert_eq!(
        warnings
            .iter()
            .filter(|w| w.code == Some(crate::loss::RhinoLossCode::IntegrityFailure))
            .count(),
        1
    );
}

#[test]
fn nested_crc_mismatch_warns_without_discarding_subd() {
    let fixture = Fixture::default();
    let mut bytes = payload(fixture);
    let crc = bytes.len() - 1;
    bytes[crc] ^= 1;
    let decoded = decode(
        &bytes,
        0..bytes.len(),
        fixture.archive,
        options(None, MillimeterScale::IDENTITY),
    )
    .expect("recoverable checksum mismatch");
    let Some(DecodedSubd { warnings, .. }) = decoded else {
        panic!("expected surface");
    };
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("SubD anonymous CRC mismatch"));
}

#[test]
fn subd_with_nonfinite_mapping_tag_keeps_cage_and_warns() {
    let fixture = Fixture {
        minor: 1,
        ..Fixture::default()
    };
    let mut bytes = payload(fixture);
    let mut marker = 1_i32.to_le_bytes().to_vec();
    marker.extend(0_i32.to_le_bytes());
    marker.extend([0_u8; 20]);
    marker.extend(1.0_f64.to_le_bytes());
    let pos = bytes
        .windows(marker.len())
        .position(|window| window == marker)
        .expect("mapping tag transform")
        + 28;
    bytes[pos..pos + 8].copy_from_slice(&f64::NAN.to_le_bytes());
    let decoded = decode(
        &bytes,
        0..bytes.len(),
        fixture.archive,
        options(None, MillimeterScale::IDENTITY),
    )
    .expect("bad mapping tag transform must not discard the SubD cage")
    .expect("expected SubD surface");
    assert!(
        !decoded.warnings.is_empty(),
        "expected warning for dropped mapping tag"
    );
}

#[test]
fn subd_level_crc_mismatch_warns_without_refusing_cage() {
    let fixture = Fixture {
        archive: ArchiveVersion::V7,
        minor: 2,
        ..Fixture::default()
    };
    let bytes = payload(fixture);
    // Flip a byte inside the level chunk body after CRC computation so its CRC fails.
    // Find the first 0x4000_8000 chunk after the outer SubDimple header (level 0).
    let mut mutated = bytes.clone();
    let outer = crate::chunks::chunk_at(&bytes, 1, bytes.len(), fixture.archive, false)
        .expect("outer subd chunk");
    let mut r = crate::chunks::BoundedReader::new(&bytes, outer.body().start, outer.body().end)
        .expect("outer reader");
    r.skip(72).expect("SubDimple header before level 0");
    let mut found = None;
    while r.remaining() >= 12 {
        let pos = r.position();
        if let Ok(chunk) = crate::chunks::chunk_at(&bytes, pos, r.end(), fixture.archive, false) {
            if chunk.typecode == 0x4000_8000 {
                let mut inner =
                    crate::chunks::BoundedReader::new(&bytes, chunk.body().start, chunk.body().end)
                        .expect("inner");
                if inner.i32().ok() == Some(1) {
                    found = Some(chunk);
                    break;
                }
            }
            if r.advance_past(&chunk).is_err() {
                break;
            }
        } else {
            break;
        }
    }
    let level = found.expect("level chunk");
    assert!(
        level.body().end < level.next_offset(),
        "expected V7 SubD level chunk to carry a checksum"
    );
    let crc_byte = level.next_offset() - 1;
    mutated[crc_byte] ^= 1;
    let decoded = decode(
        &mutated,
        0..mutated.len(),
        fixture.archive,
        options(None, MillimeterScale::IDENTITY),
    )
    .expect("level CRC mismatch must warn, not refuse")
    .expect("SubD surface");
    assert!(
        decoded
            .warnings
            .iter()
            .any(|w| w.code == Some(crate::loss::RhinoLossCode::IntegrityFailure)),
        "expected IntegrityFailure warning for level CRC mismatch: {:?}",
        decoded.warnings
    );
}

#[test]
fn subd_nonfinite_other_symmetry_keeps_cage_and_warns() {
    for (symmetry_type, len) in [(2_u8, 6_usize), (3, 10), (4, 16)] {
        let mut values = vec![0.0_f64; len];
        values[len - 1] = f64::NAN;
        let decoded = with_symmetry(
            &symmetry_of(symmetry_type, &values),
            MillimeterScale::IDENTITY,
        );
        assert!(
            !decoded.warnings.is_empty(),
            "symmetry type {symmetry_type} with NaN must emit drop warning"
        );
    }
}

#[test]
fn preserves_directed_reversed_face_edge_use() {
    let surface = decode_surface(
        Fixture {
            reversed_edge: true,
            ..Fixture::default()
        },
        crate::settings::MillimeterScale::IDENTITY,
    );
    assert!(
        surface.cage.faces()[0]
            .edge_uses()
            .nth(1)
            .expect("second edge use")
            .reversed
    );
    assert_eq!(
        wire::field::<[u32; 2]>(
            &(wire::field::<Vec<subd::SubdEdge>>(&(surface.cage), "edges")[1]),
            "vertices"
        ),
        [2, 1]
    );
}

#[test]
fn rejects_open_or_repeated_face_rings() {
    let error = decode_fixture(
        Fixture {
            open_ring: true,
            ..Fixture::default()
        },
        crate::settings::MillimeterScale::IDENTITY,
    )
    .expect_err("open face ring");
    assert!(
        matches!(
            error,
            SubdError::Malformed { ref message, .. }
                if message.contains("not endpoint-continuous")
        ),
        "{error:?}"
    );
}

#[test]
fn rejects_pointer_type_null_and_reciprocity_errors() {
    for (fixture, cause) in [
        (
            Fixture {
                bad_pointer_type: true,
                ..Fixture::default()
            },
            "unknown flag bits",
        ),
        (
            Fixture {
                null_endpoint: true,
                ..Fixture::default()
            },
            "null SubD component pointer",
        ),
        (
            Fixture {
                omit_vertex_edge: true,
                ..Fixture::default()
            },
            "not reciprocal",
        ),
    ] {
        let error =
            decode_fixture(fixture, crate::settings::MillimeterScale::IDENTITY).expect_err(cause);
        assert!(
            matches!(
                error,
                SubdError::Malformed { ref message, .. } | SubdError::Unpositioned { ref message }
                    if message.contains(cause)
            ),
            "{cause}: {error:?}"
        );
    }
}

#[test]
fn only_archives_from_version_80_state_edge_sharpness() {
    let Some(DecodedSubd {
        surface, unmapped, ..
    }) = decode_fixture(
        Fixture {
            start_sharpness: 0.25,
            ..Fixture::default()
        },
        crate::settings::MillimeterScale::IDENTITY,
    )
    .expect("required invariant")
    else {
        panic!("expected old surface");
    };
    assert_eq!(
        wire::field::<[f64; 2]>(
            &(wire::field::<Vec<subd::SubdEdge>>(&(surface.cage), "edges")[0]),
            "sharpness"
        ),
        [0.0, 0.0]
    );
    assert_eq!(
        unmapped.into_iter().collect::<Vec<_>>(),
        [super::UnmappedSubdContent::EdgeSharpness]
    );
    let Some(DecodedSubd { surface, .. }) = decode_fixture(
        Fixture {
            archive: ArchiveVersion::V8,
            start_sharpness: 0.25,
            end_sharpness: 0.75,
            ..Fixture::default()
        },
        crate::settings::MillimeterScale::IDENTITY,
    )
    .expect("required invariant") else {
        panic!("expected V8 surface");
    };
    assert_eq!(
        wire::field::<[f64; 2]>(
            &(wire::field::<Vec<subd::SubdEdge>>(&(surface.cage), "edges")[0]),
            "sharpness"
        ),
        [0.25, 0.75]
    );
}

#[test]
fn a_level_ends_with_its_faces_or_with_one_unused_flag() {
    let expected = decode_surface(Fixture::default(), MillimeterScale::IDENTITY);
    for (level_minor, render_mesh) in [(0, false), (1, true)] {
        let fixture = Fixture {
            level_minor,
            render_mesh,
            ..Fixture::default()
        };
        assert_eq!(
            decode_surface(fixture, MillimeterScale::IDENTITY).cage,
            expected.cage,
            "level minor {level_minor}"
        );
    }
}

#[test]
fn coefficients_at_a_corner_are_not_kept_from_writers_before_7_17() {
    let version = |minor: i64| 0x8000_0000 | ((7 * 128 + minor) << 18);
    for (vertex_tag, writer_version, kept) in [
        (3, Some(version(16)), false),
        (3, Some(version(17)), true),
        (2, Some(version(16)), true),
        (3, None, true),
    ] {
        let fixture = Fixture {
            archive: ArchiveVersion::V7,
            vertex_tag,
            ..Fixture::default()
        };
        let bytes = payload(fixture);
        let decoded = decode(
            &bytes,
            0..bytes.len(),
            fixture.archive,
            options(writer_version, MillimeterScale::IDENTITY),
        )
        .expect("the payload decodes")
        .expect("a SubDimple");
        let case = format!("vertex tag {vertex_tag}, writer {writer_version:?}");
        assert!(
            decoded
                .surface
                .cage
                .edges()
                .iter()
                .all(|edge| edge.sector_coefficients().is_some() == kept),
            "{case}"
        );
        let codes = decoded.warnings.iter().map(|loss| loss.code);
        let expected = (!kept).then_some(Some(crate::loss::RhinoLossCode::RedundantFieldRepaired));
        assert!(codes.eq(expected), "{case}: {:?}", decoded.warnings);
    }
}

#[test]
fn scales_control_points_once_without_scaling_edge_metadata() {
    let surface = decode_surface(
        Fixture {
            archive: ArchiveVersion::V8,
            start_sharpness: 0.25,
            end_sharpness: 0.75,
            ..Fixture::default()
        },
        crate::test_support::millimeter_scale(25.4),
    );
    assert_eq!(
        wire::field::<Vec<subd::SubdVertex>>(&(surface.cage), "vertices")[2].point(),
        Point3::new(25.4, 25.4, 0.0)
    );
    assert_eq!(
        wire::field::<[f64; 2]>(
            &(wire::field::<Vec<subd::SubdEdge>>(&(surface.cage), "edges")[0]),
            "sharpness"
        ),
        [0.25, 0.75]
    );
    assert_eq!(
        wire::field::<[f64; 2]>(
            &(wire::field::<Vec<subd::SubdEdge>>(&(surface.cage), "edges")[0]),
            "sector_coefficients"
        ),
        [0.125, 0.875]
    );
}

#[test]
fn rejects_noncontiguous_partitions_and_future_versions() {
    let mut bytes = payload(Fixture::default());
    let subd_chunk_header = 1 + 12;
    let subd_version_and_header = 8 + 4 + 12 + 48;
    let level_chunk_header = 12;
    let level_partition_offset =
        subd_chunk_header + subd_version_and_header + level_chunk_header + 8 + 2 + 3 + 48;
    bytes[level_partition_offset..level_partition_offset + 4].copy_from_slice(&2_u32.to_le_bytes());
    let error = decode(
        &bytes,
        0..bytes.len(),
        ArchiveVersion::V5,
        options(None, MillimeterScale::IDENTITY),
    )
    .expect_err("noncontiguous partitions");
    assert!(
        matches!(
            error,
            SubdError::Malformed { ref message, .. }
                if message.contains("partitions are not contiguous")
        ),
        "{error:?}"
    );

    let mut future = payload(Fixture::default());
    future[(1 + 12)..=16].copy_from_slice(&2_i32.to_le_bytes());
    assert!(matches!(
        decode(
            &future,
            0..future.len(),
            ArchiveVersion::V5,
            options(None, MillimeterScale::IDENTITY),
        ),
        Err(SubdError::UnsupportedVersion { .. })
    ));
}

#[test]
fn subd_decode_commits_association_link_exactness_status_and_report() {
    let archive = ArchiveVersion::V5;
    let uuid = [
        0xd9, 0xa4, 0x9b, 0xf0, 0x5b, 0x45, 0xc3, 0x42, 0xba, 0x3b, 0xe6, 0xcc, 0xac, 0xef, 0x85,
        0x3b,
    ];
    let object = object_record_with_payload(
        archive,
        0x0004_0000,
        uuid,
        &crate::subd::tests::quad_payload(archive),
    );
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &[object]),
        ],
    );
    let mut scan = crate::container::scan_owned(bytes).expect("required invariant");
    set_test_units(&mut scan, 25.4);
    let result = EditableDecodeResult::from(crate::decode::decode_for_test(&scan));
    assert_eq!(result.ir().geometry.subds.len(), 1);
    let subd = &result.ir().geometry.subds[0];
    assert!(subd.source_object.is_some());
    assert_eq!(
        wire::field::<Vec<subd::SubdVertex>>(&(subd.cage), "vertices")[2]
            .point()
            .x,
        25.4
    );
    let [body] = result.ir().geometry.bodies.as_slice() else {
        panic!("one cage body: {:#?}", result.ir().geometry.bodies);
    };
    let [shell] = result.ir().geometry.shells.as_slice() else {
        panic!("one cage shell: {:#?}", result.ir().geometry.shells);
    };
    assert_eq!(shell.subds().collect::<Vec<_>>(), [&subd.id]);
    assert_eq!(result.ir().geometry.regions[0].body, body.id);
    assert_eq!(
        result
            .source_fidelity()
            .annotations
            .exactness()
            .get(subd.id.as_str()),
        None
    );
    assert_eq!(
        result
            .ir()
            .native_unknowns("rhino")
            .expect("required invariant")[0]
            .links
            .iter()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .collect::<Vec<_>>(),
        vec![body.id.to_string()]
    );
    assert!(result.report().geometry_transferred());
    assert!(result.report().losses.iter().any(|loss| loss.code
        == crate::loss::RhinoLossCode::ObjectRecordCensus.kind()
        && loss.message.contains("decoded 1/1 Rhino object records")));
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn the_plane_of_a_subd_symmetry_is_derived() {
    let archive = ArchiveVersion::V7;
    let fixture = Fixture {
        archive,
        minor: 2,
        ..Fixture::default()
    };
    let uuid = [
        0xd9, 0xa4, 0x9b, 0xf0, 0x5b, 0x45, 0xc3, 0x42, 0xba, 0x3b, 0xe6, 0xcc, 0xac, 0xef, 0x85,
        0x3b,
    ];
    let payload = payload_with(fixture, &symmetry_of(1, &[0.0, 0.0, 2.0, -6.0]));
    let object = object_record_with_payload(archive, 0x0004_0000, uuid, &payload);
    let bytes = minimal_document(
        "70",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &[object]),
        ],
    );
    let mut scan = crate::container::scan_owned(bytes).expect("required invariant");
    set_test_units(&mut scan, 1.0);
    let result = EditableDecodeResult::from(crate::decode::decode_for_test(&scan));
    let subd = &result.ir().geometry.subds[0];
    assert_eq!(subd.cage.symmetries().len(), 1);
    let note = &result.source_fidelity().annotations.exactness()[subd.id.as_str()];
    assert_eq!(note.entity(), cadmpeg_ir::Exactness::ByteExact);
    let fields = note
        .fields()
        .iter()
        .map(|(field, exactness)| (field.as_str(), *exactness))
        .collect::<Vec<_>>();
    assert_eq!(
        fields,
        [("cage.symmetries.0.plane", cadmpeg_ir::Exactness::Derived)]
    );
}

#[test]
fn unknown_subd_symmetry_type_preserves_surface_and_native_source_bytes() {
    let archive = ArchiveVersion::V5;
    let uuid = [
        0xd9, 0xa4, 0x9b, 0xf0, 0x5b, 0x45, 0xc3, 0x42, 0xba, 0x3b, 0xe6, 0xcc, 0xac, 0xef, 0x85,
        0x3b,
    ];
    let payload = payload(Fixture {
        minor: 2,
        symmetry_type: 6,
        ..Fixture::default()
    });
    let object = object_record_with_payload(archive, 0x0004_0000, uuid, &payload);
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &[object]),
        ],
    );
    let mut scan = crate::container::scan_owned(bytes).expect("required invariant");
    set_test_units(&mut scan, 1.0);
    let result = EditableDecodeResult::from(crate::decode::decode_for_test(&scan));
    assert_eq!(result.ir().geometry.subds.len(), 1);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == crate::loss::RhinoLossCode::EnumerationValueDegraded.kind()
            && loss.message.contains("symmetry type 6")
    }));
    let retained = result
        .source_fidelity()
        .retained_records()
        .iter()
        .find(|(id, _)| id.as_str().starts_with("rhino:object:record#"))
        .map(|(_, record)| record)
        .expect("SubD source record is retained");
    assert!(retained
        .data()
        .is_some_and(|data| data.windows(payload.len()).any(|window| window == payload)));
}

#[test]
fn malformed_subd_is_atomic_and_later_object_recovers() {
    let archive = ArchiveVersion::V5;
    let uuid = [
        0xd9, 0xa4, 0x9b, 0xf0, 0x5b, 0x45, 0xc3, 0x42, 0xba, 0x3b, 0xe6, 0xcc, 0xac, 0xef, 0x85,
        0x3b,
    ];
    let malformed = object_record_with_payload(archive, 0x0004_0000, uuid, &[2]);
    let empty = object_record_with_payload(archive, 0x0004_0000, uuid, &[0]);
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &[malformed, empty]),
        ],
    );
    let mut scan = crate::container::scan_owned(bytes).expect("required invariant");
    set_test_units(&mut scan, 1.0);
    let result = crate::decode::decode_for_test(&scan);
    assert!(result.ir().geometry.subds.is_empty());
    assert_eq!(
        result
            .ir()
            .native_unknowns("rhino")
            .expect("required invariant")
            .iter()
            .filter(|record| record.id.as_str().starts_with("rhino:object:record#"))
            .count(),
        2
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.severity == Severity::Error));
    assert!(result.report().losses.iter().any(|loss| loss.code
        == crate::loss::RhinoLossCode::ObjectRecordCensus.kind()
        && loss.message.contains("decoded 1/2 Rhino object records")));
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

/// A framing refusal that names a form without a reading, or a decoder
/// bound, stays undecoded inside a `SubD` payload; a scaled overflow is one.
#[test]
fn an_undecoded_framing_refusal_stays_undecoded() {
    use crate::wire::DecoderBound;
    for framing in [
        FramingError::unsupported(7, "payload version is unsupported"),
        FramingError::structural(7, "scaled SubD vertex is invalid").decoder_bound(),
    ] {
        let expected = framing.to_string();
        let error = SubdError::from(framing);
        assert!(
            matches!(error, SubdError::Undecoded { ref message } if *message == expected),
            "{error}"
        );
    }
    assert!(matches!(
        SubdError::Malformed {
            offset: 7,
            message: "scaled SubD vertex is invalid".to_owned(),
        }
        .decoder_bound(),
        SubdError::Undecoded { ref message } if message == "scaled SubD vertex is invalid at byte 7"
    ));
}

fn symmetry_of(symmetry_type: u8, values: &[f64]) -> Vec<u8> {
    let mut transform = 1_i32.to_le_bytes().to_vec();
    transform.extend(3_i32.to_le_bytes());
    for value in values {
        transform.extend(value.to_le_bytes());
    }
    let mut body = 1_i32.to_le_bytes().to_vec();
    body.extend(2_i32.to_le_bytes());
    body.push(symmetry_type);
    body.extend(2_u32.to_le_bytes());
    body.extend(1_u32.to_le_bytes());
    body.extend([0_u8; 16]);
    body.extend(anonymous(&transform));
    body.push(1);
    anonymous(&body)
}

fn with_symmetry(symmetry: &[u8], scale: MillimeterScale) -> DecodedSubd {
    let fixture = Fixture {
        archive: ArchiveVersion::V7,
        minor: 2,
        ..Fixture::default()
    };
    let bytes = payload_with(fixture, symmetry);
    decode(
        &bytes,
        0..bytes.len(),
        fixture.archive,
        options(None, scale),
    )
    .expect("the payload decodes")
    .expect("a SubDimple")
}

#[test]
fn a_reflection_is_the_symmetry_of_the_cage() {
    let scale = crate::test_support::millimeter_scale(10.0);
    let decoded = with_symmetry(&symmetry_of(1, &[0.0, 0.0, 2.0, -6.0]), scale);
    let [symmetry] = decoded.surface.cage.symmetries() else {
        panic!("one symmetry");
    };
    assert_eq!(*symmetry.kind(), subd::SubdSymmetryKind::Correspondence {});
    let plane = &symmetry.plane;
    assert_eq!(plane.origin().get(), Point3::new(0.0, 0.0, 30.0));
    assert_eq!(
        plane
            .first_axis()
            .as_raw()
            .cross(*plane.second_axis().as_raw()),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0)
    );
    assert!(decoded.unmapped.is_empty());
}

#[test]
fn a_symmetry_the_cage_cannot_hold_is_named() {
    let rotation = [0.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    for symmetry in [
        symmetry_of(1, &[0.0, 0.0, 0.0, 1.0]),
        symmetry_of(113, &rotation),
    ] {
        let decoded = with_symmetry(&symmetry, MillimeterScale::IDENTITY);
        assert!(decoded.surface.cage.symmetries().is_empty());
        assert_eq!(
            decoded.unmapped.into_iter().collect::<Vec<_>>(),
            [super::UnmappedSubdContent::Symmetry]
        );
    }
}

#[test]
fn a_placement_moves_a_symmetry_plane_or_drops_it() {
    use cadmpeg_ir::transform::Transform;
    let decoded = with_symmetry(
        &symmetry_of(1, &[1.0, 0.0, 0.0, -2.0]),
        MillimeterScale::IDENTITY,
    );
    let cage = &decoded.surface.cage;
    let turned = Transform::affine([
        [0.0, -2.0, 0.0, 0.0],
        [2.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 2.0, 0.0],
    ])
    .expect("a similarity");
    let placed = super::placed(cage, turned).expect("a cage");
    let plane = &placed.symmetries()[0].plane;
    assert_eq!(plane.origin().get(), Point3::new(0.0, 5.0, 0.0));
    let normal = plane
        .first_axis()
        .as_raw()
        .cross(*plane.second_axis().as_raw());
    assert_eq!(normal, cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0));
    let sheared = Transform::affine([
        [1.0, 0.5, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("a shear");
    assert!(super::placed(cage, sheared)
        .expect("a cage")
        .symmetries()
        .is_empty());
}

#[test]
fn stored_caches_are_not_content_and_refined_levels_are() {
    let caches = Fixture {
        archive: ArchiveVersion::V8,
        minor: 4,
        render_mesh: true,
        saved_limit_points: true,
        ..Fixture::default()
    };
    let decoded = decode_fixture(caches, MillimeterScale::IDENTITY)
        .expect("the payload decodes")
        .expect("a SubDimple");
    assert!(decoded.unmapped.is_empty(), "{:?}", decoded.unmapped);
    let refined = Fixture {
        level_count: 2,
        ..caches
    };
    let decoded = decode_fixture(refined, MillimeterScale::IDENTITY)
        .expect("the payload decodes")
        .expect("a SubDimple");
    assert_eq!(
        decoded.unmapped.into_iter().collect::<Vec<_>>(),
        [super::UnmappedSubdContent::RefinedLevels]
    );
}

#[test]
fn each_authored_addition_of_a_face_is_named() {
    use super::UnmappedSubdContent as Content;
    let archive = ArchiveVersion::V7;
    let doubles = |count: u8| {
        (0..count)
            .flat_map(|value| f64::from(value).to_le_bytes())
            .collect::<Vec<_>>()
    };
    let mut packing = vec![34, 0, 0];
    packing.extend(doubles(4));
    let points = [&[4, 0, 0, 0, 0, 96][..], &doubles(12)].concat();
    let word = vec![4, 1, 0, 0, 0];
    let additions = [
        (0, word.clone(), Content::ComponentGroups),
        (1, packing, Content::FacePacking),
        (2, word.clone(), Content::FaceMaterialChannels),
        (3, word.clone(), Content::FaceColors),
        (4, word, Content::FacePacking),
        (5, points, Content::TexturePoints),
    ];
    for (slot, addition, content) in additions {
        let mut bytes = Vec::new();
        bytes.extend(9_u32.to_le_bytes());
        bytes.extend(109_u32.to_le_bytes());
        bytes.extend(0_u16.to_le_bytes());
        bytes.push(0);
        if slot == 0 {
            bytes.extend(&addition);
        } else {
            bytes.push(0);
        }
        bytes.extend([0, 255]);
        bytes.extend(9_u32.to_le_bytes());
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(4_u16.to_le_bytes());
        bytes.extend(4_u16.to_le_bytes());
        for edge in 5..9 {
            pointer(&mut bytes, edge, 0);
        }
        for at in 1..6 {
            if at == slot {
                bytes.extend(&addition);
            } else {
                bytes.push(0);
            }
        }
        bytes.push(255);
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("a range");
        let mut unmapped = std::collections::BTreeSet::new();
        super::read_face(&mut reader, archive, 9, 0, &mut unmapped).expect("the face reads");
        assert_eq!(reader.remaining(), 0);
        assert_eq!(unmapped.into_iter().collect::<Vec<_>>(), [content]);
    }
}

#[test]
fn each_kind_of_unheld_content_has_its_own_loss() {
    let archive = ArchiveVersion::V5;
    let record = |fixture: Fixture| {
        object_record_with_payload(
            archive,
            0x0004_0000,
            super::ON_SUBD.to_wire(),
            &payload(fixture),
        )
    };
    let rotated = Fixture {
        minor: 2,
        symmetry_type: 2,
        ..Fixture::default()
    };
    let refined = Fixture {
        level_count: 2,
        ..rotated
    };
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(
                archive,
                0x1000_0013,
                &[record(rotated), record(refined), record(Fixture::default())],
            ),
        ],
    );
    let mut scan = crate::container::scan_owned(bytes).expect("required invariant");
    set_test_units(&mut scan, 1.0);
    let result = crate::decode::decode_for_test(&scan);
    assert_eq!(result.ir().geometry.subds.len(), 3);
    assert_eq!(
        cadmpeg_test_support::losses::charged_kind(
            &result.report().losses,
            &crate::loss::RhinoLossCode::ObjectDecodeDiagnostic.kind()
        ),
        [
            "SubD with a symmetry other than a reflection in a plane: 2 decode warnings; \
             first: the neutral cage does not hold it",
            "SubD with subdivision levels above the control cage: the neutral cage does not \
             hold it",
        ]
    );
}
