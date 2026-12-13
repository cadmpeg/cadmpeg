// SPDX-License-Identifier: Apache-2.0
//! The prologue of an `UnStitch` scope.

use crate::records::identity::Located;
use serde::{Deserialize, Serialize};

/// The extended prologue of an `UnStitch` scope: its selection control, the
/// bodies it makes and consumes, and its face group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignUnstitchOperation {
    /// Chain selection adds every face of the body of a selected face.
    pub(crate) chain_selection: Located<bool>,
    /// The record of the surface body made from each separated face.
    pub(crate) separated_bodies: Vec<Located<u32>>,
    /// The record of each body whose every face the operation separates.
    pub(crate) consumed_bodies: Vec<Located<u32>>,
    /// The group of the selected faces or bodies.
    pub(crate) face_group: Located<u32>,
}

rewrite_native_record!(DesignUnstitchOperation, []; {
    chain_selection,
    separated_bodies,
    consumed_bodies,
    face_group
});
