// SPDX-License-Identifier: Apache-2.0
//! The features of the losses that name an operand record.

use std::collections::HashSet;

use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::report::loss::LossNote;

use crate::record_ids::neutral_feature_id;

/// The records that lead from an operand to its feature.
pub(crate) struct OperandOwners<'a> {
    pub(crate) scopes: &'a [DesignParameterScope],
    /// The ids of the scopes that have a feature.
    pub(crate) timeline_scopes: &'a HashSet<String>,
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) faces: &'a [DesignFaceOperand],
}

impl OperandOwners<'_> {
    /// State the feature in each loss without an entity that is about a face
    /// operand or an operand group.
    pub(crate) fn state_features(&self, losses: &mut [LossNote]) {
        let scopes = self
            .scopes
            .iter()
            .filter(|scope| self.timeline_scopes.contains(&scope.id))
            .map(|scope| ((native_stream(&scope.id), scope.record_index), scope))
            .collect::<FastMap<_, _>>();
        let groups = self
            .groups
            .iter()
            .map(|group| (group.id.as_str(), group.scope_record_index));
        let faces = self
            .faces
            .iter()
            .map(|face| (face.id.as_str(), face.scope_record_index));
        let owners = groups.chain(faces).collect::<FastMap<_, _>>();
        for loss in losses.iter_mut().filter(|loss| loss.entity.is_none()) {
            let feature = loss.subjects().find_map(|subject| {
                let scope = *owners.get(subject)?;
                let scope = scopes.get(&(native_stream(subject), scope))?;
                Some(neutral_feature_id(scope))
            });
            loss.entity = feature.map(|feature| feature.as_str().to_owned());
        }
    }
}

#[cfg(test)]
mod tests;
