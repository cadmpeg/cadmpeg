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
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;
use cadmpeg_ir::topology::{Face, LoopBoundary, Sense};
use std::collections::BTreeMap;

const EPS_AXIS_DISTANCE_MM: f64 = 1.0e-6;
const EPS_NOMINAL_RADIUS_MM: f64 = 1.0e-7;
const EPS_AXIS_DIRECTION: f64 = 1.0e-10;

struct PhysicalCylinder {
    shell: ShellId,
    origin: Point3,
    axis: UnitVector3,
    radius: f64,
    interval: [f64; 2],
    faces: Vec<FaceId>,
    ambiguous: bool,
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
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
    let (size, thread) = designation.split_once('-')?;
    let (threads, family) = thread.split_once('_')?;
    if !matches!(family, "UNC" | "UNF") || !threads.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let threads = threads.parse::<u32>().ok()?;
    let inches = if let Some(number) = size.strip_prefix('#') {
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        0.060 + 0.013 * f64::from(number.parse::<u32>().ok()?)
    } else if let Some((numerator, denominator)) = size.split_once('/') {
        if !numerator.bytes().all(|b| b.is_ascii_digit())
            || !denominator.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        positive_decimal(numerator)? / positive_decimal(denominator)?
    } else {
        positive_decimal(size)?
    };
    Some(Nominal {
        diameter: PositiveLength::new(inches * 25.4)?,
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
                    if !cadmpeg_ir::topology::child_agrees(
                        boundary.id.as_str(),
                        coedge.id.as_str(),
                        coedge.owner_loop.as_str(),
                        ring.coedges().iter().map(cadmpeg_ir::ids::CoedgeId::as_str),
                    ) {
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
    let owners = cadmpeg_ir::topology::owners::BodyOwners::strict(&ir.geometry);
    let mut groups: Vec<PhysicalCylinder> = Vec::new();
    for face in &ir.geometry.faces {
        let Some(surface) = index.surfaces(face.surface.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            continue;
        };
        let Some(SolvedSurfaceGeometry::Cylinder(cylinder)) = surface.geometry.solved() else {
            continue;
        };
        let Some(body) = owners
            .of_face(face)
            .and_then(|id| index.bodies(id.as_str(), cadmpeg_ir::index::StandardIndex))
        else {
            continue;
        };
        if body.transform.is_some() {
            continue;
        }
        let unit_axis = *cylinder.frame().axis();
        let direction = unit_axis.as_raw();
        let axis = [direction.x, direction.y, direction.z];
        let origin = cylinder.origin().get();
        let Some(interval) = face_interval(ctx, &index, face, axis)? else {
            continue;
        };
        let radius = cylinder.radius().get();
        let matched = groups
            .iter_mut()
            .filter(|group| {
                let Some((sense, axis_distance)) = parallel::lines(
                    (group.origin, group.axis),
                    (origin, unit_axis),
                    EPS_AXIS_DIRECTION,
                ) else {
                    return false;
                };
                let aligned_interval = match sense {
                    Sense::Forward => interval,
                    Sense::Reversed => [-interval[1], -interval[0]],
                };
                group.shell == face.shell
                    && axis_distance <= EPS_AXIS_DISTANCE_MM
                    && (group.radius - radius).abs() <= EPS_NOMINAL_RADIUS_MM
                    && group
                        .interval
                        .iter()
                        .zip(aligned_interval)
                        .all(|(a, b)| (a - b).abs() <= EPS_AXIS_DISTANCE_MM)
            })
            .collect::<Vec<_>>();
        match matched.len() {
            0 => groups.push(PhysicalCylinder {
                shell: face.shell.clone(),
                origin,
                axis: unit_axis,
                radius,
                interval,
                faces: vec![face.id.clone()],
                ambiguous: false,
            }),
            1 => {
                for group in matched {
                    group.faces.push(face.id.clone());
                }
            }
            _ => {
                for group in matched {
                    group.ambiguous = true;
                }
            }
        }
    }
    Ok(groups)
}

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
        let parsed = nominal(designation);
        let (diameter, pitch, face) = match parsed {
            Some(Nominal { diameter, pitch }) => (
                Some(diameter),
                Some(pitch),
                cylinder_face(&groups, construction.point_mm(), diameter, &thread.id),
            ),
            None => (None, None, FaceOperand::Unread),
        };
        result.insert(
            thread.operation_label.as_str(),
            SymbolicThread {
                face,
                diameter,
                pitch,
                standard: standard(thread.profile(), designation),
                mode: thread.mode().and_then(NonBlankString::new),
            },
        );
    }
    Ok(result)
}

fn standard(profile: Option<&str>, designation: &str) -> Option<StandardSize> {
    Some(StandardSize {
        size: Some(Dimension::Literal(NonBlankString::new(designation)?)),
        ..StandardSize::new(NonBlankString::new(profile?)?)
    })
}

fn cylinder_face(
    groups: &[PhysicalCylinder],
    point: [f64; 3],
    diameter: PositiveLength,
    native: &str,
) -> FaceOperand {
    let point = Point3::new(point[0], point[1], point[2]);
    let candidates = groups.iter().filter(|group| {
        let axis = *group.axis.as_raw();
        let t = point.vector_from(Point3::new(0.0, 0.0, 0.0)).dot(axis);
        let axis_distance = point.vector_from(group.origin).cross(axis).norm();
        axis_distance <= EPS_AXIS_DISTANCE_MM
            && t >= group.interval[0] - EPS_AXIS_DISTANCE_MM
            && t <= group.interval[1] + EPS_AXIS_DISTANCE_MM
            && group.radius <= diameter.get() / 2.0 + EPS_NOMINAL_RADIUS_MM
    });
    match crate::om::unique_candidate(candidates) {
        Some(group) if !group.ambiguous => FaceOperand::Resolved {
            faces: group.faces.clone(),
            native: native.to_owned(),
        },
        _ => FaceOperand::Unread,
    }
}

#[cfg(test)]
mod tests;
