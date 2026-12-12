// SPDX-License-Identifier: Apache-2.0
//! The one-turn domain of a face with a seamless full-turn loop.

use super::super::{add_turns, elliptic_arc, nurbs_only, one_turn, surface_domain, LoopTrace};
use super::{line_pcurve, sphere_of_two, unit_cone};
use crate::brep::{
    AnalyticSurface, Brep, Catalog, EdgeRecord, FaceRecord, LoopRecord, OrientedEdgeRecord,
    ShellRecord, SurfaceKind,
};

const TAU: f64 = std::f64::consts::TAU;

fn unit_cylinder() -> AnalyticSurface {
    AnalyticSurface {
        kind: SurfaceKind::Cylinder,
        params: vec![1.0],
        ..unit_cone()
    }
}

/// A loop of one use whose pcurve runs from `start` to `end`.
fn circle(use_: usize, start: [f64; 2], end: [f64; 2]) -> LoopTrace {
    LoopTrace {
        uses: vec![use_],
        ends: [start, end],
        u_span: [start[0].min(end[0]), start[0].max(end[0])],
        pole: false,
    }
}

#[test]
fn two_circles_in_opposite_directions_share_one_turn() {
    let loops = [
        circle(0, [0.0, 1.0], [-TAU, 1.0]),
        circle(1, [0.0, 0.0], [TAU, 0.0]),
    ];
    let whole = one_turn(&unit_cylinder(), &loops).expect("one turn");
    assert_eq!(whole.domain, [-TAU, 0.0]);
    assert_eq!(whole.shifts, [(1, -TAU)]);
}

#[test]
fn a_loop_inside_the_turn_keeps_its_place() {
    let mut hole = circle(2, [1.0, 0.5], [2.0, 0.5]);
    hole.u_span = [1.0, 2.0];
    let loops = [
        circle(0, [0.0, 1.0], [TAU, 1.0]),
        circle(1, [TAU, 0.0], [0.0, 0.0]),
        hole,
    ];
    let whole = one_turn(&unit_cylinder(), &loops).expect("one turn");
    assert_eq!(whole.domain, [0.0, TAU]);
    assert!(whole.shifts.is_empty());
}

#[test]
fn a_loop_closed_by_a_seam_keeps_its_pcurve_range() {
    let mut seam = circle(0, [0.0, 0.0], [0.0, 0.0]);
    seam.u_span = [0.0, TAU];
    assert!(one_turn(&unit_cylinder(), &[seam]).is_none());
}

#[test]
fn a_partial_turn_keeps_its_pcurve_range() {
    let loops = [circle(0, [0.0, 0.0], [std::f64::consts::PI, 0.0])];
    assert!(one_turn(&unit_cylinder(), &loops).is_none());
}

#[test]
fn a_full_turn_that_changes_v_keeps_its_pcurve_range() {
    let loops = [circle(0, [0.0, 0.0], [TAU, 1.0])];
    assert!(one_turn(&unit_cylinder(), &loops).is_none());
}

#[test]
fn a_face_with_a_pole_keeps_its_pcurve_range() {
    let mut apex = circle(1, [0.0, 0.0], [0.0, 0.0]);
    apex.pole = true;
    let loops = [circle(0, [0.0, 1.0], [TAU, 1.0]), apex];
    assert!(one_turn(&unit_cone(), &loops).is_none());
}

#[test]
fn a_sphere_keeps_its_pcurve_range() {
    let loops = [circle(0, [0.0, 0.5], [TAU, 0.5])];
    assert!(one_turn(&sphere_of_two(), &loops).is_none());
}

#[test]
fn circles_that_start_at_different_angles_keep_their_pcurve_range() {
    let loops = [
        circle(0, [0.0, 1.0], [TAU, 1.0]),
        circle(1, [1.0, 0.0], [1.0 + TAU, 0.0]),
    ];
    assert!(one_turn(&unit_cylinder(), &loops).is_none());
}

#[test]
fn a_hole_across_the_end_of_the_turn_keeps_its_pcurve_range() {
    let mut hole = circle(1, [TAU - 0.5, 0.5], [TAU + 0.5, 0.5]);
    hole.u_span = [TAU - 0.5, TAU + 0.5];
    let loops = [circle(0, [0.0, 1.0], [TAU, 1.0]), hole];
    assert!(one_turn(&unit_cylinder(), &loops).is_none());
}

#[test]
fn a_loop_that_starts_at_the_end_of_the_turn_moves_back_one_turn() {
    let loops = [
        circle(0, [0.0, 1.0], [TAU, 1.0]),
        circle(1, [TAU, 0.0], [2.0 * TAU, 0.0]),
    ];
    let whole = one_turn(&unit_cylinder(), &loops).expect("one turn");
    assert_eq!(whole.domain, [0.0, TAU]);
    assert_eq!(whole.shifts, [(1, -TAU)]);
}

#[test]
fn a_torus_band_shares_one_turn() {
    let torus = AnalyticSurface {
        kind: SurfaceKind::Torus,
        params: vec![3.0, 1.0],
        ..unit_cone()
    };
    let loops = [
        circle(0, [0.0, 1.0], [-TAU, 1.0]),
        circle(1, [0.0, 0.5], [TAU, 0.5]),
    ];
    let whole = one_turn(&torus, &loops).expect("one turn");
    assert_eq!(whole.domain, [-TAU, 0.0]);
    assert_eq!(whole.shifts, [(1, -TAU)]);
}

#[test]
fn a_shift_adds_to_the_turns_that_join_a_use() {
    let mut turns = vec![(4, [TAU, 0.0])];
    add_turns(&mut turns, &[(4, -TAU), (5, -TAU)]);
    assert_eq!(turns, [(4, [0.0, 0.0]), (5, [-TAU, 0.0])]);
}

#[test]
fn a_value_that_is_not_finite_keeps_its_pcurve_range() {
    let mut hole = circle(1, [0.5, 0.5], [0.6, 0.5]);
    hole.u_span = [f64::INFINITY, f64::NEG_INFINITY];
    let loops = [circle(0, [0.0, 1.0], [TAU, 1.0]), hole];
    assert!(one_turn(&unit_cylinder(), &loops).is_none());
}

/// A loop whose control points start just before the turn would put its
/// trim curve outside the written surface.
#[test]
fn a_hole_that_starts_just_before_the_turn_keeps_its_pcurve_range() {
    let mut hole = circle(1, [0.0, 0.5], [1.0, 0.5]);
    hole.u_span = [-3e-6, 1.0];
    let loops = [circle(0, [0.0, 1.0], [TAU, 1.0]), hole];
    assert!(one_turn(&unit_cylinder(), &loops).is_none());
}

/// A band of the unit cylinder between `z = 0` and `z = 1`, whose bottom
/// circle runs toward +u and whose top circle runs toward −u with a record
/// pcurve from `u = 0` to `u = −2π`. Converted, its surface spans one turn
/// of `u` and each trim curve lies in that turn.
#[test]
fn a_seamless_cylinder_band_converts_on_one_turn_with_its_trims_in_it() {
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
    let edge = |vertex: usize, curve: usize| EdgeRecord {
        vertices: [vertex, vertex],
        curve: Some((Catalog::Nurbs, curve)),
        range: [0.0, TAU],
        same_sense: true,
        tolerance: None,
    };
    let oriented = |edge: usize, orientation: bool| OrientedEdgeRecord {
        edge,
        orientation,
        pcurve: Some((Catalog::Nurbs, edge)),
    };
    let loop_of = |oriented: usize| LoopRecord {
        oriented_edges: vec![oriented],
        vertex: None,
        poles: Vec::new(),
    };
    let brep = Brep {
        vertices: vec![[1.0, 0.0, 0.0], [1.0, 0.0, 1.0]],
        edges: vec![edge(0, 0), edge(1, 1)],
        oriented_edges: vec![oriented(0, true), oriented(1, false)],
        loops: vec![loop_of(0), loop_of(1)],
        faces: vec![FaceRecord {
            loops: vec![0, 1],
            surface: (Catalog::Analytic, 0),
            same_sense: true,
            id: 0,
        }],
        shells: vec![ShellRecord {
            faces: vec![0],
            closed: false,
        }],
        analytic_surfaces: vec![unit_cylinder()],
        nurbs_curves: vec![circle_at(0.0), circle_at(1.0)],
        nurbs_pcurves: vec![
            line_pcurve([0.0, 0.0], [TAU, 0.0]),
            line_pcurve([0.0, 1.0], [-TAU, 1.0]),
        ],
        tolerance: 1e-7,
        angle_scale: 1.0,
        valid: true,
        ..Brep::default()
    };
    let converted = nurbs_only(&brep).expect("convert");
    assert!(converted.trimmed);
    let [u, _] = surface_domain(&converted.brep.nurbs_surfaces[0]).expect("domain");
    assert!((u[1] - u[0] - TAU).abs() <= 1e-12, "{u:?}");
    let fit = 1e-12 * TAU;
    for pcurve in &converted.brep.nurbs_pcurves {
        for point in &pcurve.points {
            assert!(
                point[0] >= u[0] - fit && point[0] <= u[1] + fit,
                "{point:?} {u:?}"
            );
        }
    }
}
