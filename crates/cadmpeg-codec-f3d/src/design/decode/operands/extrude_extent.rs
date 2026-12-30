// SPDX-License-Identifier: Apache-2.0
//! Admission of Extrude extents after their operand groups have been decoded.

use crate::design::scope_members::ScopeGroups;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudeStart};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeFaceRole, DesignOperandRole,
};
use cadmpeg_ir::report::loss::LossNote;

pub(crate) fn report_missing_terminations(
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
) -> Vec<LossNote> {
    let groups = ScopeGroups::of(groups);
    let mut losses = Vec::new();
    for scope in scopes {
        let Some(prologue) = scope.extrude_prologue() else {
            continue;
        };
        if prologue.extent() != Some(DesignExtrudeExtent::OneSidedToFace) {
            continue;
        }
        let scope_groups = groups.of_scope(scope);
        let count = |role| {
            let of_role =
                |group: &&&DesignConstructionOperandGroup| group.extrude_face_role() == Some(role);
            scope_groups.iter().filter(of_role).count()
        };
        let shape_target = scope_groups.iter().any(|group| {
            group.role() == DesignOperandRole::ROLE_0X5 && group.extrude_role().is_none()
        });
        if count(DesignExtrudeFaceRole::Start)
            != usize::from(prologue.start() == DesignExtrudeStart::FromFace)
            || count(DesignExtrudeFaceRole::Termination) != 0
            || shape_target
        {
            continue;
        }
        losses.push(F3dLossCode::FeatureExtrudeTerminationMissing.note(format!(
            "Extrude scope {} requires 1 termination group(s) and stores 0; the feature stays native.",
            scope.id
        )));
    }
    losses
}

#[cfg(test)]
mod tests;
