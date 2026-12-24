// SPDX-License-Identifier: Apache-2.0
//! Leading SWP104 frame with positions derived from its serialized fields.

use cadmpeg_ir::native::bytes::NativeBytes;

use super::branch_reference::{check_references, BranchReference, Target};
use crate::om::{
    branch_items::BranchItems, reference_index::PayloadIndexToken, scalar::ShiftedBinary64,
    swp104_state::Swp104StateLane, Swp104PayloadLeadingBranch,
};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU8;

mod borrowed_wires;

/// Exact leading construction branch in a `SWP104` payload.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "FeatureSwp104LeadingBranchWire")]
pub(in crate::native) struct FeatureSwp104LeadingBranch {
    /// Globally unique leading-branch identity.
    id: String,
    /// Owning `SWP104` operation label.
    operation_label: String,
    /// One-based parameter-class index in the owning OM section.
    parameter_class_index: NonZeroU8,
    /// Four finite shifted-binary64 values in serialized order.
    scalars: [ShiftedBinary64; 4],
    /// Whether one zero byte precedes the profile-class index.
    leading_zero: bool,
    /// One-based profile-class index in the owning OM section.
    profile_class_index: NonZeroU8,
    /// Exact state lane preceding the successor marker.
    state_lane: Swp104StateLane,
    /// Ordered member column references.
    members: BranchItems<Target>,
    /// Successor column reference.
    successor: Target,
    /// Absolute source offset of the parameter-class index.
    source_offset: u64,
}

impl FeatureSwp104LeadingBranch {
    pub(super) fn from_source(
        id: String,
        operation_label: String,
        source_offset: u64,
        branch: Swp104PayloadLeadingBranch,
        resolve: impl Fn(PayloadIndexToken) -> Option<String>,
    ) -> Option<Self> {
        source_offset.checked_add(cadmpeg_core::decode::u64_from_index(branch.byte_len()))?;
        let reference = |token| (token, resolve(token));
        Some(Self {
            id,
            operation_label,
            source_offset,
            parameter_class_index: branch.parameter_class_index,
            scalars: branch.scalars,
            leading_zero: branch.leading_zero,
            profile_class_index: branch.profile_class_index,
            state_lane: branch.state_lane,
            members: branch.members.map_indexed(|_, item| reference(item)),
            successor: reference(branch.successor),
        })
    }

    /// The source offset of each member reference, in serialized order.
    fn member_offsets(&self) -> impl Iterator<Item = u64> + '_ {
        let mut at = self.source_offset + self.members_position();
        self.members.as_slice().iter().map(move |(token, _)| {
            let offset = at;
            at += token_len(*token);
            offset
        })
    }

    fn successor_offset(&self) -> u64 {
        self.source_offset + self.successor_position()
    }

    fn members_position(&self) -> u64 {
        40 + u64::from(self.leading_zero)
    }

    fn successor_position(&self) -> u64 {
        let members = self.members.as_slice().iter();
        self.members_position()
            + members.map(|(token, _)| token_len(*token)).sum::<u64>()
            + cadmpeg_core::decode::u64_from_index(self.state_lane.byte_len())
            + 3
    }

    fn byte_len(&self) -> u64 {
        self.successor_position() + token_len(self.successor.0) + 1
    }
}

fn token_len(token: PayloadIndexToken) -> u64 {
    cadmpeg_core::decode::u64_from_index(token.raw().len())
}

#[derive(Serialize, Deserialize)]
struct FeatureSwp104LeadingBranchWire {
    id: String,
    operation_label: String,
    parameter_class_index: NonZeroU8,
    scalars: [f64; 4],
    raw_scalars: [NativeBytes<[u8; 8]>; 4],
    leading_zero: bool,
    profile_class_index: NonZeroU8,
    declared_count: u8,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_witnessed_count"
    )]
    witnessed_count: Option<u8>,
    state_lane: NativeBytes<Vec<u8>>,
    members: Vec<BranchReference>,
    successor: BranchReference,
    byte_len: u64,
    source_offset: u64,
}

#[cfg(test)]
impl From<FeatureSwp104LeadingBranch> for FeatureSwp104LeadingBranchWire {
    fn from(value: FeatureSwp104LeadingBranch) -> Self {
        let byte_len = value.byte_len();
        let reference =
            |(ordinal, (token, data_block)): (u32, Target), source_offset| BranchReference {
                ordinal,
                token,
                data_block,
                source_offset,
            };
        let last = u32::from(value.members.declared_count() - 1);
        let successor = reference((last, value.successor.clone()), value.successor_offset());
        let declared_count = value.members.declared_count();
        let members = (0..)
            .zip(value.members.as_slice().iter().cloned())
            .zip(value.member_offsets())
            .map(|(target, offset)| reference(target, offset))
            .collect();
        Self {
            id: value.id,
            operation_label: value.operation_label,
            parameter_class_index: value.parameter_class_index,
            scalars: value.scalars.map(|scalar| scalar.value().get()),
            raw_scalars: (value.scalars.map(ShiftedBinary64::raw)).map(Into::into),
            leading_zero: value.leading_zero,
            profile_class_index: value.profile_class_index,
            declared_count,
            witnessed_count: value.state_lane.witnessed_count(),
            state_lane: (value.state_lane.bytes().to_vec()).into(),
            members,
            successor,
            byte_len,
            source_offset: value.source_offset,
        }
    }
}

impl TryFrom<FeatureSwp104LeadingBranchWire> for FeatureSwp104LeadingBranch {
    type Error = String;
    fn try_from(mut wire: FeatureSwp104LeadingBranchWire) -> Result<Self, Self::Error> {
        if !Swp104PayloadLeadingBranch::consecutive_column_indices(
            wire.members
                .iter()
                .chain(std::iter::once(&wire.successor))
                .map(|item| item.token),
        ) {
            return Err(
                "members and successor must be non-null consecutive column indices".to_owned(),
            );
        }
        let [a, b, c, d] = std::array::from_fn::<_, 4, _>(|i| {
            ShiftedBinary64::from_wire(wire.scalars[i], *wire.raw_scalars[i])
        });
        let members = wire
            .members
            .iter_mut()
            .map(BranchReference::take_target)
            .collect();
        let branch = Self {
            id: wire.id,
            operation_label: wire.operation_label,
            parameter_class_index: wire.parameter_class_index,
            scalars: [a?, b?, c?, d?],
            leading_zero: wire.leading_zero,
            profile_class_index: wire.profile_class_index,
            state_lane: Swp104StateLane::from_parts(
                wire.witnessed_count,
                wire.state_lane.into_inner(),
            )?,
            members: BranchItems::new(members).map_err(|error| format!("members: {error}"))?,
            successor: wire.successor.take_target(),
            source_offset: wire.source_offset,
        };
        let byte_len = branch.byte_len();
        branch
            .source_offset
            .checked_add(byte_len)
            .ok_or("source_offset overflow")?;
        check_references(
            wire.declared_count,
            &wire.members,
            ("successor", &wire.successor),
            branch.member_offsets(),
            branch.successor_offset(),
        )?;
        if wire.byte_len != byte_len {
            return Err("byte_len does not match serialized frame length".to_owned());
        }
        Ok(branch)
    }
}

#[cfg(test)]
mod tests {
    // Source frames are explicit; wire assertions exercise derived positions.
    use super::FeatureSwp104LeadingBranch;
    use cadmpeg_core::serde_erase::json;

    fn from_source_for_test(
        id: String,
        operation_label: String,
        source_offset: u64,
        branch: crate::om::Swp104PayloadLeadingBranch,
        resolve: impl Fn(crate::om::reference_index::PayloadIndexToken) -> Option<String>,
    ) -> Option<FeatureSwp104LeadingBranch> {
        FeatureSwp104LeadingBranch::from_source(id, operation_label, source_offset, branch, resolve)
    }

    #[test]
    fn source_frames_derive_native_positions_for_all_optional_lanes() {
        for leading_zero in [false, true] {
            for witnessed_count in [None, Some(2_u8), Some(255)] {
                for member_count in [1_u8, 254] {
                    let mut payload = vec![33, 0, 0, 1, 0];
                    for _ in 0..4 {
                        payload.extend([47, 164, 122, 225, 71, 174, 20, 123]);
                    }
                    if leading_zero {
                        payload.push(0);
                    }
                    payload.extend([35, 1, member_count + 1]);
                    for ordinal in 0..member_count {
                        let index = 255 - (member_count - 1 - ordinal);
                        payload.extend([240, index]);
                    }
                    if let Some(count) = witnessed_count {
                        payload.extend([1, count]);
                        payload.extend(std::iter::repeat_n(0, usize::from(count) + 3));
                    } else {
                        payload.extend([0; 5]);
                    }
                    payload.extend([255, 1, 2, 241, 1, 0, 0]);
                    let record =
                        crate::om::operation_record::OperationPayload::new(&payload, 200, "SWP104")
                            .unwrap();
                    let source = crate::om::swp104_payload_leading_branch(record)
                        .unwrap()
                        .unwrap();
                    let branch = from_source_for_test(
                        "branch".to_owned(),
                        "operation".to_owned(),
                        1200,
                        source.clone(),
                        |token| Some(format!("block#{}", token.value())),
                    )
                    .unwrap();
                    let wire = json::to_value(&branch).unwrap();
                    assert_eq!(wire["byte_len"], payload.len());
                    assert_eq!(
                        wire["members"][0]["source_offset"],
                        1240 + u64::from(leading_zero)
                    );
                    assert_eq!(wire["successor"]["source_offset"], 1200 + payload.len() - 4);
                    assert_eq!(wire["successor"]["ordinal"], member_count);
                    assert_eq!(wire["successor"]["data_block"], "block#256");
                    assert_eq!(
                        json::from_value::<FeatureSwp104LeadingBranch>(wire.clone()).unwrap(),
                        branch
                    );
                    let mut invalid = wire;
                    invalid["members"][0]["raw_object_index"] = cadmpeg_core::json!("01");
                    assert!(json::from_value::<FeatureSwp104LeadingBranch>(invalid).is_err());
                    assert!(from_source_for_test(
                        "branch".to_owned(),
                        "operation".to_owned(),
                        u64::MAX,
                        source,
                        |_| None
                    )
                    .is_none());
                }
            }
        }
    }
}

// The optional key below names itself in whatever it refuses.
cadmpeg_core::named_optional_field!(deserialize_witnessed_count, u8, "witnessed_count");
