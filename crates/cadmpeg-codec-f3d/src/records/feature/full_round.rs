// SPDX-License-Identifier: Apache-2.0
//! Full-round set records that a `Fillet` scope names in its prefix.

use crate::records::mesh::DesignRelaxedGuidText;
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Ordered full rounds named by the prefix of a `Fillet` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "DesignFullRoundListWire")]
pub(crate) struct DesignFullRoundList {
    /// Full rounds in prefix order. Never empty, with distinct groups.
    pub(crate) rounds: Vec<DesignFullRound>,
}

impl DesignFullRoundList {
    pub(crate) fn try_new(rounds: Vec<DesignFullRound>) -> Result<Self, &'static str> {
        if rounds.is_empty() {
            return Err("a full-round list names at least one set");
        }
        let mut groups = HashSet::new();
        if !rounds
            .iter()
            .all(|round| groups.insert(round.group_record_index))
        {
            return Err("a full-round list names each group once");
        }
        Ok(Self { rounds })
    }

    /// The full round that treats the group at `group_record_index`.
    pub(crate) fn round(&self, group_record_index: u32) -> Option<&DesignFullRound> {
        self.rounds
            .iter()
            .find(|round| round.group_record_index == group_record_index)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DesignFullRoundListWire {
    rounds: Vec<DesignFullRound>,
}

impl TryFrom<DesignFullRoundListWire> for DesignFullRoundList {
    type Error = &'static str;

    fn try_from(wire: DesignFullRoundListWire) -> Result<Self, Self::Error> {
        Self::try_new(wire.rounds)
    }
}

/// One full-round set record and the selection of its group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFullRound {
    /// Indexed record of the set.
    pub(crate) record_index: u32,
    /// Byte offset of the set's indexed header.
    pub(crate) byte_offset: u64,
    /// Construction-operand group of the scope that this set treats.
    pub(crate) group_record_index: u32,
    /// The one member of the group.
    pub(crate) selection: DesignFullRoundSelection,
}

/// Full-round selection record: the center face and its two side faces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFullRoundSelection {
    /// Indexed record of the selection.
    pub(crate) record_index: u32,
    /// Byte offset of the selection's indexed header.
    pub(crate) byte_offset: u64,
    /// Asset UUID of the selection.
    pub(crate) asset_id: DesignRelaxedGuidText,
    /// Context UUID of the selection.
    pub(crate) context_id: DesignRelaxedGuidText,
    /// Counted records after the UUIDs. Their role is open.
    pub(crate) identity_record_indices: Vec<u32>,
    /// Record that the tail names before its role word. Its role is open.
    pub(crate) tail_record_index: u32,
    /// Word that the tail stores before and after its scalar. Its meaning is open.
    pub(crate) tail_word: u32,
    /// Scalar of the tail. Its meaning is open.
    pub(crate) tail_scalar: FiniteReal,
    /// The face that the round replaces.
    pub(crate) center: DesignFullRoundFace,
    /// The faces that the round is tangent to, in stored order.
    pub(crate) sides: [DesignFullRoundFace; 2],
}

/// One face of a full-round selection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignFullRoundFace {
    /// Indexed record of the face pick.
    pub(crate) record_index: u32,
    /// Byte offset of the pick's indexed header.
    pub(crate) byte_offset: u64,
    /// Bounded-face recipe record of the face.
    pub(crate) recipe_record_index: u32,
    /// Surface parameters of the picked point.
    pub(crate) parameters: [FiniteReal; 2],
    /// Model-space position of the picked point in centimetres.
    pub(crate) point: [FiniteReal; 3],
}

rewrite_native_record!(DesignFullRoundList, []; {rounds});
rewrite_native_record!(DesignFullRound, []; {record_index, byte_offset, group_record_index, selection});
rewrite_native_record!(DesignFullRoundSelection, []; {record_index, byte_offset, asset_id, context_id, identity_record_indices, tail_record_index, tail_word, tail_scalar, center, sides});
rewrite_native_record!(DesignFullRoundFace, []; {record_index, byte_offset, recipe_record_index, parameters, point});

#[cfg(test)]
mod tests {
    use super::DesignFullRoundList;
    use cadmpeg_core::serde_erase::json;

    fn face(record_index: u32) -> serde_json::Value {
        cadmpeg_core::json!({
            "record_index": record_index,
            "byte_offset": u64::from(record_index) * 100,
            "recipe_record_index": record_index - 1,
            "parameters": [0.25, 0.5],
            "point": [1.0, 2.0, 3.0]
        })
    }

    fn round(record_index: u32, group_record_index: u32) -> serde_json::Value {
        cadmpeg_core::json!({
            "record_index": record_index,
            "byte_offset": u64::from(record_index) * 100,
            "group_record_index": group_record_index,
            "selection": {
                "record_index": group_record_index + 3,
                "byte_offset": u64::from(group_record_index + 3) * 100,
                "asset_id": "00000000-0000-0000-0000-000000000001",
                "context_id": "00000000-0000-0000-0000-000000000002",
                "identity_record_indices": [900, 901],
                "tail_record_index": 40,
                "tail_word": 7,
                "tail_scalar": 0.000_5,
                "center": face(group_record_index + 7),
                "sides": [face(group_record_index + 9), face(group_record_index + 11)]
            }
        })
    }

    #[test]
    fn a_full_round_list_round_trips() {
        let value = cadmpeg_core::json!({"rounds": [round(10, 11), round(30, 31)]});
        let list: DesignFullRoundList = json::from_value(value.clone()).unwrap();
        assert_eq!(json::to_value(&list).unwrap(), value);
        assert_eq!(list.round(31).map(|round| round.record_index), Some(30));
        assert!(list.round(12).is_none());
    }

    #[test]
    fn a_full_round_list_refuses_no_sets_and_a_repeated_group() {
        for rounds in [
            cadmpeg_core::json!([]),
            cadmpeg_core::json!([round(10, 11), round(30, 11)]),
        ] {
            let value = cadmpeg_core::json!({"rounds": rounds});
            assert!(json::from_value::<DesignFullRoundList>(value).is_err());
        }
    }
}
