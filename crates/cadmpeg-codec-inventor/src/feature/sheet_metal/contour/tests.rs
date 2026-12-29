// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::{PmDcFeatureEnumFamily as EnumFamily, PmDcFeaturePropertyKind as Kind};
use crate::test_support::sheet_metal::{feature, feature_in_version, reference, ContourFixture};
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_test_support::bytes::push_fields;

fn context_run(test: impl FnOnce(&DecodeContext<'_>)) {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    test(&ctx);
}

fn refusal(edit: impl FnOnce(&mut ContourFixture)) -> PlateRefusal {
    let mut fixture = ContourFixture::new();
    edit(&mut fixture);
    fixture.operands().expect_err("refused contour")
}

fn boolean(value: bool) -> Kind {
    Kind::Boolean {
        name: String::new(),
        name_value: 0,
        value,
    }
}

fn not_boolean() -> Kind {
    Kind::SheetMetal {
        definition: SheetMetalProperty::PlateControl { value: 1 },
    }
}

fn operands_with(
    fixture: &ContourFixture,
    length: impl Fn(PmDcReference) -> Option<Length>,
    direction: impl Fn(PmDcReference) -> Option<UnitVector3>,
) -> Result<ContourOperands, PlateRefusal> {
    operands(
        fixture.children(),
        Some(&fixture.style),
        |r| fixture.property(r),
        length,
        direction,
        ContourFixture::stored,
        UnitVector3::Z_AXIS,
    )
}

#[test]
fn contour_plate_records_name_the_first_refused_check() {
    let fixture = ContourFixture::new();
    let missing_style = operands(
        fixture.children(),
        None,
        |r| fixture.property(r),
        ContourFixture::length,
        ContourFixture::direction,
        ContourFixture::stored,
        UnitVector3::Z_AXIS,
    );
    assert_eq!(missing_style, Err(PlateRefusal::Style));
    assert_eq!(
        refusal(|f| f.plate = feature(100, &[1, 2, 3, 50, 5, 0, 0, 6, 7, 8, 9, 10, 0, 12, 0])),
        PlateRefusal::PropertyCount
    );
    assert_eq!(
        refusal(|f| {
            f.plate = feature(
                100,
                &[1, 2, 3, 50, 5, 0, 0, 6, 7, 8, 9, 10, 51, 12, 0, 13, 14],
            );
        }),
        PlateRefusal::ReservedSlot
    );
    assert_eq!(
        refusal(|f| f.edit(14, |kind| {
            *kind = Kind::Enumeration {
                family: EnumFamily::PartOperation,
                type_value: 5,
                value: 3,
            };
        })),
        PlateRefusal::PartOperation
    );
    assert_eq!(
        refusal(|f| f.edit(12, |kind| {
            *kind = Kind::SheetMetal {
                definition: SheetMetalProperty::PlateControl { value: 1 },
            };
        })),
        PlateRefusal::PlateControl
    );
    assert_eq!(
        refusal(|f| f.edit(3, |kind| *kind = boolean(false))),
        PlateRefusal::Side
    );
    let in_plane = operands_with(&fixture, ContourFixture::length, |r| {
        ContourFixture::direction(r).map(|_| UnitVector3::X_AXIS)
    });
    assert_eq!(in_plane, Err(PlateRefusal::TravelDirection));
    let no_direction = operands_with(&fixture, ContourFixture::length, |_| None);
    assert_eq!(no_direction, Err(PlateRefusal::Direction));
    assert_eq!(
        refusal(|f| f.edit(29, |kind| *kind = not_boolean())),
        PlateRefusal::Relief
    );
    let mut false_control = ContourFixture::new();
    false_control.edit(29, |kind| *kind = boolean(false));
    assert!(false_control.operands().is_ok());
    assert_eq!(
        refusal(|f| f.edit(35, |kind| *kind = not_boolean())),
        PlateRefusal::Transition
    );
    let mut false_control = ContourFixture::new();
    false_control.edit(35, |kind| *kind = boolean(false));
    assert!(false_control.operands().is_ok());
    for (missing, expected) in [
        (50, PlateRefusal::Distance),
        (4, PlateRefusal::Thickness),
        (25, PlateRefusal::Radius),
    ] {
        let result = operands_with(
            &fixture,
            |r| {
                (r.index() != missing)
                    .then(|| ContourFixture::length(r))
                    .flatten()
            },
            ContourFixture::direction,
        );
        assert_eq!(result, Err(expected));
    }
}

#[test]
fn contour_bend_without_a_control_state_reads_only_in_save_version_20() {
    let slots = [6, 25, 4, 5, 9, 0, 7, 10, 44, 13, 45];
    let unstated = |version| {
        let mut fixture = ContourFixture::new();
        fixture.edit(44, |kind| {
            *kind = Kind::SheetMetal {
                definition: SheetMetalProperty::BendControl {
                    value: 0,
                    state: None,
                },
            };
        });
        fixture.bend = feature_in_version(200, &slots, version);
        fixture.operands().map(|values| values.thickness.get())
    };
    assert_eq!(unstated(20), Ok(7.0));
    assert_eq!(unstated(29), Err(PlateRefusal::Bend));
}

fn flange(type_id: [u8; 16]) -> Flange {
    let mut bytes = crate::test_support::test_fixtures::content_at(13, 29, &[]);
    push_fields(&mut bytes, "i32:-1 u16:2 u16:0x3000");
    for value in [3_u32, 3, 16, 101, 201, 301, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    let payload = crate::test_support::test_fixtures::parse(&bytes, |_, view| {
        super::super::flange::parse(view, 29)
    })
    .expect("flange");
    crate::record_identity::Located::new(
        payload,
        crate::record_identity::RecordTypeId::from_bytes(type_id),
        cadmpeg_ir::ids::IdentityKey::try_new("fixture").expect("token"),
        12,
    )
}

#[test]
fn the_travel_parameter_is_a_length_or_internal_centimetres() {
    use crate::design::ParameterValue;
    let length = |value: f64| Length::new(value).expect("length");
    assert_eq!(
        travel_length(&ParameterValue::Length(length(37.0))),
        Some(length(37.0))
    );
    assert_eq!(
        travel_length(&ParameterValue::Real(
            cadmpeg_ir::scalar::FiniteReal::new(3.7).expect("real")
        )),
        Some(length(37.0))
    );
    assert_eq!(
        travel_length(&ParameterValue::Angle(cadmpeg_ir::scalar::Angle::ZERO)),
        None
    );
    let fixture = ContourFixture::new();
    let real = ParameterValue::Real(cadmpeg_ir::scalar::FiniteReal::new(3.0).expect("real"));
    let lengths = plate_lengths(
        &fixture.plate,
        |r| (r.index() == 50).then_some(&real),
        ContourFixture::length,
    );
    assert_eq!(lengths(reference(50)).map(Length::get), Some(30.0));
    assert_eq!(lengths(reference(4)), ContourFixture::length(reference(4)));
}

#[test]
fn attached_contour_without_decoded_edges_is_not_reserved_slot() {
    let mut fixture = ContourFixture::new();
    let mut slots = fixture
        .plate
        .properties
        .references()
        .iter()
        .map(|r| r.index())
        .collect::<Vec<_>>();
    slots[12] = 51;
    fixture.plate = feature(100, &slots);
    let result = operands_with(&fixture, ContourFixture::length, ContourFixture::direction);
    assert_ne!(result.unwrap_err(), PlateRefusal::ReservedSlot);
}

mod attachments;
