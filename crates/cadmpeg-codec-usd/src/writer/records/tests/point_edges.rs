// SPDX-License-Identifier: Apache-2.0
//! Edges whose curve is a degenerate point.

use cadmpeg_ir::geometry::analytic::{DegenerateCurve, LineCurve};
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::solids::{solid_cylinder, CYLINDER_HEIGHT, CYLINDER_RADIUS};

use super::super::{export, EdgeUses, Exporter};
use crate::brep::convert::nurbs_only;
use crate::brep::EdgeRecord;

/// The record of edge `key` of `ir`, the count of edges with no curve
/// record, and whether the B-rep stays valid.
fn exported(ir: &CadIr, key: &str) -> (EdgeRecord, usize, bool) {
    let index = ModelIndex::new_model_only(ir);
    let edge_uses = EdgeUses::default();
    let mut exporter = Exporter::new((&index, &edge_uses));
    let edge = ir
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id.as_str().ends_with(&format!("#{key}")))
        .expect("the edge");
    let record = exporter.edge(&edge.id).expect("the edge has its vertices");
    (
        exporter.brep.edges[record].clone(),
        exporter.unwritten.edges,
        exporter.brep.valid,
    )
}

/// [`solid_cylinder`] whose edge `key` lies on a degenerate curve at
/// `point`, or on no curve, with edge tolerance `edge` and top vertex
/// tolerance `vertex`.
fn with_curve(key: &str, point: Option<Point3>, edge: Option<f64>, vertex: Option<f64>) -> CadIr {
    let mut ir = solid_cylinder();
    let curve = point.map(|point| {
        let id = CurveId::mint(format!("test:model:curve#{key}-point")).expect("identity");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
                DegenerateCurve::try_new(point).expect("finite point"),
            )),
            source_object: None,
        });
        id
    });
    let tolerance =
        |value: Option<f64>| value.map(|value| PositiveLength::new(value).expect("tolerance"));
    let written = ir
        .geometry
        .edges
        .iter_mut()
        .find(|written| written.id.as_str().ends_with(&format!("#{key}")))
        .expect("the edge");
    written.carrier = EdgeCarrier::unbounded(curve);
    written.tolerance = tolerance(edge);
    let top = ir
        .geometry
        .vertices
        .iter_mut()
        .find(|top| top.id.as_str().ends_with("#top"))
        .expect("the top vertex");
    top.tolerance = tolerance(vertex);
    ir
}

fn top() -> Point3 {
    Point3::new(CYLINDER_RADIUS, 0.0, CYLINDER_HEIGHT)
}

fn above_top(distance: f64) -> Point3 {
    Point3::new(CYLINDER_RADIUS, 0.0, CYLINDER_HEIGHT + distance)
}

#[test]
fn a_degenerate_curve_at_its_one_vertex_is_written_as_an_edge_with_no_curve() {
    let (curveless, unwritten, valid) = exported(&with_curve("top", None, None, None), "top");
    assert_eq!((unwritten, valid), (0, true));
    assert_eq!(curveless.curve, None);
    for (point, edge, vertex) in [
        (top(), None, None),
        (above_top(0.5), Some(1.0), None),
        (above_top(0.5), None, Some(1.0)),
    ] {
        let ir = with_curve("top", Some(point), edge, vertex);
        let (record, unwritten, valid) = exported(&ir, "top");
        assert_eq!((unwritten, valid), (0, true), "{point:?}");
        assert_eq!(
            record,
            EdgeRecord {
                tolerance: record.tolerance,
                ..curveless.clone()
            },
            "{point:?}"
        );
    }
}

#[test]
fn a_point_edge_keeps_its_stated_range_for_its_pcurves() {
    let mut ir = with_curve("top", Some(top()), None, None);
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.id.as_str().ends_with("#top"))
        .expect("the edge");
    edge.carrier = EdgeCarrier::new(edge.curve().cloned(), Some([0.0, 2.0])).expect("carrier");
    let id = edge.id.clone();
    let index = ModelIndex::new_model_only(&ir);
    let edge_uses = EdgeUses::default();
    let mut exporter = Exporter::new((&index, &edge_uses));
    exporter.edge(&id).expect("the edge has its vertices");
    assert_eq!(exporter.edge_ranges.get(&id), Some(&[0.0, 2.0]));
}

#[test]
fn a_degenerate_curve_off_its_vertex_or_between_two_vertices_is_not_written() {
    let cases = [
        ("top", above_top(0.5), None, None),
        ("top", above_top(2.0), Some(1.0), Some(1.0)),
        ("seam", Point3::new(CYLINDER_RADIUS, 0.0, 0.0), None, None),
    ];
    for (key, point, edge, vertex) in cases {
        let ir = with_curve(key, Some(point), edge, vertex);
        let (_, unwritten, valid) = exported(&ir, key);
        assert_eq!((unwritten, valid), (1, false), "{key} {point:?}");
    }
}

fn id<T>(mint: fn(String) -> Result<T, cadmpeg_ir::ids::IdentityError>, key: &str) -> T {
    mint(format!("test:model:apex#{key}")).expect("identity grammar")
}

/// A sheet on a bilinear patch whose `v = 1` side collapses to an apex. Its
/// loop runs along `v = 0`, up `u = 1`, back along the collapsed side on
/// `apex`, and down `u = 0`. Each side has a line pcurve on `[0, 1]`; the
/// apex side's runs from `(1, 1)` to `apex_end`.
fn apex_sheet(apex: Option<&CurveGeometry>, apex_end: [f64; 2]) -> CadIr {
    let corners = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(0.5, 1.0, 0.0),
    ];
    let mut ir = CadIr::empty();
    for (index, position) in corners.iter().enumerate() {
        let key = format!("vertex-{index}");
        ir.geometry.points.push(Point::new(
            id(PointId::mint, &key),
            FinitePoint3::new(*position).expect("finite"),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: id(VertexId::mint, &key),
            point: id(PointId::mint, &key),
            tolerance: None,
        });
    }
    // (side, start vertex, end vertex, pcurve start, pcurve end)
    let sides = [
        ("bottom", 0, 1, [0.0, 0.0], [1.0, 0.0]),
        ("right", 1, 2, [1.0, 0.0], [1.0, 1.0]),
        ("apex", 2, 2, [1.0, 1.0], apex_end),
        ("left", 2, 0, [0.0, 1.0], [0.0, 0.0]),
    ];
    for (side, start, end, from, to) in sides {
        let (a, b) = (corners[start], corners[end]);
        let length = ((b.x - a.x).powi(2) + (b.y - a.y).powi(2) + (b.z - a.z).powi(2)).sqrt();
        let curve = if start == end {
            apex.cloned()
        } else {
            let direction = Vector3::new(
                (b.x - a.x) / length,
                (b.y - a.y) / length,
                (b.z - a.z) / length,
            );
            Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(a, direction).expect("line"),
            )))
        };
        let carrier = match curve {
            Some(geometry) => {
                ir.geometry.curves.push(Curve {
                    parameter_range: None,
                    id: id(CurveId::mint, side),
                    geometry,
                    source_object: None,
                });
                let range = (start != end).then_some([0.0, length]);
                EdgeCarrier::new(Some(id(CurveId::mint, side)), range).expect("carrier")
            }
            None => EdgeCarrier::unbounded(None),
        };
        ir.geometry.edges.push(Edge {
            id: id(EdgeId::mint, side),
            carrier,
            ends: Some(EdgeEnds::new(
                id(VertexId::mint, &format!("vertex-{start}")),
                id(VertexId::mint, &format!("vertex-{end}")),
            )),
            tolerance: None,
        });
        ir.geometry.pcurves.push(Pcurve {
            id: id(PcurveId::mint, side),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(
                    Point2::new(from[0], from[1]),
                    Point2::new(to[0] - from[0], to[1] - from[1]),
                )
                .expect("pcurve line"),
            ),
            metadata: PcurveMetadata::general(None, None, None),
        });
        ir.geometry.coedges.push(Coedge {
            id: id(CoedgeId::mint, side),
            owner_loop: id(LoopId::mint, "loop"),
            edge: id(EdgeId::mint, side),
            radial_next: id(CoedgeId::mint, side),
            sense: Sense::Forward,
            pcurves: vec![PcurveUse {
                pcurve: id(PcurveId::mint, side),
                isoparametric: None,
                parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).expect("range")),
            }],
            use_curve: None,
        });
    }
    let [origin, corner, apex_point] = corners;
    let surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsPoleGrid::from_lanes(
            vec![vec![origin, apex_point], vec![corner, apex_point]],
            None,
        )
        .expect("pole grid"),
        false,
    )
    .expect("bilinear patch");
    ir.geometry.surfaces.push(Surface {
        id: id(SurfaceId::mint, "patch"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
        source_object: None,
    });
    ir.geometry.loops.push(Loop {
        id: id(LoopId::mint, "loop"),
        face: id(FaceId::mint, "face"),
        boundary: LoopBoundary::Ring(
            LoopRing::new(
                sides
                    .iter()
                    .map(|(side, ..)| id(CoedgeId::mint, side))
                    .collect(),
                Vec::new(),
            )
            .expect("ring"),
        ),
    });
    ir.geometry.faces.push(Face {
        id: id(FaceId::mint, "face"),
        shell: id(ShellId::mint, "shell"),
        surface: id(SurfaceId::mint, "patch"),
        sense: Sense::Forward,
        loops: FaceLoops::classified(id(LoopId::mint, "loop"), Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    });
    ir.geometry.shells.push(Shell::new(
        id(ShellId::mint, "shell"),
        id(RegionId::mint, "region"),
    ));
    ir.geometry.regions.push(Region::new(
        id(RegionId::mint, "region"),
        id(BodyId::mint, "sheet"),
        vec![id(ShellId::mint, "shell")],
    ));
    ir.geometry.bodies.push(Body {
        id: id(BodyId::mint, "sheet"),
        kind: BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.finalize();
    ir
}

/// The NURBS form of the only body of `ir`, or the reason it has none.
fn converted(ir: &CadIr) -> Result<crate::brep::Brep, String> {
    let index = ModelIndex::new_model_only(ir);
    let mut tessellator =
        cadmpeg_tessellate::Tessellator::new(ir, cadmpeg_tessellate::Options::default());
    let exported = export(
        (&index, &EdgeUses::default()),
        &ir.geometry.bodies[0],
        &mut tessellator.batch(),
    )
    .expect("the sheet has a face");
    assert_eq!((exported.unwritten.faces, exported.unwritten.edges), (0, 0));
    nurbs_only(&exported.brep).map(|converted| {
        assert!(converted.trimmed);
        converted.brep
    })
}

#[test]
fn a_degenerate_curve_at_a_collapsed_side_is_written_as_the_curveless_pole_is() {
    let apex = Point3::new(0.5, 1.0, 0.0);
    let point = CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
        DegenerateCurve::try_new(apex).expect("finite point"),
    ));
    let curveless = converted(&apex_sheet(None, [0.0, 1.0])).expect("the curveless pole");
    let written = converted(&apex_sheet(Some(&point), [0.0, 1.0])).expect("the point edge");
    assert_eq!(written, curveless);
    let pole = &written.nurbs_curves[written.edges[2].curve.expect("a written curve").1];
    assert_eq!(pole.points, vec![[0.5, 1.0, 0.0]; 2]);
}

/// The stated pcurve of the point edge leaves the collapsed side, so it is
/// off its edge and the face's trace replaces it: the edgeuse's trim curve is
/// the side `v = 1` that collapses to the apex (spec §17.2), from `(1, 1)` to
/// `(0, 1)`.
#[test]
fn a_degenerate_curve_whose_pcurve_leaves_the_collapsed_side_takes_the_collapsed_side() {
    let apex = Point3::new(0.5, 1.0, 0.0);
    let point = CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
        DegenerateCurve::try_new(apex).expect("finite point"),
    ));
    let written = converted(&apex_sheet(Some(&point), [0.0, 0.9])).expect("the traced pole");
    let pole = &written.nurbs_pcurves[written.oriented_edges[2].pcurve.expect("a trim curve").1];
    let [first, .., last] = pole.points.as_slice() else {
        panic!("{pole:?}");
    };
    for (found, expected) in [(first, [1.0, 1.0]), (last, [0.0, 1.0])] {
        assert!(
            (found[0] - expected[0]).abs() <= 1e-9 && (found[1] - expected[1]).abs() <= 1e-9,
            "{pole:?}"
        );
    }
    assert!(
        pole.points
            .iter()
            .all(|point| (point[1] - 1.0).abs() <= 1e-9),
        "{pole:?}"
    );
}
