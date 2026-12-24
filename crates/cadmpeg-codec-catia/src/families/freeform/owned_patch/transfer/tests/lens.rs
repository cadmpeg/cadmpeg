// SPDX-License-Identifier: Apache-2.0
//! Closed shells of two curved faces on one flat ring.

use super::*;
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};

const HEIGHT: f64 = 3.0;

/// The face over the square `[0, 2]²` that a biquadratic patch lifts to the
/// centre pole height `centre`, seen from `+z` or from below.
fn cap(face: usize, centre: f64, from_above: bool) -> Patch {
    let axis = || NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false);
    let row = |x: f64, middle: f64| {
        vec![
            Point3::new(x, 0.0, 0.0),
            Point3::new(x, 1.0, middle),
            Point3::new(x, 2.0, 0.0),
        ]
    };
    let surface = NurbsSurface::new(
        axis(),
        axis(),
        NurbsPoleGrid::Polynomial {
            rows: vec![row(0.0, 0.0), row(1.0, centre), row(2.0, 0.0)],
        },
        false,
    )
    .expect("biquadratic cap");
    let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let side = |edge: usize| {
        let ends = [edge, (edge + 1) % 4];
        let uv = ends.map(|corner| corners[corner]);
        let points = uv.map(|[u, v]| Point3::new(2.0 * u, 2.0 * v, 0.0));
        Use {
            edge,
            vertices: [(ends[0], points[0]), (ends[1], points[1])],
            curve: NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                points.to_vec(),
                None,
                false,
            )
            .expect("straight side"),
            pcurve: line_pcurve([0.0, 1.0], uv).expect("straight chart side"),
            forward: from_above,
            inferred_accuracy: None,
            lift_error_mm: 0.0,
        }
    };
    let mut sides = (0..4).map(side).collect::<Vec<_>>();
    if !from_above {
        sides.reverse();
    }
    Patch {
        face,
        body: (0, 10),
        forward: from_above,
        sense_inferred: false,
        surface_fit: None,
        surface: SolvedSurfaceGeometry::Nurbs(surface),
        priority: 0,
        sides,
        inner_starts: Vec::new(),
        recovery: SheetBoundaryRecovery::default(),
    }
}

#[track_caller]
fn assert_outward_lens(patches: Vec<Patch>) {
    let (mut ir, _) = appended(patches, &BodyRoots::new());
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    ir.finalize();
    assert_valid_with_root(&mut ir);
    let report =
        cadmpeg_measure::test_support::round_trip::measured("lens", &ir).expect("measure the lens");
    let volume = report.bodies()[0]
        .volume()
        .as_ref()
        .and_then(cadmpeg_measure::value::Quantity::measured)
        .expect("the faces of the lens agree on its volume")
        .value()
        .value
        .get();
    // Each cap encloses the integral of 4 h u(1-u) v(1-v) over the square.
    assert!((volume - 8.0 * HEIGHT / 9.0).abs() < 1.0e-6, "{volume}");
}

#[test]
fn two_caps_on_one_flat_ring_close_an_outward_solid() {
    assert_outward_lens(vec![cap(1, HEIGHT, true), cap(2, -HEIGHT, false)]);
}

#[test]
fn an_inward_lens_is_turned_outward() {
    assert_outward_lens(vec![cap(1, HEIGHT, false), cap(2, -HEIGHT, true)]);
}
