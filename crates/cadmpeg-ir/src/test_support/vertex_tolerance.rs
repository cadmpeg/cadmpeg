// SPDX-License-Identifier: Apache-2.0
//! Builders that the tests of `codec::vertex_tolerance` in
//! cadmpeg-ir and cadmpeg-check share.

use crate::annotations::Annotations;
use crate::brep::Topology;
use crate::codec::vertex_tolerance::widen;
use crate::ids::ProceduralCurveId;
use crate::math::{Point2, Point3, Vector3};
use crate::provenance::Exactness;
use crate::report::loss::decode::DecodeLossCode;
use crate::scalar::FinitePoint3;
use crate::CadIr;
use cadmpeg_core::decode::DecodePolicy;

pub fn vertex_tolerance(geometry: &Topology, corner: usize) -> Option<f64> {
    let suffix = format!("vertex#{corner}");
    geometry
        .vertices
        .iter()
        .find(|vertex| vertex.id.as_str().ends_with(&suffix))
        .unwrap()
        .tolerance
        .map(crate::scalar::PositiveLength::get)
}

pub fn assert_widened_in_deltas(mut ir: CadIr, keys: &[String]) -> CadIr {
    let mut annotations = Annotations::default();
    let losses = widen(&mut ir, &mut annotations, &DecodePolicy::default());
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(
        loss.code,
        DecodeLossCode::VertexToleranceWidened.note("").code
    );
    assert!(
        loss.message
            .starts_with(&format!("widened {} vertex tolerance(s)", keys.len()))
            && loss.message.ends_with(&format!(": {}", keys.join(", "))),
        "{}",
        loss.message
    );
    let marked = annotations
        .exactness()
        .iter()
        .map(|(key, note)| {
            assert_eq!(note.entity(), Exactness::ByteExact);
            assert_eq!(
                note.fields()
                    .iter()
                    .map(|(field, exactness)| (field.as_str(), *exactness))
                    .collect::<Vec<_>>(),
                [("tolerance", Exactness::Derived)]
            );
            key.as_str().to_owned()
        })
        .collect::<Vec<_>>();
    assert_eq!(marked, keys);
    ir
}

pub fn delta_vertex_tolerance(delta: &crate::design::evaluation::StateDelta, corner: usize) -> f64 {
    vertex_tolerance(&delta.records, corner).unwrap()
}

pub fn vertex_id(ir: &CadIr, corner: usize) -> String {
    let suffix = format!("vertex#{corner}");
    ir.geometry
        .vertices
        .iter()
        .find(|vertex| vertex.id.as_str().ends_with(&suffix))
        .unwrap()
        .id
        .as_str()
        .to_owned()
}

pub fn moved_corner_gap() -> f64 {
    0.02 * 3.0_f64.sqrt()
}

pub fn moved_origin_corner(ir: &CadIr) -> crate::topology::Point {
    moved_point(
        ir,
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(-0.02, -0.02, -0.02),
    )
}

pub fn assert_close(stated: f64, expected: f64) {
    assert!(
        (stated - expected).abs() <= 16.0 * f64::EPSILON * expected,
        "{stated}"
    );
}

pub fn moved_point(ir: &CadIr, at: Point3, to: Point3) -> crate::topology::Point {
    let mut point = ir
        .geometry
        .points
        .iter()
        .find(|point| point.position().get() == at)
        .unwrap()
        .clone();
    point.set_position(FinitePoint3::new(to).unwrap());
    point
}

pub fn chained_corner_points(ir: &CadIr) -> Vec<crate::topology::Point> {
    vec![
        moved_origin_corner(ir),
        moved_point(
            ir,
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(10.0 - 0.015_625, 0.0, 0.0),
        ),
        moved_point(
            ir,
            Point3::new(10.0, 10.0, 0.0),
            Point3::new(10.0, 10.0 - 0.011_718_75, 0.0),
        ),
    ]
}

/// The unit cube with its first edge made a parameterized tolerant
/// intersection of its two faces. The edge keeps the interval `[0, 10]` of its
/// supports, and its curve holds a solved circle of radius 1 as a cache, which
/// is parameterized from 0 to 2π.
pub fn tolerant_edge_cube() -> CadIr {
    use crate::geometry::analytic::CircleCurve;
    use crate::geometry::intersection_curves::{
        TolerantIntersectionConstruction, TolerantIntersectionParameterization,
    };
    use crate::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use crate::geometry::procedural_curves::ProceduralCurveDefinition;
    use crate::geometry::{CurveGeometry, ProceduralCurve, SolvedCurveGeometry};

    let mut ir = crate::examples::unit_cube().expect("the unit cube");
    let ends = [Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0)];
    // The bottom and front planes, which meet in the first edge.
    let supports = [1, 2].map(|face| ir.geometry.surfaces[face].id.clone());
    let pcurves = [1, 2].map(|face| {
        let [start, end] = ends.map(|point| {
            crate::eval::analytic_surface_parameters(&ir.geometry.surfaces[face].geometry, point)
                .expect("plane parameters")
                .get()
        });
        PcurveGeometry::Line(
            LinePcurve::try_new(
                start,
                Point2::new((end.u - start.u) / 10.0, (end.v - start.v) / 10.0),
            )
            .expect("a line pcurve"),
        )
    });
    let curve_id = ir.geometry.curves[0].id.clone();
    ir.geometry.curves[0].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("a unit circle"),
    ));
    ir.geometry
        .add_procedural_curve(
            &curve_id,
            ProceduralCurve::new(
                ProceduralCurveId::mint("test:model:procedural-curve#tolerant")
                    .expect("valid identity"),
                ProceduralCurveDefinition::TolerantIntersection {
                    construction: TolerantIntersectionConstruction::try_new(supports, ends, 1.0e-6)
                        .expect("a construction"),
                    parameterization: Some(
                        TolerantIntersectionParameterization::try_new(pcurves, [0.0, 10.0])
                            .expect("a parameterization"),
                    ),
                    cache: None,
                },
            ),
        )
        .expect("an unattached curve");
    ir
}
