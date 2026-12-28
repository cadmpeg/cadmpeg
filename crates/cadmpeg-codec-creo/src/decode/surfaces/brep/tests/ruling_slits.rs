// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_ir::geometry::SurfaceGeometry;

use super::super::ruling_slits::{native_loss, take, SlitFace};
use super::super::NativePcurveCandidates;
use super::{side_zero_bindings, side_zero_loop};
use crate::surface::{SurfaceContourRecord, SurfaceKind};
use crate::test_support::{curve_topology_row, cylinder_geometry, empty_container_scan};

/// A radius-2 cylinder about Z, face 5, whose outline is loop `10..14`. Curves
/// 20 and 21 join vertices 5 and 6 on both sides of face 6.
struct Case {
    slit_ends: [[f64; 3]; 2],
    opposite: SurfaceKind,
    second_opposite: u32,
    contour_header: u32,
    path: [[f64; 2]; 2],
    outline: bool,
}

const SLIT: Case = Case {
    slit_ends: [[2.0, 0.0, 1.0], [2.0, 0.0, 3.0]],
    opposite: SurfaceKind::Plane,
    second_opposite: 6,
    contour_header: 10,
    path: [[0.0, 1.0], [std::f64::consts::TAU, 3.0]],
    outline: true,
};

fn split(case: &Case) -> (Vec<u32>, usize) {
    let surface = SurfaceGeometry::Solved(cylinder_geometry(
        [0.0; 3],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        2.0,
    ));
    let outline = side_zero_loop(10..14);
    let slit = side_zero_loop([20, 21]);
    let mut loops = vec![&slit];
    if case.outline {
        loops.push(&outline);
    }
    let bindings = side_zero_bindings([
        (10, 1, 2),
        (11, 2, 3),
        (12, 3, 4),
        (13, 4, 1),
        (20, 5, 6),
        (21, 6, 5),
    ]);
    let incidence = bindings
        .iter()
        .map(|binding| (binding.half_edge, binding))
        .collect::<BTreeMap<_, _>>();
    let [start, end] = case.slit_ends;
    let solved_vertices = BTreeMap::from([
        (1, [2.0, 0.0, 0.0]),
        (2, [-2.0, 0.0, 0.0]),
        (3, [-2.0, 0.0, 4.0]),
        (4, [2.0, 0.0, 4.0]),
        (5, start),
        (6, end),
    ]);
    let native_pcurves = NativePcurveCandidates::from([((20, 5), vec![(case.path, 0)])]);
    let mut scan = empty_container_scan();
    scan.surfaces.rows = vec![crate::test_support::surface_row(6, case.opposite, 40, 0)];
    scan.surfaces.contours = vec![SurfaceContourRecord {
        surface_id: 5,
        chain_index: 0,
        curve_header_id: case.contour_header,
        trv: 1,
        parameter_envelope: [None; 4],
        separator_reference: None,
        body: Vec::new(),
        offset: 0,
        envelope_offset: 0,
        surface_row_offset: 0,
    }];
    scan.curves.topology_rows = vec![
        curve_topology_row(20, 40, [5, 6]),
        curve_topology_row(21, 40, [5, case.second_opposite]),
    ];
    let face = SlitFace {
        face_id: 5,
        surface: &surface,
        incidence: &incidence,
        solved_vertices: &solved_vertices,
        native_pcurves: &native_pcurves,
    };
    let curves = take(&scan, &face, &mut loops);
    (curves, loops.len())
}

#[test]
fn a_loop_along_one_ruling_and_back_does_not_bound_its_face() {
    assert_eq!(split(&SLIT), (vec![20, 21], 1));
    assert_eq!(
        native_loss(5, &[20, 21]).code,
        crate::loss::CreoLossCode::TopologyRulingSlitNative
            .note("")
            .code
    );
}

#[test]
fn two_edge_loops_without_the_ruling_proof_stay_on_their_face() {
    for case in [
        Case {
            slit_ends: [[2.0, 0.0, 1.0], [0.0, 2.0, 3.0]],
            ..SLIT
        },
        Case {
            slit_ends: [[2.0, 0.0, 1.0]; 2],
            ..SLIT
        },
        Case {
            opposite: SurfaceKind::Cylinder,
            ..SLIT
        },
        Case {
            second_opposite: 7,
            ..SLIT
        },
        Case {
            contour_header: 20,
            ..SLIT
        },
        Case {
            path: [[0.0, 1.0], [1.0, 3.0]],
            ..SLIT
        },
    ] {
        assert_eq!(split(&case), (Vec::new(), 2));
    }
    assert_eq!(
        split(&Case {
            outline: false,
            ..SLIT
        }),
        (Vec::new(), 1)
    );
}
