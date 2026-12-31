// SPDX-License-Identifier: Apache-2.0
//! Edges on a curve that is one point, as uses of their vertex.

use std::borrow::Cow;

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::geometry::analytic::DegenerateCurve;
use cadmpeg_ir::geometry::{
    CompositeCurveSegment, CompositeCurveTransition, Curve, CurveGeometry, SolvedCurveGeometry,
};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, PcurveId, VertexId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{DirectedParameterRange, ParameterInterval};
use cadmpeg_ir::topology::{
    AnchoredVertexUse, Coedge, CoedgeUseCurve, Edge, EdgeCarrier, EdgeEnds, LoopBoundary, LoopRing,
    PcurveUse, Sense,
};
use cadmpeg_ir::{CadIr, SourceGeometryRole, SourceObjectAssociation};
use cadmpeg_test_support::model::{id, push_vertex};

use super::point_edges_as_vertex_uses;
use crate::test_support::decode;
use crate::test_support::test_solids_and_structure::explicit_vertex_loop_file;

fn pcurve_use(key: &str) -> PcurveUse {
    PcurveUse {
        parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).expect("a range")),
        ..PcurveUse::new(id(PcurveId::mint, "pcurve", key))
    }
}

/// A sphere whose one loop is a ring over one edge for each of `keys`, each on
/// a point curve at the pole. The vertex of the pole is the second value.
fn sphere_over_point_edges(keys: &[&str]) -> (CadIr, VertexId) {
    let mut ir = decode(explicit_vertex_loop_file()).ir().clone();
    let geometry = &mut ir.geometry;
    let pole = geometry.vertices[0].id.clone();
    let at = (geometry.points.iter())
        .find(|point| point.id == geometry.vertices[0].point)
        .expect("the pole has a point")
        .position();
    let owner = geometry.loops[0].id.clone();
    let mut ring = Vec::new();
    for key in keys {
        let curve = id(CurveId::mint, "curve", key);
        let edge = id(EdgeId::mint, "edge", key);
        let coedge = id(CoedgeId::mint, "coedge", key);
        geometry.curves.push(Curve::new(
            curve.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(DegenerateCurve::new(at))),
        ));
        geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(pole.clone(), pole.clone())),
            ..Edge::new(edge.clone(), EdgeCarrier::unbounded(Some(curve)))
        });
        geometry.coedges.push(Coedge {
            pcurves: vec![pcurve_use(key)],
            ..Coedge::new(
                coedge.clone(),
                owner.clone(),
                edge,
                coedge.clone(),
                Sense::Forward,
            )
        });
        ring.push(coedge);
    }
    geometry.loops[0].boundary =
        LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).expect("a ring"));
    (ir, pole)
}

/// Adds a use of `vertex` after the coedge `after` to the ring of `ir`.
fn anchor(ir: &mut CadIr, vertex: VertexId, after: &str, pcurve: &str) {
    let loop_ = &mut ir.geometry.loops[0];
    let use_ = AnchoredVertexUse {
        pcurves: vec![pcurve_use(pcurve)],
        ..AnchoredVertexUse::new(vertex, id(CoedgeId::mint, "coedge", after))
    };
    loop_.boundary =
        LoopBoundary::Ring(LoopRing::new(loop_.coedges().to_vec(), vec![use_]).expect("a ring"));
}

#[track_caller]
fn restated(ir: &CadIr) -> CadIr {
    let (restated, losses) =
        point_edges_as_vertex_uses(&service_decode_context(), Cow::Borrowed(ir))
            .expect("the document nests nothing");
    assert!(losses.is_empty(), "{losses:#?}");
    restated.into_owned()
}

#[test]
fn a_ring_of_point_edges_keeps_each_parameter_curve_at_its_vertex() {
    let (mut ir, pole) = sphere_over_point_edges(&["first", "second"]);
    anchor(&mut ir, pole.clone(), "first", "between");
    let restated = restated(&ir);
    let geometry = &restated.geometry;
    assert_eq!(
        geometry.loops[0].boundary,
        LoopBoundary::Vertex {
            vertex: pole,
            pcurves: ["first", "between", "second"].map(pcurve_use).to_vec(),
        }
    );
    assert!(geometry.coedges.is_empty());
    assert!(geometry.edges.is_empty());
    assert!(geometry.curves.is_empty());
}

#[test]
fn a_ring_that_also_uses_another_vertex_stays() {
    let (mut ir, _) = sphere_over_point_edges(&["only"]);
    push_vertex(&mut ir, "south", Point3::new(0.0, 0.0, -1.0));
    anchor(
        &mut ir,
        id(VertexId::mint, "vertex", "south"),
        "only",
        "south",
    );
    assert_eq!(restated(&ir).geometry, ir.geometry);
}

/// The own curve of a coedge can be more than a point, and the writer reports
/// that it writes none.
#[test]
fn an_edge_that_a_coedge_states_on_its_own_curve_stays() {
    let (mut ir, _) = sphere_over_point_edges(&["only"]);
    ir.geometry.coedges[0].use_curve = Some(CoedgeUseCurve {
        curve: id(CurveId::mint, "curve", "only"),
        parameter_range: ParameterInterval::new([0.0, 1.0]).expect("an interval"),
    });
    assert_eq!(restated(&ir).geometry, ir.geometry);
}

#[test]
fn a_point_curve_stays_where_something_else_states_it() {
    let (ir, _) = sphere_over_point_edges(&["only"]);
    let point_curve = id(CurveId::mint, "curve", "only");

    let mut listed = ir.clone();
    listed.geometry.curves.push(Curve::new(
        id(CurveId::mint, "curve", "composite"),
        CurveGeometry::Solved(SolvedCurveGeometry::Composite {
            segments: vec![CompositeCurveSegment {
                curve: point_curve.clone(),
                same_sense: true,
                transition: CompositeCurveTransition::Continuous,
            }]
            .try_into()
            .expect("one segment"),
            self_intersect: None,
        }),
    ));

    let mut independent = ir;
    independent.geometry.curves[0].source_object = Some(SourceObjectAssociation {
        geometry_role: Some(SourceGeometryRole::Independent),
        ..SourceObjectAssociation::new(
            cadmpeg_ir::codec_id!("rhino"),
            NonBlankString::new("point").expect("a name"),
        )
    });

    for ir in [listed, independent] {
        let restated = restated(&ir);
        assert!(restated.geometry.edges.is_empty());
        assert!(matches!(
            restated.geometry.loops[0].boundary,
            LoopBoundary::Vertex { .. }
        ));
        assert_eq!(restated.geometry.curves, ir.geometry.curves);
        assert_eq!(restated.geometry.curves[0].id, point_curve);
    }
}
