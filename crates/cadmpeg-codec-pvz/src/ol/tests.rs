// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::unknown::part::{record_undecoded_kind, GivenUpPart};

use super::{decode, stored_exact_streams, stream_part, MemberGeometry, PackageResidue};
use crate::layout::token::{
    EDGE_TESS_INDEX_TABLE, STREAM_ATTRIBUTES, STREAM_EDGE_TESSELLATION, STREAM_EXACT_F64,
    STREAM_SURFACE_TESSELLATION, TESS_PATCH_HEADER, TESS_VERTEX_BLOCK,
};
use crate::loss::PvzLossCode;
use crate::test_support::ol::{
    appearance_reference, appearance_values, edge_header, member, patch_header, primitive,
    stream_index, tlv, vertex_block,
};
use crate::test_support::{bracket_member, plate_member, with_expansion_limit, EXPANSION_LIMIT};

const RED: [f32; 14] = [
    1.0, 0.0, 0.0, 0.8, 0.0, 0.0, 0.5, 0.5, 0.5, 32.0, 0.0, 0.0, 0.0, 1.0,
];
const SQUARE: [[f32; 3]; 4] = [
    [0.0, 0.0, 0.0],
    [1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [1.0, 1.0, 0.0],
];

fn geometry(bytes: &[u8]) -> Result<MemberGeometry, CodecError> {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    decode(&ctx, "member.ol", View::over_retained(bytes))
}

fn losses(geometry: &MemberGeometry) -> Vec<cadmpeg_ir::report::loss::LossKind> {
    let mut residue = PackageResidue::default();
    residue.absorb("member.ol", &geometry.residue).unwrap();
    residue
        .losses()
        .into_iter()
        .chain(geometry.given_up.iter().map(GivenUpPart::loss))
        .map(|loss| loss.code)
        .collect()
}

fn surface_member(attributes: &[Vec<u8>], records: &[Vec<u8>]) -> Vec<u8> {
    let mut attribute_stream = stream_index(STREAM_ATTRIBUTES);
    attribute_stream.extend(attributes.concat());
    let mut surface = stream_index(STREAM_SURFACE_TESSELLATION);
    surface.extend(records.concat());
    member(
        "DIV-OL08BL",
        false,
        &[
            (STREAM_ATTRIBUTES, attribute_stream),
            (STREAM_SURFACE_TESSELLATION, surface),
        ],
    )
}

#[test]
fn the_exact_stream_is_expanded_on_request() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let plate = plate_member();
    let streams = stored_exact_streams(&ctx, View::over_retained(&plate)).unwrap();
    let [exact] = streams.as_slice() else {
        panic!("the plate member carries one exact-geometry stream");
    };
    assert_eq!(exact.stream_id, STREAM_EXACT_F64);
    assert_eq!(
        cadmpeg_container::compression::inflate_gzip_member(&ctx, exact.stored)
            .unwrap()
            .window(),
        stream_index(STREAM_EXACT_F64)
    );

    let bracket = bracket_member();
    assert!(stored_exact_streams(&ctx, View::over_retained(&bracket))
        .unwrap()
        .is_empty());

    let two = member(
        "DIV-OL08BL",
        false,
        &[
            (0x0100_0003, stream_index(0x0100_0003)),
            (STREAM_EXACT_F64, stream_index(STREAM_EXACT_F64)),
        ],
    );
    let ids = stored_exact_streams(&ctx, View::over_retained(&two))
        .unwrap()
        .iter()
        .map(|exact| exact.stream_id)
        .collect::<Vec<_>>();
    assert_eq!(ids, [0x0100_0003, STREAM_EXACT_F64]);
}

#[test]
fn a_patch_takes_the_appearance_its_table_entry_defines() {
    let bytes = surface_member(
        &[
            appearance_values(RED),
            tlv(6, b"\x0a\0\0\0plain.png\0\0\0\0\0\0\0\0\x01\x01"),
            appearance_reference("red", 7),
            appearance_reference("red again", 7),
            appearance_reference("undefined", 9),
        ],
        &[
            patch_header(1, 0),
            vertex_block(&SQUARE, None),
            primitive(0x1b, &[0, 1, 2]),
            patch_header(2, 1),
            vertex_block(&SQUARE, None),
            primitive(0x1b, &[1, 3, 2]),
        ],
    );
    let geometry = geometry(&bytes).unwrap();
    let defined = &geometry.appearances.defined[&7];
    assert_eq!(defined.name, "red");
    assert_eq!(defined.values.base, [1.0, 0.0, 0.0]);
    assert_eq!(defined.values.shininess, 32.0);
    assert_eq!(defined.values.opacity, 1.0);
    let meshes: Vec<_> = geometry
        .meshes
        .iter()
        .map(|mesh| (mesh.appearance, mesh.triangles.clone()))
        .collect();
    assert_eq!(
        meshes,
        [(Some(7), vec![[0, 1, 2]]), (None, vec![[1, 3, 2]])]
    );
    assert!(losses(&geometry).contains(&PvzLossCode::AttributeAppearanceUnresolved.kind()));
}

#[test]
fn an_appearance_reference_that_does_not_read_costs_its_own_entry_only() {
    // The name length 200 is past the end of the record.
    let short = tlv(7, &[200, 0, 0, 0, b'x']);
    // One tail byte is missing.
    let long = appearance_reference("cut", 8);
    let payload = crate::tlv::next(&mut cadmpeg_core::decode::View::over_retained(&long))
        .unwrap()
        .unwrap()
        .payload;
    let cut = tlv(7, &payload.window()[..payload.window().len() - 1]);
    for bad in [short, cut] {
        let bytes = surface_member(
            &[
                appearance_values(RED),
                appearance_reference("red", 7),
                appearance_values(RED),
                bad,
                appearance_values(RED),
                appearance_reference("late", 9),
            ],
            &[
                patch_header(0, 0),
                vertex_block(&SQUARE, None),
                primitive(0x1b, &[0, 1, 2]),
                patch_header(1, 1),
                vertex_block(&SQUARE, None),
                primitive(0x1b, &[1, 3, 2]),
                patch_header(2, 2),
                vertex_block(&SQUARE, None),
                primitive(0x1b, &[0, 1, 3]),
            ],
        );
        let geometry = geometry(&bytes).unwrap();
        assert!(geometry.given_up.is_empty());
        // The entry after the unread record keeps its table index.
        let meshes: Vec<_> = geometry
            .meshes
            .iter()
            .map(|mesh| (mesh.appearance, mesh.triangles.len()))
            .collect();
        for appearance in [Some(7), None, Some(9)] {
            assert!(meshes.contains(&(appearance, 1)), "{meshes:?}");
        }
        let [unread] = geometry.residue.unread_references.as_slice() else {
            panic!("one unread reference: {:?}", geometry.residue);
        };
        assert_eq!(unread.entry, 1);
        let codes = losses(&geometry);
        assert!(codes.contains(&cadmpeg_ir::unknown::part::record_unreadable_kind()));
        assert!(codes.contains(&PvzLossCode::AttributeAppearanceUnresolved.kind()));
    }
}

#[test]
fn fans_strips_and_lists_expand_to_triangles() {
    let bytes = surface_member(
        &[],
        &[
            patch_header(0xffff_ffff, 0),
            vertex_block(&SQUARE, None),
            primitive(0x19, &[0, 1, 3, 2]),
            primitive(0x1a, &[0, 1, 2, 3]),
            primitive(0x1b, &[3, 2, 1]),
            tlv(0, &[]),
        ],
    );
    let geometry = geometry(&bytes).unwrap();
    assert_eq!(geometry.meshes.len(), 1);
    let mesh = &geometry.meshes[0];
    assert_eq!(
        mesh.triangles,
        [[0, 1, 3], [0, 3, 2], [0, 1, 2], [2, 1, 3], [3, 2, 1]]
    );
    assert_eq!(mesh.patches, [(0, vec![0, 1, 2, 3, 4])]);
    assert_eq!(mesh.positions, SQUARE);
    assert!(mesh.normals.is_none());
}

#[test]
fn layouts_with_normals_form_their_own_mesh_and_texture_coordinates_are_counted() {
    let mut textured = vec![5_u8];
    textured.extend(1_u32.to_le_bytes());
    for value in [0.5_f32, 0.5, 0.5, 0.0, 0.0, 1.0, 0.25, 0.75] {
        textured.extend(value.to_le_bytes());
    }
    let bytes = surface_member(
        &[],
        &[
            patch_header(0xffff_ffff, 0),
            vertex_block(&SQUARE, Some(&[[0.0, 0.0, 1.0]; 4])),
            primitive(0x1b, &[0, 1, 2]),
            vertex_block(&SQUARE[..3], None),
            primitive(0x1b, &[0, 1, 2]),
            patch_header(0xffff_ffff, 1),
            tlv(0x0100_0016, &textured),
            primitive(0x1b, &[0, 0, 0]),
            tlv(0x0100_000b, &[]),
        ],
    );
    let geometry = geometry(&bytes).unwrap();
    let shapes: Vec<_> = geometry
        .meshes
        .iter()
        .map(|mesh| {
            (
                mesh.positions.len(),
                mesh.normals.as_ref().map(Vec::len),
                mesh.patches.clone(),
            )
        })
        .collect();
    assert_eq!(
        shapes,
        [
            (5, Some(5), vec![(0, vec![0]), (1, vec![1])]),
            (3, None, vec![(0, vec![0])]),
        ]
    );
    assert_eq!(geometry.meshes[0].triangles[1], [4, 4, 4]);
    assert_eq!(
        losses(&geometry),
        [
            PvzLossCode::TessellationRecordsUndecoded.kind(),
            PvzLossCode::TessellationPatchFields.kind(),
            PvzLossCode::TessellationTextureCoordinates.kind(),
        ]
    );
}

#[test]
fn a_malformed_surface_stream_is_reported_and_the_member_survives() {
    for records in [
        vec![vertex_block(&SQUARE, None)],
        vec![patch_header(0xffff_ffff, 0), primitive(0x1b, &[0, 1, 2])],
        vec![
            patch_header(0xffff_ffff, 0),
            vertex_block(&SQUARE, None),
            primitive(0x1b, &[0, 1, 4]),
        ],
        vec![
            patch_header(0xffff_ffff, 0),
            vertex_block(&SQUARE, None),
            primitive(0x1b, &[0, 1]),
        ],
        vec![tlv(0x0100_000d, &[0; 12])],
        vec![
            patch_header(0xffff_ffff, 0),
            tlv(TESS_VERTEX_BLOCK, &[0, 0xff, 0xff, 0xff, 0xff]),
        ],
        vec![tlv(
            TESS_PATCH_HEADER,
            &[&[0xff; 4][..], &[0; 5], &[0xff; 4]].concat(),
        )],
    ] {
        let geometry = geometry(&surface_member(&[], &records)).unwrap();
        assert!(geometry.meshes.is_empty());
        assert_eq!(
            losses(&geometry),
            [cadmpeg_ir::unknown::part::record_unreadable_kind()]
        );
    }
}

#[test]
fn a_stream_past_the_expansion_limit_costs_that_stream_only() {
    let bytes = surface_member(
        &[],
        &[
            patch_header(0xffff_ffff, 0),
            vertex_block(&SQUARE, None),
            primitive(0x1b, &[0, 1, 2]),
        ],
    );
    // The attribute stream holds its stream index record and nothing else.
    let attributes = stream_index(STREAM_ATTRIBUTES).len();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = u64::try_from(attributes).unwrap();
    let (ctx, root) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let geometry = decode(&ctx, "part.ol", root).unwrap();
    assert!(geometry.meshes.is_empty());
    assert_eq!(
        losses(&geometry),
        [cadmpeg_ir::unknown::part::record_undecoded_kind()]
    );
    ctx.finish_session().unwrap();
}

#[test]
fn a_vertex_layout_bit_outside_the_defined_bits_is_charged_as_undecoded() {
    let records = [
        patch_header(0xffff_ffff, 0),
        tlv(0x0100_0016, &[2, 0, 0, 0, 0]),
    ];
    let geometry = geometry(&surface_member(&[], &records)).unwrap();
    assert!(geometry.meshes.is_empty());
    assert_eq!(
        losses(&geometry),
        [cadmpeg_ir::unknown::part::record_undecoded_kind()]
    );
}

#[test]
fn edge_groups_are_decoded_and_reported() {
    let plate = geometry(&plate_member()).unwrap();
    assert!(plate.has_exact);
    assert_eq!(plate.residue.edge_index_tables, 1);
    assert!(losses(&plate).contains(&PvzLossCode::TessellationEdgesNotTransferred.kind()));

    let mut edges = stream_index(STREAM_EDGE_TESSELLATION);
    edges.extend(edge_header(3));
    edges.extend(vertex_block(&SQUARE[..2], None));
    edges.extend(primitive(0x1d, &[0, 1, 1]));
    let odd = member(
        "DIV-OL08BL",
        false,
        &[
            (STREAM_ATTRIBUTES, stream_index(STREAM_ATTRIBUTES)),
            (STREAM_EDGE_TESSELLATION, edges),
        ],
    );
    assert_eq!(
        losses(&geometry(&odd).unwrap()),
        [cadmpeg_ir::unknown::part::record_unreadable_kind()]
    );
}

#[test]
fn unknown_records_and_streams_are_counted() {
    let geometry = geometry(&bracket_member()).unwrap();
    assert_eq!(geometry.meshes.len(), 1);
    assert_eq!(
        losses(&geometry),
        [
            PvzLossCode::AttributeRecordsUndecoded.kind(),
            PvzLossCode::GeometryPreambleUndecoded.kind(),
            PvzLossCode::AttributeAppearanceTail.kind(),
            PvzLossCode::TessellationPatchFields.kind(),
        ]
    );
    let other = member(
        "DIV-OL08BL",
        false,
        &[
            (STREAM_ATTRIBUTES, stream_index(STREAM_ATTRIBUTES)),
            (0x0100_0009, vec![1]),
        ],
    );
    assert_eq!(
        losses(&self::geometry(&other).unwrap()),
        [PvzLossCode::GeometryStreamUndecoded.kind()]
    );
}

#[test]
fn a_line_group_in_the_surface_stream_is_counted_not_triangulated() {
    let bytes = surface_member(
        &[],
        &[
            edge_header(0),
            vertex_block(&SQUARE[..2], None),
            primitive(0x1d, &[0, 1]),
            patch_header(0xffff_ffff, 0),
            vertex_block(&SQUARE, None),
            primitive(0x1b, &[0, 1, 2]),
        ],
    );
    let geometry = geometry(&bytes).unwrap();
    assert_eq!(geometry.meshes.len(), 1);
    assert_eq!(geometry.meshes[0].triangles, [[0, 1, 2]]);
    assert_eq!(
        geometry.residue.surface_records.0.values().sum::<usize>(),
        3
    );
    assert_eq!(
        losses(&geometry),
        [
            PvzLossCode::TessellationRecordsUndecoded.kind(),
            PvzLossCode::TessellationPatchFields.kind(),
        ]
    );
}

#[test]
fn an_edge_stream_past_the_expansion_limit_costs_only_itself() {
    let mut edges = stream_index(STREAM_EDGE_TESSELLATION);
    edges.extend(primitive(EDGE_TESS_INDEX_TABLE, &vec![0; EXPANSION_LIMIT]));
    let mut surface = stream_index(STREAM_SURFACE_TESSELLATION);
    surface.extend(patch_header(0xffff_ffff, 0));
    surface.extend(vertex_block(&SQUARE, None));
    surface.extend(primitive(0x1b, &[0, 1, 2]));
    let bytes = member(
        "DIV-OL08BL",
        false,
        &[
            (STREAM_ATTRIBUTES, stream_index(STREAM_ATTRIBUTES)),
            (STREAM_SURFACE_TESSELLATION, surface),
            (STREAM_EDGE_TESSELLATION, edges),
        ],
    );
    let geometry =
        with_expansion_limit(|ctx| decode(ctx, "member.ol", View::over_retained(&bytes))).unwrap();
    assert_eq!(geometry.meshes.len(), 1);
    let [edges] = geometry.given_up.as_slice() else {
        panic!("one stream is given up: {:?}", geometry.given_up);
    };
    assert_eq!(edges.loss().code, record_undecoded_kind());
}

fn raw_patch_header(appearance: u32, face_ref: u32, flag: u8, refs: &[u32]) -> Vec<u8> {
    let mut payload = appearance.to_le_bytes().to_vec();
    payload.extend(face_ref.to_le_bytes());
    payload.push(flag);
    payload.extend(u32::try_from(refs.len()).unwrap().to_le_bytes());
    for value in refs {
        payload.extend(value.to_le_bytes());
    }
    tlv(TESS_PATCH_HEADER, &payload)
}

#[test]
fn patch_headers_report_fields_only_when_present() {
    let absent = surface_member(
        &[],
        &[
            raw_patch_header(0xffff_ffff, 0xffff_ffff, 0, &[]),
            vertex_block(&SQUARE, None),
            primitive(0x1b, &[0, 1, 2]),
        ],
    );
    let decoded = geometry(&absent).unwrap();
    assert_eq!(decoded.meshes.len(), 1);
    assert!(losses(&decoded).is_empty());

    for header in [
        raw_patch_header(0xffff_ffff, 0, 0, &[]),
        raw_patch_header(0xffff_ffff, 0xffff_ffff, 1, &[]),
        raw_patch_header(0xffff_ffff, 0xffff_ffff, 0, &[0]),
    ] {
        let bytes = surface_member(
            &[],
            &[
                header,
                vertex_block(&SQUARE, None),
                primitive(0x1b, &[0, 1, 2]),
            ],
        );
        let decoded = geometry(&bytes).unwrap();
        assert_eq!(
            losses(&decoded),
            [PvzLossCode::TessellationPatchFields.kind()]
        );
    }
}

fn patch_data_record(len: usize, value: f32) -> Vec<u8> {
    let mut payload = vec![0_u8; len];
    payload[4..8].copy_from_slice(&value.to_le_bytes());
    tlv(0x0100_0017, &payload)
}

fn patch_index_record(first: u32, ordinal: u32, tail: [u8; 3]) -> Vec<u8> {
    let mut payload = first.to_le_bytes().to_vec();
    payload.extend(ordinal.to_le_bytes());
    payload.extend(tail);
    tlv(0x0100_0018, &payload)
}

#[test]
fn shaded_patch_scope_records_are_validated_and_stay_reported() {
    let bytes = surface_member(
        &[],
        &[
            tlv(0x0100_000b, &[]),
            tlv(0x0100_000c, &[1, 0, 0, 0, 0, 0, 0, 0]),
            raw_patch_header(0xffff_ffff, 0xffff_ffff, 0, &[]),
            vertex_block(&SQUARE, None),
            patch_data_record(10, -1.0),
            patch_index_record(0, 0, [0, 0, 1]),
            primitive(0x1b, &[0, 1, 2]),
            tlv(0, &[]),
            tlv(0, &[]),
            tlv(0, &[]),
            tlv(0, &[]),
            raw_patch_header(0xffff_ffff, 0xffff_ffff, 0, &[]),
            vertex_block(&SQUARE, None),
            patch_data_record(22, 0.5),
            patch_index_record(0, 1, [0, 0, 1]),
            primitive(0x1b, &[1, 3, 2]),
            tlv(0, &[]),
            tlv(0, &[]),
            tlv(0, &[]),
            tlv(0, &[]),
            tlv(0, &[]),
            tlv(0, &[]),
            tlv(0, &[]),
        ],
    );
    let decoded = geometry(&bytes).unwrap();
    assert_eq!(decoded.meshes.len(), 1);
    assert_eq!(decoded.meshes[0].triangles, [[0, 1, 2], [5, 7, 6]]);
    let scope = decoded.residue.surface_scope;
    assert_eq!(scope.stream_scopes, 1);
    assert_eq!(scope.group_scopes, 1);
    assert_eq!(scope.patch_data, 2);
    assert_eq!(scope.patch_indices, 2);
    assert_eq!(scope.patch_ordinal_matches, 2);
    assert_eq!(scope.scopes_balanced, Some(true));
    assert_eq!(
        losses(&decoded),
        [PvzLossCode::TessellationRecordsUndecoded.kind()]
    );
    let mut residue = PackageResidue::default();
    residue.absorb("member.ol", &decoded.residue).unwrap();
    let message = &residue.losses()[0].message;
    assert!(
        message.contains("6 §6.5 scope records decoded")
            && message.contains("0x1000018 x2 (2 matching patch ordinals)")
            && message.contains("scopes balanced"),
        "{message}"
    );
}

#[test]
fn alternate_and_malformed_scope_records_do_not_drop_geometry() {
    let alternate = surface_member(
        &[],
        &[
            tlv(0x0100_000b, &[]),
            tlv(0x0100_000c, &[1, 0, 0, 0]),
            raw_patch_header(0xffff_ffff, 0xffff_ffff, 0, &[]),
            vertex_block(&SQUARE, None),
            patch_data_record(10, -1.0),
            patch_index_record(0, 7, [0, 0, 1]),
            primitive(0x1b, &[0, 1, 2]),
            tlv(0, &[]),
            tlv(0, &[]),
            tlv(0, &[]),
            tlv(0, &[]),
            tlv(0, &[]),
            tlv(0, &[]),
            tlv(0, &[]),
        ],
    );
    let decoded = geometry(&alternate).unwrap();
    assert_eq!(decoded.meshes[0].triangles, [[0, 1, 2]]);
    let scope = decoded.residue.surface_scope;
    assert_eq!(scope.group_scopes, 1);
    assert_eq!(scope.patch_indices, 1);
    assert_eq!(scope.patch_ordinal_matches, 0);
    assert_eq!(scope.scopes_balanced, Some(true));

    let bad = surface_member(
        &[],
        &[
            tlv(0x0100_000b, &[1]),
            tlv(0x0100_000c, &[1, 2, 3]),
            raw_patch_header(0xffff_ffff, 0xffff_ffff, 0, &[]),
            vertex_block(&SQUARE, None),
            patch_data_record(10, f32::NAN),
            tlv(0x0100_0018, &[0; 10]),
            primitive(0x1b, &[0, 1, 2]),
        ],
    );
    let decoded = geometry(&bad).unwrap();
    assert_eq!(decoded.meshes[0].triangles, [[0, 1, 2]]);
    assert!(decoded.residue.surface_scope.is_empty());
    assert_eq!(decoded.residue.surface_scope.scopes_balanced, None);
    assert_eq!(
        losses(&decoded),
        [PvzLossCode::TessellationRecordsUndecoded.kind()]
    );

    let unbalanced = surface_member(
        &[],
        &[
            tlv(0x0100_000b, &[]),
            tlv(0x0100_000c, &[1, 0, 0, 0, 0, 0, 0, 0]),
            raw_patch_header(0xffff_ffff, 0xffff_ffff, 0, &[]),
            vertex_block(&SQUARE, None),
            patch_data_record(10, -1.0),
            patch_index_record(0, 0, [0, 0, 1]),
            primitive(0x1b, &[0, 1, 2]),
        ],
    );
    let decoded = geometry(&unbalanced).unwrap();
    assert_eq!(decoded.meshes[0].triangles, [[0, 1, 2]]);
    assert_eq!(decoded.residue.surface_scope.scopes_balanced, Some(false));
    let mut residue = PackageResidue::default();
    residue.absorb("member.ol", &decoded.residue).unwrap();
    assert!(residue.losses()[0].message.contains("scopes unbalanced"));

    let underflow = surface_member(
        &[],
        &[tlv(0x0100_000b, &[]), tlv(0, &[]), tlv(0, &[]), tlv(0, &[])],
    );
    let decoded = geometry(&underflow).unwrap();
    assert_eq!(decoded.residue.surface_scope.scopes_balanced, Some(false));

    let unknown_in_scope = surface_member(
        &[],
        &[
            tlv(0x0100_000b, &[]),
            tlv(0x0100_000c, &[1, 0, 0, 0, 0, 0, 0, 0]),
            tlv(0x26, &[0, 1]),
            tlv(0, &[]),
            tlv(0, &[]),
            tlv(0, &[]),
        ],
    );
    let decoded = geometry(&unknown_in_scope).unwrap();
    assert_eq!(decoded.residue.surface_scope.scopes_balanced, None);

    let line_group_scope = surface_member(
        &[],
        &[
            edge_header(0),
            vertex_block(&SQUARE[..2], None),
            patch_index_record(0, 0, [0, 0, 1]),
            primitive(0x1d, &[0, 1]),
        ],
    );
    let decoded = geometry(&line_group_scope).unwrap();
    assert_eq!(decoded.residue.surface_scope.patch_indices, 1);
    assert_eq!(decoded.residue.surface_scope.patch_ordinal_matches, 0);
    assert_eq!(decoded.residue.surface_scope.scopes_balanced, None);
}

fn appearance_reference_with_tail(
    name: &str,
    base_index: u32,
    word: u32,
    flag: u8,
    trailer: [u8; 12],
) -> Vec<u8> {
    let mut padded = name.as_bytes().to_vec();
    padded.resize(16, 0);
    let mut payload = 16_u32.to_le_bytes().to_vec();
    payload.extend(padded);
    payload.extend(base_index.to_le_bytes());
    payload.extend(word.to_le_bytes());
    payload.push(flag);
    payload.extend(trailer);
    tlv(7, &payload)
}

#[test]
fn appearance_reference_tails_are_decoded_and_stay_reported() {
    let bytes = surface_member(
        &[
            appearance_values(RED),
            appearance_reference_with_tail("a", 0, 0xffff_ffff, 1, [0xff; 12]),
            appearance_values(RED),
            appearance_reference_with_tail("b", 1, 0, 0, [0xff; 12]),
            appearance_values(RED),
            appearance_reference_with_tail("c", 2, 7, 1, [0xff; 12]),
            appearance_values(RED),
            appearance_reference_with_tail("d", 3, 0, 2, [0xff; 12]),
            appearance_values(RED),
            appearance_reference_with_tail("e", 4, 0, 0, [0xfe; 12]),
        ],
        &[],
    );
    let decoded = geometry(&bytes).unwrap();
    assert_eq!(decoded.appearances.defined.len(), 5);
    let tail = decoded.residue.appearance_tail;
    assert_eq!(tail.total, 5);
    assert_eq!(tail.canonical, 2);
    assert_eq!(tail.word_none, 1);
    assert_eq!(tail.word_zero, 1);
    assert_eq!(tail.flag_zero, 1);
    assert_eq!(tail.flag_one, 1);
    assert_eq!(tail.other, 3);
    assert_eq!(
        losses(&decoded),
        [PvzLossCode::AttributeAppearanceTail.kind()]
    );
    let mut residue = PackageResidue::default();
    residue.absorb("member.ol", &decoded.residue).unwrap();
    let message = &residue.losses()[0].message;
    assert!(
        message.contains("2 §5.2 tails decoded")
            && message.contains("word 0xffffffff x1, 0x0 x1")
            && message.contains("flag 0 x1, 1 x1")
            && message.contains("3 outside §5.2 pattern"),
        "{message}"
    );
}

#[test]
fn stream_part_rejects_inverted_member_offset() {
    let bytes = [0_u8; 16];
    let root = View::over_retained(&bytes);
    let member = root.child(8, 16).unwrap();
    let earlier = root.child(4, 12).unwrap();
    assert!(matches!(
        stream_part("member.ol", member, earlier),
        Err(CodecError::Malformed(_))
    ));
    let later = root.child(12, 16).unwrap();
    assert!(stream_part("member.ol", member, later).is_ok());
}
