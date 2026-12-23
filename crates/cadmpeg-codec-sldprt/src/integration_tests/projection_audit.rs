// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry as S;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point3;

fn distance(
    index: &ModelIndex<'_>,
    surface: &cadmpeg_ir::ids::SurfaceId,
    point: Point3,
) -> Option<f64> {
    let geometry = &index
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|carrier| &carrier.id == surface)?
        .geometry;
    if let Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(nurbs)) = geometry.solved() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, WorkBudget};
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (context, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).ok()?;
        let budget = WorkBudget::new(1_000_000);
        let uv = eval::nurbs_surface_parameter_near_point(
            EvaluationAdmission::Standard,
            nurbs,
            point,
            None,
        )
        .ok()
        .flatten()
        .or_else(|| {
            eval::nurbs_surface_closest_parameter_with_budget(&context, nurbs, point, None, &budget)
                .ok()
                .flatten()
        })?
        .get();
        let image = eval::model_surface_point_by_id(
            EvaluationAdmission::Standard,
            index,
            surface,
            uv.u,
            uv.v,
        )
        .ok()?
        .get();
        return Some(point.vector_from(image).norm());
    }
    let mut best = f64::INFINITY;
    for u in [-6.0, -1.0, 0.0, 0.5, 1.0, 6.0] {
        for v in [-6.0, -1.0, 0.0, 0.5, 1.0, 6.0] {
            let (mut u, mut v) = (u, v);
            for _ in 0..48 {
                let Ok(jet) = eval::model_surface_partials_by_id(
                    EvaluationAdmission::Standard,
                    index,
                    surface,
                    u,
                    v,
                ) else {
                    break;
                };
                let jet = jet.into_raw();
                let residual = point.vector_from(jet.point);
                best = best.min(residual.norm());
                let uu = jet.du.dot(jet.du);
                let uv = jet.du.dot(jet.dv);
                let vv = jet.dv.dot(jet.dv);
                let det = uu * vv - uv * uv;
                if !det.is_finite() || det <= f64::EPSILON * uu * vv {
                    break;
                }
                let along_u = residual.dot(jet.du);
                let along_v = residual.dot(jet.dv);
                let du = (vv * along_u - uv * along_v) / det;
                let dv = (uu * along_v - uv * along_u) / det;
                let mut accepted = false;
                for scale in [1.0, 0.5, 0.25, 0.125, 0.0625] {
                    let (next_u, next_v) = (u + scale * du, v + scale * dv);
                    if let Ok(next) = eval::model_surface_point_by_id(
                        EvaluationAdmission::Standard,
                        index,
                        surface,
                        next_u,
                        next_v,
                    ) {
                        if point.vector_from(next.get()).norm() < residual.norm() {
                            u = next_u;
                            v = next_v;
                            accepted = true;
                            break;
                        }
                    }
                }
                if !accepted {
                    break;
                }
            }
        }
    }
    best.is_finite().then_some(best)
}

fn curve_period(curve: &cadmpeg_ir::geometry::SolvedCurveGeometry) -> Option<f64> {
    use cadmpeg_ir::geometry::SolvedCurveGeometry as C;
    match curve {
        C::Circle(_) | C::Ellipse(_) => Some(std::f64::consts::TAU),
        C::Nurbs(nurbs) if nurbs.periodic() => {
            eval::nurbs_curve_parameter_domain(nurbs).map(|domain| domain.upper() - domain.lower())
        }
        C::Transformed(placed) => curve_period(placed.basis()),
        _ => None,
    }
}

fn edge_range(index: &ModelIndex<'_>, edge: &cadmpeg_ir::topology::Edge) -> Option<[f64; 2]> {
    if let Some(range) = edge.param_range() {
        return Some(range.get());
    }
    let curve_id = edge.curve()?;
    let curve = index
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| &curve.id == curve_id)?;
    let domain = curve
        .parameter_range
        .or_else(|| {
            curve
                .geometry
                .solved()
                .and_then(cadmpeg_ir::geometry::SolvedCurveGeometry::closed_traversal_range)
        })
        .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints);
    let Some(ends) = &edge.ends else {
        return domain;
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (context, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).ok()?;
    let tolerance = edge.tolerance.map_or(
        index.ir().tolerances.linear.get(),
        cadmpeg_ir::scalar::PositiveLength::get,
    );
    let inverse = |vertex: &cadmpeg_ir::ids::VertexId, seed| {
        let point = index.vertex_position(vertex.as_str())?.0;
        Some(
            eval::model_curve_parameter_near_point_in_index_with_tolerance(
                &context, index, curve_id, point, seed, tolerance,
            )
            .ok()??
            .get(),
        )
    };
    let seeds = domain.unwrap_or([0.0, 1.0]);
    let start = inverse(&ends.start, seeds[0])?;
    if let Some(period) = curve.geometry.solved().and_then(curve_period) {
        if ends.start == ends.end {
            return Some([start, start + period]);
        }
        let end = inverse(&ends.end, seeds[1])?;
        let span = (end - start).rem_euclid(period);
        return (span > 0.0).then_some([start, start + span]);
    }
    if ends.start == ends.end {
        return domain;
    }
    let end = inverse(&ends.end, seeds[1])?;
    (start != end).then_some([start, end])
}

#[derive(Default)]
struct AuditGroup {
    uses: usize,
    failed: usize,
    above: [usize; 3],
    faces: std::collections::BTreeSet<cadmpeg_ir::ids::FaceId>,
    affected: std::collections::BTreeSet<cadmpeg_ir::ids::FaceId>,
}

fn surface_group(surface: &cadmpeg_ir::geometry::SurfaceGeometry) -> String {
    let kind = match surface.solved() {
        Some(S::Plane(_)) => "plane".to_owned(),
        Some(S::Cylinder(_)) => "cylinder".to_owned(),
        Some(S::Cone(_)) => "cone".to_owned(),
        Some(S::Sphere(_)) => "sphere".to_owned(),
        Some(S::Torus(_)) => "torus".to_owned(),
        Some(S::Nurbs(nurbs)) => format!(
            "nurbs_degree_{}x{}_poles_{}x{}_rational_{}",
            nurbs.u_degree(),
            nurbs.v_degree(),
            nurbs.u_count(),
            nurbs.v_count(),
            usize::from(nurbs.weight(0, 0).is_some())
        ),
        _ => "other".to_owned(),
    };
    let form = if surface.procedural_construction().is_some() {
        "procedural"
    } else {
        "solved"
    };
    format!("{form}/{kind}")
}

#[test]
#[ignore = "requires CADMPEG_AUDIT_IR pointing to CADIR JSON"]
fn projection_audit() {
    let bytes = std::fs::read_to_string(std::env::var_os("CADMPEG_AUDIT_IR").expect("CADIR path"))
        .expect("read CADIR");
    let ir = cadmpeg_ir::CadIr::from_json(&bytes).expect("CADIR");
    let index = ModelIndex::build(&ir);
    println!(
        "missing_curves={} missing_ranges={} local_use_curves={}",
        ir.geometry
            .edges
            .iter()
            .filter(|edge| edge.curve().is_none())
            .count(),
        ir.geometry
            .edges
            .iter()
            .filter(|edge| edge.param_range().is_none())
            .count(),
        ir.geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.use_curve.is_some())
            .count()
    );
    let mut uses = 0usize;
    let mut failed = 0usize;
    let mut above = [0usize; 3];
    let mut unpaired = 0usize;
    let mut affected_faces = std::collections::BTreeSet::new();
    let mut groups = std::collections::BTreeMap::<String, AuditGroup>::new();
    for edge in &ir.geometry.edges {
        let coedges: Vec<_> = ir
            .geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.edge == edge.id)
            .collect();
        if coedges.len() != 2 {
            unpaired += 1;
        }
        for coedge in coedges {
            uses += 1;
            let lp = ir
                .geometry
                .loops
                .iter()
                .find(|lp| lp.id == coedge.owner_loop)
                .expect("loop");
            let face = ir
                .geometry
                .faces
                .iter()
                .find(|face| face.id == lp.face)
                .expect("face");
            let surface = ir
                .geometry
                .surfaces
                .iter()
                .find(|surface| surface.id == face.surface)
                .expect("surface");
            let group = groups.entry(surface_group(&surface.geometry)).or_default();
            group.uses += 1;
            group.faces.insert(face.id.clone());
            let (Some(curve), Some(range)) = (edge.curve(), edge_range(&index, edge)) else {
                failed += 1;
                group.failed += 1;
                continue;
            };
            let mut maximum: f64 = 0.0;
            let mut complete = true;
            for sample in 0..33 {
                let t = range[0] + (range[1] - range[0]) * f64::from(sample) / 32.0;
                let candidate =
                    eval::model_curve_point_by_id(EvaluationAdmission::Standard, &index, curve, t)
                        .ok()
                        .and_then(|point| distance(&index, &face.surface, point.get()));
                if let Some(d) = candidate {
                    maximum = maximum.max(d);
                } else {
                    complete = false;
                }
            }
            if maximum > 1.0e-4 {
                affected_faces.insert(&face.id);
                group.affected.insert(face.id.clone());
            }
            if !complete {
                failed += 1;
                group.failed += 1;
            }
            for (count, threshold) in group.above.iter_mut().zip([1e-6, 1e-4, 1e-3]) {
                *count += usize::from(maximum > threshold);
            }
            for (count, threshold) in above.iter_mut().zip([1e-6, 1e-4, 1e-3]) {
                *count += usize::from(maximum > threshold);
            }
        }
    }
    for shell in &ir.geometry.shells {
        let faces: Vec<_> = ir
            .geometry
            .faces
            .iter()
            .filter(|face| face.shell == shell.id)
            .collect();
        let above = faces
            .iter()
            .filter(|face| affected_faces.contains(&face.id))
            .count();
        println!("shell_faces={} faces_above_1e4={above}", faces.len());
    }
    for (kind, group) in groups {
        println!(
            "group={kind} uses={} failed={} above_1e6={} above_1e4={} above_1e3={} faces={} faces_above_1e4={}",
            group.uses, group.failed, group.above[0], group.above[1], group.above[2], group.faces.len(), group.affected.len(),
        );
    }
    println!(
        "faces={} edges={} uses={} unpaired={} failed={} above_1e6={} above_1e4={} above_1e3={}",
        ir.geometry.faces.len(),
        ir.geometry.edges.len(),
        uses,
        unpaired,
        failed,
        above[0],
        above[1],
        above[2]
    );
}

#[test]
fn boundary_edges_have_a_named_shell_loss() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    let bytes = crate::test_support::container::sldprt_with_body(
        &crate::test_support::parasolid::triangle_body(),
    );
    let decoded = crate::SldprtCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode triangle");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "topology.shell-edge-unpaired"));
}

#[test]
fn planar_projection_measures_normal_distance() {
    let ir = cadmpeg_test_support::solids::source_less_cube();
    let index = ModelIndex::build(&ir);
    let face = ir.geometry.faces.first().expect("cube face");
    let jet = eval::model_surface_partials_by_id(
        EvaluationAdmission::Standard,
        &index,
        &face.surface,
        0.5,
        0.5,
    )
    .expect("plane partials")
    .into_raw();
    let normal = jet.du.cross(jet.dv);
    let point = jet.point.translated(normal, 0.25 / normal.norm());
    let measured = distance(&index, &face.surface, point).expect("projection");
    assert!((measured - 0.25).abs() < 1e-9);
}

#[test]
fn periodic_edge_range_crosses_the_parameter_seam() {
    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::Vector3;
    let mut ir = cadmpeg_test_support::solids::source_less_cube();
    let edge = ir.geometry.edges[0].clone();
    let curve = ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| Some(&curve.id) == edge.curve())
        .unwrap();
    curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .unwrap(),
    ));
    for (vertex, angle) in [
        (edge.start().unwrap(), -0.1_f64),
        (edge.end().unwrap(), 0.1_f64),
    ] {
        let vertex = ir
            .geometry
            .vertices
            .iter()
            .find(|candidate| &candidate.id == vertex)
            .unwrap();
        let point = ir
            .geometry
            .points
            .iter_mut()
            .find(|point| point.id == vertex.point)
            .unwrap();
        point.set_position(
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(angle.cos(), angle.sin(), 0.0))
                .unwrap(),
        );
    }
    let index = ModelIndex::build(&ir);
    let [start, end] = edge_range(&index, &edge).unwrap();
    assert!((end - start - 0.2).abs() < 1.0e-9);
    let midpoint = eval::model_curve_point_by_id(
        EvaluationAdmission::Standard,
        &index,
        edge.curve().unwrap(),
        start.midpoint(end),
    )
    .unwrap()
    .get();
    assert!((midpoint.x - 1.0).abs() < 1.0e-9);
    assert!(midpoint.y.abs() < 1.0e-9);
}
