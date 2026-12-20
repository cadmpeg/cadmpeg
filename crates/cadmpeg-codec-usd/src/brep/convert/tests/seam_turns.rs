// SPDX-License-Identifier: Apache-2.0
//! Full-turn periodic domains for faces with seam edges, poles, or revolutions.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::super::{
    closed_turn_axis, elliptic_arc, line, nurbs_only, periodic_span, surface_domain, LoopTrace,
};
use super::{line_pcurve, sphere_of_two, unit_cone};
use crate::brep::{
    AnalyticSurface, Brep, Catalog, EdgeRecord, FaceRecord, Frame, LoopRecord, NurbsCurveRecord,
    OrientedEdgeRecord, ShellRecord, SurfaceKind,
};

fn unit_cylinder() -> AnalyticSurface {
    AnalyticSurface {
        kind: SurfaceKind::Cylinder,
        params: vec![1.0],
        ..unit_cone()
    }
}

fn standard_torus() -> AnalyticSurface {
    AnalyticSurface {
        kind: SurfaceKind::Torus,
        params: vec![3.0, 1.0],
        ..unit_cone()
    }
}

/// A loop whose pcurves start and end at `end` and cover `u_span`.
fn seam_loop(use_: usize, end: [f64; 2], u_span: [f64; 2]) -> LoopTrace {
    LoopTrace {
        uses: vec![use_],
        ends: [end, end],
        u_span,
        v_span: [0.0, 1.0],
        pole: false,
    }
}

#[test]
fn closed_turn_snaps_a_seam_loop_in_u() {
    let loops = [seam_loop(0, [0.0, 0.0], [0.0, TAU])];
    let whole = closed_turn_axis(&unit_cylinder(), &loops, 0).expect("one turn");
    assert_eq!(whole.domain, [0.0, TAU]);
    assert!(whole.shifts.is_empty());
}

#[test]
fn closed_turn_snaps_a_slightly_narrow_seam_loop_from_its_lower_end() {
    let offset = 4.33e-7;
    let loops = [seam_loop(0, [offset, 0.0], [offset, TAU - offset])];
    let whole = closed_turn_axis(&unit_cylinder(), &loops, 0).expect("one turn");
    assert_eq!(whole.domain, [offset, offset + TAU]);
}

#[test]
fn closed_turn_centers_a_tiny_overshoot_within_full_turn() {
    let overshoot = 1e-11;
    let loops = [seam_loop(0, [0.0, 0.0], [-overshoot, TAU + overshoot])];
    let whole = closed_turn_axis(&unit_cylinder(), &loops, 0).expect("one turn");
    assert_eq!(whole.domain, [0.0, TAU]);
}

#[test]
fn closed_turn_shifts_an_inner_hole_into_the_seam_turn() {
    let mut hole = seam_loop(1, [TAU + 1.0, 0.5], [TAU + 0.8, TAU + 1.2]);
    hole.v_span = [0.3, 0.7];
    let loops = [seam_loop(0, [0.0, 0.0], [0.0, TAU]), hole];
    let whole = closed_turn_axis(&unit_cylinder(), &loops, 0).expect("one turn");
    assert_eq!(whole.domain, [0.0, TAU]);
    assert_eq!(whole.shifts, [(1, -TAU)]);
}

#[test]
fn closed_turn_supports_poles_and_spheres_in_u() {
    let mut cone_seam = seam_loop(0, [0.0, 0.0], [-TAU, 0.0]);
    cone_seam.pole = true;
    let cone_whole = closed_turn_axis(&unit_cone(), &[cone_seam], 0).expect("cone turn");
    assert_eq!(cone_whole.domain, [-TAU, 0.0]);
    assert!(cone_whole.shifts.is_empty());

    let mut sphere_seam = seam_loop(0, [0.0, 0.0], [0.0, TAU]);
    sphere_seam.pole = true;
    let sphere_whole = closed_turn_axis(&sphere_of_two(), &[sphere_seam], 0).expect("sphere turn");
    assert_eq!(sphere_whole.domain, [0.0, TAU]);
    assert!(sphere_whole.shifts.is_empty());
}

#[test]
fn closed_turn_supports_torus_tube_v() {
    let mut v_seam = seam_loop(0, [0.0, 0.0], [0.0, FRAC_PI_2]);
    v_seam.v_span = [0.0, TAU];
    let whole = closed_turn_axis(&standard_torus(), &[v_seam], 1).expect("torus v turn");
    assert_eq!(whole.domain, [0.0, TAU]);
}

#[test]
fn closed_turn_rejects_partial_turns_and_crossing_holes() {
    let partial = [seam_loop(0, [0.0, 0.0], [0.0, PI])];
    assert!(closed_turn_axis(&unit_cylinder(), &partial, 0).is_none());

    let hole = seam_loop(1, [-3e-6, 0.5], [-3e-6, 1.0]);
    let crossing = [seam_loop(0, [0.0, 0.0], [0.0, TAU]), hole];
    assert!(closed_turn_axis(&unit_cylinder(), &crossing, 0).is_none());
}

#[test]
fn periodic_span_snaps_full_turn_and_widens_partial_turn() {
    let full = periodic_span([0.0, TAU].into_iter()).expect("span");
    assert_eq!(full, [0.0, TAU]);
    let partial = periodic_span([0.0, PI].into_iter()).expect("span");
    assert!(partial[0] < 0.0 && partial[1] > PI);
}

/// Checks that first and last `u` control-point columns coincide and all trim
/// pcurves sit within `u`.
fn assert_u_closed_and_trimmed(converted: &Brep) {
    let surface = &converted.nurbs_surfaces[0];
    let [u, _] = surface_domain(surface).expect("domain");
    assert!((u[1] - u[0] - TAU).abs() <= 1e-12, "{u:?}");
    let tail = (surface.u_count - 1) * surface.v_count;
    for row in 0..surface.v_count {
        assert_eq!(surface.points[row], surface.points[tail + row]);
        assert_eq!(surface.weights[row], surface.weights[tail + row]);
    }
    let fit = 1e-10;
    for pcurve in &converted.nurbs_pcurves {
        for point in &pcurve.points {
            assert!(
                point[0] >= u[0] - fit && point[0] <= u[1] + fit,
                "{point:?} {u:?}"
            );
        }
    }
}

/// A full cylinder side face whose single loop uses a vertical seam edge twice
/// converts with an exact `2π` `u` span and matching seam control-point columns.
#[test]
fn a_cylinder_side_with_a_seam_edge_converts_on_one_turn_with_matching_seam() {
    let circle_at = |height: f64| {
        elliptic_arc(
            [0.0, 0.0, height],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            0.0,
            TAU,
        )
        .0
    };
    let seam = line([1.0, 0.0, 0.0], [1.0, 0.0, 1.0], 0.0, 1.0);
    let brep = Brep {
        vertices: vec![[1.0, 0.0, 0.0], [1.0, 0.0, 1.0]],
        edges: vec![
            EdgeRecord {
                vertices: [0, 0],
                curve: Some((Catalog::Nurbs, 0)),
                range: [0.0, TAU],
                same_sense: true,
                tolerance: None,
            },
            EdgeRecord {
                vertices: [0, 1],
                curve: Some((Catalog::Nurbs, 1)),
                range: [0.0, 1.0],
                same_sense: true,
                tolerance: None,
            },
            EdgeRecord {
                vertices: [1, 1],
                curve: Some((Catalog::Nurbs, 2)),
                range: [0.0, TAU],
                same_sense: true,
                tolerance: None,
            },
        ],
        oriented_edges: vec![
            OrientedEdgeRecord {
                edge: 0,
                orientation: true,
                pcurve: Some((Catalog::Nurbs, 0)),
            },
            OrientedEdgeRecord {
                edge: 1,
                orientation: true,
                pcurve: Some((Catalog::Nurbs, 1)),
            },
            OrientedEdgeRecord {
                edge: 2,
                orientation: false,
                pcurve: Some((Catalog::Nurbs, 2)),
            },
            OrientedEdgeRecord {
                edge: 1,
                orientation: false,
                pcurve: Some((Catalog::Nurbs, 3)),
            },
        ],
        loops: vec![LoopRecord {
            oriented_edges: vec![0, 1, 2, 3],
            vertex: None,
            poles: Vec::new(),
        }],
        faces: vec![FaceRecord {
            loops: vec![0],
            surface: (Catalog::Analytic, 0),
            same_sense: true,
            id: 0,
        }],
        shells: vec![ShellRecord {
            faces: vec![0],
            closed: false,
        }],
        analytic_surfaces: vec![unit_cylinder()],
        nurbs_curves: vec![circle_at(0.0), seam, circle_at(1.0)],
        nurbs_pcurves: vec![
            line_pcurve([0.0, 0.0], [TAU, 0.0]),
            line_pcurve([TAU, 0.0], [TAU, 1.0]),
            line_pcurve([TAU, 1.0], [0.0, 1.0]),
            line_pcurve([0.0, 1.0], [0.0, 0.0]),
        ],
        tolerance: 1e-7,
        angle_scale: 1.0,
        valid: true,
        ..Brep::default()
    };
    let converted = nurbs_only(&brep).expect("convert");
    assert!(converted.trimmed);
    assert_u_closed_and_trimmed(&converted.brep);
}

/// A cone frustum whose single loop uses a seam edge twice converts on one
/// exact turn of `u` with matching seam control-point columns.
#[test]
fn a_cone_frustum_with_a_seam_edge_converts_on_one_turn_with_matching_seam() {
    let circle_at = |radius: f64, height: f64| {
        elliptic_arc(
            [0.0, 0.0, height],
            [radius, 0.0, 0.0],
            [0.0, radius, 0.0],
            0.0,
            TAU,
        )
        .0
    };
    let seam = line([1.0, 0.0, 0.0], [2.0, 0.0, 1.0], 0.0, 1.0);
    let brep = Brep {
        vertices: vec![[1.0, 0.0, 0.0], [2.0, 0.0, 1.0]],
        edges: vec![
            EdgeRecord {
                vertices: [0, 0],
                curve: Some((Catalog::Nurbs, 0)),
                range: [0.0, TAU],
                same_sense: true,
                tolerance: None,
            },
            EdgeRecord {
                vertices: [0, 1],
                curve: Some((Catalog::Nurbs, 1)),
                range: [0.0, 1.0],
                same_sense: true,
                tolerance: None,
            },
            EdgeRecord {
                vertices: [1, 1],
                curve: Some((Catalog::Nurbs, 2)),
                range: [0.0, TAU],
                same_sense: true,
                tolerance: None,
            },
        ],
        oriented_edges: vec![
            OrientedEdgeRecord {
                edge: 0,
                orientation: true,
                pcurve: Some((Catalog::Nurbs, 0)),
            },
            OrientedEdgeRecord {
                edge: 1,
                orientation: true,
                pcurve: Some((Catalog::Nurbs, 1)),
            },
            OrientedEdgeRecord {
                edge: 2,
                orientation: false,
                pcurve: Some((Catalog::Nurbs, 2)),
            },
            OrientedEdgeRecord {
                edge: 1,
                orientation: false,
                pcurve: Some((Catalog::Nurbs, 3)),
            },
        ],
        loops: vec![LoopRecord {
            oriented_edges: vec![0, 1, 2, 3],
            vertex: None,
            poles: Vec::new(),
        }],
        faces: vec![FaceRecord {
            loops: vec![0],
            surface: (Catalog::Analytic, 0),
            same_sense: true,
            id: 0,
        }],
        shells: vec![ShellRecord {
            faces: vec![0],
            closed: false,
        }],
        analytic_surfaces: vec![unit_cone()],
        nurbs_curves: vec![circle_at(1.0, 0.0), seam, circle_at(2.0, 1.0)],
        nurbs_pcurves: vec![
            line_pcurve([0.0, 0.0], [TAU, 0.0]),
            line_pcurve([TAU, 0.0], [TAU, 1.0]),
            line_pcurve([TAU, 1.0], [0.0, 1.0]),
            line_pcurve([0.0, 1.0], [0.0, 0.0]),
        ],
        tolerance: 1e-7,
        angle_scale: 1.0,
        valid: true,
        ..Brep::default()
    };
    let converted = nurbs_only(&brep).expect("convert");
    assert!(converted.trimmed);
    assert_u_closed_and_trimmed(&converted.brep);
}

/// A full torus whose single loop uses both `u` and `v` seam edges twice
/// converts with exact `2π` domains and matching seam control points in both
/// `u` and `v`.
#[test]
fn a_full_torus_with_seams_converts_on_one_turn_in_u_and_v() {
    let (major, minor) = (3.0, 1.0);
    let outer = elliptic_arc(
        [0.0; 3],
        [major + minor, 0.0, 0.0],
        [0.0, major + minor, 0.0],
        0.0,
        TAU,
    )
    .0;
    let tube = elliptic_arc(
        [major, 0.0, 0.0],
        [minor, 0.0, 0.0],
        [0.0, 0.0, minor],
        0.0,
        TAU,
    )
    .0;
    let brep = Brep {
        vertices: vec![[major + minor, 0.0, 0.0]],
        edges: vec![
            EdgeRecord {
                vertices: [0, 0],
                curve: Some((Catalog::Nurbs, 0)),
                range: [0.0, TAU],
                same_sense: true,
                tolerance: None,
            },
            EdgeRecord {
                vertices: [0, 0],
                curve: Some((Catalog::Nurbs, 1)),
                range: [0.0, TAU],
                same_sense: true,
                tolerance: None,
            },
        ],
        oriented_edges: vec![
            OrientedEdgeRecord {
                edge: 0,
                orientation: true,
                pcurve: Some((Catalog::Nurbs, 0)),
            },
            OrientedEdgeRecord {
                edge: 1,
                orientation: true,
                pcurve: Some((Catalog::Nurbs, 1)),
            },
            OrientedEdgeRecord {
                edge: 0,
                orientation: false,
                pcurve: Some((Catalog::Nurbs, 2)),
            },
            OrientedEdgeRecord {
                edge: 1,
                orientation: false,
                pcurve: Some((Catalog::Nurbs, 3)),
            },
        ],
        loops: vec![LoopRecord {
            oriented_edges: vec![0, 1, 2, 3],
            vertex: None,
            poles: Vec::new(),
        }],
        faces: vec![FaceRecord {
            loops: vec![0],
            surface: (Catalog::Analytic, 0),
            same_sense: true,
            id: 0,
        }],
        shells: vec![ShellRecord {
            faces: vec![0],
            closed: false,
        }],
        analytic_surfaces: vec![standard_torus()],
        nurbs_curves: vec![outer, tube],
        nurbs_pcurves: vec![
            line_pcurve([0.0, 0.0], [TAU, 0.0]),
            line_pcurve([TAU, 0.0], [TAU, TAU]),
            line_pcurve([TAU, TAU], [0.0, TAU]),
            line_pcurve([0.0, TAU], [0.0, 0.0]),
        ],
        tolerance: 1e-7,
        angle_scale: 1.0,
        valid: true,
        ..Brep::default()
    };
    let converted = nurbs_only(&brep).expect("convert");
    assert!(converted.trimmed);
    assert_u_closed_and_trimmed(&converted.brep);
    let surface = &converted.brep.nurbs_surfaces[0];
    let [_, v] = surface_domain(surface).expect("domain");
    assert!((v[1] - v[0] - TAU).abs() <= 1e-12, "{v:?}");
    let last_row = surface.v_count - 1;
    for col in 0..surface.u_count {
        let base = col * surface.v_count;
        assert_eq!(surface.points[base], surface.points[base + last_row]);
        assert_eq!(surface.weights[base], surface.weights[base + last_row]);
    }
}

/// A partial-turn cylinder keeps its `BOX_MARGIN` slack on `u`, and a
/// full-turn surface of revolution snaps `u` to `2π`.
#[test]
fn partial_turn_keeps_margin_and_revolution_snaps() {
    let arc = elliptic_arc([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.0, PI).0;
    let arc_top = elliptic_arc([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.0, PI).0;
    let left = line([1.0, 0.0, 0.0], [1.0, 0.0, 1.0], 0.0, 1.0);
    let right = line([-1.0, 0.0, 0.0], [-1.0, 0.0, 1.0], 0.0, 1.0);
    let partial = Brep {
        vertices: vec![
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [-1.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
        ],
        edges: vec![
            EdgeRecord {
                vertices: [0, 1],
                curve: Some((Catalog::Nurbs, 0)),
                range: [0.0, PI],
                same_sense: true,
                tolerance: None,
            },
            EdgeRecord {
                vertices: [1, 2],
                curve: Some((Catalog::Nurbs, 1)),
                range: [0.0, 1.0],
                same_sense: true,
                tolerance: None,
            },
            EdgeRecord {
                vertices: [3, 2],
                curve: Some((Catalog::Nurbs, 2)),
                range: [0.0, PI],
                same_sense: true,
                tolerance: None,
            },
            EdgeRecord {
                vertices: [0, 3],
                curve: Some((Catalog::Nurbs, 3)),
                range: [0.0, 1.0],
                same_sense: true,
                tolerance: None,
            },
        ],
        oriented_edges: vec![
            OrientedEdgeRecord {
                edge: 0,
                orientation: true,
                pcurve: Some((Catalog::Nurbs, 0)),
            },
            OrientedEdgeRecord {
                edge: 1,
                orientation: true,
                pcurve: Some((Catalog::Nurbs, 1)),
            },
            OrientedEdgeRecord {
                edge: 2,
                orientation: false,
                pcurve: Some((Catalog::Nurbs, 2)),
            },
            OrientedEdgeRecord {
                edge: 3,
                orientation: false,
                pcurve: Some((Catalog::Nurbs, 3)),
            },
        ],
        loops: vec![LoopRecord {
            oriented_edges: vec![0, 1, 2, 3],
            vertex: None,
            poles: Vec::new(),
        }],
        faces: vec![FaceRecord {
            loops: vec![0],
            surface: (Catalog::Analytic, 0),
            same_sense: true,
            id: 0,
        }],
        shells: vec![ShellRecord {
            faces: vec![0],
            closed: false,
        }],
        analytic_surfaces: vec![unit_cylinder()],
        nurbs_curves: vec![arc, right, arc_top, left],
        nurbs_pcurves: vec![
            line_pcurve([0.0, 0.0], [PI, 0.0]),
            line_pcurve([PI, 0.0], [PI, 1.0]),
            line_pcurve([PI, 1.0], [0.0, 1.0]),
            line_pcurve([0.0, 1.0], [0.0, 0.0]),
        ],
        tolerance: 1e-7,
        angle_scale: 1.0,
        valid: true,
        ..Brep::default()
    };
    let converted = nurbs_only(&partial).expect("convert");
    let [u, _] = surface_domain(&converted.brep.nurbs_surfaces[0]).expect("domain");
    assert!(u[0] < 0.0 && u[1] > PI, "{u:?}");

    let circle_0 = elliptic_arc([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.0, TAU).0;
    let circle_1 = elliptic_arc([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.0, TAU).0;
    let seam = line([1.0, 0.0, 0.0], [1.0, 0.0, 1.0], 0.0, 1.0);
    let profile: NurbsCurveRecord<3> = line([1.0, 0.0, 0.0], [1.0, 0.0, 1.0], 0.0, 1.0);
    let rev = Brep {
        vertices: vec![[1.0, 0.0, 0.0], [1.0, 0.0, 1.0]],
        edges: vec![
            EdgeRecord {
                vertices: [0, 0],
                curve: Some((Catalog::Nurbs, 0)),
                range: [0.0, TAU],
                same_sense: true,
                tolerance: None,
            },
            EdgeRecord {
                vertices: [0, 1],
                curve: Some((Catalog::Nurbs, 1)),
                range: [0.0, 1.0],
                same_sense: true,
                tolerance: None,
            },
            EdgeRecord {
                vertices: [1, 1],
                curve: Some((Catalog::Nurbs, 2)),
                range: [0.0, TAU],
                same_sense: true,
                tolerance: None,
            },
        ],
        oriented_edges: vec![
            OrientedEdgeRecord {
                edge: 0,
                orientation: true,
                pcurve: Some((Catalog::Nurbs, 0)),
            },
            OrientedEdgeRecord {
                edge: 1,
                orientation: true,
                pcurve: Some((Catalog::Nurbs, 1)),
            },
            OrientedEdgeRecord {
                edge: 2,
                orientation: false,
                pcurve: Some((Catalog::Nurbs, 2)),
            },
            OrientedEdgeRecord {
                edge: 1,
                orientation: false,
                pcurve: Some((Catalog::Nurbs, 3)),
            },
        ],
        loops: vec![LoopRecord {
            oriented_edges: vec![0, 1, 2, 3],
            vertex: None,
            poles: Vec::new(),
        }],
        faces: vec![FaceRecord {
            loops: vec![0],
            surface: (Catalog::Analytic, 0),
            same_sense: true,
            id: 0,
        }],
        shells: vec![ShellRecord {
            faces: vec![0],
            closed: false,
        }],
        analytic_surfaces: vec![AnalyticSurface {
            kind: SurfaceKind::Revolution,
            frame: Frame {
                position: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                ref_direction: [1.0, 0.0, 0.0],
            },
            params: Vec::new(),
            profile: Some((Catalog::Nurbs, 3)),
        }],
        nurbs_curves: vec![circle_0, seam, circle_1, profile],
        nurbs_pcurves: vec![
            line_pcurve([0.0, 0.0], [TAU, 0.0]),
            line_pcurve([TAU, 0.0], [TAU, 1.0]),
            line_pcurve([TAU, 1.0], [0.0, 1.0]),
            line_pcurve([0.0, 1.0], [0.0, 0.0]),
        ],
        tolerance: 1e-7,
        angle_scale: 1.0,
        valid: true,
        ..Brep::default()
    };
    let rev_converted = nurbs_only(&rev).expect("convert revolution");
    assert!(rev_converted.trimmed);
    assert_u_closed_and_trimmed(&rev_converted.brep);
}
