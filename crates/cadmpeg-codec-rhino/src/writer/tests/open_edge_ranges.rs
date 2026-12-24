// SPDX-License-Identifier: Apache-2.0
//! An edge that states no parameter range is written over the range that its
//! vertices fix on its curve (`rhino_3dm.md` §15.2).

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
fn a_face_edge_on_an_arc_keeps_its_arc() {
    for arc in cadmpeg_test_support::arcs::Arc::all() {
        let (decoded, losses) = written(&arc.segment());
        assert_eq!(decoded.geometry.faces.len(), 1, "{arc:?}: {losses:?}");
        cadmpeg_measure::test_support::round_trip::measures_agree(
            &format!("{arc:?}"),
            &arc.ranged().segment(),
            &decoded,
        )
        .expect("the written face lies between the arc and its chord");
    }
}

/// The two caps and the side of the cylinder have their circles at the vertex
/// at the angle 0, with no range on them.
#[test]
fn a_closed_circle_edge_at_the_angle_zero_keeps_its_faces() {
    let ir = cadmpeg_test_support::solids::solid_cylinder();
    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 3, "{losses:?}");
    cadmpeg_measure::test_support::round_trip::measures_agree("cylinder", &ir, &decoded)
        .expect("each circle edge is one full turn");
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

/// The write raises the tolerance of each of the `vertices` by `distance`,
/// reports no invalid record, and ranges the edge at its vertices.
#[track_caller]
fn assert_vertices_widened(ir: &CadIr, vertices: &[usize], distance: &str) {
    let (decoded, losses) = written(ir);
    for &index in vertices {
        let vertex = ir.geometry.vertices[index].id.as_str();
        assert!(
            losses
                .iter()
                .any(|loss| loss.contains("geometry.vertex-tolerance-widened")
                    && loss.contains(vertex)
                    && loss.contains(distance)),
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
fn a_vertex_within_the_edge_allowance_has_its_tolerance_raised() {
    let (_, mut ir) = unranged_first_edge(Point3::new(-3.0, 0.05, 0.0));
    ir.geometry.vertices[1].tolerance = cadmpeg_ir::scalar::PositiveLength::new(0.1);
    assert_vertices_widened(&ir, &[0], "0.050000");
}

#[test]
fn a_vertex_off_the_edge_end_within_the_coincidence_tolerance_has_its_tolerance_raised() {
    let (_, ir) = unranged_first_edge(Point3::new(-3.0, 0.005, 0.0));
    assert_vertices_widened(&ir, &[0, 1], "0.005000");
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

/// Linear tolerance of the sheets that carry pcurves.
const SHEET_TOLERANCE: f64 = 0.001;

/// `ir` with a line pcurve on its coedge `index` over `range`, through
/// `origin` along `direction` in the face plane, whose `(u, v)` is the model
/// `(x, y)`.
fn with_pcurve(
    mut ir: CadIr,
    index: usize,
    origin: [f64; 2],
    direction: [f64; 2],
    range: [f64; 2],
) -> CadIr {
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
    use cadmpeg_ir::math::Point2;

    ir.tolerances.linear =
        cadmpeg_ir::scalar::PositiveLength::new(SHEET_TOLERANCE).expect("a positive tolerance");
    let id: cadmpeg_ir::ids::PcurveId = format!("cadir:model:pcurve#{index}")
        .try_into()
        .expect("valid identity");
    ir.geometry.pcurves.push(Pcurve {
        id: id.clone(),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(
                Point2::new(origin[0], origin[1]),
                Point2::new(direction[0], direction[1]),
            )
            .expect("a line"),
        ),
        metadata: PcurveMetadata::general(
            None,
            Some(cadmpeg_ir::units::FiniteVector::new(range).expect("a finite range")),
            None,
        ),
    });
    ir.geometry.coedges[index].pcurves = vec![cadmpeg_ir::topology::PcurveUse {
        pcurve: id,
        isoparametric: None,
        parameter_range: None,
    }];
    ir.finalize();
    ir
}

/// `ir` with a line pcurve on its first coedge over `[3, 7]`, along +u
/// through `(-3, v)`.
fn with_first_pcurve(ir: CadIr, v: f64) -> CadIr {
    with_pcurve(ir, 0, [-3.0, v], [1.0, 0.0], [3.0, 7.0])
}

/// The square sheet whose first edge states no range, with a pcurve on that
/// edge `v` off it.
fn unranged_with_first_pcurve(v: f64) -> CadIr {
    let (_, ir) = unranged_first_edge(Point3::new(-3.0, 0.0, 0.0));
    with_first_pcurve(ir, v)
}

/// Whether `losses` leave out a face for a plane trim on `edge` beyond the
/// trim tolerance.
fn leaves_out_for_trim(losses: &[String], edge: &str) -> bool {
    losses.iter().any(|loss| {
        loss.contains("writer.record-omitted")
            && loss.contains(&format!("edge {edge}: pcurve"))
            && loss.contains("does not lie within the trim tolerance")
    })
}

/// A face that only the open-edge plan makes writable is written where its
/// pcurve lies within the trim tolerance of its edge, with the finding that
/// the pcurve is not the exact projection of the edge.
#[test]
fn a_ranged_face_with_a_pcurve_within_the_trim_tolerance_is_written() {
    let ir = unranged_with_first_pcurve(SHEET_TOLERANCE / 2.0);
    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:?}");
    assert!(
        losses
            .iter()
            .any(|loss| loss.contains("does not exactly match its directed planar C3 projection")),
        "{losses:?}"
    );
}

/// A face that only the open-edge plan makes writable is left out, as it is
/// without the plan, where its pcurve lies beyond the trim tolerance of its
/// edge; the loss names the edge and the finding.
#[test]
fn a_ranged_face_with_a_pcurve_beyond_the_trim_tolerance_is_left_out() {
    for v in [2.0 * SHEET_TOLERANCE, 1.0] {
        let ir = unranged_with_first_pcurve(v);
        let edge = ir.geometry.edges[0].id.as_str().to_owned();
        let (decoded, losses) = written(&ir);
        assert!(decoded.geometry.faces.is_empty(), "{v}: {losses:?}");
        assert!(leaves_out_for_trim(&losses, &edge), "{v}: {losses:?}");
    }
}

/// A left-out face is charged once, with its first trim beyond the trim
/// tolerance, where several of its trims lie beyond it.
#[test]
fn a_ranged_face_with_two_far_pcurves_is_left_out_once() {
    let ir = with_pcurve(
        unranged_with_first_pcurve(1.0),
        1,
        [5.0, 0.0],
        [0.0, 1.0],
        [0.0, 4.0],
    );
    let (decoded, losses) = written(&ir);
    assert!(decoded.geometry.faces.is_empty(), "{losses:?}");
    let face = ir.geometry.faces[0].id.as_str();
    assert_eq!(
        losses
            .iter()
            .filter(|loss| loss.contains("writer.record-omitted") && loss.contains(face))
            .count(),
        1,
        "{losses:?}"
    );
}

/// A face whose edges state their ranges is written with the same pcurve
/// far off its edge, with the pcurve finding of the Brep write.
#[test]
fn a_stated_range_face_with_a_pcurve_far_off_its_edge_is_written() {
    let (ranged, _) = unranged_first_edge(Point3::new(-3.0, 0.0, 0.0));
    let mut ir = ranged;
    let line = LineCurve::try_new(Point3::new(-3.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
        .expect("unit direction");
    ir.geometry.curves[0].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(line));
    ir.geometry.edges[0].carrier =
        EdgeCarrier::new(Some(ir.geometry.curves[0].id.clone()), Some([3.0, 7.0]))
            .expect("a range");
    let ir = with_first_pcurve(ir, 1.0);
    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:?}");
    assert!(
        losses
            .iter()
            .any(|loss| loss.contains("does not exactly match its directed planar C3 projection")),
        "{losses:?}"
    );
}

/// An edge that only left-out faces use stays unranged, so it raises no
/// tolerance of a vertex that a written face shares.
#[test]
fn a_left_out_face_raises_no_vertex_tolerance_of_a_written_face() {
    let mut ir = super::adjacent_quad_sheet();
    ir.geometry.curves[4].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(-1.0, 0.05, 0.0), Vector3::new(1.0, 0.0, 0.0))
            .expect("unit direction"),
    ));
    ir.geometry.edges[4].carrier =
        EdgeCarrier::new(Some(ir.geometry.curves[4].id.clone()), None).expect("no range");
    ir.geometry.vertices[4].tolerance =
        Some(cadmpeg_ir::scalar::PositiveLength::new(0.1).expect("a positive tolerance"));
    let ir = with_pcurve(ir, 4, [100.0, 100.0], [1.0, 0.0], [2.0, 3.0]);
    let edge = ir.geometry.edges[4].id.as_str().to_owned();
    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:?}");
    assert!(
        losses
            .iter()
            .any(|loss| loss.contains("writer.record-omitted")
                && loss.contains(&format!("edge {edge}: pcurve"))),
        "{losses:?}"
    );
    assert!(
        !losses.iter().any(|loss| loss.contains("tolerance raised")),
        "{losses:?}"
    );
}

/// Where leaving unranged the edges of a left-out face would leave unranged
/// an edge of a written face, the plan keeps its ranges, so the written face
/// keeps its edge.
#[test]
fn a_left_out_face_keeps_the_ranges_of_a_written_face() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;

    let mut ir = super::adjacent_quad_sheet();
    ir.geometry.curves[4].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(-1.0, 0.05, 0.0), Vector3::new(1.0, 0.0, 0.0))
            .expect("unit direction"),
    ));
    ir.geometry.edges[4].carrier =
        EdgeCarrier::new(Some(ir.geometry.curves[4].id.clone()), None).expect("no range");
    ir.geometry.vertices[4].tolerance =
        Some(cadmpeg_ir::scalar::PositiveLength::new(0.1).expect("a positive tolerance"));
    ir.geometry.curves[0].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.03, 0.0)],
            None,
            false,
        )
        .expect("a line segment"),
    ));
    ir.geometry.edges[0].carrier =
        EdgeCarrier::new(Some(ir.geometry.curves[0].id.clone()), None).expect("no range");
    let ir = with_pcurve(ir, 4, [100.0, 100.0], [1.0, 0.0], [2.0, 3.0]);
    let edge = ir.geometry.edges[4].id.as_str().to_owned();
    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:?}");
    assert!(
        losses
            .iter()
            .any(|loss| loss.contains("writer.record-omitted")
                && loss.contains(&format!("edge {edge}: pcurve"))),
        "{losses:?}"
    );
}
