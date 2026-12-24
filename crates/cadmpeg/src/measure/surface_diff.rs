// SPDX-License-Identifier: Apache-2.0
//! Sampled distances between trimmed body surfaces.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::Body;
use cadmpeg_ir::CadIr;
use cadmpeg_measure::compare::{CompareOptions, Comparison};
use cadmpeg_measure::reason::CompareCause;
use cadmpeg_measure::report::MeasureReport;
use cadmpeg_tessellate::{FaceMesh, Options, Refusal, Tessellator};
use serde::Serialize;

use super::mesh::MeshStatus;
use crate::application::document::LoadedDocument;

struct Mesh {
    points: Vec<Point3>,
    triangles: Vec<[Point3; 3]>,
    deviation: f64,
}

struct BodySurface<'a> {
    body: &'a Body,
    faces: Vec<&'a FaceId>,
    diagonal: Option<f64>,
}

struct FaceFault {
    face: String,
    status: &'static str,
    reason: String,
}

/// One face whose mesh `diff --geometry` could not use.
#[derive(Debug, Clone, Serialize)]
pub(super) struct SurfaceDiagnostic {
    pub(super) a: String,
    pub(super) b: String,
    pub(super) side: &'static str,
    pub(super) face: String,
    pub(super) status: &'static str,
    pub(super) reason: String,
}

/// Why refinement of `mesh` stopped before the chord and angle limits of
/// `options` were verified: the vertex limit of one face mesh, or a triangle
/// too small to split or an edge at its sample limit.
pub(super) fn exhaustion_reason(mesh: &FaceMesh, options: &Options) -> String {
    let limits = format!(
        "the chord {} and angle {} rad limits",
        crate::digits::number(options.chord),
        crate::digits::number(options.angle)
    );
    if mesh.positions.len() >= options.max_vertices {
        format!(
            "refinement reached the {}-vertex limit of one face mesh before {limits} were verified",
            options.max_vertices
        )
    } else {
        format!(
            "refinement stopped at a triangle too small to split or at an edge sample limit \
             before {limits} were verified"
        )
    }
}

const PLACEMENT_UNMAPPED: &str = "the body placement does not map a mesh vertex";
const CORNER_OUTSIDE: &str = "a triangle corner is outside the face mesh";

/// Faces of each body, in arena order.
///
/// Duplicate parent IDs can give a face more than one body. Each body gets the face once.
pub(super) fn faces_by_body(ir: &CadIr) -> BTreeMap<&str, Vec<&FaceId>> {
    let mut bodies: BTreeMap<&str, Vec<&FaceId>> = BTreeMap::new();
    for body in &ir.geometry.bodies {
        bodies.entry(body.id.as_str()).or_default();
    }
    let mut regions = BTreeMap::<_, BTreeSet<_>>::new();
    for region in &ir.geometry.regions {
        regions
            .entry(&region.id)
            .or_default()
            .insert(region.body.as_str());
    }
    let mut shells = BTreeMap::<_, BTreeSet<&str>>::new();
    for shell in &ir.geometry.shells {
        if let Some(owners) = regions.get(&shell.region) {
            shells
                .entry(&shell.id)
                .or_default()
                .extend(owners.iter().copied());
        }
    }
    for face in &ir.geometry.faces {
        if let Some(owners) = shells.get(&face.shell) {
            for &owner in owners {
                if let Some(owned) = bodies.get_mut(owner) {
                    owned.push(&face.id);
                }
            }
        }
    }
    bodies
}

fn body_surfaces<'a>(ir: &'a CadIr, report: &MeasureReport) -> BTreeMap<&'a str, BodySurface<'a>> {
    let owned = faces_by_body(ir);
    let mut bodies = BTreeMap::new();
    for body in &ir.geometry.bodies {
        let id = body.id.as_str();
        let faces = owned.get(id).cloned().unwrap_or_default();
        bodies.entry(id).or_insert_with(|| BodySurface {
            body,
            faces,
            diagonal: None,
        });
    }
    for row in report.bodies().iter().rev() {
        if let Some(body) = bodies.get_mut(row.body().as_str()) {
            body.diagonal = row
                .bbox()
                .measured()
                .map(|bbox| bbox.value().min.get().distance(bbox.value().max.get()));
        }
    }
    bodies
}

fn mesh(
    ir: &CadIr,
    body: &Body,
    faces: &[&FaceId],
    options: Options,
) -> Result<Mesh, Vec<FaceFault>> {
    let mut output = Mesh {
        points: Vec::new(),
        triangles: Vec::new(),
        deviation: 0.0,
    };
    let mut faults = Vec::new();
    let mut tessellator = Tessellator::new(ir, options);
    let results = tessellator.faces(faces);
    for (&face_id, result) in faces.iter().zip(results) {
        match result {
            Err(ref refusal) => faults.push(refused(face_id, refusal)),
            Ok(face) if face.refinement_exhausted => faults.push(FaceFault {
                face: face_id.as_str().to_owned(),
                status: MeshStatus::Exhausted.as_str(),
                reason: exhaustion_reason(&face, &options),
            }),
            Ok(face) => {
                if let Err(fault) = absorb_face(&mut output, body, face_id, face) {
                    faults.push(fault);
                }
            }
        }
    }
    if faults.is_empty() {
        Ok(output)
    } else {
        Err(faults)
    }
}

fn refused(face: &FaceId, refusal: &Refusal) -> FaceFault {
    FaceFault {
        face: face.as_str().to_owned(),
        status: MeshStatus::Refused.as_str(),
        reason: refusal.reason().to_owned(),
    }
}

fn placed_points(body: &Body, positions: Vec<Point3>) -> Option<Vec<Point3>> {
    positions
        .into_iter()
        .map(|point| match body.transform {
            Some(transform) => transform
                .apply_point(point)
                .map(cadmpeg_ir::units::FinitePoint3::get),
            None => Some(point),
        })
        .collect()
}

fn triangle_corners(points: &[Point3], [a, b, c]: [usize; 3]) -> Option<[Point3; 3]> {
    Some([*points.get(a)?, *points.get(b)?, *points.get(c)?])
}

fn absorb_face(
    output: &mut Mesh,
    body: &Body,
    face_id: &FaceId,
    face: FaceMesh,
) -> Result<(), FaceFault> {
    let unusable = |reason: &str| FaceFault {
        face: face_id.as_str().to_owned(),
        status: "unusable",
        reason: reason.to_owned(),
    };
    let Some(points) = placed_points(body, face.positions) else {
        return Err(unusable(PLACEMENT_UNMAPPED));
    };
    let mut samples = Vec::new();
    let mut triangles = Vec::new();
    for corners in face.triangles {
        let Some(triangle) = triangle_corners(&points, corners) else {
            return Err(unusable(CORNER_OUTSIDE));
        };
        samples.push(Point3::new(
            (triangle[0].x + triangle[1].x + triangle[2].x) / 3.0,
            (triangle[0].y + triangle[1].y + triangle[2].y) / 3.0,
            (triangle[0].z + triangle[1].z + triangle[2].z) / 3.0,
        ));
        triangles.push(triangle);
    }
    output.deviation = f64::max(output.deviation, face.deviation);
    output.points.append(&mut samples);
    output.triangles.append(&mut triangles);
    output.points.extend(points);
    Ok(())
}

fn segment_distance(p: Point3, a: Point3, b: Point3) -> f64 {
    let ab = b.vector_from(a);
    let denominator = ab.dot(ab);
    let t = if denominator > 0.0 {
        p.vector_from(a).dot(ab) / denominator
    } else {
        0.0
    };
    p.distance(a.translated(ab, t.clamp(0.0, 1.0)))
}

fn triangle_distance(p: Point3, [a, b, c]: [Point3; 3]) -> f64 {
    let ab = b.vector_from(a);
    let ac = c.vector_from(a);
    let ap = p.vector_from(a);
    let (d00, d01, d11, d20, d21) = (ab.dot(ab), ab.dot(ac), ac.dot(ac), ap.dot(ab), ap.dot(ac));
    let denom = d00 * d11 - d01 * d01;
    if denom > 0.0 {
        let along_ab = (d11 * d20 - d01 * d21) / denom;
        let along_ac = (d00 * d21 - d01 * d20) / denom;
        if along_ab >= 0.0 && along_ac >= 0.0 && along_ab + along_ac <= 1.0 {
            return p.distance(a.translated(ab, along_ab).translated(ac, along_ac));
        }
    }
    segment_distance(p, a, b)
        .min(segment_distance(p, b, c))
        .min(segment_distance(p, c, a))
}

fn directed(a: &Mesh, b: &Mesh) -> f64 {
    let mut boxes: Vec<_> = b
        .triangles
        .iter()
        .map(|triangle| {
            let [a, b, c] = triangle.map(|p| [p.x, p.y, p.z]);
            let bounds: [(f64, f64); 3] =
                std::array::from_fn(|i| (a[i].min(b[i]).min(c[i]), a[i].max(b[i]).max(c[i])));
            (bounds, triangle)
        })
        .collect();
    boxes.sort_unstable_by(|(a, _), (b, _)| a[0].0.total_cmp(&b[0].0));
    let mut max_x = f64::NEG_INFINITY;
    let prefix: Vec<_> = boxes
        .iter()
        .map(|(bounds, _)| {
            max_x = max_x.max(bounds[0].1);
            max_x
        })
        .collect();
    let mut farthest = 0.0_f64;
    for &point in &a.points {
        let mut nearest = f64::INFINITY;
        let mut left = boxes.partition_point(|(bounds, _)| bounds[0].0 < point.x);
        let mut right = left;
        loop {
            let west = if left > 0 {
                point.x - prefix[left - 1]
            } else {
                f64::INFINITY
            };
            let east = boxes
                .get(right)
                .map_or(f64::INFINITY, |(bounds, _)| bounds[0].0 - point.x);
            if west.min(east) >= nearest {
                break;
            }
            let index = if west < east {
                left -= 1;
                left
            } else {
                right += 1;
                right - 1
            };
            let (bounds, &triangle) = boxes[index];
            let delta = |i: usize, x: f64| (bounds[i].0 - x).max(0.0).max(x - bounds[i].1);
            let dx = delta(0, point.x);
            if dx < nearest && dx.hypot(delta(1, point.y)).hypot(delta(2, point.z)) < nearest {
                nearest = nearest.min(triangle_distance(point, triangle));
                if nearest <= farthest {
                    break;
                }
            }
        }
        farthest = farthest.max(nearest);
    }
    farthest
}

/// Sampled surface distances.
///
/// Each entry names a face the tessellator refused or exhausted, or whose
/// mesh could not be placed. A pair in that state, and a mesh with no
/// triangle, records `compare.surface-unverified`.
pub(super) fn compare_surfaces(
    left: &LoadedDocument,
    right: &LoadedDocument,
    a: &MeasureReport,
    b: &MeasureReport,
    options: &CompareOptions,
    comparison: &mut Comparison,
) -> Vec<SurfaceDiagnostic> {
    let mut diagnostics = Vec::new();
    if comparison.pairs().is_empty() {
        return diagnostics;
    }
    let left_bodies = body_surfaces(&left.ir, a);
    let right_bodies = body_surfaces(&right.ir, b);
    for index in 0..comparison.pairs().len() {
        let pair = &comparison.pairs()[index];
        let (Some(body_a), Some(body_b)) = (left_bodies.get(pair.a()), right_bodies.get(pair.b()))
        else {
            continue;
        };
        if body_a.faces.is_empty() || body_b.faces.is_empty() {
            continue;
        }
        let diag = body_a
            .diagonal
            .into_iter()
            .chain(body_b.diagonal)
            .fold(0.0, f64::max);
        let diag = if diag > 0.0 { diag } else { 10.0 };
        let chord = (diag * 1e-3).clamp(1e-3, 1.0);
        let tessellation = Options {
            chord,
            angle: 0.25,
            pcurve_tolerance: None,
            max_vertices: 50_000,
        };
        let pair_a = pair.a().to_owned();
        let pair_b = pair.b().to_owned();
        let mesh_a = mesh(&left.ir, body_a.body, &body_a.faces, tessellation);
        let mesh_b = mesh(&right.ir, body_b.body, &body_b.faces, tessellation);
        record_faults(&mut diagnostics, &pair_a, &pair_b, "a", &mesh_a);
        record_faults(&mut diagnostics, &pair_a, &pair_b, "b", &mesh_b);
        let (Ok(mesh_a), Ok(mesh_b)) = (&mesh_a, &mesh_b) else {
            comparison.add_inconclusive_cause(CompareCause::SurfaceUnverified);
            continue;
        };
        if mesh_a.triangles.is_empty() || mesh_b.triangles.is_empty() {
            comparison.add_inconclusive_cause(CompareCause::SurfaceUnverified);
            continue;
        }
        let distance = directed(mesh_a, mesh_b).max(directed(mesh_b, mesh_a));
        let tolerance = 2.0 * chord
            + mesh_a.deviation
            + mesh_b.deviation
            + left.ir.tolerances.linear.get()
            + right.ir.tolerances.linear.get()
            + options.relative_floor() * diag;
        comparison.record_surface_distance(index, distance, tolerance);
    }
    diagnostics
}

fn record_faults(
    diagnostics: &mut Vec<SurfaceDiagnostic>,
    pair_a: &str,
    pair_b: &str,
    side: &'static str,
    result: &Result<Mesh, Vec<FaceFault>>,
) {
    let Err(faults) = result else {
        return;
    };
    for fault in faults {
        diagnostics.push(SurfaceDiagnostic {
            a: pair_a.to_owned(),
            b: pair_b.to_owned(),
            side,
            face: fault.face.clone(),
            status: fault.status,
            reason: fault.reason.clone(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{directed, exhaustion_reason, triangle_distance, FaceMesh, Mesh, Options, Point3};

    #[test]
    fn an_exhausted_face_names_the_limit_that_stopped_refinement() {
        let options = Options {
            chord: 0.01,
            angle: 0.25,
            max_vertices: 4,
            ..Options::default()
        };
        let mesh = |vertices: usize| FaceMesh {
            positions: vec![Point3::new(0.0, 0.0, 0.0); vertices],
            normals: Vec::new(),
            triangles: Vec::new(),
            coedges: Vec::new(),
            deviation: 0.0,
            refinement_exhausted: true,
        };
        assert_eq!(
            exhaustion_reason(&mesh(4), &options),
            "refinement reached the 4-vertex limit of one face mesh before the chord 0.01 \
             and angle 0.25 rad limits were verified"
        );
        assert_eq!(
            exhaustion_reason(&mesh(3), &options),
            "refinement stopped at a triangle too small to split or at an edge sample limit \
             before the chord 0.01 and angle 0.25 rad limits were verified"
        );
    }

    #[test]
    fn directed_distance_matches_exhaustive_nearest_distances() {
        let p = |x, y| Point3::new(x, y, 0.0);
        let source = Mesh {
            points: vec![p(3., 0.), p(0., 0.), p(0.5, 0.5), p(8., 1.)],
            triangles: Vec::new(),
            deviation: 0.,
        };
        let mut target = Mesh {
            points: Vec::new(),
            triangles: vec![
                [p(0., 0.); 3],
                [p(0., 0.), p(1., 0.), p(0., 1.)],
                [p(7., 1.); 3],
            ],
            deviation: 0.,
        };
        let expected = source
            .points
            .iter()
            .map(|&point| {
                target
                    .triangles
                    .iter()
                    .map(|&triangle| triangle_distance(point, triangle))
                    .fold(f64::INFINITY, f64::min)
            })
            .fold(0.0, f64::max);
        assert_eq!(directed(&source, &target).to_bits(), expected.to_bits());
        target.triangles.reverse();
        assert_eq!(directed(&source, &target).to_bits(), expected.to_bits());
    }
}
