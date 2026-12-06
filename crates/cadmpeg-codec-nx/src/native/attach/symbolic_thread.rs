// SPDX-License-Identifier: Apache-2.0
//! Nominal thread diameter and abstaining physical-cylinder selection.

use crate::native::features::holes::FeatureSymbolicThread;
use crate::native::operation::{FaceOperand, SymbolicThread};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::dressup::StandardSize;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::{FaceId, ShellId, VertexId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{Face, LoopBoundary};
use std::collections::BTreeMap;

const EPS_AXIS_DISTANCE_MM: f64 = 1.0e-6;
const EPS_NOMINAL_RADIUS_MM: f64 = 1.0e-7;
const EPS_AXIS_DIRECTION: f64 = 1.0e-10;

struct PhysicalCylinder {
    shell: ShellId,
    axis: [f64; 3],
    foot: [f64; 3],
    radius: f64,
    interval: [f64; 2],
    faces: Vec<FaceId>,
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}

fn subtract(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let difference = subtract(a, b);
    dot(difference, difference).sqrt()
}

fn positive_decimal(value: &str) -> Option<f64> {
    if value.is_empty()
        || value.starts_with('.')
        || value.ends_with('.')
        || value.bytes().filter(|b| *b == b'.').count() > 1
        || !value.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    {
        return None;
    }
    let value: f64 = value.parse().ok()?;
    (value.is_finite() && value > 0.0).then_some(value)
}

/// The nominal size a thread designation states.
struct Nominal {
    diameter: PositiveLength,
    pitch: PositiveLength,
}

fn nominal(designation: &str) -> Option<Nominal> {
    if let Some(metric) = designation.strip_prefix('M') {
        let (diameter, pitch) = metric.split_once('_')?;
        let pitch = positive_decimal(
            pitch
                .strip_prefix("x_")
                .or_else(|| pitch.strip_prefix("X_"))?,
        )?;
        return Some(Nominal {
            diameter: PositiveLength::new(positive_decimal(diameter)?)?,
            pitch: PositiveLength::new(pitch)?,
        });
    }
    let (fraction, thread) = designation.split_once('-')?;
    let (threads, family) = thread.split_once('_')?;
    if !matches!(family, "UNC" | "UNF") || !threads.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let threads = threads.parse::<u32>().ok()?;
    let (numerator, denominator) = fraction.split_once('/')?;
    if !numerator.bytes().all(|b| b.is_ascii_digit())
        || !denominator.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some(Nominal {
        diameter: PositiveLength::new(
            positive_decimal(numerator)? / positive_decimal(denominator)? * 25.4,
        )?,
        pitch: PositiveLength::new(25.4 / f64::from(threads))?,
    })
}

fn vertex_parameter(
    _ctx: &DecodeContext<'_>,
    index: &ModelIndex<'_>,
    vertex: &VertexId,
    axis: [f64; 3],
) -> Option<f64> {
    let vertex = index.vertices(vertex.as_str(), cadmpeg_ir::index::StandardIndex)?;
    let point = index.points(vertex.point.as_str(), cadmpeg_ir::index::StandardIndex)?;
    let point = point.position().get();
    let value = dot([point.x, point.y, point.z], axis);
    value.is_finite().then_some(value)
}

fn face_interval(
    ctx: &DecodeContext<'_>,
    index: &ModelIndex<'_>,
    face: &Face,
    axis: [f64; 3],
) -> Result<Option<[f64; 2]>, CodecError> {
    let mut interval: Option<[f64; 2]> = None;
    let mut include = |vertex: &VertexId| -> Result<bool, CodecError> {
        let Some(t) = vertex_parameter(ctx, index, vertex, axis) else {
            return Ok(false);
        };
        interval = Some(interval.map_or([t, t], |[lo, hi]| [lo.min(t), hi.max(t)]));
        Ok(true)
    };
    let Some(face_loops) = face.loops.boundary() else {
        return Ok(None);
    };
    for identity in face_loops {
        let Some(boundary) = index.loops(identity.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            return Ok(None);
        };
        if boundary.face != face.id {
            return Ok(None);
        }
        match &boundary.boundary {
            LoopBoundary::Vertex { vertex, .. } => {
                if !include(vertex)? {
                    return Ok(None);
                }
            }
            LoopBoundary::Ring(ring) => {
                for anchored in ring.vertex_uses() {
                    if !include(&anchored.vertex)? {
                        return Ok(None);
                    }
                }
                for identity in ring.coedges() {
                    let Some(coedge) =
                        index.coedges(identity.as_str(), cadmpeg_ir::index::StandardIndex)
                    else {
                        return Ok(None);
                    };
                    if coedge.owner_loop != boundary.id {
                        return Ok(None);
                    }
                    let Some(edge) =
                        index.edges(coedge.edge.as_str(), cadmpeg_ir::index::StandardIndex)
                    else {
                        return Ok(None);
                    };
                    let Some(ends) = &edge.ends else {
                        return Ok(None);
                    };
                    if !include(&ends.start)? || !include(&ends.end)? {
                        return Ok(None);
                    }
                }
            }
        }
    }
    Ok(interval)
}

fn cylinder_groups(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<Vec<PhysicalCylinder>, CodecError> {
    let index = ModelIndex::new_model_only(ir);
    let shells = ir
        .geometry
        .shells
        .iter()
        .map(|shell| (&shell.id, shell))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut groups: Vec<PhysicalCylinder> = Vec::new();
    for face in &ir.geometry.faces {
        let Some(surface) = index.surfaces(face.surface.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            continue;
        };
        let Some(SolvedSurfaceGeometry::Cylinder(cylinder)) = surface.geometry.solved() else {
            continue;
        };
        let Some(shell) = shells.get(&face.shell) else {
            continue;
        };
        let Some(region) = index.regions(shell.region.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            continue;
        };
        if region.stated_shells().filter(|id| **id == shell.id).count() != 1 {
            continue;
        }
        let Some(body) = index.bodies(region.body.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            continue;
        };
        if body.transform.is_some() {
            continue;
        }
        let direction = cylinder.frame().axis().as_raw();
        let mut axis = [direction.x, direction.y, direction.z];
        if axis
            .iter()
            .find(|v| v.abs() > EPS_AXIS_DIRECTION)
            .is_some_and(|v| *v < 0.0)
        {
            axis = axis.map(|v| -v);
        }
        let origin = cylinder.origin().get();
        let origin = [origin.x, origin.y, origin.z];
        let foot = subtract(origin, axis.map(|v| dot(origin, axis) * v));
        let Some(interval) = face_interval(ctx, &index, face, axis)? else {
            continue;
        };
        if !foot.iter().all(|v| v.is_finite()) {
            continue;
        }
        let radius = cylinder.radius().get();
        let mut matches = groups.iter_mut().filter(|group| {
            group.shell == shell.id
                && distance(group.axis, axis) <= EPS_AXIS_DIRECTION
                && distance(group.foot, foot) <= EPS_AXIS_DISTANCE_MM
                && (group.radius - radius).abs() <= EPS_NOMINAL_RADIUS_MM
                && group
                    .interval
                    .iter()
                    .zip(interval)
                    .all(|(a, b)| (a - b).abs() <= EPS_AXIS_DISTANCE_MM)
        });
        let matched = matches.next();
        if matches.next().is_some() {
            return Ok(Vec::new());
        }
        if let Some(group) = matched {
            group.faces.push(face.id.clone());
        } else {
            let faces = vec![face.id.clone()];
            groups.push(PhysicalCylinder {
                shell: shell.id.clone(),
                axis,
                foot,
                radius,
                interval,
                faces,
            });
        }
    }
    Ok(groups)
}

/// The symbolic thread of each operation that one thread record names.
pub(super) fn threads<'a>(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    threads: &'a [FeatureSymbolicThread],
) -> Result<BTreeMap<&'a str, SymbolicThread>, CodecError> {
    let mut result = BTreeMap::new();
    if !threads.iter().any(|thread| thread.construction.is_some()) {
        return Ok(result);
    }
    let groups = cylinder_groups(ctx, ir)?;
    for thread in threads {
        let Some(construction) = &thread.construction else {
            continue;
        };
        let Some(designation) = thread.designation() else {
            continue;
        };
        if threads
            .iter()
            .filter(|other| other.operation_label == thread.operation_label)
            .count()
            != 1
        {
            continue;
        }
        let Some(Nominal { diameter, pitch }) = nominal(designation) else {
            continue;
        };
        result.insert(
            thread.operation_label.as_str(),
            SymbolicThread {
                face: cylinder_face(&groups, construction.point_mm(), diameter, &thread.id),
                diameter: Some(diameter),
                pitch: Some(pitch),
                standard: standard(thread.profile(), designation),
                mode: thread.mode().and_then(NonBlankString::new),
            },
        );
    }
    Ok(result)
}

fn standard(profile: Option<&str>, designation: &str) -> Option<StandardSize> {
    Some(StandardSize {
        standard: NonBlankString::new(profile?)?,
        kind: None,
        size: Some(Dimension::Literal(NonBlankString::new(designation)?)),
        class: None,
    })
}

/// The faces of the one cylinder at the construction point that fits inside
/// the thread.
fn cylinder_face(
    groups: &[PhysicalCylinder],
    point: [f64; 3],
    diameter: PositiveLength,
    native: &str,
) -> FaceOperand {
    let mut candidates = groups.iter().filter(|group| {
        let t = dot(point, group.axis);
        let foot = subtract(point, group.axis.map(|v| t * v));
        distance(foot, group.foot) <= EPS_AXIS_DISTANCE_MM
            && t >= group.interval[0] - EPS_AXIS_DISTANCE_MM
            && t <= group.interval[1] + EPS_AXIS_DISTANCE_MM
            && group.radius <= diameter.get() / 2.0 + EPS_NOMINAL_RADIUS_MM
    });
    match (candidates.next(), candidates.next()) {
        (Some(group), None) => FaceOperand::Resolved {
            faces: group.faces.clone(),
            native: native.to_owned(),
        },
        _ => FaceOperand::Unread,
    }
}

#[cfg(test)]
mod tests;
