// SPDX-License-Identifier: Apache-2.0
//! STL, binary and ASCII.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::{assemble_f32_le, assemble_u32_le};
use cadmpeg_core::decode::index_from_u32;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::math::Point3;

use crate::dialect::registry_ids::{STL_ASCII, STL_BINARY};
use cadmpeg_mesh::{malformed, point, probe, stated_name, Mesh, ReadFile};

const HEADER_BYTES: usize = 84;
const FACET_BYTES: usize = 50;
const PROBED_FACETS: usize = 16;

fn float(bytes: &[u8], at: usize) -> Option<f64> {
    Some(f64::from(assemble_f32_le(*bytes.get(at..)?.first_chunk()?)))
}

fn facet_count(bytes: &[u8]) -> Option<usize> {
    let count: [u8; 4] = bytes.get(80..HEADER_BYTES)?.try_into().ok()?;
    Some(index_from_u32(assemble_u32_le(count)))
}

fn is_ascii(bytes: &[u8]) -> bool {
    let start = probe(bytes).trim_ascii_start();
    let text = start.to_ascii_lowercase();
    text.starts_with(b"solid")
        && (text.windows(5).any(|window| window == b"facet")
            || text.windows(8).any(|window| window == b"endsolid"))
}

fn facets_plausible(bytes: &[u8], count: usize) -> bool {
    count > 0
        && bytes.len() >= HEADER_BYTES + FACET_BYTES
        && bytes[HEADER_BYTES..]
            .chunks_exact(FACET_BYTES)
            .take(count.min(PROBED_FACETS))
            .all(|facet| {
                let mut square = 0.0;
                for (at, lane) in facet.chunks_exact(4).take(12).enumerate() {
                    let Some(value) = float(lane, 0).filter(|value| value.is_finite()) else {
                        return false;
                    };
                    if at < 3 {
                        square += value * value;
                    }
                }
                square == 0.0 || (0.98..1.02).contains(&square)
            })
}

pub(crate) fn confidence(bytes: &[u8], whole: bool) -> Confidence {
    let exact = whole
        && facet_count(bytes)
            .and_then(|count| count.checked_mul(FACET_BYTES)?.checked_add(HEADER_BYTES))
            == Some(bytes.len());
    if exact || is_ascii(bytes) {
        return Confidence::High;
    }
    match facet_count(bytes) {
        Some(count) if facets_plausible(bytes, count) => Confidence::Medium,
        _ => Confidence::No,
    }
}

pub(crate) fn read(bytes: &[u8]) -> Result<ReadFile, CodecError> {
    let declared = facet_count(bytes)
        .and_then(|count| count.checked_mul(FACET_BYTES)?.checked_add(HEADER_BYTES));
    let ascii = is_ascii(bytes) && declared != Some(bytes.len());
    let mut file = if ascii {
        read_ascii(bytes)?
    } else {
        read_binary(bytes)?
    };
    file.assume_millimetres("STL");
    Ok(file)
}

fn read_binary(bytes: &[u8]) -> Result<ReadFile, CodecError> {
    let count = facet_count(bytes)
        .ok_or_else(|| CodecError::WrongFormat("the file is not an STL file".to_owned()))?;
    let facets = &bytes[HEADER_BYTES..];
    if facets.len() / FACET_BYTES < count {
        return Err(malformed(format_args!(
            "the binary STL declares {count} facets and holds {}",
            facets.len() / FACET_BYTES
        )));
    }
    let mut mesh = Mesh::default();
    for facet in facets.chunks_exact(FACET_BYTES).take(count) {
        let mut corners = [0_u32; 3];
        for (slot, start) in corners.iter_mut().zip([12, 24, 36]) {
            let lane = facet.get(start..).unwrap_or_default();
            let [x, y, z] = [0, 4, 8].map(|step| float(lane, step).unwrap_or(f64::NAN));
            *slot = mesh.push_vertex(Point3::new(x, y, z))?;
        }
        mesh.triangles.push(corners);
    }
    let mut file = ReadFile::new(STL_BINARY);
    file.meshes.push(mesh);
    Ok(file)
}

fn read_ascii(bytes: &[u8]) -> Result<ReadFile, CodecError> {
    let text = String::from_utf8_lossy(bytes);
    let mut file = ReadFile::new(STL_ASCII);
    let mut mesh = Mesh::default();
    let mut ring: Vec<u32> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let mut tokens = line.split_ascii_whitespace();
        let Some(word) = tokens.next() else { continue };
        if word.eq_ignore_ascii_case("vertex") {
            let position = point(&mut tokens)
                .ok_or_else(|| malformed("an ASCII STL vertex states no three numbers"))?;
            ring.push(mesh.push_vertex(position)?);
        } else if word.eq_ignore_ascii_case("endfacet") || word.eq_ignore_ascii_case("endloop") {
            if ring.len() >= 3 {
                mesh.push_polygon(&ring);
            }
            ring.clear();
        } else if word.eq_ignore_ascii_case("solid") {
            let name = stated_name(line.get(word.len()..).unwrap_or_default());
            file.meshes
                .push(std::mem::replace(&mut mesh, Mesh::named(name)));
        }
    }
    file.meshes.push(mesh);
    Ok(file)
}
