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
                    reference.id, table.message_name(reference.relative_path.as_str())
                )));
                continue;
            }
            projection.losses.push(F3dLossCode::XrefPlacementIdentityAssumed.note(format!(
                "xref {}: member {} occurrence placement did not decode; it was placed at the identity without proof",
                reference.id, table.message_name(reference.relative_path.as_str())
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
    use crate::xref::operation_pose::{agree, read, OperationPose, OperationTables, PathRecord};

    type TargetPathEntry<'a> = (&'a [u64], Option<&'a OperationPose>);

    /// The tables of each target record, and the containing chain of each instance of an
    /// occurrence record.
    struct PoseSelection<'a> {
        by_target: BTreeMap<(String, u64), Vec<TargetPathEntry<'a>>>,
        instance_paths: BTreeMap<&'a str, BTreeSet<Vec<u64>>>,
    }

    impl PoseSelection<'_> {
        /// The one table that fits every instance of the occurrence `id`.
        fn pose(
            &self,
            id: &str,
            stream: &str,
            target: u64,
            losses: &mut Vec<LossNote>,
        ) -> Option<OperationPose> {
            let entries = self.by_target.get(&(stream.to_owned(), target))?;
            let tables = entries.iter().filter(|(_, pose)| pose.is_some()).count();
            if tables != 0 && entries.iter().all(|(path, _)| self.is_superseded(id, path)) {
                losses.push(F3dLossCode::OperationPoseSuperseded.note(format!(
                    "occurrence {id}: the path of each of {tables} operation table(s) omits an outer containing occurrence; the poses are assumed to be older than the present container and stay native (DR-1244)"
                )));
                return None;
            }
            let selected = self.select(id, entries);
            if selected.is_none() && tables != 0 {
                losses.push(F3dLossCode::OperationPoseNative.note(format!(
                    "occurrence {id}: {tables} operation table(s) name it and no one table fits every instance; the definition keeps its stored pose"
                )));
            }
            selected.cloned()
        }

        /// Whether `path` names the innermost containing occurrences of an instance of
        /// `id`, and the whole containing chain of none.
        fn is_superseded(&self, id: &str, path: &[u64]) -> bool {
            self.instance_paths.get(id).is_some_and(|chains| {
                !chains.contains(path) && chains.iter().any(|chain| chain.ends_with(path))
            })
        }

        /// The table of an occurrence that its component-path record places.
        fn overruled(
            &self,
            id: &str,
            stream: &str,
            target: u64,
            losses: &mut Vec<LossNote>,
        ) -> Option<OperationPose> {
            let entries = self.by_target.get(&(stream.to_owned(), target))?;
            losses.push(F3dLossCode::OperationPoseNative.note(format!("occurrence {id}: its local component-path selector takes precedence over its operation table")));
            if entries.iter().all(|(path, _)| self.is_superseded(id, path)) {
                return None;
            }
            self.select(id, entries).map(|pose| OperationPose {
                overruled: true,
                ..pose.clone()
            })
        }

        fn select<'e>(
            &self,
            id: &str,
            entries: &[TargetPathEntry<'e>],
        ) -> Option<&'e OperationPose> {
            if let [(_, pose)] = entries {
                return *pose;
            }
            let mut selected: Option<&OperationPose> = None;
            for chain in self.instance_paths.get(id)? {
                let mut matched = entries.iter().filter(|(path, _)| *path == chain.as_slice());
                let Some((_, Some(pose))) = matched.next() else {
                    return None;
                };
                if matched.next().is_some() {
                    return None;
                }
                if selected.is_some_and(|selected| selected.carrier != pose.carrier) {
                    return None;
                }
                selected = Some(pose);
            }
            selected
        }
    }

    /// The component-path records whose occurrence chain is the containing chain
    /// of a projected instance.
    struct PathRecords {
        /// The poses of the records of one stream and chain.
        by_chain: BTreeMap<(String, Vec<u64>), Vec<Transform>>,
        /// The record poses at which instances of a native occurrence stand.
        followed: BTreeMap<String, Vec<Transform>>,
        /// The chains of those instances.
        followed_chains: Vec<(String, Vec<u64>)>,
        /// The native occurrence and the world pose of each instance.
        instances: BTreeMap<(String, Vec<u64>), (String, Transform)>,
    }

    impl PathRecords {
        fn new(
            paths: &[crate::records::component_path::DesignComponentPath],
            components: &BTreeMap<String, crate::design::decode::components::StreamComponents>,
        ) -> Result<Self, CodecError> {
            let mut by_chain: BTreeMap<(String, Vec<u64>), Vec<Transform>> = BTreeMap::new();
            for path in paths {
                let Some(stream) = crate::ids::native_stream(&path.id) else {
                    continue;
                };
                let Some(chain) = components.get(stream).and_then(|components| {
                    crate::design::components::paths::occurrence_chain(path, components)
                }) else {
                    continue;
                };
                let pose = path
                    .transform
                    .map_or(Ok(Transform::identity()), |transform| {
                        neutral_transform(transform.rows())
                    })?;
                by_chain
                    .entry((stream.to_owned(), chain))
                    .or_default()
                    .push(pose);
            }
            Ok(Self {
                by_chain,
                followed: BTreeMap::new(),
                followed_chains: Vec::new(),
                instances: BTreeMap::new(),
            })
        }

        /// Keep the record pose of the instance of `id` below `chain` that stands at
        /// `world`, where every record of the chain states that pose.
        fn follow(&mut self, id: &str, stream: &str, chain: &[u64], world: Transform) {
            let key = (stream.to_owned(), chain.to_vec());
            if let Some(poses @ [pose, ..]) = self.by_chain.get(&key).map(Vec::as_slice) {
                if poses.iter().all(|pose| agree(*pose, world)) {
                    self.followed.entry(id.to_owned()).or_default().push(*pose);
                    self.followed_chains.push(key.clone());
                }
            }
            self.instances.insert(key, (id.to_owned(), world));
        }

        /// The world pose that the table of the instance `chain` gives it below the
        /// `records` of its containing occurrences.
        fn tabled_world(
            &self,
            (stream, chain): (&str, &[u64]),
            table: &OperationPose,
            tables: &BTreeMap<String, OperationPose>,
            records: &BTreeMap<String, Transform>,
        ) -> Result<Transform, CodecError> {
            let pose = neutral_transform(table.matrix)?;
            if table.record.is_some() {
                return Ok(pose);
            }
            for depth in (1..chain.len()).rev() {
                let container = (stream.to_owned(), chain[..depth].to_vec());
                let Some((id, world)) = self.instances.get(&container) else {
                    continue;
                };
                let captured = tables.get(id);
                if !captured
                    .and_then(|table| table.record)
                    .map(|record| record.pose)
                    .or_else(|| records.get(id).copied())
                    .is_some_and(|record| agree(record, *world))
                {
                    continue;
                }
                let Some(captured) =
                    captured.filter(|table| container.1.ends_with(&table.path_record_indices))
                else {
                    break;
                };
                let captured = neutral_transform(captured.matrix)?;
                if agree(captured, *world) {
                    break;
                }
                return world
                    .compose(captured_local(captured, pose)?)
                    .map_err(|_| CodecError::malformed("F3D operation pose overflow"));
            }
            Ok(pose)
        }

        /// The occurrences with a table in `tables` for which, in one instance, the
        /// innermost containing occurrence that stands at a record has no usable table.
        fn unconfirmed_containers(
            &self,
            tables: &BTreeMap<String, OperationPose>,
            records: &BTreeMap<String, Transform>,
        ) -> BTreeSet<String> {
            let followed = self.followed_chains.iter().collect::<BTreeSet<_>>();
            let mut unconfirmed = BTreeSet::new();
            for ((stream, chain), (id, _)) in &self.instances {
                if !tables.contains_key(id) {
                    continue;
                }
                for depth in (1..chain.len()).rev() {
                    let key = (stream.clone(), chain[..depth].to_vec());
                    let Some((container, world)) = self.instances.get(&key) else {
                        continue;
                    };
                    let recorded = followed.contains(&key)
                        || records
                            .get(container)
                            .is_some_and(|record| agree(*record, *world));
                    if !recorded {
                        continue;
                    }
                    if tables
                        .get(container)
                        .is_none_or(|table| !key.1.ends_with(&table.path_record_indices))
                    {
                        unconfirmed.insert(id.clone());
                    }
                    break;
                }
            }
            unconfirmed
        }

        /// The number of instances that stand at a record, whose occurrence is not
        /// `settled`, and whose nearest containing occurrence that an entry of `tables`
        /// places is moved by its table.
        fn moved_away(
            &self,
            tables: &BTreeMap<String, OperationPose>,
            records: &BTreeMap<String, Transform>,
            settled: impl Fn(&str) -> bool,
        ) -> Result<usize, CodecError> {
            let mut moved = 0;
            for key in &self.followed_chains {
                let (stream, chain) = key;
                if self.instances.get(key).is_none_or(|(id, _)| settled(id)) {
                    continue;
                }
                for depth in (1..chain.len()).rev() {
                    let container = (stream.clone(), chain[..depth].to_vec());
                    let Some((id, world)) = self.instances.get(&container) else {
                        continue;
                    };
                    let Some(table) = tables.get(id).filter(|table| !table.overruled) else {
                        continue;
                    };
                    if table.overruling_record().is_none()
                        && !agree(
                            self.tabled_world((stream, &container.1), table, tables, records)?,
                            *world,
                        )
                    {
                        moved += 1;
                    }
                    break;
                }
            }
            Ok(moved)
        }

        /// `table`, with the record at which the one instance of `id` stands. `None`
        /// where a record overrules the table and only some of the `instances` of `id`
        /// can stand at one.
        fn decide(
            &self,
            id: &str,
            mut table: OperationPose,
            instances: usize,
            losses: &mut Vec<LossNote>,
        ) -> Result<Option<OperationPose>, CodecError> {
            let pose = neutral_transform(table.matrix)?;
            let followed = self.followed.get(id).map_or(&[][..], Vec::as_slice);
            let Some(record) = followed.iter().find(|record| !agree(**record, pose)) else {
                table.record =
                    followed
                        .first()
                        .filter(|_| instances == 1)
                        .map(|record| PathRecord {
                            pose: *record,
                            overrules: false,
                        });
                return Ok(Some(table));
            };
            losses.push(F3dLossCode::OperationPoseNative.note(format!(
                "occurrence {id}: the component-path record of its containing chain states another pose than its operation table and takes precedence; {} of {instances} instance(s) stand at such a record, any other keeps its stored placement{}",
                followed.len(),
                if instances > 1 {
                    "; the local placement of each instance stays, so a table that moves a containing occurrence moves the instance away from its record (DR-1244)"
                } else {
                    ""
                }
            )));
            table.record = Some(PathRecord {
                pose: *record,
                overrules: true,
            });
            Ok((instances == 1).then_some(table))
        }
    }

    pub(crate) fn collect(
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        scan: &crate::container::ContainerScan<'_>,
        ir: &cadmpeg_ir::CadIr,
        paths: &[crate::records::component_path::DesignComponentPath],
        losses: &mut Vec<LossNote>,
    ) -> Result<BTreeMap<String, OperationPose>, CodecError> {
        if ctx.container_only() {
            return Ok(BTreeMap::new());
        }
        let table = read(ctx, scan)?;
        if table.native != 0 {
            losses.push(F3dLossCode::OperationPoseNative.note(format!("{} operation table(s) have no unique admitted direct occurrence frame; they stay native", table.native)));
        }
        if table.poses.values().all(Option::is_none) {
            return Ok(BTreeMap::new());
        }
        let Some(ns) = ir.native.own(token) else {
            losses.push(F3dLossCode::OperationPoseNative.note(
                "direct operation tables have no native occurrence namespace; they stay native",
            ));
            return Ok(BTreeMap::new());
        };
        let spaces = ns
            .arena_iter_as_for_decode::<crate::records::recipes::DesignComponentNamingSpace>(
                ctx,
                "design_component_naming_spaces",
            )
            .collect::<Result<Vec<_>, _>>()?;
        let components = crate::design::decode::components::decode_local_components(scan, &spaces)?;
        select_tables(ctx, token, table, &components, ir, paths, losses)
    }

    /// The table that poses each occurrence of `ir`, by native record.
    pub(crate) fn select_tables(
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        mut table: OperationTables,
        components: &BTreeMap<String, crate::design::decode::components::StreamComponents>,
        ir: &cadmpeg_ir::CadIr,
        paths: &[crate::records::component_path::DesignComponentPath],
        losses: &mut Vec<LossNote>,
    ) -> Result<BTreeMap<String, OperationPose>, CodecError> {
        let mut result = BTreeMap::new();
        let mut matched = BTreeSet::new();
        let mut overruled = BTreeSet::new();
        let Some(ns) = ir.native.own(token) else {
            return Ok(result);
        };
        let roots = components
            .iter()
            .filter_map(|(stream, components)| {
                components
                    .root_component
                    .filter(|root| components.roots.contains_key(root))
                    .map(|root| (stream.clone(), root))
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
        let superseded =
            crate::design::components::paths::superseded_paths(paths, &locals, components);
        let records = locals
            .iter()
            .filter_map(|r| {
                let current = crate::design::components::paths::current_pose(r, &superseded)?;
                Some((r.id.clone(), record_pose(current)?))
            })
            .collect::<BTreeMap<_, _>>();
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
        let mut path_records = PathRecords::new(paths, components)?;
        for o in &ir.model.occurrences {
            let Some(ref_id) = o.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str) else {
                continue;
            };
            let Some(&(stream, target)) = occ_records.get(ref_id) else {
                continue;
            };
            let mut chain = vec![target];
            let mut world = Some(o.transform.unwrap_or_default());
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
                world = world.and_then(|world| {
                    let parent = ir.model.occurrences[parent_idx].transform;
                    parent.unwrap_or_default().compose(world).ok()
                });
                at = parents.get(parent_id);
            }
            chain.reverse();
            if let Some(world) = world {
                path_records.follow(ref_id, stream, &chain, world);
            }
            instance_paths.entry(ref_id).or_default().insert(chain);
        }
        let selection = PoseSelection {
            by_target,
            instance_paths,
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
                    selection
                        .by_target
                        .contains_key(&(s.stream.clone(), s.carrier_record_index))
                }) {
                    losses.push(F3dLossCode::OperationPoseNative.note(format!("occurrence {}: component-path selectors take precedence over its operation table", r.id)));
                    overruled.insert(r.id);
                }
                continue;
            }
            if let Some(source) = r.placement_source {
                if let Some(pose) =
                    selection.pose(&r.id, &source.stream, source.carrier_record_index, losses)
                {
                    result.insert(r.id, pose);
                }
            }
        }
        for r in locals {
            let Some(stream) = crate::ids::native_stream(&r.id) else {
                continue;
            };
            matched.insert((stream.to_owned(), u64::from(r.record_index)));
            if crate::design::components::paths::current_pose(&r, &superseded).is_some() {
                if let Some(pose) =
                    selection.overruled(&r.id, stream, u64::from(r.record_index), losses)
                {
                    result.insert(r.id, pose);
                }
                continue;
            }
            if let Some(pose) = selection.pose(&r.id, stream, u64::from(r.record_index), losses) {
                let instances = selection
                    .instance_paths
                    .get(r.id.as_str())
                    .map_or(0, BTreeSet::len);
                if let Some(pose) = path_records.decide(&r.id, pose, instances, losses)? {
                    result.insert(r.id, pose);
                } else {
                    overruled.insert(r.id);
                }
            }
        }
        for id in path_records.unconfirmed_containers(&result, &records) {
            if let Some(pose) = result.get_mut(&id) {
                pose.container_unconfirmed = true;
            }
        }
        let moved = path_records.moved_away(&result, &records, |id| {
            result.get(id).is_some_and(|table| !table.overruled) || overruled.contains(id)
        })?;
        if moved != 0 {
            losses.push(F3dLossCode::OperationPoseNative.note(format!(
                "{moved} occurrence instance(s) stand at a component-path record and take no pose from an operation table; the table of the nearest containing occurrence that has one states another pose for that occurrence, and where the table applies, each instance moves with that occurrence away from its record (DR-1244)"
            )));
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

        /// Whether the parent of the posed occurrence `i` stands away from the frame of
        /// the pose, that of the occurrence `boundary`.
        fn parent_leaves_pose_frame(
            &self,
            i: usize,
            boundary: Option<usize>,
        ) -> Result<bool, CodecError> {
            let world = |at: Option<usize>| {
                at.map_or(Ok(Transform::identity()), |at| self.world(at, false))
            };
            Ok(!agree(world(self.parent(i)?)?, world(boundary)?))
        }

        /// `pose` in the frame of the occurrence `boundary`, as a world pose.
        fn in_frame(
            &self,
            boundary: Option<usize>,
            pose: Transform,
        ) -> Result<Transform, CodecError> {
            boundary
                .map_or(Ok(Transform::identity()), |at| self.world(at, true))?
                .compose(pose)
                .map_err(|_| CodecError::malformed("F3D operation pose overflow"))
        }

        /// The innermost occurrence between `i` and `boundary` that stands at its
        /// component-path record, with its native record.
        fn recorded_container<'r>(
            &self,
            i: usize,
            boundary: Option<usize>,
            records: &'r BTreeMap<String, Transform>,
        ) -> Result<Option<(usize, &'r str)>, CodecError> {
            let mut at = self.parent(i)?;
            while let Some(j) = at.filter(|_| at != boundary) {
                let record = self
                    .occurrence(j)?
                    .native_ref
                    .as_ref()
                    .and_then(|key| records.get_key_value(key.as_str()));
                if let Some((key, record)) = record {
                    if agree(self.world(j, true)?, self.in_frame(boundary, *record)?) {
                        return Ok(Some((j, key.as_str())));
                    }
                }
                at = self.parent(j)?;
            }
            Ok(None)
        }

        /// Whether the placements that `path` names before its last one are the innermost
        /// containing placements of the occurrence `i`.
        fn binds(
            &self,
            i: usize,
            path: &[u64],
            stream: &str,
            streams: &BTreeMap<String, String>,
            carriers: &BTreeMap<String, u64>,
        ) -> Result<bool, CodecError> {
            let containing = path
                .split_last()
                .map_or(&[][..], |(_, containing)| containing);
            let mut at = self.parent(i)?;
            for expected in containing.iter().rev() {
                let Some(j) = at else { return Ok(false) };
                let Some(owner) = self
                    .occurrence(j)?
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                else {
                    return Ok(false);
                };
                if streams.get(owner).map(String::as_str) != Some(stream)
                    || carriers.get(owner) != Some(expected)
                {
                    return Ok(false);
                }
                at = self.parent(j)?;
            }
            Ok(true)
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

    /// The placement of `pose` in the container whose table states `captured`.
    fn captured_local(captured: Transform, pose: Transform) -> Result<Transform, CodecError> {
        captured
            .try_inverse_affine()
            .and_then(|inverse| inverse.compose(pose))
            .map_err(|_| CodecError::malformed("F3D operation pose inverse"))
    }

    /// The pose of a two-element component-path record, where it is finite in
    /// millimetres.
    fn record_pose(pose: &crate::records::xref::XrefCurrentPose) -> Option<Transform> {
        crate::design::components::neutral_affine(pose.transform.map_or(
            crate::xref::IDENTITY_ROWS,
            crate::records::xref::XrefPlacementTransform::rows,
        ))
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
        let projection = project_in_members_protected(
            ctx,
            token,
            ir,
            (poses, &BTreeMap::new()),
            protected,
            losses,
            &BTreeMap::new(),
        )?;
        charge_assumed_frames(&projection.assumed_frames, losses);
        Ok((projection.changed, projection.occurrences))
    }

    /// What one projection pass did, with its definitions by native record.
    pub(crate) struct Projection {
        /// Instance transforms that changed.
        changed: usize,
        /// The instances that take the pose of their table.
        pub(crate) occurrences: BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
        /// The definitions whose pose stands in an assumed frame.
        pub(crate) assumed_frames: BTreeSet<(String, FrameAssumption)>,
        /// The refused definitions with an instance that still has its earlier pose.
        pub(crate) kept: BTreeSet<String>,
    }

    /// What the decoder assumes about the frame of a nested table pose.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    pub(crate) enum FrameAssumption {
        /// The table has an unsettled form.
        RootComponent,
        /// The container stands at a component-path record that no usable
        /// direct table of the container confirms.
        RecordedContainer,
    }

    pub(crate) fn charge_assumed_frames(
        definitions: &BTreeSet<(String, FrameAssumption)>,
        losses: &mut Vec<LossNote>,
    ) {
        for (assumption, reason) in [
            (FrameAssumption::RootComponent, "take the pose of an operation table whose path names the containing occurrences; the pose is assumed to stand in the root component frame, and the stored placement does not confirm it"),
            (FrameAssumption::RecordedContainer, "take the pose of an operation table inside an occurrence that stands at its component-path record; the tables of both are assumed to state one captured position, a containing occurrence without a usable direct table is assumed to stand at its captured pose, and the stored placement does not confirm it"),
        ] {
            let count = definitions
                .iter()
                .filter(|(_, assumed)| *assumed == assumption)
                .count();
            if count != 0 {
                losses.push(F3dLossCode::OperationPoseFrameAssumed.note(format!(
                    "{count} nested occurrence definition(s) {reason} (DR-1253)."
                )));
            }
        }
    }

    /// [`project_protected`] for a model that places archive member instances, whose
    /// `instance_scopes` name the placement each member occurrence sits in.
    pub(crate) fn project_in_members_protected(
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        ir: &mut cadmpeg_ir::CadIr,
        (poses, instance_scopes): (
            &BTreeMap<String, OperationPose>,
            &BTreeMap<cadmpeg_ir::ids::OccurrenceId, String>,
        ),
        protected: &BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
        losses: &mut Vec<LossNote>,
        earlier: &BTreeMap<cadmpeg_ir::ids::OccurrenceId, Transform>,
    ) -> Result<Projection, CodecError> {
        let mut projection = Projection {
            changed: 0,
            occurrences: BTreeSet::new(),
            assumed_frames: BTreeSet::new(),
            kept: BTreeSet::new(),
        };
        if poses.is_empty() {
            return Ok(projection);
        }
        let Some(ns) = ir.native.own(token) else {
            return Ok(projection);
        };
        let mut streams = BTreeMap::new();
        let mut carriers = BTreeMap::new();
        let mut stored = BTreeMap::new();
        let mut records = BTreeMap::new();
        for r in ns.arena_iter_as_for_decode::<XrefReference>(ctx, "xref_references") {
            let r = r?;
            if let Some(s) = r.placement_source {
                if let Some(transform) = r.transform {
                    stored.insert(r.id.clone(), neutral_transform(transform.rows())?);
                }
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
                if let Some(transform) = r.transform() {
                    stored.insert(r.id.clone(), neutral_transform(transform.value)?);
                }
                let current = r.current_pose.as_ref().filter(|pose| !pose.superseded);
                let record = poses
                    .get(&r.id)
                    .and_then(|pose| pose.record)
                    .map(|record| record.pose);
                if let Some(record) = record.or_else(|| current.and_then(record_pose)) {
                    records.insert(r.id.clone(), record);
                }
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
        // The frame of each table pose, and the poses whose container stands at a
        // component-path record that no usable direct table of the container states.
        let mut frames = BTreeMap::new();
        let mut unconfirmed = BTreeSet::new();
        for (i, o) in placement.occurrences.iter().enumerate() {
            let Some(key) = o
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                .filter(|key| poses.get(*key).is_some_and(|pose| !pose.overruled))
            else {
                continue;
            };
            let Some(stream) = streams.get(key) else {
                continue;
            };
            let Some(pose) = poses.get(key) else {
                continue;
            };
            if !placement.binds(i, &pose.path_record_indices, stream, &streams, &carriers)? {
                losses.push(F3dLossCode::OperationPoseNative.note(format!(
                    "occurrence {}: operation table outer placement is not an ancestor; the definition keeps its stored pose",
                    o.id
                )));
                unbound.insert(key);
                continue;
            }
            let mut boundary = None;
            let mut at = placement.parent(i)?;
            let mut seen = BTreeSet::new();
            while let Some(j) = at {
                if !seen.insert(j) {
                    return Err(CodecError::malformed("F3D operation pose owner cycle"));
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
            if unbound.contains(key) {
                continue;
            }
            groups.entry(key).or_default().push(i);
            let matrix = neutral_transform(pose.matrix)?;
            let mut candidate = (boundary, matrix);
            if pose.record.is_none() && pose.container_unconfirmed {
                unconfirmed.insert(i);
            }
            if let Some(record) = pose.record {
                if record.overrules {
                    candidate = (boundary, record.pose);
                }
            } else if let Some((container, key)) =
                placement.recorded_container(i, boundary, &records)?
            {
                let table = match poses.get(key) {
                    Some(table)
                        if placement.binds(
                            container,
                            &table.path_record_indices,
                            stream,
                            &streams,
                            &carriers,
                        )? =>
                    {
                        Some(table)
                    }
                    _ => None,
                };
                if let Some(table) = table {
                    let captured = neutral_transform(table.matrix)?;
                    if !agree(
                        placement.world(container, true)?,
                        placement.in_frame(boundary, captured)?,
                    ) {
                        // Both tables state the captured position. The later move of the
                        // container carries what it contains.
                        candidate = (Some(container), captured_local(captured, matrix)?);
                        unconfirmed.insert(i);
                    }
                } else {
                    unconfirmed.insert(i);
                }
            }
            frames.insert(i, boundary);
            placement.candidates.insert(i, candidate);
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
                let mut placed_earlier = false;
                for &i in instances {
                    let o = placement.occurrence(i)?;
                    if let Some(pose) = earlier.get(&o.id) {
                        placed_earlier = true;
                        if o.transform == Some(*pose) {
                            projection.kept.insert(key.to_owned());
                        }
                    }
                }
                let outcome = if placed_earlier {
                    "an instance that no component path places keeps the pose that the table gave it before the containing occurrences were placed"
                } else {
                    "the definition keeps its stored pose"
                };
                losses.push(F3dLossCode::OperationPoseDisagrees.note(format!("occurrence {key}: operation-table pose cannot preserve the component-path constraints for every instance; {outcome}")));
                continue;
            }
            let Some(&first) = instances.first() else {
                continue;
            };
            let local = placement.local(first)?;
            let mut assumed_frame = false;
            let mut assumed_container = false;
            for &i in instances {
                placed.push((i, local));
                if !agree(local, stored.get(key).copied().unwrap_or_default()) {
                    assumed_container |= unconfirmed.contains(&i);
                    assumed_frame |=
                        placement.parent_leaves_pose_frame(i, frames.get(&i).copied().flatten())?;
                }
            }
            if assumed_container {
                projection
                    .assumed_frames
                    .insert((key.to_owned(), FrameAssumption::RecordedContainer));
            }
            if assumed_frame
                && poses.get(key).is_some_and(|pose| {
                    pose.overruling_record().is_none()
                        && pose.outer_record_index.is_some()
                        && !pose.has_settled_form()
                })
            {
                projection
                    .assumed_frames
                    .insert((key.to_owned(), FrameAssumption::RootComponent));
            }
            if poses
                .get(key)
                .is_some_and(|pose| pose.overruling_record().is_none())
            {
                applied.insert(key.to_owned());
            }
        }
        for key in poses
            .iter()
            .filter(|(_, pose)| !pose.overruled)
            .map(|(key, _)| key)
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
                    .filter(|o| {
                        o.native_ref
                            .as_ref()
                            .is_some_and(|key| applied.contains(key.as_str()))
                    })
                    .is_some_and(|o| !agree(*transform, o.transform.unwrap_or_default()))
            })
            .count();
        let identity = Transform::identity().rows();
        let mut left_identity = 0;
        for (i, transform) in placed {
            if let Some(o) = ir.model.occurrences.get_mut(i) {
                if crate::xref::is_document_definition(&o.prototype)
                    && o.transform.unwrap_or_default().rows() == identity
                    && transform.rows() != identity
                {
                    left_identity += 1;
                }
                projection.occurrences.insert(o.id.clone());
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
                poses.get(*key).is_some_and(|pose| {
                    matches!(pose.table_version, Some(2 | 3)) && !pose.has_settled_form()
                })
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
        projection.changed = count;
        Ok(projection)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn pose(carrier: u64) -> OperationPose {
            OperationPose {
                matrix: Transform::identity().rows(),
                frame: Vec::new(),
                carrier,
                source_root_record_index: 3,
                outer_record_index: Some(12),
                path_record_indices: vec![12, 10],
                path_ordinal: None,
                table_version: Some(1),
                record: None,
                overruled: false,
                container_unconfirmed: false,
            }
        }

        #[test]
        fn tables_that_no_instance_set_shares_are_charged() {
            let (first, second) = (pose(20), pose(21));
            let (left, right) = ([12_u64, 10], [13_u64, 10]);
            let select = |tables: Vec<TargetPathEntry<'_>>, chains: &[&[u64]]| {
                let selection = PoseSelection {
                    by_target: BTreeMap::from([(("s".to_owned(), 10), tables)]),
                    instance_paths: BTreeMap::from([(
                        "occurrence",
                        chains.iter().map(|chain| chain.to_vec()).collect(),
                    )]),
                };
                let mut losses = Vec::new();
                let carrier = selection
                    .pose("occurrence", "s", 10, &mut losses)
                    .map(|pose| pose.carrier);
                assert!(losses
                    .iter()
                    .all(|loss| loss.code == F3dLossCode::OperationPoseNative.kind()));
                (carrier, losses.len())
            };
            let both = || vec![(&left[..], Some(&first)), (&right[..], Some(&second))];
            assert_eq!(select(both(), &[&left, &right]), (None, 1));
            assert_eq!(select(both(), &[]), (None, 1));
            assert_eq!(select(both(), &[&right]), (Some(21), 0));
            assert_eq!(select(vec![(&left[..], Some(&first))], &[]), (Some(20), 0));
            assert_eq!(
                select(
                    vec![(&left[..], None), (&right[..], Some(&second))],
                    &[&left]
                ),
                (None, 1)
            );
            // `read` and `bind_source_roots` charge a table without a pose.
            assert_eq!(select(vec![(&left[..], None)], &[&left]), (None, 0));
        }

        #[test]
        fn a_table_without_the_outer_container_is_superseded_in_every_version() {
            let chain = [11_u64, 12, 10];
            for version in 0..=4 {
                let mut table = pose(20);
                table.table_version = Some(version);
                let present = pose(21);
                let select = |tables: &[(&[u64], bool)], chains: &[&[u64]]| {
                    let tables = tables
                        .iter()
                        .map(|(path, whole)| (*path, Some(if *whole { &present } else { &table })))
                        .collect();
                    let selection = PoseSelection {
                        by_target: BTreeMap::from([(("s".to_owned(), 10), tables)]),
                        instance_paths: BTreeMap::from([(
                            "occurrence",
                            chains.iter().map(|chain| chain.to_vec()).collect(),
                        )]),
                    };
                    let mut losses = Vec::new();
                    let carrier = selection
                        .pose("occurrence", "s", 10, &mut losses)
                        .map(|pose| pose.carrier);
                    let superseded = F3dLossCode::OperationPoseSuperseded.kind();
                    let codes = losses.iter().map(|loss| loss.code == superseded);
                    (carrier, codes.collect::<Vec<_>>())
                };
                for path in [&chain[2..], &chain[1..]] {
                    assert_eq!(select(&[(path, false)], &[&chain]), (None, vec![true]));
                    assert_eq!(
                        select(&[(path, false), (&chain, true)], &[&chain]),
                        (Some(21), vec![])
                    );
                }
                let older = [(&chain[2..], false), (&chain[1..], false)];
                assert_eq!(select(&older, &[&chain]), (None, vec![true]));
                let twice: [&[u64]; 2] = [&chain, &[13, 12, 10]];
                assert_eq!(select(&older[1..], &twice), (None, vec![true]));
                assert_eq!(select(&[(&chain, false)], &[&chain]), (Some(20), vec![]));
            }
        }
    }
}
