// SPDX-License-Identifier: Apache-2.0
//! Borrowed surface branch references and suffix.

use super::super::borrowed_wires::{serialize_references, ReferenceView};
use super::FeatureSurfaceConstructionBranch;
use serde::ser::SerializeMap;
use serde::Serialize;

struct MembersView<'a>(&'a FeatureSurfaceConstructionBranch);

impl Serialize for MembersView<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let branch = self.0;
        let members = branch.references.members().as_slice();
        serialize_references(
            serializer,
            members.len(),
            members
                .iter()
                .zip(branch.references.member_offsets())
                .map(|((token, data_block), offset)| (token, data_block.as_deref(), offset)),
        )
    }
}

impl Serialize for FeatureSurfaceConstructionBranch {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        let branch = &self.references;
        let terminal = branch.terminal();
        wire.serialize_entry("id", &self.id)?;
        wire.serialize_entry("operation_label", &self.operation_label)?;
        wire.serialize_entry("ordinal", &self.ordinal())?;
        wire.serialize_entry("family", &self.family)?;
        wire.serialize_entry("header_code", &self.header_code)?;
        wire.serialize_entry("mode", &branch.mode())?;
        wire.serialize_entry("declared_count", &branch.members().declared_count())?;
        wire.serialize_entry("witnessed", &branch.witnessed())?;
        wire.serialize_entry("members", &MembersView(self))?;
        wire.serialize_entry(
            "terminal",
            &ReferenceView {
                ordinal: u32::from(branch.members().declared_count() - 1),
                token: &terminal.0,
                data_block: terminal.1.as_deref(),
                source_offset: branch.terminal_offset(),
            },
        )?;
        wire.serialize_entry("suffix", branch.suffix())?;
        wire.serialize_entry("source_offset", &branch.offset())?;
        wire.end()
    }
}
