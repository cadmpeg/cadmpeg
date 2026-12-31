// SPDX-License-Identifier: Apache-2.0
//! Borrowed surface branch references and suffix.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::borrowed_wires::{serialize_feature_header, ReferenceMembersView, ReferenceView};
use super::FeatureSurfaceConstructionBranch;
use serde::ser::SerializeMap;
use serde::Serialize;

impl Serialize for FeatureSurfaceConstructionBranch {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        let branch = &self.references;
        let terminal = branch.terminal();
        serialize_feature_header(&mut wire, &self.id, &self.operation_label)?;
        wire.serialize_entry("ordinal", &self.ordinal())?;
        wire.serialize_entry("family", &self.family)?;
        wire.serialize_entry("header_code", &self.header_code)?;
        wire.serialize_entry("mode", &branch.mode())?;
        wire.serialize_entry("declared_count", &branch.members().declared_count())?;
        wire.serialize_entry("witnessed", &branch.witnessed())?;
        wire.serialize_entry(
            "members",
            &ReferenceMembersView {
                members: branch.members().as_slice(),
                offsets: || branch.member_offsets(),
            },
        )?;
        let terminal_ordinal = branch
            .members()
            .declared_count()
            .checked_sub(1)
            .ok_or_else(|| serde::ser::Error::custom("surface branch declared_count underflow"))?;
        wire.serialize_entry(
            "terminal",
            &ReferenceView {
                ordinal: u32::from(terminal_ordinal),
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
