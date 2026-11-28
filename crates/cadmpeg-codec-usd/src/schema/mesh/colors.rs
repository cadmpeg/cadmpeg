// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::tessellation::ColorAddressing;

use super::{index, integers, interpolation, reals, Corner, Interpolation, Issues, Prim};

struct Values<const N: usize> {
    interpolation: Interpolation,
    values: Vec<[f64; N]>,
}

fn values<const N: usize>(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<Values<N>> {
    let flat = reals(prim, name, N, issues)?;
    let values: Vec<[f64; N]> = flat
        .chunks_exact(N)
        .filter_map(|v| v.try_into().ok())
        .collect();
    let values = match integers(prim, &format!("{name}:indices"), issues) {
        Some(indices) => indices
            .into_iter()
            .map(|i| index(i).and_then(|i| values.get(i).copied()))
            .collect::<Option<Vec<_>>>()?,
        None => values,
    };
    Some(Values {
        interpolation: interpolation(prim, name, Interpolation::Constant)?,
        values,
    })
}

fn sample<const N: usize>(
    values: &Values<N>,
    vertex: usize,
    face: usize,
    corner: usize,
) -> Option<[f64; N]> {
    let i = match values.interpolation {
        Interpolation::Constant => 0,
        Interpolation::Uniform => face,
        Interpolation::Vertex => vertex,
        Interpolation::FaceVarying => corner,
    };
    values.values.get(i).copied()
}

pub(super) fn read(
    prim: &Prim<'_>,
    triangles: &[[u32; 3]],
    corners: &[Corner],
    point_count: usize,
    issues: &mut Issues,
) -> Option<(ColorAddressing, Vec<[f64; 4]>)> {
    let color = values::<3>(prim, "primvars:displayColor", issues);
    let opacity = values::<1>(prim, "primvars:displayOpacity", issues);
    if (prim.has_attribute("primvars:displayColor") && color.is_none())
        || (prim.has_attribute("primvars:displayOpacity") && opacity.is_none())
    {
        return None;
    }
    let modes: Vec<_> = color
        .iter()
        .map(|v| v.interpolation)
        .chain(opacity.iter().map(|v| v.interpolation))
        .collect();
    if modes.iter().all(|mode| *mode == Interpolation::Constant) {
        return None;
    }
    let vertex = modes
        .iter()
        .all(|mode| matches!(mode, Interpolation::Constant | Interpolation::Vertex));
    let uniform = modes
        .iter()
        .all(|mode| matches!(mode, Interpolation::Constant | Interpolation::Uniform));
    let addressing = if vertex {
        ColorAddressing::Vertex
    } else if uniform {
        ColorAddressing::Triangle
    } else {
        ColorAddressing::Corner
    };
    let mut result = Vec::new();
    let mut push = |vertex, face, corner| {
        let rgb = color
            .as_ref()
            .map_or(Some([0.5; 3]), |v| sample(v, vertex, face, corner))?;
        let alpha = opacity
            .as_ref()
            .map_or(Some([1.0]), |v| sample(v, vertex, face, corner))?;
        result.push([rgb[0], rgb[1], rgb[2], alpha[0]]);
        Some(())
    };
    match addressing {
        ColorAddressing::Vertex => {
            for i in 0..point_count {
                push(i, 0, 0)?;
            }
        }
        ColorAddressing::Triangle => {
            for corner in corners {
                push(0, corner.face, corner.face_vertices[0])?;
            }
        }
        ColorAddressing::Corner => {
            for (triangle, corner) in triangles.iter().zip(corners) {
                for (vertex, source_corner) in triangle.iter().zip(corner.face_vertices) {
                    push(usize::try_from(*vertex).ok()?, corner.face, source_corner)?;
                }
            }
        }
    }
    Some((addressing, result))
}
