// SPDX-License-Identifier: Apache-2.0
//! Borrowed SWP104 branch and reference serialization.

use cadmpeg_ir::native::bytes::NativeBytes;

use super::super::borrowed_wires::{serialize_references, ReferenceView};
use super::FeatureSwp104LeadingBranch;
use serde::ser::SerializeMap;
use serde::Serialize;

struct MembersView<'a>(&'a FeatureSwp104LeadingBranch);

impl Serialize for MembersView<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let branch = self.0;
        serialize_references(
            serializer,
            branch.members.len(),
            branch
                .members
                .as_slice()
                .iter()
                .zip(branch.member_offsets())
                .map(|((token, data_block), offset)| (token, data_block.as_deref(), offset)),
        )
    }
}

impl Serialize for FeatureSwp104LeadingBranch {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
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
        wire.serialize_entry("members", &MembersView(self))?;
        wire.serialize_entry(
            "successor",
            &ReferenceView {
                ordinal: u32::from(self.members.declared_count() - 1),
                token: &self.successor.0,
                data_block: self.successor.1.as_deref(),
                source_offset: self.successor_offset(),
            },
        )?;
        wire.serialize_entry("byte_len", &self.byte_len())?;
        wire.serialize_entry("source_offset", &self.source_offset)?;
        wire.end()
    }
}
