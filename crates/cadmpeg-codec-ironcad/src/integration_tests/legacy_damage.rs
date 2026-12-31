// SPDX-License-Identifier: Apache-2.0
//! A damaged object of a legacy scene costs only that object.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};

use super::{count, legacy_doc_data, legacy_placement_sd, minimal_sat_plane};
use crate::container::{BREP_DATA, DOCUMENT_DATA, PUBLIC_ACCESS, SHAPE_CONTENTS, SHAPE_DATA};
use crate::loss::IronCadLossCode;
use crate::test_support::scene_cfb;
use crate::IronCadCodec;

/// The B-rep span and the placement span of one part in `Shape Data`.
struct Spans {
    brep: (u64, u64),
    place: (u64, u64),
}

fn item(kind: u16, offset: u64) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&0x8003_u16.to_le_bytes());
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&0_u64.to_le_bytes());
    out.extend_from_slice(&offset.to_le_bytes());
    out
}

fn end(offset: u64) -> Vec<u8> {
    let mut out = vec![0_u8; 16];
    out.extend_from_slice(&offset.to_le_bytes());
    out
}

fn contents(parts: &[(u32, &str, &Spans)]) -> Vec<u8> {
    let mut out = 0x88_u32.to_le_bytes().to_vec();
    out.resize(16, 0);
    for (id, name, spans) in parts {
        out.extend(item(0x0c, spans.brep.0));
        out.extend(end(spans.brep.1));
        out.extend_from_slice(&id.to_le_bytes());
        out.push(u8::try_from(name.len()).unwrap());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend(item(0x04, spans.place.0));
        out.extend(end(spans.place.1));
    }
    out
}

fn access(ids: &[u32]) -> Vec<u8> {
    let tag = 0xfffd_u16;
    let mut out = tag.to_le_bytes().to_vec();
    for word in [0_u32, 0, 1, 0, u32::try_from(ids.len()).unwrap()] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    for id in ids {
        out.extend_from_slice(&tag.to_le_bytes());
        for word in [*id, 0, 0, 0] {
            out.extend_from_slice(&word.to_le_bytes());
        }
        out.resize(out.len() + 16, 0);
    }
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.resize(out.len() + 16, 0);
    out
}

/// Appends the B-rep item and the placement of one part to `shape_data`.
fn part(shape_data: &mut Vec<u8>, sat: &[u8]) -> Spans {
    let brep_start = u64::try_from(shape_data.len()).unwrap();
    shape_data.extend_from_slice(&[0; 16]);
    shape_data.extend_from_slice(&1_u32.to_le_bytes());
    shape_data.extend_from_slice(&1_u32.to_le_bytes());
    shape_data.extend_from_slice(&u32::try_from(sat.len()).unwrap().to_le_bytes());
    shape_data.extend_from_slice(sat);
    let brep_end = u64::try_from(shape_data.len()).unwrap();
    shape_data.extend(legacy_placement_sd(1.0, 0.0, 0.0));
    Spans {
        brep: (brep_start, brep_end),
        place: (brep_end, u64::try_from(shape_data.len()).unwrap()),
    }
}

fn decode_scene(ids: &[u32], contents: &[u8], shape_data: &[u8]) -> DecodeResult {
    let pad = |bytes: &[u8]| {
        let mut out = bytes.to_vec();
        out.resize(out.len().max(4096), 0);
        out
    };
    let document = pad(&legacy_doc_data(0x11, 0.1, "Millimeters", "mm"));
    let access = pad(&access(ids));
    let (contents, shape_data) = (pad(contents), pad(shape_data));
    let bytes = scene_cfb(&[
        (DOCUMENT_DATA, &document),
        (PUBLIC_ACCESS, &access),
        (SHAPE_CONTENTS, &contents),
        (SHAPE_DATA, &shape_data),
    ]);
    IronCadCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

#[test]
fn a_part_with_no_b_rep_costs_only_that_part() {
    let mut shape_data = vec![0; 32];
    let good = part(&mut shape_data, &minimal_sat_plane());
    let bad = part(&mut shape_data, b"not a kernel stream");
    let contents = contents(&[(1, "Good", &good), (2, "Bad", &bad)]);
    let result = decode_scene(&[1, 2], &contents, &shape_data);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(count(&result, IronCadLossCode::FrameUnreadable), 1);
}

#[test]
fn a_child_without_a_part_object_is_reported() {
    let mut shape_data = vec![0; 32];
    let good = part(&mut shape_data, &minimal_sat_plane());
    let contents = contents(&[(1, "Good", &good)]);
    let result = decode_scene(&[1, 2], &contents, &shape_data);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(count(&result, IronCadLossCode::FrameUnreadable), 1);
}

#[test]
fn a_placement_table_that_does_not_read_is_reported() {
    let mut shape_data = vec![0; 32];
    let good = part(&mut shape_data, &minimal_sat_plane());
    let at = usize::try_from(good.place.0).unwrap() + crate::parameter_table::FRAME_PREFIX;
    shape_data[at..at + 4].copy_from_slice(&0x7777_u32.to_le_bytes());
    let contents = contents(&[(1, "Good", &good)]);
    let result = decode_scene(&[1], &contents, &shape_data);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(count(&result, IronCadLossCode::PlacementUnbound), 1);
}

#[test]
fn a_placement_span_that_ends_before_it_starts_is_reported() {
    let mut shape_data = vec![0; 32];
    let good = part(&mut shape_data, &minimal_sat_plane());
    let reversed = Spans {
        brep: good.brep,
        place: (good.place.0, good.place.0 - 4),
    };
    let contents = contents(&[(1, "Good", &reversed)]);
    let result = decode_scene(&[1], &contents, &shape_data);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(count(&result, IronCadLossCode::PlacementUnbound), 1);
}

#[test]
fn a_facet_mesh_record_that_does_not_read_is_reported() {
    let mut shape_data = vec![0; 32];
    let good = part(&mut shape_data, &minimal_sat_plane());
    let mut contents = contents(&[(1, "Good", &good)]);
    contents.splice(16..16, item(0x0a, 0));
    let result = decode_scene(&[1], &contents, &shape_data);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(count(&result, IronCadLossCode::FrameUnreadable), 1);
}

#[test]
fn a_second_part_object_with_one_identifier_is_reported() {
    let mut shape_data = vec![0; 32];
    let first = part(&mut shape_data, &minimal_sat_plane());
    let second = part(&mut shape_data, &minimal_sat_plane());
    let contents = contents(&[(1, "First", &first), (1, "Second", &second)]);
    let result = decode_scene(&[1], &contents, &shape_data);
    assert_eq!(count(&result, IronCadLossCode::PlacementBoundByOrder), 1);
}

fn sat_record(sat: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    for word in [1_u32, 1, 1, u32::try_from(sat.len()).unwrap()] {
        body.extend_from_slice(&word.to_le_bytes());
    }
    body.extend_from_slice(sat);
    let mut out = u32::try_from(body.len()).unwrap().to_le_bytes().to_vec();
    out.extend_from_slice(&body);
    out
}

#[test]
fn a_damaged_brep_record_does_not_stop_the_walk() {
    let sat = minimal_sat_plane();
    let mut brep = sat_record(&sat);
    brep.extend(sat_record(b"not a kernel stream"));
    brep.extend(sat_record(&sat));
    let brep = crate::test_support::framed_with(&brep, crate::frame::LEGACY_BLOCK_SIZE, 0x3_0000);
    let document = legacy_doc_data(0x14, 0.0254, "Inches", "in");
    let bytes = scene_cfb(&[
        (BREP_DATA, &brep),
        (DOCUMENT_DATA, &document),
        (SHAPE_DATA, &[0_u8; 4096]),
    ]);
    let result = IronCadCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(count(&result, IronCadLossCode::FeatureShapeRetained), 1);
    assert_eq!(count(&result, IronCadLossCode::FrameUnreadable), 1);
}

#[test]
fn an_unreadable_last_brep_record_leaves_the_record_before_it_as_the_result() {
    let mut brep = sat_record(&minimal_sat_plane());
    brep.extend(sat_record(b"not a kernel stream"));
    let brep = crate::test_support::framed_with(&brep, crate::frame::LEGACY_BLOCK_SIZE, 0x3_0000);
    let document = legacy_doc_data(0x14, 0.0254, "Inches", "in");
    let bytes = scene_cfb(&[
        (BREP_DATA, &brep),
        (DOCUMENT_DATA, &document),
        (SHAPE_DATA, &[0_u8; 4096]),
    ]);
    let result = IronCadCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(count(&result, IronCadLossCode::FeatureShapeRetained), 0);
    assert_eq!(count(&result, IronCadLossCode::LegacyResultAssumed), 1);
}
