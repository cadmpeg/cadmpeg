// SPDX-License-Identifier: Apache-2.0
//! Borrowed `THRU_CURVE` branch group serialization.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::borrowed_wires::ReferenceView;
use super::FeatureThruCurveConstructionBranchGroup;
use crate::om::thru_curve_branches::ThruCurveBranch;
use crate::om::thru_curve_state::ThruCurveBranchItems;
use cadmpeg_ir::native::bytes::NativeBytes;
use serde::ser::{SerializeMap, SerializeSeq};
use serde::Serialize;

struct StateLaneView<'a>(
    &'a ThruCurveBranchItems<(
        crate::om::reference_index::PayloadIndexToken,
        Option<String>,
    )>,
);

impl Serialize for StateLaneView<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            ThruCurveBranchItems::Standard(members) => {
                let len = members
                    .len()
                    .checked_add(4)
                    .ok_or_else(|| serde::ser::Error::custom("state_lane length overflow"))?;
                let zeros = [0_u8; 258];
                let bytes = zeros
                    .get(..len)
                    .ok_or_else(|| serde::ser::Error::custom("state_lane length exceeds bound"))?;
                NativeBytes::from(bytes).serialize(serializer)
            }
            ThruCurveBranchItems::Extended {
                values: [first, second],
                ..
            } => NativeBytes::from([
                0, 0, 0, 0, 1, 5, first[0], first[1], first[2], first[3], 1, 5, second[0],
                second[1], second[2], second[3], 0, 0,
            ])
            .serialize(serializer),
        }
    }
}

struct BranchView<'a> {
    ordinal: u32,
    branch: &'a ThruCurveBranch<Option<String>>,
    offset: u64,
}

impl Serialize for BranchView<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("ordinal", &self.ordinal)?;
        wire.serialize_entry("mode", &self.branch.mode)?;
        wire.serialize_entry("declared_count", &self.branch.members.declared_count())?;
        wire.serialize_entry("state_lane", &StateLaneView(&self.branch.members))?;
        let mut member_offsets = Vec::new();
        member_offsets
            .try_reserve_exact(self.branch.members.as_slice().len())
            .map_err(serde::ser::Error::custom)?;
        for position in self.branch.member_positions() {
            member_offsets.push(self.offset.checked_add(position).ok_or_else(|| {
                serde::ser::Error::custom("THRU_CURVE members.source_offset overflow")
            })?);
        }
        wire.serialize_entry(
            "members",
            &super::super::borrowed_wires::ReferenceMembersView {
                members: self.branch.members.as_slice(),
                offsets: || member_offsets.iter().copied(),
            },
        )?;
        let terminal_ordinal = self
            .branch
            .members
            .declared_count()
            .checked_sub(1)
            .ok_or_else(|| serde::ser::Error::custom("THRU_CURVE declared_count underflow"))?;
        let terminal_offset = self
            .branch
            .terminal_position()
            .and_then(|pos| self.offset.checked_add(pos))
            .ok_or_else(|| {
                serde::ser::Error::custom("THRU_CURVE terminal.source_offset overflow")
            })?;
        wire.serialize_entry(
            "terminal",
            &ReferenceView {
                ordinal: u32::from(terminal_ordinal),
                token: &self.branch.terminal.0,
                data_block: self.branch.terminal.1.as_deref(),
                source_offset: terminal_offset,
            },
        )?;
        wire.serialize_entry("suffix", &self.branch.suffix)?;
        wire.serialize_entry("source_offset", &self.offset)?;
        wire.end()
    }
}

struct BranchesView<'a>(&'a FeatureThruCurveConstructionBranchGroup);

impl Serialize for BranchesView<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let branches = self.0.frame.branches().as_slice();
        let mut sequence = serializer.serialize_seq(Some(branches.len()))?;
        for (ordinal, (branch, offset)) in branches
            .iter()
            .zip(self.0.frame.branch_offsets())
            .enumerate()
        {
            sequence.serialize_element(&BranchView {
                ordinal: u32::try_from(ordinal).map_err(serde::ser::Error::custom)?,
                branch,
                offset,
            })?;
        }
        sequence.end()
    }
}

impl Serialize for FeatureThruCurveConstructionBranchGroup {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_map(None)?;
        super::super::borrowed_wires::serialize_feature_header(
            &mut wire,
            &self.id,
            &self.operation_label,
        )?;
        wire.serialize_entry("declared_count", &self.frame.branches().declared_count())?;
        wire.serialize_entry("branches", &BranchesView(self))?;
        wire.serialize_entry("terminator", &self.frame.terminator())?;
        wire.serialize_entry("source_offset", &self.frame.offset())?;
        wire.end()
    }
}
