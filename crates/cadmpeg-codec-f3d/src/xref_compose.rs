// SPDX-License-Identifier: Apache-2.0
//! External occurrence and operation-pose composition over `design`, `tree`, and `xref`.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, ResourceDimension, ResourceLimit};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::{native_record_id, NativeToken};
use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use crate::design::components::{neutral_transform, LocalComponentSources};
use crate::loss::F3dLossCode;
use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::xref::XrefReference;
use crate::xref::{
    contained_pose_is_nested, design_for, document_definition_id, document_identity, XrefTable,
    IDENTITY_ROWS,
};

/// Repeat external placements below each instance of their local owner.
pub(crate) fn project_occurrences(
    table: &XrefTable,
    sources: &LocalComponentSources<'_>,
    local: &[Occurrence],
) -> Result<crate::xref::ExternalOccurrenceProjection, CodecError> {
    let carriers = sources
        .occurrences
        .iter()
        .map(|carrier| (carrier.id.as_str(), carrier))
        .collect::<BTreeMap<_, _>>();
    let mut instances = BTreeMap::<(&str, u64), Vec<_>>::new();
    for occurrence in local {
        let Some(carrier) = occurrence
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .and_then(|id| carriers.get(id))
        else {
            continue;
        };
        let Some(stream) = crate::ids::native_stream(&carrier.id) else {
            continue;
        };
        let Some(definition) = sources
            .components
            .get(stream)
            .and_then(|components| components.roots.get(&carrier.component_record_index))
        else {
            continue;
        };
        instances
            .entry((stream, definition.root_entity))
            .or_default()
            .push(&occurrence.id);
    }
    let mut projection = crate::xref::ExternalOccurrenceProjection {
        definitions: Vec::new(),
        occurrences: Vec::new(),
        placements: Vec::new(),
        losses: table.identity_losses.clone(),
    };
    for reference in &table.references {
        let path = reference.relative_path.as_str();
        let id = document_definition_id(path);
        if projection
            .definitions
            .iter()
            .all(|definition| definition.id != id)
        {
            projection.definitions.push(ProductDefinition::new(
                id,
                Storage::External(ExternalDocument {
                    path: NonBlankString::new(path),
                    ..table.documents.get(path).cloned().unwrap_or_else(|| {
                        design_for(table, reference)
                            .map_or_else(ExternalDocument::default, document_identity)
                    })
                }),
            ));
        }
    }
    // An occurrence at the document root takes its current pose: the world
    // transform its component-path carrier stores.
    let mut current_poses = 0usize;
    let mut native_poses = 0usize;
    let at_root = |mut occurrence: Occurrence,
                   reference: &XrefReference,
                   current_poses: &mut usize|
     -> Result<Occurrence, CodecError> {
        if let Some(pose) = &reference.current_pose {
            occurrence.transform = Some(neutral_transform(pose.transform.map_or(
                IDENTITY_ROWS,
                crate::records::xref::XrefPlacementTransform::rows,
            ))?);
            *current_poses += 1;
        }
        Ok(occurrence)
    };
    for (reference, occurrence) in table.references.iter().zip(root_occurrences(table)?) {
        if !has_decoded_placement(reference) {
            // Mixed tables have no earlier placement to keep: main refused the complete table.
            if !table.derived_references.is_empty() {
                projection.losses.push(F3dLossCode::XrefOccurrenceUnplaced.note(format!(
                    "xref {}: member {} stays native because its occurrence placement did not decode; its occurrence and member subtree are omitted",
                    reference.id, reference.relative_path.as_str()
                )));
                continue;
            }
            projection.losses.push(F3dLossCode::XrefPlacementIdentityAssumed.note(format!(
                "xref {}: member {} occurrence placement did not decode; it was placed at the identity without proof",
                reference.id, reference.relative_path.as_str()
            )));
        }
        let owner = reference
            .placement_source
            .as_ref()
            .and_then(|source| source.owner.as_ref().map(|owner| (source, owner)));
        let Some((source, owner)) = owner else {
            let occurrence = at_root(occurrence, reference, &mut current_poses)?;
            projection.placements.push((occurrence.id.clone(), None));
            projection.occurrences.push(occurrence);
            continue;
        };
        let components = sources.components.get(&source.stream);
        let root = components.and_then(|components| {
            components
                .root_component
                .and_then(|record| components.roots.get(&record))
        });
        if root.is_some_and(|root| root.root_entity == owner.target) {
            let occurrence = at_root(occurrence, reference, &mut current_poses)?;
            projection.placements.push((occurrence.id.clone(), None));
            projection.occurrences.push(occurrence);
            continue;
        }
        let unique = components.is_some_and(|components| {
            components
                .roots
                .values()
                .filter(|definition| definition.root_entity == owner.target)
                .count()
                == 1
        });
        let parents = instances
            .get(&(source.stream.as_str(), owner.target))
            .filter(|_| unique);
        let Some(parents) = parents else {
            if reference.current_pose.is_some() {
                projection.losses.push(F3dLossCode::XrefOwnerUnresolved.note(format!(
                    "external occurrence carrier {} in {}: local owner {} has no unique instantiated component; the decoded world carrier places the occurrence at the document root",
                    source.carrier_record_index, source.stream, owner.target
                )));
                let occurrence = at_root(occurrence, reference, &mut current_poses)?;
                projection.placements.push((occurrence.id.clone(), None));
                projection.occurrences.push(occurrence);
            } else if let Some(owner_world) =
                crate::design::components::owners::placement(sources, &source.stream, owner.target)
            {
                let mut occurrence = occurrence;
                occurrence.transform = Some(
                    owner_world
                        .compose(occurrence.transform.unwrap_or_default())
                        .map_err(|error| {
                            CodecError::malformed(format!(
                                "external owner placement composition: {error}"
                            ))
                        })?,
                );
                projection.placements.push((occurrence.id.clone(), None));
                projection.occurrences.push(occurrence);
            } else {
                projection.losses.push(F3dLossCode::XrefOwnerUnresolved.note(format!(
                    "external occurrence carrier {} in {}: local owner {} has no unique instantiated component; placement remains at the document root",
                    source.carrier_record_index, source.stream, owner.target
                )));
                projection.placements.push((occurrence.id.clone(), None));
                projection.occurrences.push(occurrence);
            }
            continue;
        };
        if reference.current_pose.is_some() {
            native_poses += 1;
        }
        for parent in parents {
            let used = cadmpeg_core::decode::u64_from_index(local.len())
                + cadmpeg_core::decode::u64_from_index(projection.occurrences.len());
            if used >= sources.limits.max_entities {
                return Err(ResourceLimit::budget_exceeded(
                    ResourceDimension::Entities,
                    sources.limits.max_entities,
                    used,
                    1,
                    "expand F3D external occurrences",
                )
                .into());
            }
            let mut child = occurrence.clone();
            child.id = crate::ids::nested_xref_occurrence_id(
                parent,
                reference.ordinal,
                reference.occurrence_ordinal,
            );
            projection
                .placements
                .push((child.id.clone(), Some((*parent).clone())));
            projection.occurrences.push(child);
        }
    }
    if current_poses != 0 {
        projection.losses.push(F3dLossCode::XrefPlacementCurrentPose.note(format!(
            "{current_poses} external occurrence(s) at the document root take their current pose from a component-path carrier; their occurrence-placement matrices stay in the native frames"
        )));
    }
    if native_poses != 0 {
        projection.losses.push(F3dLossCode::XrefCurrentPoseNative.note(format!(
            "{native_poses} external placement(s) below a local owner keep their occurrence-placement matrix in every projected instance; the world pose of their component-path carrier stays native"
        )));
    }
    Ok(projection)
}

fn has_decoded_placement(reference: &XrefReference) -> bool {
    reference.placement_source.is_some()
        || reference.transform.is_some()
        || reference.current_pose.is_some()
}

/// Construct document-frame placements before local owner expansion.
pub(crate) fn root_occurrences(table: &XrefTable) -> Result<Vec<Occurrence>, CodecError> {
    let mut occurrences = Vec::new();
    for reference in &table.references {
        let path = reference.relative_path.as_str().to_owned();
        let transform = reference.transform.map_or(
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            crate::records::xref::XrefPlacementTransform::rows,
        );
        let mut occurrence = Occurrence::new(
            crate::ids::neutral_xref_occurrence_id(reference.ordinal, reference.occurrence_ordinal),
            document_definition_id(&path),
            Some(neutral_transform(transform)?),
        );
        occurrence.native_ref = native_record_id(reference.id.as_str().to_owned());
        occurrences.push(occurrence);
    }
    Ok(occurrences)
}

pub(crate) fn state_file_identity(
    model: &mut cadmpeg_ir::document::Model,
    table: Option<&XrefTable>,
    lineage_urn: Option<&str>,
) {
    let path = table
        .filter(|table| !table.documents.is_empty())
        .and_then(|table| table.references.first())
        .and_then(|reference| NonBlankString::new(reference.from.as_str()));
    let lineage = lineage_urn.and_then(NonBlankString::new);
    if path.is_none() && lineage.is_none() {
        return;
    }
    if !model
        .product_definitions
        .iter()
        .any(ProductDefinition::is_root)
    {
        crate::tree::file_root(model);
    }
    for root in model
        .product_definitions
        .iter_mut()
        .filter(|row| row.is_root())
    {
        if let Storage::File { document, .. } = &mut root.storage {
            if let Some(path) = &path {
                document.path.get_or_insert_with(|| path.clone());
            }
            if let Some(lineage) = &lineage {
                document.document_id.get_or_insert_with(|| lineage.clone());
            }
        }
    }
}

pub(crate) mod operation_pose {
    use super::{
        contained_pose_is_nested, neutral_transform, BTreeMap, BTreeSet, CodecError, DecodeContext,
        DesignComponentOccurrence, F3dLossCode, LossNote, NativeToken, Occurrence, Transform,
        XrefReference,
    };
    use crate::xref::operation_pose::{agree, read, OperationPose, OperationTables};

    pub(crate) fn collect(
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        scan: &crate::container::ContainerScan<'_>,
        ir: &cadmpeg_ir::CadIr,
        losses: &mut Vec<LossNote>,
    ) -> Result<BTreeMap<String, OperationPose>, CodecError> {
        type TargetPathEntry<'a> = (&'a [u64], Option<&'a OperationPose>);
        let mut result = BTreeMap::new();
        if ctx.container_only() {
            return Ok(result);
        }
        let mut matched = BTreeSet::new();
        let mut table = read(ctx, scan)?;
        if table.native != 0 {
            losses.push(F3dLossCode::OperationPoseNative.note(format!("{} operation table(s) have no unique admitted direct occurrence frame; they stay native", table.native)));
        }
        if table.poses.values().all(Option::is_none) {
            return Ok(result);
        }
        let Some(ns) = ir.native.own(token) else {
            losses.push(F3dLossCode::OperationPoseNative.note(
                "direct operation tables have no native occurrence namespace; they stay native",
            ));
            return Ok(result);
        };
        let spaces = ns
            .arena_iter_as_for_decode::<crate::records::recipes::DesignComponentNamingSpace>(
                ctx,
                "design_component_naming_spaces",
            )
            .collect::<Result<Vec<_>, _>>()?;
        let roots = crate::design::decode::components::decode_local_components(scan, &spaces)?
            .into_iter()
            .filter_map(|(stream, components)| {
                components
                    .root_component
                    .filter(|root| components.roots.contains_key(root))
                    .map(|root| (stream, root))
            })
            .collect();
        bind_source_roots(&mut table, &roots, losses);
        let mut by_target: BTreeMap<(String, u64), Vec<TargetPathEntry<'_>>> = BTreeMap::new();
        for ((stream, path), pose) in &table.poses {
            if let Some(&target) = path.last() {
                by_target
                    .entry((stream.clone(), target))
                    .or_default()
                    .push((path.as_slice(), pose.as_ref()));
            }
        }
        let xrefs = ns
            .arena_iter_as_for_decode::<XrefReference>(ctx, "xref_references")
            .collect::<Result<Vec<_>, _>>()?;
        let locals = ns
            .arena_iter_as_for_decode::<DesignComponentOccurrence>(
                ctx,
                "design_component_occurrences",
            )
            .collect::<Result<Vec<_>, _>>()?;
        let mut occ_records = BTreeMap::<&str, (&str, u64)>::new();
        for r in &xrefs {
            if let Some(source) = &r.placement_source {
                occ_records.insert(
                    r.id.as_str(),
                    (source.stream.as_str(), source.carrier_record_index),
                );
            }
        }
        for r in &locals {
            if let Some(stream) = crate::ids::native_stream(&r.id) {
                occ_records.insert(r.id.as_str(), (stream, u64::from(r.record_index)));
            }
        }
        let parents = crate::tree::parent_ids(&ir.model.product_definitions, &ir.model.occurrences);
        let occ_index: BTreeMap<&str, usize> = ir
            .model
            .occurrences
            .iter()
            .enumerate()
            .map(|(i, o)| (o.id.as_str(), i))
            .collect();
        let mut instance_paths: BTreeMap<&str, BTreeSet<Vec<u64>>> = BTreeMap::new();
        for o in &ir.model.occurrences {
            let Some(ref_id) = o.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str) else {
                continue;
            };
            let Some(&(stream, target)) = occ_records.get(ref_id) else {
                continue;
            };
            let mut chain = vec![target];
            let mut at = parents.get(&o.id);
            let mut steps = 0;
            while let Some(parent_id) = at {
                steps += 1;
                if steps > ir.model.occurrences.len() {
                    break;
                }
                let Some(&parent_idx) = occ_index.get(parent_id.as_str()) else {
                    break;
                };
                let Some(parent_ref) = ir.model.occurrences[parent_idx]
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                else {
                    break;
                };
                let Some(&(parent_stream, parent_rec)) = occ_records.get(parent_ref) else {
                    break;
                };
                if parent_stream != stream {
                    break;
                }
                chain.push(parent_rec);
                at = parents.get(parent_id);
            }
            chain.reverse();
            instance_paths.entry(ref_id).or_default().insert(chain);
        }
        let select_pose = |id: &str, stream: &str, target: u64| -> Option<&OperationPose> {
            let entries = by_target.get(&(stream.to_owned(), target))?;
            if entries.len() == 1 {
                return entries[0].1;
            }
            let paths = instance_paths.get(id)?;
            if paths.is_empty() {
                return None;
            }
            let mut selected: Option<&OperationPose> = None;
            for chain in paths {
                let mut matched = entries.iter().filter(|(path, _)| *path == chain.as_slice());
                let Some((_, Some(pose))) = matched.next() else {
                    return None;
                };
                if matched.next().is_some() {
                    return None;
                }
                if let Some(prev) = selected {
                    if prev.carrier != pose.carrier {
                        return None;
                    }
                }
                selected = Some(pose);
            }
            selected
        };
        for r in xrefs {
            if let Some(source) = &r.placement_source {
                matched.insert((source.stream.clone(), source.carrier_record_index));
            }
            let contained = r
                .contained_poses
                .iter()
                .any(|pose| !contained_pose_is_nested(pose));
            if r.current_pose.is_some() || contained || !r.owned_poses.is_empty() {
                if r.placement_source.as_ref().is_some_and(|s| {
                    by_target.contains_key(&(s.stream.clone(), s.carrier_record_index))
                }) {
                    losses.push(F3dLossCode::OperationPoseNative.note(format!("occurrence {}: component-path selectors take precedence over its operation table", r.id)));
                }
                continue;
            }
            if let Some(source) = r.placement_source {
                if let Some(pose) = select_pose(&r.id, &source.stream, source.carrier_record_index)
                {
                    result.insert(r.id, pose.clone());
                }
            }
        }
        for r in locals {
            let Some(stream) = crate::ids::native_stream(&r.id) else {
                continue;
            };
            matched.insert((stream.to_owned(), u64::from(r.record_index)));
            if r.current_pose.is_some() {
                if by_target.contains_key(&(stream.to_owned(), u64::from(r.record_index))) {
                    losses.push(F3dLossCode::OperationPoseNative.note(format!("occurrence {}: its local component-path selector takes precedence over its operation table", r.id)));
                }
                continue;
            }
            if let Some(pose) = select_pose(&r.id, stream, u64::from(r.record_index)) {
                result.insert(r.id, pose.clone());
            }
        }
        let mut reported_unmatched = BTreeSet::new();
        for ((stream, path), pose) in &table.poses {
            let Some(&target) = path.last() else {
                continue;
            };
            if pose.is_some()
                && !matched.contains(&(stream.clone(), target))
                && reported_unmatched.insert((stream.clone(), target))
            {
                losses.push(F3dLossCode::OperationPoseNative.note(format!("operation table for {stream} occurrence {target}: no native occurrence binds its path; it stays native")));
            }
        }
        Ok(result)
    }

    pub(crate) fn bind_source_roots(
        table: &mut OperationTables,
        roots: &BTreeMap<String, u64>,
        losses: &mut Vec<LossNote>,
    ) {
        for ((stream, path), pending) in &mut table.poses {
            let Some(pose) = pending else { continue };
            let target = path.last().copied().unwrap_or(0);
            if roots.get(stream).copied() != Some(pose.source_root_record_index) {
                losses.push(F3dLossCode::OperationPoseNative.note(format!("occurrence {target} in {stream}: the table's component reference does not bind the source root frame; the table stays native")));
                *pending = None;
            }
        }
    }

    struct Placement<'a> {
        occurrences: &'a [Occurrence],
        index: BTreeMap<&'a str, usize>,
        parents: BTreeMap<cadmpeg_ir::ids::OccurrenceId, cadmpeg_ir::ids::OccurrenceId>,
        candidates: BTreeMap<usize, (Option<usize>, Transform)>,
        protected: &'a BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
    }

    impl Placement<'_> {
        fn occurrence(&self, i: usize) -> Result<&Occurrence, CodecError> {
            self.occurrences
                .get(i)
                .ok_or_else(|| CodecError::malformed("F3D operation pose has no occurrence"))
        }

        fn parent(&self, i: usize) -> Result<Option<usize>, CodecError> {
            match self.parents.get(&self.occurrence(i)?.id) {
                Some(occurrence) => self
                    .index
                    .get(occurrence.as_str())
                    .copied()
                    .map(Some)
                    .ok_or_else(|| CodecError::malformed("F3D operation pose has no owner")),
                None => Ok(None),
            }
        }

        fn world(&self, mut i: usize, mut baseline: bool) -> Result<Transform, CodecError> {
            let mut chain = Vec::new();
            loop {
                if chain.len() > self.occurrences.len() {
                    return Err(CodecError::malformed("F3D operation pose owner cycle"));
                }
                let o = self.occurrence(i)?;
                baseline |= self.protected.contains(&o.id);
                let (parent, local) = if baseline {
                    (self.parent(i)?, o.transform.unwrap_or_default())
                } else {
                    self.candidates
                        .get(&i)
                        .copied()
                        .unwrap_or((self.parent(i)?, o.transform.unwrap_or_default()))
                };
                chain.push(local);
                let Some(parent) = parent else { break };
                i = parent;
            }
            compose_chain(chain)
        }

        fn candidate_world(&self, i: usize) -> Result<Transform, CodecError> {
            let (parent, local) = self.candidates.get(&i).copied().unwrap_or((
                self.parent(i)?,
                self.occurrence(i)?.transform.unwrap_or_default(),
            ));
            let parent = parent.map_or(Ok(Transform::identity()), |parent| {
                self.world(parent, false)
            })?;
            parent
                .compose(local)
                .map_err(|_| CodecError::malformed("F3D operation pose overflow"))
        }

        fn placed_world(&self, mut i: usize) -> Result<Transform, CodecError> {
            let mut chain = Vec::new();
            loop {
                if chain.len() > self.occurrences.len() {
                    return Err(CodecError::malformed("F3D operation pose owner cycle"));
                }
                chain.push(if self.candidates.contains_key(&i) {
                    self.local(i)?
                } else {
                    self.occurrence(i)?.transform.unwrap_or_default()
                });
                let Some(parent) = self.parent(i)? else { break };
                i = parent;
            }
            compose_chain(chain)
        }

        fn local(&self, i: usize) -> Result<Transform, CodecError> {
            let parent = match self.parent(i)? {
                Some(j) => self.world(j, false)?,
                None => Transform::identity(),
            };
            let target = self.world(i, false)?;
            parent
                .try_inverse_affine()
                .and_then(|inverse| inverse.compose(target))
                .map_err(|_| CodecError::malformed("F3D operation pose inverse"))
        }
    }

    fn compose_chain(chain: Vec<Transform>) -> Result<Transform, CodecError> {
        chain
            .into_iter()
            .rev()
            .try_fold(Transform::identity(), |world, local| {
                world
                    .compose(local)
                    .map_err(|_| CodecError::malformed("F3D operation pose overflow"))
            })
    }

    #[cfg(test)]
    pub(crate) fn project(
        ctx: &DecodeContext<'_>,
        ir: &mut cadmpeg_ir::CadIr,
        poses: &BTreeMap<String, OperationPose>,
        protected: &BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
        losses: &mut Vec<LossNote>,
    ) -> Result<usize, CodecError> {
        project_protected(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            ir,
            poses,
            protected,
            losses,
        )
        .map(|(count, _)| count)
    }

    pub(crate) fn project_protected(
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        ir: &mut cadmpeg_ir::CadIr,
        poses: &BTreeMap<String, OperationPose>,
        protected: &BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
        losses: &mut Vec<LossNote>,
    ) -> Result<(usize, BTreeSet<cadmpeg_ir::ids::OccurrenceId>), CodecError> {
        project_in_members_protected(ctx, token, ir, poses, protected, losses, &BTreeMap::new())
    }

    /// [`project_protected`] for a model that places archive member instances, whose
    /// `instance_scopes` name the placement each member occurrence sits in.
    pub(crate) fn project_in_members_protected(
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        ir: &mut cadmpeg_ir::CadIr,
        poses: &BTreeMap<String, OperationPose>,
        protected: &BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
        losses: &mut Vec<LossNote>,
        instance_scopes: &BTreeMap<cadmpeg_ir::ids::OccurrenceId, String>,
    ) -> Result<(usize, BTreeSet<cadmpeg_ir::ids::OccurrenceId>), CodecError> {
        if poses.is_empty() {
            return Ok((0, BTreeSet::new()));
        }
        let Some(ns) = ir.native.own(token) else {
            return Ok((0, BTreeSet::new()));
        };
        let mut streams = BTreeMap::new();
        let mut carriers = BTreeMap::new();
        for r in ns.arena_iter_as_for_decode::<XrefReference>(ctx, "xref_references") {
            let r = r?;
            if let Some(s) = r.placement_source {
                carriers.insert(r.id.clone(), s.carrier_record_index);
                streams.insert(r.id, s.stream);
            }
        }
        for r in ns.arena_iter_as_for_decode::<DesignComponentOccurrence>(
            ctx,
            "design_component_occurrences",
        ) {
            let r = r?;
            if let Some(s) = crate::ids::native_stream(&r.id) {
                carriers.insert(r.id.clone(), u64::from(r.record_index));
                streams.insert(r.id.clone(), s.to_owned());
            }
        }
        let parents = crate::tree::parent_ids_in_members(
            &ir.model.product_definitions,
            &ir.model.occurrences,
            instance_scopes,
        );
        let mut placement = Placement {
            occurrences: &ir.model.occurrences,
            parents,
            index: ir
                .model
                .occurrences
                .iter()
                .enumerate()
                .map(|(i, o)| (o.id.as_str(), i))
                .collect(),
            candidates: BTreeMap::new(),
            protected,
        };
        let mut groups = BTreeMap::<&str, Vec<usize>>::new();
        let mut unbound = BTreeSet::new();
        for (i, o) in placement.occurrences.iter().enumerate() {
            let Some(key) = o
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                .filter(|key| poses.contains_key(*key))
            else {
                continue;
            };
            let Some(stream) = streams.get(key) else {
                continue;
            };
            let Some(pose) = poses.get(key) else {
                continue;
            };
            let mut boundary = None;
            if pose.path_record_indices.len() >= 2 {
                let expected = &pose.path_record_indices[..pose.path_record_indices.len() - 1];
                let mut matched_count = 0;
                let mut at = placement.parent(i)?;
                let mut seen = BTreeSet::new();
                let mut binds = false;
                while let Some(j) = at {
                    if !seen.insert(j) {
                        return Err(CodecError::malformed("F3D operation pose owner cycle"));
                    }
                    let owner = placement.occurrence(j)?;
                    let owner_ref = owner
                        .native_ref
                        .as_ref()
                        .map(cadmpeg_ir::ids::Identity::as_str);
                    if owner_ref.and_then(|r| streams.get(r)) != Some(stream) {
                        break;
                    }
                    let Some(rec) = owner_ref.and_then(|r| carriers.get(r)).copied() else {
                        break;
                    };
                    let expected_rec = expected[expected.len() - 1 - matched_count];
                    if rec != expected_rec {
                        break;
                    }
                    matched_count += 1;
                    if matched_count == expected.len() {
                        boundary = Some(j);
                        binds = true;
                        break;
                    }
                    at = placement.parent(j)?;
                }
                if !binds {
                    losses.push(F3dLossCode::OperationPoseNative.note(format!(
                        "occurrence {}: operation table outer placement is not an ancestor; the definition keeps its stored pose",
                        o.id
                    )));
                    unbound.insert(key);
                    continue;
                }
            } else {
                let mut at = placement.parent(i)?;
                let mut seen = BTreeSet::new();
                while let Some(j) = at {
                    if !seen.insert(j) {
                        return Err(CodecError::malformed("F3D operation pose owner cycle"));
                    }
                    let owner = placement.occurrence(j)?;
                    if pose.outer_record_index.is_some_and(|outer| {
                        owner.native_ref.as_ref().is_some_and(|r| {
                            carriers.get(r.as_str()) == Some(&outer)
                                && streams.get(r.as_str()) == Some(stream)
                        })
                    }) {
                        boundary = Some(j);
                        break;
                    }
                    if placement
                        .occurrence(j)?
                        .native_ref
                        .as_ref()
                        .and_then(|r| streams.get(r.as_str()))
                        .is_some_and(|s| s != stream)
                    {
                        boundary = Some(j);
                        break;
                    }
                    at = placement.parent(j)?;
                }
                if let Some(outer) = pose.outer_record_index {
                    let boundary_occurrence =
                        boundary.map(|j| placement.occurrence(j)).transpose()?;
                    let binds = boundary_occurrence
                        .and_then(|o| o.native_ref.as_ref())
                        .is_some_and(|r| {
                            carriers.get(r.as_str()) == Some(&outer)
                                && streams.get(r.as_str()) == Some(stream)
                        });
                    if !binds {
                        losses.push(F3dLossCode::OperationPoseNative.note(format!(
                            "occurrence {}: operation table outer placement is not an ancestor; the definition keeps its stored pose",
                            o.id
                        )));
                        unbound.insert(key);
                        continue;
                    }
                }
            }
            if unbound.contains(key) {
                continue;
            }
            groups.entry(key).or_default().push(i);
            placement
                .candidates
                .insert(i, (boundary, neutral_transform(pose.matrix)?));
        }
        for key in &unbound {
            if let Some(instances) = groups.remove(key) {
                for i in instances {
                    placement.candidates.remove(&i);
                }
            }
        }
        let mut refused = BTreeSet::new();
        loop {
            let mut newly_refused = Vec::new();
            for (&key, instances) in &groups {
                if refused.contains(key) {
                    continue;
                }
                let mut first = None;
                for &i in instances {
                    let local = placement.local(i)?;
                    let o = placement.occurrence(i)?;
                    if (protected.contains(&o.id)
                        && !agree(placement.candidate_world(i)?, placement.world(i, true)?))
                        || first.is_some_and(|first| !agree(first, local))
                    {
                        newly_refused.push(key);
                        break;
                    }
                    first = Some(local);
                }
            }
            for id in protected {
                let Some(&i) = placement.index.get(id.as_str()) else {
                    continue;
                };
                if agree(placement.placed_world(i)?, placement.world(i, true)?) {
                    continue;
                }
                let mut at = Some(i);
                let mut seen = BTreeSet::new();
                while let Some(j) = at {
                    if !seen.insert(j) {
                        return Err(CodecError::malformed("F3D operation pose owner cycle"));
                    }
                    if placement.candidates.contains_key(&j) {
                        if let Some(key) = placement
                            .occurrence(j)?
                            .native_ref
                            .as_ref()
                            .map(cadmpeg_ir::ids::Identity::as_str)
                        {
                            if let Some((&key, _)) = groups.get_key_value(key) {
                                newly_refused.push(key);
                            }
                        }
                    }
                    at = placement.parent(j)?;
                }
            }
            if newly_refused.is_empty() {
                break;
            }
            for key in newly_refused {
                refused.insert(key);
                if let Some(instances) = groups.get(key) {
                    for i in instances {
                        placement.candidates.remove(i);
                    }
                }
            }
        }
        let mut placed = Vec::new();
        let mut applied = BTreeSet::new();
        for (&key, instances) in &groups {
            if refused.contains(key) {
                losses.push(F3dLossCode::OperationPoseDisagrees.note(format!("occurrence {key}: operation-table pose cannot preserve the component-path constraints for every instance; the definition keeps its stored pose")));
                continue;
            }
            let Some(&first) = instances.first() else {
                continue;
            };
            let local = placement.local(first)?;
            for &i in instances {
                placed.push((i, local));
            }
            applied.insert(key.to_owned());
        }
        for key in poses
            .keys()
            .filter(|key| !groups.contains_key(key.as_str()) && !unbound.contains(key.as_str()))
        {
            losses.push(F3dLossCode::OperationPoseNative.note(format!(
                "occurrence {key}: operation table names no projected occurrence; it stays native"
            )));
        }
        let count = placed
            .iter()
            .filter(|(i, transform)| {
                ir.model
                    .occurrences
                    .get(*i)
                    .is_some_and(|o| !agree(*transform, o.transform.unwrap_or_default()))
            })
            .count();
        let identity = Transform::identity().rows();
        let mut left_identity = 0;
        let mut applied_occurrences = BTreeSet::new();
        for (i, transform) in placed {
            if let Some(o) = ir.model.occurrences.get_mut(i) {
                if crate::xref::is_document_definition(&o.prototype)
                    && o.transform.unwrap_or_default().rows() == identity
                    && transform.rows() != identity
                {
                    left_identity += 1;
                }
                applied_occurrences.insert(o.id.clone());
                o.transform = Some(transform);
            }
        }
        crate::design::assembly::release_joint_placed(losses, left_identity);
        let ns = ir.native.own_mut(token);
        for name in ["xref_references", "design_component_occurrences"] {
            if let Some(records) = ns.arenas_mut().get_mut(name) {
                for r in records {
                    if !applied.contains(r.id()) {
                        continue;
                    }
                    let Some(pose) = poses.get(r.id()) else {
                        continue;
                    };
                    let operation = crate::records::xref::XrefOperationPose {
                        carrier_record_index: pose.carrier,
                        frame_bytes: pose.frame.clone().into(),
                        transform: Some(
                            pose.matrix.try_into().map_err(CodecError::NotImplemented)?,
                        ),
                    };
                    let mut fields = r.copy_fields(ctx)?;
                    fields.insert(
                        "operation_pose".into(),
                        cadmpeg_core::serde_erase::to_json_value(&operation)
                            .map_err(|e| CodecError::malformed(e.to_string()))?,
                    );
                    *r = cadmpeg_ir::NativeRecord::new(
                        cadmpeg_ir::ids::Identity::new(r.id().to_owned())
                            .map_err(CodecError::malformed)?,
                        fields,
                    )?;
                }
            }
        }
        let path_ordinals = applied
            .iter()
            .filter(|key| {
                poses
                    .get(*key)
                    .is_some_and(|pose| pose.path_ordinal.is_some())
            })
            .count();
        if path_ordinals != 0 {
            losses.push(F3dLossCode::OperationPosePathOrdinalAssumed.note(format!(
                "{path_ordinals} occurrence definition(s) take the pose of a version-four operation table; the path-ordinal value of the table is assumed to leave that pose unchanged (DR-1253)."
            )));
        }
        let assumed_versions = applied
            .iter()
            .filter(|key| {
                poses
                    .get(*key)
                    .is_some_and(|pose| matches!(pose.table_version, Some(2 | 3)))
            })
            .count();
        if assumed_versions != 0 {
            losses.push(F3dLossCode::OperationPoseVersionAssumed.note(format!(
                "{assumed_versions} occurrence definition(s) take the pose of a version-two or version-three operation table; these tables are assumed to carry the pose semantics of a version-one table (DR-1253)."
            )));
        }
        if !applied.is_empty() {
            losses.push(F3dLossCode::OperationPoseApplied.note(format!("{} occurrence definition(s) take their direct operation table's final pose in every instance; {count} instance transform(s) changed", applied.len())));
        }
        Ok((count, applied_occurrences))
    }
}
