// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for exact analytic B-rep solid extrusion
//! synthesis in [`crate::brep`].

use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::io::Cursor;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::{BodyKind, FaceLoops, Sense};
use cadmpeg_ir::CadIr;

use crate::loss::IdfLossCode;
use crate::test_support::{build_idf3_board_mm, build_idf3_library};
use crate::IdfCodec;

fn decode_design(bytes: &[u8]) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let decoded = IdfCodec
        .decode(
            &mut Cursor::new(bytes),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let ir = decoded.ir().clone();
    let losses = decoded.report().losses.clone();
    (ir, losses)
}

fn assert_clean_validation(ir: &CadIr) {
    let report = cadmpeg_check::validate::validate_neutral(ir).unwrap();
    let problems: Vec<_> = report
        .findings
        .iter()
        .filter(|f| matches!(f.severity, Severity::Error | Severity::Warning))
        .collect();
    assert!(
        problems.is_empty(),
        "expected 0 validation errors/warnings, got:\n{problems:#?}"
    );
}

fn assert_closed_orientable_manifold(ir: &CadIr, body_idx: usize) {
    let body = &ir.geometry.bodies[body_idx];
    assert_eq!(body.kind, BodyKind::Solid);

    let regions: Vec<_> = ir
        .geometry
        .regions
        .iter()
        .filter(|r| r.body == body.id)
        .collect();
    assert_eq!(regions.len(), 1);
    let shells: Vec<_> = ir
        .geometry
        .shells
        .iter()
        .filter(|s| s.region == regions[0].id)
        .collect();
    assert_eq!(shells.len(), 1);

    let faces: Vec<_> = ir
        .geometry
        .faces
        .iter()
        .filter(|f| f.shell == shells[0].id)
        .collect();
    let face_ids: std::collections::BTreeSet<_> = faces.iter().map(|f| &f.id).collect();
    let loops: Vec<_> = ir
        .geometry
        .loops
        .iter()
        .filter(|l| face_ids.contains(&l.face))
        .collect();
    let loop_ids: std::collections::BTreeSet<_> = loops.iter().map(|l| &l.id).collect();
    let coedges: Vec<_> = ir
        .geometry
        .coedges
        .iter()
        .filter(|c| loop_ids.contains(&c.owner_loop))
        .collect();

    let coedge_map: BTreeMap<_, _> = coedges.iter().map(|c| (&c.id, *c)).collect();
    let mut edge_uses: BTreeMap<_, (usize, usize)> = BTreeMap::new();
    for ce in &coedges {
        assert!(
            !ce.pcurves.is_empty(),
            "coedge {} missing pcurve",
            ce.id.as_str()
        );
        assert_ne!(
            ce.radial_next,
            ce.id,
            "coedge {} is laminar (self radial_next)",
            ce.id.as_str()
        );
        let twin = coedge_map.get(&ce.radial_next).expect("twin coedge exists");
        assert_eq!(
            twin.radial_next,
            ce.id,
            "radial_next is not involutive on {}",
            ce.id.as_str()
        );
        assert_eq!(twin.edge, ce.edge, "radial twin references different edge");
        assert_ne!(
            twin.sense,
            ce.sense,
            "radial twins must have opposite senses on edge {}",
            ce.edge.as_str()
        );
        let entry = edge_uses.entry(&ce.edge).or_insert((0, 0));
        match ce.sense {
            Sense::Forward => entry.0 += 1,
            Sense::Reversed => entry.1 += 1,
        }
    }
    for (edge_id, (fwd, rev)) in edge_uses {
        assert_eq!(
            (fwd, rev),
            (1, 1),
            "edge {} must have exactly 1 forward and 1 reversed coedge",
            edge_id.as_str()
        );
    }
}

/// Integrate the exact signed volume of a closed B-rep solid via the divergence
/// theorem (`V = (1/3) * sum_{tri} (a · (b × c)) / 2`).
///
/// - Planar faces contribute triangles formed from each coedge ring around the
///   plane origin (with `face.sense` governing the outward normal check).
/// - Cylindrical faces contribute oriented quad strips directly on the
///   `CylinderSurface` parameter domain between their bottom and top bounds
///   (with `face.sense` governing outward vs bore normal orientation).
fn sample_body_volume(ir: &CadIr, body_idx: usize) -> f64 {
    let body = &ir.geometry.bodies[body_idx];
    let regions: Vec<_> = ir
        .geometry
        .regions
        .iter()
        .filter(|r| r.body == body.id)
        .collect();
    let shells: Vec<_> = ir
        .geometry
        .shells
        .iter()
        .filter(|s| s.region == regions[0].id)
        .collect();
    let faces: Vec<_> = ir
        .geometry
        .faces
        .iter()
        .filter(|f| f.shell == shells[0].id)
        .collect();

    let surf_map: BTreeMap<_, _> = ir.geometry.surfaces.iter().map(|s| (&s.id, s)).collect();
    let loop_map: BTreeMap<_, _> = ir.geometry.loops.iter().map(|l| (&l.id, l)).collect();
    let ce_map: BTreeMap<_, _> = ir.geometry.coedges.iter().map(|c| (&c.id, c)).collect();
    let edge_map: BTreeMap<_, _> = ir.geometry.edges.iter().map(|e| (&e.id, e)).collect();
    let curve_map: BTreeMap<_, _> = ir.geometry.curves.iter().map(|c| (&c.id, c)).collect();

    let origin = cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0);
    let mut six_vol = 0.0_f64;

    let add_tri = |six_vol: &mut f64,
                   a: cadmpeg_ir::math::Point3,
                   b: cadmpeg_ir::math::Point3,
                   c: cadmpeg_ir::math::Point3| {
        let va = a.vector_from(origin);
        let vb = b.vector_from(origin);
        let vc = c.vector_from(origin);
        *six_vol += va.dot(vb.cross(vc));
    };

    for face in faces {
        let surf = &surf_map[&face.surface].geometry;
        let boundary = face.loops.boundary().expect("classified boundary");
        match surf {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => {
                // Verify face normal matches loop winding: for each loop, sample
                // closed polyline and fan triangles from plane origin.
                let apex = plane.origin().get();
                let normal = match face.sense {
                    Sense::Forward => *plane.frame().axis().as_raw(),
                    Sense::Reversed => plane.frame().axis().reversed().as_raw().to_owned(),
                };
                let mut plane_area_2 = 0.0_f64;
                for lid in boundary.iter() {
                    let lp = loop_map[lid];
                    let mut pts = Vec::new();
                    for cid in lp.coedges() {
                        let ce = ce_map[cid];
                        let edge = edge_map[&ce.edge];
                        let curve = curve_map[edge.curve().expect("edge curve")];
                        let range = edge.param_range().expect("edge param range").get();
                        let (t0, t1) = match ce.sense {
                            Sense::Forward => (range[0], range[1]),
                            Sense::Reversed => (range[1], range[0]),
                        };
                        match &curve.geometry {
                            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) => {
                                let o = line.origin().get();
                                let d = *line.direction().as_raw();
                                pts.push(o.translated(d, t0));
                            }
                            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => {
                                let center = circle.center().get();
                                let radius = circle.radius().get();
                                let x_axis = *circle.frame().reference().as_raw();
                                let y_axis = circle.frame().axis().as_raw().cross(x_axis);
                                let steps = 256usize;
                                for s in 0..steps {
                                    let frac = cadmpeg_core::convert::f64_from_index(s).unwrap()
                                        / cadmpeg_core::convert::f64_from_index(steps).unwrap();
                                    let angle = t0 + frac * (t1 - t0);
                                    pts.push(
                                        center
                                            .translated(x_axis, radius * angle.cos())
                                            .translated(y_axis, radius * angle.sin()),
                                    );
                                }
                            }
                            other => panic!("unexpected curve geometry: {other:?}"),
                        }
                    }
                    let n = pts.len();
                    for i in 0..n {
                        let p0 = pts[i];
                        let p1 = pts[(i + 1) % n];
                        add_tri(&mut six_vol, apex, p0, p1);
                        let e0 = p0.vector_from(apex);
                        let e1 = p1.vector_from(apex);
                        plane_area_2 += e0.cross(e1).dot(normal);
                    }
                }
                assert!(
                    plane_area_2 > 0.0,
                    "planar face {} has non-positive outward projected area ({plane_area_2})",
                    face.id.as_str()
                );
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cyl)) => {
                // Find the UV bounding box of this cylindrical face from its pcurves.
                let lid = boundary.iter().next().expect("cylinder outer loop");
                let lp = loop_map[lid];
                let mut u_min = f64::INFINITY;
                let mut u_max = f64::NEG_INFINITY;
                let mut v_min = f64::INFINITY;
                let mut v_max = f64::NEG_INFINITY;
                for cid in lp.coedges() {
                    let ce = ce_map[cid];
                    let pc_use = &ce.pcurves[0];
                    let pc = ir
                        .geometry
                        .pcurves
                        .iter()
                        .find(|p| p.id == pc_use.pcurve)
                        .expect("pcurve exists");
                    let [s0, s1] = pc_use.parameter_range.expect("pcurve range").endpoints();
                    let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line) = &pc.geometry
                    else {
                        panic!("expected LinePcurve on cylinder face");
                    };
                    let o = line.origin().as_raw();
                    let d = line.direction().as_raw();
                    for s in [s0, s1] {
                        let u = o.u + s * d.u;
                        let v = o.v + s * d.v;
                        u_min = u_min.min(u);
                        u_max = u_max.max(u);
                        v_min = v_min.min(v);
                        v_max = v_max.max(v);
                    }
                }
                let c = cyl.origin().get();
                let r = cyl.radius().get();
                let axis = *cyl.frame().axis().as_raw();
                let x = *cyl.frame().reference().as_raw();
                let y = axis.cross(x);
                let pt = |u: f64, v: f64| {
                    c.translated(x, r * u.cos())
                        .translated(y, r * u.sin())
                        .translated(axis, v)
                };
                let steps = 256usize;
                for s in 0..steps {
                    let f0 = cadmpeg_core::convert::f64_from_index(s).unwrap()
                        / cadmpeg_core::convert::f64_from_index(steps).unwrap();
                    let f1 = cadmpeg_core::convert::f64_from_index(s + 1).unwrap()
                        / cadmpeg_core::convert::f64_from_index(steps).unwrap();
                    let u0 = u_min + f0 * (u_max - u_min);
                    let u1 = u_min + f1 * (u_max - u_min);
                    let p00 = pt(u0, v_min);
                    let p10 = pt(u1, v_min);
                    let p11 = pt(u1, v_max);
                    let p01 = pt(u0, v_max);
                    match face.sense {
                        Sense::Forward => {
                            add_tri(&mut six_vol, p00, p10, p11);
                            add_tri(&mut six_vol, p00, p11, p01);
                        }
                        Sense::Reversed => {
                            add_tri(&mut six_vol, p00, p11, p10);
                            add_tri(&mut six_vol, p00, p01, p11);
                        }
                    }
                }
            }
            other => panic!("unexpected surface geometry: {other:?}"),
        }
    }

    six_vol / 6.0
}

#[test]
fn rectangular_board_synthesizes_exact_6_face_box_solid() {
    let data = concat!(
        ".HEADER\n",
        "BOARD_FILE 3.0 \"CleanRoom\" 2026/02/01.00:00:00 1\n",
        "\"RECT_BOARD\" MM\n",
        ".END_HEADER\n",
        ".BOARD_OUTLINE\n",
        "MCAD\n",
        "2.5\n",
        "0 0.0 0.0 0.0\n",
        "0 80.0 0.0 0.0\n",
        "0 80.0 50.0 0.0\n",
        "0 0.0 50.0 0.0\n",
        "0 0.0 0.0 0.0\n",
        ".END_BOARD_OUTLINE\n",
    );
    let (ir, losses) = decode_design(data.as_bytes());
    assert_clean_validation(&ir);
    assert!(!losses
        .iter()
        .any(|l| IdfLossCode::ExtrusionPending.matches(l)));

    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.faces.len(), 6);
    assert_eq!(ir.geometry.edges.len(), 12);
    assert_eq!(ir.geometry.vertices.len(), 8);
    assert!(ir.geometry.surfaces.iter().all(|s| matches!(
        s.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
    )));
    assert_closed_orientable_manifold(&ir, 0);

    // Volume must be positive (outward normals) and equal W * H * T.
    let expected = 80.0 * 50.0 * 2.5;
    let actual = sample_body_volume(&ir, 0);
    assert!(
        (actual - expected).abs() < 1e-6,
        "expected volume {expected}, got {actual}"
    );
}

#[test]
fn idf3_board_with_arc_cutouts_and_drilled_holes_matches_exact_volume() {
    let data = build_idf3_board_mm();
    let (ir, losses) = decode_design(&data);
    assert_clean_validation(&ir);
    assert!(!losses
        .iter()
        .any(|l| IdfLossCode::ExtrusionPending.matches(l)));

    // Body 0: BOARD_OUTLINE, Body 1: OTHER_OUTLINE:SHIELD_CAN.
    assert_eq!(ir.geometry.bodies.len(), 2);
    assert_closed_orientable_manifold(&ir, 0);
    assert_closed_orientable_manifold(&ir, 1);

    let board = &ir.geometry.bodies[0];
    assert_eq!(board.name.as_deref(), Some("BOARD_OUTLINE"));
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.is_root())
        .unwrap();
    assert_eq!(root.bodies.len(), 2);

    // Verify top & bottom faces of board each carry 6 inner hole loops:
    // 1 rectangular cutout + 1 circular cutout + 4 drilled holes.
    let region = ir
        .geometry
        .regions
        .iter()
        .find(|r| r.body == board.id)
        .unwrap();
    let shell = ir
        .geometry
        .shells
        .iter()
        .find(|s| s.region == region.id)
        .unwrap();
    let board_faces: Vec<_> = ir
        .geometry
        .faces
        .iter()
        .filter(|f| f.shell == shell.id)
        .collect();
    let six_hole_faces = board_faces
        .iter()
        .filter(|f| matches!(&f.loops, FaceLoops::Classified { inner, .. } if inner.len() == 6))
        .count();
    assert_eq!(
        six_hole_faces, 2,
        "top and bottom board faces must have 6 inner loops"
    );

    // Verify cylindrical faces exist for: 1 corner fillet + 1 circular cutout + 4 drilled holes = 6.
    let surf_map: BTreeMap<_, _> = ir.geometry.surfaces.iter().map(|s| (&s.id, s)).collect();
    let cyl_count = board_faces
        .iter()
        .filter(|f| {
            matches!(
                surf_map[&f.surface].geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
            )
        })
        .count();
    assert_eq!(cyl_count, 6);

    // Expected board volume:
    // outer: 100 * 60 - (5*5 - pi*5*5/4) = 5975 + 6.25*pi
    // rect cutout: 15 * 10 = 150
    // circle cutout: pi * 4^2 = 16*pi
    // holes: pi * (1.6^2 + 1.6^2 + 0.4^2 + 0.2^2) = 5.32*pi
    let outer_area = 100.0 * 60.0 - (25.0 - 0.25 * PI * 25.0);
    let rect_cutout_area = 15.0 * 10.0;
    let circ_cutout_area = PI * 16.0;
    let holes_area = PI * (1.6 * 1.6 + 1.6 * 1.6 + 0.4 * 0.4 + 0.2 * 0.2);
    let expected_board_vol = (outer_area - rect_cutout_area - circ_cutout_area - holes_area) * 1.6;
    let actual_board_vol = sample_body_volume(&ir, 0);
    let rel_err = (actual_board_vol - expected_board_vol).abs() / expected_board_vol;
    assert!(
        rel_err < 1e-3,
        "expected board volume {expected_board_vol}, got {actual_board_vol} (rel_err {rel_err})"
    );

    // Shield can (.OTHER_OUTLINE): 20 x 15 x 4.5 = 1350 mm^3.
    let expected_shield_vol = 20.0 * 15.0 * 4.5;
    let actual_shield_vol = sample_body_volume(&ir, 1);
    assert!(
        (actual_shield_vol - expected_shield_vol).abs() < 1e-6,
        "expected shield volume {expected_shield_vol}, got {actual_shield_vol}"
    );
}

#[test]
fn full_circle_board_and_concave_arc_notch_extrude_with_exact_volumes() {
    // Full-circle board: R = 25 mm, thickness = 1.6 mm, center hole r = 5 mm.
    let disc = concat!(
        ".HEADER\n",
        "BOARD_FILE 3.0 \"CleanRoom\" 2026/02/01.00:00:00 1\n",
        "\"DISC\" MM\n",
        ".END_HEADER\n",
        ".BOARD_OUTLINE\n",
        "MCAD\n",
        "1.6\n",
        "0 0.0 0.0 0.0\n",
        "0 25.0 0.0 360.0\n",
        ".END_BOARD_OUTLINE\n",
        ".DRILLED_HOLES\n",
        "10.0 0.0 0.0 NPTH BOARD\n",
        ".END_DRILLED_HOLES\n",
    );
    let (ir, losses) = decode_design(disc.as_bytes());
    assert_clean_validation(&ir);
    assert!(!losses
        .iter()
        .any(|l| IdfLossCode::ExtrusionPending.matches(l)));
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.faces.len(), 4); // top, bottom, outer cyl, inner bore cyl
    assert_closed_orientable_manifold(&ir, 0);
    let expected_disc_vol = PI * (25.0 * 25.0 - 5.0 * 5.0) * 1.6;
    let actual_disc_vol = sample_body_volume(&ir, 0);
    assert!(
        (actual_disc_vol - expected_disc_vol).abs() / expected_disc_vol < 1e-3,
        "expected disc vol {expected_disc_vol}, got {actual_disc_vol}"
    );

    // Rectangle 40 x 20 with a concave semicircular notch (CW -180 deg, R = 5) on right edge.
    let notched = concat!(
        ".HEADER\n",
        "BOARD_FILE 3.0 \"CleanRoom\" 2026/02/01.00:00:00 1\n",
        "\"NOTCH\" MM\n",
        ".END_HEADER\n",
        ".BOARD_OUTLINE\n",
        "MCAD\n",
        "2.0\n",
        "0 0.0 0.0 0.0\n",
        "0 40.0 0.0 0.0\n",
        "0 40.0 5.0 0.0\n",
        "0 40.0 15.0 -180.0\n",
        "0 40.0 20.0 0.0\n",
        "0 0.0 20.0 0.0\n",
        "0 0.0 0.0 0.0\n",
        ".END_BOARD_OUTLINE\n",
    );
    let (ir_n, losses_n) = decode_design(notched.as_bytes());
    assert_clean_validation(&ir_n);
    assert!(!losses_n
        .iter()
        .any(|l| IdfLossCode::ExtrusionPending.matches(l)));
    assert_eq!(ir_n.geometry.bodies.len(), 1);
    assert_closed_orientable_manifold(&ir_n, 0);
    let expected_notch_vol = (40.0 * 20.0 - 0.5 * PI * 25.0) * 2.0;
    let actual_notch_vol = sample_body_volume(&ir_n, 0);
    assert!(
        (actual_notch_vol - expected_notch_vol).abs() / expected_notch_vol < 1e-3,
        "expected notch vol {expected_notch_vol}, got {actual_notch_vol}"
    );
}

#[test]
fn library_electrical_and_mechanical_footprints_extrude_exact_solids() {
    let data = build_idf3_library();
    let (ir, losses) = decode_design(&data);
    assert_clean_validation(&ir);
    assert!(!losses
        .iter()
        .any(|l| IdfLossCode::ExtrusionPending.matches(l)));

    assert_eq!(ir.geometry.bodies.len(), 2);
    assert_closed_orientable_manifold(&ir, 0);
    assert_closed_orientable_manifold(&ir, 1);

    // R0603: 1.6 x 0.8 x 0.45 mm.
    let expected_r = 1.6 * 0.8 * 0.45;
    let actual_r = sample_body_volume(&ir, 0);
    assert!(
        (actual_r - expected_r).abs() < 1e-6,
        "expected R0603 volume {expected_r}, got {actual_r}"
    );

    // STANDOFF_M3: radius 100 THOU = 2.54 mm, height 250 THOU = 6.35 mm.
    let r_mm = 100.0 * 0.0254;
    let h_mm = 250.0 * 0.0254;
    let expected_s = PI * r_mm * r_mm * h_mm;
    let actual_s = sample_body_volume(&ir, 1);
    assert!(
        (actual_s - expected_s).abs() / expected_s < 1e-3,
        "expected STANDOFF_M3 volume {expected_s}, got {actual_s}"
    );

    // Each footprint definition owns its synthesized body.
    let r_def = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.source_name.as_deref() == Some("R0603"))
        .unwrap();
    assert_eq!(r_def.bodies.len(), 1);
    let s_def = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.source_name.as_deref() == Some("STANDOFF_M3"))
        .unwrap();
    assert_eq!(s_def.bodies.len(), 1);

    // Also verify a rounded-rectangle component footprint in mm.
    let rounded_emp = concat!(
        ".HEADER\n",
        "LIBRARY_FILE 3.0 \"CleanRoom\" 2026/02/01.00:00:00 1\n",
        ".END_HEADER\n",
        ".ELECTRICAL\n",
        "QFN16 PART16 MM 1.0\n",
        "0 -2.0 -3.0 0.0\n",
        "0 2.0 -3.0 0.0\n",
        "0 3.0 -2.0 90.0\n",
        "0 3.0 2.0 0.0\n",
        "0 2.0 3.0 90.0\n",
        "0 -2.0 3.0 0.0\n",
        "0 -3.0 2.0 90.0\n",
        "0 -3.0 -2.0 0.0\n",
        "0 -2.0 -3.0 90.0\n",
        ".END_ELECTRICAL\n",
    );
    let (ir_q, losses_q) = decode_design(rounded_emp.as_bytes());
    assert_clean_validation(&ir_q);
    assert!(!losses_q
        .iter()
        .any(|l| IdfLossCode::ExtrusionPending.matches(l)));
    assert_eq!(ir_q.geometry.bodies.len(), 1);
    assert_closed_orientable_manifold(&ir_q, 0);
    // 6 x 6 minus four 1x1 corners plus circle of radius 1 = 32 + pi.
    let expected_q = (32.0 + PI) * 1.0;
    let actual_q = sample_body_volume(&ir_q, 0);
    assert!(
        (actual_q - expected_q).abs() / expected_q < 1e-3,
        "expected QFN16 volume {expected_q}, got {actual_q}"
    );
}

#[test]
fn zero_thickness_overlapping_hole_and_degenerate_loop_emit_extrusion_pending() {
    // Zero-thickness board.
    let zero_t = concat!(
        ".HEADER\n",
        "BOARD_FILE 3.0 \"CleanRoom\" 2026/02/01.00:00:00 1\n",
        "\"ZERO\" MM\n",
        ".END_HEADER\n",
        ".BOARD_OUTLINE\n",
        "MCAD\n",
        "0.0\n",
        "0 0.0 0.0 0.0\n",
        "0 10.0 0.0 0.0\n",
        "0 10.0 10.0 0.0\n",
        "0 0.0 10.0 0.0\n",
        "0 0.0 0.0 0.0\n",
        ".END_BOARD_OUTLINE\n",
    );
    let (ir_z, losses_z) = decode_design(zero_t.as_bytes());
    assert_clean_validation(&ir_z);
    assert!(ir_z.geometry.bodies.is_empty());
    assert!(losses_z
        .iter()
        .any(|l| IdfLossCode::ExtrusionPending.matches(l)));

    // Boundary-intersecting hole + outside hole + valid interior hole.
    let bad_hole = concat!(
        ".HEADER\n",
        "BOARD_FILE 3.0 \"CleanRoom\" 2026/02/01.00:00:00 1\n",
        "\"BAD_HOLE\" MM\n",
        ".END_HEADER\n",
        ".BOARD_OUTLINE\n",
        "MCAD\n",
        "1.6\n",
        "0 0.0 0.0 0.0\n",
        "0 40.0 0.0 0.0\n",
        "0 40.0 40.0 0.0\n",
        "0 0.0 40.0 0.0\n",
        "0 0.0 0.0 0.0\n",
        ".END_BOARD_OUTLINE\n",
        ".DRILLED_HOLES\n",
        "4.0 20.0 20.0 NPTH BOARD\n",
        "6.0 1.0 20.0 NPTH BOARD\n",
        "4.0 50.0 20.0 NPTH NOREFDES\n",
        "4.0 22.0 20.0 NPTH BOARD\n",
        ".END_DRILLED_HOLES\n",
    );
    let (ir_h, losses_h) = decode_design(bad_hole.as_bytes());
    assert_clean_validation(&ir_h);
    assert_eq!(ir_h.geometry.bodies.len(), 1);
    assert_closed_orientable_manifold(&ir_h, 0);
    // Only the first hole (20, 20, d=4) qualifies; the other 3 are rejected cleanly.
    let expected_h = (40.0 * 40.0 - PI * 2.0 * 2.0) * 1.6;
    let actual_h = sample_body_volume(&ir_h, 0);
    assert!(
        (actual_h - expected_h).abs() / expected_h < 1e-3,
        "expected board vol with 1 qualifying hole {expected_h}, got {actual_h}"
    );
    assert!(losses_h
        .iter()
        .any(|l| IdfLossCode::ExtrusionPending.matches(l)));

    // Degenerate zero-area loop.
    let degen = concat!(
        ".HEADER\n",
        "BOARD_FILE 3.0 \"CleanRoom\" 2026/02/01.00:00:00 1\n",
        "\"DEGEN\" MM\n",
        ".END_HEADER\n",
        ".BOARD_OUTLINE\n",
        "MCAD\n",
        "1.6\n",
        "0 0.0 0.0 0.0\n",
        "0 10.0 0.0 0.0\n",
        "0 5.0 0.0 0.0\n",
        "0 0.0 0.0 0.0\n",
        ".END_BOARD_OUTLINE\n",
    );
    let (ir_d, losses_d) = decode_design(degen.as_bytes());
    assert_clean_validation(&ir_d);
    assert!(ir_d.geometry.bodies.is_empty());
    assert!(losses_d
        .iter()
        .any(|l| IdfLossCode::ExtrusionPending.matches(l)));

    // Self-intersecting bowtie loop.
    let bowtie = concat!(
        ".HEADER\n",
        "BOARD_FILE 3.0 \"CleanRoom\" 2026/02/01.00:00:00 1\n",
        "\"BOWTIE\" MM\n",
        ".END_HEADER\n",
        ".BOARD_OUTLINE\n",
        "MCAD\n",
        "1.6\n",
        "0 0.0 0.0 0.0\n",
        "0 10.0 10.0 0.0\n",
        "0 10.0 0.0 0.0\n",
        "0 0.0 10.0 0.0\n",
        "0 0.0 0.0 0.0\n",
        ".END_BOARD_OUTLINE\n",
    );
    let (ir_b, losses_b) = decode_design(bowtie.as_bytes());
    assert_clean_validation(&ir_b);
    assert!(ir_b.geometry.bodies.is_empty());
    assert!(losses_b
        .iter()
        .any(|l| IdfLossCode::ExtrusionPending.matches(l)));
}
