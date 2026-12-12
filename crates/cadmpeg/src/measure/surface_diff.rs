// SPDX-License-Identifier: Apache-2.0
//! Sampled distances between trimmed body surfaces.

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

fn faces<'a>(ir: &'a CadIr, body: &Body) -> Vec<&'a FaceId> {
    ir.geometry
        .faces
        .iter()
        .filter(|face| {
            ir.geometry.shells.iter().any(|shell| {
                shell.id == face.shell
                    && ir
                        .geometry
                        .regions
                        .iter()
                        .any(|region| region.id == shell.region && region.body == body.id)
            })
        })
        .map(|face| &face.id)
        .collect()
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
    a.points
        .iter()
        .map(|&p| {
            let mut nearest = f64::INFINITY;
            for &triangle in &b.triangles {
                if lower_bound(p, triangle) < nearest {
                    nearest = nearest.min(triangle_distance(p, triangle));
                }
            }
            nearest
        })
        .fold(0.0, f64::max)
}

pub(super) fn compare_surfaces(
    left: &LoadedDocument,
    right: &LoadedDocument,
    a: &MeasureReport,
    b: &MeasureReport,
    options: &CompareOptions,
    comparison: &mut Comparison,
) {
    for index in 0..comparison.pairs().len() {
        let pair = &comparison.pairs()[index];
        let Some(body_a) = left
            .ir
            .geometry
            .bodies
            .iter()
            .find(|body| body.id.as_str() == pair.a())
        else {
            continue;
        };
        let Some(body_b) = right
            .ir
            .geometry
            .bodies
            .iter()
            .find(|body| body.id.as_str() == pair.b())
        else {
            continue;
        };
        let faces_a = faces(&left.ir, body_a);
        let faces_b = faces(&right.ir, body_b);
        if faces_a.is_empty() || faces_b.is_empty() {
            continue;
        }
        let diagonal = |report: &MeasureReport, id: &str| {
            report
                .bodies()
                .iter()
                .find(|body| body.body() == id)
                .and_then(|body| body.bbox().measured())
                .map(|bbox| bbox.value().min.get().distance(bbox.value().max.get()))
        };
        let diag = diagonal(a, pair.a())
            .into_iter()
            .chain(diagonal(b, pair.b()))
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
            mesh(&left.ir, body_a, &faces_a, tessellation),
            mesh(&right.ir, body_b, &faces_b, tessellation),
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
