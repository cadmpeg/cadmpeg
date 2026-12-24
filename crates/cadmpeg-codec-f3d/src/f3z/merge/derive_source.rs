// SPDX-License-Identifier: Apache-2.0
//! The insertion-frame charges of a document that only a derive reads.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::decode::joint_descent::bind_standalone_joints;
use crate::records::feature::scope_joint::ScopeJoint;
use crate::xref::operation_pose::OperationPose;
use crate::xref_compose::insertion_frame::InsertionFrames;
use crate::xref_compose::operation_pose::{project_protected, POSED_ARENAS};
use crate::xref_compose::own_path::place_with_rigid_groups;

/// Charges the placements `frames` of the derive source `ir` by the poses that
/// the source states for its own occurrences. The archive places none of them,
/// so `ir` keeps its occurrences and native records, and the losses of the
/// pose passes describe no output.
pub(crate) fn charge_insertion_frames(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    frames: &InsertionFrames,
    ir: &mut CadIr,
    joints: &[ScopeJoint],
    (operations, superseded): (&BTreeMap<String, OperationPose>, &BTreeSet<String>),
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if frames.is_empty() {
        return Ok(());
    }
    let occurrences = ir.model.occurrences.clone();
    let arenas = POSED_ARENAS.map(|name| {
        let native = ir.native.own(token)?;
        native.arenas().get(name).cloned()
    });
    let before = frames.transforms(&ir.model);
    let mut joints = joints.to_vec();
    let mut unused = Vec::new();
    bind_standalone_joints(ctx, token, ir, &mut joints, &mut unused)?;
    let tables = project_protected(ctx, token, ir, operations, &BTreeSet::new(), &mut unused)?;
    let posed = place_with_rigid_groups(
        ctx,
        token,
        ir,
        &mut joints,
        (tables, superseded),
        &mut unused,
    )?;
    frames.charge(&ir.model, &before, &posed, losses);
    ir.model.occurrences = occurrences;
    if let Some(native) = ir.native.own_get_mut(token) {
        for (name, records) in POSED_ARENAS.into_iter().zip(arenas) {
            if let (Some(arena), Some(records)) = (native.arenas_mut().get_mut(name), records) {
                *arena = records;
            }
        }
    }
    Ok(())
}
