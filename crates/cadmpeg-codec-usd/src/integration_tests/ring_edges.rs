// SPDX-License-Identifier: Apache-2.0
//! Closed edges that state no vertex.

use std::f64::consts::{PI, TAU};

use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{EdgeCarrier, Sense};
use cadmpeg_ir::CadIr;

use super::circle_sheets::{circle_sheet, CircleLoop};
use crate::test_support::{area, has, losses, round_trip};

/// Relative agreement of a written area with its closed form.
const RATIO: f64 = 1e-6;

const Z: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};
const X: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};

fn circle(key: &'static str, height: f64, radius: f64, sense: Sense) -> CircleLoop {
    CircleLoop {
        key,
        center: Point3::new(0.0, 0.0, height),
        axis: Z,
        reference: X,
        radius,
        pcurve_origin: [0.0, height],
        pcurve_direction: [1.0, 0.0],
        sense,
    }
}

/// `sheet` with the vertices and the parameter curves of its edges taken away.
fn rings(mut sheet: CadIr) -> CadIr {
    for edge in &mut sheet.geometry.edges {
        edge.ends = None;
        edge.carrier = EdgeCarrier::unbounded(edge.carrier.curve().cloned());
    }
    for coedge in &mut sheet.geometry.coedges {
        coedge.pcurves.clear();
    }
    sheet.geometry.pcurves.clear();
    sheet.geometry.vertices.clear();
    sheet.geometry.points.clear();
    sheet
}

/// A plane face between circles of radius 1 and 3.
fn annulus() -> CadIr {
    let plane = PlaneSurface::try_new(Point3::new(0.0, 0.0, 0.0), Z, X).unwrap();
    circle_sheet(
        "annulus",
        "Annulus",
        SolvedSurfaceGeometry::Plane(plane),
        Sense::Forward,
        &[
            circle("outer", 0.0, 3.0, Sense::Forward),
            circle("hole", 0.0, 1.0, Sense::Reversed),
        ],
    )
}

#[track_caller]
fn assert_written_with_area(ir: &CadIr, expected: f64) {
    let losses = losses(ir);
    assert!(!has(&losses, "export.brep-not-written"), "{losses:?}");
    assert!(!has(&losses, "export.face-not-written"), "{losses:?}");
    let written = area(&round_trip(ir, "usda-1.0"));
    assert!(
        (written - expected).abs() <= RATIO * expected,
        "{written} {expected}"
    );
}

#[test]
fn a_plane_face_with_a_hole_of_ring_edges_is_written() {
    assert_written_with_area(&rings(annulus()), PI * (9.0 - 1.0));
}

#[test]
fn a_cylinder_face_between_ring_edges_is_written() {
    let cylinder = CylinderSurface::try_new(Point3::new(0.0, 0.0, 0.0), Z, X, 2.0).unwrap();
    let band = circle_sheet(
        "ring-band",
        "Band",
        SolvedSurfaceGeometry::Cylinder(cylinder),
        Sense::Forward,
        &[
            circle("bottom", 0.0, 2.0, Sense::Forward),
            circle("top", 5.0, 2.0, Sense::Reversed),
        ],
    );
    assert_written_with_area(&rings(band), TAU * 2.0 * 5.0);
}

#[test]
fn a_ring_edge_with_no_curve_is_reported() {
    let mut ir = rings(annulus());
    ir.geometry.edges[0].carrier = EdgeCarrier::unbounded(None);
    let losses = losses(&ir);
    assert!(has(&losses, "export.brep-not-written"), "{losses:?}");
}
