// SPDX-License-Identifier: Apache-2.0
//! Sampled distances between trimmed body surfaces.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::Body;
use cadmpeg_ir::transform::Transform;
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
    chord: f64,
}

struct BodySurface<'a> {
    body: &'a Body,
    faces: Vec<&'a FaceId>,
    diagonal: Option<f64>,
}

#[derive(Debug)]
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

pub(super) fn classify_mesh(
    result: &Result<FaceMesh, Refusal>,
    options: &Options,
) -> (MeshStatus, Option<String>) {
    match result {
        Ok(mesh) if mesh.refinement_exhausted => (
            MeshStatus::Exhausted,
            Some(exhaustion_reason(mesh, options)),
        ),
        Ok(_) => (MeshStatus::Meshed, None),
        Err(refusal) => (MeshStatus::Refused, Some(refusal.reason().to_owned())),
    }
}

fn exhaustion_reason(mesh: &FaceMesh, options: &Options) -> String {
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
const PLACEMENT_SCALE_UNBOUNDED: &str =
    "the body placement stretches lengths outside the finite range";
const CORNER_OUTSIDE: &str = "a triangle corner is outside the face mesh";

fn body_scale(body: &Body) -> f64 {
    body.transform.map_or(1.0, Transform::largest_stretch)
}

fn local_options(base: Options, scale: f64) -> (Options, f64) {
    if scale == 0.0 {
        return (base, 0.0);
    }
    let local_chord = base.chord / scale;
    if local_chord > 0.0 && local_chord.is_finite() {
        (
            Options {
                chord: local_chord,
                ..base
            },
            local_chord * scale,
        )
    } else {
        (base, base.chord * scale)
    }
}

pub(super) fn faces_by_body(ir: &CadIr) -> BTreeMap<&str, Vec<&FaceId>> {
    let mut bodies: BTreeMap<&str, Vec<&FaceId>> = BTreeMap::new();
    for body in &ir.geometry.bodies {
        bodies.entry(body.id.as_str()).or_default();
    }
    let owners = ir.geometry.body_owners();
    for face in &ir.geometry.faces {
        if let Some(owned) = owners
            .of_face(face)
            .and_then(|body| bodies.get_mut(body.as_str()))
        {
            owned.push(&face.id);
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
    let scale = body_scale(body);
    if !scale.is_finite() {
        return Err(faces
            .iter()
            .map(|face_id| FaceFault {
                face: face_id.as_str().to_owned(),
                status: "unusable",
                reason: PLACEMENT_SCALE_UNBOUNDED.to_owned(),
            })
            .collect());
    }
    let (options, chord) = local_options(options, scale);
    let mut output = Mesh {
        points: Vec::new(),
        triangles: Vec::new(),
        deviation: 0.0,
        chord,
    };
    let mut faults = Vec::new();
    let mut tessellator = Tessellator::new(ir, options);
    let results = tessellator.faces(faces);
    for (&face_id, result) in faces.iter().zip(results) {
        let (status, reason) = classify_mesh(&result, &options);
        match (status, result) {
            (MeshStatus::Meshed, Ok(face)) => {
                if let Err(fault) = absorb_face(&mut output, body, scale, face_id, face) {
                    faults.push(fault);
                }
            }
            _ => faults.push(FaceFault {
                face: face_id.as_str().to_owned(),
                status: status.as_str(),
                reason: reason.unwrap_or_default(),
            }),
        }
    }
    if faults.is_empty() {
        Ok(output)
    } else {
        Err(faults)
    }
}

fn placed_points(body: &Body, positions: Vec<Point3>) -> Option<Vec<Point3>> {
    positions
        .into_iter()
        .map(|point| match body.transform {
            Some(transform) => transform
                .apply_point(point)
                .map(cadmpeg_ir::scalar::FinitePoint3::get),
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
    scale: f64,
    face_id: &FaceId,
    face: FaceMesh,
) -> Result<(), FaceFault> {
    let unusable = |reason: &str| FaceFault {
        face: face_id.as_str().to_owned(),
        status: "unusable",
        reason: reason.to_owned(),
    };
    let deviation = face.deviation * scale;
    if !deviation.is_finite() {
        return Err(unusable(PLACEMENT_SCALE_UNBOUNDED));
    }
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
    output.deviation = f64::max(output.deviation, deviation);
    output.points.append(&mut samples);
    output.triangles.append(&mut triangles);
    output.points.extend(points);
    Ok(())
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
    p.segment_distance(a, b)
        .min(p.segment_distance(b, c))
        .min(p.segment_distance(c, a))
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
            let west = left
                .checked_sub(1_usize)
                .map_or(f64::INFINITY, |prev| point.x - prefix[prev]);
            let east = boxes
                .get(right)
                .map_or(f64::INFINITY, |(bounds, _)| bounds[0].0 - point.x);
            if west.min(east) >= nearest {
                break;
            }
            let index = if west < east {
                let Some(next_left) = left.checked_sub(1_usize) else {
                    break;
                };
                left = next_left;
                left
            } else {
                let index = right;
                let Some(next_right) = right.checked_add(1_usize) else {
                    break;
                };
                right = next_right;
                index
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
    let left_bodies = body_surfaces(left.ir(), a);
    let right_bodies = body_surfaces(right.ir(), b);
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
        let mesh_a = mesh(left.ir(), body_a.body, &body_a.faces, tessellation);
        let mesh_b = mesh(right.ir(), body_b.body, &body_b.faces, tessellation);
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
        let tolerance = mesh_a.chord
            + mesh_b.chord
            + mesh_a.deviation
            + mesh_b.deviation
            + left.ir().tolerances.linear.get()
            + right.ir().tolerances.linear.get()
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
    use super::{
        absorb_face, body_scale, directed, local_options, triangle_distance, FaceMesh, Mesh,
        Point3, Transform,
    };
    use cadmpeg_ir::ids::{BodyId, FaceId};
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::topology::{Body, BodyKind};
    use cadmpeg_tessellate::Options;

    fn body_with(transform: Option<Transform>) -> Body {
        Body {
            transform,
            ..Body::new(
                BodyId::compose(
                    &cadmpeg_ir::identity_namespace!("test", "surface_diff", "body"),
                    0_usize,
                ),
                BodyKind::Solid,
            )
        }
    }

    #[test]
    fn directed_distance_matches_exhaustive_nearest_distances() {
        let p = |x, y| Point3::new(x, y, 0.0);
        let source = Mesh {
            points: vec![p(3., 0.), p(0., 0.), p(0.5, 0.5), p(8., 1.)],
            triangles: Vec::new(),
            deviation: 0.,
            chord: 0.,
        };
        let mut target = Mesh {
            points: Vec::new(),
            triangles: vec![
                [p(0., 0.); 3],
                [p(0., 0.), p(1., 0.), p(0., 1.)],
                [p(7., 1.); 3],
            ],
            deviation: 0.,
            chord: 0.,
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

    #[test]
    fn body_scale_tracks_largest_stretch_across_affine_cases() {
        assert_eq!(body_scale(&body_with(None)), 1.0);
        let reflection = Transform::affine([
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap();
        assert_eq!(body_scale(&body_with(Some(reflection))), 1.0);
        let scaled_reflection = Transform::affine([
            [-10.0, 0.0, 0.0, 0.0],
            [0.0, 10.0, 0.0, 0.0],
            [0.0, 0.0, 10.0, 0.0],
        ])
        .unwrap();
        assert!((body_scale(&body_with(Some(scaled_reflection))) - 10.0).abs() <= 1e-12);
        let nonuniform = Transform::affine([
            [10.0, 0.0, 0.0, 0.0],
            [0.0, 2.0, 0.0, 0.0],
            [0.0, 0.0, 0.5, 0.0],
        ])
        .unwrap();
        assert!((body_scale(&body_with(Some(nonuniform))) - 10.0).abs() <= 1e-12);
        let zero = Transform::affine([[0.0; 4]; 3]).unwrap();
        assert_eq!(body_scale(&body_with(Some(zero))), 0.0);
    }

    #[test]
    fn local_options_scales_chord_and_guards_degenerate_scales() {
        let base = Options {
            chord: 0.02,
            angle: 0.25,
            pcurve_tolerance: None,
            max_vertices: 50_000,
        };
        let (up, up_bound) = local_options(base, 10.0);
        assert!((up.chord - 0.002).abs() <= 1e-15);
        assert!((up_bound - 0.02).abs() <= 1e-15);
        assert_eq!(up.angle, base.angle);

        let (down, down_bound) = local_options(base, 0.1);
        assert!((down.chord - 0.2).abs() <= 1e-15);
        assert!((down_bound - 0.02).abs() <= 1e-15);

        let (zero, zero_bound) = local_options(base, 0.0);
        assert_eq!(zero.chord, base.chord);
        assert_eq!(zero_bound, 0.0);

        let (tiny, tiny_bound) = local_options(base, 1e-320);
        assert_eq!(tiny.chord, base.chord);
        assert!(tiny_bound.is_finite() && tiny_bound >= 0.0);
    }

    #[test]
    fn absorb_face_scales_deviation_and_rejects_overflow() {
        let face_id = FaceId::compose(
            &cadmpeg_ir::identity_namespace!("test", "surface_diff", "face"),
            0_usize,
        );
        let make_face = |deviation: f64| FaceMesh {
            positions: vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
            normals: vec![Vector3::new(0.0, 0.0, 1.0); 3],
            triangles: vec![[0, 1, 2]],
            coedges: Vec::new(),
            deviation,
            refinement_exhausted: false,
            fallback_normals: false,
            sense_reversed: false,
        };
        let mut out = Mesh {
            points: Vec::new(),
            triangles: Vec::new(),
            deviation: 0.0,
            chord: 0.02,
        };
        let scaled = Transform::affine([
            [10.0, 0.0, 0.0, 0.0],
            [0.0, 10.0, 0.0, 0.0],
            [0.0, 0.0, 10.0, 0.0],
        ])
        .unwrap();
        absorb_face(
            &mut out,
            &body_with(Some(scaled)),
            10.0,
            &face_id,
            make_face(0.003),
        )
        .unwrap();
        assert!((out.deviation - 0.03).abs() <= 1e-15);

        let mut down = Mesh {
            points: Vec::new(),
            triangles: Vec::new(),
            deviation: 0.0,
            chord: 0.02,
        };
        absorb_face(&mut down, &body_with(None), 0.1, &face_id, make_face(0.03)).unwrap();
        assert!((down.deviation - 0.003).abs() <= 1e-15);

        let mut overflow = Mesh {
            points: Vec::new(),
            triangles: Vec::new(),
            deviation: 0.0,
            chord: 0.02,
        };
        let err = absorb_face(
            &mut overflow,
            &body_with(None),
            1e200,
            &face_id,
            make_face(1e200),
        )
        .unwrap_err();
        assert_eq!(err.status, "unusable");
    }
}
