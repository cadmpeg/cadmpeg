// SPDX-License-Identifier: Apache-2.0
//! The frame of the position and vector of a point-direction record.

use crate::records::sketch_placement::SketchPlacementMatrix;
use serde::{Deserialize, Serialize};

/// A locator that a point-direction record names, and the pose of its
/// component in the root component, in centimetres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignDirectionLocator {
    pub(crate) record_index: u32,
    pub(crate) pose: SketchPlacementMatrix,
}

/// The frame of the stored position and vector, from the two references that
/// follow the inputs of the record.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DesignDirectionFrame {
    /// Both references are null: the component that owns the scope.
    #[default]
    Owner,
    /// The locator of the owner names no operation table: the numbers are
    /// used in the frame of the owner without a turn.
    Unplaced { owner: u32, source: u32 },
    /// The component of `source`. `owner` is the component that owns the scope.
    /// `assumed` marks a type version or a locator form whose poses are assumed
    /// to give the frame.
    Located {
        owner: Box<DesignDirectionLocator>,
        source: Box<DesignDirectionLocator>,
        #[serde(default, skip_serializing_if = "crate::history_records::is_default")]
        assumed: bool,
    },
    /// No bytes of the record follow a complete input run.
    Unstated,
    /// The references or their locators are not read.
    Unread,
}
