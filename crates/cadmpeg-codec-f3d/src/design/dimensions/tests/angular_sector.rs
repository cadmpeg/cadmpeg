// SPDX-License-Identifier: Apache-2.0
//! The sector of the angle that an angular annotation frame measures.

use std::collections::HashMap;

use super::frame_fixtures::{
    annotation_frame, class_tag, companion, owner, placement, OWNER, PARAMETER, SKETCH_ENTITY,
    STREAM,
};
use super::{project_dimension_constraints, sketch_entity};
use crate::design::dimensions::{
    angles_of_assumed_quadrant, angles_without_sector, angular_frame_sweep,
    annotation_angle_definition, DimensionConstraintInputs, ANGLE_KIND,
};
use crate::design::sketches::{
    AngleSweep, SketchConstraintDefinition, SketchEntity, SketchGeometry,
};
use crate::record_ids::{neutral_parameter_id, neutral_sketch_id};
use crate::test_support::sketch_curve_identity;
use cadmpeg_f3d_native::records::identity::{Located, RecordedValue};
use cadmpeg_f3d_native::records::parameters::{
    DesignCompanionPayload, DesignParameter, DesignParameterDiscriminator, DesignParameterDraft,
    DesignParameterSource,
};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::Point2;

const TOLERANCE: f64 = 1.0e-5;
const SIXTY_DEGREES: f64 = std::f64::consts::FRAC_PI_3;
const SUPPLEMENT: f64 = 2.0 * std::f64::consts::FRAC_PI_3;

/// A line of 10 mm from the origin in the direction `angle`.
fn line(angle: f64) -> SketchGeometry {
    SketchGeometry::line(
        Point2::new(0.0, 0.0),
        Point2::new(10.0 * angle.cos(), 10.0 * angle.sin()),
    )
    .unwrap()
}

/// The measurement of an angular frame whose lines store the positions
/// `[P0, P1, P2, P3]` in centimetres.
fn measurement(value: f64, quadrant: u32, positions: [[f64; 2]; 4]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&value.to_le_bytes());
    bytes.extend_from_slice(&quadrant.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&quadrant.to_le_bytes());
    for [u, v] in positions {
        for coordinate in [u, v, 0.0] {
            bytes.extend_from_slice(&coordinate.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&[0; 32]);
    bytes
}

/// The end and the start of [`line`] in centimetres.
fn end_first(angle: f64) -> [[f64; 2]; 2] {
    [[angle.cos(), angle.sin()], [0.0, 0.0]]
}

fn positions(first: [[f64; 2]; 2], second: [[f64; 2]; 2]) -> [[f64; 2]; 4] {
    [first[0], first[1], second[0], second[1]]
}

fn reversed([a, b]: [[f64; 2]; 2]) -> [[f64; 2]; 2] {
    [b, a]
}

fn sweep(value: f64, quadrant: u32, stored: [[f64; 2]; 4]) -> Option<AngleSweep> {
    angular_frame_sweep(
        &measurement(value, quadrant, stored),
        [&line(0.0), &line(SIXTY_DEGREES)],
        value,
        TOLERANCE,
    )
}

#[test]
fn each_quadrant_names_one_sector_of_two_crossing_lines() {
    let stored = positions(end_first(0.0), end_first(SIXTY_DEGREES));
    let same = Some(AngleSweep {
        second_reversed: false,
        clockwise: false,
    });
    let opposed = Some(AngleSweep {
        second_reversed: true,
        clockwise: true,
    });
    assert_eq!(sweep(SIXTY_DEGREES, 0, stored), same);
    assert_eq!(sweep(SUPPLEMENT, 1, stored), opposed);
    assert_eq!(sweep(SIXTY_DEGREES, 2, stored), same);
    assert_eq!(sweep(SUPPLEMENT, 3, stored), opposed);
}

#[test]
fn a_line_that_stores_its_start_first_reverses_its_ray() {
    let (first, second) = (end_first(0.0), end_first(SIXTY_DEGREES));
    let both = positions(reversed(first), reversed(second));
    let one = positions(first, reversed(second));
    assert_eq!(
        sweep(SIXTY_DEGREES, 0, both),
        Some(AngleSweep {
            second_reversed: false,
            clockwise: false,
        })
    );
    assert_eq!(
        sweep(SUPPLEMENT, 0, one),
        Some(AngleSweep {
            second_reversed: true,
            clockwise: true,
        })
    );
    assert_eq!(sweep(SIXTY_DEGREES, 0, one), None);
}

#[test]
fn a_frame_that_disagrees_with_its_lines_names_no_sector() {
    let stored = positions(end_first(0.0), end_first(SIXTY_DEGREES));
    assert_eq!(sweep(SUPPLEMENT, 0, stored), None);
    assert_eq!(sweep(SIXTY_DEGREES, 4, stored), None);
    let exchanged = positions(end_first(SIXTY_DEGREES), end_first(0.0));
    assert_eq!(sweep(SIXTY_DEGREES, 0, exchanged), None);
    let coincident = positions([[1.0, 0.0]; 2], end_first(SIXTY_DEGREES));
    assert_eq!(sweep(SIXTY_DEGREES, 0, coincident), None);
    assert_eq!(
        angular_frame_sweep(
            &measurement(0.0, 0, positions(end_first(0.0), end_first(0.0))),
            [&line(0.0), &line(0.0)],
            0.0,
            TOLERANCE,
        ),
        None
    );
    let short = measurement(SIXTY_DEGREES, 0, stored);
    assert_eq!(
        angular_frame_sweep(
            &short[..90],
            [&line(0.0), &line(SIXTY_DEGREES)],
            SIXTY_DEGREES,
            TOLERANCE,
        ),
        None
    );
}

#[test]
fn an_angular_frame_states_its_lines_in_semantic_order() {
    let horizontal = sketch_entity("generated:test:line#horizontal", line(0.0));
    let sloped = sketch_entity("generated:test:line#sloped", line(SIXTY_DEGREES));
    let projected = HashMap::from([((STREAM, 40), &horizontal), ((STREAM, 41), &sloped)]);
    let parameter = |source_kind: &str| {
        crate::design::decode::parameters::parse_design_parameter_record(
            &crate::design::test_support::parameter_record(
                Some(21),
                "60 deg",
                source_kind,
                Some("deg"),
                "d1",
                SIXTY_DEGREES,
            ),
        )
        .expect("angular parameter")
    };
    let parameter_id = cadmpeg_ir::design::ids::ParameterId::mint("generated:test:parameter#0")
        .expect("identity grammar");
    let state = |source_kind: &str, mask: u64| {
        let mut bytes = measurement(
            SIXTY_DEGREES,
            0,
            positions(end_first(SIXTY_DEGREES), end_first(0.0)),
        );
        bytes.extend_from_slice(&mask.to_le_bytes());
        annotation_angle_definition(
            &annotation_frame(bytes, [40, 41], [41, 40]),
            STREAM,
            &projected,
            super::driving(&parameter(source_kind), &parameter_id),
            TOLERANCE,
        )
    };
    assert_eq!(
        state("Angular Dimension-2", ANGLE_KIND),
        Some(SketchConstraintDefinition::Angle {
            first: sloped.id().clone(),
            second: horizontal.id().clone(),
            sweep: Some(AngleSweep {
                second_reversed: false,
                clockwise: true,
            }),
            parameter: parameter_id.clone(),
        })
    );
    assert_eq!(state("Angular Dimension-2", 0x4000), None);
    assert_eq!(state("Linear Dimension-2", ANGLE_KIND), None);
}

/// An angle dimension `d1` of `value` radians.
fn angle_parameter(value: f64) -> DesignParameter {
    DesignParameter::try_from(DesignParameterDraft {
        id: format!("{STREAM}:design-parameter#{PARAMETER}"),
        byte_offset: 0,
        class_tag: class_tag("305"),
        record_index: PARAMETER,
        source_ordinal: 1,
        source: DesignParameterSource::new(
            "Angular Dimension-2".into(),
            Some(OWNER),
            Some(Located {
                value: DesignParameterDiscriminator::Code0,
                offset: 22,
            }),
        )
        .unwrap(),
        expression: "value".into(),
        expression_offset: 40,
        source_kind_offset: 60,
        unit: Some(RecordedValue {
            value: "deg".into(),
            offset: 70,
        }),
        name: "d1".into(),
        name_offset: 80,
        evaluated_value: value,
        evaluated_value_offset: 90,
    })
    .unwrap()
}

/// The sweep of the one angle between the lines at `0` and `angle` whose
/// frame stores `value`, `quadrant`, and the end of each line first, and
/// whether the angle counts as one without a sector and as one of an assumed
/// quadrant.
fn projected_sweep(angle: f64, value: f64, quadrant: u32) -> (Option<AngleSweep>, [bool; 2]) {
    const LINES: [u32; 2] = [40, 41];

    let placement = placement();
    let sketch = neutral_sketch_id(&placement);
    let curves = LINES.map(|record_index| {
        sketch_curve_identity(
            format!("{STREAM}:sketch-curve#{record_index}"),
            record_index,
            SKETCH_ENTITY,
            "262",
            u64::from(record_index),
            0,
        )
    });
    let entities = [line(0.0), line(angle)]
        .into_iter()
        .zip(&curves)
        .map(|(geometry, curve)| {
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:id#curve-{}", curve.record_index))
                    .unwrap(),
                sketch.clone(),
                geometry,
            )
            .with_native_ref(Some(curve.id.clone()))
        })
        .collect::<Vec<_>>();
    let mut bytes = measurement(value, quadrant, positions(end_first(0.0), end_first(angle)));
    bytes.extend_from_slice(&ANGLE_KIND.to_le_bytes());
    let parameters = [angle_parameter(value)];
    let inputs = DimensionConstraintInputs {
        placements: &[placement],
        parameters: &parameters,
        owners: &[owner(value)],
        pairs: &[],
        groups: &[],
        annotation_frames: &[annotation_frame(bytes, LINES, LINES)],
        null_pairs: &[],
        companions: &[companion().bound(DesignCompanionPayload::new(58, 0, Vec::new()))],
        recipe_records: &[],
        points: &[],
        curves: &curves,
        entities: &entities,
    };
    let constraints = project_dimension_constraints(&inputs, &[]);
    let [constraint] = constraints.as_slice() else {
        panic!("one constraint: {constraints:#?}");
    };
    let SketchConstraintDefinition::Angle { sweep, .. } = &constraint.definition else {
        panic!("an angle: {constraint:#?}");
    };
    let counted = [
        angles_without_sector(&inputs, &constraints),
        angles_of_assumed_quadrant(&inputs, &constraints),
    ]
    .map(|counted| {
        if !counted.is_empty() {
            assert!(counted.iter().eq([&neutral_parameter_id(&parameters[0])]));
        }
        !counted.is_empty()
    });
    (*sweep, counted)
}

#[test]
fn an_angle_whose_frame_gives_no_sector_is_counted() {
    let stated = Some(AngleSweep {
        second_reversed: false,
        clockwise: false,
    });
    assert_eq!(
        projected_sweep(SIXTY_DEGREES, SIXTY_DEGREES, 0),
        (stated, [false, false])
    );
    assert_eq!(
        projected_sweep(SIXTY_DEGREES, SIXTY_DEGREES, 1),
        (None, [true, false])
    );
}

#[test]
fn an_angle_of_parallel_lines_has_no_sector_to_count() {
    assert_eq!(projected_sweep(0.0, 0.0, 0), (None, [false, false]));
}

#[test]
fn a_sector_of_the_unobserved_quadrant_is_counted_as_assumed() {
    let supplement = Some(AngleSweep {
        second_reversed: true,
        clockwise: true,
    });
    assert_eq!(
        projected_sweep(SIXTY_DEGREES, SUPPLEMENT, 3),
        (supplement, [false, true])
    );
    assert_eq!(
        projected_sweep(SIXTY_DEGREES, SUPPLEMENT, 1),
        (supplement, [false, false])
    );
    assert_eq!(
        projected_sweep(SIXTY_DEGREES, SIXTY_DEGREES, 3),
        (None, [true, false])
    );
}

/// A frame outside the payloads counts only for the angle that it states.
#[test]
fn an_angle_that_a_frame_outside_the_payloads_does_not_state_is_not_counted() {
    let parameters = [angle_parameter(SIXTY_DEGREES)];
    let parameter = neutral_parameter_id(&parameters[0]);
    let ends = positions(end_first(0.0), end_first(SIXTY_DEGREES));
    let mut bytes = measurement(SIXTY_DEGREES, 3, ends);
    bytes.extend_from_slice(&ANGLE_KIND.to_le_bytes());
    let mut frame = crate::design::test_support::typed_annotation_of(STREAM, bytes);
    let id = |of: &str| SketchEntityId::mint(format!("synthetic:test:id#{of}")).unwrap();
    for (held, native_ref, counted) in [
        (true, "companion", true),
        (false, "companion", false),
        (false, frame.id.clone().as_str(), true),
    ] {
        frame.companion_record_index = held.then_some(frame.governing_companion_record_index);
        let inputs = DimensionConstraintInputs {
            placements: &[],
            parameters: &parameters,
            owners: &[owner(SIXTY_DEGREES)],
            pairs: &[],
            groups: &[],
            annotation_frames: std::slice::from_ref(&frame),
            null_pairs: &[],
            companions: &[],
            recipe_records: &[],
            points: &[],
            curves: &[],
            entities: &[],
        };
        let angle = |sweep| crate::design::sketches::SketchConstraint {
            id: cadmpeg_ir::design::ids::SketchConstraintId::mint("synthetic:test:id#angle")
                .unwrap(),
            sketch: neutral_sketch_id(&placement()),
            definition: SketchConstraintDefinition::Angle {
                first: id("first"),
                second: id("second"),
                sweep,
                parameter: parameter.clone(),
            },
            driving: None,
            native_ref: Some(native_ref.to_owned()),
        };
        let swept = angle(Some(AngleSweep {
            second_reversed: false,
            clockwise: false,
        }));
        let expected = counted.then_some(parameter.clone()).into_iter().collect();
        assert_eq!(angles_without_sector(&inputs, &[angle(None)]), expected);
        assert_eq!(angles_of_assumed_quadrant(&inputs, &[swept]), expected);
    }
}
