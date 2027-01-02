// SPDX-License-Identifier: Apache-2.0
//! The target faces of Extrudes behind the rollback marker (f3d.md §3.1).

use super::{OperandKey, Records};
use crate::history::face_resolution::face_of_current_model;
use cadmpeg_core::decode::unique_index;
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeFaceRole;

/// Whether `scope` is an Extrude that the saved design does not build and for
/// which it stores no history state.
fn is_unbuilt(scope: &DesignParameterScope) -> bool {
    scope.kind() == DesignFeatureKind::Extrude
        && scope.tail_flags.is_some_and(|flags| flags.rolled_back)
        && scope.history_state_id().is_none()
        && scope.previous_history_state_id().is_none()
}

/// The face slot of the current model that the sole member of each termination
/// group of an unbuilt Extrude names. A pick reads it only in an input state
/// that holds the face.
pub(super) fn targets(records: &Records) -> Vec<(OperandKey<'_>, i64)> {
    let unbuilt = records
        .design_parameter_scopes
        .iter()
        .filter(|scope| is_unbuilt(scope))
        .filter_map(|scope| Some((native_stream(&scope.id)?, scope.record_index)))
        .collect::<FastSet<_>>();
    if unbuilt.is_empty() {
        return Vec::new();
    }
    let operands = unique_index(records.design_face_operands.iter().filter_map(|operand| {
        let stream = native_stream(&operand.id)?;
        let key = (stream, operand.scope_record_index, operand.record_index());
        unbuilt.contains(&(key.0, key.1)).then_some((key, operand))
    }));
    records
        .design_construction_operand_groups
        .iter()
        .filter(|group| group.extrude_face_role() == Some(DesignExtrudeFaceRole::Termination))
        .filter_map(|group| {
            let [member] = group.members() else {
                return None;
            };
            let key = (
                native_stream(&group.id)?,
                group.scope_record_index,
                member.value,
            );
            let operand = (*operands.get(&key)?)?;
            (operand.group_record_index() == Some(group.record_index))
                .then(|| face_of_current_model(operand))
                .flatten()
                .map(|face| (key, face))
        })
        .collect()
}
