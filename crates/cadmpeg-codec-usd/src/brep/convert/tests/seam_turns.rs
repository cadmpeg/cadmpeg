// SPDX-License-Identifier: Apache-2.0
//! Full-turn periodic domains for faces with seam edges, poles, or revolutions.

use std::f64::consts::{PI, TAU};

use super::super::{closed_turn_axis, elliptic_arc, line, nurbs_only, surface_domain, LoopTrace};
use super::{assert_pcurves_within, line_pcurve, unit_cylinder};
use crate::brep::{
    AnalyticSurface, Brep, Catalog, EdgeRecord, FaceRecord, Frame, LoopRecord, NurbsCurveRecord,
    OrientedEdgeRecord, ShellRecord, SurfaceKind,
};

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
fn closed_turn_snaps_a_slightly_narrow_seam_loop_from_its_lower_end() {
    let offset = 4.33e-7;
    let loops = [seam_loop(0, [offset, 0.0], [offset, TAU - offset])];
    let whole = closed_turn_axis(&unit_cylinder(), &loops, 0).expect("one turn");
    assert_eq!(whole.domain, [offset, offset + TAU]);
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
fn closed_turn_rejects_partial_turns_and_crossing_holes() {
    let partial = [seam_loop(0, [0.0, 0.0], [0.0, PI])];
    assert!(closed_turn_axis(&unit_cylinder(), &partial, 0).is_none());

    let hole = seam_loop(1, [-3e-6, 0.5], [-3e-6, 1.0]);
    let crossing = [seam_loop(0, [0.0, 0.0], [0.0, TAU]), hole];
    assert!(closed_turn_axis(&unit_cylinder(), &crossing, 0).is_none());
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
    assert_pcurves_within(converted, 0, u, 1e-10);
}

/// A partial-turn cylinder keeps its `BOX_MARGIN` slack on `u`, and a
/// full-turn surface of revolution snaps `u` to `2π`.
#[test]
fn partial_turn_keeps_margin_and_revolution_snaps() {
    let arc = elliptic_arc([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.0, PI)
        .expect("arc")
        .0;
    let arc_top = elliptic_arc([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.0, PI)
        .expect("arc")
        .0;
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

    let circle_0 = elliptic_arc([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.0, TAU)
        .expect("arc")
        .0;
    let circle_1 = elliptic_arc([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.0, TAU)
        .expect("arc")
        .0;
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
