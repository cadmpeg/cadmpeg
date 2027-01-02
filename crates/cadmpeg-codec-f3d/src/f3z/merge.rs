// SPDX-License-Identifier: Apache-2.0
//! Shared product definitions and instance trees for decoded F3Z members.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::TextRewrite;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::arenas::home::EntityRewrite;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, TextReplacements};
use cadmpeg_ir::SourceFidelity;
use cadmpeg_ir::{Native, NativeRecord};

pub(crate) mod derive_source;
mod hidden;
mod implied;
pub(crate) mod pose_passes;

use super::archive::ClassifiedMember;
use super::{F3zDecodedMember, F3zSession};
use crate::container::ContainerScan;
use crate::decode::joint_descent::{rebind_joint_descent, JointRebind};
use crate::loss::F3dLossCode;
use crate::tree::{pose_below, InstanceTree, OwnerRecords};
use crate::xref::operation_pose::agree;
use crate::xref::{self, XrefTable};
use crate::xref_compose::own_path::{
    carrier_name, own_pose, path_pose, OwnPlaced, OwnPoseRecords, PathPose,
};
use cadmpeg_core::text::NamedCount;
use cadmpeg_f3d_native::records::feature::scope_joint::{OperandContainer, ScopeJoint};
use cadmpeg_f3d_native::records::xref::XrefReference;

fn member_message_name(
    archive: &super::archive::ArchiveSession,
    table: Option<&XrefTable>,
    path: &str,
) -> String {
    let members = archive.members.keys().map(String::as_str);
    xref::message_name(
        path,
        members.chain(table.into_iter().flat_map(XrefTable::paths)),
    )
}

#[derive(Default)]
pub(super) struct Stated {
    pub(super) instance_scopes: InstanceScopes,
    pub(super) histories: std::collections::BTreeMap<String, (String, super::session::RootWalk)>,
    pub(super) joints: Vec<ScopeJoint>,
    pub(super) linear_tolerances: std::collections::HashMap<String, f64>,
    pub(super) replaced: Replaced,
}

/// The external definitions that the merge removed, each with the member
/// definition that took its place.
pub(super) type Replaced = std::collections::BTreeMap<
    cadmpeg_ir::ids::ProductDefinitionId,
    cadmpeg_ir::ids::ProductDefinitionId,
>;

pub(super) fn merge_archive(
    ctx: &DecodeContext<'_>,
    session: &F3zSession<'_>,
    decoded: &mut std::collections::BTreeMap<String, F3zDecodedMember>,
    placement: (
        super::session::MemberPoses,
        &mut crate::scene::Sources,
        Vec<ScopeJoint>,
        &mut super::derives::Followed,
    ),
    ir: &mut cadmpeg_ir::CadIr,
    report: &mut cadmpeg_ir::codec::DecodeBody,
    fidelity: &mut cadmpeg_ir::SourceFidelity,
) -> Result<(usize, Stated), CodecError> {
    let (poses, scene_sources, joints, followed) = placement;
    let scan = &session.scan;
    let table = xref_table_from_ir(ctx, session.token, ir)?;

    let stack = vec![session.model_root.clone()];
    let mut instance_scopes = InstanceScopes::new();
    let mut merger = MergeSession {
        ctx,
        scan,
        archive: &session.archive,
        session,
        design: report.transfer.depth() == cadmpeg_core::decode::DecodeDepth::Design,
        decoded,
        stack,
        members: std::collections::BTreeMap::new(),
        failed: std::collections::BTreeSet::new(),
        unresolved: std::collections::BTreeSet::new(),
        external: Vec::new(),
        poses,
        scene_sources,
        operation_protected: std::collections::BTreeSet::new(),
        component_path_tables: Vec::new(),
        linked_assets: std::collections::BTreeMap::new(),
        instance_scopes: &mut instance_scopes,
        joints,
        linear_tolerances: std::collections::HashMap::new(),
        histories: std::collections::BTreeMap::new(),
        replaced: Replaced::new(),
    };
    let merged = merger.merge(ir, report, fidelity, &table)?;
    merger.merge_derive_sources(ir, report, fidelity, followed)?;
    let MergeSession {
        joints,
        linear_tolerances,
        histories,
        replaced,
        ..
    } = merger;
    Ok((
        merged,
        Stated {
            instance_scopes,
            histories,
            joints,
            linear_tolerances,
            replaced,
        },
    ))
}

pub(super) type InstanceScopes = std::collections::BTreeMap<cadmpeg_ir::ids::OccurrenceId, String>;

fn xref_table_from_ir(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &cadmpeg_ir::CadIr,
) -> Result<XrefTable, CodecError> {
    fn map_arena_error(error: cadmpeg_ir::NativeConvertError) -> CodecError {
        match CodecError::from(error) {
            CodecError::Malformed(message) => {
                CodecError::malformed(format_args!("invalid F3D native data: {message}"))
            }
            error => error,
        }
    }
    let Some(namespace) = ir.native.own(token) else {
        return Ok(XrefTable::default());
    };
    let references: Vec<XrefReference> =
        cadmpeg_f3d_native::native::load_xref_references(ctx, namespace)
            .map_err(map_arena_error)?;
    let unplaced_references = references
        .iter()
        .filter(|reference| !xref::has_projected_placement(reference, &ir.model.occurrences))
        .map(|reference| reference.id.clone())
        .collect();
    Ok(XrefTable {
        designs: cadmpeg_f3d_native::native::load_xref_designs(ctx, namespace)
            .map_err(map_arena_error)?,
        references,
        unplaced_references,
        ..Default::default()
    })
}

struct MemberPlacement<'a> {
    reference: &'a XrefReference,
    parent: cadmpeg_ir::ids::OccurrenceId,
    scope: String,
}

fn member_placements<'a>(
    model: &Model,
    table: &'a XrefTable,
    containing_scope: Option<&str>,
) -> Vec<MemberPlacement<'a>> {
    let mut placements = Vec::new();
    let mut documents = std::collections::HashMap::<_, Vec<_>>::new();
    for occurrence in &model.occurrences {
        if crate::xref::is_document_definition(&occurrence.prototype) {
            if let Some(native) = &occurrence.native_ref {
                documents
                    .entry(cadmpeg_ir::ids::Identity::as_str(native))
                    .or_default()
                    .push(occurrence);
            }
        }
    }
    for reference in &table.references {
        for occurrence in documents.get(reference.id.as_str()).into_iter().flatten() {
            let key = occurrence_key(reference);
            let mut scope = containing_scope
                .map_or_else(|| key.clone(), |parent| format!("{parent}/xref/{key}"));
            let neutral = cadmpeg_f3d_native::ids::neutral_xref_occurrence_id(
                reference.ordinal,
                reference.occurrence_ordinal,
            );
            let expected = containing_scope
                .and_then(|scope| rescope(neutral.as_str(), scope))
                .unwrap_or_else(|| neutral.as_str().to_owned());
            if occurrence.id.as_str() != expected {
                scope = format!(
                    "{scope}/instance-{}",
                    occurrence_component(occurrence.id.as_str())
                );
            }
            placements.push(MemberPlacement {
                reference,
                parent: occurrence.id.clone(),
                scope,
            });
        }
    }
    placements
}

#[derive(Clone)]
struct MemberDefinition {
    asset: Option<String>,
    definition: cadmpeg_ir::ids::ProductDefinitionId,
    scope: String,
    occurrences: Vec<cadmpeg_ir::products::Occurrence>,
    joints: Vec<ScopeJoint>,
    table: XrefTable,
    /// The record index of each component-occurrence record of the member, by
    /// its native identity in this scope.
    carriers: std::collections::BTreeMap<String, u32>,
}

struct MemberNames<'n> {
    path: &'n str,
    label: &'n str,
    path_name: &'n str,
    message: &'n str,
}

struct MergeSession<'r, 'a> {
    ctx: &'r DecodeContext<'a>,
    scan: &'r ContainerScan<'a>,
    archive: &'r super::archive::ArchiveSession,
    session: &'r F3zSession<'a>,
    design: bool,
    decoded: &'r mut std::collections::BTreeMap<String, F3zDecodedMember>,
    stack: Vec<String>,
    members: std::collections::BTreeMap<String, MemberDefinition>,
    failed: std::collections::BTreeSet<String>,
    unresolved: std::collections::BTreeSet<String>,
    external: Vec<(String, LossNote)>,
    poses: super::session::MemberPoses,
    scene_sources: &'r mut crate::scene::Sources,
    operation_protected: std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
    component_path_tables: Vec<(cadmpeg_ir::ids::OccurrenceId, XrefTable)>,
    linked_assets: std::collections::BTreeMap<cadmpeg_ir::ids::OccurrenceId, String>,
    instance_scopes: &'r mut InstanceScopes,
    joints: Vec<ScopeJoint>,
    histories: std::collections::BTreeMap<String, (String, super::session::RootWalk)>,
    linear_tolerances: std::collections::HashMap<String, f64>,
    replaced: Replaced,
}

impl MergeSession<'_, '_> {
    fn merge(
        &mut self,
        parent_ir: &mut cadmpeg_ir::CadIr,
        parent_report: &mut cadmpeg_ir::codec::DecodeBody,
        parent_fidelity: &mut cadmpeg_ir::SourceFidelity,
        table: &XrefTable,
    ) -> Result<usize, CodecError> {
        let placements = member_placements(&parent_ir.model, table, None);
        let mut member_roots = std::collections::BTreeMap::new();
        let session = self.session;
        self.hold_external(&session.model_root, &mut parent_report.losses);
        let mut index = PlacementIndex::from_model(&parent_ir.model);
        let merged = self.merge_placements(
            parent_ir,
            parent_report,
            parent_fidelity,
            table,
            placements,
            (&mut member_roots, &mut index),
        )?;
        let unresolved = std::mem::take(&mut self.unresolved);
        parent_report.losses.extend(
            std::mem::take(&mut self.external)
                .into_iter()
                .filter(|(document, _)| unresolved.contains(document))
                .map(|(_, loss)| loss),
        );
        self.members.clear();
        self.decoded.clear();
        rebind_joint_descent(
            self.ctx,
            self.session.token,
            parent_ir,
            &mut self.joints,
            (&member_roots, &self.linked_assets),
            JointRebind::All,
            &mut parent_report.losses,
        )?;
        let unplaced_members = self
            .component_path_tables
            .iter()
            .filter(|(_, table)| !table.unplaced_references.is_empty())
            .map(|(boundary, _)| boundary.clone())
            .collect();
        omit_unbound_member_joints(
            &mut parent_ir.model,
            &mut self.joints,
            &unplaced_members,
            &mut parent_report.losses,
        );
        let frame_transforms = self.poses.insertion_frames.transforms(&parent_ir.model);
        let posed = pose_passes::PosePasses {
            token: self.session.token,
            table,
            member_tables: &self.component_path_tables,
            operation_poses: &self.poses.operations,
            superseded: &self.poses.superseded,
            instance_scopes: self.instance_scopes,
            joints: &mut self.joints,
        }
        .place(
            self.ctx,
            parent_ir,
            &mut self.operation_protected,
            &mut parent_report.losses,
        )?;
        self.poses.insertion_frames.charge(
            &parent_ir.model,
            &frame_transforms,
            &posed,
            &mut parent_report.losses,
        )?;
        let placed = placed_documents(&parent_ir.model);
        self.replaced
            .retain(|document, _| !placed.contains(document));
        let removed = self
            .replaced
            .keys()
            .map(cadmpeg_ir::ids::ProductDefinitionId::as_str)
            .collect::<std::collections::BTreeSet<_>>();
        if !removed.is_empty() {
            parent_ir
                .model
                .product_definitions
                .retain(|definition| !removed.contains(definition.id.as_str()));
            parent_fidelity
                .annotations
                .retain_entities(|id| !removed.contains(id));
        }
        parent_report
            .losses
            .retain(|loss| loss.code != F3dLossCode::SavedFreeEdgeBodyUnowned.kind());
        parent_report
            .losses
            .extend(crate::decode::saved_free_edge_bodies_loss(parent_ir));
        Ok(merged)
    }

    fn hold_external(&mut self, document: &str, losses: &mut Vec<LossNote>) {
        let external = F3dLossCode::AssemblyComponentsExternal.kind();
        let (held, kept) = std::mem::take(losses)
            .into_iter()
            .partition::<Vec<_>, _>(|loss| loss.code == external);
        *losses = kept;
        self.external
            .extend(held.into_iter().map(|loss| (document.to_owned(), loss)));
    }

    fn merge_placements(
        &mut self,
        parent_ir: &mut cadmpeg_ir::CadIr,
        parent_report: &mut cadmpeg_ir::codec::DecodeBody,
        parent_fidelity: &mut cadmpeg_ir::SourceFidelity,
        table: &XrefTable,
        placements: Vec<MemberPlacement<'_>>,
        (member_roots, index): (
            &mut std::collections::BTreeMap<
                cadmpeg_ir::ids::OccurrenceId,
                cadmpeg_ir::ids::OccurrenceId,
            >,
            &mut PlacementIndex,
        ),
    ) -> Result<usize, CodecError> {
        let placed = placements
            .iter()
            .map(|placement| placement.reference.id.as_str())
            .collect::<std::collections::HashSet<_>>();
        let mut unresolved = placements.len();
        let every_reference_placed = table
            .references
            .iter()
            .all(|reference| placed.contains(reference.id.as_str()));
        let mut merged = 0usize;
        for placement in placements {
            let reference = placement.reference;
            let occurrence = placement.scope;
            let design = xref::design_for(table, reference);
            let label = design.map_or(reference.relative_path.as_str(), |design| {
                design.display_name.as_str()
            });
            let path_name =
                member_message_name(self.archive, Some(table), reference.relative_path.as_str());
            let message_label = design.map_or_else(
                || path_name.clone(),
                |design| format!("{:?}", design.display_name),
            );
            if self
                .stack
                .iter()
                .any(|path| path == reference.relative_path.as_str())
            {
                super::push_loss(
                    &mut parent_report.losses,
                    F3dLossCode::XrefCycle,
                    format_args!(
                        "xref {message_label}: reference cycle through {path_name}; the occurrence was not resolved"
                    ),
                );
                continue;
            }
            let ctx = self.ctx;
            let _depth = ctx.enter_nested("f3z member reference")?;
            let member = if let Some(member) = self.members.get(reference.relative_path.as_str()) {
                self.ctx.charge_entities(
                    cadmpeg_core::decode::u64_from_index(member.occurrences.len()),
                    "F3Z repeated member occurrences",
                )?;
                member.clone()
            } else {
                let names = MemberNames {
                    path: reference.relative_path.as_str(),
                    label,
                    path_name: &path_name,
                    message: &message_label,
                };
                let Some(opened) =
                    self.open_member(parent_ir, parent_report, parent_fidelity, &names)?
                else {
                    continue;
                };
                self.finish_opened_member(
                    parent_ir,
                    parent_report,
                    parent_fidelity,
                    opened,
                    &names,
                    &occurrence,
                )?
            };
            if let Some(asset) = &member.asset {
                self.linked_assets
                    .insert(placement.parent.clone(), asset.to_ascii_lowercase());
            }
            let (mut instance, joints) =
                member.instantiate(self.ctx, &occurrence, &placement.parent)?;
            hidden::hide_contained(&member.carriers, reference, &mut instance.occurrences);
            self.joints.extend(joints);
            let child_placements = member_placements(&instance, &member.table, Some(&occurrence));
            let first = format!("f3d:{}@", member.scope);
            let this = format!("f3d:{occurrence}@");
            let mut counterparts = Vec::with_capacity(instance.occurrences.len());
            for root in &instance.occurrences {
                let counterpart = match root.id.as_str().strip_prefix(&this) {
                    Some(tail) if first != this => {
                        cadmpeg_ir::ids::OccurrenceId::mint(format!("{first}{tail}"))
                            .map_err(CodecError::malformed)?
                    }
                    _ => root.id.clone(),
                };
                counterparts.push((counterpart, root));
            }
            index.sync_definitions(&parent_ir.model);
            let placed = index.in_owner_order(counterparts);
            for (owner, root) in placed {
                if owner.as_ref() == Some(&member.definition)
                    && !crate::xref::is_document_definition(&root.prototype)
                    && root.native_ref.is_none()
                {
                    member_roots.insert(root.id.clone(), placement.parent.clone());
                }
                if let Some(owner) = owner {
                    index.place_in(&mut parent_ir.model, &owner, root.id.clone());
                }
            }
            parent_ir.model.occurrences.extend(instance.occurrences);
            index.sync_occurrences(&parent_ir.model);
            let placing = index
                .occs
                .get(&placement.parent)
                .and_then(|&pos| parent_ir.model.occurrences.get_mut(pos))
                .ok_or_else(|| CodecError::malformed("missing F3Z placing occurrence"))?;
            let document = std::mem::replace(&mut placing.prototype, member.definition.clone());
            self.replaced.insert(document, member.definition);
            self.instance_scopes
                .insert(placement.parent.clone(), format!("f3d:{occurrence}"));
            self.stack.push(reference.relative_path.as_str().to_owned());
            let descendants = self.merge_placements(
                parent_ir,
                parent_report,
                parent_fidelity,
                &member.table,
                child_placements,
                (member_roots, index),
            )?;
            self.stack.pop();
            self.component_path_tables
                .push((placement.parent.clone(), member.table.clone()));
            let added = descendants
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("F3Z merged occurrence count overflow"))?;
            merged = merged
                .checked_add(added)
                .ok_or_else(|| CodecError::malformed("F3Z merged occurrence count overflow"))?;
            unresolved = unresolved
                .checked_sub(1)
                .ok_or_else(|| CodecError::malformed("F3Z unresolved placement count underflow"))?;
            parent_report.notes.push(format!(
                "xref {message_label}: merged {path_name} as occurrence {occurrence} (shared definition; {descendants} nested occurrence(s))"
            ));
        }
        if unresolved != 0 || !every_reference_placed {
            self.unresolved.extend(self.stack.last().cloned());
        }
        Ok(merged)
    }

    fn merge_derive_sources(
        &mut self,
        parent_ir: &mut cadmpeg_ir::CadIr,
        parent_report: &mut cadmpeg_ir::codec::DecodeBody,
        parent_fidelity: &mut cadmpeg_ir::SourceFidelity,
        followed: &mut super::derives::Followed,
    ) -> Result<(), CodecError> {
        let paths = followed.member_paths();
        for (index, path) in paths.iter().enumerate() {
            let scope = format!("derive-{index}");
            if let Some(member) =
                self.merge_derive_source(parent_ir, parent_report, parent_fidelity, path, &scope)?
            {
                followed.record_merged(path, member.definition, scope);
            }
        }
        Ok(())
    }

    fn merge_derive_source(
        &mut self,
        parent_ir: &mut cadmpeg_ir::CadIr,
        parent_report: &mut cadmpeg_ir::codec::DecodeBody,
        parent_fidelity: &mut cadmpeg_ir::SourceFidelity,
        path: &str,
        scope: &str,
    ) -> Result<Option<MemberDefinition>, CodecError> {
        if let Some(member) = self.members.get(path) {
            return Ok(Some(member.clone()));
        }
        let name = member_message_name(self.archive, None, path);
        let names = MemberNames {
            path,
            label: path,
            path_name: &name,
            message: &name,
        };
        let Some((mut component, mut component_poses, sources, joints, walk)) =
            self.open_member(parent_ir, parent_report, parent_fidelity, &names)?
        else {
            return Ok(None);
        };
        derive_source::charge_insertion_frames(
            self.ctx,
            self.session.token,
            &std::mem::take(&mut component_poses.insertion_frames)
                .in_member(&name, |id| Some(id.to_owned()))?,
            &mut component.ir,
            &joints,
            (&component_poses.operations, &component_poses.superseded),
            &mut parent_report.losses,
        )?;
        let member = self.finish_opened_member(
            parent_ir,
            parent_report,
            parent_fidelity,
            (component, component_poses, sources, joints, walk),
            &names,
            scope,
        )?;
        let unplaced = member
            .occurrences
            .iter()
            .map(|occurrence| &occurrence.id)
            .collect::<std::collections::BTreeSet<_>>();
        for definition in &mut parent_ir.model.product_definitions {
            definition
                .occurrences
                .retain(|occurrence| !unplaced.contains(occurrence));
        }
        Ok(Some(member))
    }

    fn finish_opened_member(
        &mut self,
        parent_ir: &mut cadmpeg_ir::CadIr,
        parent_report: &mut cadmpeg_ir::codec::DecodeBody,
        parent_fidelity: &mut cadmpeg_ir::SourceFidelity,
        (mut component, component_poses, sources, joints, walk): super::session::MemberDecoded,
        names: &MemberNames<'_>,
        scope: &str,
    ) -> Result<MemberDefinition, CodecError> {
        self.histories
            .insert(format!("{scope}@"), (names.path.to_owned(), walk));
        self.poses.merge(component_poses, names.message, scope)?;
        crate::cam::project::merge_native(
            self.session.token,
            &mut parent_ir.native,
            &mut component.ir.native,
        );
        self.absorb_member(
            parent_ir,
            parent_report,
            parent_fidelity,
            (component, sources, joints),
            names,
            scope,
        )
    }

    fn open_member(
        &mut self,
        parent_ir: &mut cadmpeg_ir::CadIr,
        parent_report: &mut cadmpeg_ir::codec::DecodeBody,
        parent_fidelity: &mut cadmpeg_ir::SourceFidelity,
        names: &MemberNames<'_>,
    ) -> Result<Option<super::session::MemberDecoded>, CodecError> {
        use cadmpeg_ir::unknown::part::Cause;
        if self.failed.contains(names.path) {
            return Ok(None);
        }
        let part = match self.archive.members.get(names.path) {
            None => {
                let error = Cause::Undecoded.error("F3Z member is not an F3D document");
                let entry =
                    self.scan
                        .give_up_entry(self.ctx, names.path, Cause::Undecoded, error)?;
                if entry.is_none() {
                    super::push_loss(
                        &mut parent_report.losses,
                        F3dLossCode::XrefMemberMissing,
                        format_args!(
                            "xref {}: member {} is not present in the archive; the occurrence was not resolved",
                            names.message, names.path_name
                        ),
                    );
                    return Ok(None);
                }
                entry
            }
            Some(ClassifiedMember::Unreadable(_)) => return Ok(None),
            Some(ClassifiedMember::Scanned { .. }) => {
                match self
                    .session
                    .take_member(self.ctx, names.path, self.decoded, self.design)
                {
                    Ok(member) => return Ok(Some(member)),
                    Err(error) if error.is_fatal() => return Err(error),
                    Err(error) => self.scan.give_up_entry(
                        self.ctx,
                        names.path,
                        Cause::Unreadable.of(&error),
                        error,
                    )?,
                }
            }
        };
        crate::decode::commit_parts(
            self.ctx,
            part,
            parent_ir,
            parent_fidelity,
            &mut parent_report.losses,
        )?;
        self.failed.insert(names.path.to_owned());
        Ok(None)
    }

    fn absorb_member(
        &mut self,
        parent_ir: &mut cadmpeg_ir::CadIr,
        parent_report: &mut cadmpeg_ir::codec::DecodeBody,
        parent_fidelity: &mut cadmpeg_ir::SourceFidelity,
        (component, sources, joints): (
            cadmpeg_ir::codec::Decoded,
            crate::scene::Sources,
            Vec<ScopeJoint>,
        ),
        names: &MemberNames<'_>,
        occurrence: &str,
    ) -> Result<MemberDefinition, CodecError> {
        for (key, pair) in sources {
            let key = rescope(&key, occurrence)
                .ok_or_else(|| CodecError::malformed("invalid F3Z scene source identity"))?;
            self.scene_sources.insert(key, pair);
        }
        let mut child_table = xref_table_from_ir(self.ctx, self.session.token, &component.ir)?;
        let cadmpeg_ir::codec::Decoded {
            ir: mut component_ir,
            body: mut component_report,
            source_fidelity: component_fidelity,
        } = component;
        let asset = match self.archive.members.get(names.path) {
            Some(ClassifiedMember::Scanned { asset, .. }) => asset.clone(),
            Some(ClassifiedMember::Unreadable(_)) | None => None,
        };
        let definition = define_member(self.ctx, &mut component_ir, names.label, names.path)?;
        self.linear_tolerances.insert(
            format!("{occurrence}@"),
            component_ir.tolerances.linear.get(),
        );
        let targets = native_record_targets(self.session.token, &component_ir.native, occurrence);
        let mut member_parts = std::collections::BTreeSet::new();
        for stub in component_ir.native_unknowns_iter("f3d") {
            let stub = stub?;
            if stub
                .links
                .iter()
                .all(|link| !targets.contains_key(link.as_str()))
            {
                if let Some(target) = targets.get(stub.id.as_str()) {
                    member_parts.insert(target);
                }
            }
        }
        let mut carriers = std::collections::BTreeMap::new();
        if let Some(namespace) = component_ir.native.own(self.session.token) {
            for carrier in
                cadmpeg_f3d_native::native::iter_component_occurrences(self.ctx, namespace)
            {
                let carrier = carrier?;
                let id = rescope(carrier.id.as_str(), occurrence)
                    .ok_or_else(|| CodecError::malformed("invalid F3Z carrier identity"))?;
                carriers.insert(id, carrier.record_index);
            }
        }
        let native_text = TextReplacements::build(targets.iter())?;
        let map_id = |id: &str| rescope(id, occurrence);
        let mut scope = MemberRewrite {
            native_text: &native_text,
            ctx: self.ctx,
            map: &map_id,
        };
        let occurrence_start = parent_ir.model.occurrences.len();
        let inserted_prefix = format!("{occurrence}@");
        extend_topology_parallel(
            self.ctx,
            &mut parent_ir.geometry,
            component_ir.geometry,
            &native_text,
            Some(("f3d:", inserted_prefix.as_str())),
            &|id| rescope(id, occurrence),
        )?;
        parent_ir
            .model
            .extend_rewritten(component_ir.model, &mut scope)?;
        let member = MemberDefinition {
            asset,
            definition: scope.rewrite(definition)?,
            scope: occurrence.to_owned(),
            occurrences: parent_ir
                .model
                .occurrences
                .drain(occurrence_start..)
                .collect(),
            joints: joints
                .into_iter()
                .map(|joint| scope.rewrite(joint))
                .collect::<Result<_, _>>()?,
            table: {
                for reference in &mut child_table.references {
                    reference.id = rescope(&reference.id, occurrence)
                        .ok_or_else(|| CodecError::malformed("invalid F3Z reference identity"))?;
                }
                child_table
            },
            carriers,
        };
        let (fidelity, extended) = cadmpeg_f3d_native::scoped::join(
            true,
            || rescope_fidelity(component_fidelity, occurrence),
            || {
                extend_native(
                    self.ctx,
                    self.session.token,
                    &mut parent_ir.native,
                    component_ir.native,
                    occurrence,
                )
            },
        );
        extended?;
        parent_fidelity.append_component(
            fidelity?,
            component_ir.source.is_some().then_some(&member.definition),
        )?;
        if component_report.transfer.geometry_transferred() {
            parent_report.transfer = cadmpeg_ir::report::decode::DecodeTransfer::at(
                parent_report.transfer.depth(),
                true,
            );
        }
        for (_, stub) in targets
            .iter()
            .filter(|(id, stub)| id.contains(":source:part#") && member_parts.contains(stub))
        {
            cadmpeg_ir::unknown::part::link_committed(
                parent_ir,
                "f3d",
                stub,
                cadmpeg_ir::ids::Identity::from(member.definition.clone()),
            )?;
        }
        rescope_losses(
            &mut component_report.losses,
            |stream| Some(rescope_stream(stream, occurrence)),
            |message| {
                Ok(Some(format!(
                    "xref {}: {}",
                    names.message,
                    rescope_text(message, occurrence)?
                )))
            },
            |id| rescope_text(id, occurrence),
        )?;
        self.hold_external(names.path, &mut component_report.losses);
        parent_report.losses.append(&mut component_report.losses);
        self.members.insert(names.path.to_owned(), member.clone());
        Ok(member)
    }
}

fn project_operation_poses_around(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    ir: &mut cadmpeg_ir::CadIr,
    (poses, instance_scopes): (
        &std::collections::BTreeMap<String, crate::xref::operation_pose::OperationPose>,
        &InstanceScopes,
    ),
    protected: &mut std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    place_parents: impl FnOnce(
        &mut cadmpeg_ir::CadIr,
        &mut std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
        &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    ) -> Result<usize, CodecError>,
) -> Result<(usize, crate::xref_compose::operation_pose::Projection), CodecError> {
    let first = crate::xref_compose::operation_pose::project_in_members_protected(
        ctx,
        token,
        ir,
        (poses, instance_scopes),
        protected,
        losses,
        &std::collections::BTreeMap::new(),
    )?;
    let earlier = ir
        .model
        .occurrences
        .iter()
        .filter(|occurrence| first.occurrences.contains(&occurrence.id))
        .filter_map(|occurrence| Some((occurrence.id.clone(), occurrence.transform?)))
        .collect();
    let placed = place_parents(ir, protected, losses)?;
    let mut second = crate::xref_compose::operation_pose::project_in_members_protected(
        ctx,
        token,
        ir,
        (poses, instance_scopes),
        protected,
        losses,
        &earlier,
    )?;
    let mut assumed_frames = std::mem::take(&mut second.assumed_frames);
    assumed_frames.extend(
        first
            .assumed_frames
            .into_iter()
            .filter(|(definition, _)| second.kept.contains(definition)),
    );
    crate::xref_compose::operation_pose::charge_assumed_frames(&assumed_frames, losses);
    second.occurrences.extend(first.occurrences);
    protected.extend(second.occurrences.iter().cloned());
    Ok((placed, second))
}

fn placed_documents(
    model: &Model,
) -> std::collections::BTreeSet<cadmpeg_ir::ids::ProductDefinitionId> {
    model
        .occurrences
        .iter()
        .map(|occurrence| &occurrence.prototype)
        .filter(|prototype| crate::xref::is_document_definition(prototype))
        .cloned()
        .collect()
}

fn omit_unbound_member_joints(
    model: &mut Model,
    joints: &mut Vec<ScopeJoint>,
    unplaced_members: &std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    if unplaced_members.is_empty() {
        return;
    }
    let parents = crate::tree::parent_ids(&model.product_definitions, &model.occurrences);
    let mut ancestors = unplaced_members.clone();
    for member in unplaced_members {
        let mut current = member;
        for _ in 0..parents.len() {
            let Some(parent) = parents.get(current) else {
                break;
            };
            ancestors.insert(parent.clone());
            current = parent;
        }
    }
    let bound = bound_joints(joints);
    let mut omitted = std::collections::BTreeSet::new();
    joints.retain(|joint| {
        let unresolved = joint.connectors.iter().any(|connector| {
            let OperandContainer::Occurrence { occurrence, occurrence_path } = &connector.operand.container else {
                return matches!(
                    &connector.operand.container,
                    OperandContainer::External { document: Some(_) }
                );
            };
            if occurrence_path.is_empty() && connector.operand.subelements.is_empty() {
                return false;
            }
            let mut current = occurrence;
            for _ in 0..=parents.len() {
                if ancestors.contains(current) { return true; }
                let Some(parent) = parents.get(current) else { break };
                current = parent;
            }
            false
        });
        if unresolved {
            omitted.insert(joint.id.clone());
            losses.push(F3dLossCode::AssemblyJointUnprojected.note(format!(
                "joint {} stays native because its operand path crosses a member with an omitted external placement",
                joint.id
            )));
        }
        !unresolved
    });
    crate::decode::joint_descent::omit_unbound_motion_links(joints, &mut omitted, losses);
    for joint in joints {
        joint.refused |= bound
            .get(&joint.scope)
            .is_some_and(|first| omitted.contains(first));
    }
}

pub(super) fn charge_placement_bound_joints(
    model: &Model,
    joints: &[ScopeJoint],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let prototypes = model
        .occurrences
        .iter()
        .map(|occurrence| (occurrence.id.as_str(), occurrence.prototype.as_str()))
        .collect::<std::collections::HashMap<_, _>>();
    let mut placements = std::collections::BTreeMap::<&str, Vec<&str>>::new();
    for occurrence in &model.occurrences {
        placements
            .entry(occurrence.prototype.as_str())
            .or_default()
            .push(occurrence.id.as_str());
    }
    let members = model
        .product_definitions
        .iter()
        .filter_map(|definition| {
            let read_at = cadmpeg_f3d_native::ids::member_definition_key(definition.id.as_str())?;
            Some((read_at, definition.id.as_str()))
        })
        .collect::<std::collections::HashMap<_, _>>();
    let mut losses = Vec::new();
    for joint in joints {
        let Some(&definition) = cadmpeg_f3d_native::ids::member_key(joint.id.as_str())
            .and_then(|scope| members.get(scope))
        else {
            continue;
        };
        let bound = joint
            .connectors
            .iter()
            .filter_map(|connector| match &connector.operand.container {
                OperandContainer::Occurrence { occurrence, .. }
                    if prototypes.get(occurrence.as_str()) == Some(&definition) =>
                {
                    Some(occurrence.as_str())
                }
                _ => None,
            })
            .collect::<std::collections::BTreeSet<_>>();
        if bound.is_empty() {
            continue;
        }
        let missed = placements
            .get(definition)
            .into_iter()
            .flatten()
            .copied()
            .filter(|placement| !bound.contains(placement))
            .collect::<Vec<_>>();
        if missed.is_empty() {
            continue;
        }
        losses.push(F3dLossCode::AssemblyMemberJointPlacementBound.note(format!(
            "assembly joint {} names an operand of the root of member {definition} through placement {}; placement(s) {} of that member have no corresponding joint",
            joint.id,
            bound.into_iter().collect::<cadmpeg_core::text::NamedCount>(),
            missed.iter().collect::<cadmpeg_core::text::NamedCount>()
        )));
    }
    losses
}

fn bound_joints(
    joints: &[ScopeJoint],
) -> std::collections::BTreeMap<String, cadmpeg_ir::products::JointId> {
    cadmpeg_f3d_native::records::feature::scope_joint::first_by_scope(joints)
        .into_iter()
        .map(|(scope, joint)| (scope.to_owned(), joint.id.clone()))
        .collect()
}

/// Places each external occurrence at the pose that the component-path
/// carriers of the occurrences inside it store
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
///
/// A carrier names an occurrence inside the referenced design, the external
/// occurrence's placement record and some of its local owners, innermost
/// first, and stores the inner occurrence's world pose. The inner occurrence's
#[derive(Clone, Copy, PartialEq, Eq)]
enum ContainedPass {
    Ordered,
    Nested,
}

impl ContainedPass {
    fn reads(
        self,
        reference: &XrefReference,
        pose: &cadmpeg_f3d_native::records::xref::XrefContainedPose,
    ) -> bool {
        match self {
            Self::Ordered => !xref::contained_pose_is_nested(pose),
            Self::Nested => {
                reference.owned_poses.is_empty()
                    && pose.owner_record_indices.is_empty()
                    && xref::contained_pose_is_nested(pose)
                    && (nested_contained_only(reference)
                        || reference
                            .placement_source
                            .as_ref()
                            .is_some_and(|placement| {
                                xref::component_path_names_contained(
                                    &pose.frame_bytes,
                                    placement.carrier_record_index,
                                    pose.contained_record_index,
                                )
                            }))
            }
        }
    }

    fn reads_any(self, reference: &XrefReference) -> bool {
        reference
            .contained_poses
            .iter()
            .any(|pose| self.reads(reference, pose))
    }

    /// Whether this pass reports the pose when no occurrence takes it. The
    /// ordered pass reports each pose that the nested pass does not read.
    fn reports(
        self,
        reference: &XrefReference,
        pose: &cadmpeg_f3d_native::records::xref::XrefContainedPose,
    ) -> bool {
        Self::Nested.reads(reference, pose) == (self == Self::Nested)
    }

    fn places(self, reference: &XrefReference) -> bool {
        let states_other = match self {
            Self::Ordered => !reference.owned_poses.is_empty(),
            Self::Nested => !reference.nested_contained_poses.is_empty(),
        };
        states_other || self.reads_any(reference)
    }
}

type FastMap<K, V> = std::collections::HashMap<K, V, cadmpeg_ir::identity_hash::FastBuildHasher>;

/// The scope of an occurrence id, which the occurrences of one placed design
/// share.
fn occurrence_scope(occurrence: &cadmpeg_ir::products::Occurrence) -> Option<&str> {
    let (scope, _) = occurrence.id.as_str().split_once("@model:")?;
    Some(scope)
}

/// The scope that all direct children of an occurrence share.
fn child_scope<'a>(
    occurrences: &'a [cadmpeg_ir::products::Occurrence],
    children: &FastMap<usize, Vec<usize>>,
    position: usize,
) -> Option<&'a str> {
    let mut scopes = children
        .get(&position)?
        .iter()
        .map(|&child| occurrences.get(child).and_then(occurrence_scope));
    let first = scopes.next()??;
    scopes.all(|scope| scope == Some(first)).then_some(first)
}

/// The one occurrence below `position` that the placement record `record` of
/// the design placed there places.
fn contained_by_record(
    occurrences: &[cadmpeg_ir::products::Occurrence],
    children: &FastMap<usize, Vec<usize>>,
    records: &FastMap<String, u64>,
    position: usize,
    record: u64,
) -> Option<usize> {
    let scope = child_scope(occurrences, children, position)?;
    let mut found = None;
    let mut stack = vec![position];
    while let Some(parent) = stack.pop() {
        for &child in children.get(&parent).map_or(&[][..], Vec::as_slice) {
            // Another design placed below has its own record numbers.
            let Some(occurrence) = occurrences
                .get(child)
                .filter(|occurrence| occurrence_scope(occurrence) == Some(scope))
            else {
                continue;
            };
            stack.push(child);
            let placed_by = occurrence
                .native_ref
                .as_ref()
                .and_then(|id| records.get(id.as_str()));
            if placed_by == Some(&record) && found.replace(child).is_some() {
                return None;
            }
        }
    }
    found
}

/// Whether the record order leaves open that `pose` is the present pose of its
/// occurrence: the last operation of the external occurrence follows the
/// carrier, or only a timeline step after that operation admits the pose.
fn is_assumed_present(
    reference: &XrefReference,
    pose: &cadmpeg_f3d_native::records::xref::XrefNestedContainedPose,
) -> bool {
    let last = reference
        .current_pose
        .as_ref()
        .and_then(|current| current.last_operation_record_index);
    last.is_some_and(|operation| pose.carrier_record_index <= operation)
        || reference.superseding_operation(pose).is_some()
}

fn nested_contained_only(reference: &XrefReference) -> bool {
    !reference.contained_poses.is_empty()
        && reference
            .contained_poses
            .iter()
            .all(xref::contained_pose_is_nested)
}

fn place_member_boundary_poses_cached(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    tables: &[(cadmpeg_ir::ids::OccurrenceId, XrefTable)],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    protected: &mut std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
    scope: PoseScope<'_>,
    cached: &mut Option<MemberPoseIndex>,
) -> Result<usize, CodecError> {
    let mut left_identity = 0usize;
    for (boundary, table) in tables {
        let placed = place_contained_poses_in_members_cached(
            ctx,
            ir,
            table,
            losses,
            protected,
            PoseScope {
                boundary: Some(boundary),
                ..scope
            },
            cached,
        )?;
        left_identity = left_identity
            .checked_add(placed)
            .ok_or_else(|| CodecError::malformed("F3Z posed occurrence count overflow"))?;
    }
    Ok(left_identity)
}

struct MemberPoseIndex {
    records: std::collections::HashMap<String, u64, cadmpeg_ir::identity_hash::FastBuildHasher>,
    index: std::collections::HashMap<
        cadmpeg_ir::ids::OccurrenceId,
        usize,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >,
    tree: InstanceTree,
    children:
        std::collections::HashMap<usize, Vec<usize>, cadmpeg_ir::identity_hash::FastBuildHasher>,
    by_native_ref:
        std::collections::HashMap<String, Vec<usize>, cadmpeg_ir::identity_hash::FastBuildHasher>,
    own_placed: Vec<OwnPlaced>,
    posed: std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
    /// The external occurrences that the paths of contained occurrences moved.
    implied: std::collections::BTreeMap<usize, implied::ImpliedPlacement>,
    /// The occurrence whose design states the pose of each posed occurrence,
    /// or `None` for the root design.
    stated: std::collections::BTreeMap<usize, Option<usize>>,
}

impl MemberPoseIndex {
    /// The placements that keep the posed occurrences below `position` where
    /// their component paths put them when `position` moves from the world
    /// placement `before` to `after`. A design states a pose in its own frame,
    /// so only the occurrences that a design outside `position` poses stay.
    /// That design can be nested in the one whose path moves `position`: the
    /// path states the pose of `position`, not of the occurrences below it.
    /// The occurrences of `replaced` have their placement for `after` already.
    fn kept_below(
        &self,
        occurrences: &[cadmpeg_ir::products::Occurrence],
        position: usize,
        (before, after): (
            cadmpeg_ir::transform::Transform,
            cadmpeg_ir::transform::Transform,
        ),
        replaced: &[(usize, cadmpeg_ir::transform::Transform)],
    ) -> Result<Vec<(usize, cadmpeg_ir::transform::Transform)>, CodecError> {
        let overflow = |_| CodecError::malformed("F3Z kept occurrence world transform overflow");
        let inside = |frame: usize| {
            frame == position || self.tree.owners(frame).any(|owner| owner == position)
        };
        let mut kept = Vec::new();
        let mut pending = vec![(position, before, after)];
        while let Some((parent, before, after)) = pending.pop() {
            for &child in self.children.get(&parent).into_iter().flatten() {
                if replaced.iter().any(|(target, _)| *target == child) {
                    continue;
                }
                let Some(occurrence) = occurrences.get(child) else {
                    continue;
                };
                let local = occurrence.transform.unwrap_or_default();
                let stood = before.compose(local).map_err(overflow)?;
                let stays = self
                    .stated
                    .get(&child)
                    .is_some_and(|frame| !frame.is_some_and(inside));
                if stays {
                    kept.push((child, pose_below(after, stood)?));
                } else {
                    pending.push((child, stood, after.compose(local).map_err(overflow)?));
                }
            }
        }
        Ok(kept)
    }

    fn build(
        ctx: &DecodeContext<'_>,
        ir: &cadmpeg_ir::CadIr,
        namespace: &cadmpeg_ir::NativeNamespace,
        instance_scopes: &InstanceScopes,
    ) -> Result<Self, CodecError> {
        use std::collections::HashMap;
        let mut records = cadmpeg_f3d_native::native::iter_component_occurrences(ctx, namespace)
            .map(|carrier| carrier.map(|carrier| (carrier.id, u64::from(carrier.record_index))))
            .collect::<Result<HashMap<_, _, cadmpeg_ir::identity_hash::FastBuildHasher>, _>>()?;
        for reference in cadmpeg_f3d_native::native::iter_xref_references(ctx, namespace) {
            let reference = reference?;
            if let Some(source) = &reference.placement_source {
                records.insert(reference.id, source.carrier_record_index);
            }
        }
        let mut index = HashMap::with_capacity_and_hasher(
            ir.model.occurrences.len(),
            cadmpeg_ir::identity_hash::FastBuildHasher::default(),
        );
        let mut by_native_ref: HashMap<
            String,
            Vec<usize>,
            cadmpeg_ir::identity_hash::FastBuildHasher,
        > = HashMap::with_hasher(cadmpeg_ir::identity_hash::FastBuildHasher::default());
        for (position, occurrence) in ir.model.occurrences.iter().enumerate() {
            index.insert(occurrence.id.clone(), position);
            if let Some(native_ref) = &occurrence.native_ref {
                by_native_ref
                    .entry(native_ref.as_str().to_owned())
                    .or_default()
                    .push(position);
            }
        }
        let tree = InstanceTree::new(
            &ir.model.product_definitions,
            &ir.model.occurrences,
            instance_scopes,
        );
        let mut children: HashMap<usize, Vec<usize>, cadmpeg_ir::identity_hash::FastBuildHasher> =
            HashMap::with_hasher(cadmpeg_ir::identity_hash::FastBuildHasher::default());
        for position in 0..ir.model.occurrences.len() {
            if let Some(parent) = tree.parent(position) {
                children.entry(parent).or_default().push(position);
            }
        }
        Ok(Self {
            records,
            index,
            tree,
            children,
            by_native_ref,
            own_placed: Vec::new(),
            posed: std::collections::BTreeSet::new(),
            implied: std::collections::BTreeMap::new(),
            stated: std::collections::BTreeMap::new(),
        })
    }
}

fn places_before_operation_tables(reference: &XrefReference) -> bool {
    reference
        .contained_poses
        .iter()
        .all(|pose| !xref::component_path_has_inline_local_type(&pose.frame_bytes))
        && reference.owned_poses.iter().all(|pose| {
            !xref::component_path_has_inline_local_type(&pose.frame_bytes)
                && !xref::owned_path_states_chain(&pose.frame_bytes)
        })
}

fn without_superseded(
    reference: &XrefReference,
    instances: impl FnOnce() -> Vec<Vec<u64>>,
) -> std::borrow::Cow<'_, XrefReference> {
    use std::borrow::Cow;

    if !reference
        .owned_poses
        .iter()
        .any(|pose| xref::owned_path_states_chain(&pose.frame_bytes))
    {
        return Cow::Borrowed(reference);
    }
    let instances = instances();
    let superseded = |pose: &cadmpeg_f3d_native::records::xref::XrefOwnedPose| {
        xref::owned_path_states_chain(&pose.frame_bytes)
            && !instances
                .iter()
                .any(|owners| xref::owned_pose_reaches(pose, owners, true))
    };
    if !reference.owned_poses.iter().any(superseded) {
        return Cow::Borrowed(reference);
    }
    let mut current = reference.clone();
    current.owned_poses.retain(|pose| !superseded(pose));
    Cow::Owned(current)
}

fn superseded_carriers<'a>(
    stored: &'a [cadmpeg_f3d_native::records::xref::XrefOwnedPose],
    current: &'a [cadmpeg_f3d_native::records::xref::XrefOwnedPose],
    at_root: bool,
) -> impl Iterator<Item = u64> + 'a {
    let mut kept = current.iter().peekable();
    stored
        .iter()
        .filter(move |stored| kept.next_if(|pose| pose == stored).is_none())
        .skip(usize::from(at_root))
        .map(|pose| pose.carrier_record_index)
}

#[derive(Clone, Copy)]
struct PoseScope<'a> {
    token: NativeToken,
    pass: ContainedPass,
    boundary: Option<&'a cadmpeg_ir::ids::OccurrenceId>,
    instance_scopes: &'a InstanceScopes,
}

fn place_contained_poses_in_members_cached(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    table: &XrefTable,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    protected: &mut std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
    scope: PoseScope<'_>,
    cached: &mut Option<MemberPoseIndex>,
) -> Result<usize, CodecError> {
    use cadmpeg_ir::transform::Transform;
    use std::collections::{BTreeMap, BTreeSet};

    let PoseScope {
        token,
        pass,
        boundary,
        instance_scopes,
    } = scope;

    if !table.references.iter().any(|reference| {
        pass.places(reference)
            || reference
                .contained_poses
                .iter()
                .any(|pose| pass.reports(reference, pose))
            || reference
                .owned_poses
                .iter()
                .any(|pose| xref::owned_path_states_chain(&pose.frame_bytes))
    }) {
        return Ok(0);
    }
    let Some(namespace) = ir.native.own(token) else {
        return Ok(0);
    };
    let pose_index = match cached {
        Some(existing) => existing,
        None => {
            let built = MemberPoseIndex::build(ctx, ir, namespace, instance_scopes)?;
            cached.insert(built)
        }
    };
    let records = &pose_index.records;
    let tree = &pose_index.tree;
    let parent_of = |position: usize| tree.parent(position);
    let boundary_index = boundary
        .map(|id| {
            pose_index.index.get(id).copied().ok_or_else(|| {
                CodecError::malformed("F3Z component-path source occurrence is absent")
            })
        })
        .transpose()?;
    let in_scope = |position: usize| {
        boundary_index.is_none_or(|boundary| tree.owners(position).any(|owner| owner == boundary))
    };
    let source_world = match boundary_index {
        None => Transform::identity(),
        Some(boundary) => tree
            .owner_world(&ir.model.occurrences, boundary, None)?
            .compose(ir.model.occurrences[boundary].transform.unwrap_or_default())
            .map_err(|_| CodecError::malformed("F3Z component-path source frame overflow"))?,
    };
    let source_scope = boundary_index.and_then(|boundary| {
        ir.model
            .occurrences
            .iter()
            .enumerate()
            .find(|(position, _)| parent_of(*position) == Some(boundary))
            .and_then(|(_, occurrence)| {
                occurrence
                    .id
                    .as_str()
                    .split_once("@model:")
                    .map(|(scope, _)| scope)
            })
    });
    let children = &pose_index.children;
    let owners_of = |instance: usize| {
        tree.owner_records(&ir.model.occurrences, instance, boundary_index, |owner| {
            let id = owner.native_ref.as_ref()?.as_str();
            let of_source = match source_scope {
                None => cadmpeg_f3d_native::ids::member_key(id).is_none(),
                Some(scope) => owner
                    .id
                    .as_str()
                    .split_once("@model:")
                    .is_some_and(|(owner_scope, _)| owner_scope == scope),
            };
            of_source.then(|| records.get(id).copied()).flatten()
        })
    };
    let instances_of = |reference: &XrefReference| {
        pose_index
            .by_native_ref
            .get(reference.id.as_str())
            .into_iter()
            .flatten()
            .copied()
            .filter(|&position| in_scope(position))
            .collect::<Vec<_>>()
    };
    let mut superseded = NamedCount::default();
    let references = table
        .references
        .iter()
        .map(|reference| {
            let mut at_root = false;
            let current = without_superseded(reference, || {
                instances_of(reference)
                    .into_iter()
                    .filter_map(|instance| {
                        let owners = owners_of(instance).ok()?;
                        at_root |= owners.complete
                            && owners.records.is_empty()
                            && crate::xref_compose::stands_at_chain_pose(
                                reference,
                                ir.model.occurrences[instance].transform,
                            );
                        owners.complete.then_some(owners.records)
                    })
                    .collect()
            });
            for carrier in
                superseded_carriers(&reference.owned_poses, &current.owned_poses, at_root)
            {
                superseded.push(carrier_name(&reference.id, carrier));
            }
            current
        })
        .collect::<Vec<_>>();
    let mut placed = Vec::new();
    let mut disagreeing = NamedCount::default();
    let mut contained_placed = NamedCount::default();
    let mut bound = BTreeSet::new();
    let mut bound_nested = BTreeSet::new();
    let mut assumed_present = NamedCount::default();
    let mut bound_owned = BTreeSet::new();
    let mut own_counts = OwnPoseRecords::default();
    let mut own_placed = Vec::new();
    // The targets that move inside an external occurrence that stays.
    let mut inner_targets = BTreeSet::new();
    let mut implied_targets = BTreeMap::<usize, (Transform, BTreeSet<usize>)>::new();
    let mut qualified_constraints = false;
    let saved_state_native = references
        .iter()
        .flat_map(|reference| &reference.contained_poses)
        .any(|pose| !pose.owner_record_indices.is_empty() && xref::contained_pose_is_nested(pose))
        || references
            .iter()
            .flat_map(|reference| &reference.nested_contained_poses)
            .any(|pose| !pose.owner_record_indices.is_empty());
    for reference in references
        .iter()
        .map(std::ops::Deref::deref)
        .filter(|reference| pass.places(reference))
    {
        let instances = instances_of(reference);
        let instance_owners = instances
            .iter()
            .map(|&instance| owners_of(instance))
            .collect::<Result<Vec<_>, _>>()?;
        let unique_owners = |owners: &[u64]| {
            instance_owners
                .iter()
                .filter(|chain| chain.records.starts_with(owners))
                .count()
                == 1
        };
        // An insertion with its own present pose stands there: a carrier of a
        // nested design then places the occurrence that it names.
        let keeps_own_place = pass == ContainedPass::Nested
            && reference
                .current_pose
                .as_ref()
                .is_some_and(|pose| !pose.superseded);
        for (
            instance,
            OwnerRecords {
                records: owners,
                complete,
            },
        ) in instances.into_iter().zip(&instance_owners)
        {
            let independent = reference.contained_poses.iter().any(|pose| {
                !xref::contained_pose_is_nested(pose)
                    && owners.starts_with(&pose.owner_record_indices)
                    && xref::component_path_has_inline_local_type(&pose.frame_bytes)
            }) || reference.owned_poses.iter().any(|pose| {
                xref::owned_pose_reaches(pose, owners, *complete)
                    && xref::component_path_has_inline_local_type(&pose.frame_bytes)
            }) || (pass == ContainedPass::Nested
                && !nested_contained_only(reference)
                && reference
                    .contained_poses
                    .iter()
                    .any(|pose| pass.reads(reference, pose)))
                || keeps_own_place;
            qualified_constraints |= independent;
            let member_scope = child_scope(&ir.model.occurrences, children, instance);
            let mut inside = BTreeMap::<u64, Vec<(usize, Transform)>>::new();
            let mut stack = vec![(instance, Transform::identity())];
            while let Some((position, below)) = stack.pop() {
                for &child in children.get(&position).map_or(&[][..], Vec::as_slice) {
                    let Some(occurrence) = ir.model.occurrences.get(child) else {
                        continue;
                    };
                    let local = below
                        .compose(occurrence.transform.unwrap_or_default())
                        .map_err(|_| {
                            CodecError::malformed(
                                "F3Z contained occurrence transform is not finite",
                            )
                        })?;
                    let own = occurrence
                        .native_ref
                        .as_ref()
                        .map(cadmpeg_ir::ids::Identity::as_str)
                        .filter(|id| match member_scope {
                            // A native id keeps the scope of the first placement
                            // of a shared member; the occurrence id does not.
                            Some(scope) => occurrence_scope(occurrence) == Some(scope),
                            None => {
                                !independent
                                    && !cadmpeg_f3d_native::ids::member_key(id)
                                        .is_some_and(|key| key.contains("/xref/"))
                            }
                        });
                    if let Some(record) = own.and_then(|id| records.get(id)) {
                        inside.entry(*record).or_default().push((child, local));
                    }
                    stack.push((child, local));
                }
            }
            let reach = reference
                .contained_poses
                .iter()
                .filter(|pose| owners.starts_with(&pose.owner_record_indices))
                .map(|pose| pose.owner_record_indices.len())
                .max()
                .unwrap_or(0);
            let mut target_poses = BTreeMap::<usize, Vec<(usize, Transform)>>::new();
            let mut contained_targets = Vec::new();
            let mut repeated_externals = Vec::new();
            for (ordinal, pose) in reference.contained_poses.iter().enumerate() {
                if !pass.reads(reference, pose)
                    || !owners.starts_with(&pose.owner_record_indices)
                    || (independent
                        && (!unique_owners(&pose.owner_record_indices)
                            || pose.owner_record_indices.len() < reach))
                {
                    continue;
                }
                let Some([(target, below)]) =
                    inside.get(&pose.contained_record_index).map(Vec::as_slice)
                else {
                    continue;
                };
                let Some(stored) = crate::design::components::neutral_affine(
                    crate::xref::pose_rows(pose.transform),
                ) else {
                    continue;
                };
                let mut stored = source_world
                    .compose(stored)
                    .map_err(|_| CodecError::malformed("F3Z contained source pose overflow"))?;
                if independent
                    && !keeps_own_place
                    && owners.is_empty()
                    && reference.current_pose.is_some()
                    && reference.owned_poses.is_empty()
                    && reference
                        .placement_source
                        .as_ref()
                        .is_some_and(|placement| {
                            xref::component_path_names_contained(
                                &pose.frame_bytes,
                                placement.carrier_record_index,
                                pose.contained_record_index,
                            )
                        })
                {
                    if let Some(source) = crate::design::components::neutral_affine(
                        crate::xref::pose_rows(reference.transform),
                    ) {
                        let source_pose = source_world
                            .compose(source)
                            .and_then(|source| source.compose(*below))
                            .map_err(|_| {
                                CodecError::malformed("F3Z contained source frame overflow")
                            })?;
                        if agree(source_pose, stored) {
                            stored = source_world
                                .compose(
                                    ir.model.occurrences[instance].transform.unwrap_or_default(),
                                )
                                .and_then(|world| world.compose(*below))
                                .map_err(|_| {
                                    CodecError::malformed("F3Z contained current frame overflow")
                                })?;
                        }
                    }
                }
                if let Some(occurrence) = ir.model.occurrences.get(*target) {
                    protected.insert(occurrence.id.clone());
                }
                let mut implied = below
                    .try_inverse_affine()
                    .and_then(|inverse| stored.compose(inverse))
                    .map_err(|_| CodecError::malformed("F3Z contained pose is not invertible"))?;
                if let Some(placement) = pose_index.implied.get(target).filter(|_| !independent) {
                    let source = crate::design::components::neutral_affine(crate::xref::pose_rows(
                        reference.transform,
                    ));
                    if let Some(holder) = placement.holder_at_stored(
                        &ir.model.occurrences,
                        tree,
                        (*target, *below),
                        stored,
                        (instance, source),
                    )? {
                        implied = holder;
                        repeated_externals.push((pose.owner_record_indices.len(), *target, stored));
                    }
                }
                bound.insert((reference.id.as_str(), ordinal));
                let selected = if independent { *target } else { instance };
                let world_pose = if independent { stored } else { implied };
                if independent {
                    inner_targets.insert(*target);
                } else {
                    contained_targets.push((pose.owner_record_indices.len(), *target));
                }
                target_poses
                    .entry(selected)
                    .or_default()
                    .push((pose.owner_record_indices.len(), world_pose));
            }
            for (ordinal, pose) in reference
                .nested_contained_poses
                .iter()
                .enumerate()
                .filter(|_| pass == ContainedPass::Nested)
            {
                // A carrier that lists local owners states a saved state.
                if pose.superseded || !pose.owner_record_indices.is_empty() || !unique_owners(&[]) {
                    continue;
                }
                let target =
                    pose.path_record_indices
                        .iter()
                        .try_fold(instance, |position, &record| {
                            contained_by_record(
                                &ir.model.occurrences,
                                children,
                                records,
                                position,
                                record,
                            )
                        });
                let (Some(target), Some(stored)) = (
                    target,
                    crate::design::components::neutral_affine(crate::xref::pose_rows(
                        pose.transform,
                    )),
                ) else {
                    continue;
                };
                let world = source_world
                    .compose(stored)
                    .map_err(|_| CodecError::malformed("F3Z contained source pose overflow"))?;
                bound_nested.insert((reference.id.as_str(), ordinal));
                if is_assumed_present(reference, pose) {
                    assumed_present.push(carrier_name(&reference.id, pose.carrier_record_index));
                }
                qualified_constraints = true;
                inner_targets.insert(target);
                target_poses.entry(target).or_default().push((0, world));
            }
            let own = if pass == ContainedPass::Ordered && (target_poses.is_empty() || independent)
            {
                own_pose(reference, source_world, |pose| {
                    let reaches = |owners: &OwnerRecords<u64>| {
                        xref::owned_pose_reaches(pose, &owners.records, owners.complete)
                    };
                    xref::owned_pose_reaches(pose, owners, *complete)
                        && (!independent
                            || instance_owners
                                .iter()
                                .filter(|chain| reaches(chain))
                                .count()
                                == 1)
                })?
            } else {
                None
            };
            if let Some(own) = own {
                bound_owned.extend(
                    own.paths
                        .into_iter()
                        .map(|ordinal| (reference.id.as_str(), ordinal)),
                );
                match own.pose {
                    PathPose::Placed {
                        world,
                        owners: listed,
                    } => {
                        protected.insert(ir.model.occurrences[instance].id.clone());
                        placed.push((instance, world));
                        own_counts
                            .placed
                            .push(ir.model.occurrences[instance].id.as_str());
                        if *complete && listed == owners.len() {
                            own_placed.push(OwnPlaced {
                                position: instance,
                                frame: boundary_index,
                            });
                        }
                    }
                    PathPose::Disagrees => own_counts
                        .disagreeing
                        .push(ir.model.occurrences[instance].id.as_str()),
                }
            }
            for (target, poses) in target_poses {
                match path_pose(&poses) {
                    Some(PathPose::Placed {
                        world,
                        owners: listed,
                    }) if world.is_proper_rigid() => {
                        protected.insert(ir.model.occurrences[target].id.clone());
                        placed.push((target, world));
                        contained_placed.push(ir.model.occurrences[target].id.as_str());
                        let stored = crate::design::components::neutral_affine(
                            crate::xref::pose_rows(reference.transform),
                        );
                        // Only the insertion itself takes an implied placement.
                        if let Some(stored) = stored.filter(|_| !independent && target == instance)
                        {
                            let targets = contained_targets
                                .iter()
                                .filter(|(owners, _)| *owners == listed)
                                .map(|(_, target)| *target)
                                .collect();
                            implied_targets.insert(target, (stored, targets));
                        }
                        for &(_, external, pose) in repeated_externals
                            .iter()
                            .filter(|(owners, ..)| target == instance && *owners == listed)
                        {
                            placed.push((external, pose));
                        }
                    }
                    Some(_) => disagreeing.push(ir.model.occurrences[target].id.as_str()),
                    None => {}
                }
            }
        }
    }
    let mut unbound = references
        .iter()
        .map(std::ops::Deref::deref)
        .flat_map(|reference| {
            reference
                .contained_poses
                .iter()
                .enumerate()
                .filter(move |(_, pose)| pass.reports(reference, pose))
                .map(move |(ordinal, pose)| (reference.id.as_str(), ordinal, pose))
        })
        .filter(|(id, ordinal, _)| !bound.contains(&(*id, *ordinal)))
        .map(|(id, _, pose)| carrier_name(id, pose.carrier_record_index))
        .collect::<Vec<_>>();
    let mut superseded_paths = NamedCount::default();
    for reference in references
        .iter()
        .map(std::ops::Deref::deref)
        .filter(|_| pass == ContainedPass::Nested)
    {
        for (ordinal, pose) in reference.nested_contained_poses.iter().enumerate() {
            if pose.superseded {
                superseded_paths.push(carrier_name(&reference.id, pose.carrier_record_index));
            } else if !bound_nested.contains(&(reference.id.as_str(), ordinal)) {
                unbound.push(carrier_name(&reference.id, pose.carrier_record_index));
            }
        }
    }
    let unbound = unbound.iter().map(String::as_str).collect::<NamedCount>();
    for reference in references
        .iter()
        .map(std::ops::Deref::deref)
        .filter(|reference| pass == ContainedPass::Ordered && pass.places(reference))
    {
        for (ordinal, pose) in reference.owned_poses.iter().enumerate() {
            if !bound_owned.contains(&(reference.id.as_str(), ordinal)) {
                own_counts
                    .unbound
                    .push(carrier_name(&reference.id, pose.carrier_record_index));
            }
        }
    }
    if pass == ContainedPass::Ordered {
        own_counts.unbound.append(&mut superseded);
    }
    let mut left_identity = 0usize;
    let mut posed = Vec::with_capacity(placed.len());
    let mut implied = Vec::new();
    let mut moved_inside = NamedCount::default();
    let stated = placed
        .iter()
        .map(|(position, _)| (*position, boundary_index))
        .collect::<Vec<_>>();
    placed.sort_by_key(|(position, _)| tree.owners(*position).count());
    for (position, pose) in placed {
        let parent_world = tree.owner_world(&ir.model.occurrences, position, None)?;
        let local = pose_below(parent_world, pose)?;
        let mut moved = Vec::new();
        if let Some((stored, targets)) = implied_targets.remove(&position) {
            implied.push((
                position,
                implied::ImpliedPlacement {
                    local,
                    stored,
                    targets,
                },
            ));
        } else if let Some(placement) = pose_index.implied.get(&position) {
            moved = placement.moved_targets(&ir.model.occurrences, tree, position, local)?;
        }
        if inner_targets.contains(&position) {
            let before = parent_world
                .compose(ir.model.occurrences[position].transform.unwrap_or_default())
                .map_err(|_| {
                    CodecError::malformed("F3Z occurrence world transform is not finite")
                })?;
            let kept =
                pose_index.kept_below(&ir.model.occurrences, position, (before, pose), &moved)?;
            // An occurrence that keeps its place keeps the occurrences below it.
            moved.retain(|(target, _)| {
                !tree
                    .owners(*target)
                    .any(|owner| kept.iter().any(|(kept, _)| *kept == owner))
            });
            for (below, transform) in kept {
                if let Some(occurrence) = ir.model.occurrences.get_mut(below) {
                    occurrence.transform = Some(transform);
                }
            }
        }
        for (target, _) in &moved {
            moved_inside.push(ir.model.occurrences[*target].id.as_str());
        }
        for (position, local) in std::iter::once((position, local)).chain(moved) {
            let Some(occurrence) = ir.model.occurrences.get_mut(position) else {
                continue;
            };
            if occurrence.transform.unwrap_or_default().rows() == Transform::identity().rows()
                && local.rows() != Transform::identity().rows()
            {
                left_identity = left_identity
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("F3Z posed occurrence count overflow"))?;
            }
            occurrence.transform = Some(local);
            posed.push(occurrence.id.clone());
        }
    }
    pose_index.own_placed.extend(own_placed);
    pose_index.posed.extend(posed);
    pose_index.stated.extend(stated);
    pose_index.implied.extend(implied);
    losses.extend(F3dLossCode::XrefContainedPose.note_records_if_any(
        &moved_inside,
        "occurrence instance(s) inside external occurrences take the pose that their component-path carriers store; a component-path carrier of the placing design puts the external occurrences back at their stored placement.",
    ));
    let placed_message = if qualified_constraints {
        "occurrence instance(s) take component-path pose constraints in their composed owner frames; their stored placement records stay native."
    } else {
        "external occurrence instance(s) take the pose that the component-path carriers of the occurrences inside them store; their occurrence-placement matrices stay in the native frames."
    };
    losses.extend(
        F3dLossCode::XrefContainedPose.note_records_if_any(&contained_placed, placed_message),
    );
    losses.extend(F3dLossCode::XrefContainedPose.note_records_if_any(
        &assumed_present,
        "component-path carrier(s) of occurrences several placements inside external occurrences are assumed to state the present pose; the last operation that moved the external occurrence has the higher record index, or a timeline step lies between that operation and the carrier.",
    ));
    let disagree_message = if qualified_constraints {
        "occurrence instance(s) keep their local placement: equally specific component-path carriers give different poses."
    } else {
        "external occurrence instance(s) keep their placement: the component-path carriers of the occurrences inside them give different poses."
    };
    losses.extend(
        F3dLossCode::XrefContainedPoseDisagrees.note_records_if_any(&disagreeing, disagree_message),
    );
    own_counts.charge(losses);
    let unbound_message = if qualified_constraints || saved_state_native {
        "contained component-path carrier(s) stay native: their member, target, owner scope or saved state is unresolved, or a carrier lists more of the instance's owners."
    } else {
        "component-path carrier(s) of occurrences inside external occurrences name no merged instance with their owner chain; they stay native."
    };
    losses.extend(
        F3dLossCode::XrefContainedPoseNative.note_records_if_any(&unbound, unbound_message),
    );
    losses.extend(F3dLossCode::XrefContainedPoseNative.note_records_if_any(
        &superseded_paths,
        "component-path carrier(s) of occurrences several placements inside external occurrences are assumed to state the pose from before the first placement of their path moved; they stay native, and the occurrences follow the placements above them.",
    ));
    Ok(left_identity)
}

#[derive(Default)]
struct PlacementIndex {
    defs: cadmpeg_f3d_native::history_records::fast_map::FastMap<
        cadmpeg_ir::ids::ProductDefinitionId,
        usize,
    >,
    owners: cadmpeg_f3d_native::history_records::fast_map::FastMap<
        cadmpeg_ir::ids::OccurrenceId,
        (cadmpeg_ir::ids::ProductDefinitionId, usize),
    >,
    def_children:
        Vec<cadmpeg_f3d_native::history_records::fast_map::FastSet<cadmpeg_ir::ids::OccurrenceId>>,
    occs: cadmpeg_f3d_native::history_records::fast_map::FastMap<
        cadmpeg_ir::ids::OccurrenceId,
        usize,
    >,
    defs_indexed: usize,
    occs_indexed: usize,
}

impl PlacementIndex {
    fn from_model(model: &Model) -> Self {
        let mut index = Self::default();
        index.sync_definitions(model);
        index.sync_occurrences(model);
        index
    }

    fn sync_definitions(&mut self, model: &Model) {
        for (def_idx, def) in model
            .product_definitions
            .iter()
            .enumerate()
            .skip(self.defs_indexed)
        {
            self.defs.insert(def.id.clone(), def_idx);
            let mut set = cadmpeg_f3d_native::history_records::fast_map::FastSet::default();
            for (pos, child) in def.occurrences.iter().enumerate() {
                self.owners
                    .entry(child.clone())
                    .or_insert_with(|| (def.id.clone(), pos));
                set.insert(child.clone());
            }
            self.def_children.push(set);
        }
        self.defs_indexed = model.product_definitions.len();
    }

    fn sync_occurrences(&mut self, model: &Model) {
        for (pos, occ) in model.occurrences.iter().enumerate().skip(self.occs_indexed) {
            self.occs.insert(occ.id.clone(), pos);
        }
        self.occs_indexed = model.occurrences.len();
    }

    fn in_owner_order<T>(
        &self,
        counterparts: Vec<(cadmpeg_ir::ids::OccurrenceId, T)>,
    ) -> Vec<(Option<cadmpeg_ir::ids::ProductDefinitionId>, T)> {
        let mut placed = counterparts
            .into_iter()
            .map(|(c, item)| {
                let (owner, pos) = self
                    .owners
                    .get(&c)
                    .map_or((None, None), |(id, pos)| (Some(id.clone()), Some(*pos)));
                (owner, pos, item)
            })
            .collect::<Vec<_>>();
        placed.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
        placed.into_iter().map(|(o, _, i)| (o, i)).collect()
    }

    fn place_in(
        &mut self,
        model: &mut Model,
        owner: &cadmpeg_ir::ids::ProductDefinitionId,
        occurrence: cadmpeg_ir::ids::OccurrenceId,
    ) {
        if let Some(&def_idx) = self.defs.get(owner) {
            let def = &mut model.product_definitions[def_idx];
            let pos = def.occurrences.len();
            let inserted = crate::tree::place_in_if_new(def, occurrence.clone(), |_, occ| {
                self.def_children[def_idx].insert(occ.clone())
            });
            if inserted {
                self.owners
                    .entry(occurrence)
                    .or_insert_with(|| (owner.clone(), pos));
            }
        }
    }
}

impl MemberDefinition {
    fn instantiate(
        &self,
        ctx: &DecodeContext<'_>,
        scope: &str,
        parent: &cadmpeg_ir::ids::OccurrenceId,
    ) -> Result<(Model, Vec<ScopeJoint>), CodecError> {
        let prefix = format!("f3d:{}@", self.scope);
        let occurrences = self.occurrences.iter().map(|occurrence| {
            let id = occurrence.id.as_str();
            let tail = id
                .strip_prefix(&prefix)
                .ok_or_else(|| CodecError::malformed("invalid F3Z member instance scope"))?;
            Ok((id, format!("f3d:{scope}@{tail}")))
        });
        let ids = occurrences.collect::<Result<std::collections::BTreeMap<_, _>, CodecError>>()?;
        let rewrite =
            |id: &str| Ok::<_, CodecError>(ids.get(id).cloned().unwrap_or_else(|| id.to_owned()));
        let occurrences = self
            .occurrences
            .iter()
            .map(|occurrence| {
                cadmpeg_ir::schema::rewrite::identities(ctx, occurrence.clone(), rewrite)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let joints = if scope == self.scope {
            self.joints.as_slice()
        } else {
            &[]
        };
        let joints = joints
            .iter()
            .map(|joint| {
                let mut joint =
                    cadmpeg_ir::schema::rewrite::identities(ctx, joint.clone(), rewrite)?;
                for connector in &mut joint.connectors {
                    if connector.operand.container == OperandContainer::Root {
                        connector.operand.container = OperandContainer::Occurrence {
                            occurrence: parent.clone(),
                            occurrence_path: Vec::new(),
                        };
                        connector.member_root = Some(self.definition.clone());
                    }
                }
                Ok(joint)
            })
            .collect::<Result<Vec<_>, CodecError>>()?;
        let instance = Model {
            occurrences,
            ..Model::default()
        };
        Ok((instance, joints))
    }
}

fn define_member(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    label: &str,
    document: &str,
) -> Result<cadmpeg_ir::ids::ProductDefinitionId, CodecError> {
    use cadmpeg_ir::products::{ProductDefinition, Storage};
    use cadmpeg_ir::ExternalDocument;

    if ir.model.occurrences.is_empty() {
        ir.model.product_definitions.retain(|definition| {
            !definition
                .id
                .as_str()
                .ends_with(cadmpeg_f3d_native::ids::STORED_FRAME_GROUP_SUFFIX)
        });
    }
    let (top_level, mut identity, part_number, description) = ir
        .model
        .product_definitions
        .iter()
        .position(|row| row.id == crate::tree::file_root_id())
        .map(|position| {
            let root = ir.model.product_definitions.remove(position);
            let document = match root.storage {
                Storage::File { document, .. } => document,
                _ => ExternalDocument::default(),
            };
            (
                root.occurrences,
                document,
                root.part_number,
                root.description,
            )
        })
        .unwrap_or_default();
    let owned = ir
        .model
        .product_definitions
        .iter()
        .flat_map(|definition| &definition.bodies)
        .collect::<std::collections::BTreeSet<_>>();
    let bodies = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| !owned.contains(&body.id))
        .map(|body| body.id.clone())
        .collect();
    identity.path = cadmpeg_core::text::NonBlankString::new(document);
    let source = ir
        .source
        .clone()
        .ok_or_else(|| CodecError::malformed("F3Z member decoded without its source"))?;
    let storage = Storage::File {
        document: identity,
        source: Some(source),
    };
    let id = cadmpeg_f3d_native::ids::archive_product_definition_id();
    if let Some(definition) = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|row| row.id == id)
    {
        definition.bodies.extend(bodies);
        definition.label = (!label.trim().is_empty()).then(|| label.to_owned());
        definition.occurrences.extend(top_level);
        definition.part_number = part_number.or(definition.part_number.take());
        definition.description = description.or(definition.description.take());
        definition.storage = storage;
        return Ok(id);
    }
    ctx.charge_entities(1, "F3Z member product definition")?;
    let mut definition = ProductDefinition::new(id.clone(), storage);
    definition.label = (!label.trim().is_empty()).then(|| label.to_owned());
    definition.bodies = bodies;
    definition.occurrences = top_level;
    definition.part_number = part_number;
    definition.description = description;
    ir.model.product_definitions.push(definition);
    Ok(id)
}

fn rescope_fidelity(
    mut fidelity: SourceFidelity,
    occurrence: &str,
) -> Result<SourceFidelity, CodecError> {
    fidelity
        .annotations
        .retain_entities(|id| id != cadmpeg_f3d_native::ids::FILE_ROOT_DEFINITION_ID);
    fidelity.rescope(&|id| rescope(id, occurrence), &|stream| {
        Some(rescope_stream(stream, occurrence))
    })?;
    Ok(fidelity)
}

fn rescope_stream(stream: &str, occurrence: &str) -> String {
    format!("f3d:{occurrence}@{stream}")
}

fn occurrence_key(reference: &XrefReference) -> String {
    let role = occurrence_component(&reference.neutron_role);
    format!(
        "role-{role}/reference-{}/occurrence-{}",
        reference.ordinal, reference.occurrence_ordinal
    )
}

fn occurrence_component(text: &str) -> String {
    cadmpeg_f3d_native::ids::identity_key_component(text).replace('/', "%2F")
}

/// The definitions of a document that [`define_member`] states as the one
/// definition of the member.
const OWN_DEFINITIONS: [&str; 2] = [
    cadmpeg_f3d_native::ids::ARCHIVE_PRODUCT_DEFINITION_ID,
    cadmpeg_f3d_native::ids::FILE_ROOT_DEFINITION_ID,
];

pub(super) fn rescope(text: &str, occurrence: &str) -> Option<String> {
    if OWN_DEFINITIONS.contains(&text) {
        let placing = occurrence.rsplit_once("/xref/").map(|(placing, _)| placing);
        return cadmpeg_f3d_native::ids::member_definition_id(placing, occurrence)
            .ok()
            .map(|id| id.as_str().to_owned());
    }
    cadmpeg_f3d_native::ids::qualify(text, occurrence)
}

/// The ranges of `text` that stand in double quotes. A message prints text of
/// the file with `{:?}`, so that [`rescope_text`] changes the identities of the
/// decoder and not the text of the file.
fn quoted(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut open = None;
    let mut escaped = false;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'\\' if open.is_some() => escaped = !escaped,
            b'"' if !escaped => match open.take() {
                Some(start) => ranges.push(start..at),
                None => open = Some(at),
            },
            _ => escaped = false,
        }
    }
    ranges
}

/// Scan `text` for `SCHEME_PREFIX` occurrences and rewrite each using `rewrite`.
///
/// `rewrite` receives `(full_from_scheme, head_before_delimiter, rest_starting_at_delimiter)`
/// and returns `Some((bytes_consumed_after_scheme, replacement))` to replace that span.
pub(super) fn rewrite_scheme_ids(
    text: &str,
    skip_quoted: bool,
    mut rewrite: impl FnMut(&str, &str, &str) -> Option<(usize, String)>,
) -> Result<Option<String>, CodecError> {
    use cadmpeg_f3d_native::ids::SCHEME_PREFIX;
    let quoted = if skip_quoted {
        quoted(text)
    } else {
        Vec::new()
    };
    let mut out = TextRewrite::new(text);
    let mut last = 0;
    for (at, _) in text.match_indices(SCHEME_PREFIX) {
        if at < last || quoted.iter().any(|range| range.contains(&at)) {
            continue;
        }
        let Some(start) = at.checked_add(SCHEME_PREFIX.len()) else {
            continue;
        };
        let rest = &text[start..];
        let end = rest
            .find(|c: char| c == '@' || c == ':' || c.is_whitespace())
            .unwrap_or(rest.len());
        let Some((span, replacement)) = rewrite(&text[at..], &rest[..end], &rest[end..]) else {
            continue;
        };
        let Some(next_last) = start.checked_add(span) else {
            continue;
        };
        out.replace(start..next_last)
            .map_err(CodecError::malformed)?
            .push_str(&replacement);
        last = next_last;
    }
    Ok(out.finish())
}

fn rescope_text(text: &str, occurrence: &str) -> Result<String, CodecError> {
    use cadmpeg_f3d_native::ids::SCHEME_PREFIX;
    rewrite_scheme_ids(text, true, |full, head, after| {
        if let Some(own) = OWN_DEFINITIONS.iter().find(|own| full.starts_with(**own)) {
            if let Some(definition) = rescope(own, occurrence) {
                let tail = definition
                    .strip_prefix(SCHEME_PREFIX)
                    .unwrap_or(&definition)
                    .to_owned();
                return Some((own.len().checked_sub(SCHEME_PREFIX.len())?, tail));
            }
        }
        if !after.starts_with('@') && !full.starts_with(crate::cam::MEMBER_SCOPE) {
            return Some((head.len(), format!("{occurrence}@{head}")));
        }
        None
    })
    .map(|rewritten| rewritten.unwrap_or_else(|| text.to_owned()))
}

fn native_record_targets(
    token: NativeToken,
    native: &Native,
    occurrence: &str,
) -> std::collections::BTreeMap<String, String> {
    native
        .own(token)
        .into_iter()
        .flat_map(|namespace| namespace.arenas().values().flatten())
        .filter_map(|record| {
            rescope(record.id(), occurrence).map(|target| (record.id().to_owned(), target))
        })
        .collect()
}

pub(super) fn rescope_losses(
    losses: &mut [LossNote],
    stream_map: impl Fn(&str) -> Option<String>,
    message_map: impl Fn(&str) -> Result<Option<String>, CodecError>,
    id_map: impl Fn(&str) -> Result<String, CodecError>,
) -> Result<(), CodecError> {
    for loss in losses {
        cadmpeg_ir::unknown::part::rescope_stream(loss, &stream_map)?;
        if let Some(message) = message_map(&loss.message)? {
            loss.message = message;
        }
        cadmpeg_ir::unknown::part::map_give_up(loss, &id_map)?;
        let moved = loss
            .subjects()
            .map(|id| Ok((id.to_owned(), id_map(id)?)))
            .collect::<Result<std::collections::BTreeMap<_, _>, CodecError>>()?;
        loss.map_subjects(|id| moved.get(id).map_or(id, String::as_str).to_owned());
    }
    Ok(())
}

pub(super) struct MemberRewrite<'r, 'a> {
    pub(super) native_text: &'r TextReplacements<'r>,
    pub(super) ctx: &'r DecodeContext<'a>,
    pub(super) map: &'r dyn Fn(&str) -> Option<String>,
}

impl EntityRewrite for MemberRewrite<'_, '_> {
    type Error = CodecError;

    fn rewrite<T: cadmpeg_ir::schema::rewrite::typed::RewriteIdentities>(
        &mut self,
        entity: T,
    ) -> Result<T, CodecError> {
        let mut map =
            IdentityMap::new(|id: &str| Ok((self.map)(id).unwrap_or_else(|| id.to_owned())))
                .with_text_replacements(self.native_text);
        let rewritten = entity.rewrite_identities(self.ctx, &mut map);
        map.finish()?;
        rewritten
    }
}

fn extend_native(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: &mut Native,
    mut component: Native,
    occurrence: &str,
) -> Result<(), CodecError> {
    let Some(mut source) = component.own_remove(token) else {
        return Ok(());
    };
    let target = root.own_mut(token);
    let mut arenas = Vec::new();
    for name in cadmpeg_f3d_native::native::F3D_ARENA_NAMES
        .iter()
        .copied()
        .chain(std::iter::once("unknowns"))
    {
        let Some((key, records)) = source.arenas_mut().remove_entry(name) else {
            continue;
        };
        if !records.is_empty() {
            arenas.push((name, key, records));
        }
    }
    let mut rescoped = arenas
        .iter()
        .map(|(_, _, records)| Vec::with_capacity(records.len()))
        .collect::<Vec<Vec<NativeRecord>>>();
    let sources = arenas
        .iter()
        .map(|(name, _, records)| (*name, records.as_slice()))
        .collect::<Vec<_>>();
    for (at, records) in map_arena_chunks(ctx, &sources, |ctx, name, records| {
        records
            .iter()
            .map(|record| {
                super::native_ids::rescope_record(ctx, record, name, &|text| {
                    rescope(text, occurrence)
                })
            })
            .collect::<Result<Vec<_>, _>>()
    })? {
        rescoped[at].extend(records);
    }
    for ((_, key, _), records) in arenas.into_iter().zip(rescoped) {
        target.arenas_mut().entry(key).or_default().extend(records);
    }
    Ok(())
}

pub(super) fn map_arena_chunks<T: Send>(
    ctx: &DecodeContext<'_>,
    arenas: &[(&str, &[NativeRecord])],
    run: impl Fn(&DecodeContext<'_>, &str, &[NativeRecord]) -> Result<T, CodecError> + Sync,
) -> Result<Vec<(usize, T)>, CodecError> {
    let workers = cadmpeg_core::parallelism();
    let total: usize = arenas.iter().map(|(_, records)| records.len()).sum();
    let size = total
        .checked_div(workers)
        .ok_or_else(|| CodecError::malformed("F3Z arena chunk worker count is zero"))?
        .clamp(16, 128);
    let chunks = arenas
        .iter()
        .enumerate()
        .flat_map(|(at, (_, records))| records.chunks(size).map(move |chunk| (at, chunk)))
        .collect::<Vec<_>>();
    let schedule = Schedule::at_once(workers).when(total >= 16);
    ctx.try_map_ordered_with(schedule, &chunks, |ctx, &(at, chunk)| {
        Ok((at, run(ctx, arenas[at].0, chunk)?))
    })
}

fn make_rewrite_map<'a>(
    use_bijective: bool,
    bijective_prefix: Option<(&str, &str)>,
    text: &'a TextReplacements<'a>,
    map_fn: &'a (dyn Fn(&str) -> Option<String> + Sync),
) -> IdentityMap<'a> {
    let base = if use_bijective {
        bijective_prefix.and_then(|(format_prefix, inserted_prefix)| {
            IdentityMap::bijective_prefix(format_prefix, inserted_prefix, |id: &str| {
                Ok(map_fn(id).unwrap_or_else(|| id.to_owned()))
            })
        })
    } else {
        None
    };
    base.unwrap_or_else(|| {
        IdentityMap::new(|id: &str| Ok(map_fn(id).unwrap_or_else(|| id.to_owned())))
    })
    .with_text_replacements(text)
}

pub(super) fn extend_topology_parallel(
    ctx: &DecodeContext<'_>,
    target: &mut cadmpeg_ir::brep::Topology,
    source: cadmpeg_ir::brep::Topology,
    native_text: &TextReplacements<'_>,
    bijective_prefix: Option<(&str, &str)>,
    map_fn: &(dyn Fn(&str) -> Option<String> + Sync),
) -> Result<(), CodecError> {
    let empty_text = TextReplacements::default();
    let map = || make_rewrite_map(true, bijective_prefix, &empty_text, map_fn);
    let non_bijective_map = || make_rewrite_map(false, bijective_prefix, &empty_text, map_fn);
    let native_map = || make_rewrite_map(false, bijective_prefix, native_text, map_fn);
    macro_rules! extend {
        ($map:expr; $($arena:ident),* $(,)?) => {$(
            target
                .$arena
                .extend(cadmpeg_ir::schema::rewrite::arena(ctx, source.$arena, $map)?);
        )*};
    }
    extend!(&non_bijective_map; bodies);
    extend!(&map; regions, shells, faces, loops, coedges, edges, vertices, points);
    extend!(&map; surfaces, curves, pcurves);
    extend!(&native_map; subds, procedural_surfaces, procedural_curves);
    Ok(())
}

#[cfg(test)]
mod tests {
    mod contained;
    mod fidelity;
    mod linked_members;
    mod occurrence;
    mod operation_poses;
    mod rigid_groups;
    mod unplaced;

    use super::define_member;

    fn member_source() -> cadmpeg_ir::SourceMeta {
        cadmpeg_ir::SourceMeta::classified(
            cadmpeg_core::dialect::DialectLayers::of(
                cadmpeg_core::dialect::DialectMatch::admitted(
                    cadmpeg_core::dialect::DialectId::parse("f3d:manifest-3-2-0-0").unwrap(),
                ),
            ),
            std::collections::BTreeMap::new(),
        )
    }

    #[test]
    fn instance_occurrences_are_placed_in_their_owner_source_order() {
        use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
        use cadmpeg_ir::products::{ProductDefinition, Storage};

        let occurrence =
            |name: &str| OccurrenceId::mint(format!("f3d:test:occurrence#{name}")).unwrap();
        let mut owner = ProductDefinition::new(
            ProductDefinitionId::mint("f3d:test:component#owner").unwrap(),
            Storage::Embedded,
        );
        owner.occurrences = vec![
            occurrence("d"),
            occurrence("b"),
            occurrence("c"),
            occurrence("a"),
        ];
        let definitions = [owner];
        let arena = ["a", "b", "c", "d"];
        let model = cadmpeg_ir::document::Model {
            product_definitions: definitions.to_vec(),
            ..Default::default()
        };
        let placed = super::PlacementIndex::from_model(&model)
            .in_owner_order(arena.iter().map(|name| (occurrence(name), *name)).collect());
        let names = placed.iter().map(|(_, name)| *name).collect::<Vec<_>>();
        assert_eq!(names, ["d", "b", "c", "a"]);
        assert!(placed
            .iter()
            .all(|(owner, _)| owner.as_ref() == Some(&definitions[0].id)));
    }

    #[test]
    fn member_definition_obeys_the_entity_limit() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::default();
        policy.limits.max_entities = 0;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.source = Some(member_source());
        let error = define_member(&ctx, &mut ir, "member", "member.f3d").unwrap_err();
        assert!(matches!(error, cadmpeg_core::CodecError::ResourceLimit(_)));
        assert!(ir.model.product_definitions.is_empty());
    }
}
