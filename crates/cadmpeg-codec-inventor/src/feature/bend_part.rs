// SPDX-License-Identifier: Apache-2.0
//! Solid Bend Part operands retained on the native feature.

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::scalar::{Angle, Length};

use super::{PmDcFeature, PmDcFeaturePropertyKind, ProjectionIndex};

#[derive(Debug, PartialEq)]
struct BendPart {
    radius: Option<Length>,
    angle: Option<Angle>,
    arc_length: Option<Length>,
    controls: [Option<bool>; 4],
}

impl BendPart {
    fn options(&self) -> NativeOptions {
        let mut options = NativeOptions::new();
        for (key, value) in [
            (
                cadmpeg_ir::codec_name!("inventor:bend_radius"),
                self.radius
                    .map(|v| NativeOption::Length(Dimension::Literal(v))),
            ),
            (
                cadmpeg_ir::codec_name!("inventor:bend_angle"),
                self.angle
                    .map(|v| NativeOption::Angle(Dimension::Literal(v))),
            ),
            (
                cadmpeg_ir::codec_name!("inventor:bend_arc_length"),
                self.arc_length
                    .map(|v| NativeOption::Length(Dimension::Literal(v))),
            ),
        ] {
            if let Some(value) = value {
                options.insert(key, value);
            }
        }
        for (key, value) in [
            cadmpeg_ir::codec_name!("inventor:bend_control_4"),
            cadmpeg_ir::codec_name!("inventor:bend_side_flipped"),
            cadmpeg_ir::codec_name!("inventor:bend_control_6"),
            cadmpeg_ir::codec_name!("inventor:bend_control_7"),
        ]
        .into_iter()
        .zip(self.controls)
        {
            if let Some(value) = value {
                options.insert(key, NativeOption::Bool(Dimension::Literal(value)));
            }
        }
        options
    }
}

/// Count of property slots of the admitted form.
const SLOT_COUNT: usize = 10;

/// The first segment major version with the slot roles of section 13.13.
/// Versions 10 and 13 store a body-reference record in slot 8 and a null slot 3.
const FIRST_MAJOR: u8 = 14;

/// The form of the property vector, when it is not the admitted ten-slot form.
fn refused_form(source: &PmDcFeature) -> Option<String> {
    let marker = source.properties.marker();
    let slots = source.properties.references().len();
    let major = source.save_version_major;
    (marker != 2 || slots != SLOT_COUNT || major < FIRST_MAJOR).then(|| {
        format!(
            "the property vector has marker {marker}, {slots} slot(s), and segment major version {major}; the ten-slot roles are admitted for marker 2, {SLOT_COUNT} slots, and segment major version {FIRST_MAJOR} or later"
        )
    })
}

/// The loss of a solid Bend Part whose property vector is not the admitted form.
pub(super) fn refusal_note(reason: &str) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::InventorLossCode::FeatureBendPartOperandsNative.note(format!(
        "Retained a solid Bend Part natively without option records: {reason}."
    ))
}

/// The native options of a solid Bend Part, or the reason that its property
/// vector is not the admitted form.
pub(super) fn options(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> Result<Result<NativeOptions, String>, CodecError> {
    if let Some(reason) = refused_form(source) {
        return Ok(Err(reason));
    }
    admitted_options(source, index).map(Ok)
}

fn admitted_options(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> Result<NativeOptions, CodecError> {
    let controls = std::array::from_fn(|i| {
        let reference = source.properties.references().get(i + 4)?;
        let property = super::resolve_property(
            source.identity.segment_token.as_str(),
            reference.index(),
            index,
        )?;
        match property.kind {
            PmDcFeaturePropertyKind::Boolean { value, .. } => Some(value),
            _ => None,
        }
    });
    let operands = BendPart {
        radius: super::length_parameter(source, 1, index),
        angle: super::angle_parameter(source, 2, index),
        arc_length: super::length_parameter(source, 3, index),
        controls,
    };
    let records = [
        (cadmpeg_ir::codec_name!("inventor:bend_line_selection"), 0),
        (cadmpeg_ir::codec_name!("inventor:bend_body_selection"), 8),
    ]
    .into_iter()
    .filter_map(|(key, slot)| {
        let reference = source.properties.references().get(slot)?;
        let property = super::resolve_property(
            source.identity.segment_token.as_str(),
            reference.index(),
            index,
        )?;
        Some((key, property.id()))
    });
    let mut options = super::source_options::record_ids(records)?;
    let slots = source.properties.references();
    let mode = match (
        slots.get(2).and_then(|r| r.record_ordinal()),
        slots.get(3).and_then(|r| r.record_ordinal()),
    ) {
        (Some(_), None) => Some("angle"),
        (None, Some(_)) => Some("arc_length"),
        _ => None,
    };
    if let Some(mode) =
        mode.and_then(|value| cadmpeg_core::text::NonBlankString::new(value.to_owned()))
    {
        options.insert(
            cadmpeg_ir::codec_name!("inventor:bend_size_mode"),
            NativeOption::Text(Dimension::Literal(mode)),
        );
    }
    options.extend(operands.options());
    Ok(options)
}
