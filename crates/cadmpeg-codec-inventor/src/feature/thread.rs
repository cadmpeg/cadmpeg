// SPDX-License-Identifier: Apache-2.0
//! Thread-definition text and exact nominal sizing.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::PositiveLength;
use serde::{Deserialize, Serialize};

use super::PmDcFeature;
use crate::label::PmDcFeatureLabel;
use crate::reader::Cursor;
use crate::record_identity::{Located, RecordPayload};

pub(crate) const TYPE: [u8; 16] = [
    0x1f, 0x7e, 0x08, 0xa4, 0xd4, 0x11, 0x5f, 0x95, 0x60, 0x00, 0xc6, 0xa4, 0xca, 0xe1, 0xfb, 0xb0,
];
const MILLIMETRES_PER_INCH: f64 = cadmpeg_ir::design::units::UnitSymbol::In.canonical().0;
const MINOR_DIAMETER_TOLERANCE: f64 = 1e-9;

pub(crate) const fn definition_version_supported(version: u8) -> bool {
    version >= 15
}

const fn sizing_version_supported(version: u8) -> bool {
    matches!(version, 19 | 21)
}

pub(crate) type Definition = Located<DefinitionPayload>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DefinitionPayload {
    save_version_major: u8,
    pub(crate) header: crate::label::PmDcLinkedHeader,
    nominal_size: String,
    designation: String,
    standard: String,
    controls_prefix: [u32; 4],
    control_text: String,
    controls_suffix: u32,
    class: String,
    values: [String; 8],
}

impl RecordPayload for DefinitionPayload {
    const KIND: &'static str = "thread-definition";
}

pub(crate) fn parse(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<DefinitionPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = crate::label::linked_header(&mut cursor, version)?;
    let nominal_size = cursor.utf16(ctx, "thread nominal size")?;
    let designation = cursor.utf16(ctx, "thread designation")?;
    let standard = cursor.utf16(ctx, "thread standard")?;
    let controls_prefix = cursor.u32_array("thread definition controls prefix")?;
    let control_text = cursor.utf16(ctx, "thread definition control text")?;
    let controls_suffix = cursor.u32("thread definition controls suffix")?;
    let class = cursor.utf16(ctx, "thread class")?;
    let values = [
        cursor.utf16(ctx, "thread table value 0")?,
        cursor.utf16(ctx, "thread table value 1")?,
        cursor.utf16(ctx, "thread table value 2")?,
        cursor.utf16(ctx, "thread table value 3")?,
        cursor.utf16(ctx, "thread table value 4")?,
        cursor.utf16(ctx, "thread table value 5")?,
        cursor.utf16(ctx, "thread table value 6")?,
        cursor.utf16(ctx, "thread pitch or threads per inch")?,
    ];
    cursor.finish("thread definition")?;
    Ok(DefinitionPayload {
        save_version_major: version,
        header,
        nominal_size,
        designation,
        standard,
        controls_prefix,
        control_text,
        controls_suffix,
        class,
        values,
    })
}

#[derive(Debug, PartialEq)]
struct Sizing {
    diameter: PositiveLength,
    pitch: PositiveLength,
    decimal_comma_assumed: bool,
}

#[derive(Default)]
pub(crate) struct Fields {
    pub(crate) diameter: Option<PositiveLength>,
    pub(crate) pitch: Option<PositiveLength>,
    pub(crate) standard: Option<NonBlankString>,
    pub(crate) designation: Option<NonBlankString>,
    pub(crate) decimal_comma_assumed: bool,
}

pub(crate) fn fields(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    definitions: &[Definition],
) -> Fields {
    let Some(definition) = definition(source, label, definitions, super::THREAD_CLASS_ID) else {
        return Fields::default();
    };
    let sizing = definition.sizing();
    Fields {
        diameter: sizing.as_ref().map(|value| value.diameter),
        pitch: sizing.as_ref().map(|value| value.pitch),
        standard: NonBlankString::new(definition.standard.clone()),
        designation: NonBlankString::new(definition.designation.clone()),
        decimal_comma_assumed: sizing
            .as_ref()
            .is_some_and(|value| value.decimal_comma_assumed),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HoleThreadFields {
    pub(crate) standard: Option<NonBlankString>,
    pub(crate) designation: Option<NonBlankString>,
    pub(crate) class: Option<NonBlankString>,
    pub(crate) minor_diameter: Option<PositiveLength>,
    pub(crate) pitch: Option<PositiveLength>,
    pub(crate) decimal_comma_assumed: bool,
}

impl HoleThreadFields {
    pub(crate) fn is_partial(&self) -> bool {
        self.standard.is_none()
            || self.designation.is_none()
            || self.class.is_none()
            || self.minor_diameter.is_none()
            || self.pitch.is_none()
    }
}

pub(crate) fn hole_fields(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    definitions: &[Definition],
    hole_diameter: PositiveLength,
) -> Option<HoleThreadFields> {
    let definition = definition(source, label, definitions, super::HOLE_CLASS_ID)?;
    let scale = match Designation::read(&definition.designation) {
        Some(Designation::Unified { .. }) => MILLIMETRES_PER_INCH,
        _ => 1.0,
    };
    let mut ambiguous = false;
    let mut read = |text: &str| {
        let parsed = parse_decimal(text)?;
        ambiguous |= parsed.ambiguous_comma;
        Some(parsed.value)
    };
    let minor_diameter = read(&definition.values[5]).and_then(|value| {
        let value = value * scale;
        let tolerance = MINOR_DIAMETER_TOLERANCE * hole_diameter.get().max(1.0);
        if (value - hole_diameter.get()).abs() <= tolerance {
            PositiveLength::new(value)
        } else {
            None
        }
    });
    let pitch = read(&definition.values[7])
        .and_then(|count| {
            let (value, stated_ambiguous) = designation_pitch(&definition.designation, count)?;
            ambiguous |= stated_ambiguous;
            Some(value)
        })
        .and_then(PositiveLength::new);
    Some(HoleThreadFields {
        standard: NonBlankString::new(definition.standard.clone()),
        designation: NonBlankString::new(definition.designation.clone()),
        class: NonBlankString::new(definition.class.clone()),
        minor_diameter,
        pitch,
        decimal_comma_assumed: ambiguous,
    })
}

/// A positive finite decimal read from thread or hole-note text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Decimal {
    pub(crate) value: f64,
    /// True when the text used a comma followed by exactly three digits, which
    /// could be read as either a decimal separator or thousands grouping.
    pub(crate) ambiguous_comma: bool,
}

pub(crate) fn parse_decimal(text: &str) -> Option<Decimal> {
    let mut separator = None;
    let mut has_digit = false;
    for (index, byte) in text.bytes().enumerate() {
        match byte {
            b'0'..=b'9' => has_digit = true,
            b'.' | b',' if separator.is_none() => separator = Some((index, byte)),
            _ => return None,
        }
    }
    if !has_digit {
        return None;
    }
    let normalized = if matches!(separator, Some((_, b','))) {
        text.replace(',', ".")
    } else {
        text.to_owned()
    };
    let value: f64 = normalized.parse().ok()?;
    if !value.is_finite() || value <= 0.0 {
        return None;
    }
    let ambiguous_comma = matches!(
        separator,
        Some((index, b','))
            if index > 0
                && text
                    .len()
                    .checked_sub(index)
                    .and_then(|rest| rest.checked_sub(1))
                    == Some(3)
    );
    Some(Decimal {
        value,
        ambiguous_comma,
    })
}

#[cfg(test)]
fn decimal(text: &str) -> Option<f64> {
    parse_decimal(text).map(|parsed| parsed.value)
}

pub(crate) enum Designation<'a> {
    Metric { diameter: &'a str, pitch: &'a str },
    Unified { size: &'a str, count: &'a str },
}

impl<'a> Designation<'a> {
    pub(crate) fn read(text: &'a str) -> Option<Self> {
        if let Some(metric) = text.strip_prefix('M') {
            let (diameter, pitch) = metric.split_once('x')?;
            return Some(Self::Metric { diameter, pitch });
        }
        let (size, rest) = text.split_once('-')?;
        let (count, series) = rest.split_once(' ')?;
        matches!(series, "UNC" | "UNF").then_some(Self::Unified { size, count })
    }
}

fn designation_pitch(designation: &str, count: f64) -> Option<(f64, bool)> {
    let (stated, pitch) = match Designation::read(designation)? {
        Designation::Metric { pitch, .. } => (pitch, count),
        Designation::Unified { count: stated, .. } => (stated, MILLIMETRES_PER_INCH / count),
    };
    let stated = parse_decimal(stated)?;
    (stated.value == count).then_some((pitch, stated.ambiguous_comma))
}

fn definition<'a>(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    definitions: &'a [Definition],
    owner_class: crate::label::ClassId,
) -> Option<&'a Definition> {
    let owner = source.identity.record_ordinal.checked_add(1)?;
    let token = source.identity.segment_token.as_str();
    if label.class_id() != owner_class
        || label.identity.segment_token.as_str() != token
        || label.header.owner.index() != owner
        || !label.header.owner.qualified()
    {
        return None;
    }
    let mut candidates = definitions.iter().filter(|definition| {
        definition.identity.segment_token.as_str() == token
            && definition.header.owner.index() == owner
    });
    let definition = candidates.next()?;
    if candidates.next().is_some()
        || definition.identity.type_id.as_str() != crate::pmdc::type_id_string(TYPE)
        || !definition_version_supported(definition.save_version_major)
        || source.save_version_major != definition.save_version_major
        || label.save_version_major != definition.save_version_major
        || !definition.header.owner.qualified()
        || !definition.header.parent.qualified()
    {
        return None;
    }
    Some(definition)
}

impl DefinitionPayload {
    fn sizing(&self) -> Option<Sizing> {
        let [zero, form, a, b] = self.controls_prefix;
        if !sizing_version_supported(self.save_version_major)
            || [zero, a, b, self.controls_suffix] != [0; 4]
            || !self.control_text.is_empty()
            || (self.save_version_major == 21
                && (self.standard != "ANSI Metric M Profile" || !matches!(form, 0x10ea | 0x10ee)))
        {
            return None;
        }
        let mut ambiguous = false;
        let mut read = |text: &str| {
            let parsed = parse_decimal(text)?;
            ambiguous |= parsed.ambiguous_comma;
            Some(parsed.value)
        };
        let nominal = read(&self.nominal_size)?;
        let pitch = read(&self.values[7])?;
        let metric = (self.standard == "ANSI Metric M Profile"
            && matches!(form, 0x00ca | 0x10ca | 0x10ce | 0x10ea | 0x10ee))
            || (self.standard == "ISO Metric profile" && matches!(form, 0x00ca | 0x10ee));
        let unified = self.standard == "ANSI Unified Screw Threads" && form == 0x18f2;
        let (stated_nominal, stated_pitch, scale) = match Designation::read(&self.designation)? {
            Designation::Metric { diameter, pitch } if metric => {
                (read(diameter)?, read(pitch)?, None)
            }
            Designation::Unified { size, count } if unified => {
                let size = match size.split_once('/') {
                    Some((numerator, denominator)) => read(numerator)? / read(denominator)?,
                    None => read(size)?,
                };
                (size, read(count)?, Some(MILLIMETRES_PER_INCH))
            }
            _ => return None,
        };
        if stated_nominal != nominal || stated_pitch != pitch {
            return None;
        }
        let (diameter, pitch) = match scale {
            Some(inch) => (nominal * inch, inch / pitch),
            None => (nominal, pitch),
        };
        Some(Sizing {
            diameter: PositiveLength::new(diameter)?,
            pitch: PositiveLength::new(pitch)?,
            decimal_comma_assumed: ambiguous,
        })
    }
}

pub(crate) fn partial_loss(count: usize) -> Option<cadmpeg_ir::report::loss::LossNote> {
    crate::loss::InventorLossCode::FeatureThreadDefinitionPartial.counted(count, |count| format!(
        "Transferred {count} Inventor thread annotation(s); class, unresolved sizing, handedness, and termination operands remain native."
    ))
}

pub(crate) fn hole_partial_loss(count: usize) -> Option<cadmpeg_ir::report::loss::LossNote> {
    crate::loss::InventorLossCode::FeatureHoleThreadPartial.counted(count, |count| format!(
        "Transferred {count} Inventor tapped-hole thread note(s); a blank standard, designation, or class, or a minor-diameter or pitch reading that failed its check, stays native."
    ))
}

pub(crate) fn layout_native_loss(count: usize) -> Option<cadmpeg_ir::report::loss::LossNote> {
    crate::loss::InventorLossCode::FeatureThreadDefinitionLayoutNative.counted(count, |count| format!(
        "Retained {count} Inventor thread-definition record(s) whose payload does not consume exactly under the stated grammar; they stay native."
    ))
}

pub(crate) fn decimal_comma_loss(count: usize) -> Option<cadmpeg_ir::report::loss::LossNote> {
    crate::loss::InventorLossCode::FeatureThreadDecimalCommaAssumed.counted(count, |count| format!(
        "{count} Inventor thread definition(s) contained a comma followed by three digits; assumed decimal comma rather than thousands grouping."
    ))
}

#[cfg(test)]
mod tests;
