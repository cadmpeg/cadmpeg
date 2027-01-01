// SPDX-License-Identifier: Apache-2.0
//! Diameter dimensions of hole positions (§5.5).
#![allow(clippy::unwrap_used)]

use super::*;
use crate::test_support::hole_diameters::{
    circle, extrusion_document, hole_position, DiameterDimension, HoleStep,
};
use crate::test_support::Object;
use cadmpeg_ir::design::ops::sketch::{RadialMeasure, SketchRelation};

const FIRST_HOLE: u32 = 200;
const SECOND_HOLE: u32 = 201;
const DIMENSION: u32 = 210;
const CIRCLE: u32 = 202;
const UNUSED_HOLE: u32 = 220;
const BORE_M: f64 = 0.005;
const CURRENT: (usize, usize) = (140, 38);
/// The operand count offsets with their entry lengths.
const FORMS: [(usize, usize); 7] = [
    (144, 38),
    CURRENT,
    (120, 38),
    (112, 38),
    (100, 38),
    (92, 30),
    (88, 22),
];

const DRIVING: DiameterDimension = DiameterDimension {
    kind: 4,
    form: CURRENT,
    driving: true,
    operand: FIRST_HOLE,
    header: BORE_M / 2.0,
    trailing: None,
};

fn members(bores: [f64; 2], dimension: DiameterDimension) -> Vec<Object> {
    vec![
        hole_position(FIRST_HOLE, 0.0, bores[0]),
        hole_position(SECOND_HOLE, 0.02, bores[1]),
        dimension.object(DIMENSION),
    ]
}

fn hole_step(members: Vec<Object>) -> HoleStep {
    HoleStep::new(props(0, BORE_M), members)
}

fn step(dimension: DiameterDimension) -> DecodeResult {
    decode(hole_step(members([BORE_M; 2], dimension)).document())
}

fn charged(result: &DecodeResult, code: &str) -> usize {
    codes(result).iter().filter(|found| *found == code).count()
}

fn unread(result: &DecodeResult) -> usize {
    charged(result, "sketch.relations-unread")
}

fn assert_no_constraint(result: &DecodeResult, positions: usize) {
    assert!(result.ir().design.sketch_constraints.is_empty());
    for code in [
        "sketch.relation-disagrees",
        "sketch.dimension-driving-assumed",
    ] {
        assert_eq!(charged(result, code), 0, "{code}");
    }
    let points = result
        .ir()
        .design
        .sketch_entities
        .iter()
        .filter(|entity| {
            matches!(
                entity.definition.solved_curve(),
                Some(PlanarCurve::Point(_))
            )
        })
        .count();
    assert_eq!(points, positions);
    assert_eq!(result.ir().design.sketch_entities.len(), positions);
}

fn assert_stated(result: &DecodeResult) {
    assert_eq!(unread(result), 0);
    assert_no_constraint(result, 2);
    assert!(near(mm(bore(hole(result)).diameter.as_ref()), 5.0));
}

fn assert_unread(result: &DecodeResult) {
    assert_eq!(unread(result), 1);
    assert_no_constraint(result, 2);
}

#[test]
fn the_bore_of_the_hole_step_states_the_diameter_in_each_record_form() {
    for form in FORMS {
        for kind in [4, 5] {
            for trailing in [None, Some(BORE_M)] {
                assert_stated(&step(DiameterDimension {
                    kind,
                    form,
                    trailing,
                    ..DRIVING
                }));
            }
        }
    }
}

#[test]
fn older_class_names_state_the_same_diameter() {
    for form in [CURRENT, (88, 22)] {
        let dimension = DiameterDimension { form, ..DRIVING };
        let step = HoleStep {
            older: true,
            ..hole_step(members([BORE_M; 2], dimension))
        };
        assert_stated(&decode(step.document()));
    }
}

#[test]
fn a_bore_that_names_a_variable_states_the_diameter() {
    for copy in [None, Some(DIMENSION)] {
        let step = HoleStep {
            variable: Some(BORE_M),
            copy,
            ..hole_step(members([BORE_M; 2], DRIVING))
        };
        let result = decode(step.document());
        assert_eq!(unread(&result), 0);
        assert_no_constraint(&result, 2);
        for code in [
            "parameters.expression-unread",
            "parameters.link-mismatch",
            "sketch.dimension-formula-unread",
        ] {
            assert_eq!(charged(&result, code), 0, "{code}");
        }
        let Some(diameter @ Dimension::Parameter(_)) = &bore(hole(&result)).diameter else {
            panic!("the bore diameter does not name the variable")
        };
        let value = result.ir().dimension_value(diameter).unwrap().unwrap();
        assert!(near(value.get(), 5.0));
    }
}

#[test]
fn a_diameter_that_differs_from_the_bore_stays_unread() {
    for (header, trailing) in [(0.003, None), (0.003, Some(0.006)), (0.0025, Some(0.006))] {
        let result = step(DiameterDimension {
            header,
            trailing,
            ..DRIVING
        });
        assert_unread(&result);
        assert!(near(mm(bore(hole(&result)).diameter.as_ref()), 5.0));
    }
}

#[test]
fn a_driven_diameter_is_stated_only_where_it_agrees() {
    for header in [BORE_M, BORE_M / 2.0] {
        assert_stated(&step(DiameterDimension {
            driving: false,
            header,
            ..DRIVING
        }));
    }
    let result = step(DiameterDimension {
        driving: false,
        header: 0.0031,
        ..DRIVING
    });
    assert_unread(&result);
    assert!(near(mm(bore(hole(&result)).diameter.as_ref()), 5.0));
}

#[test]
fn a_diameter_without_a_hole_step_stays_unread() {
    let result = decode(extrusion_document(members([BORE_M; 2], DRIVING)));
    assert_unread(&result);
}

#[test]
fn a_hole_step_with_another_profile_does_not_state_the_diameter() {
    let dimension = DiameterDimension {
        operand: UNUSED_HOLE,
        ..DRIVING
    };
    let step = HoleStep {
        unused: vec![
            hole_position(UNUSED_HOLE, 0.04, BORE_M),
            dimension.object(DIMENSION),
        ],
        ..hole_step(vec![
            hole_position(FIRST_HOLE, 0.0, BORE_M),
            hole_position(SECOND_HOLE, 0.02, BORE_M),
        ])
    };
    let result = decode(step.document());
    assert_eq!(unread(&result), 1);
    assert_no_constraint(&result, 3);
    assert!(near(mm(bore(hole(&result)).diameter.as_ref()), 5.0));
}

#[test]
fn a_dimension_in_another_profile_names_the_hole_of_the_step() {
    for (step_bore, expected) in [(BORE_M, 0), (0.006, 1)] {
        let step = HoleStep {
            unused: vec![
                hole_position(UNUSED_HOLE, 0.04, 0.008),
                DRIVING.object(DIMENSION),
            ],
            ..HoleStep::new(
                props(0, step_bore),
                vec![hole_position(FIRST_HOLE, 0.0, step_bore)],
            )
        };
        let result = decode(step.document());
        assert_eq!(unread(&result), expected);
        assert_no_constraint(&result, 2);
    }
}

#[test]
fn a_step_without_a_bore_diameter_states_no_dimension() {
    let result = decode(hole_step(members([BORE_M, 0.006], DRIVING)).document());
    assert!(bore(hole(&result)).diameter.is_none());
    assert_unread(&result);
}

#[test]
fn a_hole_position_without_a_bore_diameter_keeps_its_dimension_unread() {
    let result = decode(hole_step(members([0.0; 2], DRIVING)).document());
    assert!(near(mm(bore(hole(&result)).diameter.as_ref()), 5.0));
    assert_unread(&result);
}

#[test]
fn a_circle_in_the_profile_of_a_hole_step_keeps_its_diameter() {
    let dimension = DiameterDimension {
        operand: CIRCLE,
        header: 0.002,
        ..DRIVING
    };
    let step = hole_step(vec![
        hole_position(FIRST_HOLE, 0.0, BORE_M),
        circle(CIRCLE, [0.02, 0.0, 0.002]),
        dimension.object(DIMENSION),
    ]);
    let result = decode(step.document());
    assert_eq!(unread(&result), 0);
    let [constraint] = result.ir().design.sketch_constraints.as_slice() else {
        panic!("expected one constraint")
    };
    let SketchRelation::Radial {
        measure: RadialMeasure::Diameter,
        value,
        ..
    } = &constraint.relation
    else {
        panic!("expected a diameter")
    };
    let value = result.ir().dimension_value(value).unwrap().unwrap();
    assert!(near(value.get(), 4.0));
}
