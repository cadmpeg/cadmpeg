// SPDX-License-Identifier: Apache-2.0
//! Closed shells of patches: their volume, and which one of a container lies
//! inside which.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;

use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::{pcurve_uv, surface_point as solved_surface_point};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::tessellation::fan_indices;
use cadmpeg_ir::topology::shell_volume::{mean_chart_point, ShellVolume};

use super::super::{curve_point, interval_parameter, Patch, Use, GAP_MM};
use crate::closed_shell::{ClosedShell, Triangle};

const VOLUME_EDGE_STEPS: u32 = 4;
const MESH_EDGE_STEPS: u32 = 16;
const MESH_DEPTH_STEPS: u32 = 8;

/// For each closed shell of one container, the others around it, the smallest
/// first.
pub(super) fn shells_around(shells: &[&[&Patch]]) -> Result<Vec<Vec<usize>>, CodecError> {
    let meshes = shells
        .iter()
        .map(|patches| shell_mesh(patches))
        .collect::<Result<Vec<_>, _>>()?;
    let known = || {
        let meshes = meshes.iter().enumerate();
        meshes.filter_map(|(index, mesh)| Some((mesh.as_ref()?, index)))
    };
    Ok(meshes
        .iter()
        .map(|mesh| {
            mesh.as_ref()
                .map_or_else(Vec::new, |mesh| mesh.shells_around(known()).collect())
        })
        .collect())
}

/// The signed volume of a closed shell that encloses space.
pub(super) fn closed_shell_volume(patches: &[&Patch]) -> Result<Option<f64>, CodecError> {
    let mut volume = ShellVolume::default();
    for patch in patches {
        let rings = patch.rings().map(|ring| {
            ring.iter()
                .flat_map(|side| (0..VOLUME_EDGE_STEPS).map(move |step| (side, step)))
                .map(|(side, step)| Some(side_sample(side, step, VOLUME_EDGE_STEPS)?.1))
                .collect::<Option<Vec<_>>>()
        });
        let Some(rings) = rings.collect::<Option<Vec<_>>>() else {
            return Ok(None);
        };
        let inside = match chart_middle(patch)? {
            Some(middle) => surface_point(patch, middle)?,
            None => None,
        };
        if volume.add_face(&rings, inside).is_none() {
            return Ok(None);
        }
    }
    Ok(volume.signed())
}

/// The curve parameter and the point at `step` of `steps` along a side.
fn side_sample(side: &Use, step: u32, steps: u32) -> Option<(f64, Point3)> {
    let fraction = f64::from(step) / f64::from(steps);
    let fraction = if side.forward {
        fraction
    } else {
        1.0 - fraction
    };
    let at = interval_parameter(side.curve.full_knot_endpoints(), fraction);
    Some((at, curve_point(&side.curve, at)?))
}

fn chart_point(side: &Use, at: f64) -> Result<Option<Point2>, CodecError> {
    let uv = pcurve_uv(EvaluationAdmission::Standard, &side.pcurve, at);
    Ok(finite_or_refusal(uv)?.map(cadmpeg_ir::scalar::FinitePoint2::get))
}

fn surface_point(patch: &Patch, uv: Point2) -> Result<Option<Point3>, CodecError> {
    let point = solved_surface_point(EvaluationAdmission::Standard, &patch.surface, uv.u, uv.v);
    Ok(finite_or_refusal(point)?.map(FinitePoint3::get))
}

fn chart_middle(patch: &Patch) -> Result<Option<Point2>, CodecError> {
    let mut middles = Vec::new();
    for side in &patch.sides {
        let range = side.curve.full_knot_endpoints();
        let Some(uv) = chart_point(side, interval_parameter(range, 0.5))? else {
            return Ok(None);
        };
        middles.push(uv);
    }
    Ok(mean_chart_point(&middles))
}

fn shell_mesh(patches: &[&Patch]) -> Result<Option<ClosedShell<'static>>, CodecError> {
    let mut faces = Vec::new();
    for patch in patches {
        let Some(triangles) = face_mesh(patch)? else {
            return Ok(None);
        };
        faces.push(Cow::Owned(triangles));
    }
    Ok(ClosedShell::new(faces))
}

struct RingSample {
    point: Point3,
    uv: Option<Point2>,
}

/// The triangles of the strips between the rings of a face and the middle of
/// its chart, on the surface. Strips that leave the face run back over
/// themselves, so together they close the shell as the face does.
fn face_mesh(patch: &Patch) -> Result<Option<Vec<Triangle>>, CodecError> {
    let mut rings = Vec::new();
    for sides in patch.rings() {
        let mut ring = Vec::new();
        for side in sides {
            for step in 0..=MESH_EDGE_STEPS {
                let Some((at, point)) = side_sample(side, step, MESH_EDGE_STEPS) else {
                    return Ok(None);
                };
                let uv = chart_point(side, at)?;
                ring.push(RingSample { point, uv });
            }
        }
        rings.push(ring);
    }
    let Some(corner) = rings.first().and_then(|ring| ring.first()) else {
        return Ok(None);
    };
    let middle = chart_middle(patch)?;
    let apex = match middle {
        Some(middle) => surface_point(patch, middle)?,
        None => None,
    }
    .unwrap_or(corner.point);
    let plane = matches!(patch.surface, SolvedSurfaceGeometry::Plane(_));
    let middle = match middle {
        Some(middle) if !plane && rings_close_in_chart(patch, &rings)? => Some(middle),
        _ => None,
    };
    let depth = middle.map_or(1, |_| MESH_DEPTH_STEPS);
    let mut triangles = Vec::new();
    for ring in &rings {
        let mut columns = Vec::new();
        for sample in ring {
            let mut column = vec![apex];
            for step in 1..depth {
                let part = f64::from(step) / f64::from(depth);
                let on_surface = match (middle, sample.uv) {
                    (Some(from), Some(to)) => {
                        let uv = Point2::new(
                            from.u + part * (to.u - from.u),
                            from.v + part * (to.v - from.v),
                        );
                        surface_point(patch, uv)?
                    }
                    _ => None,
                };
                let straight = || apex.translated(sample.point.vector_from(apex), part);
                column.push(on_surface.unwrap_or_else(straight));
            }
            column.push(sample.point);
            columns.push(column.into_iter().map(<[f64; 3]>::from).collect::<Vec<_>>());
        }
        for (index, left) in columns.iter().enumerate() {
            let Some(next) = index
                .checked_add(1)
                .and_then(|next| next.checked_rem(columns.len()))
            else {
                return Ok(None);
            };
            let right = &columns[next];
            for (left, right) in left.windows(2).zip(right.windows(2)) {
                triangles.extend(fan_indices([left[0], left[1], right[1], right[0]]));
            }
        }
    }
    Ok(Some(triangles))
}

/// Whether the chart curves of each ring join up, apart from steps in the chart
/// that stay at one point, as along a pole.
fn rings_close_in_chart(patch: &Patch, rings: &[Vec<RingSample>]) -> Result<bool, CodecError> {
    for ring in rings {
        for (index, sample) in ring.iter().enumerate() {
            let Some(next) = index
                .checked_add(1)
                .and_then(|next| next.checked_rem(ring.len()))
            else {
                return Ok(false);
            };
            let next = &ring[next];
            let (Some(from), Some(to)) = (sample.uv, next.uv) else {
                return Ok(false);
            };
            if sample.point.distance(next.point) > GAP_MM {
                continue;
            }
            let between = Point2::new(from.u.midpoint(to.u), from.v.midpoint(to.v));
            let stays = surface_point(patch, between)?
                .is_some_and(|point| point.distance(sample.point) <= 2.0 * GAP_MM);
            if !stays {
                return Ok(false);
            }
        }
    }
    Ok(true)
}
