// SPDX-License-Identifier: Apache-2.0
//! Topology families that carry Parasolid attribute lists.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub(in crate::native) enum TopologyAttributeKind {
    Shell,
    Face,
    Loop,
    Edge,
    Fin,
    Vertex,
}

impl TopologyAttributeKind {
    pub(super) const ALL: [Self; 6] = [
        Self::Shell,
        Self::Face,
        Self::Loop,
        Self::Edge,
        Self::Fin,
        Self::Vertex,
    ];

    pub(super) fn node_kind(self) -> cadmpeg_parasolid::xt::node_kind::NodeKind {
        match self {
            Self::Shell => cadmpeg_parasolid::xt::node_kind::NodeKind::Shell,
            Self::Face => cadmpeg_parasolid::xt::node_kind::NodeKind::Face,
            Self::Loop => cadmpeg_parasolid::xt::node_kind::NodeKind::Loop,
            Self::Edge => cadmpeg_parasolid::xt::node_kind::NodeKind::Edge,
            Self::Fin => cadmpeg_parasolid::xt::node_kind::NodeKind::Fin,
            Self::Vertex => cadmpeg_parasolid::xt::node_kind::NodeKind::Vertex,
        }
    }

    pub(in crate::native) fn code(self) -> u8 {
        self.node_kind().code()
    }
}

impl From<TopologyAttributeKind> for u8 {
    fn from(kind: TopologyAttributeKind) -> Self {
        kind.node_kind().code()
    }
}

impl TryFrom<u8> for TopologyAttributeKind {
    type Error = &'static str;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            13 => Ok(Self::Shell),
            14 => Ok(Self::Face),
            15 => Ok(Self::Loop),
            16 => Ok(Self::Edge),
            17 => Ok(Self::Fin),
            18 => Ok(Self::Vertex),
            _ => Err("topology_type must identify shell, face, loop, edge, fin, or vertex"),
        }
    }
}
