// SPDX-License-Identifier: Apache-2.0
//! Borrowed SWP104 branch and reference serialization.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::native::bytes::NativeBytes;

use super::super::borrowed_wires::{serialize_feature_header, ReferenceMembersView, ReferenceView};
use super::FeatureSwp104LeadingBranch;
use serde::ser::SerializeMap;
use serde::Serialize;

impl Serialize for FeatureSwp104LeadingBranch {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("parameter_class_index", &self.parameter_class_index)?;
        wire.serialize_entry("scalars", &self.scalars.map(|scalar| scalar.value().get()))?;
        wire.serialize_entry(
            "raw_scalars",
            &self.scalars.map(|scalar| NativeBytes::from(scalar.raw())),
        )?;
        wire.serialize_entry("leading_zero", &self.leading_zero)?;
        wire.serialize_entry("profile_class_index", &self.profile_class_index)?;
        wire.serialize_entry("declared_count", &self.members.declared_count())?;
        if let Some(count) = self.state_lane.witnessed_count() {
            wire.serialize_entry("witnessed_count", &count)?;
        }
        wire.serialize_entry("state_lane", &NativeBytes::from(self.state_lane.bytes()))?;
        wire.serialize_entry(
            "members",
            &ReferenceMembersView {
                members: self.members.as_slice(),
                offsets: || self.member_offsets(),
            },
        )?;
        let successor_ordinal = self
            .members
            .declared_count()
            .checked_sub(1)
            .ok_or_else(|| serde::ser::Error::custom("SWP104 declared_count underflow"))?;
        wire.serialize_entry(
            "successor",
            &ReferenceView {
                ordinal: u32::from(successor_ordinal),
                token: &self.successor.0,
                data_block: self.successor.1.as_deref(),
                source_offset: self.successor_offset,
            },
        )?;
        wire.serialize_entry("byte_len", &self.byte_len)?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.end()
    }
}
