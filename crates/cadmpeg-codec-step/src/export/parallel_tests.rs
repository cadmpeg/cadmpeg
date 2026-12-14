// SPDX-License-Identifier: Apache-2.0
//! Equivalence, topological-sharing, refusal, and schema tests for the two-stage parallel STEP emitter.

use std::collections::HashSet;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_ir::geometry::pcurve::{
    LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles,
};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::topology::{
    Body, BodyKind, EdgeEnds, FaceLoops, LoopBoundary, LoopRing, PcurveUse, Point, Region,
};
use cadmpeg_ir::CadIr;

use super::write_step_outcome_with_workers;
use crate::options::{StepSchema, StepWriteOptions};
use crate::test_support::write_context;
use crate::writer::local::{external_ref, LocalEmitter};
use crate::writer::{Emitter, StepEmit};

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

    // Also verify `LocalEmitter` non-finite mark / cascade matches `Emitter`.
    let mut serial = Emitter::for_schema(StepSchema::Ap214);
    let sp0 = serial.coordinates(false, &[1.0, 2.0, 3.0]);
    let sv0 = serial.emit("VERTEX_POINT", &format!("'',{sp0}"));
    let sp_bad = serial.coordinates(false, &[f64::NAN, 0.0, 0.0]);
    let sv_bad = serial.emit("VERTEX_POINT", &format!("'',{sp_bad}"));
    let sv_good = serial.emit("VERTEX_POINT", &format!("'',{sp0}"));

    let mut parallel = Emitter::for_schema(StepSchema::Ap214);
    let gp0 = parallel.coordinates(false, &[1.0, 2.0, 3.0]);
    let gv0 = parallel.emit("VERTEX_POINT", &format!("'',{gp0}"));
    let mut local = LocalEmitter::for_schema(StepSchema::Ap214);
    let lp_bad = local.coordinates(false, &[f64::NAN, 0.0, 0.0]);
    let lv_bad = local.emit("VERTEX_POINT", &format!("'',{lp_bad}"));
    let lp0 = local.coordinates(false, &[1.0, 2.0, 3.0]);
    let lv_good = local.emit("VERTEX_POINT", &format!("'',{lp0}"));
    let ext_v = external_ref(0);
    let le_ok = local.emit("TEST_PAIR", &format!("{ext_v},{lv_good}"));
    let _ = (lv_bad, le_ok);
    let resolved = parallel.stitch_local(local, &[gv0]);
    let ext_r = resolved[0];
    serial.emit("TEST_PAIR", &format!("{sv0},{sv_good}"));
    let _ = (sv_bad, ext_r);
    assert_eq!(parallel.into_lines(), serial.into_lines());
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
