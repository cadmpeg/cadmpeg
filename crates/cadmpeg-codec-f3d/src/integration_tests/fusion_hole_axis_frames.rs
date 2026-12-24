// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a Hole and a work axis at points of another
//! component. The component of the feature is the root or has a quarter turn
//! about X, and that of the points has a quarter turn about Y.

use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, InputReference, Relation,
};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::CadIr;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{sole_operation, wire};

const EPS_FRAME_TEST_MM: f64 = 1.0e-9;

/// Fusion: the Hole is at (20, 9, 11) mm of its component and travels along
/// (-1, 0, 0).
#[test]
fn a_hole_at_a_sketch_point_of_another_component_drills_into_its_own_body() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/hole_point_sibling_component.f3d"
    ));
    let losses = &result.report().losses;
    let ir = wire(result.ir());
    let direction = &sole_operation(&ir, "hole", losses)["direction"]["resolved"];
    for (key, expected) in [("x", -1.0), ("y", 0.0), ("z", 0.0)] {
        let value = direction[key].as_f64().expect(key);
        assert!((value - expected).abs() < 1.0e-12, "{direction}");
    }
    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    let points = native
        .design_parameter_scopes
        .iter()
        .find_map(|scope| scope.hole_construction()?.entry_points())
        .expect("the entry points of the hole");
    let [point] = points.as_slice() else {
        panic!("one entry point: {points:?}")
    };
    for (value, expected) in point.map(FiniteReal::get).into_iter().zip([2.0, 0.9, 1.1]) {
        assert!((value - expected).abs() < 1.0e-9, "{point:?}");
    }
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::FeatureDirectionFrameAssumed.kind()));
}

fn witness(input: &ConstructionInput) -> Point3 {
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("a selection")
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("a named pick")
    };
    let [pick] = picks.as_slice() else {
        panic!("one pick")
    };
    let point = pick.witness.as_ref().and_then(|witness| witness.point);
    point.expect("the stored point").get()
}

/// The one work axis of `ir`.
fn sole_axis(ir: &CadIr) -> &Construction<kinds::Axis> {
    let mut axes = ir.design.features.iter().filter_map(|feature| {
        let FeatureOperation::Datum(datum) = &feature.definition.operation else {
            return None;
        };
        match &datum.element {
            DatumElement::Axis(axis) => Some(axis),
            _ => None,
        }
    });
    let axis = axes.next().expect("a work axis");
    assert!(axes.next().is_none(), "one work axis");
    axis
}

/// The locator of the root component has the identity flag. Fusion: the axis
/// has its origin at (107, 5, -3) mm and runs along (1, 0, 0) of the root.
#[test]
fn an_axis_of_the_root_component_follows_an_edge_of_a_turned_component() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/work_axis_root_component.f3d"
    ));
    let line = sole_axis(result.ir()).resolved.as_ref().expect("the line");
    let origin = Point3::new(107.0, 5.0, -3.0);
    assert!(line.origin.get().distance(origin) < EPS_FRAME_TEST_MM);
    let turn = Vector3::from(line.direction) - Vector3::new(1.0, 0.0, 0.0);
    assert!(turn.norm() < 1.0e-12, "{turn:?}");
    let losses = &result.report().losses;
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::FeatureDirectionFrameAssumed.kind()));
}

/// Fusion: the axis goes from (57, -3, -5) to (71, -13, -17) mm of its
/// component.
#[test]
fn a_two_point_axis_holds_both_vertices_of_another_component() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/work_axis_points_sibling_component.f3d"
    ));
    let axis = sole_axis(result.ir());
    let line = axis.resolved.as_ref().expect("the line");
    let points = [
        Point3::new(57.0, -3.0, -5.0),
        Point3::new(71.0, -13.0, -17.0),
    ];
    assert!(line.origin.get().distance(points[0]) < EPS_FRAME_TEST_MM);
    let along = points[1].vector_from(points[0]);
    let turn = Vector3::from(line.direction).cross(along).norm();
    assert!(turn < EPS_FRAME_TEST_MM);
    assert_eq!(axis.inputs.len(), 2);
    for (input, expected) in axis.inputs.iter().zip(points) {
        let relation = input.role.as_ref().map(|role| &role.relation);
        assert_eq!(relation, Some(&Relation::Coincident));
        assert!(witness(input).distance(expected) < EPS_FRAME_TEST_MM);
    }
    for code in [
        F3dLossCode::FeatureWorkAxisTwoPointConflictSolvedAssumed,
        F3dLossCode::FeatureDirectionFrameAssumed,
    ] {
        let losses = &result.report().losses;
        assert!(losses.iter().all(|loss| loss.code != code.kind()));
    }
}
