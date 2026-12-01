// SPDX-License-Identifier: Apache-2.0
//! The result of a feature, as the decoder reads it from the rows.

use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::ids::FeatureResultTopologyId;

/// The geometry ids of the faces and edges that a feature's regenerated
/// result has. At least one list has a member, and neither repeats one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FeatureResult {
    pub(super) feature: FeatureId,
    pub(super) surfaces: Vec<u32>,
    pub(super) curves: Vec<u32>,
    /// The id of the result's arena record.
    pub(super) copy: FeatureResultTopologyId,
}
