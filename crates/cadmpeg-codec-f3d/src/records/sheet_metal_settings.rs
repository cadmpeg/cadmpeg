// SPDX-License-Identifier: Apache-2.0
//! Common settings carriers shared by sheet-metal feature families.

use super::identity::{Located, NativeRecordId};
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};
use serde::{Deserialize, Serialize};

pub(crate) const SETTINGS_GUID: &str = "E75C86D6-76D8-4F1F-BC16-AB8CB74958B0";
/// The versions of the settings type whose frame is known.
pub(crate) const SETTINGS_VERSIONS: std::ops::RangeInclusive<u32> = 1..=3;
pub(crate) const RULE_GUID: &str = "B42ED662-8999-4C1B-A744-759D1D446D55";
pub(crate) const PRESENTATION_GUID: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";
pub(crate) const PAIRED_GUID: &str = "CB844AB6-240D-4FC9-9C9F-3679DC896D6F";

/// A `ConvertToSheetMetal` scope.
pub(crate) const CONVERT_GUID: &str = "ACE707B5-1490-4837-A69A-724A92CEB69F";
/// A feature's own bend radius.
pub(crate) const BEND_RADIUS_GUID: &str = "9C4242C5-68AE-4C93-B839-AA1989258D06";
/// A feature's own bend relief.
pub(crate) const RELIEF_GUID: &str = "7C03CB51-CA81-4670-9B00-1A7C08692A8D";
/// A feature's own corner shape.
pub(crate) const CORNER_GUID: &str = "26B67EF0-ACDA-4DCD-A34C-F7E2BEBE1B76";

const CONVERT_SLOT: usize = 0;
const BEND_RADIUS_SLOT: usize = 1;
const BEND_RADIUS_MASK: u32 = 4;
/// Each optional slot of a known role, the type of the record it names, and
/// the mask bits that a present slot sets.
const SLOT_ROLES: [(usize, &str, u32); 4] = [
    (CONVERT_SLOT, CONVERT_GUID, 0),
    (BEND_RADIUS_SLOT, BEND_RADIUS_GUID, BEND_RADIUS_MASK),
    (2, RELIEF_GUID, 0xf0),
    (8, CORNER_GUID, 0x700),
];

/// Whether only slots of a known role are present, each names a record of its
/// type, and `mask` is the union of their mask bits.
pub(crate) fn slot_roles_hold(
    mask: u32,
    slots: &[Option<u64>],
    is_type: impl Fn(u64, &str) -> bool,
) -> bool {
    let mut expected = 0;
    for (slot, record) in slots.iter().enumerate() {
        let Some(record) = *record else { continue };
        let role = SLOT_ROLES.iter().find(|(known, ..)| *known == slot);
        let Some((_, guid, bits)) = role else {
            return false;
        };
        if !is_type(record, guid) {
            return false;
        }
        expected |= bits;
    }
    mask == expected
}

/// The bytes that an inline type GUID adds to a local reference.
const INLINE_TYPE_WIDTH: u64 = 40;

/// The version fixes the number of optional input references.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "version", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DesignSheetMetalSettingsInputs {
    V1 {
        slots: [Option<u64>; 6],
        /// The number of local references of the primary frame that carry an
        /// inline type GUID.
        inline_types: u32,
    },
    V2 {
        slots: [Option<u64>; 7],
    },
    V3 {
        slots: [Option<u64>; 9],
        rule_reference_tail: V3RuleReferenceTail,
    },
}

/// Exact suffix bytes; their control meaning is unassigned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum V3RuleReferenceTail {
    #[serde(rename = "0000")]
    ZeroPair,
    #[serde(rename = "010000")]
    OneZeroPair,
}

impl DesignSheetMetalSettingsInputs {
    pub(crate) fn version(&self) -> u32 {
        match self {
            Self::V1 { .. } => 1,
            Self::V2 { .. } => 2,
            Self::V3 { .. } => 3,
        }
    }
    pub(crate) fn slots(&self) -> &[Option<u64>] {
        match self {
            Self::V1 { slots, .. } => slots,
            Self::V2 { slots } => slots,
            Self::V3 { slots, .. } => slots,
        }
    }
    /// Bytes of the optional reference run.
    pub(crate) fn optional_width(&self) -> u64 {
        self.slots()
            .iter()
            .map(|slot| if slot.is_some() { 11 } else { 1 })
            .sum()
    }
    /// Bytes of the inline type GUIDs that the primary frame holds.
    pub(crate) fn inline_type_width(&self) -> u64 {
        match self {
            Self::V1 { inline_types, .. } => u64::from(*inline_types) * INLINE_TYPE_WIDTH,
            Self::V2 { .. } | Self::V3 { .. } => 0,
        }
    }
    pub(crate) fn rule_reference_tail_width(&self) -> u64 {
        match self {
            Self::V1 { .. } | Self::V2 { .. } => 4,
            Self::V3 {
                rule_reference_tail: V3RuleReferenceTail::ZeroPair,
                ..
            } => 2,
            Self::V3 {
                rule_reference_tail: V3RuleReferenceTail::OneZeroPair,
                ..
            } => 3,
        }
    }
}

/// The gap, relief and corner values of a sheet-metal rule, lengths in
/// centimetres.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignRuleReliefs {
    pub(crate) three_bend_shape: u32,
    pub(crate) three_bend_radius: FiniteReal,
    pub(crate) depth: FiniteReal,
    pub(crate) remnant: FiniteReal,
    pub(crate) shape: u32,
    pub(crate) width: FiniteReal,
    pub(crate) two_bend_placement: u32,
    pub(crate) two_bend_shape: u32,
    pub(crate) two_bend_size: FiniteReal,
    /// The miter, rip and seam gap.
    pub(crate) gap: FiniteReal,
    /// Whether the place of the gap is taken from the other version-1 tail.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) gap_assumed: bool,
}

/// An exact common settings frame. Unassigned slots and mask bits stay native.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "DesignSheetMetalSettingsWire")]
pub(crate) struct DesignSheetMetalSettings {
    id: NativeRecordId,
    pub(crate) record_index: u64,
    pub(crate) byte_offset: u64,
    pub(crate) paired_byte_offset: u64,
    pub(crate) mask: u32,
    pub(crate) inputs: DesignSheetMetalSettingsInputs,
    pub(crate) rule_record_index: u64,
    pub(crate) presentation_record_index: u64,
    pub(crate) owner_record_index: u64,
    pub(crate) context_record_index: u64,
    /// The rule record's sheet thickness in centimetres, when its leading
    /// entry is the `Thickness` value.
    pub(crate) rule_thickness: Option<cadmpeg_ir::scalar::PositiveReal>,
    /// Byte offset of `rule_thickness`.
    pub(crate) rule_thickness_offset: Option<u64>,
    /// The rule record's inside bend radius in centimetres.
    pub(crate) rule_bend_radius: Option<Located<NonNegativeReal>>,
    /// The K factor of the rule's linear bend allowance.
    pub(crate) rule_k_factor: Option<Located<FiniteReal>>,
    /// The display name of the rule.
    pub(crate) rule_name: Option<String>,
    pub(crate) rule_reliefs: Option<DesignRuleReliefs>,
    /// Whether the rule's bend radius, K factor and reliefs come from a version-0 rule,
    /// or its thickness from a rule of a version above 1.
    pub(crate) rule_values_assumed: bool,
    /// Whether the version-3 frame closes only with its mask before its
    /// optional references.
    pub(crate) mask_order_assumed: bool,
    /// Whether the slots, their record types and the mask do not agree with
    /// the known slot roles.
    pub(crate) slot_roles_assumed: bool,
}

cadmpeg_core::named_optional_field!(
    deserialize_rule_thickness,
    cadmpeg_ir::scalar::PositiveReal,
    "rule_thickness"
);
cadmpeg_core::named_optional_field!(
    deserialize_rule_thickness_offset,
    u64,
    "rule_thickness_offset"
);

cadmpeg_core::named_optional_field!(
    deserialize_rule_bend_radius,
    Located<NonNegativeReal>,
    "rule_bend_radius"
);
cadmpeg_core::named_optional_field!(
    deserialize_rule_k_factor,
    Located<FiniteReal>,
    "rule_k_factor"
);
cadmpeg_core::named_optional_field!(deserialize_rule_name, String, "rule_name");
cadmpeg_core::named_optional_field!(deserialize_rule_reliefs, DesignRuleReliefs, "rule_reliefs");

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignSheetMetalSettingsWire {
    pub(crate) id: String,
    pub(crate) record_index: u64,
    pub(crate) byte_offset: u64,
    pub(crate) paired_byte_offset: u64,
    pub(crate) mask: u32,
    pub(crate) inputs: DesignSheetMetalSettingsInputs,
    pub(crate) rule_record_index: u64,
    pub(crate) presentation_record_index: u64,
    pub(crate) owner_record_index: u64,
    pub(crate) context_record_index: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_rule_thickness"
    )]
    pub(crate) rule_thickness: Option<cadmpeg_ir::scalar::PositiveReal>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_rule_thickness_offset"
    )]
    pub(crate) rule_thickness_offset: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_rule_bend_radius"
    )]
    pub(crate) rule_bend_radius: Option<Located<NonNegativeReal>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_rule_k_factor"
    )]
    pub(crate) rule_k_factor: Option<Located<FiniteReal>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_rule_name"
    )]
    pub(crate) rule_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_rule_reliefs"
    )]
    pub(crate) rule_reliefs: Option<DesignRuleReliefs>,
    #[serde(default)]
    pub(crate) rule_values_assumed: bool,
    #[serde(default)]
    pub(crate) mask_order_assumed: bool,
    #[serde(default)]
    pub(crate) slot_roles_assumed: bool,
}

impl DesignSheetMetalSettings {
    /// Whether the feature overrides the bend radius of its rule.
    pub(crate) fn overrides_bend_radius(&self) -> bool {
        let bundle = self.inputs.slots().get(BEND_RADIUS_SLOT);
        self.mask & BEND_RADIUS_MASK != 0 || bundle.is_some_and(Option::is_some)
    }
    /// The conversion that made the sheet-metal body of the feature.
    pub(crate) fn converted_by(&self) -> Option<u64> {
        self.inputs.slots().get(CONVERT_SLOT).copied().flatten()
    }
    pub(crate) fn id(&self) -> &str {
        self.id.text()
    }
    pub(crate) fn record_references(&self) -> impl Iterator<Item = u64> + '_ {
        std::iter::once(self.record_index)
            .chain(self.inputs.slots().iter().flatten().copied())
            .chain([
                self.rule_record_index,
                self.presentation_record_index,
                self.owner_record_index,
                self.context_record_index,
            ])
    }
}

impl TryFrom<DesignSheetMetalSettingsWire> for DesignSheetMetalSettings {
    type Error = String;
    fn try_from(wire: DesignSheetMetalSettingsWire) -> Result<Self, Self::Error> {
        if wire.paired_byte_offset <= wire.byte_offset {
            return Err("settings paired header must follow the primary header".into());
        }
        if wire.mask_order_assumed && wire.inputs.version() != 3 {
            return Err("only version-3 settings have an assumed mask order".into());
        }
        let id =
            NativeRecordId::try_f3d_new(wire.id, "design-sheet-metal-settings", wire.byte_offset)?;
        if !id.stream().ends_with("/BulkStream.dat") {
            return Err("settings identity must name its containing BulkStream".into());
        }
        Ok(Self {
            id,
            record_index: wire.record_index,
            byte_offset: wire.byte_offset,
            paired_byte_offset: wire.paired_byte_offset,
            mask: wire.mask,
            inputs: wire.inputs,
            rule_record_index: wire.rule_record_index,
            presentation_record_index: wire.presentation_record_index,
            owner_record_index: wire.owner_record_index,
            context_record_index: wire.context_record_index,
            rule_thickness: wire.rule_thickness,
            rule_thickness_offset: wire.rule_thickness_offset,
            rule_bend_radius: wire.rule_bend_radius,
            rule_k_factor: wire.rule_k_factor,
            rule_name: wire.rule_name,
            rule_reliefs: wire.rule_reliefs,
            rule_values_assumed: wire.rule_values_assumed,
            mask_order_assumed: wire.mask_order_assumed,
            slot_roles_assumed: wire.slot_roles_assumed,
        })
    }
}
#[derive(Serialize)]
struct DesignSheetMetalSettingsWireRef<'a> {
    id: &'a str,
    record_index: u64,
    byte_offset: u64,
    paired_byte_offset: u64,
    mask: u32,
    inputs: &'a DesignSheetMetalSettingsInputs,
    rule_record_index: u64,
    presentation_record_index: u64,
    owner_record_index: u64,
    context_record_index: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    rule_thickness: Option<cadmpeg_ir::scalar::PositiveReal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rule_thickness_offset: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rule_bend_radius: Option<Located<NonNegativeReal>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rule_k_factor: Option<Located<FiniteReal>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rule_name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rule_reliefs: Option<DesignRuleReliefs>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    rule_values_assumed: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    mask_order_assumed: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    slot_roles_assumed: bool,
}
impl Serialize for DesignSheetMetalSettings {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DesignSheetMetalSettingsWireRef {
            id: self.id(),
            record_index: self.record_index,
            byte_offset: self.byte_offset,
            paired_byte_offset: self.paired_byte_offset,
            mask: self.mask,
            inputs: &self.inputs,
            rule_record_index: self.rule_record_index,
            presentation_record_index: self.presentation_record_index,
            owner_record_index: self.owner_record_index,
            context_record_index: self.context_record_index,
            rule_thickness: self.rule_thickness,
            rule_thickness_offset: self.rule_thickness_offset,
            rule_bend_radius: self.rule_bend_radius,
            rule_k_factor: self.rule_k_factor,
            rule_name: self.rule_name.as_deref(),
            rule_reliefs: self.rule_reliefs,
            rule_values_assumed: self.rule_values_assumed,
            mask_order_assumed: self.mask_order_assumed,
            slot_roles_assumed: self.slot_roles_assumed,
        }
        .serialize(serializer)
    }
}
rewrite_native_record!(DesignSheetMetalSettings, []; {id, record_index, byte_offset, paired_byte_offset, mask, inputs, rule_record_index, presentation_record_index, owner_record_index, context_record_index, rule_thickness, rule_thickness_offset, rule_bend_radius, rule_k_factor, rule_name, rule_reliefs, rule_values_assumed, mask_order_assumed, slot_roles_assumed});
rewrite_native_scalar!(DesignSheetMetalSettingsInputs);
rewrite_native_scalar!(DesignRuleReliefs);

#[cfg(test)]
mod tests;
