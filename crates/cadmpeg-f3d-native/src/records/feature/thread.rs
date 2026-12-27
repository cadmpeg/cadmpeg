// SPDX-License-Identifier: Apache-2.0
//! Thread constructions, layouts, diameters and nominal sizes.

use crate::records::identity::Located;
use cadmpeg_ir::design::options::Hand;
use cadmpeg_ir::scalar::PositiveReal;
use serde::{ser::SerializeStruct, Deserialize, Serialize, Serializer};
use std::collections::HashSet;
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
cadmpeg_core::named_optional_field!(deserialize_owners, DesignThreadOwners, "owners");
cadmpeg_core::named_optional_field!(deserialize_length_record_index, u32, "length_record_index");
cadmpeg_core::named_optional_field!(deserialize_offset_record_index, u32, "offset_record_index");

/// The end of its cylindrical face that a Thread measures its offset and
/// length from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignThreadEnd {
    High,
    Low,
}

impl DesignThreadEnd {
    /// The end that the second byte of the construction marker states.
    pub const fn of_marker(byte: u8) -> Option<Self> {
        match byte {
            1 => Some(Self::High),
            2 => Some(Self::Low),
            _ => None,
        }
    }
}

/// Whether a Thread record settles each member that is read from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignThreadLayout {
    /// The record has the layout of type version `5`.
    Stated,
    /// A member is read as in type version `5` in a record that does not
    /// settle it (DR-142).
    Assumed,
}

/// Where the face-selection groups of a Thread come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignThreadGroupSource {
    /// The group list of the record.
    Record,
    /// The group list of the record, which the reference table of the scope
    /// contradicts (DR-142).
    RecordAgainstTable,
    /// The reference table of the scope, in place of the record (DR-142).
    ReferenceTable,
}

/// The parameter-owner records that the trailer of a Thread scope names. A
/// member whose reference is null or does not read is absent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignThreadOwners {
    /// Record index of the length owner, which the record names first.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_length_record_index"
    )]
    pub length_record_index: Option<u32>,
    /// Record index of the offset owner, which the record names second.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_offset_record_index"
    )]
    pub offset_record_index: Option<u32>,
}

impl DesignThreadOwners {
    pub fn named(self) -> impl Iterator<Item = u32> {
        [self.length_record_index, self.offset_record_index]
            .into_iter()
            .flatten()
    }

    pub const fn both(self) -> bool {
        self.length_record_index.is_some() && self.offset_record_index.is_some()
    }
}

/// The construction that a `Thread` scope stores.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "DesignThreadConstructionWire")]
pub struct DesignThreadConstruction {
    /// Whether the thread is external rather than internal.
    pub external: bool,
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
    /// Whether the thread runs along the full face length.
    pub full_length: bool,
    /// The end that the thread is measured from.
    pub end: DesignThreadEnd,
    /// The Hole scope that the thread belongs to.
    pub hole: Option<Located<NonZeroU32>>,
    /// The length and offset owners.
    pub owners: DesignThreadOwners,
    /// Whether the record settles its members.
    pub layout: DesignThreadLayout,
    /// The turning sense that the record stores.
    pub hand: Hand,
    /// Where the face-selection groups come from.
    pub face_group_source: DesignThreadGroupSource,
    /// The face-selection groups, in selection order.
    pub face_group_record_indices: Vec<u32>,
}

impl DesignThreadConstruction {
    /// Whether the scope reference table lists each face-selection group that
    /// the construction names, and the construction names each group once.
    pub fn groups_hold(&self, scope: &super::scope::DesignParameterScope) -> bool {
        let table = scope.reference_members();
        let table = table.values().collect::<HashSet<_>>();
        let mut groups = HashSet::new();
        self.face_group_record_indices
            .iter()
            .all(|group| table.contains(group) && groups.insert(*group))
    }

    /// Whether `groups` are the face-selection groups that the construction
    /// names, in any order.
    pub fn names_the_groups(&self, groups: &[u32]) -> bool {
        self.face_group_record_indices
            .iter()
            .collect::<HashSet<_>>()
            == groups.iter().collect::<HashSet<_>>()
    }

    /// Whether a member is read as in type version `5` in a record that does not
    /// settle it (DR-142).
    pub fn layout_assumed(&self) -> bool {
        self.layout == DesignThreadLayout::Assumed
    }

    /// Whether the face-selection groups come from the scope reference table.
    pub fn groups_from_table(&self) -> bool {
        self.face_group_source == DesignThreadGroupSource::ReferenceTable
    }

    /// Whether the record and the reference table do not settle the groups.
    pub fn groups_assumed(&self) -> bool {
        self.face_group_source != DesignThreadGroupSource::Record
    }

    /// Whether the full length of an external thread with a Hole is read as in
    /// every other thread (DR-142).
    pub fn full_length_assumed(&self) -> bool {
        self.external && self.full_length && self.hole.is_some()
    }

    /// Whether the end is read as in type version `5` without a Hole (DR-142).
    pub fn end_assumed(&self) -> bool {
        self.layout_assumed() || self.hole.is_some()
    }

    /// Whether the record does not settle the turning sense: in an assumed
    /// layout, or for the helical faces of a thread with a Hole (DR-142).
    pub fn hand_assumed(&self) -> bool {
        self.layout_assumed() || (self.modeled && self.hole.is_some())
    }

    /// Whether the scope reference table lists one pair for each face-selection
    /// group and nothing else.
    pub fn table_lists_groups_alone(&self, scope: &super::scope::DesignParameterScope) -> bool {
        let groups = self.face_group_record_indices.len();
        groups != 0 && groups.checked_mul(2) == Some(scope.reference_members().len())
    }

    /// Whether the scope reference table lists each named owner, and each has a
    /// record of `scope` with a value that its member admits and, in the stated
    /// layout, the local ordinal of its member. A thread along the full face
    /// length can store length zero.
    pub fn owners_hold(
        &self,
        scope: &super::scope::DesignParameterScope,
        owners: &[crate::records::parameters::DesignParameterOwner],
    ) -> bool {
        let holds = |record_index, ordinal, zero_admitted: bool| {
            let Some(owner) = scope.sole_owner_at(record_index, owners) else {
                return false;
            };
            let value = owner.evaluated_value().get();
            (self.layout_assumed() || owner.local_ordinal() == ordinal)
                && (value > 0.0 || (zero_admitted && value >= 0.0))
                && scope.names_record(record_index)
        };
        let (length, offset) = (
            self.owners.length_record_index,
            self.owners.offset_record_index,
        );
        (length.is_none() || length != offset)
            && offset.is_none_or(|offset| holds(offset, 0, true))
            && length.is_none_or(|length| holds(length, 1, self.full_length))
    }
}

/// Positive finite thread diameters ordered from minor through pitch to major.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DesignThreadDiameters {
    major: PositiveReal,
    minor: PositiveReal,
    pitch: PositiveReal,
}

impl DesignThreadDiameters {
    /// Admit strictly ordered positive finite thread diameters.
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
    /// Physical major diameter in Design length units.
    pub fn major(self) -> f64 {
        self.major.get()
    }
    /// Physical minor diameter in Design length units.
    pub fn minor(self) -> f64 {
        self.minor.get()
    }
    /// Physical pitch diameter in Design length units.
    pub fn pitch(self) -> f64 {
        self.pitch.get()
    }
}

/// Original spelling of a finite positive nominal thread size.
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

/// The value of a positive finite decimal, or of a fraction `N/D` of two
/// positive integers.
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

/// The decimal of a numbered inch size `D(#N)`.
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

/// Thread profile angle between the flanks, in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DesignThreadAngle(f64);

impl DesignThreadAngle {
    /// The 60-degree profile angle.
    pub const SIXTY: Self = Self(60.0);

    /// Admit a finite angle strictly between zero and 180 degrees.
    pub fn new(degrees: f64) -> Option<Self> {
        (degrees.is_finite() && degrees > 0.0 && degrees < 180.0).then_some(Self(degrees))
    }

    /// The angle in degrees.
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
        let mut fields = serializer.serialize_struct(
            "DesignThreadConstructionWire",
            19 + 2 * usize::from(self.hole.is_some())
                + usize::from(self.owners.named().next().is_some()),
        )?;
        fields.serialize_field("external", &self.external)?;
        fields.serialize_field("class", self.class.as_str())?;
        fields.serialize_field("designation_offset", &self.designation_offset)?;
        fields.serialize_field("designation", self.designation.as_str())?;
        fields.serialize_field("nominal_size_text", &self.nominal_size.0)?;
        fields.serialize_field("nominal_size", &nominal_size)?;
        fields.serialize_field("profile", self.profile.as_str())?;
        fields.serialize_field("major_diameter", &self.diameters.major())?;
        fields.serialize_field("minor_diameter", &self.diameters.minor())?;
        fields.serialize_field("pitch", &self.pitch.get())?;
        fields.serialize_field("pitch_diameter", &self.diameters.pitch())?;
        fields.serialize_field("modeled", &self.modeled)?;
        fields.serialize_field("angle", &self.angle.degrees())?;
        fields.serialize_field("full_length", &self.full_length)?;
        if let Some(hole) = &self.hole {
            fields.serialize_field("trailing_reference_record_index", &hole.value.get())?;
            fields.serialize_field("trailing_reference_offset", &hole.offset)?;
        }
        if self.owners.named().next().is_some() {
            fields.serialize_field("owners", &self.owners)?;
        }
        fields.serialize_field("end", &self.end)?;
        fields.serialize_field("layout", &self.layout)?;
        fields.serialize_field("hand", &self.hand)?;
        fields.serialize_field("face_group_source", &self.face_group_source)?;
        fields.serialize_field("face_group_record_indices", &self.face_group_record_indices)?;
        fields.end()
    }
}

#[derive(Serialize, Deserialize)]
struct DesignThreadConstructionWire {
    /// Whether the thread is external rather than internal.
    external: bool,
    /// Thread class.
    class: String,
    /// Byte offset of the designation LP-UTF16 field.
    designation_offset: u64,
    /// Standard thread designation.
    designation: String,
    /// Exact nominal-size text interpreted into `nominal_size`.
    nominal_size_text: String,
    /// Numeric nominal size interpreted by `profile`.
    nominal_size: f64,
    /// Thread profile name.
    profile: String,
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
    /// Whether the thread runs along the full face length.
    full_length: bool,
    /// Record index of the Hole scope that the thread belongs to.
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
    /// The length and offset owners.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_owners"
    )]
    owners: Option<DesignThreadOwners>,
    /// The end that the thread is measured from.
    end: DesignThreadEnd,
    /// Whether the record settles its members.
    layout: DesignThreadLayout,
    /// The turning sense that the record stores.
    hand: Hand,
    /// Where the face-selection groups come from.
    face_group_source: DesignThreadGroupSource,
    /// The face-selection groups, in selection order.
    face_group_record_indices: Vec<u32>,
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
        let hole = match (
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
        Ok(Self {
            external: value.external,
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
            full_length: value.full_length,
            end: value.end,
            hole,
            owners: value.owners.unwrap_or_default(),
            layout: value.layout,
            hand: value.hand,
            face_group_source: value.face_group_source,
            face_group_record_indices: value.face_group_record_indices,
        })
    }
}

#[cfg(test)]
mod tests;
