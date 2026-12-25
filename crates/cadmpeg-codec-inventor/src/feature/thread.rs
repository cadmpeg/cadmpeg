// SPDX-License-Identifier: Apache-2.0
//! Thread-definition text and exact nominal sizing.

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::PositiveLength;
use serde::{Deserialize, Serialize};

use super::{PmDcFeature, PmDcFeatureLabel};
use crate::reader::Cursor;
use crate::record_identity::{Located, RecordPayload};

pub(crate) const TYPE: [u8; 16] = [
    0x1f, 0x7e, 0x08, 0xa4, 0xd4, 0x11, 0x5f, 0x95, 0x60, 0x00, 0xc6, 0xa4, 0xca, 0xe1, 0xfb, 0xb0,
];
const MILLIMETRES_PER_INCH: f64 = 25.4;
/// Relative tolerance for stating the note's minor diameter as the bore
/// diameter.
const MINOR_DIAMETER_TOLERANCE: f64 = 1e-9;

/// Whether the thread-definition grammar of segment major version `version`
/// is read. Records whose payload does not consume exactly under the grammar
/// stay native, so one version admits every layout the grammar states.
pub(crate) const fn definition_version_supported(version: u8) -> bool {
    version >= 15
}

/// The segment major versions whose numeric sizing forms are measured.
const fn sizing_version_supported(version: u8) -> bool {
    matches!(version, 19 | 21)
}

pub(crate) type Definition = Located<DefinitionPayload>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DefinitionPayload {
    save_version_major: u8,
    pub(crate) header: super::PmDcLinkedHeader,
    nominal_size: String,
    designation: String,
    standard: String,
    controls: [u32; 6],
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
    let header = super::linked_header(&mut cursor, version)?;
    let nominal_size = cursor.utf16(ctx, "thread nominal size")?;
    let designation = cursor.utf16(ctx, "thread designation")?;
    let standard = cursor.utf16(ctx, "thread standard")?;
    let controls = cursor.u32_array("thread definition controls")?;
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
        controls,
        class,
        values,
    })
}

#[derive(Debug, PartialEq)]
struct Sizing {
    diameter: PositiveLength,
    pitch: PositiveLength,
}

#[derive(Default)]
pub(crate) struct Fields {
    pub(crate) diameter: Option<PositiveLength>,
    pub(crate) pitch: Option<PositiveLength>,
    pub(crate) standard: Option<NonBlankString>,
    pub(crate) designation: Option<NonBlankString>,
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
    }
}

/// The thread readings of a tapped hole's own thread note.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HoleThreadFields {
    /// The note's standard string.
    pub(crate) standard: Option<NonBlankString>,
    /// The note's designation string.
    pub(crate) designation: Option<NonBlankString>,
    /// The note's tolerance class string.
    pub(crate) class: Option<NonBlankString>,
    /// The minor diameter, stated only when the sixth table string equals
    /// the hole's diameter parameter.
    pub(crate) minor_diameter: Option<PositiveLength>,
    /// The pitch in millimetres, stated only when the eighth table string equals
    /// the designation's pitch or threads-per-inch value.
    pub(crate) pitch: Option<PositiveLength>,
}

impl HoleThreadFields {
    /// Whether the note exists but a reading failed its check and stays
    /// native.
    pub(crate) fn is_partial(&self) -> bool {
        self.standard.is_none() || self.minor_diameter.is_none() || self.pitch.is_none()
    }
}

/// The thread note a tapped hole owns. The minor diameter is the sixth table
/// string, stated only when it equals the hole's diameter parameter; the
/// pitch is the eighth table string, stated only when it equals the
/// designation's pitch or threads-per-inch value. Decimal texts accept
/// either decimal separator.
pub(crate) fn hole_fields(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    definitions: &[Definition],
    hole_diameter: PositiveLength,
) -> Option<HoleThreadFields> {
    let definition = definition(source, label, definitions, super::HOLE_CLASS_ID)?;
    let minor_diameter = decimal(&definition.values[5]).and_then(|value| {
        let tolerance = MINOR_DIAMETER_TOLERANCE * hole_diameter.get().max(1.0);
        if (value - hole_diameter.get()).abs() <= tolerance {
            PositiveLength::new(value)
        } else {
            None
        }
    });
    let pitch = decimal(&definition.values[7])
        .and_then(|count| designation_pitch(&definition.designation, count))
        .and_then(PositiveLength::new);
    Some(HoleThreadFields {
        standard: NonBlankString::new(definition.standard.clone()),
        designation: NonBlankString::new(definition.designation.clone()),
        class: NonBlankString::new(definition.class.clone()),
        minor_diameter,
        pitch,
    })
}

/// A positive decimal text that accepts either decimal separator.
fn decimal(text: &str) -> Option<f64> {
    let mut separator = false;
    let mut digits = 0usize;
    for byte in text.bytes() {
        match byte {
            b'0'..=b'9' => digits += 1,
            b'.' | b',' if !separator => separator = true,
            _ => return None,
        }
    }
    if digits == 0 {
        return None;
    }
    let value: f64 = text.replace(',', ".").parse().ok()?;
    (value.is_finite() && value > 0.0).then_some(value)
}

/// The number texts of a thread designation.
pub(crate) enum Designation<'a> {
    /// `M<diameter>x<pitch>`, in millimetres.
    Metric { diameter: &'a str, pitch: &'a str },
    /// `<size>-<count> <series>` of the `UNC` or `UNF` series, in inches and
    /// threads per inch.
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

/// The pitch in millimetres that a designation states when its count field
/// equals `count`. The count field holds the pitch for a metric designation
/// and the threads-per-inch value for a Unified designation.
fn designation_pitch(designation: &str, count: f64) -> Option<f64> {
    let (stated, pitch) = match Designation::read(designation)? {
        Designation::Metric { pitch, .. } => (pitch, count),
        Designation::Unified { count: stated, .. } => (stated, MILLIMETRES_PER_INCH / count),
    };
    (decimal(stated)? == count).then_some(pitch)
}

fn definition<'a>(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    definitions: &'a [Definition],
    owner_class: super::ClassId,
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
        let [zero, form, a, b, c, d] = self.controls;
        if !sizing_version_supported(self.save_version_major)
            || [zero, a, b, c, d] != [0; 5]
            || (self.save_version_major == 21
                && (self.standard != "ANSI Metric M Profile" || !matches!(form, 0x10ea | 0x10ee)))
        {
            return None;
        }
        let nominal = decimal(&self.nominal_size)?;
        let pitch = decimal(&self.values[7])?;
        let metric = (self.standard == "ANSI Metric M Profile"
            && matches!(form, 0x00ca | 0x10ca | 0x10ce | 0x10ea | 0x10ee))
            || (self.standard == "ISO Metric profile" && matches!(form, 0x00ca | 0x10ee));
        let unified = self.standard == "ANSI Unified Screw Threads" && form == 0x18f2;
        let (stated_nominal, stated_pitch, scale) = match Designation::read(&self.designation)? {
            Designation::Metric { diameter, pitch } if metric => {
                (decimal(diameter)?, decimal(pitch)?, None)
            }
            Designation::Unified { size, count } if unified => {
                let size = match size.split_once('/') {
                    Some((numerator, denominator)) => decimal(numerator)? / decimal(denominator)?,
                    None => decimal(size)?,
                };
                (size, decimal(count)?, Some(MILLIMETRES_PER_INCH))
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
        })
    }
}

pub(crate) fn partial_loss(count: usize) -> Option<cadmpeg_ir::report::loss::LossNote> {
    (count != 0).then(|| crate::loss::InventorLossCode::FeatureThreadDefinitionPartial.note(format!(
        "Transferred {count} Inventor thread annotation(s) with face selections that are native or historical; class, unresolved sizing, handedness, and termination operands remain native."
    )))
}

pub(crate) fn hole_partial_loss(count: usize) -> Option<cadmpeg_ir::report::loss::LossNote> {
    (count != 0).then(|| crate::loss::InventorLossCode::FeatureHoleThreadPartial.note(format!(
        "Transferred {count} Inventor tapped-hole thread note(s) with standard, designation, and class; a minor-diameter or pitch reading that fails its check remains native."
    )))
}

pub(crate) fn layout_native_loss(count: usize) -> Option<cadmpeg_ir::report::loss::LossNote> {
    (count != 0).then(|| crate::loss::InventorLossCode::FeatureThreadDefinitionLayoutNative.note(format!(
        "Retained {count} Inventor thread-definition record(s) whose payload does not consume exactly under the stated grammar; they stay native."
    )))
}

#[cfg(test)]
mod tests;
