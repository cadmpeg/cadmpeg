// SPDX-License-Identifier: Apache-2.0
//! The joint record of an `Assemble` scope, at the index before the scope or
//! at another one.

use crate::design::components::paths::LocalOccurrencePaths;
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::feature::assembly::{DesignAssemblyAlignmentForm, DesignAssemblyOperandPath};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::scope_joint::OperandContainer;
use crate::records::identity::Located;
use cadmpeg_ir::report::loss::LossNote;

/// The joint record that a scope states at another index than the one before
/// it.
pub(crate) fn reference(scope: &DesignParameterScope) -> Option<&Located<u32>> {
    scope.assembly_alignment()?.joint_reference.as_ref()
}

/// The index of the joint record that binds to a scope.
pub(crate) fn joint_record(scope: &DesignParameterScope) -> Option<u32> {
    reference(scope).map_or_else(
        || scope.record_index.checked_sub(1),
        |joint| Some(joint.value),
    )
}

/// Withdraw the operand paths and the joint record of each scope that states
/// its joint record at another index, unless every key of both paths leads to
/// a projected occurrence. The scope keeps its connector frames. A scope whose
/// paths a fixed layout also reads keeps the paths too, and the returned
/// losses name its motion binding.
pub(crate) fn withhold_unprojected(
    scopes: &mut [DesignParameterScope],
    paths: &LocalOccurrencePaths,
) -> Vec<LossNote> {
    let mut losses = Vec::new();
    for scope in scopes {
        if reference(scope).is_none() || operands_project(scope, paths) {
            continue;
        }
        let record_index = scope.record_index;
        let Some(alignment) = scope.assembly_alignment_mut() else {
            continue;
        };
        if alignment.paths_place_occurrences {
            if let Some(joint) = alignment.joint_reference.take() {
                losses.push(F3dLossCode::AssemblyMotionBindingAssumed.note(format!(
                    "Design Assemble scope {record_index} names joint record {}, and a key of its operand paths leads to no projected occurrence; its joint uses adjacent decoded motion when available and otherwise a fixed relation; the scope-to-motion binding is assumed.",
                    joint.value
                )));
            }
            continue;
        }
        if let Some(DesignAssemblyAlignmentForm::Qualified(operands)) = &alignment.form {
            let frames = operands.each_ref().map(|operand| operand.frame.clone());
            alignment.form = Some(DesignAssemblyAlignmentForm::Frames { frames });
            alignment.joint_reference = None;
        }
    }
    losses
}

fn operands_project(scope: &DesignParameterScope, paths: &LocalOccurrencePaths) -> bool {
    let Some((stream, operands)) = native_stream(&scope.id).zip(
        scope
            .assembly_alignment()
            .and_then(|alignment| alignment.operand_path_refs()),
    ) else {
        return false;
    };
    let projects = |path: &DesignAssemblyOperandPath| {
        let keys = path
            .occurrence_guids()
            .iter()
            .map(|key| key.value.as_str().to_ascii_lowercase())
            .collect::<Vec<_>>();
        paths
            .resolve(stream, &keys)
            .is_some_and(|(occurrence, consumed)| {
                consumed == keys.len()
                    && paths.has_projected_joint_operand(&OperandContainer::Occurrence {
                        occurrence,
                        occurrence_path: Vec::new(),
                    })
            })
    };
    operands
        .into_iter()
        .all(|path| path.is_root() || projects(path))
}
