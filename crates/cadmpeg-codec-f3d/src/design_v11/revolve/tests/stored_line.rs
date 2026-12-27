// SPDX-License-Identifier: Apache-2.0
//! Axes whose selection identifies no line, and axes along a work axis.

use cadmpeg_f3d_native::bytes::reference_fields::ReadField;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::feature::work_axes::{
    DesignWorkAxisCandidate, DesignWorkAxisConstruction,
};
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchEntity, SketchPlane};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{FiniteReal, PositiveAngle};
use cadmpeg_ir::units::FinitePoint2;

use super::operand_places::of_root_sketch;
use super::*;
use crate::design_v11::body::tests::scope_at;
use crate::test_support::origin_types::{axis_row, component_row, origin_design_types};

const CODE: F3dLossCode = F3dLossCode::FeatureRevolveAxisStoredLineAssumed;

fn line_id(index: usize) -> SketchEntityId {
    SketchEntityId::mint(format!("f3d:model:sketch-entity#line{index}")).unwrap()
}

/// A Revolve about the stored line `x = 10` that parallels z, in a Sketch of the
/// xz plane with a line along each of `lines`.
fn about_stored_line(lines: &[[(f64, f64); 2]]) -> Stated {
    turned_about_stored_line(1.2, lines)
}

fn turned_about_stored_line(angle: f64, lines: &[[(f64, f64); 2]]) -> Stated {
    let mut document = of_root_sketch(10.0);
    let scope = &mut document.records.design_parameter_scopes[0];
    scope.operand_places.clear();
    let DesignScopePayloadMut::Revolve(slot) = scope.payload_mut() else {
        panic!("a Revolve scope")
    };
    slot.as_mut().unwrap().travel = DesignRevolveTravel::Angle(PositiveAngle::new(angle).unwrap());
    let selected = scope.swept_selection.as_mut().unwrap();
    selected.axis = Some(AxisValue {
        origin: FinitePoint3::new(Point3::new(10.0, 0.0, 3.0)).unwrap(),
        direction: UnitVector3::Z_AXIS,
    });
    selected.axis_stored = true;
    let sketch = &mut document.sketches.records[0];
    let id = sketch.id.clone();
    sketch.plane = SketchPlane::Placed(Box::new(Construction::new(
        Vec::new(),
        Some(FrameValue {
            origin: FinitePoint3::ZERO,
            x_axis: UnitVector3::X_AXIS,
            y_axis: UnitVector3::Z_AXIS,
            z_axis: UnitVector3::new(Vector3::new(0.0, -1.0, 0.0)).unwrap(),
        }),
    )));
    let place = |(u, v)| FinitePoint2::new(Point2::new(u, v)).unwrap();
    document.sketches.entities = lines
        .iter()
        .enumerate()
        .map(|(index, [start, end])| {
            SketchEntity::new(
                line_id(index),
                id.clone(),
                EntityDefinition::Free(PlanarCurve::Line {
                    start: place(*start),
                    end: place(*end),
                }),
            )
        })
        .collect();
    document.stated()
}

fn target(stated: &Stated) -> &PickTarget {
    let line = &revolve(stated).axis.as_ref().unwrap().inputs[0];
    assert_eq!(names(reference(line)), [111]);
    &picks(reference(line))[0].target
}

#[test]
fn a_stored_axis_line_is_charged_and_names_the_only_line_of_the_sketch_on_it() {
    let beside = [(20.0, 0.0), (20.0, 5.0)];
    let up = [(10.0, 0.0), (10.0, 5.0)];
    let down = [(10.0, 9.0), (10.0, 6.0)];
    let named = about_stored_line(&[beside, up]);
    assert_eq!(*target(&named), PickTarget::SketchEntity(line_id(1)));
    assert!(noted_with(
        &named,
        CODE,
        "names the only line of the Sketch"
    ));
    assert_eq!(
        revolve(&named).axis.as_ref().unwrap().inputs[0].reversed,
        None
    );
    let resolved = revolve(&named).axis.as_ref().unwrap().resolved.as_ref();
    let resolved = json::to_value(resolved.unwrap()).unwrap();
    assert!(named.inexact().contains(&(resolved, Exactness::Inferred)));

    for angle in [1.2, std::f64::consts::TAU] {
        let against = turned_about_stored_line(angle, &[down]);
        let input = &revolve(&against).axis.as_ref().unwrap().inputs[0];
        assert_eq!(input.reversed, Some(true));
        let reversed = (cadmpeg_core::json!(true), Exactness::Inferred);
        assert!(against.inexact().contains(&reversed));
    }

    for lines in [vec![beside], vec![up, down]] {
        let native = about_stored_line(&lines);
        assert!(matches!(
            target(&native),
            PickTarget::Native {
                within: Some(NativeOwner::Sketch(_))
            }
        ));
        assert!(native.noted(CODE));
        assert!(!noted_with(&native, CODE, "names the only line"));
    }
}

#[test]
fn an_axis_selection_names_the_work_axis_that_its_identity_references() {
    let real = |value| ReadField::Value(FiniteReal::new(value).unwrap());
    for (z, reversed) in [(2.0, None), (-2.0, Some(true))] {
        let mut work_axis = scope_at(DesignFeatureKind::WorkAxis, 459);
        let DesignScopePayloadMut::WorkAxis(slot) = work_axis.payload_mut() else {
            panic!("a work axis scope")
        };
        *slot = Some(DesignWorkAxisConstruction {
            candidates: vec![DesignWorkAxisCandidate {
                origin: [0.0; 3].map(real),
                displacement: [0.0, 0.0, z].map(real),
                ..DesignWorkAxisCandidate::default()
            }],
            ..DesignWorkAxisConstruction::default()
        });
        let named = datum(&work_axis);
        let mut document = Document::new([revolution(&turn()), work_axis])
            .groups(groups())
            .entities([entity(111, 458, None)]);
        let meta_stream = "f3d:Design/MetaStream.dat";
        document.records.design_types = origin_design_types(meta_stream, 40);
        document
            .records
            .design_types
            .extend([component_row(meta_stream, [1]), axis_row(meta_stream, 458)]);
        for elsewhere in [false, true] {
            let scope = &mut document.records.design_parameter_scopes[0];
            scope.swept_selection.as_mut().unwrap().axis_stored = elsewhere;
            let stated = document.stated();
            assert_eq!(*target(&stated), named);
            let line = revolve(&stated).axis.as_ref().unwrap();
            assert_eq!(line.inputs[0].reversed, reversed);
            assert_eq!(stated.noted(CODE), elsewhere);
            assert_eq!(
                noted_with(&stated, CODE, "does not state the line"),
                elsewhere
            );
        }
    }
}
