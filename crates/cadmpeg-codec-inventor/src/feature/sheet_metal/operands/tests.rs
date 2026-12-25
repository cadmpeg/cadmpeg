// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::test_support::sheet_metal::Fixture;

type Edit = (u32, fn(&mut PmDcFeaturePropertyKind), PlateRefusal);

fn projected(fixture: &Fixture) -> Result<PlateOperands, PlateRefusal> {
    plate(
        &fixture.plate,
        Some(&fixture.style),
        |reference| fixture.property(reference),
        Fixture::length,
        Fixture::direction,
        cadmpeg_ir::units::UnitVector3::Z_AXIS,
        cadmpeg_ir::units::UnitVector3::X_AXIS,
    )
}

#[test]
fn plate_dimensions_use_their_exact_operands_with_style_default_forms() {
    let fixture = Fixture::new();
    let value = projected(&fixture).expect("operands");
    assert_eq!(value.thickness.get(), 7.0);
    assert_eq!(value.inside_radius.get(), 11.0);
    assert_eq!(value.side, PlateSide::Forward);
    assert_eq!(value.relief.width.get(), 13.0);
    assert_eq!(value.relief.depth.get(), 17.0);
    assert_eq!(value.relief.minimum_remnant.get(), 0.0);
    assert_eq!(value.relief.seam_gap.get(), 19.0);
    assert_eq!(value.transition.get(), 23.0);
}

#[test]
fn native_control_values_outside_the_admitted_branch_block_projection() {
    for index in [20, 21, 22, 23, 24, 12] {
        let mut fixture = Fixture::new();
        fixture.edit(index, |kind| match kind {
            PmDcFeaturePropertyKind::Boolean { value, .. } => *value = true,
            PmDcFeaturePropertyKind::SheetMetal {
                definition: SheetMetalProperty::Enumeration { value, .. },
            } => *value = 0,
            PmDcFeaturePropertyKind::SheetMetal {
                definition: SheetMetalProperty::PlateControl { value },
            } => *value = 1,
            _ => panic!("control"),
        });
        if index == 12 {
            fixture.edit(index, |kind| {
                if let PmDcFeaturePropertyKind::SheetMetal {
                    definition: SheetMetalProperty::PlateControl { value },
                } = kind
                {
                    *value = 1;
                }
            });
        }
        assert!(projected(&fixture).is_err());
    }
    let mut fixture = Fixture::new();
    fixture.edit(5, |kind| {
        if let PmDcFeaturePropertyKind::SheetMetal {
            definition: SheetMetalProperty::Attachment(Attachment { states, .. }),
        } = kind
        {
            *states = cadmpeg_ir::native::bytes::NativeBytes::new([1, 0, 1]);
        }
    });
    assert!(projected(&fixture).is_err());
}

#[test]
fn equal_numeric_forms_in_different_domains_do_not_select_style_default() {
    let mut fixture = Fixture::new();
    fixture.edit(31, |kind| {
        if let PmDcFeaturePropertyKind::SheetMetal {
            definition: SheetMetalProperty::Enumeration { type_value, .. },
        } = kind
        {
            *type_value = 304;
        }
    });
    assert!(projected(&fixture).is_err());
    let mut fixture = Fixture::new();
    fixture.edit(31, |kind| {
        if let PmDcFeaturePropertyKind::SheetMetal {
            definition: SheetMetalProperty::Enumeration { value, .. },
        } = kind
        {
            *value = 0;
        }
    });
    assert!(projected(&fixture).is_ok());
}

#[test]
fn either_relief_and_transition_boolean_keeps_the_equal_style_form() {
    for index in [29, 35] {
        let mut fixture = Fixture::new();
        fixture.edit(index, |kind| {
            if let PmDcFeaturePropertyKind::Boolean { value, .. } = kind {
                *value = false;
            }
        });
        let value = projected(&fixture).expect("operands");
        assert_eq!(value.relief.width.get(), 13.0);
        assert_eq!(value.transition.get(), 23.0);
    }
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
fn the_attachment_width_operand_names_the_relief_width_or_its_seam_gap() {
    for (operand, admitted) in [(26, true), (30, true), (27, false), (4, false)] {
        let mut fixture = Fixture::new();
        fixture.edit(5, |kind| {
            if let PmDcFeaturePropertyKind::SheetMetal {
                definition: SheetMetalProperty::Attachment(Attachment { relief_width, .. }),
            } = kind
            {
                *relief_width = crate::test_support::sheet_metal::reference(operand);
            }
        });
        if admitted {
            let value = projected(&fixture).expect("operands");
            assert_eq!(value.relief.width.get(), 13.0);
            assert_eq!(value.relief.seam_gap.get(), 19.0);
        } else {
            assert_eq!(first_refusal(&fixture), PlateRefusal::Relief);
        }
    }
}

#[test]
fn bend_requires_the_shared_plate_operands_and_its_pinned_controls() {
    let fixture = Fixture::new();
    assert!(bend(&fixture.plate, &fixture.bend, |reference| fixture
        .property(reference)));
    for index in [44, 45] {
        let mut fixture = Fixture::new();
        fixture.edit(index, |kind| match kind {
            PmDcFeaturePropertyKind::SheetMetal {
                definition: SheetMetalProperty::BendControl { value, .. },
            } => *value = 0,
            PmDcFeaturePropertyKind::Boolean { value, .. } => *value = false,
            _ => panic!("bend control"),
        });
        assert!(!bend(&fixture.plate, &fixture.bend, |reference| fixture
            .property(reference)));
    }
}

#[test]
fn attachment_extension_requires_the_repeated_operands_and_pinned_state() {
    use crate::test_support::sheet_metal::{property, reference};
    let mut fixture = Fixture::new();
    fixture.edit(5, |kind| {
        if let PmDcFeaturePropertyKind::SheetMetal {
            definition: SheetMetalProperty::Attachment(Attachment { extension, .. }),
        } = kind
        {
            *extension = Some(reference(47));
        }
    });
    fixture.properties.push(property(
        47,
        &PmDcFeaturePropertyKind::SheetMetal {
            definition: SheetMetalProperty::AttachmentState {
                state: 10,
                thickness: reference(4),
                radius: reference(25),
                attachment: reference(5),
                relief_width: reference(26),
                minimum_remnant: reference(28),
                options: [reference(23), reference(24)],
            },
        },
    ));
    assert!(projected(&fixture).is_ok());
    fixture.edit(47, |kind| {
        if let PmDcFeaturePropertyKind::SheetMetal {
            definition: SheetMetalProperty::AttachmentState { state, .. },
        } = kind
        {
            *state = 11;
        }
    });
    assert!(projected(&fixture).is_err());
    fixture.edit(47, |kind| {
        if let PmDcFeaturePropertyKind::SheetMetal {
            definition: SheetMetalProperty::AttachmentState { state, radius, .. },
        } = kind
        {
            *state = 10;
            *radius = reference(26);
        }
    });
    assert!(projected(&fixture).is_err());
}

#[test]
fn dimensions_require_resolved_lengths_and_their_ir_domains() {
    let fixture = Fixture::new();
    for index in [4, 25, 26, 27] {
        assert!(plate(
            &fixture.plate,
            Some(&fixture.style),
            |r| fixture.property(r),
            |r| if r.index() == index {
                Length::new(0.0)
            } else {
                Fixture::length(r)
            },
            Fixture::direction,
            cadmpeg_ir::units::UnitVector3::Z_AXIS,
            cadmpeg_ir::units::UnitVector3::X_AXIS,
        )
        .is_err());
    }
    for index in [4, 25, 26, 27, 28, 30, 36] {
        assert!(plate(
            &fixture.plate,
            Some(&fixture.style),
            |r| fixture.property(r),
            |r| if r.index() == index {
                None
            } else {
                Fixture::length(r)
            },
            Fixture::direction,
            cadmpeg_ir::units::UnitVector3::Z_AXIS,
            cadmpeg_ir::units::UnitVector3::X_AXIS,
        )
        .is_err());
        assert!(plate(
            &fixture.plate,
            Some(&fixture.style),
            |r| fixture.property(r),
            |r| if r.index() == index {
                Length::new(-1.0)
            } else {
                Fixture::length(r)
            },
            Fixture::direction,
            cadmpeg_ir::units::UnitVector3::Z_AXIS,
            cadmpeg_ir::units::UnitVector3::X_AXIS,
        )
        .is_err());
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
fn bend_state_and_repeated_operand_mismatches_stay_native() {
    let mut fixture = Fixture::new();
    fixture.edit(44, |kind| {
        if let PmDcFeaturePropertyKind::SheetMetal {
            definition: SheetMetalProperty::BendControl { state, .. },
        } = kind
        {
            *state = None;
        }
    });
    assert!(!bend(&fixture.plate, &fixture.bend, |r| fixture.property(r)));
    let fixture = Fixture::new();
    for slot in [0, 1, 2, 3, 4, 7, 9] {
        let mut slots = fixture
            .bend
            .properties
            .references()
            .iter()
            .map(|r| r.index())
            .collect::<Vec<_>>();
        slots[slot] = 999;
        let source = crate::test_support::sheet_metal::feature(200, &slots);
        assert!(!bend(&fixture.plate, &source, |r| fixture.property(r)));
    }
}

#[test]
fn slot_one_is_antiparallel_to_the_first_attachment_direction() {
    use cadmpeg_ir::units::UnitVector3;
    let fixture = Fixture::new();
    assert!(projected(&fixture).is_ok());
    for stored in [UnitVector3::Z_AXIS, UnitVector3::X_AXIS] {
        assert!(plate(
            &fixture.plate,
            Some(&fixture.style),
            |r| fixture.property(r),
            Fixture::length,
            |r| if r.index() == 2 {
                Some(stored)
            } else {
                Fixture::direction(r)
            },
            UnitVector3::Z_AXIS,
            UnitVector3::X_AXIS,
        )
        .is_err());
    }
}

#[test]
fn attachment_directions_admit_either_u_sign_without_a_side_flip() {
    use cadmpeg_ir::units::UnitVector3;
    let fixture = Fixture::new();
    assert!(projected(&fixture).is_ok());
    let values = plate(
        &fixture.plate,
        Some(&fixture.style),
        |r| fixture.property(r),
        Fixture::length,
        |r| match r.index() {
            2 => Some(UnitVector3::X_AXIS),
            33 => Some(UnitVector3::X_AXIS.reversed()),
            _ => Fixture::direction(r),
        },
        UnitVector3::Z_AXIS,
        UnitVector3::X_AXIS,
    )
    .expect("negative attachment U");
    assert_eq!(values.side, PlateSide::Forward);
    for (index, stored) in [
        (34, UnitVector3::Z_AXIS),
        (34, UnitVector3::Y_AXIS.reversed()),
        (33, UnitVector3::Z_AXIS),
    ] {
        assert!(plate(
            &fixture.plate,
            Some(&fixture.style),
            |r| fixture.property(r),
            Fixture::length,
            |r| if r.index() == index {
                Some(stored)
            } else {
                Fixture::direction(r)
            },
            UnitVector3::Z_AXIS,
            UnitVector3::X_AXIS,
        )
        .is_err());
    }
}

#[test]
fn off_axis_first_directions_refuse_an_orthogonal_attachment_frame() {
    use cadmpeg_ir::{math::Vector3, units::UnitVector3};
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

/// The plate of `fixture` whose direction slots 2, 33 and 34 hold
/// `plate_slot`, `first` and `second`.
fn plate_with_directions(
    fixture: &Fixture,
    plate_slot: cadmpeg_ir::units::UnitVector3,
    first: cadmpeg_ir::units::UnitVector3,
    second: Option<cadmpeg_ir::units::UnitVector3>,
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
        cadmpeg_ir::units::UnitVector3::Z_AXIS,
        cadmpeg_ir::units::UnitVector3::X_AXIS,
    )
}

#[test]
fn second_direction_is_antiparallel_to_v_only_with_a_reversed_first_direction() {
    use cadmpeg_ir::units::UnitVector3;
    let fixture = Fixture::new();
    // Normal Z and U axis X give V = Y.
    let run = |plate_slot: UnitVector3, first: UnitVector3, second: UnitVector3| {
        plate_with_directions(&fixture, plate_slot, first, Some(second))
    };
    let (x, y) = (UnitVector3::X_AXIS, UnitVector3::Y_AXIS);
    let reversed_frame = run(x, x.reversed(), y.reversed()).expect("rotated frame");
    assert_eq!(reversed_frame.side, PlateSide::Forward);
    assert!(run(x.reversed(), x, y).is_ok());
    assert!(run(x, x.reversed(), y).is_ok());
    assert_eq!(
        run(x.reversed(), x, y.reversed()).expect_err("mirrored frame"),
        PlateRefusal::SecondDirection
    );
    assert_eq!(
        run(x, x.reversed(), UnitVector3::Z_AXIS).expect_err("perpendicular to V"),
        PlateRefusal::SecondDirection
    );
}

#[test]
fn an_oblique_second_direction_with_a_positive_v_component_keeps_the_forward_side() {
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::units::UnitVector3;
    let fixture = Fixture::new();
    // Normal Z and U axis X give V = Y.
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
    use cadmpeg_ir::{math::Vector3, units::UnitVector3};
    let fixture = Fixture::new();
    // Normal Z and U axis X give V = Y. With first along -Y, normal x (-Y) = +X;
    // with first along +Y, normal x (+Y) = -X.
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
fn construction_wire_edge_collection_and_corner_controls_are_gated() {
    use crate::test_support::sheet_metal::list;
    assert!(projected(&Fixture::new()).is_ok());
    for index in [1, 6, 8] {
        let mut fixture = Fixture::new();
        fixture.edit(index, |kind| match kind {
            PmDcFeaturePropertyKind::ProfileSelection { .. } => {
                *kind = PmDcFeaturePropertyKind::SurfaceBody {
                    body: crate::test_support::sheet_metal::reference(0),
                }
            }
            PmDcFeaturePropertyKind::References { items, .. } => *items = list(&[99]),
            PmDcFeaturePropertyKind::Boolean { value, .. } => *value = false,
            PmDcFeaturePropertyKind::SheetMetal {
                definition: SheetMetalProperty::Corner { value, .. },
            } => *value = 1,
            PmDcFeaturePropertyKind::SheetMetal {
                definition: SheetMetalProperty::Enumeration { value, .. },
            } => *value = 0,
            _ => panic!("control"),
        });
        assert!(projected(&fixture).is_err());
    }
}

#[test]
fn corner_values_belong_to_the_corner_feature_and_only_their_types_are_gated() {
    for index in [70, 73, 74, 75, 77] {
        let mut fixture = Fixture::new();
        fixture.edit(index, |kind| match kind {
            PmDcFeaturePropertyKind::Boolean { value, .. } => *value = false,
            PmDcFeaturePropertyKind::SheetMetal {
                definition: SheetMetalProperty::Enumeration { value, .. },
            } => *value = 0,
            _ => panic!("corner value"),
        });
        assert!(projected(&fixture).is_ok());
        fixture.edit(index, |kind| {
            *kind = PmDcFeaturePropertyKind::ProfileSelection {
                entity_link: crate::test_support::sheet_metal::reference(0),
                value: 0,
            }
        });
        assert!(projected(&fixture).is_err());
    }
}

#[test]
fn flange_thickness_uses_the_positive_normal_for_zero_and_false_sides() {
    let mut fixture = Fixture::new();
    assert_eq!(
        projected(&fixture).expect("false side").side,
        PlateSide::Forward
    );
    fixture.edit(3, |kind| {
        *kind = PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::PlateSide,
            type_value: 2,
            value: 0,
        };
    });
    assert_eq!(
        projected(&fixture).expect("zero side").side,
        PlateSide::Forward
    );
    fixture.edit(3, |kind| {
        *kind = PmDcFeaturePropertyKind::Boolean {
            name: String::new(),
            name_value: 0,
            value: true,
        };
    });
    assert!(projected(&fixture).is_err());
}

fn first_refusal(fixture: &Fixture) -> PlateRefusal {
    projected(fixture).expect_err("refused")
}

#[test]
fn body_form_reads_the_same_dimensions_as_the_collection_form() {
    let body = Fixture::body();
    let collection = Fixture::new();
    assert_eq!(PlateForm::of(&body.plate), Some(PlateForm::Body));
    assert_eq!(
        PlateForm::of(&collection.plate),
        Some(PlateForm::Collection)
    );
    assert_eq!(
        projected(&body).expect("body form"),
        projected(&collection).expect("collection form")
    );
    assert!(bend(&body.plate, &body.bend, |r| body.property(r)));
    assert!(bend(&collection.plate, &collection.bend, |r| collection
        .property(r)));
    assert_eq!(PlateForm::Body.result_slot(), 6);
    assert_eq!(PlateForm::Body.bend_result_slot(), 5);
    assert_eq!(PlateForm::Collection.result_slot(), 15);
    assert_eq!(PlateForm::Collection.bend_result_slot(), 9);
}

#[test]
fn body_form_requires_a_surface_body_and_null_reserved_slots() {
    let fixture = Fixture::body();
    for (slots, refusal) in [
        // Slot 6 null.
        (
            [1, 2, 3, 4, 5, 0, 0, 6, 7, 8, 9, 10, 11, 12, 0],
            PlateRefusal::ResultBody,
        ),
        // Slot 6 names a Boolean instead of a surface body.
        (
            [1, 2, 3, 4, 5, 0, 20, 6, 7, 8, 9, 10, 11, 12, 0],
            PlateRefusal::ResultBody,
        ),
        // Slot 5 and slot 14 are reserved.
        (
            [1, 2, 3, 4, 5, 20, 46, 6, 7, 8, 9, 10, 11, 12, 0],
            PlateRefusal::ReservedSlot,
        ),
        (
            [1, 2, 3, 4, 5, 0, 46, 6, 7, 8, 9, 10, 11, 12, 20],
            PlateRefusal::ReservedSlot,
        ),
    ] {
        let mut changed = Fixture::body();
        changed.plate = crate::test_support::sheet_metal::feature(100, &slots);
        assert_eq!(first_refusal(&changed), refusal, "{slots:?}");
    }
    assert!(projected(&fixture).is_ok());
}

#[test]
fn each_other_property_count_is_refused() {
    for count in [14_usize, 16, 18] {
        let mut slots = vec![0_u32; count];
        slots[..5].copy_from_slice(&[1, 2, 3, 4, 5]);
        let mut fixture = Fixture::new();
        fixture.plate = crate::test_support::sheet_metal::feature(100, &slots);
        assert_eq!(first_refusal(&fixture), PlateRefusal::PropertyCount);
        assert!(PlateForm::of_count(count).is_none());
    }
}

#[test]
fn the_nine_property_bend_pins_the_shared_body_and_scalar() {
    let fixture = Fixture::body();
    let with = |slots: &[u32]| {
        let source = crate::test_support::sheet_metal::feature(200, slots);
        bend(&fixture.plate, &source, |r| fixture.property(r))
    };
    assert!(with(&[6, 25, 4, 5, 9, 46, 7, 10, 47]));
    // The result body differs from the plate slot 6.
    assert!(!with(&[6, 25, 4, 5, 9, 0, 7, 10, 47]));
    assert!(!with(&[6, 25, 4, 5, 9, 20, 7, 10, 47]));
    // The scalar is the 17-property form's value, or a missing property.
    assert!(!with(&[6, 25, 4, 5, 9, 46, 7, 10, 44]));
    assert!(!with(&[6, 25, 4, 5, 9, 46, 7, 10, 0]));
    // Another property count belongs to the other form.
    assert!(!with(&[6, 25, 4, 5, 9, 0, 7, 10, 44, 13, 45]));
    for slot in [0, 2, 3, 4, 7] {
        let mut slots = [6, 25, 4, 5, 9, 46, 7, 10, 47];
        slots[slot] = 999;
        assert!(!with(&slots), "slot {slot}");
    }
    // The 17-property plate takes only the 11-property bend.
    let collection = Fixture::new();
    let nine = crate::test_support::sheet_metal::feature(200, &[6, 25, 4, 5, 9, 46, 7, 10, 47]);
    assert!(!bend(&collection.plate, &nine, |r| collection.property(r)));
    let mut changed = Fixture::body();
    changed.edit(47, |kind| {
        if let PmDcFeaturePropertyKind::SheetMetal {
            definition: SheetMetalProperty::BendControl { value, .. },
        } = kind
        {
            *value = 6;
        }
    });
    assert!(!bend(&changed.plate, &changed.bend, |r| changed.property(r)));
}

#[test]
fn the_first_refused_check_follows_the_evaluation_order() {
    let fixture = Fixture::new();
    let run = |fixture: &Fixture, style: Option<&Style>| {
        plate(
            &fixture.plate,
            style,
            |r| fixture.property(r),
            Fixture::length,
            Fixture::direction,
            cadmpeg_ir::units::UnitVector3::Z_AXIS,
            cadmpeg_ir::units::UnitVector3::X_AXIS,
        )
        .expect_err("refused")
    };
    assert_eq!(run(&fixture, None), PlateRefusal::Style);
    let mut other_version = Fixture::new();
    other_version.plate = {
        let mut payload = (*fixture.plate).clone();
        payload.save_version_major = 19;
        crate::record_identity::Located::new(
            payload,
            fixture.plate.identity.type_id.clone(),
            fixture.plate.identity.segment_token.clone(),
            fixture.plate.identity.record_ordinal,
        )
    };
    assert_eq!(
        run(&other_version, Some(&fixture.style)),
        PlateRefusal::StyleVersion
    );
    let edits: [Edit; 6] = [
        (
            14,
            |kind| {
                if let PmDcFeaturePropertyKind::Enumeration { value, .. } = kind {
                    *value = 1;
                }
            },
            PlateRefusal::PartOperation,
        ),
        (
            20,
            |kind| {
                if let PmDcFeaturePropertyKind::Boolean { value, .. } = kind {
                    *value = true;
                }
            },
            PlateRefusal::AttachmentBoolean,
        ),
        (
            21,
            |kind| {
                if let PmDcFeaturePropertyKind::SheetMetal {
                    definition: SheetMetalProperty::Enumeration { value, .. },
                } = kind
                {
                    *value = 0;
                }
            },
            PlateRefusal::AttachmentMode,
        ),
        (
            31,
            |kind| {
                if let PmDcFeaturePropertyKind::SheetMetal {
                    definition: SheetMetalProperty::Enumeration { type_value, .. },
                } = kind
                {
                    *type_value += 1;
                }
            },
            PlateRefusal::Relief,
        ),
        (
            32,
            |kind| {
                if let PmDcFeaturePropertyKind::SheetMetal {
                    definition: SheetMetalProperty::Enumeration { value, .. },
                } = kind
                {
                    *value = 1;
                }
            },
            PlateRefusal::Transition,
        ),
        (
            12,
            |kind| {
                if let PmDcFeaturePropertyKind::SheetMetal {
                    definition: SheetMetalProperty::PlateControl { value },
                } = kind
                {
                    *value = 1;
                }
            },
            PlateRefusal::PlateControl,
        ),
    ];
    for (index, edit, refusal) in edits {
        let mut changed = Fixture::new();
        changed.edit(index, edit);
        assert_eq!(first_refusal(&changed), refusal, "property {index}");
    }
}

#[test]
fn every_refusal_pins_its_detail() {
    for (refusal, detail) in [
        (PlateRefusal::Style, "style"),
        (PlateRefusal::PropertyCount, "property-count"),
        (PlateRefusal::StyleVersion, "style-version"),
        (PlateRefusal::ReservedSlot, "reserved-slot"),
        (PlateRefusal::PartOperation, "part-operation"),
        (PlateRefusal::ResultBody, "result-body"),
        (PlateRefusal::ProfileSelection, "profile-selection"),
        (PlateRefusal::EdgeCollection, "edge-collection"),
        (PlateRefusal::CornerControl, "corner-control"),
        (PlateRefusal::FeatureDimensions, "feature-dimensions"),
        (PlateRefusal::PlateControl, "plate-control"),
        (PlateRefusal::AttachmentControl, "attachment-control"),
        (PlateRefusal::Direction, "direction"),
        (PlateRefusal::PlateDirection, "plate-direction"),
        (PlateRefusal::FirstDirection, "first-direction"),
        (PlateRefusal::SecondDirection, "second-direction"),
        (PlateRefusal::ThicknessReference, "thickness-reference"),
        (PlateRefusal::AttachmentBoolean, "attachment-boolean"),
        (PlateRefusal::AttachmentMode, "attachment-mode"),
        (PlateRefusal::AttachmentStates, "attachment-states"),
        (PlateRefusal::AttachmentExtension, "attachment-extension"),
        (PlateRefusal::Relief, "relief"),
        (PlateRefusal::Transition, "transition"),
        (PlateRefusal::Length, "length"),
        (PlateRefusal::Side, "side"),
        (PlateRefusal::SelectionList, "selection-list"),
        (PlateRefusal::AttachmentNotStored, "attachment-not-stored"),
        (PlateRefusal::EdgeName, "edge-name"),
        (PlateRefusal::InputGeometry, "input-geometry"),
        (PlateRefusal::ProfileSketch, "profile-sketch"),
        (PlateRefusal::Profile, "profile"),
        (PlateRefusal::Result, "result"),
        (PlateRefusal::InputProducer, "input-producer"),
        (PlateRefusal::BendPair, "bend-pair"),
        (PlateRefusal::Members, "members"),
        (PlateRefusal::EdgeAttached(2), "edge-attached"),
        (PlateRefusal::DirectionNormal, "direction-normal"),
        (PlateRefusal::TravelDirection, "travel-direction"),
        (PlateRefusal::AttachmentDirection, "attachment-direction"),
        (PlateRefusal::Distance, "distance"),
        (PlateRefusal::Thickness, "thickness"),
        (PlateRefusal::Radius, "radius"),
        (PlateRefusal::Bend, "bend"),
        (PlateRefusal::Corner, "corner"),
    ] {
        assert_eq!(refusal.detail(), detail);
    }
}

fn shared_attachment(fixture: &Fixture) -> Option<String> {
    unattached_bend(&fixture.plate, &fixture.bend, |reference| {
        fixture.property(reference)
    })
    .map(PmDcFeatureProperty::id)
}

#[test]
fn a_bend_repeats_the_operands_of_a_plate_without_an_attachment_selection() {
    use crate::test_support::sheet_metal::{feature, reference};
    let fixture = Fixture::unattached();
    let attachment = fixture.property(reference(5)).expect("attachment").id();
    assert_eq!(shared_attachment(&fixture), Some(attachment.clone()));

    let mut body = Fixture::body();
    body.plate = feature(100, &[1, 2, 3, 4, 5, 0, 46, 6, 7, 0, 0, 0, 0, 0, 0]);
    assert_eq!(shared_attachment(&body), Some(attachment));
}

#[test]
fn a_bend_with_another_operand_or_a_stored_attachment_has_no_unattached_plate() {
    use crate::test_support::sheet_metal::feature;
    assert_eq!(shared_attachment(&Fixture::new()), None);
    for plate in [
        // A joined edge, a slot-6 reference, a selection list, and a relief of
        // the plate.
        [1, 2, 3, 4, 5, 6, 0, 6, 7, 0, 0, 0, 0, 0, 0, 13, 14],
        [1, 2, 3, 4, 5, 0, 46, 6, 7, 0, 0, 0, 0, 0, 0, 13, 14],
        [1, 2, 3, 4, 5, 0, 0, 6, 7, 0, 0, 0, 11, 0, 0, 13, 14],
        [1, 2, 3, 4, 5, 0, 0, 6, 7, 0, 9, 0, 0, 0, 0, 13, 14],
    ] {
        let mut fixture = Fixture::unattached();
        fixture.plate = feature(100, &plate);
        assert_eq!(shared_attachment(&fixture), None, "{plate:?}");
    }
    for bend in [
        // The edge collection, radius, thickness, attachment, and result.
        [7, 25, 4, 5, 9, 0, 7, 10, 44, 13, 45],
        [6, 26, 4, 5, 9, 0, 7, 10, 44, 13, 45],
        [6, 25, 25, 5, 9, 0, 7, 10, 44, 13, 45],
        [6, 25, 4, 9, 9, 0, 7, 10, 44, 13, 45],
        [6, 25, 4, 5, 9, 0, 7, 10, 44, 14, 45],
    ] {
        let mut fixture = Fixture::unattached();
        fixture.bend = feature(200, &bend);
        assert_eq!(shared_attachment(&fixture), None, "{bend:?}");
    }
    let mut fixture = Fixture::unattached();
    fixture.edit(6, |kind| {
        *kind = PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::EdgeCollection,
            items: crate::test_support::sheet_metal::list(&[1]),
        };
    });
    assert_eq!(shared_attachment(&fixture), None);
}

fn controls_of(fixture: &Fixture) -> Option<BendControls> {
    bend_controls(
        &fixture.bend,
        Some(&fixture.style),
        |reference| fixture.property(reference),
        Fixture::length,
    )
}

#[test]
fn a_bend_states_the_relief_and_transition_of_its_own_records() {
    let read = controls_of(&Fixture::unattached()).expect("controls");
    assert_eq!(read.relief.width.get(), 13.0);
    assert_eq!(read.relief.depth.get(), 17.0);
    assert_eq!(read.relief.minimum_remnant.get(), 0.0);
    assert_eq!(read.relief.seam_gap.get(), 19.0);
    assert_eq!(read.transition.get(), 23.0);
}

#[test]
fn a_bend_control_of_another_form_states_no_relief() {
    let mut fixture = Fixture::unattached();
    fixture.edit(32, |kind| {
        *kind = PmDcFeaturePropertyKind::SheetMetal {
            definition: SheetMetalProperty::Enumeration {
                type_value: 4,
                value: 1,
            },
        };
    });
    assert_eq!(controls_of(&fixture), None);
    let mut fixture = Fixture::unattached();
    fixture.edit(31, |kind| {
        *kind = PmDcFeaturePropertyKind::SheetMetal {
            definition: SheetMetalProperty::Enumeration {
                type_value: 304,
                value: 1,
            },
        };
    });
    assert_eq!(controls_of(&fixture), None);
}
