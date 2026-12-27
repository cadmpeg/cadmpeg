// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::geometry::analytic::{
    CircleCurve, EllipseCurve, HyperbolaCurve, LineCurve, ParabolaCurve,
};
use crate::geometry::curve_payloads::SpatialOffsetCurveConstruction;
use crate::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::{Curve, CurveGeometry, PlacedCurve, ProceduralCurve};
use crate::ids::ProceduralCurveId;
use crate::transform::Transform;
use crate::CadIr;

const ORIGIN: Point3 = Point3 {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};
const AXIS: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};
const MAJOR: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};
const TOLERANCE: f64 = 1.0e-6;

struct OffsetModel {
    ir: CadIr,
    offset: CurveId,
}

impl OffsetModel {
    /// The offset of `source` by `distance` to the left of its tangent.
    fn new(source: SolvedCurveGeometry, distance: f64) -> Self {
        let mut ir = CadIr::empty();
        let id = CurveId::mint("test:model:curve#source").unwrap();
        let offset = CurveId::mint("test:model:curve#offset").unwrap();
        ir.geometry.curves = vec![
            Curve::new(id.clone(), CurveGeometry::Solved(source)),
            Curve::new(
                offset.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            ),
        ];
        ir.geometry
            .add_procedural_curve(
                &offset,
                ProceduralCurve::new(
                    ProceduralCurveId::mint("test:model:procedural-curve#offset").unwrap(),
                    ProceduralCurveDefinition::SpatialOffset(
                        SpatialOffsetCurveConstruction::try_new(id, distance, AXIS, None).unwrap(),
                    ),
                ),
            )
            .unwrap();
        Self { ir, offset }
    }

    fn at(&self, parameter: f64) -> Point3 {
        model_curve_point_by_id(
            EvaluationAdmission::Standard,
            &ModelIndex::build(&self.ir),
            &self.offset,
            parameter,
        )
        .expect("the offset has a point")
        .get()
    }

    fn parameter(&self, point: Point3, seed: f64) -> Option<f64> {
        super::super::model_curve_parameter_near_point_in_index_with_tolerance(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &ModelIndex::build(&self.ir),
            &self.offset,
            point,
            seed,
            TOLERANCE,
        )
        .expect("the inversion completes")
        .map(FiniteReal::get)
    }

    #[track_caller]
    fn assert_inverts(&self, parameters: &[f64], seed: f64) {
        for &stated in parameters {
            let point = self.at(stated);
            let found = self.parameter(point, seed);
            assert!(
                found.is_some_and(|found| (found - stated).abs() < 1.0e-5),
                "{stated} is read as {found:?}"
            );
            let beside = point.translated(AXIS, 1.0);
            assert_eq!(self.parameter(beside, seed), None);
        }
    }
}

fn ellipse() -> SolvedCurveGeometry {
    SolvedCurveGeometry::Ellipse(EllipseCurve::try_new(ORIGIN, AXIS, MAJOR, 10.0, 2.0).unwrap())
}

fn spline(poles: &[[f64; 2]], knots: Vec<f64>) -> SolvedCurveGeometry {
    let points = poles.iter().map(|&[x, y]| Point3::new(x, y, 0.0)).collect();
    SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(3, knots, NurbsPoles3::Polynomial { points }, false).unwrap(),
    )
}

#[test]
fn a_point_of_the_offset_of_an_ellipse_has_the_parameter_of_its_normal_foot() {
    let outside = OffsetModel::new(ellipse(), -1.0);
    let found = outside.parameter(Point3::new(7.879_446_7, 2.261_383_4, 0.0), 0.0);
    assert!(
        found.is_some_and(|found| (found - 0.7).abs() < 1.0e-6),
        "{found:?}"
    );
    outside.assert_inverts(&[-2.9, -1.4, 0.0, 0.05, 0.7, 1.5, 3.0], 0.0);
    OffsetModel::new(ellipse(), 0.3).assert_inverts(&[-2.0, 0.0, 0.7, 1.5], 0.0);
}

#[test]
fn the_parameter_on_a_closed_offset_is_that_of_the_turn_about_the_seed() {
    let outside = OffsetModel::new(ellipse(), -1.0);
    let turn = std::f64::consts::TAU;
    outside.assert_inverts(&[turn + 0.7, turn - 1.4], turn);
}

#[test]
fn a_point_of_a_circle_offset_past_its_center_has_the_opposite_angle() {
    let circle = CircleCurve::try_new(ORIGIN, AXIS, MAJOR, 2.0).unwrap();
    let model = OffsetModel::new(SolvedCurveGeometry::Circle(circle), 3.0);
    let found = model.parameter(Point3::new(-0.5_f64.cos(), -0.5_f64.sin(), 0.0), 0.0);
    assert!(
        found.is_some_and(|found| (found - 0.5).abs() < 1.0e-6),
        "{found:?}"
    );
    model.assert_inverts(&[-2.5, 0.0, 0.5, 1.2], 0.0);
}

#[test]
fn a_point_of_the_offset_of_an_open_conic_has_the_parameter_of_its_normal_foot() {
    let parabola = ParabolaCurve::try_new(ORIGIN, AXIS, MAJOR, 1.0).unwrap();
    let hyperbola = HyperbolaCurve::try_new(ORIGIN, AXIS, MAJOR, 3.0, 2.0).unwrap();
    for (source, distance) in [
        (SolvedCurveGeometry::Parabola(parabola), 0.5),
        (SolvedCurveGeometry::Hyperbola(hyperbola), 0.4),
    ] {
        for side in [-distance, distance] {
            OffsetModel::new(source.clone(), side)
                .assert_inverts(&[-3.0, -0.4, 0.0, 1.0, 2.5], 0.0);
        }
    }
}

/// The offset of each leg of a hairpin lies beyond the other leg, which is
/// then the nearest place of the source.
#[test]
fn a_point_of_the_offset_of_a_concave_spline_can_lie_beside_another_part_of_it() {
    let hairpin = spline(
        &[
            [0.0, 0.0],
            [0.0, 4.0],
            [0.0, 9.0],
            [0.5, 11.0],
            [1.0, 9.0],
            [1.0, 4.0],
            [1.0, 0.0],
        ],
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0, 4.0, 4.0],
    );
    for distance in [-1.5, 1.5] {
        let model = OffsetModel::new(hairpin.clone(), distance);
        model.assert_inverts(&[0.0, 0.2, 0.5, 3.5, 3.8, 4.0], 2.0);
    }
    let wave = spline(
        &[[0.0, 0.0], [3.0, 8.0], [6.0, -8.0], [9.0, 0.0]],
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    );
    for distance in [-0.5, 0.5] {
        OffsetModel::new(wave.clone(), distance)
            .assert_inverts(&[0.0, 0.1, 0.25, 0.5, 0.8, 1.0], 0.5);
    }
}

#[test]
fn a_point_of_the_offset_of_a_placed_curve_has_the_parameter_of_its_basis() {
    let turned = Transform::affine([
        [0.0, -2.0, 0.0, 5.0],
        [2.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 2.0, 0.0],
    ])
    .unwrap();
    let line = SolvedCurveGeometry::Line(LineCurve::try_new(ORIGIN, MAJOR).unwrap());
    let parabola = ParabolaCurve::try_new(ORIGIN, AXIS, MAJOR, 1.0).unwrap();
    for basis in [line, ellipse(), SolvedCurveGeometry::Parabola(parabola)] {
        let placed = PlacedCurve::try_new(Box::new(basis), turned).unwrap();
        OffsetModel::new(SolvedCurveGeometry::Transformed(placed), 0.5)
            .assert_inverts(&[-1.5, 0.0, 1.0], 0.0);
    }
}
