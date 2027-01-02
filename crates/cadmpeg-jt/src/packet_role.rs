// SPDX-License-Identifier: Apache-2.0
//! Semantic roles of compressed JT topology packets.

#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::fmt;

use serde::{Deserialize, Serialize};

/// One of the eight context buckets used by JT topological mesh lanes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TopologyContext {
    /// Context 0.
    C0,
    /// Context 1.
    C1,
    /// Context 2.
    C2,
    /// Context 3.
    C3,
    /// Context 4.
    C4,
    /// Context 5.
    C5,
    /// Context 6.
    C6,
    /// Context 7.
    C7,
}

impl TopologyContext {
    /// All eight topology contexts in ascending order.
    pub const ALL: [Self; 8] = [
        Self::C0,
        Self::C1,
        Self::C2,
        Self::C3,
        Self::C4,
        Self::C5,
        Self::C6,
        Self::C7,
    ];

    fn parse(value: &str) -> Option<Self> {
        match value {
            "0" => Some(Self::C0),
            "1" => Some(Self::C1),
            "2" => Some(Self::C2),
            "3" => Some(Self::C3),
            "4" => Some(Self::C4),
            "5" => Some(Self::C5),
            "6" => Some(Self::C6),
            "7" => Some(Self::C7),
            _ => None,
        }
    }
}

impl From<TopologyContext> for u8 {
    fn from(context: TopologyContext) -> Self {
        match context {
            TopologyContext::C0 => 0,
            TopologyContext::C1 => 1,
            TopologyContext::C2 => 2,
            TopologyContext::C3 => 3,
            TopologyContext::C4 => 4,
            TopologyContext::C5 => 5,
            TopologyContext::C6 => 6,
            TopologyContext::C7 => 7,
        }
    }
}

/// Semantic lane carried by one compressed topology packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub enum TopologyPacketRole {
    /// Dual face-degree symbols for one context.
    FaceDegrees(TopologyContext),
    /// Dual vertex valences.
    VertexValences,
    /// Dual vertex group identifiers.
    VertexGroups,
    /// Dual vertex flags.
    VertexFlags,
    /// Low 30-bit face attribute masks for one context.
    FaceAttributeMasks(TopologyContext),
    /// Bits 30..60 of context-7 face attribute masks.
    FaceAttributeMasks7Next30,
    /// Bits 60..64 of context-7 face attribute masks.
    FaceAttributeMasks7Upper4,
    /// One high-degree (> 64) face attribute mask lane by ordinal.
    HighDegreeFaceAttributeMasks(usize),
    /// Active-list split-face offsets.
    SplitFaceSymbols,
    /// Target vertex slot indices for split faces.
    SplitFacePositions,
}

impl Serialize for TopologyPacketRole {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl fmt::Display for TopologyPacketRole {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FaceDegrees(context) => write!(formatter, "face_degrees_{}", u8::from(*context)),
            Self::VertexValences => formatter.write_str("vertex_valences"),
            Self::VertexGroups => formatter.write_str("vertex_groups"),
            Self::VertexFlags => formatter.write_str("vertex_flags"),
            Self::FaceAttributeMasks(context) => {
                write!(formatter, "face_attribute_masks_{}", u8::from(*context))
            }
            Self::FaceAttributeMasks7Next30 => {
                formatter.write_str("face_attribute_masks_7_next_30")
            }
            Self::FaceAttributeMasks7Upper4 => {
                formatter.write_str("face_attribute_masks_7_upper_4")
            }
            Self::HighDegreeFaceAttributeMasks(ordinal) => {
                write!(formatter, "high_degree_face_attribute_masks_{ordinal}")
            }
            Self::SplitFaceSymbols => formatter.write_str("split_face_symbols"),
            Self::SplitFacePositions => formatter.write_str("split_face_positions"),
        }
    }
}

#[cfg(test)]
impl From<TopologyPacketRole> for String {
    fn from(role: TopologyPacketRole) -> Self {
        role.to_string()
    }
}

impl TryFrom<String> for TopologyPacketRole {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        match value.as_str() {
            "vertex_valences" => return Ok(Self::VertexValences),
            "vertex_groups" => return Ok(Self::VertexGroups),
            "vertex_flags" => return Ok(Self::VertexFlags),
            "face_attribute_masks_7_next_30" => return Ok(Self::FaceAttributeMasks7Next30),
            "face_attribute_masks_7_upper_4" => return Ok(Self::FaceAttributeMasks7Upper4),
            "split_face_symbols" => return Ok(Self::SplitFaceSymbols),
            "split_face_positions" => return Ok(Self::SplitFacePositions),
            _ => {}
        }
        if let Some(context) = value
            .strip_prefix("face_degrees_")
            .and_then(TopologyContext::parse)
        {
            return Ok(Self::FaceDegrees(context));
        }
        if let Some(context) = value
            .strip_prefix("face_attribute_masks_")
            .and_then(TopologyContext::parse)
        {
            return Ok(Self::FaceAttributeMasks(context));
        }
        if let Some(ordinal) = value
            .strip_prefix("high_degree_face_attribute_masks_")
            .and_then(|suffix| {
                let ordinal = suffix.parse::<usize>().ok()?;
                (suffix == ordinal.to_string()).then_some(ordinal)
            })
        {
            return Ok(Self::HighDegreeFaceAttributeMasks(ordinal));
        }
        Err("unknown JT topology packet role")
    }
}

#[cfg(test)]
mod tests {
    use super::TopologyPacketRole;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn packet_role_wire_preserves_indexed_and_fixed_labels() {
        for label in [
            "face_degrees_0",
            "face_degrees_7",
            "vertex_valences",
            "vertex_groups",
            "vertex_flags",
            "face_attribute_masks_0",
            "face_attribute_masks_7",
            "face_attribute_masks_7_next_30",
            "face_attribute_masks_7_upper_4",
            "high_degree_face_attribute_masks_0",
            "high_degree_face_attribute_masks_12",
            "split_face_symbols",
            "split_face_positions",
        ] {
            let json = format!("\"{label}\"");
            let role: TopologyPacketRole = serde_json::from_str(&json).unwrap();
            assert_eq!(json::to_string(&role).unwrap(), json);
            assert_eq!(
                json::to_vec(&role).unwrap(),
                json::to_vec(&String::from(role)).unwrap()
            );
        }
    }

    #[test]
    fn packet_role_wire_rejects_unknown_contexts_and_noncanonical_ordinals() {
        for label in [
            "face_degrees_8",
            "face_attribute_masks_8",
            "face_degrees_00",
            "high_degree_face_attribute_masks_01",
            "high_degree_face_attribute_masks_-1",
            "high_degree_face_attribute_masks_",
            "face_attribute_masks_7_next_31",
        ] {
            assert!(json::from_value::<TopologyPacketRole>(cadmpeg_core::json!(label)).is_err());
        }
    }
}
