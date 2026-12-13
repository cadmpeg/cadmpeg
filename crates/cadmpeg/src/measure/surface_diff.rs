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
use cadmpeg_tessellate::{Options, Tessellator};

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

fn body_surfaces<'a>(ir: &'a CadIr, report: &MeasureReport) -> BTreeMap<&'a str, BodySurface<'a>> {
    let mut bodies = BTreeMap::new();
    for body in &ir.geometry.bodies {
        bodies
            .entry(body.id.as_str())
            .or_insert_with(|| BodySurface {
                body,
                faces: Vec::new(),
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

    // Duplicate parent IDs can give a face more than one body. Each gets the face once in arena order.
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
                if let Some(body) = bodies.get_mut(owner) {
                    body.faces.push(&face.id);
                }
            }
        }
    }
    bodies
}

fn mesh(ir: &CadIr, body: &Body, faces: &[&FaceId], options: Options) -> Option<Mesh> {
    let mut output = Mesh {
        points: Vec::new(),
        triangles: Vec::new(),
        deviation: 0.0,
    };
    let mut tessellator = Tessellator::new(ir, options);
    for result in tessellator.faces(faces) {
        let face = result.ok()?;
        if face.refinement_exhausted {
            return None;
        }
        output.deviation = f64::max(output.deviation, face.deviation);
        let points: Vec<_> = face
            .positions
            .into_iter()
            .map(|p| match body.transform {
                Some(t) => t.apply_point(p).map(cadmpeg_ir::units::FinitePoint3::get),
                None => Some(p),
            })
            .collect::<Option<_>>()?;
        for [a, b, c] in face.triangles {
            let triangle = [*points.get(a)?, *points.get(b)?, *points.get(c)?];
            output.points.push(Point3::new(
                (triangle[0].x + triangle[1].x + triangle[2].x) / 3.0,
                (triangle[0].y + triangle[1].y + triangle[2].y) / 3.0,
                (triangle[0].z + triangle[1].z + triangle[2].z) / 3.0,
            ));
            output.triangles.push(triangle);
        }
        output.points.extend(points);
    }
    Some(output)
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

fn lower_bound(p: Point3, triangle: [Point3; 3]) -> f64 {
    let coordinates = |p: Point3| [p.x, p.y, p.z];
    let p = coordinates(p);
    let [a, b, c] = triangle.map(coordinates);
    let delta = |i: usize| {
        (a[i].min(b[i]).min(c[i]) - p[i])
            .max(0.0)
            .max(p[i] - a[i].max(b[i]).max(c[i]))
    };
    delta(0).hypot(delta(1)).hypot(delta(2))
}

fn directed(a: &Mesh, b: &Mesh) -> f64 {
    let mut farthest = 0.0_f64;
    for &point in &a.points {
        let mut nearest = f64::INFINITY;
        for &triangle in &b.triangles {
            if lower_bound(point, triangle) < nearest {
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
) {
    if comparison.pairs().is_empty() {
        return;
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
        let (Some(mesh_a), Some(mesh_b)) = (
            mesh(&left.ir, body_a.body, &body_a.faces, tessellation),
            mesh(&right.ir, body_b.body, &body_b.faces, tessellation),
        ) else {
            comparison.add_inconclusive_cause(CompareCause::SurfaceUnverified);
            continue;
        };
        if mesh_a.triangles.is_empty() || mesh_b.triangles.is_empty() {
            comparison.add_inconclusive_cause(CompareCause::SurfaceUnverified);
            continue;
        }
        let distance = directed(&mesh_a, &mesh_b).max(directed(&mesh_b, &mesh_a));
        let tolerance = 2.0 * chord
            + mesh_a.deviation
            + mesh_b.deviation
            + left.ir.tolerances.linear.get()
            + right.ir.tolerances.linear.get()
            + options.relative_floor() * diag;
        comparison.record_surface_distance(index, distance, tolerance);
    }
}

#[cfg(test)]
mod tests {
    use super::{directed, triangle_distance, Mesh, Point3};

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
