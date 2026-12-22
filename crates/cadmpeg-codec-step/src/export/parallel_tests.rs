// SPDX-License-Identifier: Apache-2.0
//! Equivalence, topological-sharing, refusal, and schema tests for the two-stage parallel STEP emitter.

use std::collections::HashSet;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::nurbs::{
    NurbsCurve, NurbsPoles3, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes,
};
use cadmpeg_ir::geometry::pcurve::{
    LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles,
};
use cadmpeg_ir::geometry::procedural_curves::{DirectedParameterRange, ProceduralCurveDefinition};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::SumSurfaceConstruction;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralCurveId,
    ProceduralSurfaceId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{
    Body, BodyKind, EdgeEnds, FaceLoops, IncreasingParameterInterval, LoopBoundary, LoopRing,
    ParameterInterval, PcurveUse, Point, Region,
};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::CadIr;

use super::{write_step_outcome_with_workers, write_step_outcome_with_workers_and_pole_budget};
use crate::loss::StepLossCode;
use crate::options::{StepSchema, StepWriteOptions};
use crate::test_support::write_context;

fn write_with_workers(
    ir: &CadIr,
    schema: StepSchema,
    workers: usize,
    ctx: &DecodeContext<'_>,
) -> Result<(Vec<u8>, super::StepWriteOutcome), cadmpeg_core::CodecError> {
    let mut bytes = Vec::new();
    let outcome = write_step_outcome_with_workers(
        ir,
        &mut bytes,
        schema,
        &StepWriteOptions::default(),
        HashSet::new(),
        ctx,
        workers,
    )?;
    Ok((bytes, outcome))
}

fn write_with_workers_and_pole_budget(
    ir: &CadIr,
    schema: StepSchema,
    workers: usize,
    pole_budget: usize,
    ctx: &DecodeContext<'_>,
) -> Result<(Vec<u8>, super::StepWriteOutcome), cadmpeg_core::CodecError> {
    let mut bytes = Vec::new();
    let outcome = write_step_outcome_with_workers_and_pole_budget(
        ir,
        &mut bytes,
        schema,
        &StepWriteOptions::default(),
        ctx,
        workers,
        pole_budget,
    )?;
    Ok((bytes, outcome))
}

fn assert_serial_parallel_identical(ir: &CadIr, schema: StepSchema) {
    let ctx = write_context();
    let (serial_bytes, serial_outcome) = write_with_workers(ir, schema, 1, ctx).expect("serial");
    let (par_bytes, par_outcome) = write_with_workers(ir, schema, 4, ctx).expect("parallel");
    assert_eq!(
        par_bytes, serial_bytes,
        "STEP output differed between serial (1T) and parallel (4T) for schema {schema:?}"
    );
    assert_eq!(par_outcome.census, serial_outcome.census);
    assert_eq!(par_outcome.losses.len(), serial_outcome.losses.len());
    for (p, s) in par_outcome.losses.iter().zip(&serial_outcome.losses) {
        assert_eq!(p.code, s.code);
        assert_eq!(p.message, s.message);
    }
    assert_eq!(par_outcome.notes, serial_outcome.notes);
}

/// Tiles `count` bodies/regions while sharing edge, vertex, point, curve, and
/// surface carriers between pairs of regions so cross-chunk external references
/// are exercised across all carrier kinds.
fn multi_region_shared_carriers_ir(count: usize, share_full_carriers: bool) -> CadIr {
    let mut base = cadmpeg_ir::examples::unit_cube().expect("unit_cube");
    let template = base.geometry.clone();
    base.geometry.bodies.clear();
    base.geometry.regions.clear();
    base.geometry.shells.clear();
    base.geometry.faces.clear();
    base.geometry.loops.clear();
    base.geometry.coedges.clear();
    base.geometry.edges.clear();
    base.geometry.vertices.clear();
    base.geometry.points.clear();
    base.geometry.surfaces.clear();
    base.geometry.curves.clear();
    base.geometry.pcurves.clear();

    for i in 0..count {
        let tag = format!("k{i}");
        let share_prev = i > 0 && i % 2 == 1;
        let prev_tag = if i > 0 {
            format!("k{}", i - 1)
        } else {
            String::new()
        };

        let body_id = BodyId::mint(format!("test:model:body#{tag}")).unwrap();
        let region_id = RegionId::mint(format!("test:model:region#{tag}")).unwrap();
        let shell_id = ShellId::mint(format!("test:model:shell#{tag}")).unwrap();

        let face_map = |id: &FaceId| FaceId::mint(format!("{}_{tag}", id.as_str())).unwrap();
        let loop_map = |id: &LoopId| LoopId::mint(format!("{}_{tag}", id.as_str())).unwrap();
        let coedge_map = |id: &CoedgeId| CoedgeId::mint(format!("{}_{tag}", id.as_str())).unwrap();
        let edge_map = |id: &EdgeId| {
            let suffix = if share_prev { &prev_tag } else { &tag };
            EdgeId::mint(format!("{}_{suffix}", id.as_str())).unwrap()
        };
        let vertex_map = |id: &VertexId| {
            let suffix = if share_prev && (share_full_carriers || id == &template.vertices[0].id) {
                &prev_tag
            } else {
                &tag
            };
            VertexId::mint(format!("{}_{suffix}", id.as_str())).unwrap()
        };
        let point_map = |id: &PointId| {
            let suffix = if share_prev && (share_full_carriers || id == &template.points[0].id) {
                &prev_tag
            } else {
                &tag
            };
            PointId::mint(format!("{}_{suffix}", id.as_str())).unwrap()
        };
        let surface_map = |id: &SurfaceId| {
            let suffix = if share_prev { &prev_tag } else { &tag };
            SurfaceId::mint(format!("{}_{suffix}", id.as_str())).unwrap()
        };
        let curve_map = |id: &CurveId| {
            let suffix = if share_prev { &prev_tag } else { &tag };
            CurveId::mint(format!("{}_{suffix}", id.as_str())).unwrap()
        };
        let pcurve_map = |id: &PcurveId| PcurveId::mint(format!("{}_{tag}", id.as_str())).unwrap();

        base.geometry.bodies.push(Body {
            id: body_id.clone(),
            kind: BodyKind::Solid,
            name: Some(format!("Block_{i}")),
            ..template.bodies[0].clone()
        });
        base.geometry.regions.push(Region::new(
            region_id.clone(),
            body_id,
            vec![shell_id.clone()],
        ));
        let mut sh = template.shells[0].clone();
        sh.id = shell_id.clone();
        sh.region = region_id;
        base.geometry.shells.push(sh);

        for f in &template.faces {
            let mut f = f.clone();
            f.id = face_map(&f.id);
            f.shell = shell_id.clone();
            f.surface = surface_map(&f.surface);
            f.loops = FaceLoops::Unspecified {
                loops: f.loops.stated().map(loop_map).collect(),
            };
            base.geometry.faces.push(f);
        }
        for l in &template.loops {
            let mut l = l.clone();
            l.id = loop_map(&l.id);
            l.face = face_map(&l.face);
            l.boundary = match &l.boundary {
                LoopBoundary::Ring(ring) => LoopBoundary::Ring(
                    LoopRing::new(ring.coedges().iter().map(coedge_map).collect(), Vec::new())
                        .unwrap(),
                ),
                LoopBoundary::Vertex { vertex, pcurves } => LoopBoundary::Vertex {
                    vertex: vertex_map(vertex),
                    pcurves: pcurves
                        .iter()
                        .map(|p| PcurveUse {
                            pcurve: pcurve_map(&p.pcurve),
                            ..p.clone()
                        })
                        .collect(),
                },
            };
            base.geometry.loops.push(l);
        }
        for c in &template.coedges {
            let mut c = c.clone();
            c.id = coedge_map(&c.id);
            c.edge = edge_map(&c.edge);
            c.radial_next = coedge_map(&c.radial_next);
            c.pcurves = c
                .pcurves
                .iter()
                .map(|p| PcurveUse {
                    pcurve: pcurve_map(&p.pcurve),
                    ..p.clone()
                })
                .collect();
            base.geometry.coedges.push(c);
        }
        for e in &template.edges {
            let eid = edge_map(&e.id);
            if base
                .geometry
                .edges
                .iter()
                .any(|existing| existing.id == eid)
            {
                continue;
            }
            let mut e = e.clone();
            e.id = eid;
            e.ends = e.ends.as_ref().map(|ends| EdgeEnds {
                start: vertex_map(&ends.start),
                end: vertex_map(&ends.end),
            });
            e.set_curve(e.curve().map(curve_map)).unwrap();
            base.geometry.edges.push(e);
        }
        for v in &template.vertices {
            let vid = vertex_map(&v.id);
            if base
                .geometry
                .vertices
                .iter()
                .any(|existing| existing.id == vid)
            {
                continue;
            }
            let mut v = v.clone();
            v.id = vid;
            v.point = point_map(&v.point);
            base.geometry.vertices.push(v);
        }
        for p in &template.points {
            let pid = point_map(&p.id);
            if base
                .geometry
                .points
                .iter()
                .any(|existing| existing.id == pid)
            {
                continue;
            }
            let mut p = p.clone();
            p.id = pid;
            base.geometry.points.push(p);
        }
        if !share_prev {
            for s in &template.surfaces {
                let mut s = s.clone();
                s.id = surface_map(&s.id);
                base.geometry.surfaces.push(s);
            }
            for c in &template.curves {
                let mut c = c.clone();
                c.id = curve_map(&c.id);
                base.geometry.curves.push(c);
            }
        }
        for pc in &template.pcurves {
            let mut pc = pc.clone();
            pc.id = pcurve_map(&pc.id);
            base.geometry.pcurves.push(pc);
        }
    }
    base
}

/// Combines `count` blocks into ONE single shell (`6 * count` faces > 48 chunk
/// size), sharing vertices, edges, curves, and surfaces across slice boundaries
/// so intra-shell chunking exercises external refs, edge pcurve surface refs,
/// and exact deterministic entity `#id` numbering.
fn single_shell_shared_blocks_ir(count: usize) -> CadIr {
    let mut base = multi_region_shared_carriers_ir(count, true);
    let first_shell = base.geometry.shells[0].id.clone();
    for f in &mut base.geometry.faces {
        f.shell = first_shell.clone();
    }
    base.geometry.bodies.truncate(1);
    base.geometry.regions.truncate(1);
    base.geometry.shells.truncate(1);
    base.geometry.regions[0].set_shells(vec![first_shell]);
    base
}

#[test]
fn multi_region_shared_carriers_match_serial_across_all_schemas() {
    let ir = multi_region_shared_carriers_ir(16, true);
    assert!(ir.geometry.faces.len() >= 96);
    for schema in [
        StepSchema::Ap203Edition1,
        StepSchema::Ap203Edition2,
        StepSchema::Ap214,
        StepSchema::Ap242Edition1,
        StepSchema::Ap242Edition2,
        StepSchema::Ap242Edition3,
    ] {
        assert_serial_parallel_identical(&ir, schema);
    }
    let ctx = write_context();
    let (par_bytes, par_outcome) =
        write_with_workers(&ir, StepSchema::Ap214, 4, ctx).expect("parallel");
    let text = String::from_utf8(par_bytes).unwrap();
    assert_eq!(text.matches("MANIFOLD_SOLID_BREP(").count(), 16);
    assert_eq!(text.matches("CLOSED_SHELL(").count(), 16);
    assert!(
        par_outcome.losses.is_empty(),
        "unexpected losses: {:?}",
        par_outcome
            .losses
            .iter()
            .map(|l| &l.message)
            .collect::<Vec<_>>()
    );
}

#[test]
fn loss_interleaving_across_parallel_slices_matches_serial() {
    let ir = multi_region_shared_carriers_ir(16, false);
    assert_serial_parallel_identical(&ir, StepSchema::Ap214);
}

#[test]
fn single_large_shell_cross_slice_sharing_matches_serial() {
    let ir = single_shell_shared_blocks_ir(14);
    assert!(ir.geometry.faces.len() >= 84);
    for schema in [StepSchema::Ap214, StepSchema::Ap242Edition2] {
        assert_serial_parallel_identical(&ir, schema);
    }
}

#[test]
fn shared_edge_pcurves_and_coincident_open_edge_match_serial() {
    let mut ir = single_shell_shared_blocks_ir(14);
    let pcurve_id = PcurveId::mint("test:model:pcurve#shared").unwrap();
    let line = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
    );
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry: line,
        metadata: PcurveMetadata::default(),
    });
    for coedge in ir.geometry.coedges.iter_mut().step_by(5) {
        coedge.pcurves.push(PcurveUse {
            pcurve: pcurve_id.clone(),
            isoparametric: None,
            parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
        });
    }
    // Inject a coincident-endpoint open edge in a late face to trigger the
    // unsplit-open-edge / midpoint fallback deterministically across slices.
    let target_edge_id = ir.geometry.coedges[ir.geometry.coedges.len() - 1]
        .edge
        .clone();
    if let Some(edge) = ir
        .geometry
        .edges
        .iter_mut()
        .find(|e| e.id == target_edge_id)
    {
        if let Some(ends) = &edge.ends {
            let start_pt = ir
                .geometry
                .vertices
                .iter()
                .find(|v| v.id == ends.start)
                .map(|v| v.point.clone());
            if let (Some(start_pt), Some(end_vertex)) = (
                start_pt,
                ir.geometry.vertices.iter().find(|v| v.id == ends.end),
            ) {
                let end_pt_id = end_vertex.point.clone();
                let start_coords = ir
                    .geometry
                    .points
                    .iter()
                    .find(|p| p.id == start_pt)
                    .map(Point::position);
                if let (Some(pos), Some(end_pt)) = (
                    start_coords,
                    ir.geometry.points.iter_mut().find(|p| p.id == end_pt_id),
                ) {
                    *end_pt = Point::new(end_pt_id, pos, None);
                }
            }
        }
    }
    assert_serial_parallel_identical(&ir, StepSchema::Ap214);
}

#[test]
fn non_finite_carrier_cascade_matches_serial_in_parallel_chunks() {
    let mut ir = multi_region_shared_carriers_ir(14, true);
    // Drop one edge's curve in a late block so parallel chunk loss reporting,
    // fallback recovery, and census cascade match serial execution.
    let late_edge = ir.geometry.edges.last_mut().expect("edge");
    late_edge.set_curve(None).unwrap();
    assert_serial_parallel_identical(&ir, StepSchema::Ap214);
}

#[test]
fn resource_limit_refusal_is_deterministic_between_serial_and_parallel() {
    let mut ir = multi_region_shared_carriers_ir(14, true);
    let edge_id = ir.geometry.edges[0].id.clone();
    let pcurve_id = PcurveId::mint("test:model:pcurve#refusal").unwrap();
    let nurbs_pcurve = PcurveNurbs::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        PcurveNurbsPoles::Polynomial {
            points: vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
        },
        false,
    )
    .unwrap();
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry: PcurveGeometry::Nurbs {
            nurbs: nurbs_pcurve,
        },
        metadata: PcurveMetadata::default(),
    });
    for coedge in ir.geometry.coedges.iter_mut().filter(|c| c.edge == edge_id) {
        coedge.pcurves.push(PcurveUse {
            pcurve: pcurve_id.clone(),
            isoparametric: None,
            parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
        });
    }

    let mut policy = DecodePolicy::default();
    policy.limits.max_entities = 2;
    let arena_s = DecodeArena::new();
    let ctx_s = DecodeContext::new(&arena_s, &policy, DecodeDepth::Design);
    let serial = write_with_workers(&ir, StepSchema::Ap214, 1, &ctx_s);

    let arena_p = DecodeArena::new();
    let ctx_p = DecodeContext::new(&arena_p, &policy, DecodeDepth::Design);
    let parallel = write_with_workers(&ir, StepSchema::Ap214, 4, &ctx_p);

    match (serial, parallel) {
        (Err(e1), Err(e2)) => {
            assert_eq!(e1.to_string(), e2.to_string());
        }
        (Ok((b1, o1)), Ok((b2, o2))) => {
            assert_eq!(b1, b2);
            assert_eq!(o1.losses.len(), o2.losses.len());
        }
        (s, p) => panic!(
            "refusal outcome mismatch: serial={}, parallel={}",
            s.is_ok(),
            p.is_ok()
        ),
    }
}

fn linear_nurbs_curve(axis: Vector3, span_count: usize) -> NurbsCurve {
    let mut knots = vec![0.0, 0.0];
    for step in 1..span_count {
        let frac =
            f64::from(u32::try_from(step).unwrap()) / f64::from(u32::try_from(span_count).unwrap());
        knots.push(10.0 * frac);
    }
    knots.extend([10.0, 10.0]);
    let points = (0..=span_count)
        .map(|i| {
            let t = 10.0
                * (f64::from(u32::try_from(i).unwrap())
                    / f64::from(u32::try_from(span_count).unwrap()));
            Point3::new(axis.x * t, axis.y * t, axis.z * t)
        })
        .collect();
    NurbsCurve::new(1, knots, NurbsPoles3::Polynomial { points }, false).unwrap()
}

fn attach_early_intersection_edge(ir: &mut CadIr) {
    ir.tolerances.linear = cadmpeg_ir::scalar::PositiveLength::new(1.0e-5).unwrap();
    let grid = [-2.0, -2.0 / 3.0, 2.0 / 3.0, 2.0];
    let spline = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            grid.iter()
                .map(|&x| {
                    grid.iter()
                        .map(|&y| Point3::new(x, y, 0.3 * x * y))
                        .collect()
                })
                .collect(),
            None,
        ),
        false,
    )
    .unwrap();
    let cylinder = CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
    )
    .unwrap();
    let mut add_surface = |name: &str, geometry: SolvedSurfaceGeometry| {
        let id = SurfaceId::mint(name).unwrap();
        ir.geometry.surfaces.push(Surface {
            id: id.clone(),
            geometry: SurfaceGeometry::Solved(geometry),
            source_object: None,
        });
        id
    };
    let cyl_id = add_surface(
        "test:model:surface#approx-cylinder",
        SolvedSurfaceGeometry::Cylinder(cylinder),
    );
    let spline_id = add_surface(
        "test:model:surface#approx-spline",
        SolvedSurfaceGeometry::Nurbs(spline),
    );
    let segments = 8_u32;
    let on_both = |i: u32| {
        let t = 0.3 + 1.6 * f64::from(i) / f64::from(segments);
        Point3::new(t.cos(), t.sin(), 0.15 * (2.0 * t).sin())
    };
    let mut knots = vec![0.0];
    knots.extend((0..=segments).map(f64::from));
    knots.push(f64::from(segments));
    let chart =
        NurbsCurve::from_lanes(1, knots, (0..=segments).map(on_both).collect(), None, false)
            .unwrap();
    let curve_id = CurveId::mint("test:model:curve#approx-intersection").unwrap();
    let proc_id = ProceduralCurveId::mint("test:model:procedural-curve#approx").unwrap();
    let side = |surface| IntcurveSupportSide {
        surface: Some(surface),
        pcurve: None,
    };
    let context = IntcurveSupportContext::try_new(
        [side(cyl_id), side(spline_id)],
        [0.0, f64::from(segments)],
        [Vec::new(), Vec::new(), Vec::new()],
    )
    .unwrap();
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        proc_id.clone(),
        ProceduralCurveDefinition::Intersection {
            context,
            asm: None,
            cache: None,
        },
    ));
    ir.geometry.curves.push(Curve {
        id: curve_id.clone(),
        geometry: CurveGeometry::Procedural {
            construction: proc_id,
            cache: Some(SolvedCurveGeometry::Nurbs(chart)),
        },
        parameter_range: None,
        source_object: None,
    });
    let edge = &mut ir.geometry.edges[0];
    edge.set_curve(Some(curve_id)).unwrap();
    edge.set_param_range(Some(
        ParameterInterval::new([0.0, f64::from(segments)]).unwrap(),
    ));
    let ends: Vec<_> = edge.vertices().cloned().collect();
    for (vertex_id, point) in ends.iter().zip([on_both(0), on_both(segments)]) {
        let point_id = ir
            .geometry
            .vertices
            .iter()
            .find(|v| v.id == *vertex_id)
            .unwrap()
            .point
            .clone();
        ir.geometry
            .points
            .iter_mut()
            .find(|p| p.id == point_id)
            .unwrap()
            .set_position(FinitePoint3::new(point).unwrap());
    }
}

/// Ensures multi-worker STEP export preserves the exact serial interleaving of
/// `Approximator` surface and curve sampling when the shared pole budget is
/// exhausted across a model with >= 64 faces.
#[test]
fn approximator_budget_order_matches_serial_with_multiple_workers() {
    let mut ir = multi_region_shared_carriers_ir(17, false);
    attach_early_intersection_edge(&mut ir);

    let mut add_line_curve = |tag: &str, axis: Vector3, spans: usize| {
        let cid = CurveId::mint(format!("test:model:curve#sum_{tag}")).unwrap();
        let nurbs = linear_nurbs_curve(axis, spans);
        ir.geometry.curves.push(Curve {
            id: cid.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
            parameter_range: Some(IncreasingParameterInterval::new([0.0, 10.0]).unwrap()),
            source_object: None,
        });
        cid
    };

    let u5 = add_line_curve("u5", Vector3::new(1.0, 0.0, 0.0), 5);
    let v5 = add_line_curve("v5", Vector3::new(0.0, 1.0, 0.0), 5);

    // Replace one face per block (blocks 1..=16) with an unsolved Sum surface
    // of 16x16 = 256 poles (16 * 256 = 4,096 = pole_budget). If all surfaces
    // resolve upfront before the early intersection curve (block 0), the
    // intersection curve runs out of poles and degrades to its chart.
    let pole_budget = 4_096;
    for block in 1..=16 {
        let face_idx = block * 6;
        let sid = SurfaceId::mint(format!("test:model:surface#approx_face_{block}")).unwrap();
        let pid =
            ProceduralSurfaceId::mint(format!("test:model:proc_surf#approx_{block}")).unwrap();
        let def = ProceduralSurfaceDefinition::Sum(
            SumSurfaceConstruction::try_new(
                u5.clone(),
                v5.clone(),
                Vector3::new(0.0, 0.0, 0.0),
                None,
            )
            .unwrap(),
        );
        ir.geometry.surfaces.push(Surface {
            id: sid.clone(),
            geometry: SurfaceGeometry::Procedural {
                construction: pid.clone(),
                cache: None,
            },
            source_object: None,
        });
        ir.geometry
            .add_procedural_surface(&sid, ProceduralSurface::new(pid, def, None))
            .unwrap();
        ir.geometry.faces[face_idx].surface = sid;
    }

    let ctx = write_context();
    let (serial_bytes, serial_outcome) =
        write_with_workers_and_pole_budget(&ir, StepSchema::Ap214, 1, pole_budget, ctx)
            .expect("1T");
    let (par_bytes, par_outcome) =
        write_with_workers_and_pole_budget(&ir, StepSchema::Ap214, 4, pole_budget, ctx)
            .expect("4T");
    assert_eq!(par_bytes, serial_bytes);
    assert_eq!(par_outcome.census, serial_outcome.census);
    assert_eq!(par_outcome.losses.len(), serial_outcome.losses.len());
    assert!(
        serial_outcome.losses.iter().any(|loss| {
            loss.code.local_code() == StepLossCode::UnknownSurfaceFaceOmitted.code()
        }),
        "expected pole budget exhaustion to omit at least one procedural surface face, losses: {:?}",
        serial_outcome
            .losses
            .iter()
            .map(|loss| (loss.code.local_code(), loss.message.as_str()))
            .collect::<Vec<_>>()
    );
    let text = String::from_utf8(par_bytes).unwrap();
    assert!(
        text.contains("B_SPLINE_CURVE_WITH_KNOTS('',3,"),
        "early intersection curve should be fitted at degree 3 before surface budget exhaustion"
    );
}

fn append_self_contained_cubes(ir: &mut CadIr, start_idx: usize, count: usize) {
    let template = cadmpeg_ir::examples::unit_cube()
        .expect("unit_cube")
        .geometry;
    for i in start_idx..start_idx + count {
        let tag = format!("sc{i}");
        let body_id = BodyId::mint(format!("test:model:body#{tag}")).unwrap();
        let region_id = RegionId::mint(format!("test:model:region#{tag}")).unwrap();
        let shell_id = ShellId::mint(format!("test:model:shell#{tag}")).unwrap();
        let face_map = |id: &FaceId| FaceId::mint(format!("{}_{tag}", id.as_str())).unwrap();
        let loop_map = |id: &LoopId| LoopId::mint(format!("{}_{tag}", id.as_str())).unwrap();
        let coedge_map = |id: &CoedgeId| CoedgeId::mint(format!("{}_{tag}", id.as_str())).unwrap();
        let edge_map = |id: &EdgeId| EdgeId::mint(format!("{}_{tag}", id.as_str())).unwrap();
        let vertex_map = |id: &VertexId| VertexId::mint(format!("{}_{tag}", id.as_str())).unwrap();
        let point_map = |id: &PointId| PointId::mint(format!("{}_{tag}", id.as_str())).unwrap();
        let surface_map =
            |id: &SurfaceId| SurfaceId::mint(format!("{}_{tag}", id.as_str())).unwrap();
        let curve_map = |id: &CurveId| CurveId::mint(format!("{}_{tag}", id.as_str())).unwrap();
        let pcurve_map = |id: &PcurveId| PcurveId::mint(format!("{}_{tag}", id.as_str())).unwrap();

        ir.geometry.bodies.push(Body {
            id: body_id.clone(),
            kind: BodyKind::Solid,
            name: Some(format!("SelfContained_{i}")),
            ..template.bodies[0].clone()
        });
        ir.geometry.regions.push(Region::new(
            region_id.clone(),
            body_id,
            vec![shell_id.clone()],
        ));
        let mut sh = template.shells[0].clone();
        sh.id = shell_id.clone();
        sh.region = region_id;
        ir.geometry.shells.push(sh);

        for f in &template.faces {
            let mut f = f.clone();
            f.id = face_map(&f.id);
            f.shell = shell_id.clone();
            f.surface = surface_map(&f.surface);
            f.loops = FaceLoops::Unspecified {
                loops: f.loops.stated().map(loop_map).collect(),
            };
            ir.geometry.faces.push(f);
        }
        for l in &template.loops {
            let mut l = l.clone();
            l.id = loop_map(&l.id);
            l.face = face_map(&l.face);
            l.boundary = match &l.boundary {
                LoopBoundary::Ring(ring) => LoopBoundary::Ring(
                    LoopRing::new(ring.coedges().iter().map(coedge_map).collect(), Vec::new())
                        .unwrap(),
                ),
                LoopBoundary::Vertex { vertex, pcurves } => LoopBoundary::Vertex {
                    vertex: vertex_map(vertex),
                    pcurves: pcurves
                        .iter()
                        .map(|p| PcurveUse {
                            pcurve: pcurve_map(&p.pcurve),
                            ..p.clone()
                        })
                        .collect(),
                },
            };
            ir.geometry.loops.push(l);
        }
        for c in &template.coedges {
            let mut c = c.clone();
            c.id = coedge_map(&c.id);
            c.edge = edge_map(&c.edge);
            c.radial_next = coedge_map(&c.radial_next);
            c.pcurves = c
                .pcurves
                .iter()
                .map(|p| PcurveUse {
                    pcurve: pcurve_map(&p.pcurve),
                    ..p.clone()
                })
                .collect();
            ir.geometry.coedges.push(c);
        }
        for e in &template.edges {
            let mut e = e.clone();
            e.id = edge_map(&e.id);
            e.ends = e.ends.as_ref().map(|ends| EdgeEnds {
                start: vertex_map(&ends.start),
                end: vertex_map(&ends.end),
            });
            e.set_curve(e.curve().map(curve_map)).unwrap();
            ir.geometry.edges.push(e);
        }
        for v in &template.vertices {
            let mut v = v.clone();
            v.id = vertex_map(&v.id);
            v.point = point_map(&v.point);
            ir.geometry.vertices.push(v);
        }
        for p in &template.points {
            let mut p = p.clone();
            p.id = point_map(&p.id);
            ir.geometry.points.push(p);
        }
        for s in &template.surfaces {
            let mut s = s.clone();
            s.id = surface_map(&s.id);
            ir.geometry.surfaces.push(s);
        }
        for c in &template.curves {
            let mut c = c.clone();
            c.id = curve_map(&c.id);
            ir.geometry.curves.push(c);
        }
        for pc in &template.pcurves {
            let mut pc = pc.clone();
            pc.id = pcurve_map(&pc.id);
            ir.geometry.pcurves.push(pc);
        }
    }
}

#[test]
fn parallel_regions_byte_identical_to_serial() {
    let mut ir = multi_region_shared_carriers_ir(4, true);
    let shared_faces = ir.geometry.faces.len();
    append_self_contained_cubes(&mut ir, 0, 8);

    // Trigger a curveless-edge loss + non-finite recovery on a self-contained region.
    let sc_edge = ir.geometry.edges[ir.geometry.edges.len() - 15].id.clone();
    if let Some(edge) = ir.geometry.edges.iter_mut().find(|e| e.id == sc_edge) {
        edge.set_curve(None).unwrap();
    }

    // Add a NURBS pcurve to another self-contained region to exercise pcurve_context,
    // interned AXIS2_PLACEMENT_2D, and DecodeContext resource limits inside chunks.
    let pcurve_id = PcurveId::mint("test:model:pcurve#sc_nurbs").unwrap();
    let nurbs_pcurve = PcurveNurbs::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        PcurveNurbsPoles::Polynomial {
            points: vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
        },
        false,
    )
    .unwrap();
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry: PcurveGeometry::Nurbs {
            nurbs: nurbs_pcurve,
        },
        metadata: PcurveMetadata::default(),
    });
    let target_edge = ir.geometry.edges.last().unwrap().id.clone();
    for coedge in ir
        .geometry
        .coedges
        .iter_mut()
        .filter(|c| c.edge == target_edge)
    {
        coedge.pcurves.push(PcurveUse {
            pcurve: pcurve_id.clone(),
            isoparametric: None,
            parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
        });
    }

    // Trigger an Approximator fallback inside one self-contained region.
    let u_cid = CurveId::mint("test:model:curve#sc_sum_u").unwrap();
    let v_cid = CurveId::mint("test:model:curve#sc_sum_v").unwrap();
    for (cid, axis) in [
        (&u_cid, Vector3::new(1.0, 0.0, 0.0)),
        (&v_cid, Vector3::new(0.0, 1.0, 0.0)),
    ] {
        ir.geometry.curves.push(Curve {
            id: cid.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(linear_nurbs_curve(
                axis, 4,
            ))),
            parameter_range: Some(IncreasingParameterInterval::new([0.0, 10.0]).unwrap()),
            source_object: None,
        });
    }
    let sum_sid = SurfaceId::mint("test:model:surface#sc_sum").unwrap();
    let sum_pid = ProceduralSurfaceId::mint("test:model:proc_surf#sc_sum").unwrap();
    let sum_def = ProceduralSurfaceDefinition::Sum(
        SumSurfaceConstruction::try_new(u_cid, v_cid, Vector3::new(0.0, 0.0, 0.0), None).unwrap(),
    );
    ir.geometry.surfaces.push(Surface {
        id: sum_sid.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction: sum_pid.clone(),
            cache: None,
        },
        source_object: None,
    });
    ir.geometry
        .add_procedural_surface(&sum_sid, ProceduralSurface::new(sum_pid, sum_def, None))
        .unwrap();
    ir.geometry.faces[shared_faces + 6].surface = sum_sid;

    let ctx = write_context();
    let (serial_bytes, serial_outcome) =
        write_with_workers(&ir, StepSchema::Ap214, 1, ctx).expect("1T");
    for workers in [2, 4, 8] {
        let (par_bytes, par_outcome) =
            write_with_workers(&ir, StepSchema::Ap214, workers, ctx).expect("workers");
        assert_eq!(
            par_bytes, serial_bytes,
            "byte mismatch for workers={workers}"
        );
        assert_eq!(par_outcome.census, serial_outcome.census);
        assert_eq!(par_outcome.losses.len(), serial_outcome.losses.len());
        for (p, s) in par_outcome.losses.iter().zip(&serial_outcome.losses) {
            assert_eq!(p.code, s.code);
            assert_eq!(p.message, s.message);
        }
    }

    let mut policy = DecodePolicy::default();
    policy.limits.max_entities = 2;
    let arena_s = DecodeArena::new();
    let ctx_s = DecodeContext::new(&arena_s, &policy, DecodeDepth::Design);
    let serial_lim = write_with_workers(&ir, StepSchema::Ap214, 1, &ctx_s);
    for workers in [2, 4, 8] {
        let arena_p = DecodeArena::new();
        let ctx_p = DecodeContext::new(&arena_p, &policy, DecodeDepth::Design);
        let par_lim = write_with_workers(&ir, StepSchema::Ap214, workers, &ctx_p);
        match (&serial_lim, &par_lim) {
            (Err(e1), Err(e2)) => assert_eq!(e1.to_string(), e2.to_string()),
            (Ok((b1, o1)), Ok((b2, o2))) => {
                assert_eq!(b1, b2);
                assert_eq!(o1.losses.len(), o2.losses.len());
            }
            (s, p) => panic!(
                "resource limit mismatch for workers={workers}: serial={}, par={}",
                s.is_ok(),
                p.is_ok()
            ),
        }
    }
}

#[test]
fn parallel_region_shell_omission_losses_interleave_like_serial() {
    let mut ir = CadIr::empty();
    append_self_contained_cubes(&mut ir, 0, 4);

    // Repurpose cubes 0, 1, 2 into one self-contained solid region with:
    // - outer shell sc0: no writable faces -> RegionNoWritableOuterShell
    // - void1 shell sc1: no writable faces -> RegionOmittedVoidShell
    // - void2 shell sc2: one classified face with missing outer loop -> ShellOmittedOuterFace + RegionOmittedVoidShell
    // Keep cube 3 as a second self-contained solid region so wave_indices.len() >= 2.
    let reg0_id = ir.geometry.regions[0].id.clone();
    let body0_id = ir.geometry.regions[0].body.clone();
    let outer_id = ir.geometry.shells[0].id.clone();
    let void1_id = ir.geometry.shells[1].id.clone();
    let void2_id = ir.geometry.shells[2].id.clone();
    let reg3 = ir.geometry.regions[3].clone();
    let body3 = ir.geometry.bodies[3].clone();
    let body0 = ir.geometry.bodies[0].clone();

    ir.geometry.bodies = vec![body0, body3];
    ir.geometry.regions = vec![
        Region::new(
            reg0_id.clone(),
            body0_id,
            vec![outer_id.clone(), void1_id.clone(), void2_id.clone()],
        ),
        reg3,
    ];
    for sh in &mut ir.geometry.shells {
        if sh.id == void1_id || sh.id == void2_id {
            sh.region = reg0_id.clone();
        }
    }

    // Remove all faces from outer_id and void1_id, and leave one broken classified face on void2_id.
    let mut kept_void2_face = false;
    let missing_loop = LoopId::mint("test:model:loop#missing_ring").unwrap();
    ir.geometry.faces.retain_mut(|face| {
        if face.shell == outer_id || face.shell == void1_id {
            return false;
        }
        if face.shell == void2_id {
            if !kept_void2_face {
                kept_void2_face = true;
                face.loops = FaceLoops::Classified {
                    outer: missing_loop.clone(),
                    inner: Vec::new(),
                };
                return true;
            }
            return false;
        }
        true
    });

    let ctx = write_context();
    let (serial_bytes, serial_outcome) =
        write_with_workers(&ir, StepSchema::Ap214, 1, ctx).expect("1T");
    let (par_bytes, par_outcome) = write_with_workers(&ir, StepSchema::Ap214, 4, ctx).expect("4T");
    assert_eq!(par_bytes, serial_bytes);
    let serial_losses: Vec<(String, &str)> = serial_outcome
        .losses
        .iter()
        .map(|l| (format!("{:?}", l.code), l.message.as_str()))
        .collect();
    let par_losses: Vec<(String, &str)> = par_outcome
        .losses
        .iter()
        .map(|l| (format!("{:?}", l.code), l.message.as_str()))
        .collect();
    assert_eq!(par_losses, serial_losses);
    assert_eq!(par_outcome.losses, serial_outcome.losses);
    for code in [
        StepLossCode::RegionNoWritableOuterShell,
        StepLossCode::RegionOmittedVoidShell,
    ] {
        let mut named = par_outcome
            .losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .peekable();
        assert!(named.peek().is_some(), "{code:?}");
        assert!(named.all(|loss| loss.entity.as_deref() == Some(reg0_id.as_str())));
    }

    let outer_idx = par_losses
        .iter()
        .position(|(_, m)| m.contains("has no writable outer shell"))
        .expect("outer shell loss");
    let void1_idx = par_losses
        .iter()
        .position(|(_, m)| m.contains("omitted void shell") && m.contains("sc1"))
        .expect("void1 omission loss");
    let void2_face_idx = par_losses
        .iter()
        .position(|(_, m)| m.contains("omitted face") && m.contains("sc2"))
        .expect("void2 face loss");
    let void2_idx = par_losses
        .iter()
        .position(|(_, m)| m.contains("omitted void shell") && m.contains("sc2"))
        .expect("void2 omission loss");
    assert!(
        outer_idx < void1_idx && void1_idx < void2_face_idx && void2_face_idx < void2_idx,
        "unexpected loss order: {par_losses:?}"
    );
}

#[test]
fn procedural_surface_and_pcurve_export_is_byte_identical_between_1t_and_16t() {
    let mut ir = multi_region_shared_carriers_ir(4, true);
    let shared_faces = ir.geometry.faces.len();
    append_self_contained_cubes(&mut ir, 0, 14);

    let pcurve_id = PcurveId::mint("test:model:pcurve#proc_16t").unwrap();
    let nurbs_pcurve = PcurveNurbs::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        PcurveNurbsPoles::Polynomial {
            points: vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
        },
        false,
    )
    .unwrap();
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry: PcurveGeometry::Nurbs {
            nurbs: nurbs_pcurve,
        },
        metadata: PcurveMetadata::default(),
    });

    for idx in 0..4 {
        let u_cid = CurveId::mint(format!("test:model:curve#sum_u_{idx}")).unwrap();
        let v_cid = CurveId::mint(format!("test:model:curve#sum_v_{idx}")).unwrap();
        for (cid, axis) in [
            (&u_cid, Vector3::new(1.0, 0.0, 0.0)),
            (&v_cid, Vector3::new(0.0, 1.0, 0.0)),
        ] {
            ir.geometry.curves.push(Curve {
                id: cid.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(linear_nurbs_curve(
                    axis, 4,
                ))),
                parameter_range: Some(IncreasingParameterInterval::new([0.0, 10.0]).unwrap()),
                source_object: None,
            });
        }
        let sum_sid = SurfaceId::mint(format!("test:model:surface#sum_{idx}")).unwrap();
        let sum_pid = ProceduralSurfaceId::mint(format!("test:model:proc_surf#sum_{idx}")).unwrap();
        let sum_def = ProceduralSurfaceDefinition::Sum(
            SumSurfaceConstruction::try_new(u_cid, v_cid, Vector3::new(0.0, 0.0, 0.0), None)
                .unwrap(),
        );
        ir.geometry.surfaces.push(Surface {
            id: sum_sid.clone(),
            geometry: SurfaceGeometry::Procedural {
                construction: sum_pid.clone(),
                cache: None,
            },
            source_object: None,
        });
        ir.geometry
            .add_procedural_surface(&sum_sid, ProceduralSurface::new(sum_pid, sum_def, None))
            .unwrap();
        let face_idx = shared_faces + idx * 6;
        ir.geometry.faces[face_idx].surface = sum_sid;
        let loop_id = ir.geometry.faces[face_idx]
            .loops
            .stated()
            .next()
            .unwrap()
            .clone();
        let coedge_ids = ir
            .geometry
            .loops
            .iter()
            .find(|l| l.id == loop_id)
            .unwrap()
            .coedges()
            .to_vec();
        for coedge in ir
            .geometry
            .coedges
            .iter_mut()
            .filter(|c| coedge_ids.contains(&c.id))
        {
            coedge.pcurves.push(PcurveUse {
                pcurve: pcurve_id.clone(),
                isoparametric: None,
                parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
            });
        }
    }

    let ctx = write_context();
    let (serial_bytes, serial_outcome) =
        write_with_workers(&ir, StepSchema::Ap214, 1, ctx).expect("1T");
    let (par_bytes, par_outcome) =
        write_with_workers(&ir, StepSchema::Ap214, 16, ctx).expect("16T");
    assert_eq!(par_bytes, serial_bytes);
    assert_eq!(par_outcome.census, serial_outcome.census);
    assert_eq!(par_outcome.losses.len(), serial_outcome.losses.len());
    for (p, s) in par_outcome.losses.iter().zip(&serial_outcome.losses) {
        assert_eq!(p.code, s.code);
        assert_eq!(p.message, s.message);
    }
}

#[test]
fn periodic_implicit_outer_seam_ring_and_construction_only_are_byte_identical_between_1t_and_16t() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::topology::{CoedgeUseCurve, Sense};
    use cadmpeg_ir::units::UnitVector3;

    // Include 32 cubes (>4096 STEP entities) so parallel STEP line formatting also exercises.
    let mut ir = multi_region_shared_carriers_ir(4, true);
    append_self_contained_cubes(&mut ir, 0, 32);

    // 1) Periodic cylinder face with a NURBS pcurve shifted by TAU (loop_pcurve_period_shifts).
    let cyl_sid = SurfaceId::mint("test:model:surface#periodic_cyl").unwrap();
    let cyl = CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        5.0,
    )
    .unwrap();
    ir.geometry.surfaces.push(Surface {
        id: cyl_sid.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cyl)),
        source_object: None,
    });
    let per_pc = PcurveId::mint("test:model:pcurve#periodic_shift").unwrap();
    let shifted_nurbs = PcurveNurbs::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        PcurveNurbsPoles::Polynomial {
            points: vec![
                Point2::new(std::f64::consts::TAU + 0.1, 0.0),
                Point2::new(std::f64::consts::TAU + 0.5, 1.0),
            ],
        },
        false,
    )
    .unwrap();
    ir.geometry.pcurves.push(Pcurve {
        id: per_pc.clone(),
        geometry: PcurveGeometry::Nurbs {
            nurbs: shifted_nurbs,
        },
        metadata: PcurveMetadata::default(),
    });
    let last_face_idx = ir.geometry.faces.len() - 1;
    ir.geometry.faces[last_face_idx].surface = cyl_sid;
    let first_loop_id = ir.geometry.faces[last_face_idx]
        .loops
        .stated()
        .next()
        .unwrap()
        .clone();
    let first_coedge_id = ir
        .geometry
        .loops
        .iter()
        .find(|l| l.id == first_loop_id)
        .unwrap()
        .coedges()[0]
        .clone();
    if let Some(coedge) = ir
        .geometry
        .coedges
        .iter_mut()
        .find(|c| c.id == first_coedge_id)
    {
        coedge.pcurves.push(PcurveUse {
            pcurve: per_pc,
            isoparametric: None,
            parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
        });
    }

    // 2) Implicit outer NURBS patch faces (exercising parallel implicit_outer_bounds).
    let patch = crate::test_support::curve_bounded::unit_square_patch();
    for k in 0..3 {
        let support_sid = SurfaceId::mint(format!("test:model:surface#imp_sup_{k}")).unwrap();
        let bounded_sid = SurfaceId::mint(format!("test:model:surface#imp_bnd_{k}")).unwrap();
        let bounded_pid =
            ProceduralSurfaceId::mint(format!("test:model:proc_surf#imp_bnd_{k}")).unwrap();
        ir.geometry.surfaces.push(Surface {
            id: support_sid.clone(),
            geometry: SurfaceGeometry::Solved(patch.clone()),
            source_object: None,
        });
        ir.geometry.surfaces.push(Surface {
            id: bounded_sid.clone(),
            geometry: SurfaceGeometry::Procedural {
                construction: bounded_pid.clone(),
                cache: Some(patch.clone()),
            },
            source_object: None,
        });
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            bounded_pid,
            ProceduralSurfaceDefinition::CurveBounded {
                support: support_sid,
                boundaries: Vec::new(),
                boundary_pcurves: Vec::new(),
                implicit_outer: true,
            },
            None,
        ));
        let imp_face_id = FaceId::mint(format!("test:model:face#imp_{k}")).unwrap();
        let imp_shell_id = ShellId::mint(format!("test:model:shell#imp_{k}")).unwrap();
        let imp_reg_id = RegionId::mint(format!("test:model:region#imp_{k}")).unwrap();
        let imp_body_id = BodyId::mint(format!("test:model:body#imp_{k}")).unwrap();
        ir.geometry.bodies.push(Body {
            id: imp_body_id.clone(),
            kind: BodyKind::Sheet,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        });
        ir.geometry.regions.push(Region::new(
            imp_reg_id.clone(),
            imp_body_id,
            vec![imp_shell_id.clone()],
        ));
        ir.geometry.shells.push(cadmpeg_ir::topology::Shell::new(
            imp_shell_id.clone(),
            imp_reg_id,
        ));
        ir.geometry.faces.push(cadmpeg_ir::topology::Face {
            id: imp_face_id,
            shell: imp_shell_id,
            surface: bounded_sid,
            sense: Sense::Forward,
            loops: FaceLoops::unspecified(Vec::new()),
            name: None,
            color: None,
            tolerance: None,
        });
    }

    // 3) Construction-only carrier referenced by a coedge use_curve.
    let local_cid = CurveId::mint("test:model:curve#par_construction_only").unwrap();
    ir.geometry.curves.push(Curve {
        id: local_cid.clone(),
        parameter_range: None,
        source_object: None,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::new(
                FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                UnitVector3::normalized(Vector3::new(1.0, 0.0, 0.0)).unwrap(),
            ),
        )),
    });
    ir.geometry.coedges[0].use_curve = Some(CoedgeUseCurve {
        curve: local_cid,
        parameter_range: ParameterInterval::new([0.0, 1.0]).unwrap(),
    });

    // 4) Collapsed curveless coedge / seam-ring candidate.
    let ring_pc = PcurveId::mint("test:model:pcurve#ring_line").unwrap();
    let collapsed_nurbs = PcurveNurbs::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        PcurveNurbsPoles::Polynomial {
            points: vec![Point2::new(0.0, 0.0), Point2::new(0.0, 0.0)],
        },
        false,
    )
    .unwrap();
    ir.geometry.pcurves.push(Pcurve {
        id: ring_pc.clone(),
        geometry: PcurveGeometry::Nurbs {
            nurbs: collapsed_nurbs,
        },
        metadata: PcurveMetadata::default(),
    });
    let ring_pt_id = PointId::mint("test:model:point#ring_pole").unwrap();
    ir.geometry.points.push(Point::new(
        ring_pt_id.clone(),
        FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        None,
    ));
    let ring_v_id = VertexId::mint("test:model:vertex#ring_pole").unwrap();
    ir.geometry.vertices.push(cadmpeg_ir::topology::Vertex {
        id: ring_v_id.clone(),
        point: ring_pt_id,
        tolerance: None,
    });
    let ring_e_id = EdgeId::mint("test:model:edge#ring_curveless").unwrap();
    ir.geometry.edges.push(cadmpeg_ir::topology::Edge {
        id: ring_e_id.clone(),
        carrier: cadmpeg_ir::topology::EdgeCarrier::unbounded(None),
        ends: Some(EdgeEnds {
            start: ring_v_id.clone(),
            end: ring_v_id,
        }),
        tolerance: None,
    });
    let ring_sf_id = SurfaceId::mint("test:model:surface#ring_plane").unwrap();
    ir.geometry.surfaces.push(Surface {
        id: ring_sf_id.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        source_object: None,
    });
    let ring_face_id = FaceId::mint("test:model:face#ring").unwrap();
    let ring_loop_id = LoopId::mint("test:model:loop#ring").unwrap();
    let ring_ce_id = CoedgeId::mint("test:model:coedge#ring").unwrap();
    ir.geometry.coedges.push(cadmpeg_ir::topology::Coedge {
        id: ring_ce_id.clone(),
        owner_loop: ring_loop_id.clone(),
        edge: ring_e_id,
        radial_next: ring_ce_id.clone(),
        sense: Sense::Forward,
        pcurves: vec![PcurveUse {
            pcurve: ring_pc,
            isoparametric: None,
            parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
        }],
        use_curve: None,
    });
    ir.geometry.loops.push(cadmpeg_ir::topology::Loop {
        id: ring_loop_id.clone(),
        face: ring_face_id.clone(),
        boundary: LoopBoundary::Ring(
            LoopRing::new(vec![ring_ce_id], Vec::new()).expect("non-empty ring"),
        ),
    });
    let ring_shell_id = ir.geometry.shells[0].id.clone();
    ir.geometry.faces.push(cadmpeg_ir::topology::Face {
        id: ring_face_id,
        shell: ring_shell_id,
        surface: ring_sf_id,
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(vec![ring_loop_id]),
        name: None,
        color: None,
        tolerance: None,
    });

    assert_serial_parallel_identical(&ir, StepSchema::Ap214);
    assert_serial_parallel_identical(&ir, StepSchema::Ap242Edition3);
}

#[test]
fn self_contained_regions_with_intersections_surfaces_and_helices_match_1t_and_16t() {
    use cadmpeg_ir::geometry::helix::{HelixCurveConstruction, HelixFrame};

    let mut ir = cadmpeg_ir::CadIr::empty();
    append_self_contained_cubes(&mut ir, 0, 20);
    // Attach an exact intersection edge on cube 0 (self-contained!).
    attach_early_intersection_edge(&mut ir);

    // Attach an unsolved helix curve on cube 1 (self-contained!).
    let helix_cid = CurveId::mint("test:model:curve#self_contained_helix").unwrap();
    let helix_pid = ProceduralCurveId::mint("test:model:proc_curve#self_contained_helix").unwrap();
    let helix = HelixCurveConstruction::try_new(
        [0.0, std::f64::consts::TAU],
        HelixFrame {
            center: Point3::new(0.0, 0.0, 0.0),
            major: Vector3::new(1.0, 0.0, 0.0),
            minor: Vector3::new(0.0, 1.0, 0.0),
            pitch: Vector3::new(0.0, 0.0, 1.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
        },
        0.0,
        None,
    )
    .unwrap();
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        helix_pid.clone(),
        ProceduralCurveDefinition::Helix(helix),
    ));
    ir.geometry.curves.push(Curve {
        id: helix_cid.clone(),
        geometry: CurveGeometry::Procedural {
            construction: helix_pid,
            cache: None,
        },
        parameter_range: Some(
            IncreasingParameterInterval::new([0.0, std::f64::consts::TAU]).unwrap(),
        ),
        source_object: None,
    });
    let cube1_edge = &mut ir.geometry.edges[12];
    cube1_edge.set_curve(Some(helix_cid)).unwrap();
    cube1_edge.set_param_range(Some(
        ParameterInterval::new([0.0, std::f64::consts::TAU]).unwrap(),
    ));

    // Attach unsolved Sum surfaces (each 16x16 = 256 poles, hitting pole_budget across 16 blocks)
    // on cubes 2..=17 to test both parallel surface lookup and exact budget exhaustion fallback!
    let mut add_line_curve = |tag: &str, axis: Vector3, spans: usize| {
        let cid = CurveId::mint(format!("test:model:curve#sc_sum_{tag}")).unwrap();
        let nurbs = linear_nurbs_curve(axis, spans);
        ir.geometry.curves.push(Curve {
            id: cid.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
            parameter_range: Some(IncreasingParameterInterval::new([0.0, 10.0]).unwrap()),
            source_object: None,
        });
        cid
    };
    let pole_budget = 4_096;
    let u5 = add_line_curve("u5", Vector3::new(1.0, 0.0, 0.0), 5);
    let v5 = add_line_curve("v5", Vector3::new(0.0, 1.0, 0.0), 5);
    for block in 2..=17 {
        let face_idx = block * 6;
        let sid = SurfaceId::mint(format!("test:model:surface#sc_approx_{block}")).unwrap();
        let pid =
            ProceduralSurfaceId::mint(format!("test:model:proc_surf#sc_approx_{block}")).unwrap();
        let def = ProceduralSurfaceDefinition::Sum(
            SumSurfaceConstruction::try_new(
                u5.clone(),
                v5.clone(),
                Vector3::new(0.0, 0.0, 0.0),
                None,
            )
            .unwrap(),
        );
        ir.geometry.surfaces.push(Surface {
            id: sid.clone(),
            geometry: SurfaceGeometry::Procedural {
                construction: pid.clone(),
                cache: None,
            },
            source_object: None,
        });
        ir.geometry
            .add_procedural_surface(&sid, ProceduralSurface::new(pid, def, None))
            .unwrap();
        ir.geometry.faces[face_idx].surface = sid;
    }

    let ctx = write_context();
    let (serial_bytes, serial_outcome) =
        write_with_workers_and_pole_budget(&ir, StepSchema::Ap214, 1, pole_budget, ctx)
            .expect("1T");
    let (par_bytes, par_outcome) =
        write_with_workers_and_pole_budget(&ir, StepSchema::Ap214, 16, pole_budget, ctx)
            .expect("16T");
    assert_eq!(par_bytes, serial_bytes);
    assert_eq!(par_outcome.census, serial_outcome.census);
    assert_eq!(par_outcome.losses.len(), serial_outcome.losses.len());
    for (p, s) in par_outcome.losses.iter().zip(&serial_outcome.losses) {
        assert_eq!(p.code, s.code);
        assert_eq!(p.message, s.message);
    }
    assert!(
        serial_outcome.losses.iter().any(|loss| {
            loss.code.local_code() == StepLossCode::UnknownSurfaceFaceOmitted.code()
        }),
        "expected pole budget exhaustion to omit at least one procedural surface face, losses: {:?}",
        serial_outcome
            .losses
            .iter()
            .map(|loss| (loss.code.local_code(), loss.message.as_str()))
            .collect::<Vec<_>>()
    );
    let text = String::from_utf8(par_bytes).unwrap();
    assert!(
        text.contains("B_SPLINE_CURVE_WITH_KNOTS('',3,"),
        "self-contained intersection curve should be emitted in parallel"
    );
}

/// Drops the shape of the first face's surface in the region's only shell.
fn remove_first_face_surface(ir: &mut CadIr, region: usize) -> RegionId {
    let region = &ir.geometry.regions[region];
    let id = region.id.clone();
    let shell = region.stated_shells().next().expect("shell").clone();
    let surface = ir
        .geometry
        .faces
        .iter()
        .find(|face| face.shell == shell)
        .expect("face")
        .surface
        .clone();
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|carrier| carrier.id == surface)
        .expect("surface")
        .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
    id
}

/// Writes the model serially and in parallel, and returns the text after
/// checking that the only reduced solid is `reduced`.
fn text_with_one_reduced_region(ir: &CadIr, reduced: &RegionId) -> String {
    let ctx = write_context();
    let (serial_bytes, serial) =
        write_with_workers(ir, StepSchema::Ap214, 1, ctx).expect("serial write");
    for workers in [2, 4, 8] {
        let (bytes, outcome) =
            write_with_workers(ir, StepSchema::Ap214, workers, ctx).expect("parallel write");
        assert_eq!(bytes, serial_bytes, "workers={workers}");
        assert_eq!(outcome.losses, serial.losses, "workers={workers}");
    }
    let entities: Vec<_> = serial
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::RegionSolidReducedToSheet.kind())
        .map(|loss| loss.entity.as_deref())
        .collect();
    assert_eq!(entities, [Some(reduced.as_str())]);
    String::from_utf8(serial_bytes).expect("Part 21 text")
}

#[test]
fn a_reduced_solid_names_its_region_and_leaves_the_other_solid() {
    let mut ir = CadIr::empty();
    append_self_contained_cubes(&mut ir, 0, 2);
    let reduced = remove_first_face_surface(&mut ir, 0);

    let text = text_with_one_reduced_region(&ir, &reduced);
    assert_eq!(text.matches("= SHELL_BASED_SURFACE_MODEL(").count(), 1);
    assert_eq!(text.matches("= MANIFOLD_SOLID_BREP(").count(), 1);
    assert!(text.contains("= MANIFOLD_SOLID_BREP('SelfContained_1',"));
}

#[test]
fn a_reduced_solid_leaves_the_closed_void_of_another_solid() {
    let mut ir = CadIr::empty();
    append_self_contained_cubes(&mut ir, 0, 3);
    let hollow = ir.geometry.regions[1].id.clone();
    let void = ir.geometry.shells[2].id.clone();
    ir.geometry.shells[2].region = hollow;
    ir.geometry.regions[1].push_shell(void);
    ir.geometry.regions.truncate(2);
    ir.geometry.bodies.truncate(2);
    let reduced = remove_first_face_surface(&mut ir, 0);

    let text = text_with_one_reduced_region(&ir, &reduced);
    assert_eq!(text.matches("= SHELL_BASED_SURFACE_MODEL(").count(), 1);
    assert_eq!(text.matches("= BREP_WITH_VOIDS(").count(), 1);
    assert!(text.contains("= BREP_WITH_VOIDS('SelfContained_1',"));
    assert!(!text.contains("= MANIFOLD_SOLID_BREP("));
}
