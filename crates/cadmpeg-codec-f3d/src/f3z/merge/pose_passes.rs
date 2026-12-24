// SPDX-License-Identifier: Apache-2.0
//! The passes that place the occurrences of a merged model at their stored poses.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::{
    place_contained_poses_in_members_cached, place_member_boundary_poses_cached,
    places_before_operation_tables, project_operation_poses_around, ContainedPass, InstanceScopes,
    PoseScope,
};
use crate::records::feature::scope_joint::ScopeJoint;
use crate::xref::operation_pose::OperationPose;
use crate::xref::XrefTable;

/// The stored poses of a merged model.
pub(crate) struct PosePasses<'a> {
    pub(crate) token: NativeToken,
    /// The references of the root document.
    pub(crate) table: &'a XrefTable,
    /// The references of each member, with the occurrence that places it.
    pub(crate) member_tables: &'a [(OccurrenceId, XrefTable)],
    pub(crate) operation_poses: &'a BTreeMap<String, OperationPose>,
    /// The local occurrence carriers whose two-element component path gives no pose.
    pub(crate) superseded: &'a BTreeSet<String>,
    pub(crate) instance_scopes: &'a InstanceScopes,
    pub(crate) joints: &'a mut [ScopeJoint],
}

impl PosePasses<'_> {
    /// Places the occurrences by their component paths and operation tables,
    /// then the members of the rigid groups. An occurrence that a stored pose
    /// places joins `protected`, and so does the contained occurrence that a
    /// component path names. Returns the occurrences that a stored pose places.
    pub(crate) fn place(
        self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        protected: &mut BTreeSet<OccurrenceId>,
        losses: &mut Vec<LossNote>,
    ) -> Result<BTreeSet<OccurrenceId>, CodecError> {
        let (legacy, qualified): (Vec<_>, Vec<_>) = self
            .table
            .references
            .iter()
            .cloned()
            .partition(places_before_operation_tables);
        let legacy_table = XrefTable {
            references: legacy,
            ..Default::default()
        };
        let qualified_table = XrefTable {
            references: qualified,
            ..Default::default()
        };
        let ordered = PoseScope {
            token: self.token,
            pass: ContainedPass::Ordered,
            boundary: None,
            instance_scopes: self.instance_scopes,
        };
        let mut pose_index = None;
        let mut left_identity = place_contained_poses_in_members_cached(
            ctx,
            ir,
            &legacy_table,
            losses,
            protected,
            ordered,
            &mut pose_index,
        )?;
        let (placed, tables) = project_operation_poses_around(
            ctx,
            self.token,
            ir,
            (self.operation_poses, self.instance_scopes),
            protected,
            losses,
            |ir, protected, losses| {
                let mut placed = place_member_boundary_poses_cached(
                    ctx,
                    ir,
                    self.member_tables,
                    losses,
                    protected,
                    ordered,
                    &mut pose_index,
                )?;
                placed += place_contained_poses_in_members_cached(
                    ctx,
                    ir,
                    &qualified_table,
                    losses,
                    protected,
                    ordered,
                    &mut pose_index,
                )?;
                Ok(placed)
            },
        )?;
        left_identity += placed;
        left_identity += place_contained_poses_in_members_cached(
            ctx,
            ir,
            self.table,
            losses,
            &mut BTreeSet::new(),
            PoseScope {
                pass: ContainedPass::Nested,
                ..ordered
            },
            &mut pose_index,
        )?;
        let (mut own_placed, mut posed) = pose_index.map_or_else(
            || (Vec::new(), BTreeSet::new()),
            |index| (index.own_placed, index.posed),
        );
        own_placed.extend(tables.own_placed);
        posed.extend(tables.occurrences);
        crate::xref_compose::own_path::keep_own_poses(
            ir,
            self.instance_scopes,
            &own_placed,
            |ir| {
                crate::design::assembly::rigid_group_poses::state_member_poses(
                    ctx,
                    self.token,
                    ir,
                    self.joints,
                    (&*protected, self.superseded),
                    self.instance_scopes,
                    losses,
                )
            },
        )?;
        crate::design::assembly::release_joint_placed(losses, left_identity);
        Ok(posed)
    }
}
