// SPDX-License-Identifier: Apache-2.0

use super::{FreeEdge, FreeSpan};
use crate::entities::geometry::SourceSequences;
use crate::entities::tests::curve_entry;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use cadmpeg_ir::CadIr;

fn point(x: f64) -> FinitePoint3 {
    FinitePoint3::new(Point3::new(x, 0.0, 0.0)).unwrap()
}

/// The records of entry D7 on the x axis, from `x = 0` to `end`.
fn stage(end: Option<f64>, parameter_range: [f64; 2]) -> Result<FreeEdge, CodecError> {
    let line = LineCurve::new(
        point(0.0),
        UnitVector3::new(Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    );
    crate::test_support::with_service_context(&[], |ctx| {
        FreeEdge::stage(
            ctx,
            "test",
            &curve_entry(7),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
            FreeSpan {
                start: point(0.0),
                end: end.map(point),
                parameter_range: Some(parameter_range),
                tolerance: None,
            },
        )
    })
}

#[test]
fn an_open_curve_has_an_edge_between_its_two_vertices() {
    let mut ir = CadIr::empty();
    let mut sequences = SourceSequences::default();
    let staged = stage(Some(2.0), [0.0, 2.0]).unwrap();
    assert_eq!(
        staged.ends().map(|(_, position)| position.get().x),
        [0.0, 2.0]
    );
    let id = staged.push(&mut ir, &mut sequences);
    let geometry = &ir.geometry;
    let [edge] = geometry.edges.as_slice() else {
        panic!("one edge")
    };
    assert_eq!(edge.id, id);
    assert_eq!(edge.start(), Some(&geometry.vertices[0].id));
    assert_eq!(edge.end(), Some(&geometry.vertices[1].id));
    assert_eq!(edge.carrier.curve(), Some(&geometry.curves[0].id));
    assert_eq!(sequences.curve(&geometry.curves[0].id), Some(7));
    for (point, vertex) in geometry.points.iter().zip(&geometry.vertices) {
        assert_eq!(vertex.point, point.id);
        assert_eq!(sequences.point(&point.id), Some(7));
    }
}

#[test]
fn a_curve_that_ends_at_its_start_vertex_has_one_vertex() {
    let mut ir = CadIr::empty();
    let staged = stage(None, [0.0, 2.0]).unwrap();
    staged.push(&mut ir, &mut SourceSequences::default());
    let geometry = &ir.geometry;
    assert_eq!(geometry.points.len(), 1);
    let [vertex] = geometry.vertices.as_slice() else {
        panic!("one vertex")
    };
    let edge = &geometry.edges[0];
    assert_eq!([edge.start(), edge.end()], [Some(&vertex.id); 2]);
}

#[test]
fn a_decreasing_parameter_range_has_no_records() {
    assert!(stage(Some(2.0), [2.0, 0.0]).is_err());
}
