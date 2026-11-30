// SPDX-License-Identifier: Apache-2.0
//! The result of a feature, as the decoder reads it from the rows.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::evaluation::{FeatureResultMembers, FeatureResultTopology};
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

impl FeatureResult {
    /// The result topology arena's copy of the result.
    pub(super) fn arena(&self) -> Result<FeatureResultTopology, CodecError> {
        let local = |kind: &str, ids: &[u32]| {
            ids.iter()
                .map(|id| {
                    NonBlankString::new(format!("{kind}#{id}"))
                        .ok_or_else(|| CodecError::malformed("a feature result id is blank"))
                })
                .collect::<Result<Vec<_>, _>>()
        };
        let members = FeatureResultMembers::new(
            Vec::new(),
            local("surface", &self.surfaces)?,
            local("curve", &self.curves)?,
            Vec::new(),
        )
        .map_err(CodecError::malformed)?;
        Ok(FeatureResultTopology::new(
            self.copy.clone(),
            self.feature.clone(),
            members,
            None,
        ))
    }
}
