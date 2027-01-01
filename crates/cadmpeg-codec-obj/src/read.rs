// SPDX-License-Identifier: Apache-2.0
//! Wavefront OBJ.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::math::Point3;

use crate::dialect::registry_ids::OBJ_POLYGONS;
use cadmpeg_mesh::{malformed, point, stated_name, Mesh, MeshLossCode, ReadFile};

const STATEMENTS: [&str; 14] = [
    "v", "vt", "vn", "vp", "f", "l", "p", "o", "g", "s", "mtllib", "usemtl", "cstype", "deg",
];

pub(crate) fn confidence(start: &[u8]) -> Confidence {
    let Ok(text) = std::str::from_utf8(start)
        .or_else(|error| std::str::from_utf8(&start[..error.valid_up_to()]))
    else {
        return Confidence::No;
    };
    let mut has_vertex = false;
    let mut lines = text.lines().collect::<Vec<_>>();
    if lines.len() > 1 {
        lines.pop();
    }
    for line in lines {
        let mut tokens = line.split_ascii_whitespace();
        match tokens.next() {
            None => {}
            Some(word) if word.starts_with('#') => {}
            Some("v") if point(&mut tokens).is_some() => has_vertex = true,
            Some(word) if STATEMENTS.contains(&word) => {}
            Some(_) => return Confidence::No,
        }
    }
    if has_vertex {
        Confidence::Medium
    } else {
        Confidence::No
    }
}

fn vertex(token: &str, count: usize) -> Option<usize> {
    let index: i64 = token.split('/').next()?.parse().ok()?;
    if index > 0 {
        usize::try_from(index).ok()?.checked_sub(1)
    } else {
        count.checked_sub(usize::try_from(index.checked_neg()?).ok()?)
    }
    .filter(|at| *at < count)
}

pub(crate) fn read(bytes: &[u8]) -> Result<ReadFile, CodecError> {
    let text = String::from_utf8_lossy(bytes);
    let mut file = ReadFile::new(OBJ_POLYGONS);
    file.assume_millimetres("OBJ");
    let mut points: Vec<Point3> = Vec::new();
    let mut mesh = Mesh::default();
    let mut local: std::collections::HashMap<usize, u32> = std::collections::HashMap::new();
    let mut materials = false;
    let mut skipped = 0_usize;
    let mut pending = String::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or_default();
        if let Some(start) = line.trim_end().strip_suffix('\\') {
            pending.push_str(start);
            pending.push(' ');
            continue;
        }
        pending.push_str(line);
        let line = std::mem::take(&mut pending);
        let line = line.trim();
        let mut tokens = line.split_ascii_whitespace();
        match tokens.next() {
            Some("v") => points.push(
                point(&mut tokens)
                    .ok_or_else(|| malformed("an OBJ vertex states no three numbers"))?,
            ),
            Some("f") => {
                let mut ring = Vec::new();
                let mut whole = true;
                for token in tokens {
                    let Some(at) = vertex(token, points.len()) else {
                        whole = false;
                        break;
                    };
                    let index = match local.get(&at) {
                        Some(index) => *index,
                        None => {
                            let index = mesh.push_vertex(points[at])?;
                            local.insert(at, index);
                            index
                        }
                    };
                    ring.push(index);
                }
                if whole && ring.len() >= 3 {
                    mesh.push_polygon(&ring);
                } else {
                    skipped = usize::checked_add(skipped, 1)
                        .ok_or_else(|| malformed("the OBJ holds too many faces"))?;
                }
            }
            Some("o") => {
                file.meshes.push(std::mem::replace(
                    &mut mesh,
                    Mesh::named(stated_name(line.get(1..).unwrap_or_default())),
                ));
                local.clear();
            }
            Some("usemtl" | "mtllib") => materials = true,
            _ => {}
        }
    }
    file.meshes.push(mesh);
    if skipped > 0 {
        file.losses
            .push(MeshLossCode::SourceFacetSkipped.note(format!(
                "{skipped} OBJ face(s) name an absent vertex and are not transferred"
            )));
    }
    if materials {
        file.losses.push(
            MeshLossCode::SourceMaterialOmitted.note("the OBJ material library is not transferred"),
        );
    }
    Ok(file)
}
