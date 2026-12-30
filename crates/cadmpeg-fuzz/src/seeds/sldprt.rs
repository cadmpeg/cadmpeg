// SPDX-License-Identifier: Apache-2.0
//! SolidWorks SLDPRT container and Parasolid body seed builders.

use cadmpeg_parasolid::records::fields::NULL_REAL_BYTES;
use std::io::Write;

use cadmpeg_parasolid::test_support::parasolid::{
    be16, be32, bridge, circle_carrier, coedge, cylinder_carrier, loop_head, world_point,
};
use cadmpeg_parasolid::test_support::transmit::transmit_prefix;
use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
use flate2::write::DeflateEncoder;
use flate2::Compression;

const MARKER: [u8; 6] = [0x14, 0x00, 0x06, 0x00, 0x08, 0x00];

fn swap_name(name: &str) -> Vec<u8> {
    name.bytes().map(|b| b.rotate_left(4)).collect()
}

fn crc32(data: &[u8]) -> u32 {
    let mut h = crc32fast::Hasher::new();
    h.update(data);
    h.finalize()
}

fn make_cache_cell(logical_len: u32, name: &str) -> std::io::Result<Vec<u8>> {
    let swapped = swap_name(name);
    let mut b = Vec::new();
    b.extend_from_slice(&MARKER);
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&(logical_len * 2).to_le_bytes());
    b.extend_from_slice(&(logical_len / 2).to_le_bytes());
    b.extend_from_slice(&logical_len.to_le_bytes());
    b.extend_from_slice(
        &u32::try_from(swapped.len())
            .map_err(|_| std::io::Error::other("swapped name length fits u32"))?
            .to_le_bytes(),
    );
    b.extend_from_slice(&swapped);
    Ok(b)
}

fn make_directory_entry(type_id: u32, size: u32, name: &str) -> std::io::Result<Vec<u8>> {
    let swapped = swap_name(name);
    let mut b = Vec::new();
    b.extend_from_slice(&MARKER);
    b.extend_from_slice(&type_id.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&size.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(
        &u32::try_from(swapped.len())
            .map_err(|_| std::io::Error::other("swapped name length fits u32"))?
            .to_le_bytes(),
    );
    b.extend_from_slice(&[0u8; 14]);
    b.extend_from_slice(&swapped);
    b.extend_from_slice(&[0xe5, 0x4b, 0x57, 0x5b, 0x00, 0x00]);
    Ok(b)
}

fn parasolid_payload(description: &str, schema: &str) -> std::io::Result<Vec<u8>> {
    Ok(transmit_prefix(description.as_bytes(), schema.as_bytes()))
}

pub fn outer_header() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&0x0000_0001u32.to_le_bytes());
    b.extend_from_slice(&0x0000_0004u32.to_be_bytes());
    b
}

pub fn edge_use(attr: u16, curve_attr: u16) -> Vec<u8> {
    let mut b = vec![0x00, 0x10];
    be16(&mut b, attr);
    be32(&mut b, 0);
    be16(&mut b, 0);
    b.extend_from_slice(&NULL_REAL_BYTES);
    for r in [0u16, 0, 0, curve_attr, 0, 0] {
        be16(&mut b, r);
    }
    b
}

pub fn vertex_use(attr: u16, point_attr: u16) -> Vec<u8> {
    let mut b = vec![0x00, 0x12];
    be16(&mut b, attr);
    be32(&mut b, 0);
    for r in [0u16, 0, 0, 0, point_attr] {
        be16(&mut b, r);
    }
    b.extend_from_slice(&NULL_REAL_BYTES);
    b
}

pub fn triangle_body() -> Vec<u8> {
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1);
    for i in 0..3 {
        nodes.fin(
            30 + i,
            20,
            30 + (i + 1) % 3,
            30 + (i + 2) % 3,
            50 + i,
            1,
            40 + i,
            true,
        );
    }
    for i in 0..3 {
        nodes.edge(40 + i, 30 + i, 70 + i);
    }
    for i in 0..3 {
        nodes.vertex(50 + i, 30 + i, 60 + i);
    }
    nodes
        .point(60, [0.0, 0.0, 0.0])
        .point(61, [1.0, 0.0, 0.0])
        .point(62, [0.0, 1.0, 0.0])
        .plane(100, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .line(70, [0.0, 1.0, 0.0], [0.0, -1.0, 0.0])
        .line(71, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0])
        .line(
            72,
            [1.0, 0.0, 0.0],
            [
                -std::f64::consts::FRAC_1_SQRT_2,
                std::f64::consts::FRAC_1_SQRT_2,
                0.0,
            ],
        );
    nodes.stream_body()
}

pub fn closed_cylinder_body() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(cylinder_carrier(100, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.0));
    b.extend(circle_carrier(70, [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.0));
    b.extend(circle_carrier(71, [-1.0, 0.0, 1.0], [0.0, 0.0, 1.0], 1.0));
    b.extend(bridge(10, 20, 100));
    let mut first = loop_head(20, 30, 10);
    first[14..16].copy_from_slice(&21u16.to_be_bytes());
    b.extend(first);
    b.extend(loop_head(21, 31, 10));
    b.extend(coedge(30, 20, 30, 50, 0, 40, false));
    b.extend(coedge(31, 21, 31, 51, 0, 41, true));
    b.extend(edge_use(40, 70));
    b.extend(edge_use(41, 71));
    b.extend(vertex_use(50, 60));
    b.extend(vertex_use(51, 61));
    b.extend(world_point(60, [-1.0, 0.0, 0.0]));
    b.extend(world_point(61, [-1.0, 0.0, 1.0]));
    b
}

fn raw_deflate(data: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data)?;
    enc.finish()
}

pub fn make_block(type_id: u32, section: &str, payload: &[u8]) -> std::io::Result<Vec<u8>> {
    let comp = raw_deflate(payload)?;
    let preamble = swap_name(section);
    let mut b = Vec::new();
    b.extend_from_slice(&MARKER);
    b.extend_from_slice(&type_id.to_le_bytes());
    b.extend_from_slice(&crc32(payload).to_le_bytes());
    b.extend_from_slice(
        &u32::try_from(comp.len())
            .map_err(std::io::Error::other)?
            .to_le_bytes(),
    );
    b.extend_from_slice(
        &u32::try_from(payload.len())
            .map_err(std::io::Error::other)?
            .to_le_bytes(),
    );
    b.extend_from_slice(
        &u32::try_from(preamble.len())
            .map_err(std::io::Error::other)?
            .to_le_bytes(),
    );
    b.extend_from_slice(&preamble);
    b.extend_from_slice(&comp);
    Ok(b)
}

pub fn parasolid_with_body(
    description: &str,
    schema: &str,
    body: &[u8],
) -> std::io::Result<Vec<u8>> {
    let mut b = parasolid_payload(description, schema)?;
    b.extend_from_slice(body);
    Ok(b)
}

pub fn synthetic_sldprt() -> std::io::Result<Vec<u8>> {
    let mut f = outer_header();
    f.extend_from_slice(&make_block(
        0x10,
        "PreviewPNG",
        &[0x89, b'P', b'N', b'G', 1, 2, 3, 4],
    )?);
    f.extend_from_slice(&make_block(
        0x20,
        "Contents/Config-0-Partition",
        &parasolid_payload(
            ": TRANSMIT FILE (partition) created by modeller version 3501251",
            "SCH_3501251_35102_13006",
        )?,
    )?);
    f.extend_from_slice(&make_cache_cell(90, "Contents/DisplayLists")?);
    f.extend_from_slice(&make_directory_entry(0x30, 2, "[Content_Types].xml")?);
    Ok(f)
}

pub fn sldprt_with_body(body: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut f = outer_header();
    f.extend_from_slice(&make_block(
        0x20,
        "Contents/Config-0-Partition",
        &parasolid_with_body(
            ": TRANSMIT FILE (partition) created by modeller version 3501251",
            "SCH_3501251_35102_13006",
            body,
        )?,
    )?);
    Ok(f)
}
