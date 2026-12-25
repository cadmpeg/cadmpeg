// SPDX-License-Identifier: Apache-2.0
//! Source-record identities retained by a design feature.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};

pub(super) fn record_ids(
    records: impl IntoIterator<Item = (CodecName, String)>,
) -> Result<NativeOptions, CodecError> {
    let mut options = NativeOptions::new();
    for (key, id) in records {
        let id = NonBlankString::new(id)
            .ok_or_else(|| CodecError::malformed("Inventor source record id is blank"))?;
        options.insert(key, NativeOption::Text(Dimension::Literal(id)));
    }
    Ok(options)
}

/// The stored controls of a typed operation, read from its property slots.
pub(crate) fn controls<'a>(
    operation: &super::operation::Operation,
    source: &super::PmDcFeature,
    property: impl Fn(u32) -> Option<&'a super::PmDcFeatureProperty>,
) -> NativeOptions {
    use super::operation::{operands::EdgeRead, Operation};
    use super::{PmDcFeatureEnumFamily, PmDcFeaturePropertyKind};
    let slots: &[usize] = match operation {
        Operation::Extrude { .. } => &[20, 22],
        Operation::CornerSeam { .. } => &[7, 8, 10, 14, 15],
        Operation::Thread { .. } => &[1, 2, 6],
        Operation::Fillet { .. } => &[2, 3, 4, 5, 8],
        Operation::Chamfer { .. } => &[6, 9],
        Operation::Thicken { .. } | Operation::OffsetFaces { .. } => &[2, 3, 4, 7, 10, 16, 17],
        Operation::Trim { .. }
        | Operation::TrimAtPlane { .. }
        | Operation::TrimAtSketch { .. }
        | Operation::SplitBody { .. }
        | Operation::SplitFace { .. } => &[6],
        Operation::Stitch { .. } => &super::stitch::CONTROL_SLOTS,
        Operation::Sweep { .. } | Operation::Loft { .. } => &[2, 9],
        Operation::MoveBody { .. } | Operation::MoveFaces { .. } => &[11],
        _ => &[],
    };
    let at = |slot: usize| {
        let ordinal = source.properties.references().get(slot)?.record_ordinal()?;
        Some(&property(ordinal)?.kind)
    };
    let mut options = NativeOptions::new();
    for slot in slots {
        if let Some(PmDcFeaturePropertyKind::Boolean { value, .. }) = at(*slot) {
            let name = format!("property_{slot}_boolean");
            if let Some(key) = CodecName::new(&cadmpeg_core::codec_id!("inventor"), &name) {
                options.insert(key, NativeOption::Bool(Dimension::Literal(*value)));
            }
        }
    }
    if let Operation::WallWithUnreadAttachment { attachment, .. } = operation {
        if let Some(id) = NonBlankString::new(attachment.clone()) {
            options.insert(
                cadmpeg_ir::codec_name!("inventor:attachment"),
                NativeOption::Text(Dimension::Literal(id)),
            );
        }
    }
    let paired = match operation {
        Operation::Bend(bend) => Some((
            &bend.plate,
            match &bend.attachment {
                EdgeRead::Native(native)
                | EdgeRead::Generated { native, .. }
                | EdgeRead::Historical { native, .. } => native,
            },
        )),
        Operation::BendWithUnreadLine {
            plate: Some(pair), ..
        } => Some((&pair.plate, &pair.attachment)),
        _ => None,
    };
    if let Some((plate, attachment)) = paired {
        for (key, value) in [
            (
                cadmpeg_ir::codec_name!("inventor:paired_plate"),
                plate.to_string(),
            ),
            (
                cadmpeg_ir::codec_name!("inventor:attachment"),
                attachment.clone(),
            ),
        ] {
            if let Some(id) = NonBlankString::new(value) {
                options.insert(key, NativeOption::Text(Dimension::Literal(id)));
            }
        }
    }
    if let Operation::Contour {
        attachment: Some(_),
        distance,
        ..
    } = operation
    {
        if let Some(length) = cadmpeg_ir::scalar::Length::new(distance.get()) {
            options.insert(
                cadmpeg_ir::codec_name!("inventor:travel_length"),
                NativeOption::Length(Dimension::Literal(length)),
            );
        }
    }
    if matches!(
        operation,
        Operation::Thicken { .. } | Operation::OffsetFaces { .. }
    ) {
        for slot in [1, 13, 14] {
            if let Some(PmDcFeaturePropertyKind::Enumeration {
                type_value, value, ..
            }) = at(slot)
            {
                for (word, number) in [
                    ("type", i64::from(*type_value)),
                    ("value", i64::from(*value)),
                ] {
                    if let Some(key) = CodecName::new(
                        &cadmpeg_core::codec_id!("inventor"),
                        &format!("property_{slot}_{word}"),
                    ) {
                        options.insert(key, NativeOption::Integer(Dimension::Literal(number)));
                    }
                }
            }
        }
    }
    if matches!(operation, Operation::CornerSeam { .. }) {
        for (slot, key) in [
            (0, cadmpeg_ir::codec_name!("inventor:seam_option")),
            (13, cadmpeg_ir::codec_name!("inventor:relief_shape")),
        ] {
            if let Some(PmDcFeaturePropertyKind::SheetMetal {
                definition: super::sheet_metal::SheetMetalProperty::Enumeration { value, .. },
            }) = at(slot)
            {
                options.insert(
                    key,
                    NativeOption::Integer(Dimension::Literal(i64::from(*value))),
                );
            }
        }
        if let Some(PmDcFeaturePropertyKind::SheetMetal {
            definition: super::sheet_metal::SheetMetalProperty::Enumeration { value, .. },
        }) = at(0)
        {
            options.insert(
                cadmpeg_ir::codec_name!("inventor:gap_measure"),
                NativeOption::Integer(Dimension::Literal(i64::from(*value))),
            );
        }
        for (slot, key, mapping) in [
            (
                0,
                cadmpeg_ir::codec_name!("inventor:seam_option"),
                &[(0, "no_overlap"), (3, "no_overlap"), (6, "overlap")][..],
            ),
            (
                0,
                cadmpeg_ir::codec_name!("inventor:gap_measure"),
                &[
                    (0, "face_edge_distance"),
                    (3, "maximum_gap"),
                    (6, "maximum_gap"),
                ][..],
            ),
            (
                13,
                cadmpeg_ir::codec_name!("inventor:relief_shape"),
                &[
                    (100, "round"),
                    (101, "square"),
                    (102, "tear"),
                    (103, "trim_to_bend"),
                    (4, "linear_weld"),
                    (5, "arc_weld"),
                ][..],
            ),
        ] {
            if let Some(PmDcFeaturePropertyKind::SheetMetal {
                definition: super::sheet_metal::SheetMetalProperty::Enumeration { value, .. },
            }) = at(slot)
            {
                if let Some((_, name)) = mapping.iter().find(|(code, _)| code == value) {
                    if let Some(text) = NonBlankString::new(*name) {
                        options.insert(key, NativeOption::Text(Dimension::Literal(text)));
                    }
                }
            }
        }
        if let Some(PmDcFeaturePropertyKind::Boolean { value, .. }) = at(1) {
            options.insert(
                cadmpeg_ir::codec_name!("inventor:overlap_side"),
                NativeOption::Bool(Dimension::Literal(*value)),
            );
        }
    }
    if matches!(operation, Operation::Hole(_))
        && matches!(
            at(0),
            Some(PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::Hole,
                value: 3,
                ..
            })
        )
    {
        options.insert(
            cadmpeg_ir::codec_name!("inventor:hole_form"),
            NativeOption::Text(Dimension::Literal(cadmpeg_core::nonblank_literal!(
                "spotface"
            ))),
        );
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feature::maps::ProfileRead;
    use crate::feature::operation::operands::{ContourAttachment, PlateSide};
    use crate::feature::operation::Operation;
    use crate::test_support::sheet_metal::{reference, Fixture};
    use cadmpeg_ir::scalar::{NonNegativeLength, PositiveLength};
    use cadmpeg_ir::units::UnitVector3;
    use cadmpeg_test_support::ids::mint;

    #[test]
    fn a_partial_wall_keeps_its_attachment_record() {
        let fixture = Fixture::new();
        let attachment = fixture.property(reference(5)).expect("attachment").id();
        let operation = Operation::WallWithUnreadAttachment {
            profile: ProfileRead::Native("profile".to_owned()),
            thickness: PositiveLength::new(2.0).expect("thickness"),
            side: Some(PlateSide::Forward),
            attachment: attachment.clone(),
            selection: None,
        };
        let options = controls(&operation, &fixture.plate, |_| None);
        assert!(matches!(
            options.get(&cadmpeg_ir::codec_name!("inventor:attachment")),
            Some(NativeOption::Text(Dimension::Literal(id))) if id.as_str() == attachment
        ));
    }

    #[test]
    fn a_bend_with_an_unread_line_names_the_plate_it_joins() {
        let fixture = Fixture::new();
        let plate = mint::<cadmpeg_ir::design::ids::FeatureId>("inventor:design:feature#plate");
        let mut operation = Operation::BendWithUnreadLine {
            native: fixture.bend.id(),
            inside_radius: NonNegativeLength::new(1.0).expect("radius"),
            plate: Some(crate::feature::operation::operands::UnattachedPlate {
                plate: plate.clone(),
                attachment: "attachment".to_owned(),
            }),
            controls: None,
        };
        let options = controls(&operation, &fixture.bend, |_| None);
        for (key, value) in [
            (
                cadmpeg_ir::codec_name!("inventor:paired_plate"),
                plate.as_str(),
            ),
            (cadmpeg_ir::codec_name!("inventor:attachment"), "attachment"),
        ] {
            assert!(matches!(
                options.get(&key),
                Some(NativeOption::Text(Dimension::Literal(id))) if id.as_str() == value
            ));
        }
        if let Operation::BendWithUnreadLine { plate, .. } = &mut operation {
            *plate = None;
        }
        assert!(controls(&operation, &fixture.bend, |_| None).is_empty());
    }

    #[test]
    fn an_attached_contour_keeps_its_unmapped_travel_length() {
        let fixture = Fixture::new();
        let operation = Operation::Contour {
            profile: ProfileRead::Native("profile".to_owned()),
            direction: UnitVector3::Z_AXIS,
            distance: PositiveLength::new(6.0).expect("distance"),
            thickness: PositiveLength::new(2.0).expect("thickness"),
            inside_radius: NonNegativeLength::new(1.0).expect("radius"),
            neutral: None,
            side: PlateSide::Forward,
            attachment: Some(ContourAttachment {
                native: "selection".to_owned(),
                selectors: vec![903],
            }),
        };
        let options = controls(&operation, &fixture.plate, |_| None);
        assert_eq!(
            options.get(&cadmpeg_ir::codec_name!("inventor:travel_length")),
            Some(&NativeOption::Length(Dimension::Literal(
                cadmpeg_ir::scalar::Length::new(6.0).expect("length")
            )))
        );
    }
}
