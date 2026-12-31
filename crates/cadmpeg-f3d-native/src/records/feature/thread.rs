// SPDX-License-Identifier: Apache-2.0
//! Thread constructions, forms, diameters and nominal sizes.

use crate::layout::thread_compact_owned_scope_prefix as compact_owned;
use crate::layout::thread_extended_scope_prefix as extended_prefix;
use crate::layout::thread_owner_marked_scope_prefix as owner_prefix;
use crate::layout::thread_standard_scope_prefix as direct_prefix;
use crate::records::identity::Located;
use cadmpeg_ir::scalar::PositiveReal;
use serde::{Deserialize, Serialize, Serializer};
use std::num::NonZeroU32;

cadmpeg_core::named_optional_field!(
    deserialize_trailing_reference_offset,
    u64,
    "trailing_reference_offset"
);
cadmpeg_core::named_optional_field!(
    deserialize_trailing_reference_record_index,
    u32,
    "trailing_reference_record_index"
);
cadmpeg_core::named_optional_field!(deserialize_extended, DesignThreadExtended, "extended");
cadmpeg_core::named_optional_field!(deserialize_full_length, bool, "full_length");
cadmpeg_core::named_optional_field!(deserialize_right_handed, bool, "right_handed");
cadmpeg_core::named_optional_field!(deserialize_end, DesignThreadEnd, "end");

/// The end of its cylindrical face that a Thread measures its offset and
/// length from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignThreadEnd {
    High,
    Low,
}

impl DesignThreadEnd {
    pub const fn of_marker(byte: u8) -> Option<Self> {
        match byte {
            1 => Some(Self::High),
            2 => Some(Self::Low),
            _ => None,
        }
    }
}

/// Fields that the extended Thread prefix and its construction state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignThreadExtended {
    /// Whether the thread is external rather than internal.
    pub external: bool,
    /// Whether the thread is right-handed.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_right_handed"
    )]
    pub right_handed: Option<bool>,
    /// The end that the thread is measured from.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_end"
    )]
    pub end: Option<DesignThreadEnd>,
}
const SHORTEST_EXTENDED_CLASS_AND_COPY: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesignThreadForm {
    Standard,
    Compact(Option<Located<NonZeroU32>>),
    StandardLegacy,
    CompactLegacy,
    StandardCompact,
    StandardExtended,
    StandardOwnersLeading,
    StandardOwnersTrailing,
    CompactOwnersLeading,
    CompactOwnersTrailing,
    CompactExtended(Located<NonZeroU32>),
}

impl DesignThreadForm {
    pub const fn hole_reference(self) -> Option<Located<NonZeroU32>> {
        match self {
            Self::Compact(Some(reference)) | Self::CompactExtended(reference) => Some(reference),
            _ => None,
        }
    }

    pub fn designation_offset_holds(self, designation: u64, scope: u64, class: &str) -> bool {
        let Some(delta) = designation
            .checked_sub(scope)
            .and_then(|delta| usize::try_from(delta).ok())
        else {
            return false;
        };
        let after_class = |class_at: usize| {
            class
                .encode_utf16()
                .count()
                .checked_mul(2)
                .and_then(|width| class_at.checked_add(width))
                == Some(delta)
        };
        let direct_or_owner = after_class(direct_prefix::LEN) || after_class(owner_prefix::LEN);
        match self {
            Self::CompactOwnersLeading | Self::CompactOwnersTrailing => {
                after_class(compact_owned::LEN)
            }
            Self::CompactExtended(_) if direct_or_owner => true,
            Self::StandardExtended | Self::CompactExtended(_) => {
                delta >= extended_prefix::LEN + SHORTEST_EXTENDED_CLASS_AND_COPY
            }
            _ => direct_or_owner,
        }
    }

    pub fn reference_count_holds(self, count: usize) -> bool {
        count.is_multiple_of(2)
            && match self {
                Self::StandardExtended
                | Self::StandardOwnersLeading
                | Self::StandardOwnersTrailing
                | Self::CompactOwnersLeading
                | Self::CompactOwnersTrailing => count >= 4,
                Self::CompactExtended(_) => count >= 4,
                _ => count >= 2,
            }
    }

    pub fn owner_ordinals(
        self,
        scope: &super::scope::DesignParameterScope,
        owners: &[crate::records::parameters::DesignParameterOwner],
    ) -> Option<(usize, usize)> {
        let count = scope.reference_members().len();
        match self {
            Self::CompactOwnersTrailing | Self::StandardOwnersTrailing => {
                Some((count.checked_sub(2)?, count.checked_sub(1)?))
            }
            Self::CompactExtended(_) | Self::CompactOwnersLeading | Self::StandardOwnersLeading => {
                Some((0, 1))
            }
            Self::Standard | Self::StandardExtended => {
                let mut locals = std::collections::HashMap::new();
                for owner in scope.owners_among(owners) {
                    cadmpeg_core::decode::insert_unique(
                        &mut locals,
                        owner.record_index(),
                        owner.local_ordinal(),
                    );
                }
                let ordinal_of = |local_ordinal: u32| {
                    let mut ordinals = scope.reference_members().values().enumerate().filter_map(
                        |(ordinal, index)| {
                            (locals.get(index) == Some(&Some(local_ordinal))).then_some(ordinal)
                        },
                    );
                    let ordinal = ordinals.next()?;
                    ordinals.next().is_none().then_some(ordinal)
                };
                Some((ordinal_of(0)?, ordinal_of(1)?))
            }
            _ => None,
        }
    }

    pub fn owners_hold(
        self,
        scope: &super::scope::DesignParameterScope,
        owners: &[crate::records::parameters::DesignParameterOwner],
        full_length: Option<bool>,
    ) -> bool {
        if !matches!(
            self,
            Self::StandardExtended
                | Self::StandardOwnersLeading
                | Self::StandardOwnersTrailing
                | Self::CompactOwnersTrailing
                | Self::CompactExtended(_)
                | Self::CompactOwnersLeading
        ) {
            return true;
        }
        let Some((offset_ordinal, length_ordinal)) = self.owner_ordinals(scope, owners) else {
            return false;
        };
        let owner_at = |ordinal| {
            let index = scope.reference_members().values().nth(ordinal)?;
            scope.sole_owner_at(*index, owners)
        };
        match (owner_at(offset_ordinal), owner_at(length_ordinal)) {
            (Some(offset), Some(length)) => {
                let offset_value = offset.evaluated_value().get();
                let length_value = length.evaluated_value().get();
                offset.local_ordinal() == 0
                    && if matches!(
                        self,
                        Self::StandardExtended
                            | Self::StandardOwnersLeading
                            | Self::StandardOwnersTrailing
                            | Self::CompactExtended(_)
                    ) {
                        offset_value >= 0.0
                    } else {
                        offset_value == 0.0
                    }
                    && length.local_ordinal() == 1
                    && (length_value > 0.0 || (full_length == Some(true) && length_value == 0.0))
            }
            _ => false,
        }
    }

    pub fn extended_standard_face_groups(
        references: &[u32],
        owner_ordinals: (usize, usize),
    ) -> Vec<u32> {
        references
            .iter()
            .enumerate()
            .filter(|(ordinal, _)| *ordinal != owner_ordinals.0 && *ordinal != owner_ordinals.1)
            .map(|(_, reference)| *reference)
            .step_by(2)
            .collect()
    }

    pub fn scoped_face_groups(
        self,
        scope: &super::scope::DesignParameterScope,
        owners: &[crate::records::parameters::DesignParameterOwner],
    ) -> Vec<u32> {
        let references = scope
            .reference_members()
            .values()
            .copied()
            .collect::<Vec<_>>();
        match (self, self.owner_ordinals(scope, owners)) {
            (Self::StandardExtended, Some(ordinals)) => {
                Self::extended_standard_face_groups(&references, ordinals)
            }
            (Self::Standard, Some((offset, length))) => references
                .iter()
                .enumerate()
                .filter(|(ordinal, _)| *ordinal != offset && *ordinal != length)
                .map(|(_, reference)| *reference)
                .take(1)
                .collect(),
            _ => self.face_groups(&references),
        }
    }

    /// Whether `groups` are the face-selection groups that this form states in
    /// `scope`. The counted trailer of a standard-prefix form gives their count.
    pub fn face_groups_hold(
        self,
        groups: &[u32],
        scope: &super::scope::DesignParameterScope,
        owners: &[crate::records::parameters::DesignParameterOwner],
    ) -> bool {
        match self {
            Self::StandardLegacy | Self::StandardCompact => {
                !groups.is_empty()
                    && scope
                        .reference_members()
                        .values()
                        .step_by(2)
                        .take(groups.len())
                        .eq(groups)
            }
            _ => groups == self.scoped_face_groups(scope, owners),
        }
    }

    pub const fn face_reference_start(self) -> usize {
        match self {
            Self::CompactExtended(_) | Self::CompactOwnersLeading | Self::StandardOwnersLeading => {
                2
            }
            _ => 0,
        }
    }

    pub const fn has_standard_reference_table(&self) -> bool {
        match self {
            Self::Standard | Self::StandardLegacy | Self::StandardCompact => true,
            Self::Compact(_)
            | Self::CompactExtended(_)
            | Self::CompactLegacy
            | Self::CompactOwnersLeading
            | Self::CompactOwnersTrailing
            | Self::StandardExtended
            | Self::StandardOwnersLeading
            | Self::StandardOwnersTrailing => false,
        }
    }

    pub fn face_groups(self, references: &[u32]) -> Vec<u32> {
        match self {
            Self::StandardExtended => Vec::new(),
            Self::CompactOwnersTrailing | Self::StandardOwnersTrailing => references
                .len()
                .checked_sub(2)
                .and_then(|pairs| references.get(..pairs))
                .unwrap_or_default()
                .iter()
                .step_by(2)
                .copied()
                .collect(),
            _ if self.has_standard_reference_table() => {
                references.first().copied().into_iter().collect()
            }
            _ => references
                .iter()
                .skip(self.face_reference_start())
                .step_by(2)
                .copied()
                .collect(),
        }
    }
}

/// Exact form and size construction carried by a `Thread` scope.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "DesignThreadConstructionWire")]
pub struct DesignThreadConstruction {
    /// Standard, compact, or legacy construction form.
    pub form: DesignThreadForm,
    /// Thread class, such as `6g`, `6H`, or `2B`.
    pub class: cadmpeg_core::text::NonBlankString,
    /// Byte offset of the designation LP-UTF16 field.
    pub designation_offset: u64,
    /// Standard thread designation.
    pub designation: cadmpeg_core::text::NonBlankString,
    /// Validated nominal-size spelling; its numeric value is derived on read.
    pub nominal_size: DesignThreadNominalSize,
    /// Thread profile name.
    pub profile: cadmpeg_core::text::NonBlankString,
    /// Ordered physical thread diameters in Design length units.
    pub diameters: DesignThreadDiameters,
    /// Thread pitch in Design length units.
    pub pitch: PositiveReal,
    /// Whether the body geometry contains the helical form.
    pub modeled: bool,
    /// Thread profile angle between the flanks.
    pub angle: DesignThreadAngle,
    /// Ordered counted face-selection groups referenced by the scope.
    pub face_group_record_indices: Vec<u32>,
    /// The full-length flag: whether the thread runs along the full face length.
    pub full_length: Option<bool>,
    /// Side and hand of an extended prefix.
    pub extended: Option<DesignThreadExtended>,
}

impl DesignThreadConstruction {
    pub fn external(&self) -> Option<bool> {
        self.extended.as_ref().map(|value| value.external)
    }

    pub fn end(&self) -> Option<DesignThreadEnd> {
        if let Some(extended) = &self.extended {
            return extended.end;
        }
        DesignThreadEnd::of_marker(match self.form {
            DesignThreadForm::Standard
            | DesignThreadForm::StandardLegacy
            | DesignThreadForm::CompactLegacy
            | DesignThreadForm::CompactOwnersLeading => 1,
            DesignThreadForm::Compact(_)
            | DesignThreadForm::StandardCompact
            | DesignThreadForm::StandardExtended
            | DesignThreadForm::StandardOwnersLeading
            | DesignThreadForm::StandardOwnersTrailing
            | DesignThreadForm::CompactOwnersTrailing
            | DesignThreadForm::CompactExtended(_) => 2,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DesignThreadDiameters {
    major: PositiveReal,
    minor: PositiveReal,
    pitch: PositiveReal,
}

impl DesignThreadDiameters {
    pub fn new(major: f64, minor: f64, pitch: f64) -> Option<Self> {
        let major = PositiveReal::new(major)?;
        let minor = PositiveReal::new(minor)?;
        let pitch = PositiveReal::new(pitch)?;
        (minor.get() < pitch.get() && pitch.get() < major.get()).then_some(Self {
            major,
            minor,
            pitch,
        })
    }
    pub fn major(self) -> f64 {
        self.major.get()
    }
    pub fn minor(self) -> f64 {
        self.minor.get()
    }
    pub fn pitch(self) -> f64 {
        self.pitch.get()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignThreadNominalSize(String);

impl TryFrom<String> for DesignThreadNominalSize {
    type Error = String;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        if nominal_size_value(&text).is_none() {
            return Err(
                "nominal_size_text must encode a finite positive decimal, fraction, or numbered inch size"
                    .into(),
            );
        }
        Ok(Self(text))
    }
}

fn nominal_size_value(text: &str) -> Option<f64> {
    let text = numbered_size_decimal(text).unwrap_or(text);
    let value = match text.split_once('/') {
        None => text.parse::<f64>().ok()?,
        Some((numerator, denominator)) => {
            let numerator = numerator.parse::<u32>().ok().filter(|value| *value > 0)?;
            let denominator = denominator.parse::<u32>().ok().filter(|value| *value > 0)?;
            f64::from(numerator) / f64::from(denominator)
        }
    };
    (value.is_finite() && value > 0.0).then_some(value)
}

fn numbered_size_decimal(text: &str) -> Option<&str> {
    let (decimal, number) = text.strip_suffix(')')?.split_once("(#")?;
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if decimal.is_empty()
        || !decimal
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
        || decimal.bytes().filter(|byte| *byte == b'.').count() > 1
    {
        return None;
    }
    Some(decimal)
}

impl DesignThreadNominalSize {
    #[must_use]
    pub fn text(&self) -> &str {
        &self.0
    }

    pub fn value(&self) -> Option<f64> {
        nominal_size_value(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DesignThreadAngle(f64);

impl DesignThreadAngle {
    pub const SIXTY: Self = Self(60.0);

    pub fn new(degrees: f64) -> Option<Self> {
        (degrees.is_finite() && degrees > 0.0 && degrees < 180.0).then_some(Self(degrees))
    }

    pub fn degrees(self) -> f64 {
        self.0
    }
}

impl Serialize for DesignThreadConstruction {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let nominal_size = self
            .nominal_size
            .value()
            .ok_or_else(|| serde::ser::Error::custom("nominal_size_text is not a positive size"))?;
        let (form, trailing_reference) = match &self.form {
            DesignThreadForm::Standard => (DesignThreadFormWire::Standard, None),
            DesignThreadForm::Compact(reference) => {
                (DesignThreadFormWire::Compact, reference.as_ref())
            }
            DesignThreadForm::CompactExtended(reference) => {
                (DesignThreadFormWire::CompactExtended, Some(reference))
            }
            DesignThreadForm::StandardLegacy => (DesignThreadFormWire::StandardLegacy, None),
            DesignThreadForm::CompactLegacy => (DesignThreadFormWire::CompactLegacy, None),
            DesignThreadForm::StandardCompact => (DesignThreadFormWire::StandardCompact, None),
            DesignThreadForm::StandardExtended => (DesignThreadFormWire::StandardExtended, None),
            DesignThreadForm::StandardOwnersLeading => {
                (DesignThreadFormWire::StandardOwnersLeading, None)
            }
            DesignThreadForm::StandardOwnersTrailing => {
                (DesignThreadFormWire::StandardOwnersTrailing, None)
            }
            DesignThreadForm::CompactOwnersLeading => {
                (DesignThreadFormWire::CompactOwnersLeading, None)
            }
            DesignThreadForm::CompactOwnersTrailing => {
                (DesignThreadFormWire::CompactOwnersTrailing, None)
            }
        };
        DesignThreadConstructionWireRef {
            form,
            class: self.class.as_str(),
            designation_offset: self.designation_offset,
            designation: self.designation.as_str(),
            nominal_size_text: &self.nominal_size.0,
            nominal_size,
            profile: self.profile.as_str(),
            major_diameter: self.diameters.major(),
            minor_diameter: self.diameters.minor(),
            pitch: self.pitch.get(),
            pitch_diameter: self.diameters.pitch(),
            modeled: self.modeled,
            angle: self.angle.degrees(),
            trailing_reference_record_index: trailing_reference
                .map(|reference| reference.value.get()),
            trailing_reference_offset: trailing_reference.map(|reference| reference.offset),
            face_group_record_indices: &self.face_group_record_indices,
            full_length: self.full_length,
            extended: self.extended.as_ref(),
        }
        .serialize(serializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum DesignThreadFormWire {
    /// Standard prefix, construction marker, and trailer layout.
    Standard,
    /// Compact prefix, construction marker, and trailer layout.
    Compact,
    /// Standard prefix with the legacy construction marker.
    StandardLegacy,
    /// Compact prefix with the legacy construction marker.
    CompactLegacy,
    /// Standard prefix with the compact construction marker.
    StandardCompact,
    StandardExtended,
    StandardOwnersLeading,
    StandardOwnersTrailing,
    CompactOwnersLeading,
    CompactOwnersTrailing,
    CompactExtended,
}

crate::wire_forms::wire_forms! {
#[derive(Deserialize)]
struct DesignThreadConstructionWire;
#[derive(Serialize)]
struct DesignThreadConstructionWireRef<'a>;
{
    /// Standard, compact, or legacy construction form.
    form: DesignThreadFormWire,
    /// Thread class.
    class: String => &'a str,
    /// Byte offset of the designation LP-UTF16 field.
    designation_offset: u64,
    /// Standard thread designation.
    designation: String => &'a str,
    /// Exact nominal-size text interpreted into `nominal_size`.
    nominal_size_text: String => &'a str,
    /// Numeric nominal size interpreted by `profile`.
    nominal_size: f64,
    /// Thread profile name.
    profile: String => &'a str,
    /// Physical major diameter in Design length units.
    pub(super) major_diameter: f64,
    /// Physical minor diameter in Design length units.
    pub(super) minor_diameter: f64,
    /// Thread pitch in Design length units.
    pub(super) pitch: f64,
    /// Pitch diameter in Design length units.
    pub(super) pitch_diameter: f64,
    /// Whether the body geometry contains the helical form.
    modeled: bool,
    /// Thread profile angle between the flanks, in degrees.
    angle: f64,
    /// Record named by the reference-bearing compact trailer.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_trailing_reference_record_index"
    )]
    trailing_reference_record_index: Option<u32>,
    /// Byte offset of `trailing_reference_record_index`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_trailing_reference_offset"
    )]
    trailing_reference_offset: Option<u64>,
    /// Ordered counted face-selection groups referenced by the scope.
    face_group_record_indices: Vec<u32> => &'a [u32],
    /// The full-length flag: whether the thread runs along the full face length.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_full_length"
    )]
    full_length: Option<bool>,
    /// Side and hand of an extended prefix.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_extended"
    )]
    extended: Option<DesignThreadExtended> => Option<&'a DesignThreadExtended>,
}
}

impl TryFrom<DesignThreadConstructionWire> for DesignThreadConstruction {
    type Error = String;
    fn try_from(value: DesignThreadConstructionWire) -> Result<Self, Self::Error> {
        let nominal_size = DesignThreadNominalSize::try_from(value.nominal_size_text)?;
        if nominal_size
            .value()
            .ok_or("nominal_size_text must encode a positive size")?
            != value.nominal_size
        {
            return Err("nominal_size must match nominal_size_text".into());
        }
        let reference = match (
            value.trailing_reference_record_index,
            value.trailing_reference_offset,
        ) {
            (None, None) => None,
            (Some(value), Some(offset)) => Some(Located {
                value: NonZeroU32::new(value)
                    .ok_or("trailing_reference_record_index must be nonzero")?,
                offset,
            }),
            _ => return Err(
                "trailing_reference_record_index and trailing_reference_offset must occur together"
                    .into(),
            ),
        };
        let form = match (value.form, reference) {
            (DesignThreadFormWire::Compact, reference) => DesignThreadForm::Compact(reference),
            (DesignThreadFormWire::CompactExtended, Some(reference)) => {
                DesignThreadForm::CompactExtended(reference)
            }
            (DesignThreadFormWire::CompactExtended, None) => {
                return Err("compact_extended requires a trailing Hole reference".into());
            }
            (DesignThreadFormWire::Standard, None) => DesignThreadForm::Standard,
            (DesignThreadFormWire::StandardLegacy, None) => DesignThreadForm::StandardLegacy,
            (DesignThreadFormWire::CompactLegacy, None) => DesignThreadForm::CompactLegacy,
            (DesignThreadFormWire::StandardCompact, None) => DesignThreadForm::StandardCompact,
            (DesignThreadFormWire::StandardExtended, None) => DesignThreadForm::StandardExtended,
            (DesignThreadFormWire::StandardOwnersLeading, None) => {
                DesignThreadForm::StandardOwnersLeading
            }
            (DesignThreadFormWire::StandardOwnersTrailing, None) => {
                DesignThreadForm::StandardOwnersTrailing
            }
            (DesignThreadFormWire::CompactOwnersLeading, None) => {
                DesignThreadForm::CompactOwnersLeading
            }
            (DesignThreadFormWire::CompactOwnersTrailing, None) => {
                DesignThreadForm::CompactOwnersTrailing
            }
            _ => {
                return Err(
                    "trailing_reference_record_index is only valid for compact form".into(),
                );
            }
        };
        Ok(Self {
            form,
            class: cadmpeg_core::text::NonBlankString::new(value.class).ok_or("class must not be empty")?,
            designation_offset: value.designation_offset,
            designation: cadmpeg_core::text::NonBlankString::new(value.designation).ok_or("designation must not be empty")?,
            nominal_size,
            profile: cadmpeg_core::text::NonBlankString::new(value.profile).ok_or("profile must not be empty")?,
            diameters: DesignThreadDiameters::new(value.major_diameter, value.minor_diameter, value.pitch_diameter)
                .ok_or("major_diameter, minor_diameter, and pitch_diameter must be positive finite and strictly ordered")?,
            pitch: PositiveReal::new(value.pitch).ok_or("pitch must be positive finite")?,
            modeled: value.modeled,
            angle: DesignThreadAngle::new(value.angle)
                .ok_or("angle must be finite and strictly between 0 and 180 degrees")?,
            face_group_record_indices: value.face_group_record_indices,
            full_length: value.full_length,
            extended: value.extended,
        })
    }
}

#[cfg(test)]
mod tests;
