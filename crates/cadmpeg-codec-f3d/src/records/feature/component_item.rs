// SPDX-License-Identifier: Apache-2.0
//! The timeline item that creates the component of a scope.

use super::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::Located;
use cadmpeg_core::decode::u64_from_index;
use serde::{Deserialize, Serialize};

/// The PCB item that creates the component of a scope, which the component
/// record of the scope's owner collection names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignComponentItem {
    /// Record index of the item, at its offset in the component record.
    pub(crate) item: Located<u32>,
    /// Record index of the owner collection, at its offset in the paired
    /// scope record.
    pub(crate) collection: Located<u32>,
}

rewrite_native_record!(DesignComponentItem, []; {item, collection});

/// Whether `scope` can change the bodies of its component: it stores another
/// history state than the one before it, or it stores none and is of a kind
/// that can make a body.
pub(crate) fn can_change_bodies(scope: &DesignParameterScope) -> bool {
    match scope.history_state_id() {
        None => !matches!(
            scope.kind(),
            DesignFeatureKind::Sketch
                | DesignFeatureKind::Canvas
                | DesignFeatureKind::Decal
                | DesignFeatureKind::JointOrigin
                | DesignFeatureKind::WorkPlane
                | DesignFeatureKind::WorkAxis
                | DesignFeatureKind::WorkPoint
        ),
        state => state != scope.previous_history_state_id(),
    }
}

/// Distance from the paired header of a scope to the marker of its owner
/// collection reference.
pub(crate) const COLLECTION_REFERENCE: usize = 19;

impl DesignComponentItem {
    /// Whether the owner collection reference follows the paired header at
    /// `paired_byte_offset`.
    pub(crate) fn frame_holds(&self, paired_byte_offset: u64) -> bool {
        self.item.value != 0
            && self.collection.value != 0
            && paired_byte_offset.checked_add(u64_from_index(COLLECTION_REFERENCE + 1))
                == Some(self.collection.offset)
    }
}
