// SPDX-License-Identifier: Apache-2.0
//! An edge that states no parameter range is written over the range that its
//! vertices fix on its curve (`rhino_3dm.md` §15.2).

use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{EdgeCarrier, PcurveUse};
use cadmpeg_ir::CadIr;

use super::seam_periods::assert_loops_meet;
use super::{polygon_sheet, written};

const EPS_PARAMETER: f64 = 1e-9;

fn has_vertex_range(ir: &CadIr) -> bool {
    ir.geometry.edges.iter().any(|edge| {
        edge.param_range().is_some_and(|range| {
            let [start, end] = range.get();
            (start - 3.0).abs() <= EPS_PARAMETER && (end - 7.0).abs() <= EPS_PARAMETER
        })
    })
}

fn unranged_first_edge(origin: Point3) -> (CadIr, CadIr) {
    unranged_first_edge_along(origin, Vector3::new(1.0, 0.0, 0.0))
}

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
    assert!(cadmpeg_check::validate::validate_neutral(&decoded)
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
            && loss.contains("feet")
            && loss.contains(edge_id)),
        "{losses:?}"
    );
    assert!(has_vertex_range(&decoded), "{:?}", decoded.geometry.edges);
}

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
fn vertices_within_allowance_have_their_tolerance_raised() {
    let (_, mut ir) = unranged_first_edge(Point3::new(-3.0, 0.05, 0.0));
    ir.geometry.vertices[1].tolerance = cadmpeg_ir::scalar::PositiveLength::new(0.1);
    assert_vertices_widened(&ir, &[0], "0.050000");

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
    assert!(cadmpeg_check::validate::validate_neutral(&decoded)
        .expect("validate the neutral model")
        .is_ok());
}

const SHEET_TOLERANCE: f64 = 0.001;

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
            Some(cadmpeg_ir::scalar::FiniteVector::new(range).expect("a finite range")),
            None,
        ),
    });
    ir.geometry.coedges[index].pcurves = vec![cadmpeg_ir::topology::PcurveUse::new(id)];
    ir.finalize();
    ir
}

fn with_first_pcurve(ir: CadIr, v: f64) -> CadIr {
    with_pcurve(ir, 0, [-3.0, v], [1.0, 0.0], [3.0, 7.0])
}

fn unranged_with_first_pcurve(v: f64) -> CadIr {
    let (_, ir) = unranged_first_edge(Point3::new(-3.0, 0.0, 0.0));
    with_first_pcurve(ir, v)
}

fn leaves_out_for_trim(losses: &[String], edge: &str) -> bool {
    let omitted = crate::loss::RhinoLossCode::WriterRecordOmitted
        .kind()
        .to_string();
    losses
        .iter()
        .any(|loss| loss.starts_with(&omitted) && loss.contains(edge) && loss.contains("pcurve"))
}

#[test]
fn ranged_face_respects_the_trim_tolerance() {
    let ir = unranged_with_first_pcurve(SHEET_TOLERANCE / 2.0);
    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:?}");
    assert!(
        !losses.iter().any(|loss| loss.contains("record.invalid")),
        "{losses:?}"
    );

    for v in [2.0 * SHEET_TOLERANCE, 1.0] {
        let ir = unranged_with_first_pcurve(v);
        let (decoded, losses) = written(&ir);
        assert_eq!(decoded.geometry.faces.len(), 1, "{v}: {losses:?}");
        assert!(
            !losses.iter().any(|loss| loss.contains("record.invalid")),
            "{v}: {losses:?}"
        );
    }
}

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
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:?}");
    assert!(
        !losses.iter().any(|loss| loss.contains("record.invalid")),
        "{losses:?}"
    );
}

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
    let (report, decoded) = super::write_and_decode(&ir, crate::RhinoArchiveVersion::V8);
    let losses = report
        .losses
        .iter()
        .map(|loss| format!("{}: {}", loss.code, loss.message))
        .collect::<Vec<_>>();
    assert_eq!(
        decoded.ir().geometry.faces.len(),
        1,
        "writer regenerates mismatched pcurve cleanly: {losses:?}"
    );
    assert!(
        !losses.iter().any(|loss| loss.contains("record.invalid")),
        "{losses:?}"
    );
}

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
    assert!(leaves_out_for_trim(&losses, &edge), "{losses:?}");
    assert!(
        !losses
            .iter()
            .any(|loss| loss.contains("geometry.vertex-tolerance-widened")),
        "{losses:?}"
    );
}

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

#[test]
fn off_curve_loss_text_includes_mm_unit() {
    let (_, ir) = unranged_first_edge(Point3::new(-3.0, 0.05, 0.0));
    let (_, losses) = written(&ir);
    assert!(
        losses
            .iter()
            .any(|loss| loss.contains("record.invalid") && loss.contains(" mm")),
        "expected ' mm' unit in off-curve loss text, got {losses:?}"
    );
}

#[test]
fn range_losses_does_not_parse_dot_on_prefix_from_edge_id() {
    let mut ir = super::right_triangle_sheet();
    let written_edge_id = cadmpeg_ir::ids::EdgeId::mint("test:model:edge#a.on-x").expect("id");
    let old_edge_id = ir.geometry.edges[0].id.clone();
    ir.geometry.edges[0].id = written_edge_id.clone();
    for coedge in &mut ir.geometry.coedges {
        if coedge.edge == old_edge_id {
            coedge.edge = written_edge_id.clone();
        }
    }
    let make_scope = || crate::writer::BrepScope {
        identity: "test:body#b".to_owned(),
        ir: ir.clone(),
        held: std::collections::BTreeSet::new(),
        points: std::collections::BTreeSet::new(),
        surfaces: std::collections::BTreeSet::new(),
        curves: std::collections::BTreeSet::new(),
        pcurves: std::collections::BTreeSet::new(),
    };
    let scope = make_scope();
    let written_piece = make_scope();
    let mut ranges = cadmpeg_lower::edge_ranges::EdgeRangePlan::default();
    let dropped_edge = cadmpeg_ir::ids::EdgeId::mint("test:model:edge#a").expect("id");
    let vertex = ir.geometry.vertices[0].id.clone();
    ranges
        .off_curve
        .push((dropped_edge.clone(), vec![(vertex, 0.05)]));
    let losses = crate::writer::range_losses(
        &ranges,
        &scope,
        &[written_piece],
        &[],
        &std::collections::BTreeMap::new(),
    );
    assert!(
        losses
            .iter()
            .all(|loss| !loss.message.contains(dropped_edge.as_str())),
        "unwritten edge must not be matched by '.on-' prefix split: {losses:?}"
    );
}

/// A cube whose first edge has no curve, only a line on the plane of each of
/// its faces, with no stated range.
fn edge_stated_by_plane_lines(against_edge: bool) -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("cube");
    let edge = ir.geometry.edges[0].clone();
    ir.geometry.edges[0].carrier = EdgeCarrier::Free;
    ir.geometry
        .curves
        .retain(|curve| Some(&curve.id) != edge.curve());
    let ends = edge.ends.as_ref().expect("cube edge ends");
    let mut ends = [&ends.start, &ends.end].map(|id| {
        let vertex = ir.geometry.vertices.iter().find(|vertex| &vertex.id == id);
        let point = &vertex.expect("end vertex").point;
        let point = ir.geometry.points.iter().find(|stored| &stored.id == point);
        point.expect("end point").position().get()
    });
    if against_edge {
        ends.reverse();
    }
    for index in 0..ir.geometry.coedges.len() {
        let coedge = &ir.geometry.coedges[index];
        if coedge.edge != edge.id {
            continue;
        }
        let owner = ir.geometry.loops.iter().find(|l| l.id == coedge.owner_loop);
        let owner = owner.expect("loop");
        let face = ir.geometry.faces.iter().find(|f| f.id == owner.face);
        let surface = &face.expect("face").surface;
        let surface = ir.geometry.surfaces.iter().find(|s| &s.id == surface);
        let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.expect("surface").geometry.solved()
        else {
            panic!("cube plane")
        };
        let origin = plane.origin().get();
        let u = *plane.frame().reference().as_raw();
        let v = plane.frame().axis().as_raw().cross(u);
        let [start, end] = ends.map(|point| {
            let d = Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
            Point2::new(d.dot(u), d.dot(v))
        });
        let id = PcurveId::mint(format!("test:rhino:pcurve#{index}")).expect("identity");
        let direction = Point2::new(end.u - start.u, end.v - start.v);
        ir.geometry.pcurves.push(Pcurve {
            id: id.clone(),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(start, direction).expect("pcurve line"),
            ),
            metadata: PcurveMetadata::default(),
        });
        ir.geometry.coedges[index].pcurves.push(PcurveUse::new(id));
    }
    ir
}

#[test]
fn a_recovered_planar_line_edge_is_trimmed_along_its_coedges() {
    for against_edge in [false, true] {
        let (decoded, losses) = written(&edge_stated_by_plane_lines(against_edge));
        assert!(
            losses.iter().all(|loss| !loss.contains("record.invalid")),
            "{against_edge}: {losses:?}"
        );
        assert_eq!(decoded.geometry.faces.len(), 6, "{losses:?}");
        assert_loops_meet(&format!("cube, against edge {against_edge}"), &decoded);
    }
}
