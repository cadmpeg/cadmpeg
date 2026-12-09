// SPDX-License-Identifier: Apache-2.0
//! An open edge that states no parameter range is written over the range
//! that its vertices fix on its curve (`rhino_3dm.md` §15.2).

use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::EdgeCarrier;
use cadmpeg_ir::CadIr;

use super::{polygon_sheet, written};

/// Distance within which a decoded parameter equals the expected one.
const EPS_PARAMETER: f64 = 1e-9;

/// Whether one edge of `ir` runs over `[3, 7]`, the range that the vertices
/// (0, 0) and (4, 0) fix on a line through (-3, y) along +x.
fn has_vertex_range(ir: &CadIr) -> bool {
    ir.geometry.edges.iter().any(|edge| {
        edge.param_range().is_some_and(|range| {
            let [start, end] = range.get();
            (start - 3.0).abs() <= EPS_PARAMETER && (end - 7.0).abs() <= EPS_PARAMETER
        })
    })
}

/// The square sheet with corners (0, 0) and (4, 4), its first edge on a line
/// through `origin` along +x and stating no parameter range.
fn unranged_first_edge(origin: Point3) -> (CadIr, CadIr) {
    unranged_first_edge_along(origin, Vector3::new(1.0, 0.0, 0.0))
}

/// [`unranged_first_edge`] with the line along `direction`.
fn unranged_first_edge_along(origin: Point3, direction: Vector3) -> (CadIr, CadIr) {
    let ranged = polygon_sheet(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(4.0, 0.0, 0.0),
        Point3::new(4.0, 4.0, 0.0),
        Point3::new(0.0, 4.0, 0.0),
    ]);
    let mut ir = ranged.clone();
    ir.geometry.curves[0].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(origin, direction).expect("unit direction"),
    ));
    ir.geometry.edges[0].carrier =
        EdgeCarrier::new(Some(ir.geometry.curves[0].id.clone()), None).expect("no range");
    (ranged, ir)
}

#[test]
fn an_open_edge_without_a_range_spans_its_vertices() {
    let (ranged, ir) = unranged_first_edge(Point3::new(-3.0, 0.0, 0.0));
    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:?}");
    assert!(
        losses.iter().all(|loss| !loss.contains("parameter range")),
        "{losses:?}"
    );
    assert!(has_vertex_range(&decoded), "{:?}", decoded.geometry.edges);
    cadmpeg_measure::test_support::round_trip::measures_agree("square sheet", &ranged, &decoded)
        .expect("the written edge runs between its vertices");
    assert!(cadmpeg_ir::validate_neutral(&decoded)
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn a_line_edge_off_its_vertices_is_ranged_between_their_feet() {
    let (_, ir) = unranged_first_edge(Point3::new(-3.0, 0.05, 0.0));
    let (decoded, losses) = written(&ir);
    let edge_id = ir.geometry.edges[0].id.as_str();
    assert!(
        losses.iter().any(|loss| loss.contains("record.invalid")
            && loss.contains("ranged between the vertices' feet")
            && loss.contains(edge_id)),
        "{losses:?}"
    );
    assert!(has_vertex_range(&decoded), "{:?}", decoded.geometry.edges);
}

#[test]
fn a_vertex_within_the_edge_allowance_has_its_tolerance_raised() {
    let (_, mut ir) = unranged_first_edge(Point3::new(-3.0, 0.05, 0.0));
    ir.geometry.vertices[1].tolerance = cadmpeg_ir::scalar::PositiveLength::new(0.1);
    let (decoded, losses) = written(&ir);
    let vertex = ir.geometry.vertices[0].id.as_str();
    assert!(
        losses
            .iter()
            .any(|loss| loss.contains("geometry.vertex-tolerance-widened")
                && loss.contains(vertex)
                && loss.contains("0.050000")),
        "{losses:?}"
    );
    assert!(
        losses.iter().all(|loss| !loss.contains("record.invalid")),
        "{losses:?}"
    );
    assert!(has_vertex_range(&decoded), "{:?}", decoded.geometry.edges);
}

#[test]
fn a_vertex_off_the_edge_end_within_the_coincidence_tolerance_has_its_tolerance_raised() {
    let (_, ir) = unranged_first_edge(Point3::new(-3.0, 0.005, 0.0));
    let (decoded, losses) = written(&ir);
    for vertex in [&ir.geometry.vertices[0].id, &ir.geometry.vertices[1].id] {
        assert!(
            losses
                .iter()
                .any(|loss| loss.contains("geometry.vertex-tolerance-widened")
                    && loss.contains(vertex.as_str())
                    && loss.contains("0.005000")),
            "{losses:?}"
        );
    }
    assert!(
        losses.iter().all(|loss| !loss.contains("record.invalid")),
        "{losses:?}"
    );
    assert!(has_vertex_range(&decoded), "{:?}", decoded.geometry.edges);
}

#[test]
fn an_edge_against_its_line_is_written_with_its_ends_exchanged() {
    let (ranged, ir) =
        unranged_first_edge_along(Point3::new(7.0, 0.0, 0.0), Vector3::new(-1.0, 0.0, 0.0));
    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:?}");
    assert!(has_vertex_range(&decoded), "{:?}", decoded.geometry.edges);
    cadmpeg_measure::test_support::round_trip::measures_agree("square sheet", &ranged, &decoded)
        .expect("the written edge runs between its vertices");
    assert!(cadmpeg_ir::validate_neutral(&decoded)
        .expect("validate the neutral model")
        .is_ok());
}
