// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::test_support::sheet_metal::Fixture;

fn projected(fixture: &Fixture) -> Result<PlateOperands, PlateRefusal> {
    plate(
        &fixture.plate,
        Some(&fixture.style),
        |reference| fixture.property(reference),
        Fixture::length,
        Fixture::direction,
        cadmpeg_ir::scalar::UnitVector3::Z_AXIS,
        cadmpeg_ir::scalar::UnitVector3::X_AXIS,
    )
}

#[test]
fn a_false_boolean_admits_another_relief_form_but_no_other_transition_form() {
    for (control, form) in [(29, 31), (35, 32)] {
        let mut fixture = Fixture::new();
        fixture.edit(control, |kind| {
            if let PmDcFeaturePropertyKind::Boolean { value, .. } = kind {
                *value = false;
            }
        });
        fixture.edit(form, |kind| {
            if let PmDcFeaturePropertyKind::SheetMetal {
                definition: SheetMetalProperty::Enumeration { value, .. },
            } = kind
            {
                *value += 1;
            }
        });
        assert_eq!(projected(&fixture).is_ok(), form == 31);
    }
}

#[test]
fn the_unstated_bend_control_belongs_to_save_version_twenty() {
    let unstated = |fixture: &mut Fixture| {
        fixture.edit(44, |kind| {
            if let PmDcFeaturePropertyKind::SheetMetal {
                definition: SheetMetalProperty::BendControl { value, state },
            } = kind
            {
                *value = 0;
                *state = None;
            }
        });
    };
    let mut fixture = Fixture::new();
    unstated(&mut fixture);
    assert!(!bend(&fixture.plate, &fixture.bend, |r| fixture.property(r)));
    let slots = fixture
        .bend
        .properties
        .references()
        .iter()
        .map(|r| r.index())
        .collect::<Vec<_>>();
    fixture.bend = crate::test_support::sheet_metal::feature_in_version(200, &slots, 20);
    assert!(bend(&fixture.plate, &fixture.bend, |r| fixture.property(r)));
}

#[test]
fn off_axis_first_directions_refuse_an_orthogonal_attachment_frame() {
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::scalar::UnitVector3;
    let fixture = Fixture::new();
    let first = UnitVector3::normalized(Vector3::new(3.0, 4.0, 0.0)).expect("first");
    let second = UnitVector3::normalized(Vector3::new(-4.0, 3.0, 0.0)).expect("second");
    for first in [first, first.reversed()] {
        for second in [second, second.reversed()] {
            let result = plate(
                &fixture.plate,
                Some(&fixture.style),
                |r| fixture.property(r),
                Fixture::length,
                |r| match r.index() {
                    2 => Some(first.reversed()),
                    33 => Some(first),
                    34 => Some(second),
                    _ => Fixture::direction(r),
                },
                UnitVector3::Z_AXIS,
                UnitVector3::X_AXIS,
            );
            assert_eq!(
                result.expect_err("off-axis attachment"),
                PlateRefusal::FirstDirection
            );
        }
    }
}

fn plate_with_directions(
    fixture: &Fixture,
    plate_slot: cadmpeg_ir::scalar::UnitVector3,
    first: cadmpeg_ir::scalar::UnitVector3,
    second: Option<cadmpeg_ir::scalar::UnitVector3>,
) -> Result<PlateOperands, PlateRefusal> {
    plate(
        &fixture.plate,
        Some(&fixture.style),
        |r| fixture.property(r),
        Fixture::length,
        |r| match r.index() {
            2 => Some(plate_slot),
            33 => Some(first),
            34 => second,
            _ => Fixture::direction(r),
        },
        cadmpeg_ir::scalar::UnitVector3::Z_AXIS,
        cadmpeg_ir::scalar::UnitVector3::X_AXIS,
    )
}

#[test]
fn an_oblique_second_direction_with_a_positive_v_component_keeps_the_forward_side() {
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::scalar::UnitVector3;
    let fixture = Fixture::new();
    let run = |first: UnitVector3, second: Vector3| {
        plate_with_directions(
            &fixture,
            first.reversed(),
            first,
            UnitVector3::normalized(second),
        )
    };
    let x = UnitVector3::X_AXIS;
    let (sin, cos) = (60.0_f64.to_radians().sin(), 60.0_f64.to_radians().cos());
    for first in [x, x.reversed()] {
        let value = run(first, Vector3::new(0.0, sin, cos)).expect("oblique plate");
        assert_eq!(value.side, PlateSide::Forward);
    }
    assert_eq!(
        run(x, Vector3::new(0.0, -sin, cos)).expect_err("negative V component"),
        PlateRefusal::SecondDirection
    );
    assert_eq!(
        run(x, Vector3::new(0.25, sin, cos)).expect_err("not perpendicular to the first"),
        PlateRefusal::SecondDirection
    );
}

#[test]
fn attachment_directions_admit_v_axis_bend_lines_with_in_plane_second_direction() {
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::scalar::UnitVector3;
    let fixture = Fixture::new();
    let run = |first: UnitVector3, second: Vector3| {
        plate_with_directions(
            &fixture,
            first.reversed(),
            first,
            UnitVector3::normalized(second),
        )
    };
    let (x, y) = (UnitVector3::X_AXIS, UnitVector3::Y_AXIS);
    assert_eq!(
        run(y.reversed(), *x.as_raw())
            .expect("rotated -v frame")
            .side,
        PlateSide::Forward
    );
    assert_eq!(
        run(y, *x.reversed().as_raw())
            .expect("rotated +v frame")
            .side,
        PlateSide::Forward
    );
    let (sin, cos) = (60.0_f64.to_radians().sin(), 60.0_f64.to_radians().cos());
    assert!(run(y, Vector3::new(-sin, 0.0, cos)).is_ok());
    assert_eq!(
        run(y, *x.as_raw()).expect_err("mirrored +v frame"),
        PlateRefusal::SecondDirection
    );
    assert_eq!(
        run(y.reversed(), *x.reversed().as_raw()).expect_err("mirrored -v frame"),
        PlateRefusal::SecondDirection
    );
    assert_eq!(
        run(y, *UnitVector3::Z_AXIS.as_raw()).expect_err("perpendicular to U"),
        PlateRefusal::SecondDirection
    );
}

#[test]
fn attached_plate_admits_zero_inside_radius() {
    use cadmpeg_ir::scalar::UnitVector3;
    let fixture = Fixture::new();
    let operands = plate(
        &fixture.plate,
        Some(&fixture.style),
        |r| fixture.property(r),
        |r| {
            if r.index() == 25 {
                Length::new(0.0)
            } else {
                Fixture::length(r)
            }
        },
        Fixture::direction,
        UnitVector3::Z_AXIS,
        UnitVector3::X_AXIS,
    )
    .expect("zero inside radius");
    assert_eq!(operands.inside_radius.get(), 0.0);
}
