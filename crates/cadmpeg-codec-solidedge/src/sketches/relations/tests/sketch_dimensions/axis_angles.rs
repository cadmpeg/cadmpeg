// SPDX-License-Identifier: Apache-2.0
//! Angles between one sketch line and an axis of the sketch (§5.5).
#![allow(clippy::unwrap_used)]

use std::f64::consts::{PI, TAU};

use super::*;
use cadmpeg_ir::design::ops::sketch::AngleOperands;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::PrincipalEntity;

/// The operand count offsets with their entry lengths.
const FORMS: [(usize, usize); 6] = [
    (144, 38),
    (124, 38),
    (112, 38),
    (100, 38),
    (92, 30),
    (88, 22),
];
const NEWEST: (usize, usize) = FORMS[0];

const X: u8 = 0x00;
const Y: u8 = 0x04;

const LINE: u32 = 200;
const ARC: u32 = 201;
const DIMENSION: u32 = 300;

/// The ends of a line that runs 12 mm along x and 5 mm along y.
const RISING: [f64; 4] = [0.002, 0.001, 0.014, 0.006];

struct AxisAngle {
    form: (usize, usize),
    orientation: u8,
    operands: Vec<u32>,
    reference: u32,
    driving: bool,
    value: f64,
}

impl AxisAngle {
    fn new(form: (usize, usize), orientation: u8, value: f64) -> Self {
        Self {
            form,
            orientation,
            operands: vec![LINE],
            reference: 0,
            driving: true,
            value,
        }
    }

    fn body(&self) -> Vec<u8> {
        let (base, width) = self.form;
        let mut body = vec![0_u8; 466 - 8];
        body[0] = 3;
        body[11 - 8] = self.orientation;
        body[15 - 8] = u8::from(self.driving);
        put_u32(&mut body, base, u32::try_from(self.operands.len()).unwrap());
        for (index, &entity) in self.operands.iter().enumerate() {
            put_u32(&mut body, base + 4 + index * width, entity);
        }
        let end = base + 4 + self.operands.len() * width;
        put_u32(&mut body, end + 8, self.reference);
        put_f64(&mut body, end + 16, self.value);
        body
    }

    fn decode(&self, [x0, y0, x1, y1]: [f64; 4], names: Option<Vec<u8>>) -> DecodeResult {
        let mut objects = vec![
            (LINE, "CLSID_JLine2d", line_body(x0, y0, x1, y1)),
            (
                ARC,
                "CLSID_JArc2d",
                arc_body(0.04, 0.04, 0.006, 1, 0.0, FRAC_PI_2),
            ),
            (DIMENSION, "CLSID_JDim", self.body()),
        ];
        objects.extend(names.map(|names| (400, "Name Manager object", names)));
        decode(build_doc(&[LINE, ARC, DIMENSION], objects))
    }
}

/// The direction of the line `[x0, y0, x1, y1]`, counterclockwise from the axis.
fn direction([x0, y0, x1, y1]: [f64; 4], orientation: u8) -> f64 {
    let from_x = (y1 - y0).atan2(x1 - x0);
    let from_axis = if orientation & Y == 0 {
        from_x
    } else {
        from_x - FRAC_PI_2
    };
    from_axis.rem_euclid(TAU)
}

fn sectors(h: f64) -> [f64; 4] {
    [h, TAU - h, PI - h, PI + h].map(|value| value.rem_euclid(TAU))
}

fn assert_angle(result: &DecodeResult, orientation: u8, value: f64) {
    assert!(!charges(result, SolidEdgeLossCode::SketchRelationsUnread));
    assert!(!charges(result, SolidEdgeLossCode::SketchRelationDisagrees));
    assert_eq!(result.ir().design.sketch_constraints.len(), 1);
    let SketchRelation::Angle {
        between: AngleOperands::Between([Operand::Frame(axis), Operand::Entity(line)]),
        sector: None,
        value: stated,
    } = &result.ir().design.sketch_constraints[0].relation
    else {
        panic!("the dimension is not an angle from an axis to a line")
    };
    let expected = if orientation & Y == 0 {
        PrincipalEntity::XAxis
    } else {
        PrincipalEntity::YAxis
    };
    assert_eq!(*axis, expected);
    assert!(line.as_str().ends_with(&format!("#{LINE}")));
    let stated = result.ir().dimension_value(stated).unwrap().unwrap().get();
    assert!((stated - value).abs() < 1e-9);
    assert_checks(result);
}

fn assert_refused(result: &DecodeResult, code: SolidEdgeLossCode) {
    let other = if code == SolidEdgeLossCode::SketchRelationsUnread {
        SolidEdgeLossCode::SketchRelationDisagrees
    } else {
        SolidEdgeLossCode::SketchRelationsUnread
    };
    assert!(charges(result, code));
    assert!(!charges(result, other));
    assert!(result.ir().design.sketch_constraints.is_empty());
    assert_eq!(result.ir().design.sketch_entities.len(), 2);
}

#[test]
fn each_record_form_measures_from_the_axis_of_its_bit() {
    for form in FORMS {
        for orientation in [X, Y] {
            let value = direction(RISING, orientation);
            let result = AxisAngle::new(form, orientation, value).decode(RISING, None);
            assert_angle(&result, orientation, value);
            assert_eq!(
                charges(&result, SolidEdgeLossCode::SketchDimensionDrivingAssumed),
                matches!(form.0, 92 | 88)
            );
        }
    }
}

#[test]
fn each_sector_reads_for_both_directions_of_the_line() {
    let [x0, y0, x1, y1] = RISING;
    for line in [RISING, [x1, y1, x0, y0]] {
        for axis in [X, Y] {
            for value in sectors(direction(line, axis)) {
                for other_bits in [0x00, 0x08, 0x10, 0x20, 0x38] {
                    let orientation = axis | other_bits;
                    let result = AxisAngle::new(NEWEST, orientation, value).decode(line, None);
                    assert_angle(&result, orientation, value);
                }
            }
        }
    }
}

#[test]
fn a_value_of_the_other_axis_disagrees() {
    for form in FORMS {
        for (orientation, other) in [(X, Y), (Y, X)] {
            for value in sectors(direction(RISING, other)) {
                let result = AxisAngle::new(form, orientation, value).decode(RISING, None);
                assert_refused(&result, SolidEdgeLossCode::SketchRelationDisagrees);
            }
        }
    }
}

#[test]
fn a_reference_word_keeps_the_angle_unread() {
    for form in FORMS {
        for reference in [LINE, ARC, 7] {
            let dimension = AxisAngle {
                reference,
                ..AxisAngle::new(form, X, direction(RISING, X))
            };
            let result = dimension.decode(RISING, None);
            assert_refused(&result, SolidEdgeLossCode::SketchRelationsUnread);
        }
    }
}

#[test]
fn a_form_without_a_known_axis_bit_keeps_the_angle_unread() {
    for base in [140, 136, 120, 104] {
        let dimension = AxisAngle::new((base, 38), X, direction(RISING, X));
        let result = dimension.decode(RISING, None);
        assert_refused(&result, SolidEdgeLossCode::SketchRelationsUnread);
    }
}

#[test]
fn an_arc_or_a_third_operand_keeps_the_angle_unread() {
    for operands in [vec![ARC], vec![LINE, ARC, LINE]] {
        let dimension = AxisAngle {
            operands,
            ..AxisAngle::new(NEWEST, X, direction(RISING, X))
        };
        let result = dimension.decode(RISING, None);
        assert_refused(&result, SolidEdgeLossCode::SketchRelationsUnread);
    }
}

#[test]
fn a_value_outside_a_turn_stays_unread() {
    let h = direction(RISING, X);
    // A line on the axis has the sectors zero and a full turn.
    let flat = [0.002, 0.0, 0.014, 0.0];
    for (line, value) in [(RISING, -h), (RISING, h + TAU), (flat, 0.0), (flat, TAU)] {
        let result = AxisAngle::new(NEWEST, X, value).decode(line, None);
        assert_refused(&result, SolidEdgeLossCode::SketchRelationsUnread);
    }
}

#[test]
fn a_driven_angle_has_a_driven_parameter() {
    for driving in [true, false] {
        let value = direction(RISING, Y);
        let dimension = AxisAngle {
            driving,
            ..AxisAngle::new(NEWEST, Y, value)
        };
        let result = dimension.decode(RISING, None);
        assert_angle(&result, Y, value);
        let design = &result.ir().design;
        assert!(matches!(
            design.sketch_constraints[0]
                .native_options
                .get("solidedge:dimension-driven"),
            Some(NativeOption::Bool(Dimension::Literal(driven))) if *driven != driving
        ));
        let driven = design
            .parameters
            .iter()
            .any(|parameter| matches!(parameter.definition, ParameterDefinition::Driven));
        assert_eq!(driven, !driving);
    }
}

#[test]
fn an_angle_to_an_axis_binds_to_its_named_parameter() {
    let value = direction(RISING, X);
    let names = sketch_names(&[(DIMENSION, "slope")]);
    let result = AxisAngle::new(NEWEST, X, value).decode(RISING, Some(names));
    assert_angle(&result, X, value);
    let design = &result.ir().design;
    let parameter = design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "slope")
        })
        .unwrap();
    assert_eq!(parameter.kind, Some(ValueKind::Quantity(Quantity::ANGLE)));
    assert!(matches!(
        &design.sketch_constraints[0].relation,
        SketchRelation::Angle { value: Dimension::Parameter(id), .. } if id == &parameter.id
    ));
}
