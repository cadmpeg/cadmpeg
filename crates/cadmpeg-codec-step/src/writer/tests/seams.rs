// SPDX-License-Identifier: Apache-2.0
//! Tests for opt-in seam edge insertion on full round faces
//! (`StepWriteOptions::add_periodic_seams`).

use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ProductDefinitionId, RegionId,
    ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;

use crate::dialect::StepSchema;
use crate::export::write_step_outcome_with_workers;
use crate::options::StepWriteOptions;
use crate::test_support::{assert_valid, write_context};
use crate::StepCodec;

fn export_with_seams(ir: &CadIr, add_periodic_seams: bool) -> String {
    let options = StepWriteOptions {
        add_periodic_seams,
        ..StepWriteOptions::default()
    };
    let plan = StepCodec { options }
        .plan(
            EncodeInput::new(ir, None).with_target(TargetRequest::Explicit(
                StepSchema::Ap214.descriptor().id.as_str(),
            )),
        )
        .expect("plan STEP export");
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("write STEP export");
    String::from_utf8(bytes).expect("UTF-8 STEP")
}

fn decode_step(text: &str) -> CadIr {
    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(text), &DecodeOptions::default())
        .expect("decode STEP");
    let ir = decoded.ir().clone();
    assert_valid(&ir);
    ir
}

/// Verify manifoldness on a decoded IR:
/// - every non-seam edge has exactly 2 coedges with opposite senses;
/// - every seam edge (used twice on the same face) has exactly 2 coedges on
///   that face with opposite senses.
fn assert_closed_manifold_edge_uses(ir: &CadIr) {
    let mut uses_by_edge: HashMap<&str, Vec<(&str, Sense)>> = HashMap::new();
    let loop_face: HashMap<&str, &str> = ir
        .geometry
        .loops
        .iter()
        .map(|l| (l.id.as_str(), l.face.as_str()))
        .collect();
    for c in &ir.geometry.coedges {
        let face = loop_face.get(c.owner_loop.as_str()).copied().unwrap_or("");
        uses_by_edge
            .entry(c.edge.as_str())
            .or_default()
            .push((face, c.sense));
    }
    assert!(!uses_by_edge.is_empty());
    for (edge_id, uses) in &uses_by_edge {
        assert_eq!(
            uses.len(),
            2,
            "edge {edge_id} should have 2 coedge uses, got {uses:?}"
        );
        assert_ne!(
            uses[0].1, uses[1].1,
            "edge {edge_id} coedges must have opposite senses, got {uses:?}"
        );
    }
}

fn count_seam_edges(ir: &CadIr) -> usize {
    let loop_face: HashMap<&str, &str> = ir
        .geometry
        .loops
        .iter()
        .map(|l| (l.id.as_str(), l.face.as_str()))
        .collect();
    let mut face_edge_counts: HashMap<(&str, &str), usize> = HashMap::new();
    for c in &ir.geometry.coedges {
        if let Some(&face) = loop_face.get(c.owner_loop.as_str()) {
            *face_edge_counts.entry((face, c.edge.as_str())).or_default() += 1;
        }
    }
    face_edge_counts.values().filter(|&&n| n == 2).count()
}

struct IrBuilder {
    ir: CadIr,
    next: u64,
}

impl IrBuilder {
    fn new(kind: BodyKind) -> (Self, BodyId, RegionId, ShellId) {
        let mut ir = CadIr::empty();
        let body_id = BodyId::mint("test:seam:body#1").unwrap();
        let region_id = RegionId::mint("test:seam:region#1").unwrap();
        let shell_id = ShellId::mint("test:seam:shell#1").unwrap();
        ir.geometry.bodies.push(Body::new(body_id.clone(), kind));
        ir.geometry.regions.push(Region::new(
            region_id.clone(),
            body_id.clone(),
            vec![shell_id.clone()],
        ));
        ir.geometry
            .shells
            .push(Shell::new(shell_id.clone(), region_id.clone()));
        let def_id = ProductDefinitionId::mint("test:seam:product-definition#1").unwrap();
        let mut root = ProductDefinition::root(def_id, ExternalDocument::default());
        root.bodies = vec![body_id.clone()];
        ir.model.product_definitions.push(root);
        (Self { ir, next: 1 }, body_id, region_id, shell_id)
    }

    fn id(&mut self, kind: &str) -> String {
        let n = self.next;
        self.next += 1;
        format!("test:seam:{kind}#{n}")
    }

    fn point(&mut self, p: Point3) -> PointId {
        let id = PointId::mint(self.id("point")).unwrap();
        self.ir
            .geometry
            .points
            .push(Point::new(id.clone(), FinitePoint3::new(p).unwrap(), None));
        id
    }

    fn vertex(&mut self, p: Point3) -> VertexId {
        let pid = self.point(p);
        let id = VertexId::mint(self.id("vertex")).unwrap();
        self.ir.geometry.vertices.push(Vertex::new(id.clone(), pid));
        id
    }

    fn surface(&mut self, geom: SolvedSurfaceGeometry) -> SurfaceId {
        let id = SurfaceId::mint(self.id("surface")).unwrap();
        self.ir
            .geometry
            .surfaces
            .push(Surface::new(id.clone(), SurfaceGeometry::Solved(geom)));
        id
    }

    fn circle(&mut self, z: f64, radius: f64) -> CurveId {
        let id = CurveId::mint(self.id("curve")).unwrap();
        let circle = CircleCurve::try_new(
            Point3::new(0.0, 0.0, z),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .unwrap();
        self.ir.geometry.curves.push(Curve::new(
            id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
        ));
        id
    }

    fn closed_circle_edge(&mut self, z: f64, radius: f64, theta: Option<f64>) -> EdgeId {
        let curve = self.circle(z, radius);
        let ends = theta.map(|t| {
            let (s, c) = t.sin_cos();
            let v = self.vertex(Point3::new(radius * c, radius * s, z));
            EdgeEnds::new(v.clone(), v)
        });
        let id = EdgeId::mint(self.id("edge")).unwrap();
        self.ir.geometry.edges.push(Edge {
            ends,
            ..Edge::new(id.clone(), EdgeCarrier::Curve(curve))
        });
        id
    }

    fn face(&mut self, shell: &ShellId, surface: SurfaceId, sense: Sense) -> FaceId {
        let id = FaceId::mint(self.id("face")).unwrap();
        self.ir.geometry.faces.push(Face::new(
            id.clone(),
            shell.clone(),
            surface,
            sense,
            FaceLoops::unspecified(Vec::new()),
        ));
        id
    }

    fn add_ring_loop(&mut self, face: &FaceId, edges: &[(EdgeId, Sense)]) -> LoopId {
        let loop_id = LoopId::mint(self.id("loop")).unwrap();
        let mut cids = Vec::with_capacity(edges.len());
        for (edge, sense) in edges {
            let cid = CoedgeId::mint(self.id("coedge")).unwrap();
            self.ir.geometry.coedges.push(Coedge::new(
                cid.clone(),
                loop_id.clone(),
                edge.clone(),
                cid.clone(),
                *sense,
            ));
            cids.push(cid);
        }
        let ring = LoopRing::new(cids, Vec::new()).unwrap();
        self.ir.geometry.loops.push(Loop {
            id: loop_id.clone(),
            face: face.clone(),
            boundary: LoopBoundary::Ring(ring),
        });
        loop_id
    }

    fn add_vertex_loop(&mut self, face: &FaceId, p: Point3) -> LoopId {
        let vertex = self.vertex(p);
        let loop_id = LoopId::mint(self.id("loop")).unwrap();
        self.ir.geometry.loops.push(Loop {
            id: loop_id.clone(),
            face: face.clone(),
            boundary: LoopBoundary::Vertex {
                vertex,
                pcurves: Vec::new(),
            },
        });
        loop_id
    }

    fn set_unspecified_loops(&mut self, face: &FaceId, loops: Vec<LoopId>) {
        if let Some(f) = self.ir.geometry.faces.iter_mut().find(|f| &f.id == face) {
            f.loops = FaceLoops::unspecified(loops);
        }
    }

    fn set_classified_loops(&mut self, face: &FaceId, outer: LoopId, inner: Vec<LoopId>) {
        if let Some(f) = self.ir.geometry.faces.iter_mut().find(|f| &f.id == face) {
            f.loops = FaceLoops::classified(outer, inner);
        }
    }

    fn build_solid_cylinder(
        &mut self,
        shell: &ShellId,
        r: f64,
        z0: f64,
        z1: f64,
        t0: Option<f64>,
        t1: Option<f64>,
    ) -> (FaceId, FaceId, FaceId) {
        let bot_e = self.closed_circle_edge(z0, r, t0);
        let top_e = self.closed_circle_edge(z1, r, t1);
        let cyl_s = self.surface(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                r,
            )
            .unwrap(),
        ));
        let bot_s = self.surface(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, z0),
                Vector3::new(0.0, 0.0, -1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ));
        let top_s = self.surface(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, z1),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ));
        let cyl_f = self.face(shell, cyl_s, Sense::Forward);
        let l0 = self.add_ring_loop(&cyl_f, &[(bot_e.clone(), Sense::Forward)]);
        let l1 = self.add_ring_loop(&cyl_f, &[(top_e.clone(), Sense::Reversed)]);
        self.set_unspecified_loops(&cyl_f, vec![l0, l1]);

        let bot_f = self.face(shell, bot_s, Sense::Forward);
        let bl = self.add_ring_loop(&bot_f, &[(bot_e, Sense::Reversed)]);
        self.set_classified_loops(&bot_f, bl, Vec::new());

        let top_f = self.face(shell, top_s, Sense::Forward);
        let tl = self.add_ring_loop(&top_f, &[(top_e, Sense::Forward)]);
        self.set_classified_loops(&top_f, tl, Vec::new());

        (cyl_f, bot_f, top_f)
    }

    fn finish(mut self) -> CadIr {
        // Wire radial_next across coedges sharing each edge.
        let mut by_edge: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, c) in self.ir.geometry.coedges.iter().enumerate() {
            by_edge
                .entry(c.edge.as_str().to_owned())
                .or_default()
                .push(i);
        }
        for indices in by_edge.values() {
            let n = indices.len();
            for k in 0..n {
                let next_id = self.ir.geometry.coedges[indices[(k + 1) % n]].id.clone();
                self.ir.geometry.coedges[indices[k]].radial_next = next_id;
            }
        }
        // Keep every arena strictly sorted by id for `Check::ArenaOrder`.
        self.ir
            .geometry
            .points
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .vertices
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .curves
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .surfaces
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .edges
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .coedges
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .loops
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .faces
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        assert_valid(&self.ir);
        self.ir
    }
}

#[test]
fn default_option_preserves_two_rim_cylinder_output_byte_for_byte() {
    let source = include_str!("data/periodic_two_rims.p21").to_owned();
    let ir = decode_step(&source);
    let default_opts = StepCodec::default();
    let explicit_false = StepCodec {
        options: StepWriteOptions {
            add_periodic_seams: false,
            ..StepWriteOptions::default()
        },
    };
    let write = |codec: &StepCodec| {
        let plan = codec
            .plan(
                EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                    StepSchema::Ap214.descriptor().id.as_str(),
                )),
            )
            .unwrap();
        let mut out = Vec::new();
        plan.write_to(&mut out).unwrap();
        out
    };
    let a = write(&default_opts);
    let b = write(&explicit_false);
    assert_eq!(a, b);
    let text = String::from_utf8(a).unwrap();
    assert_eq!(text.matches("FACE_BOUND").count(), 2);
    assert_eq!(text.matches("FACE_OUTER_BOUND").count(), 0);
}

#[test]
fn open_periodic_cylinder_gains_one_exact_line_seam() {
    let source = include_str!("data/periodic_two_rims.p21").to_owned();
    let ir = decode_step(&source);
    let out = export_with_seams(&ir, true);
    assert_eq!(out.matches("FACE_OUTER_BOUND").count(), 1, "{out}");
    assert_eq!(out.matches("FACE_BOUND").count(), 0, "{out}");
    assert_eq!(out.matches("LINE(").count(), 1, "{out}");

    let rt = decode_step(&out);
    assert_eq!(rt.geometry.faces.len(), 1);
    assert_eq!(rt.geometry.loops.len(), 1);
    assert_eq!(count_seam_edges(&rt), 1);
    cadmpeg_measure::test_support::round_trip::measures_agree("seamed cylinder", &ir, &rt)
        .expect("surface area and bounds match");

    // Idempotent when re-exported with add_periodic_seams = true.
    let out2 = export_with_seams(&rt, true);
    let rt2 = decode_step(&out2);
    assert_eq!(rt2.geometry.loops.len(), 1);
    assert_eq!(count_seam_edges(&rt2), 1);
}

#[test]
fn solid_cylinder_with_mismatched_rim_vertices_splits_shared_rim_on_both_faces() {
    let (mut b, _, _, shell) = IrBuilder::new(BodyKind::Solid);
    b.build_solid_cylinder(&shell, 5.0, 0.0, 10.0, Some(0.0), Some(FRAC_PI_2));
    let ir = b.finish();

    let out = export_with_seams(&ir, true);
    assert_eq!(out.matches("LINE(").count(), 1, "{out}");
    let rt = decode_step(&out);
    assert_eq!(rt.geometry.faces.len(), 3);
    assert_eq!(rt.geometry.loops.len(), 3);
    assert_eq!(count_seam_edges(&rt), 1);
    assert_closed_manifold_edge_uses(&rt);
    // The top cap had its single closed circle rim split into 2 arc edges.
    let cap_edge_counts: Vec<usize> = rt
        .geometry
        .loops
        .iter()
        .map(|l| l.coedges().len())
        .collect();
    assert!(
        cap_edge_counts.contains(&2),
        "expected split cap loop: {cap_edge_counts:?}"
    );
    assert!(
        cap_edge_counts.contains(&1),
        "expected unsplit cap loop: {cap_edge_counts:?}"
    );
    assert!(
        cap_edge_counts.contains(&5),
        "expected 5-coedge cylinder loop: {cap_edge_counts:?}"
    );
    cadmpeg_measure::test_support::round_trip::measures_agree("split-rim cylinder", &ir, &rt)
        .expect("volume and area match");
}

#[test]
fn hollow_tube_adds_seams_to_both_outer_wall_and_reversed_inner_bore() {
    let (mut b, _, _, shell) = IrBuilder::new(BodyKind::Solid);
    let r_out = 6.0;
    let r_in = 3.0;
    let z0 = 0.0;
    let z1 = 10.0;

    let ob = b.closed_circle_edge(z0, r_out, Some(0.0));
    let ot = b.closed_circle_edge(z1, r_out, Some(1.2));
    let ib = b.closed_circle_edge(z0, r_in, Some(0.4));
    let it = b.closed_circle_edge(z1, r_in, Some(2.1));

    let cyl_out_s = b.surface(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            r_out,
        )
        .unwrap(),
    ));
    let cyl_in_s = b.surface(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            r_in,
        )
        .unwrap(),
    ));
    let bot_s = b.surface(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, z0),
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let top_s = b.surface(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, z1),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));

    let f_out = b.face(&shell, cyl_out_s, Sense::Forward);
    let l_ob = b.add_ring_loop(&f_out, &[(ob.clone(), Sense::Forward)]);
    let l_ot = b.add_ring_loop(&f_out, &[(ot.clone(), Sense::Reversed)]);
    b.set_unspecified_loops(&f_out, vec![l_ob, l_ot]);

    let f_in = b.face(&shell, cyl_in_s, Sense::Reversed);
    let l_ib = b.add_ring_loop(&f_in, &[(ib.clone(), Sense::Reversed)]);
    let l_it = b.add_ring_loop(&f_in, &[(it.clone(), Sense::Forward)]);
    b.set_unspecified_loops(&f_in, vec![l_ib, l_it]);

    let f_bot = b.face(&shell, bot_s, Sense::Forward);
    let l_b_out = b.add_ring_loop(&f_bot, &[(ob, Sense::Reversed)]);
    let l_b_in = b.add_ring_loop(&f_bot, &[(ib, Sense::Forward)]);
    b.set_classified_loops(&f_bot, l_b_out, vec![l_b_in]);

    let f_top = b.face(&shell, top_s, Sense::Forward);
    let l_t_out = b.add_ring_loop(&f_top, &[(ot, Sense::Forward)]);
    let l_t_in = b.add_ring_loop(&f_top, &[(it, Sense::Reversed)]);
    b.set_classified_loops(&f_top, l_t_out, vec![l_t_in]);

    let ir = b.finish();
    let out = export_with_seams(&ir, true);
    let rt = decode_step(&out);
    assert_eq!(count_seam_edges(&rt), 2);
    assert_closed_manifold_edge_uses(&rt);
    cadmpeg_measure::test_support::round_trip::measures_agree("hollow tube", &ir, &rt)
        .expect("tube volume and area match");
}

#[test]
fn solid_cone_frustum_gains_exact_line_seam_for_positive_and_negative_half_angle() {
    for (half_angle, cone_sense) in [
        (0.25_f64, Sense::Forward),
        (-0.25_f64, Sense::Forward),
        (0.25_f64, Sense::Reversed),
    ] {
        let z0 = 0.0;
        let z1 = 6.0;
        let r_base = 4.0;
        let slope = half_angle.tan();
        let r0 = r_base + z0 * slope;
        let r1 = r_base + z1 * slope;
        assert!(r0 > 0.5 && r1 > 0.5);

        let (mut b, _, _, shell) = IrBuilder::new(if cone_sense == Sense::Forward {
            BodyKind::Solid
        } else {
            BodyKind::Sheet
        });
        let bot_e = b.closed_circle_edge(z0, r0, Some(0.0));
        let top_e = b.closed_circle_edge(z1, r1, Some(1.0));
        let cone_s = b.surface(SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                r_base,
                1.0,
                half_angle,
            )
            .unwrap(),
        ));
        let cone_f = b.face(&shell, cone_s, cone_sense);
        let (bot_sense, top_sense) = match cone_sense {
            Sense::Forward => (Sense::Forward, Sense::Reversed),
            Sense::Reversed => (Sense::Reversed, Sense::Forward),
        };
        let l0 = b.add_ring_loop(&cone_f, &[(bot_e.clone(), bot_sense)]);
        let l1 = b.add_ring_loop(&cone_f, &[(top_e.clone(), top_sense)]);
        b.set_unspecified_loops(&cone_f, vec![l0, l1]);

        if cone_sense == Sense::Forward {
            let bot_s = b.surface(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, z0),
                    Vector3::new(0.0, 0.0, -1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            ));
            let top_s = b.surface(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, z1),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            ));
            let bot_f = b.face(&shell, bot_s, Sense::Forward);
            let bl = b.add_ring_loop(&bot_f, &[(bot_e, Sense::Reversed)]);
            b.set_classified_loops(&bot_f, bl, Vec::new());

            let top_f = b.face(&shell, top_s, Sense::Forward);
            let tl = b.add_ring_loop(&top_f, &[(top_e, Sense::Forward)]);
            b.set_classified_loops(&top_f, tl, Vec::new());
        }

        let ir = b.finish();
        let out = export_with_seams(&ir, true);
        assert_eq!(
            out.matches("LINE(").count(),
            1,
            "half_angle={half_angle} sense={cone_sense:?}: {out}"
        );
        let rt = decode_step(&out);
        assert_eq!(count_seam_edges(&rt), 1);
        if cone_sense == Sense::Forward {
            assert_closed_manifold_edge_uses(&rt);
        }
        cadmpeg_measure::test_support::round_trip::measures_agree("cone frustum", &ir, &rt)
            .expect("cone volume and area match");
    }
}

#[test]
fn cone_with_apex_is_left_unchanged() {
    let (mut b, _, _, shell) = IrBuilder::new(BodyKind::Sheet);
    let bot_e = b.closed_circle_edge(0.0, 3.0, Some(0.0));
    let half_angle = (-3.0_f64 / 6.0).atan();
    let cone_s = b.surface(SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
            1.0,
            half_angle,
        )
        .unwrap(),
    ));
    let cone_f = b.face(&shell, cone_s, Sense::Forward);
    let rim = b.add_ring_loop(&cone_f, &[(bot_e, Sense::Forward)]);
    let apex = b.add_vertex_loop(&cone_f, Point3::new(0.0, 0.0, 6.0));
    b.set_unspecified_loops(&cone_f, vec![rim, apex]);

    let ir = b.finish();
    assert_eq!(export_with_seams(&ir, true), export_with_seams(&ir, false));
}

#[test]
fn torus_band_outer_and_inner_and_reversed_frame_gain_exact_minor_circle_seam() {
    let major = 10.0_f64;
    let minor = 3.0_f64;
    for (label, inner_band, frame_reversed, negative_minor, face_sense) in [
        ("outer", false, false, false, Sense::Forward),
        ("inner", true, false, false, Sense::Forward),
        ("outer_rev_sense", false, false, false, Sense::Reversed),
        ("inner_rev_sense", true, false, false, Sense::Reversed),
        ("outer_rev_frame", false, true, false, Sense::Forward),
        ("outer_neg_minor", false, false, true, Sense::Forward),
        ("inner_neg_rev", true, true, true, Sense::Reversed),
    ] {
        let base = TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            major,
            if negative_minor { -minor } else { minor },
        )
        .unwrap();
        let torus = TorusSurface::with_parameter_frame_reversed(
            base.center(),
            *base.frame(),
            base.major_radius(),
            base.minor_radius(),
            frame_reversed,
        );
        // Rims at bottom (phi0 = -pi/2) and top (phi1 = +pi/2): both have radius = major, z = ±minor.
        let (mut b, _, _, shell) = IrBuilder::new(BodyKind::Sheet);
        let bot_e = b.closed_circle_edge(-minor, major, Some(0.0));
        let top_e = b.closed_circle_edge(minor, major, Some(0.8));
        let torus_s = b.surface(SolvedSurfaceGeometry::Torus(torus));
        let face = b.face(&shell, torus_s, face_sense);

        // Determine geometric outward direction along +u for bottom/top rim so
        // the chosen band lies to the left of the boundary.
        let surf_flip = if frame_reversed { -1.0 } else { 1.0 };
        let sense_flip = if face_sense == Sense::Forward {
            1.0
        } else {
            -1.0
        };
        let band_flip = if inner_band { -1.0 } else { 1.0 };
        let bot_forward = (surf_flip * sense_flip * band_flip) > 0.0;
        let l0 = b.add_ring_loop(
            &face,
            &[(
                bot_e,
                if bot_forward {
                    Sense::Forward
                } else {
                    Sense::Reversed
                },
            )],
        );
        let l1 = b.add_ring_loop(
            &face,
            &[(
                top_e,
                if bot_forward {
                    Sense::Reversed
                } else {
                    Sense::Forward
                },
            )],
        );
        b.set_unspecified_loops(&face, vec![l0, l1]);
        let ir = b.finish();

        let out = export_with_seams(&ir, true);
        let rt = decode_step(&out);
        assert_eq!(rt.geometry.loops.len(), 1, "{label}: {out}");
        assert_eq!(count_seam_edges(&rt), 1, "{label}: {out}");
        // Verify the seam curve is a minor CIRCLE of radius `minor` and NOT a line.
        assert!(!out.contains("LINE("), "{label}: unexpected LINE in {out}");
        let expected_area = if inner_band {
            2.0 * PI * minor * (major * PI - 2.0 * minor)
        } else {
            2.0 * PI * minor * (major * PI + 2.0 * minor)
        };
        let seam_curve_mid_radius = rt
            .geometry
            .edges
            .iter()
            .find_map(|edge| {
                let curve = rt
                    .geometry
                    .curves
                    .iter()
                    .find(|curve| Some(&curve.id) == edge.curve())?;
                let SolvedCurveGeometry::Circle(circ) = curve.geometry.solved()? else {
                    return None;
                };
                if (circ.radius().get() - minor).abs() > 1.0e-6 {
                    return None;
                }
                let range = edge.param_range()?.get();
                let mid = 0.5 * (range[0] + range[1]);
                let x_dir = *circ.frame().reference().as_raw();
                let y_dir = circ.frame().axis().as_raw().cross(x_dir);
                let (sin_m, cos_m) = mid.sin_cos();
                let pt = circ.center().get().translated(
                    Vector3::new(
                        x_dir.x * cos_m + y_dir.x * sin_m,
                        x_dir.y * cos_m + y_dir.y * sin_m,
                        x_dir.z * cos_m + y_dir.z * sin_m,
                    ),
                    circ.radius().get(),
                );
                Some(pt.x.hypot(pt.y))
            })
            .expect("minor-circle seam edge");
        let expected_mid_r = if inner_band {
            major - minor
        } else {
            major + minor
        };
        assert!(
            (seam_curve_mid_radius - expected_mid_r).abs() < 1.0e-6,
            "{label}: seam midpoint radius {seam_curve_mid_radius} != {expected_mid_r} (expected area {expected_area})"
        );
        // Compare every measured quantity (`area`, `area_centroid`, `bbox`)
        // directly; `measures_agree` also compares unavailable open-shell
        // `volume.shell-open` centroid candidates and complement box
        // candidates, which differ once a seam edge sits on the torus band.
        let before =
            cadmpeg_measure::test_support::round_trip::measured(label, &ir).expect("measure ir");
        let after =
            cadmpeg_measure::test_support::round_trip::measured(label, &rt).expect("measure rt");
        let b_body = &before.bodies()[0];
        let a_body = &after.bodies()[0];
        let b_area = b_body
            .area()
            .as_ref()
            .unwrap()
            .measured()
            .unwrap()
            .value()
            .value
            .get();
        let a_area = a_body
            .area()
            .as_ref()
            .unwrap()
            .measured()
            .unwrap()
            .value()
            .value
            .get();
        assert!(
            (a_area - expected_area).abs() < 1.0e-6 && (a_area - b_area).abs() < 1.0e-6,
            "{label}: area {a_area} vs before {b_area} (expected {expected_area})"
        );
        let b_ac = b_body
            .area_centroid()
            .as_ref()
            .unwrap()
            .measured()
            .unwrap()
            .value()
            .value
            .get();
        let a_ac = a_body
            .area_centroid()
            .as_ref()
            .unwrap()
            .measured()
            .unwrap()
            .value()
            .value
            .get();
        assert!(
            a_ac.distance(b_ac) < 1.0e-6,
            "{label}: area_centroid {a_ac:?} != {b_ac:?}"
        );
        let b_box = b_body.bbox().measured().unwrap().value();
        let a_box = a_body.bbox().measured().unwrap().value();
        assert!(
            a_box.min.get().distance(b_box.min.get()) < 1.0e-6
                && a_box.max.get().distance(b_box.max.get()) < 1.0e-6,
            "{label}: bbox ({:?}, {:?}) != ({:?}, {:?})",
            a_box.min.get(),
            a_box.max.get(),
            b_box.min.get(),
            b_box.max.get()
        );
    }
}

#[test]
fn closed_full_torus_is_left_unchanged() {
    let (mut b, _, _, shell) = IrBuilder::new(BodyKind::Solid);
    let torus_s = b.surface(SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
            3.0,
        )
        .unwrap(),
    ));
    let f = b.face(&shell, torus_s, Sense::Forward);
    b.set_unspecified_loops(&f, Vec::new());
    let ir = b.finish();
    assert_eq!(export_with_seams(&ir, true), export_with_seams(&ir, false));
}

#[test]
fn sphere_band_between_two_latitude_circles_is_left_unchanged() {
    let r = 5.0_f64;
    let z = 3.0_f64;
    let rho = (r * r - z * z).sqrt();
    let (mut b, _, _, shell) = IrBuilder::new(BodyKind::Sheet);
    let bot_e = b.closed_circle_edge(-z, rho, Some(0.0));
    let top_e = b.closed_circle_edge(z, rho, Some(0.0));
    let sphere_s = b.surface(SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            r,
        )
        .unwrap(),
    ));
    let f = b.face(&shell, sphere_s, Sense::Forward);
    let l0 = b.add_ring_loop(&f, &[(bot_e, Sense::Forward)]);
    let l1 = b.add_ring_loop(&f, &[(top_e, Sense::Reversed)]);
    b.set_unspecified_loops(&f, vec![l0, l1]);
    let ir = b.finish();

    assert_eq!(export_with_seams(&ir, true), export_with_seams(&ir, false));
}

#[test]
fn vertexless_periodic_rims_get_vertices_and_update_neighbour_caps() {
    let (mut b, _, _, shell) = IrBuilder::new(BodyKind::Solid);
    b.build_solid_cylinder(&shell, 4.0, 0.0, 8.0, None, None);
    let ir = b.finish();

    let out = export_with_seams(&ir, true);
    let rt = decode_step(&out);
    assert_eq!(count_seam_edges(&rt), 1);
    assert_closed_manifold_edge_uses(&rt);
    cadmpeg_measure::test_support::round_trip::measures_agree("vertexless rims", &ir, &rt)
        .expect("volume and area match");
}

#[test]
fn stacked_coaxial_cylinder_and_cone_stay_manifold() {
    let (mut b, _, _, shell) = IrBuilder::new(BodyKind::Solid);
    let r0 = 5.0_f64;
    let r1 = 3.0_f64;
    let z0 = 0.0_f64;
    let z1 = 4.0_f64;
    let z2 = 10.0_f64;
    let half_angle = ((r1 - r0) / (z2 - z1)).atan();
    let r_base_cone = r0 - z1 * half_angle.tan();

    let e0 = b.closed_circle_edge(z0, r0, Some(0.0));
    let e1 = b.closed_circle_edge(z1, r0, Some(1.0));
    let e2 = b.closed_circle_edge(z2, r1, Some(2.0));

    let cyl_s = b.surface(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            r0,
        )
        .unwrap(),
    ));
    let cone_s = b.surface(SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            r_base_cone,
            1.0,
            half_angle,
        )
        .unwrap(),
    ));
    let bot_s = b.surface(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, z0),
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let top_s = b.surface(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, z2),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));

    let cyl_f = b.face(&shell, cyl_s, Sense::Forward);
    let cl0 = b.add_ring_loop(&cyl_f, &[(e0.clone(), Sense::Forward)]);
    let cl1 = b.add_ring_loop(&cyl_f, &[(e1.clone(), Sense::Reversed)]);
    b.set_unspecified_loops(&cyl_f, vec![cl0, cl1]);

    let cone_f = b.face(&shell, cone_s, Sense::Forward);
    let kl0 = b.add_ring_loop(&cone_f, &[(e1, Sense::Forward)]);
    let kl1 = b.add_ring_loop(&cone_f, &[(e2.clone(), Sense::Reversed)]);
    b.set_unspecified_loops(&cone_f, vec![kl0, kl1]);

    let bot_f = b.face(&shell, bot_s, Sense::Forward);
    let bl = b.add_ring_loop(&bot_f, &[(e0, Sense::Reversed)]);
    b.set_classified_loops(&bot_f, bl, Vec::new());

    let top_f = b.face(&shell, top_s, Sense::Forward);
    let tl = b.add_ring_loop(&top_f, &[(e2, Sense::Forward)]);
    b.set_classified_loops(&top_f, tl, Vec::new());

    let ir = b.finish();
    let out = export_with_seams(&ir, true);
    let rt = decode_step(&out);
    assert_eq!(count_seam_edges(&rt), 2);
    assert_closed_manifold_edge_uses(&rt);
    cadmpeg_measure::test_support::round_trip::measures_agree("stacked cyl+cone", &ir, &rt)
        .expect("volume and area match");
}

#[test]
fn cylinder_with_interior_hole_keeps_hole_as_inner_bound() {
    let (mut b, _, _, shell) = IrBuilder::new(BodyKind::Sheet);
    let r = 5.0_f64;
    // Place rim vertices at theta = 0 (directly aligned with the hole) so the
    // seam chooser must move the seam clear of the hole loop.
    let bot_e = b.closed_circle_edge(0.0, r, Some(0.0));
    let top_e = b.closed_circle_edge(10.0, r, Some(0.0));
    let cyl_s = b.surface(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            r,
        )
        .unwrap(),
    ));
    let f = b.face(&shell, cyl_s, Sense::Forward);
    let l0 = b.add_ring_loop(&f, &[(bot_e, Sense::Forward)]);
    let l1 = b.add_ring_loop(&f, &[(top_e, Sense::Reversed)]);

    // Build an exact rectangular hole lying on the +X side of the cylinder
    // (azimuth in [-0.2, 0.2], z in [4.0, 6.0]) from two circle arcs and two lines.
    let (s_lo, c_lo) = (-0.2_f64).sin_cos();
    let (s_hi, c_hi) = (0.2_f64).sin_cos();
    let p_bl = Point3::new(r * c_lo, r * s_lo, 4.0);
    let p_br = Point3::new(r * c_hi, r * s_hi, 4.0);
    let p_tr = Point3::new(r * c_hi, r * s_hi, 6.0);
    let p_tl = Point3::new(r * c_lo, r * s_lo, 6.0);
    let v_bl = b.vertex(p_bl);
    let v_br = b.vertex(p_br);
    let v_tr = b.vertex(p_tr);
    let v_tl = b.vertex(p_tl);
    let c_bot = b.circle(4.0, r);
    let c_top = b.circle(6.0, r);
    let l_right_id = CurveId::mint(b.id("curve")).unwrap();
    b.ir.geometry.curves.push(Curve::new(
        l_right_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(p_br, Vector3::new(0.0, 0.0, 1.0))
                .unwrap(),
        )),
    ));
    let l_left_id = CurveId::mint(b.id("curve")).unwrap();
    b.ir.geometry.curves.push(Curve::new(
        l_left_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(p_bl, Vector3::new(0.0, 0.0, 1.0))
                .unwrap(),
        )),
    ));
    let e_bot = EdgeId::mint(b.id("edge")).unwrap();
    b.ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(v_bl.clone(), v_br.clone())),
        ..Edge::new(
            e_bot.clone(),
            EdgeCarrier::Bounded(
                c_bot,
                cadmpeg_ir::scalar::ParameterInterval::new([TAU - 0.2, TAU + 0.2]).unwrap(),
            ),
        )
    });
    let e_right = EdgeId::mint(b.id("edge")).unwrap();
    b.ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(v_br, v_tr.clone())),
        ..Edge::new(
            e_right.clone(),
            EdgeCarrier::Bounded(
                l_right_id,
                cadmpeg_ir::scalar::ParameterInterval::new([0.0, 2.0]).unwrap(),
            ),
        )
    });
    let e_top = EdgeId::mint(b.id("edge")).unwrap();
    b.ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(v_tl.clone(), v_tr)),
        ..Edge::new(
            e_top.clone(),
            EdgeCarrier::Bounded(
                c_top,
                cadmpeg_ir::scalar::ParameterInterval::new([TAU - 0.2, TAU + 0.2]).unwrap(),
            ),
        )
    });
    let e_left = EdgeId::mint(b.id("edge")).unwrap();
    b.ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(v_bl, v_tl)),
        ..Edge::new(
            e_left.clone(),
            EdgeCarrier::Bounded(
                l_left_id,
                cadmpeg_ir::scalar::ParameterInterval::new([0.0, 2.0]).unwrap(),
            ),
        )
    });
    // Clockwise from outside so the interior of the rectangle is excluded (hole).
    let lh = b.add_ring_loop(
        &f,
        &[
            (e_bot, Sense::Reversed),
            (e_left, Sense::Forward),
            (e_top, Sense::Forward),
            (e_right, Sense::Reversed),
        ],
    );
    b.set_unspecified_loops(&f, vec![l0, l1, lh]);
    let ir = b.finish();

    let out = export_with_seams(&ir, true);
    assert_eq!(out.matches("FACE_OUTER_BOUND").count(), 1, "{out}");
    assert_eq!(out.matches("FACE_BOUND").count(), 1, "{out}");
    assert_eq!(out.matches("LINE(").count(), 3, "{out}");
    let rt = decode_step(&out);
    assert_eq!(rt.geometry.faces.len(), 1);
    assert_eq!(rt.geometry.loops.len(), 2);
    assert_eq!(count_seam_edges(&rt), 1);
    // Confirm the seam edge lies outside the hole's azimuth band [-0.2, 0.2].
    let seam_x = rt
        .geometry
        .edges
        .iter()
        .find_map(|edge| {
            let range = edge.param_range()?.get();
            if (range[1] - range[0] - 10.0).abs() > 1.0e-6 {
                return None;
            }
            let curve = rt
                .geometry
                .curves
                .iter()
                .find(|curve| Some(&curve.id) == edge.curve())?;
            let SolvedCurveGeometry::Line(line) = curve.geometry.solved()? else {
                return None;
            };
            Some(line.origin().get().x)
        })
        .expect("full-height seam line");
    assert!(
        seam_x < 0.0,
        "expected seam moved away from hole, got x={seam_x}"
    );
}

#[test]
fn serial_and_parallel_emission_are_byte_identical_with_seams_enabled() {
    let (mut b, _, _, shell) = IrBuilder::new(BodyKind::Solid);
    b.build_solid_cylinder(&shell, 5.0, 0.0, 10.0, Some(0.0), Some(PI));
    let ir = b.finish();
    let options = StepWriteOptions {
        add_periodic_seams: true,
        ..StepWriteOptions::default()
    };
    let outputs = [1, 4].map(|workers| {
        let mut bytes = Vec::new();
        write_step_outcome_with_workers(
            &ir,
            &mut bytes,
            StepSchema::Ap214,
            &options,
            std::collections::HashSet::new(),
            write_context(),
            workers,
        )
        .expect("write");
        bytes
    });
    assert_eq!(outputs[0], outputs[1]);
}
