// SPDX-License-Identifier: Apache-2.0
//! Shared product definitions and instance trees for decoded F3Z members.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationBuilder, StreamHandle};
use cadmpeg_ir::document::{EntityRewrite, Model};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities, TextReplacements};
use cadmpeg_ir::SourceFidelity;
use cadmpeg_ir::{Native, NativeRecord};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

pub(crate) mod derive_source;
mod hidden;
pub(crate) mod pose_passes;

use super::archive::ClassifiedMember;
use super::{F3zDecodedMember, F3zSession};
use crate::container::ContainerScan;
use crate::decode::joint_descent::{rebind_joint_descent, JointRebind};
use crate::loss::F3dLossCode;
use crate::records::feature::scope_joint::{OperandContainer, ScopeJoint};
use crate::records::xref::XrefReference;
use crate::xref::{self, XrefTable};
use crate::xref_compose::insertion_frame::InsertionFrames;
use crate::xref_compose::own_path::OwnPlaced;

/// The name that a merge message gives the member path `path`.
fn member_message_name<'a>(
    archive: &super::archive::ArchiveSession,
    table: Option<&XrefTable>,
    path: &'a str,
) -> std::borrow::Cow<'a, str> {
    let members = archive.members.keys().map(String::as_str);
    xref::message_name(
        path,
        members.chain(table.into_iter().flat_map(XrefTable::paths)),
    )
}

/// What the merge states beside the merged document.
#[derive(Default)]
pub(super) struct Stated {
    pub(super) instance_scopes: InstanceScopes,
    pub(super) histories: std::collections::BTreeMap<String, (String, super::session::RootWalk)>,
    pub(super) joints: Vec<ScopeJoint>,
    /// The linear tolerance of each member by its identity prefix, in
    /// millimetres.
    pub(super) linear_tolerances: std::collections::HashMap<String, f64>,
}

/// Merges the root document's recursively reachable members in archive scope.
/// Where the root, whose decode `report` holds, delivers design, so does every
/// member.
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
        operation_poses: poses.operations,
        insertion_frames: poses.insertion_frames,
        scene_sources,
        operation_protected: std::collections::BTreeSet::new(),
        component_path_tables: Vec::new(),
        linked_assets: std::collections::BTreeMap::new(),
        instance_scopes: &mut instance_scopes,
        joints,
        linear_tolerances: std::collections::HashMap::new(),
        histories: std::collections::BTreeMap::new(),
    };
    let merged = merger.merge(ir, report, fidelity, &table)?;
    merger.merge_derive_sources(ir, report, fidelity, followed)?;
    let MergeSession {
        joints,
        linear_tolerances,
        histories,
        ..
    } = merger;
    Ok((
        merged,
        Stated {
            instance_scopes,
            histories,
            joints,
            linear_tolerances,
        },
    ))
}

/// The identity scope of the member instance each merged occurrence places.
pub(super) type InstanceScopes = std::collections::BTreeMap<cadmpeg_ir::ids::OccurrenceId, String>;

fn xref_table_from_ir(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &cadmpeg_ir::CadIr,
) -> Result<XrefTable, CodecError> {
    fn load_arena<T: DeserializeOwned>(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::NativeNamespace,
        name: &str,
    ) -> Result<Vec<T>, CodecError> {
        match namespace.arena_as_for_decode(ctx, name) {
            Ok(records) => Ok(records),
            Err(error) => match CodecError::from(error) {
                error @ CodecError::ResourceLimit(_) => Err(error),
                CodecError::Malformed(message) => Err(CodecError::malformed(format_args!(
                    "invalid F3D native data: {message}"
                ))),
                error => Err(error),
            },
        }
    }
    let Some(namespace) = ir.native.own(token) else {
        return Ok(XrefTable::default());
    };
    let references: Vec<XrefReference> = load_arena(ctx, namespace, "xref_references")?;
    let unplaced_references = references
        .iter()
        .filter(|reference| !xref::has_projected_placement(reference, &ir.model.occurrences))
        .map(|reference| reference.id.clone())
        .collect();
    Ok(XrefTable {
        designs: load_arena(ctx, namespace, "xref_designs")?,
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
            let neutral = crate::ids::neutral_xref_occurrence_id(
                reference.ordinal,
                reference.occurrence_ordinal,
            );
            let expected = containing_scope
                .and_then(|scope| rescope(neutral.as_str(), scope))
                .unwrap_or_else(|| neutral.as_str().to_owned());
            if occurrence.id.as_str() != expected {
                scope = format!(
                    "{scope}/instance-{}",
                    EscapedOccurrenceComponent(occurrence.id.as_str())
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
}

/// State shared by recursive F3Z reference traversal.
struct MergeSession<'r, 'a> {
    ctx: &'r DecodeContext<'a>,
    scan: &'r ContainerScan<'a>,
    archive: &'r super::archive::ArchiveSession,
    session: &'r F3zSession<'a>,
    /// Whether the archive delivers design.
    design: bool,
    decoded: &'r mut std::collections::BTreeMap<String, F3zDecodedMember>,
    stack: Vec<String>,
    members: std::collections::BTreeMap<String, MemberDefinition>,
    /// Members given up, by path. A member is given up once, and its one
    /// give-up states the failure for every reference to it.
    failed: std::collections::BTreeSet<String>,
    /// Documents with a reference that no merged member resolves, by path.
    unresolved: std::collections::BTreeSet<String>,
    /// The losses that say that a document places designs outside it, with the
    /// path of the document. They stay where a reference stays unresolved.
    external: Vec<(String, LossNote)>,
    operation_poses: std::collections::BTreeMap<String, crate::xref::operation_pose::OperationPose>,
    /// The compact legacy placements of the merged documents.
    insertion_frames: InsertionFrames,
    scene_sources: &'r mut crate::scene::Sources,
    operation_protected: std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
    component_path_tables: Vec<(cadmpeg_ir::ids::OccurrenceId, XrefTable)>,
    linked_assets: std::collections::BTreeMap<cadmpeg_ir::ids::OccurrenceId, String>,
    instance_scopes: &'r mut InstanceScopes,
    joints: Vec<ScopeJoint>,
    histories: std::collections::BTreeMap<String, (String, super::session::RootWalk)>,
    linear_tolerances: std::collections::HashMap<String, f64>,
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
        let placed_documents = placed_documents(&parent_ir.model);
        let mut member_roots = std::collections::BTreeMap::new();
        let session = self.session;
        self.hold_external(&session.model_root, &mut parent_report.losses);
        let merged = self.merge_placements(
            parent_ir,
            parent_report,
            parent_fidelity,
            table,
            placements,
            &mut member_roots,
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
        let frame_transforms = self.insertion_frames.transforms(&parent_ir.model);
        let posed = pose_passes::PosePasses {
            token: self.session.token,
            table,
            member_tables: &self.component_path_tables,
            operation_poses: &self.operation_poses,
            instance_scopes: self.instance_scopes,
            joints: &mut self.joints,
        }
        .place(
            self.ctx,
            parent_ir,
            &mut self.operation_protected,
            &mut parent_report.losses,
        )?;
        self.insertion_frames.charge(
            &parent_ir.model,
            &frame_transforms,
            &posed,
            &mut parent_report.losses,
        );
        // A document that a member definition now stands for at every
        // placement was read.
        let placed = self::placed_documents(&parent_ir.model);
        parent_ir.model.product_definitions.retain(|definition| {
            !placed_documents.contains(&definition.id) || placed.contains(&definition.id)
        });
        parent_report
            .losses
            .retain(|loss| loss.code != F3dLossCode::SavedFreeEdgeBodyUnowned.kind());
        parent_report
            .losses
            .extend(crate::decode::saved_free_edge_bodies_loss(parent_ir));
        Ok(merged)
    }

    /// Take the losses that say that `document` places designs outside it out
    /// of its report, until its references are merged.
    fn hold_external(&mut self, document: &str, losses: &mut Vec<LossNote>) {
        let external = F3dLossCode::AssemblyComponentsExternal.kind();
        let (held, kept) = std::mem::take(losses)
            .into_iter()
            .partition::<Vec<_>, _>(|loss| loss.code == external);
        *losses = kept;
        self.external
            .extend(held.into_iter().map(|loss| (document.to_owned(), loss)));
    }

    /// Merge the members that `placements` name into the document at the top
    /// of the stack, whose references `table` holds.
    fn merge_placements(
        &mut self,
        parent_ir: &mut cadmpeg_ir::CadIr,
        parent_report: &mut cadmpeg_ir::codec::DecodeBody,
        parent_fidelity: &mut cadmpeg_ir::SourceFidelity,
        table: &XrefTable,
        placements: Vec<MemberPlacement<'_>>,
        member_roots: &mut std::collections::BTreeMap<
            cadmpeg_ir::ids::OccurrenceId,
            cadmpeg_ir::ids::OccurrenceId,
        >,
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
            let message_label = design.map_or(&*path_name, |design| design.display_name.as_str());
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
            if self.failed.contains(reference.relative_path.as_str()) {
                continue;
            }
            let member = if let Some(member) = self.members.get(reference.relative_path.as_str()) {
                self.ctx.charge_entities(
                    cadmpeg_core::decode::u64_from_index(member.occurrences.len()),
                    "F3Z repeated member occurrences",
                )?;
                member.clone()
            } else {
                let Some(member) = self.archive.members.get(reference.relative_path.as_str())
                else {
                    if let Some(part) = self.scan.give_up_entry(
                        self.ctx,
                        &reference.relative_path,
                        cadmpeg_ir::unknown::part::Cause::Undecoded,
                        crate::loss::give_up_error(
                            cadmpeg_ir::unknown::part::Cause::Undecoded,
                            "F3Z member is not an F3D document",
                        ),
                    )? {
                        parent_report.losses.extend(crate::decode::commit_parts(
                            self.ctx,
                            [part],
                            parent_ir,
                            parent_fidelity,
                        )?);
                        self.failed
                            .insert(reference.relative_path.as_str().to_owned());
                    } else {
                        super::push_loss(
                            &mut parent_report.losses,
                            F3dLossCode::XrefMemberMissing,
                            format_args!(
                                "xref {message_label}: member {path_name} is not present in the archive; the occurrence was not resolved"
                            ),
                        );
                    }
                    continue;
                };
                match member {
                    ClassifiedMember::Scanned { .. } => {}
                    ClassifiedMember::Unreadable(_) => continue,
                }
                let (component, component_joints) = match self.session.take_member(
                    self.ctx,
                    reference.relative_path.as_str(),
                    self.decoded,
                    self.design,
                ) {
                    Ok((component, component_poses, component_sources, component_joints, walk)) => {
                        self.histories.insert(
                            format!("{occurrence}@"),
                            (reference.relative_path.as_str().to_owned(), walk),
                        );
                        for (key, pair) in component_sources {
                            let key = rescope(&key, &occurrence).ok_or_else(|| {
                                CodecError::malformed("invalid F3Z scene source identity")
                            })?;
                            self.scene_sources.insert(key, pair);
                        }
                        for (key, pose) in &component_poses.operations {
                            let key = rescope(key, &occurrence).ok_or_else(|| {
                                CodecError::malformed("invalid F3Z operation-pose identity")
                            })?;
                            self.operation_poses.insert(key, pose.clone());
                        }
                        self.insertion_frames.append(
                            component_poses
                                .insertion_frames
                                .in_member(message_label, |id| rescope(id, &occurrence))?,
                        );
                        (component, component_joints)
                    }
                    Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                    Err(error) => {
                        let part = self.scan.give_up_entry(
                            self.ctx,
                            reference.relative_path.as_str(),
                            cadmpeg_ir::unknown::part::Cause::Unreadable.of(&error),
                            error,
                        )?;
                        parent_report.losses.extend(crate::decode::commit_parts(
                            self.ctx,
                            part,
                            parent_ir,
                            parent_fidelity,
                        )?);
                        self.failed
                            .insert(reference.relative_path.as_str().to_owned());
                        continue;
                    }
                };
                let mut child_table =
                    xref_table_from_ir(self.ctx, self.session.token, &component.ir)?;
                let cadmpeg_ir::codec::Decoded {
                    ir: mut component_ir,
                    body: mut component_report,
                    source_fidelity: component_fidelity,
                } = component;
                let asset = match member {
                    ClassifiedMember::Scanned { asset, .. } => asset.clone(),
                    ClassifiedMember::Unreadable(_) => None,
                };
                let definition = define_member(
                    self.ctx,
                    &mut component_ir,
                    label,
                    reference.relative_path.as_str(),
                )?;
                self.linear_tolerances.insert(
                    format!("{occurrence}@"),
                    component_ir.tolerances.linear.get(),
                );
                let targets =
                    native_record_targets(self.session.token, &component_ir.native, &occurrence);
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
                let native_text = TextReplacements::build(targets.iter())?;
                let mut scope = OccurrenceScope {
                    native_text: &native_text,
                    ctx: self.ctx,
                    occurrence: &occurrence,
                };
                let occurrence_start = parent_ir.model.occurrences.len();
                extend_topology_parallel(
                    self.ctx,
                    &mut parent_ir.geometry,
                    component_ir.geometry,
                    &native_text,
                    &|id| rescope(id, &occurrence),
                )?;
                parent_ir
                    .model
                    .extend_rewritten(component_ir.model, &mut scope)?;
                let member = MemberDefinition {
                    asset,
                    definition: scope.rewrite(definition)?,
                    scope: occurrence.clone(),
                    occurrences: parent_ir
                        .model
                        .occurrences
                        .drain(occurrence_start..)
                        .collect(),
                    joints: component_joints
                        .into_iter()
                        .map(|joint| scope.rewrite(joint))
                        .collect::<Result<_, _>>()?,
                    table: {
                        for reference in &mut child_table.references {
                            reference.id =
                                rescope(&reference.id, &occurrence).ok_or_else(|| {
                                    CodecError::malformed("invalid F3Z reference identity")
                                })?;
                        }
                        child_table
                    },
                };
                crate::cam::project::merge_native(
                    self.session.token,
                    &mut parent_ir.native,
                    &mut component_ir.native,
                );
                let file_digest = component_fidelity.decode_digest.clone();
                let decode_digest = parent_fidelity.decode_digest.clone();
                let (extend_res, rescoped_res) = crate::scoped::scope(|s| {
                    let fidelity_task = s
                        .spawn(|| rescope_fidelity(component_fidelity, &occurrence, decode_digest));
                    let extend_res = extend_native(
                        self.ctx,
                        self.session.token,
                        &mut parent_ir.native,
                        component_ir.native,
                        &occurrence,
                    );
                    let rescoped_res = fidelity_task.join().unwrap_or_else(|_| {
                        Err(CodecError::malformed("F3Z fidelity rescope failed"))
                    });
                    (extend_res, rescoped_res)
                });
                extend_res?;
                parent_fidelity.append(rescoped_res?)?;
                if component_ir.source.is_some() {
                    parent_fidelity
                        .file_digests
                        .insert(member.definition.clone(), file_digest);
                }
                if component_report.transfer.geometry_transferred() {
                    parent_report.transfer = cadmpeg_ir::report::decode::DecodeTransfer::at(
                        parent_report.transfer.depth(),
                        true,
                    );
                }
                let given_up = targets
                    .iter()
                    .filter(|(id, _)| id.contains(":source:part#"))
                    .collect::<Vec<_>>();
                for (_, stub) in &given_up {
                    if !member_parts.contains(stub) {
                        continue;
                    }
                    cadmpeg_ir::unknown::part::link_committed(
                        parent_ir,
                        "f3d",
                        stub,
                        cadmpeg_ir::ids::Identity::from(member.definition.clone()),
                    )?;
                }
                for loss in &mut component_report.losses {
                    loss.message = format!(
                        "xref {message_label}: {}",
                        rescope_text(&loss.message, &occurrence)
                    );
                    cadmpeg_ir::unknown::part::map_give_up(loss, |id| {
                        Ok(rescope_text(id, &occurrence))
                    })?;
                }
                self.hold_external(
                    reference.relative_path.as_str(),
                    &mut component_report.losses,
                );
                parent_report.losses.append(&mut component_report.losses);
                self.members
                    .insert(reference.relative_path.as_str().to_owned(), member.clone());
                member
            };
            if let Some(asset) = &member.asset {
                self.linked_assets
                    .insert(placement.parent.clone(), asset.to_ascii_lowercase());
            }
            let (mut instance, joints) =
                member.instantiate(self.ctx, &occurrence, &placement.parent)?;
            hidden::hide_contained(
                self.ctx,
                self.session.token,
                &parent_ir.native,
                reference,
                &mut instance.occurrences,
            )?;
            self.joints.extend(joints);
            let child_placements = member_placements(&instance, &member.table, Some(&occurrence));
            // Each instance's occurrences sit in the definitions that hold
            // the first instance's, the member definition holding its top
            // level, which the placing occurrence places.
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
            let placed = in_owner_order(&parent_ir.model.product_definitions, counterparts);
            for (owner, root) in placed {
                if owner.as_ref() == Some(&member.definition)
                    && !crate::xref::is_document_definition(&root.prototype)
                    && root.native_ref.is_none()
                {
                    member_roots.insert(root.id.clone(), placement.parent.clone());
                }
                if let Some(owner) = owner {
                    crate::tree::place_in(&mut parent_ir.model, &owner, root.id.clone());
                }
            }
            parent_ir.model.occurrences.extend(instance.occurrences);
            let placing = parent_ir
                .model
                .occurrences
                .iter_mut()
                .find(|item| item.id == placement.parent)
                .ok_or_else(|| CodecError::malformed("missing F3Z placing occurrence"))?;
            placing.prototype = member.definition;
            self.instance_scopes
                .insert(placement.parent.clone(), format!("f3d:{occurrence}"));
            self.stack.push(reference.relative_path.as_str().to_owned());
            let descendants = self.merge_placements(
                parent_ir,
                parent_report,
                parent_fidelity,
                &member.table,
                child_placements,
                member_roots,
            )?;
            self.stack.pop();
            self.component_path_tables
                .push((placement.parent.clone(), member.table.clone()));
            merged += descendants + 1;
            unresolved -= 1;
            parent_report.notes.push(format!(
                "xref {message_label}: merged {path_name} as occurrence {occurrence} (shared definition; {descendants} nested occurrence(s))"
            ));
        }
        if unresolved != 0 || !every_reference_placed {
            self.unresolved.extend(self.stack.last().cloned());
        }
        Ok(merged)
    }

    /// Merges each followed derive source as a member definition.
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

    /// Merges the archive member `path`, the source of a derive, as a member
    /// definition that no occurrence places. Its records take the scope `scope`.
    fn merge_derive_source(
        &mut self,
        parent_ir: &mut cadmpeg_ir::CadIr,
        parent_report: &mut cadmpeg_ir::codec::DecodeBody,
        parent_fidelity: &mut cadmpeg_ir::SourceFidelity,
        path: &str,
        scope: &str,
    ) -> Result<Option<MemberDefinition>, CodecError> {
        let occurrence = scope.to_owned();
        let name = member_message_name(self.archive, None, path);
        if self.failed.contains(path) {
            return Ok(None);
        }
        if let Some(member) = self.members.get(path) {
            return Ok(Some(member.clone()));
        }
        let Some(member) = self.archive.members.get(path) else {
            if let Some(part) = self.scan.give_up_entry(
                self.ctx,
                path,
                cadmpeg_ir::unknown::part::Cause::Undecoded,
                crate::loss::give_up_error(
                    cadmpeg_ir::unknown::part::Cause::Undecoded,
                    "F3Z member is not an F3D document",
                ),
            )? {
                parent_report.losses.extend(crate::decode::commit_parts(
                    self.ctx,
                    [part],
                    parent_ir,
                    parent_fidelity,
                )?);
                self.failed.insert(path.to_owned());
            } else {
                super::push_loss(
                    &mut parent_report.losses,
                    F3dLossCode::XrefMemberMissing,
                    format_args!(
                        "xref {name}: member {name} is not present in the archive; the occurrence was not resolved"
                    ),
                );
            }
            return Ok(None);
        };
        match member {
            ClassifiedMember::Scanned { .. } => {}
            ClassifiedMember::Unreadable(_) => return Ok(None),
        }
        let (component, component_joints) =
            match self
                .session
                .take_member(self.ctx, path, self.decoded, self.design)
            {
                Ok((mut component, component_poses, component_sources, component_joints, _)) => {
                    for (key, pair) in component_sources {
                        let key = rescope(&key, &occurrence).ok_or_else(|| {
                            CodecError::malformed("invalid F3Z scene source identity")
                        })?;
                        self.scene_sources.insert(key, pair);
                    }
                    for (key, pose) in &component_poses.operations {
                        let key = rescope(key, &occurrence).ok_or_else(|| {
                            CodecError::malformed("invalid F3Z operation-pose identity")
                        })?;
                        self.operation_poses.insert(key, pose.clone());
                    }
                    derive_source::charge_insertion_frames(
                        self.ctx,
                        self.session.token,
                        &component_poses
                            .insertion_frames
                            .in_member(&name, |id| Some(id.to_owned()))?,
                        &mut component.ir,
                        &component_joints,
                        &component_poses.operations,
                        &mut parent_report.losses,
                    )?;
                    (component, component_joints)
                }
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => {
                    let part = self.scan.give_up_entry(
                        self.ctx,
                        path,
                        cadmpeg_ir::unknown::part::Cause::Unreadable.of(&error),
                        error,
                    )?;
                    parent_report.losses.extend(crate::decode::commit_parts(
                        self.ctx,
                        part,
                        parent_ir,
                        parent_fidelity,
                    )?);
                    self.failed.insert(path.to_owned());
                    return Ok(None);
                }
            };
        let mut child_table = xref_table_from_ir(self.ctx, self.session.token, &component.ir)?;
        let cadmpeg_ir::codec::Decoded {
            ir: mut component_ir,
            body: mut component_report,
            source_fidelity: component_fidelity,
        } = component;
        let definition = define_member(self.ctx, &mut component_ir, path, path)?;
        self.linear_tolerances.insert(
            format!("{occurrence}@"),
            component_ir.tolerances.linear.get(),
        );
        let targets = native_record_targets(self.session.token, &component_ir.native, &occurrence);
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
        let native_text = TextReplacements::build(targets.iter())?;
        let mut scope = OccurrenceScope {
            native_text: &native_text,
            ctx: self.ctx,
            occurrence: &occurrence,
        };
        let occurrence_start = parent_ir.model.occurrences.len();
        extend_topology_parallel(
            self.ctx,
            &mut parent_ir.geometry,
            component_ir.geometry,
            &native_text,
            &|id| rescope(id, &occurrence),
        )?;
        parent_ir
            .model
            .extend_rewritten(component_ir.model, &mut scope)?;
        let member = MemberDefinition {
            asset: None,
            definition: scope.rewrite(definition)?,
            scope: occurrence.clone(),
            occurrences: parent_ir
                .model
                .occurrences
                .drain(occurrence_start..)
                .collect(),
            joints: component_joints
                .into_iter()
                .map(|joint| scope.rewrite(joint))
                .collect::<Result<_, _>>()?,
            table: {
                for reference in &mut child_table.references {
                    reference.id = rescope(&reference.id, &occurrence)
                        .ok_or_else(|| CodecError::malformed("invalid F3Z reference identity"))?;
                }
                child_table
            },
        };
        // No occurrence places a derive source, so its definitions list no
        // occurrence of the member.
        let unplaced = member
            .occurrences
            .iter()
            .map(|occurrence| occurrence.id.clone())
            .collect::<std::collections::BTreeSet<_>>();
        for definition in &mut parent_ir.model.product_definitions {
            definition
                .occurrences
                .retain(|occurrence| !unplaced.contains(occurrence));
        }
        extend_native(
            self.ctx,
            self.session.token,
            &mut parent_ir.native,
            component_ir.native,
            &occurrence,
        )?;
        let file_digest = component_fidelity.decode_digest.clone();
        let decode_digest = parent_fidelity.decode_digest.clone();
        parent_fidelity.append(rescope_fidelity(
            component_fidelity,
            &occurrence,
            decode_digest,
        )?)?;
        if component_ir.source.is_some() {
            parent_fidelity
                .file_digests
                .insert(member.definition.clone(), file_digest);
        }
        if component_report.transfer.geometry_transferred() {
            parent_report.transfer = cadmpeg_ir::report::decode::DecodeTransfer::at(
                parent_report.transfer.depth(),
                true,
            );
        }
        let given_up = targets
            .iter()
            .filter(|(id, _)| id.contains(":source:part#"))
            .collect::<Vec<_>>();
        for (_, stub) in &given_up {
            if !member_parts.contains(stub) {
                return Ok(None);
            }
            cadmpeg_ir::unknown::part::link_committed(
                parent_ir,
                "f3d",
                stub,
                cadmpeg_ir::ids::Identity::from(member.definition.clone()),
            )?;
        }
        for loss in &mut component_report.losses {
            loss.message = format!("xref {name}: {}", rescope_text(&loss.message, &occurrence));
            cadmpeg_ir::unknown::part::map_give_up(loss, |id| Ok(rescope_text(id, &occurrence)))?;
        }
        parent_report.losses.append(&mut component_report.losses);
        self.members.insert(path.to_owned(), member.clone());
        Ok(Some(member))
    }
}

/// Projects the operation poses before and after `place_parents` places the
/// boundary and contained parents. The occurrences that either projection
/// places join `protected` only after the second projection, so that the
/// second projection places them under their parents' final poses. Returns the
/// result of `place_parents` and the second projection, with the occurrences
/// that either projection places.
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

/// The external document definitions that an occurrence of `model` places.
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

/// Charges a loss for each joint of an archive member that names an operand
/// of the member's root through an occurrence that places the member, where
/// other occurrences place the member too: a joint operand can name the root
/// of the document only, so those placements do not state the joint.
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
            let read_at = crate::ids::member_definition_key(definition.id.as_str())?;
            Some((read_at, definition.id.as_str()))
        })
        .collect::<std::collections::HashMap<_, _>>();
    let mut losses = Vec::new();
    for joint in joints {
        let Some(&definition) =
            crate::ids::member_key(joint.id.as_str()).and_then(|scope| members.get(scope))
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
            bound.into_iter().collect::<Vec<_>>().join(", "),
            missed.join(", ")
        )));
    }
    losses
}

/// The joint that a joint feature of each scope binds.
fn bound_joints(
    joints: &[ScopeJoint],
) -> std::collections::BTreeMap<String, cadmpeg_ir::products::JointId> {
    crate::records::feature::scope_joint::first_by_scope(joints)
        .into_iter()
        .map(|(scope, joint)| (scope.to_owned(), joint.id.clone()))
        .collect()
}

/// Contained poses of one instance agree to a tenth of a micrometre in
/// translation; the file stores them exactly, so this admits only rounding.
const CONTAINED_POSE_TRANSLATION_MM: f64 = 1.0e-4;
/// Contained poses of one instance agree to a nanoradian in rotation.
const CONTAINED_POSE_ROTATION: f64 = 1.0e-9;

/// Places each external occurrence at the pose that the component-path
/// carriers of the occurrences inside it store
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
///
/// A carrier names an occurrence inside the referenced design, the external
/// occurrence's placement record and some of its local owners, innermost
/// first, and stores the inner occurrence's world pose. The inner occurrence's
/// merged placement below the external occurrence then gives the external
/// occurrence's world pose. An instance takes it only when its owners begin with the
/// carrier's and every carrier that reaches it through the most owners gives the
/// same pose.
#[cfg(test)]
fn place_contained_poses(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    table: &XrefTable,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<usize, CodecError> {
    let ordered = place_contained_poses_with_protected(
        ctx,
        ir,
        table,
        losses,
        &mut std::collections::BTreeSet::new(),
        ContainedPass::Ordered,
        None,
    )?;
    let nested = place_contained_poses_with_protected(
        ctx,
        ir,
        table,
        losses,
        &mut std::collections::BTreeSet::new(),
        ContainedPass::Nested,
        None,
    )?;
    Ok(ordered + nested)
}

/// The carrier forms that one placement pass reads. Carriers of a nested
/// design state the nested occurrence's pose against its final placement below
/// the external occurrence, so they place after the operation tables have
/// posed the occurrences inside it; all other carriers place before.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ContainedPass {
    Ordered,
    Nested,
}

impl ContainedPass {
    /// Whether this pass reads one contained carrier of a reference.
    fn reads(
        self,
        reference: &XrefReference,
        pose: &crate::records::xref::XrefContainedPose,
    ) -> bool {
        match self {
            Self::Ordered => !xref::contained_pose_is_nested(pose),
            Self::Nested => {
                pose.owner_record_indices.is_empty()
                    && xref::contained_pose_is_nested(pose)
                    && (nested_contained_only(reference)
                        || (reference.owned_poses.is_empty()
                            && reference
                                .placement_source
                                .as_ref()
                                .is_some_and(|placement| {
                                    xref::component_path_names_contained(
                                        &pose.frame_bytes,
                                        placement.carrier_record_index,
                                        pose.contained_record_index,
                                    )
                                })))
            }
        }
    }

    /// Whether this pass answers for one contained carrier of a reference,
    /// which stays native when the pass does not bind it.
    fn owns(self, reference: &XrefReference) -> bool {
        match self {
            Self::Ordered => !nested_contained_only(reference) || !reference.owned_poses.is_empty(),
            Self::Nested => {
                reference.owned_poses.is_empty()
                    && reference
                        .contained_poses
                        .iter()
                        .any(|pose| self.reads(reference, pose))
            }
        }
    }

    /// Whether this pass places the reference's instances.
    fn places(self, reference: &XrefReference) -> bool {
        match self {
            Self::Ordered => {
                !reference.owned_poses.is_empty()
                    || reference
                        .contained_poses
                        .iter()
                        .any(|pose| self.reads(reference, pose))
            }
            Self::Nested => {
                reference.owned_poses.is_empty()
                    && reference
                        .contained_poses
                        .iter()
                        .any(|pose| self.reads(reference, pose))
            }
        }
    }
}

/// Whether every contained carrier of the reference is of a nested design.
fn nested_contained_only(reference: &XrefReference) -> bool {
    !reference.contained_poses.is_empty()
        && reference
            .contained_poses
            .iter()
            .all(xref::contained_pose_is_nested)
}

fn contained_frames_agree(
    left: cadmpeg_ir::transform::Transform,
    right: cadmpeg_ir::transform::Transform,
) -> bool {
    left.agrees_with(
        right,
        CONTAINED_POSE_TRANSLATION_MM,
        CONTAINED_POSE_ROTATION,
    )
}

#[cfg(test)]
fn place_contained_poses_with_protected(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    table: &XrefTable,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    protected: &mut std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
    pass: ContainedPass,
    boundary: Option<&cadmpeg_ir::ids::OccurrenceId>,
) -> Result<usize, CodecError> {
    place_contained_poses_in_members(
        ctx,
        ir,
        table,
        losses,
        protected,
        PoseScope {
            token: cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            pass,
            boundary,
            instance_scopes: &InstanceScopes::new(),
        },
    )
}

#[cfg(test)]
fn place_member_boundary_poses(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    tables: &[(cadmpeg_ir::ids::OccurrenceId, XrefTable)],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    protected: &mut std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
    instance_scopes: &InstanceScopes,
) -> Result<usize, CodecError> {
    let mut cached = None;
    place_member_boundary_poses_cached(
        ctx,
        ir,
        tables,
        losses,
        protected,
        PoseScope {
            token: cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            pass: ContainedPass::Ordered,
            boundary: None,
            instance_scopes,
        },
        &mut cached,
    )
}

/// Places the occurrences inside each archive member placement by the
/// component-path carriers of the member's own design (`tables`, each with
/// the occurrence that places the member). A carrier states its pose in the
/// frame of that placement. The occurrences of a nested member that several
/// occurrences place sit in the placement whose instance scope (`scope`) they
/// are in.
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
        left_identity += place_contained_poses_in_members_cached(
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
    }
    Ok(left_identity)
}

struct MemberPoseIndex {
    records: std::collections::HashMap<String, u64, cadmpeg_ir::index::FastBuildHasher>,
    index: std::collections::HashMap<
        cadmpeg_ir::ids::OccurrenceId,
        usize,
        cadmpeg_ir::index::FastBuildHasher,
    >,
    parent_positions: Vec<Option<usize>>,
    children: std::collections::HashMap<usize, Vec<usize>, cadmpeg_ir::index::FastBuildHasher>,
    by_native_ref:
        std::collections::HashMap<String, Vec<usize>, cadmpeg_ir::index::FastBuildHasher>,
    /// The occurrences that their own component paths place with a list of
    /// every owner.
    own_placed: Vec<OwnPlaced>,
    /// The occurrences that a component path places.
    posed: std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
}

impl MemberPoseIndex {
    fn build(
        ctx: &DecodeContext<'_>,
        ir: &cadmpeg_ir::CadIr,
        namespace: &cadmpeg_ir::NativeNamespace,
        instance_scopes: &InstanceScopes,
    ) -> Result<Self, CodecError> {
        use crate::records::feature::assembly_features::DesignComponentOccurrence;
        use std::collections::HashMap;
        let mut records = namespace
            .arena_iter_as_for_decode::<DesignComponentOccurrence>(
                ctx,
                "design_component_occurrences",
            )
            .map(|carrier| carrier.map(|carrier| (carrier.id, u64::from(carrier.record_index))))
            .collect::<Result<HashMap<_, _, cadmpeg_ir::index::FastBuildHasher>, _>>()?;
        for reference in namespace.arena_iter_as_for_decode::<XrefReference>(ctx, "xref_references")
        {
            let reference = reference?;
            if let Some(source) = &reference.placement_source {
                records.insert(reference.id, source.carrier_record_index);
            }
        }
        let mut index = HashMap::with_capacity_and_hasher(
            ir.model.occurrences.len(),
            cadmpeg_ir::index::FastBuildHasher::default(),
        );
        let mut by_native_ref: HashMap<String, Vec<usize>, cadmpeg_ir::index::FastBuildHasher> =
            HashMap::with_hasher(cadmpeg_ir::index::FastBuildHasher::default());
        for (position, occurrence) in ir.model.occurrences.iter().enumerate() {
            index.insert(occurrence.id.clone(), position);
            if let Some(native_ref) = &occurrence.native_ref {
                by_native_ref
                    .entry(native_ref.as_str().to_owned())
                    .or_default()
                    .push(position);
            }
        }
        let parents = crate::tree::parent_ids_in_members(
            &ir.model.product_definitions,
            &ir.model.occurrences,
            instance_scopes,
        );
        let parent_positions = ir
            .model
            .occurrences
            .iter()
            .map(|o| {
                parents
                    .get(&o.id)
                    .and_then(|occurrence| index.get(occurrence).copied())
            })
            .collect::<Vec<_>>();
        let mut children: HashMap<usize, Vec<usize>, cadmpeg_ir::index::FastBuildHasher> =
            HashMap::with_hasher(cadmpeg_ir::index::FastBuildHasher::default());
        for (position, parent) in parent_positions.iter().enumerate() {
            if let Some(parent) = *parent {
                children.entry(parent).or_default().push(position);
            }
        }
        Ok(Self {
            records,
            index,
            parent_positions,
            children,
            by_native_ref,
            own_placed: Vec::new(),
            posed: std::collections::BTreeSet::new(),
        })
    }
}

/// Whether the component paths of a reference place it before the operation
/// tables place its owners. An own pose whose chain names every owner is a pose
/// below the final pose of those owners.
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

/// The reference without the own poses whose chain names every owner of an
/// instance and matches none of the `instances`, which are given by their
/// complete owner lists, innermost first.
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
    let superseded = |pose: &crate::records::xref::XrefOwnedPose| {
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

/// Which carriers one placement pass reads and how it resolves the placement
/// of an occurrence.
#[derive(Clone, Copy)]
struct PoseScope<'a> {
    token: NativeToken,
    pass: ContainedPass,
    /// The occurrence whose member's own placements the pass reads.
    boundary: Option<&'a cadmpeg_ir::ids::OccurrenceId>,
    /// The member instance scope each placing occurrence names.
    instance_scopes: &'a InstanceScopes,
}

#[cfg(test)]
fn place_contained_poses_in_members(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    table: &XrefTable,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    protected: &mut std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
    scope: PoseScope<'_>,
) -> Result<usize, CodecError> {
    let mut cached = None;
    place_contained_poses_in_members_cached(ctx, ir, table, losses, protected, scope, &mut cached)
}

/// [`place_contained_poses_with_protected`] for a model that places archive
/// member instances, whose `instance_scopes` name the placement each member
/// occurrence sits in.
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
    let index = &pose_index.index;
    let parent_positions = &pose_index.parent_positions;
    let parent_of = |position: usize| parent_positions.get(position).copied().flatten();
    let boundary_index = boundary
        .map(|id| {
            index.get(id).copied().ok_or_else(|| {
                CodecError::malformed("F3Z component-path source occurrence is absent")
            })
        })
        .transpose()?;
    let in_scope = |mut position: usize| {
        if let Some(boundary) = boundary_index {
            for _ in 0..=index.len() {
                let Some(parent) = parent_of(position) else {
                    return false;
                };
                if parent == boundary {
                    return true;
                }
                position = parent;
            }
            false
        } else {
            true
        }
    };
    let mut source_chain = Vec::new();
    let mut at = boundary_index;
    while let Some(position) = at {
        source_chain.push(position);
        if source_chain.len() > index.len() {
            return Err(CodecError::malformed(
                "F3Z component-path source owner cycle",
            ));
        }
        at = parent_of(position);
    }
    let source_world = source_chain
        .into_iter()
        .rev()
        .try_fold(Transform::identity(), |world, position| {
            world.compose(ir.model.occurrences[position].transform.unwrap_or_default())
        })
        .map_err(|_| CodecError::malformed("F3Z component-path source frame overflow"))?;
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
    let local_root = |id: &str| crate::ids::member_key(id).is_none();
    // Whether every owner of an instance below the root occurrence or the
    // boundary has a record.
    let lists_every_owner = |instance: usize, listed: usize| {
        let mut at = parent_of(instance);
        for _ in 0..listed {
            at = at.and_then(parent_of);
        }
        at.filter(|at| Some(*at) != boundary_index)
            .is_none_or(|at| {
                ir.model
                    .occurrences
                    .get(at)
                    .is_some_and(|occurrence| occurrence.native_ref.is_none())
                    && parent_of(at).is_none_or(|parent| Some(parent) == boundary_index)
            })
    };
    let owners_of = |instance: usize| {
        let mut owners = Vec::new();
        let mut at = parent_of(instance);
        while let Some(position) = at {
            if Some(position) == boundary_index {
                break;
            }
            let Some(record) = ir.model.occurrences.get(position).and_then(|occurrence| {
                occurrence
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    .filter(|id| {
                        source_scope.map_or_else(
                            || local_root(id),
                            |scope| {
                                ir.model.occurrences[position]
                                    .id
                                    .as_str()
                                    .split_once("@model:")
                                    .is_some_and(|(owner_scope, _)| owner_scope == scope)
                            },
                        )
                    })
                    .and_then(|id| records.get(id))
            }) else {
                break;
            };
            owners.push(*record);
            at = parent_of(position);
            if owners.len() > ir.model.occurrences.len() {
                break;
            }
        }
        owners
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
    let mut superseded = 0usize;
    let references = table
        .references
        .iter()
        .map(|reference| {
            let mut at_root = false;
            let current = without_superseded(reference, || {
                instances_of(reference)
                    .into_iter()
                    .filter_map(|instance| {
                        let owners = owners_of(instance);
                        let complete = lists_every_owner(instance, owners.len());
                        at_root |= complete
                            && owners.is_empty()
                            && crate::xref_compose::stands_at_chain_pose(
                                reference,
                                ir.model.occurrences[instance].transform,
                            );
                        complete.then_some(owners)
                    })
                    .collect()
            });
            // The only chain can place its occurrence at the document root.
            let removed = reference.owned_poses.len() - current.owned_poses.len();
            superseded += match removed {
                0 => 0,
                removed if at_root => removed - 1,
                removed => removed,
            };
            current
        })
        .collect::<Vec<_>>();
    let mut placed = Vec::new();
    let mut disagreeing = 0usize;
    let mut owned_disagreeing = 0usize;
    let mut bound = BTreeSet::new();
    let mut bound_owned = BTreeSet::new();
    let mut owned_placed = 0usize;
    let mut own_placed = Vec::new();
    let mut qualified_constraints = false;
    let saved_state_native = references
        .iter()
        .flat_map(|reference| &reference.contained_poses)
        .any(|pose| !pose.owner_record_indices.is_empty() && xref::contained_pose_is_nested(pose));
    for reference in references
        .iter()
        .map(std::ops::Deref::deref)
        .filter(|reference| pass.places(reference))
    {
        let instances = instances_of(reference);
        let instance_owners = instances
            .iter()
            .map(|&instance| {
                let owners = owners_of(instance);
                let complete = lists_every_owner(instance, owners.len());
                (owners, complete)
            })
            .collect::<Vec<_>>();
        let unique_owners = |owners: &[u64]| {
            instance_owners
                .iter()
                .filter(|(chain, _)| chain.starts_with(owners))
                .count()
                == 1
        };
        for (instance, (owners, complete)) in instances.into_iter().zip(&instance_owners) {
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
                    .any(|pose| pass.reads(reference, pose)));
            qualified_constraints |= independent;
            let member_scopes = children
                .get(&instance)
                .into_iter()
                .flatten()
                .filter_map(|&child| {
                    ir.model
                        .occurrences
                        .get(child)?
                        .id
                        .as_str()
                        .split_once("@model:")
                        .map(|(scope, _)| scope)
                })
                .collect::<BTreeSet<_>>();
            let member_scope = if member_scopes.len() == 1 {
                member_scopes.first().copied()
            } else {
                None
            };
            // The merged occurrences inside this instance, by their record.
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
                    // Only the referenced design's own records: a member nested
                    // inside it has its own record indices.
                    let own = occurrence
                        .native_ref
                        .as_ref()
                        .map(cadmpeg_ir::ids::Identity::as_str)
                        .filter(|id| {
                            if independent {
                                member_scope.is_some()
                                    && occurrence
                                        .id
                                        .as_str()
                                        .split_once("@model:")
                                        .map(|(scope, _)| scope)
                                        == member_scope
                            } else {
                                !crate::ids::member_key(id)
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
            let mut target_poses = BTreeMap::<usize, Vec<(usize, Transform, bool)>>::new();
            for (ordinal, pose) in reference.contained_poses.iter().enumerate() {
                // A carrier lists the instance's owners from the innermost out, as
                // far as it goes.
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
                let Some(stored) =
                    crate::design::components::neutral_affine(pose.transform.map_or(
                        crate::xref::IDENTITY_ROWS,
                        crate::records::xref::XrefPlacementTransform::rows,
                    ))
                else {
                    continue;
                };
                let mut stored = source_world
                    .compose(stored)
                    .map_err(|_| CodecError::malformed("F3Z contained source pose overflow"))?;
                if independent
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
                    if let Some(source) =
                        crate::design::components::neutral_affine(reference.transform.map_or(
                            crate::xref::IDENTITY_ROWS,
                            crate::records::xref::XrefPlacementTransform::rows,
                        ))
                    {
                        let source_pose = source_world
                            .compose(source)
                            .and_then(|source| source.compose(*below))
                            .map_err(|_| {
                                CodecError::malformed("F3Z contained source frame overflow")
                            })?;
                        if contained_frames_agree(source_pose, stored) {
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
                let implied = below
                    .try_inverse_affine()
                    .and_then(|inverse| stored.compose(inverse))
                    .map_err(|_| CodecError::malformed("F3Z contained pose is not invertible"))?;
                bound.insert((reference.id.as_str(), ordinal));
                let selected = if independent { *target } else { instance };
                let world_pose = if independent { stored } else { implied };
                target_poses.entry(selected).or_default().push((
                    pose.owner_record_indices.len(),
                    world_pose,
                    false,
                ));
            }
            let own_pose = target_poses.is_empty() || independent;
            if own_pose {
                for (ordinal, pose) in reference.owned_poses.iter().enumerate() {
                    let reaches = |(owners, complete): &(Vec<u64>, bool)| {
                        xref::owned_pose_reaches(pose, owners, *complete)
                    };
                    if !xref::owned_pose_reaches(pose, owners, *complete)
                        || (independent
                            && instance_owners
                                .iter()
                                .filter(|chain| reaches(chain))
                                .count()
                                != 1)
                    {
                        continue;
                    }
                    let Some(stored) =
                        crate::design::components::neutral_affine(pose.transform.map_or(
                            crate::xref::IDENTITY_ROWS,
                            crate::records::xref::XrefPlacementTransform::rows,
                        ))
                    else {
                        continue;
                    };
                    let stored = source_world
                        .compose(stored)
                        .map_err(|_| CodecError::malformed("F3Z own source pose overflow"))?;
                    bound_owned.insert((reference.id.as_str(), ordinal));
                    target_poses.entry(instance).or_default().push((
                        pose.owner_record_indices.len(),
                        stored,
                        true,
                    ));
                }
            }
            // A carrier that lists fewer owners can keep the pose from before an owner
            // it leaves out moved: the carriers that list the most owners give the
            // pose, and must agree.
            for (target, poses) in target_poses {
                let own_pose = poses.iter().all(|(_, _, own)| *own);
                let Some(reach) = poses.iter().map(|(reach, _, _)| *reach).max() else {
                    continue;
                };
                let poses = poses
                    .into_iter()
                    .filter(|(owners, _, _)| *owners == reach)
                    .map(|(_, pose, _)| pose)
                    .collect::<Vec<_>>();
                let Some(first) = poses.first().copied() else {
                    continue;
                };
                let agree = poses
                    .iter()
                    .all(|pose| contained_frames_agree(*pose, first));
                if !agree || !first.is_proper_rigid() {
                    if own_pose {
                        owned_disagreeing += 1;
                    } else {
                        disagreeing += 1;
                    }
                    continue;
                }
                if let Some(occurrence) = ir.model.occurrences.get(target) {
                    protected.insert(occurrence.id.clone());
                }
                placed.push((target, first));
                if own_pose {
                    owned_placed += 1;
                    if *complete && reach == owners.len() {
                        own_placed.push(OwnPlaced {
                            position: target,
                            frame: boundary_index,
                        });
                    }
                }
            }
        }
    }
    let unbound = references
        .iter()
        .map(std::ops::Deref::deref)
        .flat_map(|reference| {
            reference
                .contained_poses
                .iter()
                .enumerate()
                .filter(move |(_, pose)| {
                    pass.owns(reference)
                        && match pass {
                            ContainedPass::Ordered => {
                                !(ContainedPass::Nested.places(reference)
                                    && ContainedPass::Nested.reads(reference, pose))
                            }
                            ContainedPass::Nested => pass.reads(reference, pose),
                        }
                })
                .map(move |(ordinal, _)| (reference.id.as_str(), ordinal))
        })
        .filter(|key| !bound.contains(key))
        .count();
    let owned_unbound = references
        .iter()
        .map(std::ops::Deref::deref)
        .filter(|reference| pass == ContainedPass::Ordered && pass.places(reference))
        .flat_map(|reference| {
            (0..reference.owned_poses.len()).map(move |ordinal| (reference.id.as_str(), ordinal))
        })
        .filter(|key| !bound_owned.contains(key))
        .count()
        + if pass == ContainedPass::Ordered {
            superseded
        } else {
            0
        };
    let count = placed.len() - owned_placed;
    let mut left_identity = 0usize;
    let mut posed = Vec::with_capacity(placed.len());
    placed.sort_by_key(|(position, _)| {
        let mut depth = 0;
        let mut at = parent_of(*position);
        while let Some(parent) = at {
            depth += 1;
            if depth > index.len() {
                break;
            }
            at = parent_of(parent);
        }
        depth
    });
    for (position, pose) in placed {
        let mut chain = Vec::new();
        let mut at = parent_of(position);
        while let Some(parent) = at {
            chain.push(parent);
            if chain.len() > index.len() {
                return Err(CodecError::malformed("F3Z occurrence owner cycle"));
            }
            at = parent_of(parent);
        }
        let parent_world = chain
            .iter()
            .rev()
            .try_fold(Transform::identity(), |world, &parent| {
                world.compose(ir.model.occurrences[parent].transform.unwrap_or_default())
            })
            .map_err(|_| CodecError::malformed("F3Z occurrence world transform is not finite"))?;
        let local = parent_world
            .try_inverse_affine()
            .and_then(|inverse| inverse.compose(pose))
            .map_err(|_| CodecError::malformed("F3Z contained pose is not invertible"))?;
        if let Some(occurrence) = ir.model.occurrences.get_mut(position) {
            if occurrence.transform.unwrap_or_default().rows() == Transform::identity().rows()
                && local.rows() != Transform::identity().rows()
            {
                left_identity += 1;
            }
            occurrence.transform = Some(local);
            posed.push(occurrence.id.clone());
        }
    }
    pose_index.own_placed.extend(own_placed);
    pose_index.posed.extend(posed);
    if count != 0 {
        let message = if qualified_constraints {
            format!(
                "{count} occurrence instance(s) take component-path pose constraints in their composed owner frames; their stored placement records stay native"
            )
        } else {
            format!(
                "{count} external occurrence instance(s) take the pose that the component-path carriers of the occurrences inside them store; their occurrence-placement matrices stay in the native frames"
            )
        };
        losses.push(F3dLossCode::XrefContainedPose.note(message));
    }
    if disagreeing != 0 {
        let message = if qualified_constraints {
            format!(
                "{disagreeing} occurrence instance(s) keep their local placement: equally specific component-path carriers give different poses"
            )
        } else {
            format!(
                "{disagreeing} external occurrence instance(s) keep their placement: the component-path carriers of the occurrences inside them give different poses"
            )
        };
        losses.push(F3dLossCode::XrefContainedPoseDisagrees.note(message));
    }
    if owned_placed != 0 {
        losses.push(F3dLossCode::XrefOwnedPose.note(format!(
            "{owned_placed} external occurrence instance(s) below local owners take the pose their own component-path carriers store; their occurrence-placement matrices stay in the native frames"
        )));
    }
    if owned_disagreeing != 0 {
        losses.push(F3dLossCode::XrefOwnedPoseDisagrees.note(format!(
            "{owned_disagreeing} external occurrence instance(s) below local owners keep their placement: the instance's own component-path carriers give different poses"
        )));
    }
    if owned_unbound != 0 {
        losses.push(F3dLossCode::XrefOwnedPoseNative.note(format!(
            "{owned_unbound} own component-path carrier(s) of external occurrences place no instance below local owners: a contained-occurrence carrier places the instance, or no instance has their owner chain"
        )));
    }
    if unbound != 0 {
        let message = if qualified_constraints || saved_state_native {
            format!(
                "{unbound} contained component-path carrier(s) stay native: their member, target, owner scope or saved state is unresolved, or a carrier lists more of the instance's owners"
            )
        } else {
            format!(
                "{unbound} component-path carrier(s) of occurrences inside external occurrences name no merged instance with their owner chain; they stay native"
            )
        };
        losses.push(F3dLossCode::XrefContainedPoseNative.note(message));
    }
    Ok(left_identity)
}

/// Pairs each instance occurrence with the definition that owns its
/// first-instance `counterpart`, ordered as the owner lists the
/// counterparts. A definition lists its children in source order; the
/// instance's own arena order is by identity and must not decide it.
fn in_owner_order<T>(
    definitions: &[cadmpeg_ir::products::ProductDefinition],
    counterparts: Vec<(cadmpeg_ir::ids::OccurrenceId, T)>,
) -> Vec<(Option<cadmpeg_ir::ids::ProductDefinitionId>, T)> {
    let mut owners = std::collections::HashMap::new();
    for definition in definitions {
        for (position, child) in definition.occurrences.iter().enumerate() {
            owners.entry(child).or_insert((&definition.id, position));
        }
    }
    let mut placed = counterparts
        .into_iter()
        .map(|(counterpart, item)| {
            let (owner, position) = owners.get(&counterpart).copied().unzip();
            (owner.cloned(), position, item)
        })
        .collect::<Vec<_>>();
    placed.sort_by(|left, right| (&left.0, left.1).cmp(&(&right.0, right.1)));
    placed
        .into_iter()
        .map(|(owner, _, item)| (owner, item))
        .collect()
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
        // A member's joints are records of its file, so only the placement
        // the member is read at states them.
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

/// Identity suffix of the definition that groups a Design stream's
/// fallback-owned bodies.
const STORED_FRAME_GROUP_SUFFIX: &str = ":product-definition#stored-frame";

fn define_member(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    label: &str,
    document: &str,
) -> Result<cadmpeg_ir::ids::ProductDefinitionId, CodecError> {
    use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};

    // A member without occurrences has no placement for a Design stream's
    // stored-frame group, so its bodies belong to the member definition that
    // the inserting occurrence instances.
    if ir.model.occurrences.is_empty() {
        ir.model
            .product_definitions
            .retain(|definition| !definition.id.as_str().ends_with(STORED_FRAME_GROUP_SUFFIX));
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
    let id = crate::ids::archive_product_definition_id();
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
        crate::tree::retarget_meshes(&mut ir.model, &crate::tree::file_root_id(), &id);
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
    crate::tree::retarget_meshes(&mut ir.model, &crate::tree::file_root_id(), &id);
    Ok(id)
}

fn rescope_fidelity(
    source: SourceFidelity,
    occurrence: &str,
    decode_digest: Sha256Digest,
) -> Result<SourceFidelity, CodecError> {
    let (mut annotations, records) = source.into_parts();
    annotations
        .map_ids(|id| match rescope(id, occurrence) {
            Some(id) => Ok(id),
            None => Ok(id.to_string()),
        })?
        .map_err(CodecError::from)?;
    let owner = cadmpeg_ir::StreamName::try_from(format!("f3d:{occurrence}@"))
        .map_err(CodecError::malformed)?;
    let provenance = std::mem::take(&mut annotations.provenance);
    let mut builder = AnnotationBuilder::resume(annotations);
    let workers = cadmpeg_core::parallelism();
    if workers > 1 && provenance.len() >= 128 {
        let entries: Vec<_> = provenance.into_iter().collect();
        let chunk_size = (entries.len() / workers).clamp(64, 512);
        let chunks: Vec<_> = entries.chunks(chunk_size).collect();
        let batches = crate::scoped::ordered(chunks.len(), |ci| {
            let mut cache = crate::history_records::fast_map::FastMap::<
                &str,
                Result<StreamHandle, String>,
            >::default();
            let mut out = Vec::with_capacity(chunks[ci].len());
            for (id, prov) in chunks[ci] {
                let handle = cache
                    .entry(prov.stream())
                    .or_insert_with(|| {
                        let stream = cadmpeg_ir::StreamName::try_from(format!(
                            "{}{}",
                            owner.as_str(),
                            prov.stream()
                        ))
                        .map_err(|err| err.to_string())?;
                        Ok(StreamHandle::new(stream))
                    })
                    .clone()?;
                out.push((id, handle, prov.offset, prov.tag.as_deref()));
            }
            Ok::<_, String>(out)
        });
        for batch in batches {
            for (id, stream, offset, tag) in batch.map_err(CodecError::malformed)? {
                builder.note(id.clone(), &stream, offset, tag);
            }
        }
    } else {
        let mut cache =
            crate::history_records::fast_map::FastMap::<String, StreamHandle>::default();
        for (id, provenance) in provenance {
            let stream = if let Some(cached) = cache.get(provenance.stream()) {
                cached.clone()
            } else {
                let name = cadmpeg_ir::StreamName::try_from(format!(
                    "{}{}",
                    owner.as_str(),
                    provenance.stream()
                ))
                .map_err(CodecError::malformed)?;
                let handle = StreamHandle::new(name);
                cache.insert(provenance.stream().to_owned(), handle.clone());
                handle
            };
            builder.note(&id, &stream, provenance.offset, provenance.tag.as_deref());
        }
    }
    let mut rescoped = SourceFidelity::with_annotations(builder.build(), decode_digest);
    for (id, record) in records {
        let id_text = match rescope(id.as_str(), occurrence) {
            Some(id) => id,
            None => {
                format!("{id}")
            }
        };
        let id = UnknownId::mint(id_text).map_err(|error| {
            CodecError::malformed(format_args!("F3Z retained record {id}: {error}"))
        })?;
        let stream =
            cadmpeg_ir::StreamName::try_from(format!("{}{}", owner.as_str(), record.stream()))
                .map_err(CodecError::malformed)?;

        rescoped.insert_retained_record(id, record.with_owner(stream))?;
    }
    Ok(rescoped)
}

fn occurrence_key(reference: &XrefReference) -> String {
    let role = EscapedOccurrenceComponent(&reference.neutron_role);
    // `occurrence_ordinal` restarts for each Redirections reference. Keep the
    // source reference ordinal in the scope so two admitted rows carrying the
    // same role cannot merge their model or fidelity identities.
    format!(
        "role-{role}/reference-{}/occurrence-{}",
        reference.ordinal, reference.occurrence_ordinal
    )
}

struct EscapedOccurrenceComponent<'a>(&'a str);

impl std::fmt::Display for EscapedOccurrenceComponent<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for character in self.0.chars() {
            if character == '/' || cadmpeg_ir::ids::IdentityKeyTail::escapes(character) {
                let mut bytes = [0; 4];
                for byte in character.encode_utf8(&mut bytes).as_bytes() {
                    write!(formatter, "%{byte:02X}")?;
                }
            } else {
                write!(formatter, "{character}")?;
            }
        }
        Ok(())
    }
}

/// `text` read from the member merged at `occurrence`, qualified by that
/// placement scope until `member_keys` gives the member its definition key.
/// The member's own root definition becomes its `File` definition, a record
/// of the file that places it.
pub(super) fn rescope(text: &str, occurrence: &str) -> Option<String> {
    if text == crate::ids::ARCHIVE_PRODUCT_DEFINITION_ID {
        let placing = occurrence.rsplit_once("/xref/").map(|(placing, _)| placing);
        return crate::ids::member_definition_id(placing, occurrence)
            .ok()
            .map(|id| id.as_str().to_owned());
    }
    crate::ids::qualify(text, occurrence)
}

/// `text`, a message of the member merged at `occurrence`, with each id it
/// names rescoped as [`rescope`] rescopes the id.
fn rescope_text(text: &str, occurrence: &str) -> String {
    use crate::ids::{ARCHIVE_PRODUCT_DEFINITION_ID, SCHEME_PREFIX};
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (at, _) in text.match_indices(SCHEME_PREFIX) {
        if at < last {
            continue;
        }
        out.push_str(&text[last..at]);
        if text[at..].starts_with(ARCHIVE_PRODUCT_DEFINITION_ID) {
            if let Some(definition) = rescope(ARCHIVE_PRODUCT_DEFINITION_ID, occurrence) {
                out.push_str(&definition);
                last = at + ARCHIVE_PRODUCT_DEFINITION_ID.len();
                continue;
            }
        }
        let start = at + SCHEME_PREFIX.len();
        let rest = &text[start..];
        let head = rest
            .find(|c: char| c == '@' || c == ':' || c.is_whitespace())
            .unwrap_or(rest.len());
        out.push_str(SCHEME_PREFIX);
        if !rest[head..].starts_with('@') {
            out.push_str(occurrence);
            out.push('@');
        }
        last = start;
    }
    out.push_str(&text[last..]);
    out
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

/// Rewrites every `f3d:` identity in one model entity into occurrence scope.
struct OccurrenceScope<'r, 'a> {
    native_text: &'r TextReplacements<'r>,
    ctx: &'r DecodeContext<'a>,
    occurrence: &'r str,
}

impl EntityRewrite for OccurrenceScope<'_, '_> {
    type Error = CodecError;

    fn rewrite<T: cadmpeg_ir::schema::rewrite::typed::RewriteIdentities>(
        &mut self,
        entity: T,
    ) -> Result<T, CodecError> {
        let mut map = IdentityMap::new(|id: &str| {
            Ok(rescope(id, self.occurrence).unwrap_or_else(|| id.to_owned()))
        })
        .with_text_replacements(self.native_text);
        let rewritten = entity.rewrite_identities(self.ctx, &mut map);
        map.finish()?;
        rewritten
    }
}

/// Appends all known component-native arenas after occurrence-local rescoping.
fn extend_native(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: &mut Native,
    mut component: Native,
    occurrence: &str,
) -> Result<(), CodecError> {
    struct Chunk {
        arena_pos: usize,
        name: &'static str,
        start: usize,
        end: usize,
    }
    let Some(mut source) = component.own_remove(token) else {
        return Ok(());
    };
    let target = root.own_mut(token);
    let mut arenas = Vec::new();
    for name in crate::native::F3D_ARENA_NAMES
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
    let workers = cadmpeg_core::parallelism();
    let total: usize = arenas.iter().map(|(_, _, records)| records.len()).sum();
    if workers > 1 && total >= 16 {
        let chunk_size = (total / workers).clamp(16, 128);
        let mut chunks = Vec::new();
        for (arena_pos, &(name, _, ref records)) in arenas.iter().enumerate() {
            let mut start = 0;
            while start < records.len() {
                let end = (start + chunk_size).min(records.len());
                chunks.push(Chunk {
                    arena_pos,
                    name,
                    start,
                    end,
                });
                start = end;
            }
        }
        let forks = ctx.fork_each(workers, &chunks, |local, chunk| {
            arenas[chunk.arena_pos].2[chunk.start..chunk.end]
                .iter()
                .map(|record| {
                    rescope_record(local, record, chunk.name, &|text| rescope(text, occurrence))
                })
                .collect::<Result<Vec<_>, _>>()
                .ok()
        });
        let mut out_arenas: Vec<Vec<NativeRecord>> = arenas
            .iter()
            .map(|(_, _, records)| Vec::with_capacity(records.len()))
            .collect();
        let mut committed = 0usize;
        for (chunk, fork) in chunks.iter().zip(forks) {
            if !ctx.commit_fork(&fork) {
                break;
            }
            out_arenas[chunk.arena_pos].extend(fork.value);
            committed += 1;
        }
        for chunk in &chunks[committed..] {
            for record in &arenas[chunk.arena_pos].2[chunk.start..chunk.end] {
                out_arenas[chunk.arena_pos].push(rescope_record(
                    ctx,
                    record,
                    chunk.name,
                    &|text| rescope(text, occurrence),
                )?);
            }
        }
        for ((_, key, _), rescoped) in arenas.into_iter().zip(out_arenas) {
            let arena = target.arenas_mut().entry(key).or_default();
            arena.extend(rescoped);
        }
        return Ok(());
    }

    for (name, key, records) in arenas {
        let arena = target.arenas_mut().entry(key).or_default();
        for record in records {
            arena.push(rescope_record(ctx, &record, name, &|text| {
                rescope(text, occurrence)
            })?);
        }
    }
    Ok(())
}

/// Rescopes one native record's identity and every identity it references.
pub(super) fn rescope_record(
    ctx: &DecodeContext<'_>,
    record: &NativeRecord,
    arena: &str,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<NativeRecord, CodecError> {
    if let Some(fast) = try_rescope_record_fast(ctx, record, arena, scope) {
        return fast;
    }
    let mut fields = record.fields()?;
    rescope_typed_fields(ctx, arena, &mut fields, scope)?;
    rescope_native_reference_fields(ctx, arena, &mut fields, scope)?;
    let id = scope(record.id()).unwrap_or_else(|| record.id().to_string());
    NativeRecord::new(
        cadmpeg_ir::ids::Identity::new(id).map_err(CodecError::malformed)?,
        fields,
    )
    .map_err(CodecError::from)
}

struct ScalarArenaSpec {
    typed_check: bool,
    fields: &'static [&'static str],
    has_attribute_target: bool,
}

fn scalar_arena_spec(arena: &str) -> Option<ScalarArenaSpec> {
    let spec = |typed_check, fields| ScalarArenaSpec {
        typed_check,
        fields,
        has_attribute_target: false,
    };
    match arena {
        "body_visibilities" | "design_body_bindings" => Some(spec(true, &["body"])),
        "asm_bulletin_boards"
        | "asm_delta_states"
        | "asm_entity_changes"
        | "asm_face_boundaries"
        | "asm_history_records" => Some(spec(false, &["parent"])),
        "body_native_keys" | "transform_hints" => Some(spec(false, &["body"])),
        "edge_continuities" | "tolerant_edge_tails" => Some(spec(false, &["edge"])),
        "edge_ownerships" => Some(spec(false, &["edge", "owner_coedge"])),
        "face_native_keys" | "face_sidedness" => Some(spec(false, &["face"])),
        "mesh_surface_sentinels" => Some(spec(false, &["surface"])),
        "tolerant_coedge_parameters" => Some(spec(false, &["coedge"])),
        "tolerant_vertex_tails" => Some(spec(false, &["vertex"])),
        "vertex_ownerships" => Some(spec(false, &["owning_edge", "vertex"])),
        "design_hidden_occurrences" => Some(spec(false, &["stream"])),
        "design_body_bounds" => Some(spec(false, &["body_binding_ids"])),
        "creation_timestamps"
        | "persistent_design_links"
        | "persistent_subentity_tags"
        | "sketch_curve_links" => Some(ScalarArenaSpec {
            typed_check: false,
            fields: &[],
            has_attribute_target: true,
        }),
        // Complex / nested / array arenas walk their typed & nested fields via DOM.
        "design_body_recipe_operands"
        | "design_dimension_recipe_records"
        | "design_edge_operands"
        | "design_edge_treatment_vertex_operands"
        | "design_face_operands"
        | "design_parameter_scopes"
        | "design_construction_operand_groups"
        | "design_extrude_selection_members"
        | "design_edge_identity_operands"
        | "design_parameter_companions"
        | "unknowns"
        | "wire_topologies"
        | "design_entity_selection_operands"
        | "design_mesh_features"
        | "design_inline_meshes"
        | "xref_references" => None,
        _ => Some(spec(false, &[])),
    }
}

fn is_attribute_target_entity_kind(kind: &str) -> bool {
    matches!(
        kind,
        "body"
            | "face"
            | "shell"
            | "loop"
            | "coedge"
            | "edge"
            | "vertex"
            | "region"
            | "surface"
            | "curve"
            | "point"
            | "feature"
            | "sketch"
            | "parameter"
            | "product_definition"
            | "occurrence"
            | "pmi"
            | "drawing"
            | "configuration"
            | "tessellation"
    )
}

/// Walk the comma-separated members of the compact JSON container that `open`
/// and `close` bound. `member` reads the one at a position and returns the
/// offset that follows it. Returns whether the walk reached `close`, or `None`
/// when `s` is not such a container.
fn walk_json_members(
    s: &str,
    open: u8,
    close: u8,
    mut member: impl FnMut(usize) -> Option<Result<usize, CodecError>>,
) -> Option<Result<bool, CodecError>> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&open) || bytes.last() != Some(&close) {
        return None;
    }
    let mut pos = 1_usize;
    let mut first = true;
    let mut closed = false;
    while pos < bytes.len() {
        if bytes[pos] == close {
            pos += 1;
            closed = true;
            break;
        }
        if !first {
            if bytes[pos] != b',' {
                return None;
            }
            pos += 1;
        }
        first = false;
        pos = match member(pos)? {
            Ok(after_member) => after_member,
            Err(error) => return Some(Err(error)),
        };
    }
    (pos == bytes.len()).then_some(Ok(closed))
}

/// The key of the object member at `pos` and the offset of its value.
fn scan_json_key(s: &str, pos: usize) -> Option<(std::borrow::Cow<'_, str>, usize)> {
    let (after_key, key) = scan_json_string(s, pos)?;
    (s.as_bytes().get(after_key) == Some(&b':')).then(|| (key, after_key + 1))
}

/// A rewrite of `source` that replaces spans in ascending order. It allocates
/// at the first replacement.
struct Splice<'s> {
    source: &'s str,
    out: String,
    copied: usize,
}

impl<'s> Splice<'s> {
    fn new(source: &'s str) -> Self {
        Self {
            source,
            out: String::new(),
            copied: 0,
        }
    }

    /// Replace `start..end` with what `write` appends.
    fn replace(&mut self, start: usize, end: usize, write: impl FnOnce(&mut String)) {
        if self.out.is_empty() {
            self.out.reserve(self.source.len());
        }
        self.out.push_str(&self.source[self.copied..start]);
        write(&mut self.out);
        self.copied = end;
    }

    /// The rewritten text, or `None` when no span was replaced.
    fn finish(mut self) -> Option<String> {
        (self.copied != 0).then(|| {
            self.out.push_str(&self.source[self.copied..]);
            self.out
        })
    }
}

fn try_rescope_string_array(
    s: &str,
    typed_check: bool,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Option<Result<Option<String>, CodecError>> {
    let mut splice = Splice::new(s);
    let walked = walk_json_members(s, b'[', b']', |pos| {
        let (val_end, val_str) = scan_json_string(s, pos)?;
        if let Some(rescoped) = scope(&val_str) {
            if typed_check {
                if let Err(err) =
                    cadmpeg_ir::ids::Identity::new(&rescoped).map_err(CodecError::malformed)
                {
                    return Some(Err(err));
                }
            }
            splice.replace(pos, val_end, |out| push_json_string(out, &rescoped));
        }
        Some(Ok(val_end))
    })?;
    Some(walked.map(|_| splice.finish()))
}

fn try_rescope_record_id_object(
    s: &str,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Option<Result<Option<String>, CodecError>> {
    let mut splice = Splice::new(s);
    let walked = walk_json_members(s, b'{', b'}', |pos| {
        let (key, val_start) = scan_json_key(s, pos)?;
        if key != "id" {
            let (mut depth, mut max_depth) = (0_usize, 0_usize);
            let val_end = skip_json_value_tracking_depth(
                s.as_bytes(),
                val_start,
                &mut depth,
                &mut max_depth,
            )?;
            return Some(Ok(val_end));
        }
        let (val_end, val_str) = scan_json_string(s, val_start)?;
        if let Some(rescoped) = scope(&val_str) {
            if let Err(err) =
                cadmpeg_ir::ids::Identity::new(&rescoped).map_err(CodecError::malformed)
            {
                return Some(Err(err));
            }
            splice.replace(val_start, val_end, |out| push_json_string(out, &rescoped));
        }
        Some(Ok(val_end))
    })?;
    Some(walked.map(|_| splice.finish()))
}

fn try_rescope_attribute_target(
    s: &str,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Option<Result<Option<String>, CodecError>> {
    let bytes = s.as_bytes();
    let mut kind: Option<std::borrow::Cow<'_, str>> = None;
    let mut value_span: Option<(usize, usize)> = None;
    let walked = walk_json_members(s, b'{', b'}', |pos| {
        let (key, val_start) = scan_json_key(s, pos)?;
        if key == "kind" {
            let (val_end, val_str) = scan_json_string(s, val_start)?;
            kind = Some(val_str);
            return Some(Ok(val_end));
        }
        let (mut depth, mut max_depth) = (0_usize, 0_usize);
        let val_end = skip_json_value_tracking_depth(bytes, val_start, &mut depth, &mut max_depth)?;
        if key == "value" {
            value_span = Some((val_start, val_end));
        }
        Some(Ok(val_end))
    })?;
    if let Err(err) = walked {
        return Some(Err(err));
    }
    let kind = kind?;
    match kind.as_ref() {
        "document" => Some(Ok(None)),
        "record" => {
            let Some((val_start, val_end)) = value_span else {
                return Some(Ok(None));
            };
            let rescoped = match try_rescope_record_id_object(&s[val_start..val_end], scope)? {
                Ok(Some(rescoped)) => rescoped,
                Ok(None) => return Some(Ok(None)),
                Err(err) => return Some(Err(err)),
            };
            let mut splice = Splice::new(s);
            splice.replace(val_start, val_end, |out| out.push_str(&rescoped));
            Some(Ok(splice.finish()))
        }
        other if is_attribute_target_entity_kind(other) => {
            let Some((val_start, val_end)) = value_span else {
                return Some(Ok(None));
            };
            if bytes.get(val_start) != Some(&b'"') {
                return Some(Ok(None));
            }
            let (scanned_end, val_str) = scan_json_string(s, val_start)?;
            if scanned_end != val_end {
                return None;
            }
            let Some(rescoped) = scope(&val_str) else {
                return Some(Ok(None));
            };
            if let Err(err) =
                cadmpeg_ir::ids::Identity::new(&rescoped).map_err(CodecError::malformed)
            {
                return Some(Err(err));
            }
            let mut splice = Splice::new(s);
            splice.replace(val_start, val_end, |out| push_json_string(out, &rescoped));
            Some(Ok(splice.finish()))
        }
        _ => None,
    }
}

fn scan_json_string(s: &str, start: usize) -> Option<(usize, std::borrow::Cow<'_, str>)> {
    let bytes = s.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut i = start + 1;
    let mut has_escape = false;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                has_escape = true;
                i += 2;
            }
            b'"' => {
                let end = i + 1;
                if !has_escape {
                    return Some((end, std::borrow::Cow::Borrowed(&s[start + 1..i])));
                }
                let decoded: String =
                    cadmpeg_core::serde_erase::from_json_str(&s[start..end]).ok()?;
                return Some((end, std::borrow::Cow::Owned(decoded)));
            }
            _ => i += 1,
        }
    }
    None
}

fn push_json_string(out: &mut String, value: &str) {
    if value.bytes().all(|b| b >= 0x20 && b != b'"' && b != b'\\') {
        out.push('"');
        out.push_str(value);
        out.push('"');
    } else if let Ok(encoded) = cadmpeg_core::serde_erase::to_json_string(value) {
        out.push_str(&encoded);
    }
}

fn skip_json_value_tracking_depth(
    bytes: &[u8],
    start: usize,
    depth: &mut usize,
    max_depth: &mut usize,
) -> Option<usize> {
    let first = *bytes.get(start)?;
    if first == b'"' {
        let mut i = start + 1;
        while i < bytes.len() {
            match bytes[i] {
                b'\\' => i += 2,
                b'"' => return Some(i + 1),
                _ => i += 1,
            }
        }
        return None;
    }
    if first == b'{' || first == b'[' {
        let base_depth = *depth;
        let mut i = start;
        while i < bytes.len() {
            match bytes[i] {
                b'"' => {
                    i += 1;
                    while i < bytes.len() {
                        match bytes[i] {
                            b'\\' => i += 2,
                            b'"' => {
                                i += 1;
                                break;
                            }
                            _ => i += 1,
                        }
                    }
                }
                b'{' | b'[' => {
                    *depth += 1;
                    if *depth > *max_depth {
                        *max_depth = *depth;
                    }
                    i += 1;
                }
                b'}' | b']' => {
                    *depth = depth.checked_sub(1)?;
                    i += 1;
                    if *depth == base_depth {
                        return Some(i);
                    }
                }
                _ => i += 1,
            }
        }
        return None;
    }
    let mut i = start + 1;
    while i < bytes.len() {
        if matches!(bytes[i], b',' | b'}' | b']') {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn try_rescope_record_fast(
    ctx: &DecodeContext<'_>,
    record: &NativeRecord,
    arena: &str,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Option<Result<NativeRecord, CodecError>> {
    let ScalarArenaSpec {
        typed_check,
        fields: target_fields,
        has_attribute_target,
    } = scalar_arena_spec(arena)?;
    let full = serde_json::to_string(record).ok()?;
    let s = full.as_str();
    let bytes = s.as_bytes();

    let id_str = scope(record.id()).unwrap_or_else(|| record.id().to_string());
    let new_id = match cadmpeg_ir::ids::Identity::new(id_str).map_err(CodecError::malformed) {
        Ok(id) => id,
        Err(err) => return Some(Err(err)),
    };

    let mut depth = 1_usize;
    let mut max_depth = 1_usize;
    let mut splice = Splice::new(s);
    let walked = walk_json_members(s, b'{', b'}', |pos| {
        let (key, val_start) = scan_json_key(s, pos)?;
        if key == "id" {
            let (val_end, _) = scan_json_string(s, val_start)?;
            if new_id.as_str() != record.id() {
                splice.replace(val_start, val_end, |out| {
                    push_json_string(out, new_id.as_str());
                });
            }
            return Some(Ok(val_end));
        }
        let rescopes_attribute = has_attribute_target && key == "target";
        let names_target = target_fields.contains(&key.as_ref());
        if !rescopes_attribute && names_target && bytes.get(val_start) == Some(&b'"') {
            let (val_end, val_str) = scan_json_string(s, val_start)?;
            if let Some(rescoped) = scope(&val_str) {
                if typed_check {
                    if let Err(err) =
                        cadmpeg_ir::ids::Identity::new(&rescoped).map_err(CodecError::malformed)
                    {
                        return Some(Err(err));
                    }
                }
                splice.replace(val_start, val_end, |out| push_json_string(out, &rescoped));
            }
            return Some(Ok(val_end));
        }
        let val_end = skip_json_value_tracking_depth(bytes, val_start, &mut depth, &mut max_depth)?;
        let held = &s[val_start..val_end];
        let rescoped = if rescopes_attribute {
            try_rescope_attribute_target(held, scope)?
        } else if names_target && bytes.get(val_start) == Some(&b'[') {
            try_rescope_string_array(held, typed_check, scope)?
        } else {
            Ok(None)
        };
        match rescoped {
            Ok(Some(rescoped)) => {
                splice.replace(val_start, val_end, |out| out.push_str(&rescoped));
            }
            Ok(None) => {}
            Err(err) => return Some(Err(err)),
        }
        Some(Ok(val_end))
    })?;
    match walked {
        Ok(true) => {}
        Ok(false) => return None,
        Err(err) => return Some(Err(err)),
    }

    let out = splice.finish().unwrap_or_else(|| s.to_owned());
    Some(
        NativeRecord::from_canonical_identity(ctx, new_id, out, max_depth)
            .map_err(CodecError::from),
    )
}

fn scope_typed_identity_value(
    value: &mut Value,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(), CodecError> {
    let Value::String(text) = value else {
        return Ok(());
    };
    if let Some(rescoped) = scope(text) {
        cadmpeg_ir::ids::Identity::new(&rescoped).map_err(CodecError::malformed)?;
        *text = rescoped;
    }
    Ok(())
}

fn scope_typed_identity_array(
    value: &mut Value,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(), CodecError> {
    let Value::Array(items) = value else {
        return Ok(());
    };
    for item in items {
        scope_typed_identity_value(item, scope)?;
    }
    Ok(())
}

fn scope_typed_attribute_target(
    value: &mut Value,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(), CodecError> {
    let Value::Object(fields) = value else {
        return Ok(());
    };
    let kind = fields.get("kind").and_then(Value::as_str);
    match kind {
        Some("document") => Ok(()),
        Some("record") => {
            if let Some(Value::Object(record)) = fields.get_mut("value") {
                scope_typed_field(record, "id", scope)?;
            }
            Ok(())
        }
        Some(
            "body" | "face" | "shell" | "loop" | "coedge" | "edge" | "vertex" | "region"
            | "surface" | "curve" | "point" | "feature" | "sketch" | "parameter"
            | "product_definition" | "occurrence" | "pmi" | "drawing" | "configuration"
            | "tessellation",
        ) => scope_typed_field(fields, "value", scope),
        _ => Err(CodecError::malformed(
            "native attribute target has an invalid kind",
        )),
    }
}

fn scope_typed_field(
    fields: &mut Map<String, Value>,
    name: &str,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(), CodecError> {
    if let Some(value) = fields.get_mut(name) {
        scope_typed_identity_value(value, scope)?;
    }
    Ok(())
}

fn scope_typed_array_field(
    fields: &mut Map<String, Value>,
    name: &str,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(), CodecError> {
    if let Some(value) = fields.get_mut(name) {
        scope_typed_identity_array(value, scope)?;
    }
    Ok(())
}

/// Apply `visit` to each object of an array value. Other values are left alone.
fn for_each_object(
    value: &mut Value,
    mut visit: impl FnMut(&mut Map<String, Value>) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    let Value::Array(items) = value else {
        return Ok(());
    };
    for item in items {
        if let Value::Object(fields) = item {
            visit(fields)?;
        }
    }
    Ok(())
}

fn scope_historical_contexts(
    value: &mut Value,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(), CodecError> {
    for_each_object(value, |fields| {
        scope_typed_array_field(fields, "result_faces", scope)?;
        scope_typed_array_field(fields, "preceding_faces", scope)
    })
}

fn scope_boundary_use_array(
    value: &mut Value,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(), CodecError> {
    for_each_object(value, |fields| scope_typed_field(fields, "entity", scope))
}

fn scope_selected_regions(
    region_fields: &mut Map<String, Value>,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(), CodecError> {
    scope_typed_field(region_fields, "sketch", scope)?;
    let Some(regions) = region_fields.get_mut("regions") else {
        return Ok(());
    };
    for_each_object(regions, |fields| {
        if let Some(outer) = fields.get_mut("outer") {
            scope_boundary_use_array(outer, scope)?;
        }
        if let Some(Value::Array(holes)) = fields.get_mut("holes") {
            for hole in holes {
                scope_boundary_use_array(hole, scope)?;
            }
        }
        Ok(())
    })
}

fn scope_recipe_references(
    fields: &mut Map<String, Value>,
    key: &str,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(), CodecError> {
    let Some(references) = fields.get_mut(key) else {
        return Ok(());
    };
    for_each_object(references, |fields| {
        scope_typed_array_field(fields, "candidate_faces", scope)?;
        scope_typed_array_field(fields, "candidate_edges", scope)?;
        scope_typed_array_field(fields, "alternate_selector_faces", scope)?;
        scope_typed_array_field(fields, "alternate_selector_edges", scope)
    })
}

fn scope_work_point_input(
    input: &mut Value,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(), CodecError> {
    let Some(carrier) = input.as_object_mut().and_then(|f| f.get_mut("carrier")) else {
        return Ok(());
    };
    let Value::Object(carrier_fields) = carrier else {
        return Ok(());
    };
    if carrier_fields.get("kind").and_then(Value::as_str) == Some("vertex_recipe") {
        if let Some(Value::Object(recipe)) = carrier_fields.get_mut("recipe") {
            scope_recipe_references(recipe, "recipe_references", scope)?;
        }
    }
    Ok(())
}

fn scope_work_point_construction(
    fields: &mut Map<String, Value>,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(), CodecError> {
    let Some(Value::Object(rule_fields)) = fields.get_mut("rule") else {
        return Ok(());
    };
    if let Some(input) = rule_fields.get_mut("input") {
        scope_work_point_input(input, scope)?;
    }
    if rule_fields.get("kind").and_then(Value::as_str) == Some("native") {
        if let Some(Value::Array(inputs)) = rule_fields.get_mut("inputs") {
            for input in inputs {
                scope_work_point_input(input, scope)?;
            }
        }
    }
    Ok(())
}

fn scope_selected_profile(
    value: &mut Value,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(), CodecError> {
    let Value::Object(fields) = value else {
        return Ok(());
    };
    let kind = fields
        .get("kind")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let Some(held) = fields.get_mut("value") else {
        return Ok(());
    };
    match kind.as_deref() {
        Some("sketch" | "within_sketch" | "within_spatial_sketch") => {
            scope_typed_identity_value(held, scope)?;
        }
        Some("entities" | "spatial_entities") => {
            scope_typed_identity_array(held, scope)?;
        }
        Some("regions") => {
            if let Value::Object(region_fields) = held {
                scope_selected_regions(region_fields, scope)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn scope_form_evidence(
    value: &mut Value,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(), CodecError> {
    let Value::Object(fields) = value else {
        return Ok(());
    };
    scope_typed_array_field(fields, "direct_references", scope)?;
    if let Some(Value::Array(runs)) = fields.get_mut("reference_runs") {
        for run in runs {
            scope_typed_identity_array(run, scope)?;
        }
    }
    if let Some(Value::Array(lists)) = fields.get_mut("lists") {
        for list in lists {
            if let Value::Object(list_fields) = list {
                scope_typed_array_field(list_fields, "source", scope)?;
                if let Some(Value::Array(members)) = list_fields.get_mut("members") {
                    for member in members {
                        if let Value::Object(member_fields) = member {
                            scope_typed_field(member_fields, "reference", scope)?;
                        }
                    }
                }
            }
        }
    }
    if let Some(Value::Array(positions)) = fields.get_mut("positions") {
        for position in positions {
            if let Value::Object(position_fields) = position {
                scope_typed_array_field(position_fields, "source", scope)?;
            }
        }
    }
    if let Some(Value::Array(resources)) = fields.get_mut("resources") {
        for resource in resources {
            if let Value::Object(resource_fields) = resource {
                scope_typed_field(resource_fields, "source", scope)?;
            }
        }
    }
    if let Some(Value::Array(resource_states)) = fields.get_mut("resource_states") {
        for state in resource_states {
            if let Some(Value::Object(resource_fields)) =
                state.as_object_mut().and_then(|f| f.get_mut("resource"))
            {
                scope_typed_field(resource_fields, "source", scope)?;
            }
        }
    }
    if let Some(Value::Array(references)) = fields.get_mut("references") {
        for reference in references {
            if let Value::Object(ref_fields) = reference {
                scope_typed_field(ref_fields, "source", scope)?;
                if let Some(Value::Object(target)) = ref_fields.get_mut("target") {
                    if target.get("kind").and_then(Value::as_str) == Some("local") {
                        scope_typed_field(target, "value", scope)?;
                    }
                }
                if let Some(Value::Object(res)) = ref_fields.get_mut("resource") {
                    scope_typed_field(res, "source", scope)?;
                }
            }
        }
    }
    if let Some(Value::Array(observations)) = fields.get_mut("observations") {
        for observation in observations {
            if let Value::Object(obs_fields) = observation {
                if let Some(Value::Array(paths)) = obs_fields.get_mut("paths") {
                    for path in paths {
                        scope_typed_identity_array(path, scope)?;
                    }
                }
                if let Some(Value::Object(binding)) = obs_fields.get_mut("binding") {
                    let kind = binding
                        .get("kind")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    if let Some(Value::Object(val)) = binding.get_mut("value") {
                        match kind.as_deref() {
                            Some("decoded") => {
                                scope_typed_field(val, "cage", scope)?;
                                if let Some(Value::Object(res)) = val.get_mut("resource") {
                                    scope_typed_field(res, "source", scope)?;
                                }
                            }
                            Some("undecoded") => {
                                if let Some(Value::Object(res)) = val.get_mut("resource") {
                                    scope_typed_field(res, "source", scope)?;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    if let Some(Value::Array(associations)) = fields.get_mut("associations") {
        for association in associations {
            if let Value::Object(assoc_fields) = association {
                scope_typed_field(assoc_fields, "cage", scope)?;
                if let Some(Value::Object(res)) = assoc_fields.get_mut("resource") {
                    scope_typed_field(res, "source", scope)?;
                }
            }
        }
    }
    Ok(())
}

/// Rewrite typed identity markers in-place on decoded record fields.
fn rescope_typed_fields(
    ctx: &DecodeContext<'_>,
    arena: &str,
    fields: &mut Map<String, Value>,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(), CodecError> {
    let _depth = ctx.enter_nested("walk F3D native typed identity fields")?;
    match arena {
        "body_visibilities" | "design_body_bindings" => {
            scope_typed_field(fields, "body", scope)?;
        }
        "creation_timestamps"
        | "persistent_design_links"
        | "persistent_subentity_tags"
        | "sketch_curve_links" => {
            if let Some(target) = fields.get_mut("target") {
                scope_typed_attribute_target(target, scope)?;
            }
        }
        "design_body_recipe_operands" => {
            if let Some(Value::Array(references)) = fields.get_mut("references") {
                for reference in references {
                    if let Value::Object(ref_fields) = reference {
                        scope_typed_array_field(ref_fields, "candidate_faces", scope)?;
                        scope_typed_array_field(ref_fields, "preceding_candidate_faces", scope)?;
                    }
                }
            }
        }
        "design_dimension_recipe_records" => {
            scope_recipe_references(fields, "references", scope)?;
        }
        "design_edge_operands" => {
            scope_recipe_references(fields, "recipe_references", scope)?;
            for name in [
                "candidate_faces",
                "result_candidate_faces",
                "preceding_candidate_faces",
                "terminal_candidate_faces",
                "changed_candidate_faces",
            ] {
                scope_typed_array_field(fields, name, scope)?;
            }
            if let Some(contexts) = fields.get_mut("recipe_reference_contexts") {
                scope_historical_contexts(contexts, scope)?;
            }
        }
        "design_edge_treatment_vertex_operands" => {
            if let Some(Value::Object(recipe)) = fields.get_mut("recipe") {
                scope_recipe_references(recipe, "recipe_references", scope)?;
            }
        }
        "design_face_operands" => {
            scope_recipe_references(fields, "recipe_references", scope)?;
            for name in [
                "candidate_faces",
                "unreferenced_candidate_faces",
                "alternate_selector_candidate_faces",
                "preceding_candidate_faces",
                "changed_candidate_faces",
            ] {
                scope_typed_array_field(fields, name, scope)?;
            }
            scope_typed_field(fields, "resolved_active_face", scope)?;
        }
        "design_parameter_scopes" => {
            if let Some(Value::Object(placed)) = fields.get_mut("placed_occurrences") {
                scope_typed_array_field(placed, "occurrences", scope)?;
            }
            if let Some(Value::Object(swept)) = fields.get_mut("swept_selection") {
                if let Some(profile) = swept.get_mut("profile") {
                    scope_selected_profile(profile, scope)?;
                }
            }
            scope_typed_array_field(fields, "form_cages", scope)?;
            scope_typed_array_field(fields, "output_bodies", scope)?;
            if let Some(Value::Array(regions)) = fields.get_mut("profile_regions") {
                for region in regions {
                    if let Some(Value::Object(selected)) =
                        region.as_object_mut().and_then(|f| f.get_mut("selected"))
                    {
                        scope_selected_regions(selected, scope)?;
                    }
                }
            }
            if let Some(Value::Array(profiles)) = fields.get_mut("group_profiles") {
                for gp in profiles {
                    if let Some(selected) = gp.as_object_mut().and_then(|f| f.get_mut("selected")) {
                        scope_selected_profile(selected, scope)?;
                    }
                }
            }
            if let Some(evidence) = fields.get_mut("form_evidence") {
                scope_form_evidence(evidence, scope)?;
            }
            if let Some(Value::Object(positions)) = fields.get_mut("captured_positions") {
                if let Some(Value::Array(rows)) = positions.get_mut("rows") {
                    for row in rows {
                        if let Value::Object(row_fields) = row {
                            scope_typed_field(row_fields, "occurrence", scope)?;
                        }
                    }
                }
            }
            if let Some(Value::Object(owner)) = fields.get_mut("product_owner") {
                if owner.get("kind").and_then(Value::as_str) == Some("component") {
                    scope_typed_field(owner, "value", scope)?;
                }
            }
            if let Some(Value::Object(alignment)) = fields.get_mut("assembly_alignment") {
                if let Some(Value::Array(carriers)) = alignment.get_mut("legacy_operand_carriers") {
                    for carrier in carriers.iter_mut() {
                        if let Some(Value::Object(sel)) =
                            carrier.as_object_mut().and_then(|f| f.get_mut("selection"))
                        {
                            scope_recipe_references(sel, "recipe_references", scope)?;
                        }
                    }
                    if let Some(wp) = carriers
                        .first_mut()
                        .and_then(Value::as_object_mut)
                        .and_then(|f| f.get_mut("construction"))
                        .and_then(Value::as_object_mut)
                        .and_then(|f| f.get_mut("value"))
                        .and_then(Value::as_object_mut)
                    {
                        scope_work_point_construction(wp, scope)?;
                    }
                }
            }
            if let Some(Value::Object(work_plane)) = fields.get_mut("work_plane_construction") {
                if let Some(Value::Array(inputs)) = work_plane.get_mut("inputs") {
                    for input in inputs {
                        if let Value::Object(input_fields) = input {
                            scope_recipe_references(input_fields, "recipe_references", scope)?;
                        }
                    }
                }
            }
            if let Some(Value::Object(work_point)) = fields.get_mut("work_point_construction") {
                scope_work_point_construction(work_point, scope)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn extend_topology_parallel(
    ctx: &DecodeContext<'_>,
    target: &mut cadmpeg_ir::document::Topology,
    mut source: cadmpeg_ir::document::Topology,
    native_text: &TextReplacements<'_>,
    map_fn: &(dyn Fn(&str) -> Option<String> + Sync),
) -> Result<(), CodecError> {
    let empty_text = TextReplacements::default();
    let workers = cadmpeg_core::parallelism();
    macro_rules! rewrite_arena {
        ($field:ident, $text:expr) => {{
            let mut items = std::mem::take(&mut source.$field);
            if !items.is_empty() {
                if workers > 1 && items.len() >= 64 {
                    let chunk_size = (items.len() / workers).clamp(32, 2048);
                    let forks = ctx.fork_each(
                        workers,
                        &items.chunks(chunk_size).collect::<Vec<_>>(),
                        |local, chunk| {
                            let mut id_map = IdentityMap::new(|id: &str| {
                                Ok(map_fn(id).unwrap_or_else(|| id.to_owned()))
                            })
                            .with_text_replacements($text);
                            let mut out = Vec::with_capacity(chunk.len());
                            for item in *chunk {
                                out.push(item.clone().rewrite_identities(local, &mut id_map).ok()?);
                            }
                            id_map.finish().ok()?;
                            Some(out)
                        },
                    );
                    let mut committed = 0usize;
                    for fork in forks {
                        if !ctx.commit_fork(&fork) {
                            break;
                        }
                        committed += fork.value.len();
                        target.$field.extend(fork.value);
                    }
                    if committed < items.len() {
                        let mut id_map = IdentityMap::new(|id: &str| {
                            Ok(map_fn(id).unwrap_or_else(|| id.to_owned()))
                        })
                        .with_text_replacements($text);
                        for item in items.drain(committed..) {
                            target
                                .$field
                                .push(item.rewrite_identities(ctx, &mut id_map)?);
                        }
                        id_map.finish()?;
                    }
                } else {
                    let mut id_map =
                        IdentityMap::new(
                            |id: &str| Ok(map_fn(id).unwrap_or_else(|| id.to_owned())),
                        )
                        .with_text_replacements($text);
                    target.$field.reserve(items.len());
                    for item in items {
                        target
                            .$field
                            .push(item.rewrite_identities(ctx, &mut id_map)?);
                    }
                    id_map.finish()?;
                }
            }
        }};
    }
    rewrite_arena!(bodies, &empty_text);
    rewrite_arena!(regions, &empty_text);
    rewrite_arena!(shells, &empty_text);
    rewrite_arena!(faces, &empty_text);
    rewrite_arena!(loops, &empty_text);
    rewrite_arena!(coedges, &empty_text);
    rewrite_arena!(edges, &empty_text);
    rewrite_arena!(vertices, &empty_text);
    rewrite_arena!(points, &empty_text);
    rewrite_arena!(surfaces, &empty_text);
    rewrite_arena!(curves, &empty_text);
    rewrite_arena!(subds, native_text);
    rewrite_arena!(pcurves, &empty_text);
    rewrite_arena!(procedural_surfaces, native_text);
    rewrite_arena!(procedural_curves, native_text);
    Ok(())
}

/// Rewrite only fields whose owners document an identity relationship.
///
/// Native records intentionally retain arbitrary source strings, including
/// configuration extensions and names that can happen to begin with `f3d:`.
/// Field names are therefore the admission boundary: this list is assembled
/// from the native record definitions and their readers, and no map key or
/// unowned string is traversed as an identity.
fn rescope_native_reference_fields(
    ctx: &DecodeContext<'_>,
    arena: &str,
    fields: &mut Map<String, Value>,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(), CodecError> {
    let direct_fields: &[&str] = match arena {
        "asm_bulletin_boards"
        | "asm_delta_states"
        | "asm_entity_changes"
        | "asm_face_boundaries"
        | "asm_history_records" => &["parent"],
        "body_native_keys" => &["body"],
        "edge_continuities" => &["edge"],
        "edge_ownerships" => &["edge", "owner_coedge"],
        "face_native_keys" | "face_sidedness" => &["face"],
        "design_body_bounds" => &["body_binding_ids"],
        "design_body_recipe_operands" | "design_edge_operands" | "design_face_operands" => {
            &["recipe_id"]
        }
        "design_dimension_recipe_records" => &["recipe_id", "matching_edge_operand_ids"],
        "design_construction_operand_groups" => &["lost_edge_references"],
        "design_extrude_selection_members" => &["operand_identity_ids"],
        "design_edge_identity_operands" => &["resolution_identity_id"],
        "design_parameter_companions" => &["owned_recipe_ids"],
        "mesh_surface_sentinels" => &["surface"],
        "tolerant_coedge_parameters" => &["coedge"],
        "tolerant_edge_tails" => &["edge"],
        "tolerant_vertex_tails" => &["vertex"],
        "transform_hints" => &["body"],
        "unknowns" => &["links"],
        "vertex_ownerships" => &["owning_edge", "vertex"],
        "wire_topologies" => &["edges", "free_vertex", "shell"],
        _ => &[],
    };
    for field in direct_fields {
        if let Some(value) = fields.get_mut(*field) {
            scope_identity_value(value, scope);
        }
    }

    // These records carry history-qualified selection proofs as nested
    // structs. Their `history_id` is a native record identity; the adjacent
    // historical slots are numeric source facts and remain unchanged.
    if matches!(
        arena,
        "design_entity_selection_operands"
            | "design_edge_identity_operands"
            | "design_extrude_selection_members"
    ) {
        scope_named_fields(ctx, fields, &["history_id"], scope)?;
    }

    // WorkPoint, mesh and edge-operand records contain native identities as ordinary strings
    // inside their nested envelopes. Their surrounding payloads also carry
    // source text, so the walker is restricted to the field names owned by the
    // corresponding native relations.
    match arena {
        "design_edge_operands" => {
            scope_named_fields(
                ctx,
                fields,
                &[
                    "result_face_boundary_ids",
                    "preceding_face_boundary_ids",
                    "preceding_support_face_boundary_ids",
                ],
                scope,
            )?;
        }
        "design_edge_treatment_vertex_operands" => {
            scope_named_fields(ctx, fields, &["recipe_id"], scope)?;
        }
        "design_mesh_features" | "design_inline_meshes" => {
            scope_named_fields(ctx, fields, &["tessellation_id"], scope)?;
        }
        "xref_references" | "design_hidden_occurrences" => {
            scope_named_fields(ctx, fields, &["stream"], scope)?;
        }
        "design_parameter_scopes" => {
            scope_named_fields(
                ctx,
                fields,
                &["history_id", "operand_id", "point_native_id", "recipe_id"],
                scope,
            )?;
        }
        _ => {}
    }
    Ok(())
}

fn scope_identity_value(value: &mut Value, scope: &dyn Fn(&str) -> Option<String>) {
    match value {
        Value::String(text) => {
            if let Some(rescoped) = scope(text) {
                *text = rescoped;
            }
        }
        Value::Array(items) => {
            for item in items {
                if let Value::String(text) = item {
                    if let Some(rescoped) = scope(text) {
                        *text = rescoped;
                    }
                }
            }
        }
        // `AttributeTarget` is the only selected object field. Its `id` is a
        // typed identity and all other members are its discriminator/value.
        Value::Object(fields) => {
            if let Some(Value::String(text)) = fields.get_mut("id") {
                if let Some(rescoped) = scope(text) {
                    *text = rescoped;
                }
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

fn scope_named_fields(
    ctx: &DecodeContext<'_>,
    fields: &mut Map<String, Value>,
    names: &[&str],
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(), CodecError> {
    let _depth = ctx.enter_nested("walk F3Z native identity fields")?;
    for (name, value) in fields {
        if names.contains(&name.as_str()) {
            scope_identity_value(value, scope);
        } else {
            scope_named_values(ctx, value, names, scope)?;
        }
    }
    Ok(())
}

fn scope_named_values(
    ctx: &DecodeContext<'_>,
    value: &mut Value,
    names: &[&str],
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(), CodecError> {
    let _depth = ctx.enter_nested("walk F3Z native identity values")?;
    match value {
        Value::Object(fields) => scope_named_fields(ctx, fields, names, scope)?,
        Value::Array(items) => {
            for item in items {
                scope_named_values(ctx, item, names, scope)?;
            }
        }
        Value::String(_) | Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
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

    /// The source of an archive member file.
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
        // Source order differs from identity order.
        owner.occurrences = vec![
            occurrence("d"),
            occurrence("b"),
            occurrence("c"),
            occurrence("a"),
        ];
        let definitions = [owner];
        let arena = ["a", "b", "c", "d"];
        let placed = super::in_owner_order(
            &definitions,
            arena.iter().map(|name| (occurrence(name), *name)).collect(),
        );
        let names = placed.iter().map(|(_, name)| *name).collect::<Vec<_>>();
        assert_eq!(names, ["d", "b", "c", "a"]);
        assert!(placed
            .iter()
            .all(|(owner, _)| owner.as_ref() == Some(&definitions[0].id)));
    }

    #[test]
    fn member_definition_keeps_a_finite_body_transform_without_preplacement() {
        let transform = cadmpeg_ir::transform::Transform::affine([
            [1.0, 0.0, 0.0, f64::MAX],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap();
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        ir.source = Some(member_source());
        ir.model.product_definitions.clear();
        ir.geometry.bodies[0].transform = Some(transform);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        define_member(&ctx, &mut ir, "member", "member.f3d").unwrap();
        assert_eq!(ir.geometry.bodies[0].transform, Some(transform));
        assert_eq!(
            ir.model.product_definitions[0].bodies,
            [ir.geometry.bodies[0].id.clone()]
        );
    }

    #[test]
    fn member_definition_keeps_the_part_number_and_description_of_the_member_root() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        for defined in [false, true] {
            let mut ir = cadmpeg_ir::CadIr::empty();
            ir.source = Some(member_source());
            let root = crate::tree::file_root(&mut ir.model);
            root.part_number = Some("P-7".to_owned());
            root.description = Some("Plate".to_owned());
            if defined {
                ir.model
                    .product_definitions
                    .push(cadmpeg_ir::products::ProductDefinition::new(
                        crate::ids::archive_product_definition_id(),
                        cadmpeg_ir::products::Storage::Embedded,
                    ));
            }
            let id = define_member(&ctx, &mut ir, "member", "member.f3d").unwrap();
            let [definition] = ir.model.product_definitions.as_slice() else {
                panic!("one definition")
            };
            assert_eq!(definition.id, id);
            assert_eq!(definition.part_number.as_deref(), Some("P-7"));
            assert_eq!(definition.description.as_deref(), Some("Plate"));
        }
    }

    #[test]
    fn member_without_occurrences_moves_stored_frame_bodies_into_its_definition() {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        ir.source = Some(member_source());
        let body = ir.geometry.bodies[0].id.clone();
        ir.model.product_definitions.clear();
        ir.model
            .product_definitions
            .push(cadmpeg_ir::products::ProductDefinition {
                id: cadmpeg_ir::ids::ProductDefinitionId::mint(
                    "f3d:stream:product-definition#stored-frame",
                )
                .unwrap(),
                kind: Some(cadmpeg_ir::products::ProductDefinitionKind::Part),
                source_name: None,
                label: None,
                description: None,
                part_number: None,
                title: None,
                bom_properties: std::collections::BTreeMap::new(),
                generated_from: None,
                bodies: vec![body.clone()],
                native_ref: None,
                storage: cadmpeg_ir::products::Storage::Embedded,
                occurrences: Vec::new(),
                instance_bodies: Vec::new(),
                representations: None,
                default_representation: None,
                units: None,
                general_tolerance: None,
                unstated: None,
                active: None,
            });
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let id = define_member(&ctx, &mut ir, "member", "member.f3d").unwrap();
        assert_eq!(ir.model.product_definitions.len(), 1);
        assert_eq!(ir.model.product_definitions[0].id, id);
        assert_eq!(ir.model.product_definitions[0].bodies, [body]);
    }

    #[test]
    fn member_definition_owns_the_mesh_bodies_of_the_member_root() {
        use cadmpeg_ir::tessellation::Meshed;
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.source = Some(member_source());
        crate::tree::file_root(&mut ir.model);
        ir.model.tessellations.push(
            cadmpeg_ir::tessellation::Tessellation::new(
                cadmpeg_ir::tessellation::TessellationId::mint("f3d:test:mesh-body#0").unwrap(),
                cadmpeg_ir::tessellation::TessellationMesh::List {
                    vertices: vec![
                        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                        cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
                        cadmpeg_ir::math::Point3::new(0.0, 1.0, 0.0),
                    ],
                    triangles: vec![[0, 1, 2]],
                },
                Vec::new(),
            )
            .unwrap()
            .with_of(Meshed::definition(crate::tree::file_root_id())),
        );
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let id = define_member(&ctx, &mut ir, "member", "member.f3d").unwrap();
        let [definition] = ir.model.product_definitions.as_slice() else {
            panic!("one member definition");
        };
        assert_eq!(definition.id, id);
        assert_eq!(ir.model.tessellations[0].of, Meshed::definition(id));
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
