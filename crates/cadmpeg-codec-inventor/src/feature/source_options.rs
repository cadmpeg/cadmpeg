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
        Operation::DeleteFaces { .. } => &super::delete_face::CONTROL_SLOTS,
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
    let attachment = match operation {
        Operation::WallWithUnreadAttachment { attachment, .. } => Some(attachment.clone()),
        Operation::Wall { .. } => source
            .properties
            .references()
            .get(super::sheet_metal::operands::ATTACHMENT_SLOT)
            .and_then(|reference| property(reference.record_ordinal()?))
            .map(super::PmDcFeatureProperty::id),
        _ => None,
    };
    if let Some(attachment) = attachment {
        if let Some(id) = NonBlankString::new(attachment) {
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
        }
        | Operation::UnchangedBend { plate: pair, .. } => Some((&pair.plate, &pair.attachment)),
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
        for (slot, key, types, mapping) in [
            (
                0,
                cadmpeg_ir::codec_name!("inventor:seam_option"),
                &[8_i16][..],
                &[(0, "no_overlap"), (3, "no_overlap"), (6, "overlap")][..],
            ),
            (
                0,
                cadmpeg_ir::codec_name!("inventor:gap_measure"),
                &[8_i16][..],
                &[
                    (0, "face_edge_distance"),
                    (3, "maximum_gap"),
                    (6, "maximum_gap"),
                ][..],
            ),
            (
                13,
                cadmpeg_ir::codec_name!("inventor:relief_shape"),
                &[304_i16, 501][..],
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
                definition:
                    super::sheet_metal::SheetMetalProperty::Enumeration { type_value, value },
            }) = at(slot)
            {
                if types.contains(type_value) {
                    if let Some((_, name)) = mapping.iter().find(|(code, _)| code == value) {
                        if let Some(text) = NonBlankString::new(*name) {
                            options.insert(key, NativeOption::Text(Dimension::Literal(text)));
                        }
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
    use super::controls;
    use crate::feature::operation::{operands::EdgeRead, Operation};
    use crate::feature::sheet_metal::SheetMetalProperty;
    use crate::feature::tests::{test_feature, test_property};
    use crate::feature::PmDcFeaturePropertyKind;
    use cadmpeg_ir::design::options::NativeOption;

    #[test]
    fn corner_seam_ignores_labels_for_unexpected_enum_type_values() {
        let source = test_feature(10, 20, &[(0, 1), (13, 2)]);
        let seam_prop = test_property(
            1,
            PmDcFeaturePropertyKind::SheetMetal {
                definition: SheetMetalProperty::Enumeration {
                    type_value: 99,
                    value: 0,
                },
            },
        );
        let relief_prop = test_property(
            2,
            PmDcFeaturePropertyKind::SheetMetal {
                definition: SheetMetalProperty::Enumeration {
                    type_value: 99,
                    value: 100,
                },
            },
        );
        let operation = Operation::CornerSeam {
            edges: EdgeRead::Native("edges".to_owned()),
            seam: None,
        };
        let options = controls(&operation, &source, |ordinal| match ordinal {
            1 => Some(&seam_prop),
            2 => Some(&relief_prop),
            _ => None,
        });
        for key in [
            cadmpeg_ir::codec_name!("inventor:seam_option"),
            cadmpeg_ir::codec_name!("inventor:gap_measure"),
            cadmpeg_ir::codec_name!("inventor:relief_shape"),
        ] {
            assert!(
                !matches!(options.get(&key), Some(NativeOption::Text(_))),
                "unexpected text label for {key:?}: {:?}",
                options.get(&key)
            );
        }
    }
}
