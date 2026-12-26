// SPDX-License-Identifier: Apache-2.0
//! What a scope reads of the history states before its feature.

use cadmpeg_ir::design::selection::Witness;
use serde::{Deserialize, Serialize};

use crate::records::topology::construction::DesignGroupEntity;

/// A history state that a scope reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignInputState {
    pub state_id: i64,
    /// Whether the state before the feature holds no entity.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub empty: bool,
    /// The entities that the operands of the scope select.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entities: Vec<DesignInputEntity>,
}

/// The geometry of one entity of a history state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignInputEntity {
    pub entity: DesignGroupEntity,
    pub slot: i64,
    pub witness: Witness,
    /// Whether a face looks against the normal of its surface.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reversed: bool,
    /// Whether an edge that a Chamfer treats is a convex edge of a closed shell
    /// between two plane faces with straight boundaries, each the only face in
    /// its plane.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plain_edge: bool,
}
