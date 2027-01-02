// SPDX-License-Identifier: Apache-2.0
//! F3Z manifest resolution and archive-member dialect classification.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeArena, DecodeCheckpoint, DecodeContext};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;
use serde::Deserialize;

use crate::container::ContainerScan;
use crate::loss::F3dLossCode;
use crate::xref::lineage::LineageMembers;
use crate::xref::message_name;

const MANIFEST_ENTRY: &str = "Manifest.json";
const DESIGN_DESCRIPTION_ENTRY: &str = "DesignDescription.json";

#[derive(Deserialize)]
struct ManifestJson {
    root: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DesignDescriptionJson {
    design_description: DesignDescription,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DesignDescription {
    design_graphs: Vec<DesignGraph>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DesignGraph {
    root_ids: Vec<u64>,
    design_objects: Vec<DesignObject>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DesignObject {
    id: u64,
    relative_path: String,
    content_type: String,
    references: Vec<DesignObjectReference>,
}

#[derive(Deserialize)]
struct DesignObjectReference {
    #[serde(rename = "type")]
    reference_type: String,
    ids: Vec<u64>,
}

pub(super) fn document_identities(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<String, cadmpeg_ir::ExternalDocument>, CodecError> {
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::ExternalDocument;

    let bytes = scan.entry_bytes(DESIGN_DESCRIPTION_ENTRY)?;
    let text = std::str::from_utf8(bytes).map_err(|error| {
        CodecError::malformed(format_args!("{DESIGN_DESCRIPTION_ENTRY}: {error}"))
    })?;
    let description = ctx.parse_json_value(text, "read F3Z document identities")?;
    let mut identities = BTreeMap::<String, ExternalDocument>::new();
    let mut conflicts = std::collections::BTreeSet::new();
    let objects = description
        .pointer("/designDescription/designGraphs")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|graph| {
            graph
                .get("designObjects")
                .and_then(serde_json::Value::as_array)
        })
        .flatten()
        .filter_map(|object| {
            let path = object
                .get("relativePath")
                .and_then(serde_json::Value::as_str)?;
            Some((path, object))
        });
    let paths = objects
        .clone()
        .map(|(path, _)| path)
        .collect::<std::collections::BTreeSet<_>>();
    for (path, object) in objects {
        let identity = ExternalDocument {
            document_id: object
                .get("lineage")
                .and_then(serde_json::Value::as_str)
                .and_then(NonBlankString::new),
            version: object
                .get("about")
                .and_then(serde_json::Value::as_str)
                .and_then(NonBlankString::new),
            ..ExternalDocument::default()
        };
        let previous = identities.entry(path.to_owned()).or_default();
        for (field, stored, incoming) in [
            ("lineage", &mut previous.document_id, identity.document_id),
            ("about", &mut previous.version, identity.version),
        ] {
            merge_identity_field(
                path,
                &paths,
                field,
                stored,
                incoming,
                &mut conflicts,
                losses,
            );
        }
    }
    Ok(identities)
}

fn merge_identity_field(
    path: &str,
    paths: &std::collections::BTreeSet<&str>,
    field: &str,
    stored: &mut Option<cadmpeg_core::text::NonBlankString>,
    incoming: Option<cadmpeg_core::text::NonBlankString>,
    conflicts: &mut std::collections::BTreeSet<(String, String)>,
    losses: &mut Vec<LossNote>,
) {
    let key = (path.to_owned(), field.to_owned());
    if conflicts.contains(&key) {
        return;
    }
    if let Err((previous, value)) = crate::xref::merge_identity_value(stored, incoming) {
        let name = message_name(path, paths.iter().copied());
        losses.push(F3dLossCode::XrefArchiveIdentityDisagrees.note(format!(
            "{name}: conflicting {field} identities {previous:?} and {value:?}; the member supplies its own {field}"
        )));
        *stored = None;
        conflicts.insert(key);
    }
}

pub(super) fn estimate_working_bytes(stored_size: Option<u64>, fallback: u64) -> u64 {
    stored_size
        .and_then(|size| size.checked_mul(8))
        .unwrap_or(fallback)
}

pub(super) struct ArchiveSession {
    pub(super) members: BTreeMap<String, ClassifiedMember>,
    pub(super) layers: DialectLayers,
    pub(super) losses: Vec<LossNote>,
    lineage: std::sync::Arc<LineageMembers>,
    pub(super) given_up: Vec<GivenUpPart>,
    pub(super) history_pool: std::sync::Arc<crate::archive_pool::HistoryArchivePool>,
}

#[derive(Default)]
pub(super) struct MemberMetadata {
    pub(super) references: Vec<String>,
    pub(super) placement_only: bool,
    pub(super) error: Option<String>,
}

pub(super) enum ClassifiedMember {
    Scanned {
        asset: Option<String>,
        checkpoint: Box<DecodeCheckpoint>,
        working_bytes: Option<u64>,
        metadata: Option<Box<MemberMetadata>>,
    },
    Unreadable(String),
}

impl ArchiveSession {
    /// The Design assets of the documents in the archive, in lowercase, or
    /// `None` where the asset of a document is not known.
    pub(super) fn held_assets(&self) -> Option<BTreeSet<String>> {
        self.members
            .values()
            .map(|member| match member {
                ClassifiedMember::Scanned { asset, .. } => {
                    asset.as_deref().map(str::to_ascii_lowercase)
                }
                ClassifiedMember::Unreadable(_) => None,
            })
            .collect()
    }

    pub(super) fn member_checkpoint(&self, path: &str) -> Result<&DecodeCheckpoint, CodecError> {
        match self.members.get(path) {
            Some(ClassifiedMember::Scanned { checkpoint, .. }) => Ok(checkpoint.as_ref()),
            Some(ClassifiedMember::Unreadable(message)) => Err(CodecError::malformed(
                format_args!("f3z document member {path} could not be scanned: {message}"),
            )),
            None => Err(CodecError::malformed(format_args!(
                "f3z document member {path} is not present in the archive"
            ))),
        }
    }

    pub(super) fn with_member_scan<T>(
        &self,
        outer: &ContainerScan<'_>,
        path: &str,
        work: impl FnOnce(&ContainerScan<'_>) -> Result<T, CodecError>,
    ) -> Result<T, CodecError> {
        let member_bytes: std::sync::Arc<[u8]> = {
            let arena = DecodeArena::new();
            let root = outer.member_view(&arena, path)?;
            std::sync::Arc::from(root.window())
        };
        let scan_arena = DecodeArena::new();
        let root = cadmpeg_core::decode::View::over_retained(&member_bytes);
        let local = self.member_checkpoint(path)?.resume(&scan_arena);
        local.take_trace();
        let mut scan = crate::container::scan_with(
            &local,
            root,
            crate::container::ScanOptions {
                member_path: Some(path),
                pool: Some(std::sync::Arc::clone(&self.history_pool)),
                ..crate::container::ScanOptions::new(
                    crate::container::ScanScope::Full,
                    cadmpeg_core::parallelism(),
                )
            },
        )?;
        scan.set_source_image_arc(std::sync::Arc::clone(&member_bytes));
        scan.set_lineage_members(self.lineage.clone());
        work(&scan)
    }

    pub(super) fn with_member_history_scan<T>(
        &self,
        outer: &ContainerScan<'_>,
        path: &str,
        workers: usize,
        work: impl FnOnce(&ContainerScan<'_>) -> Result<T, CodecError>,
    ) -> Result<T, CodecError> {
        let arena = DecodeArena::new();
        let expand_arena = DecodeArena::new();
        let root = outer.member_view(&arena, path)?;
        let local = self.member_checkpoint(path)?.resume(&arena);
        local.take_trace();
        let mut scan = crate::container::scan_with(
            &local,
            root,
            crate::container::ScanOptions {
                member_path: Some(path),
                expand_arena: Some(&expand_arena),
                pool: Some(std::sync::Arc::clone(&self.history_pool)),
                reuse_pooled_raw: true,
                ..crate::container::ScanOptions::new(
                    crate::container::ScanScope::HistoryBreps,
                    workers,
                )
            },
        )?;
        scan.set_lineage_members(self.lineage.clone());
        work(&scan)
    }

    pub(super) fn with_charged_member_history_scan<T>(
        &self,
        ctx: &DecodeContext<'_>,
        outer: &ContainerScan<'_>,
        path: &str,
        workers: usize,
        work: impl FnOnce(&DecodeContext<'_>, &ContainerScan<'_>) -> Result<T, CodecError>,
    ) -> Result<T, CodecError> {
        self.member_checkpoint(path)?;
        let arena = DecodeArena::new();
        let expand_arena = DecodeArena::new();
        ctx.with_arena(&arena, |local| {
            let root = outer.open_member(local, path)?;
            let scan = crate::container::scan_with(
                local,
                root,
                crate::container::ScanOptions {
                    member_path: Some(path),
                    expand_arena: Some(&expand_arena),
                    pool: Some(std::sync::Arc::clone(&self.history_pool)),
                    reuse_pooled_raw: false,
                    ..crate::container::ScanOptions::new(
                        crate::container::ScanScope::HistoryBreps,
                        workers,
                    )
                },
            )?;
            work(local, &scan)
        })
    }
}

pub(super) fn model_root(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
) -> Result<(String, Option<String>), CodecError> {
    let manifest_bytes = scan.entry_bytes(MANIFEST_ENTRY)?;

    let text = std::str::from_utf8(manifest_bytes).map_err(|error| {
        CodecError::malformed(format_args!("{MANIFEST_ENTRY} is not valid JSON: {error}"))
    })?;
    let manifest: ManifestJson =
        ctx.parse_json(text, "parse F3Z manifest JSON")
            .map_err(|error| {
                let CodecError::Malformed(error) = error else {
                    return error;
                };
                CodecError::malformed(format_args!("{MANIFEST_ENTRY} is not valid JSON: {error}"))
            })?;
    model_root_member(ctx, scan, &manifest.root)
}

fn member_metadata(
    checkpoint: &DecodeCheckpoint,
    arena: &DecodeArena,
    member_scan: &ContainerScan<'_>,
) -> MemberMetadata {
    let metadata_ctx = checkpoint.resume(arena);
    metadata_ctx.take_trace();
    let mut metadata = MemberMetadata::default();
    let result = (|| {
        let Some(table) = crate::xref::decode(&metadata_ctx, member_scan, &mut Vec::new())
            .map_err(|failure| failure.error)?
        else {
            return Ok(false);
        };
        metadata.references.extend(
            table
                .references
                .iter()
                .map(|reference| reference.relative_path.as_str().to_owned()),
        );
        let selection = crate::design::decode::body::design_model_selection(member_scan)?;
        let kind = crate::xref::document_kind(
            &metadata_ctx,
            member_scan,
            Some(&table),
            selection.explicitly_empty,
        )?;
        Ok::<_, CodecError>(kind == crate::xref::DocumentKind::Assembly)
    })();
    match result {
        Ok(placement_only) => metadata.placement_only = placement_only,
        Err(error) => metadata.error = Some(error.to_string()),
    }
    metadata
}

type ClassifiedOutput = (
    DialectLayers,
    Vec<LossNote>,
    Option<u64>,
    Option<Box<MemberMetadata>>,
    Option<String>,
);

pub(super) fn is_session_fatal(error: &CodecError) -> bool {
    matches!(
        error,
        CodecError::Io(_)
            | CodecError::ResourceLimit(cadmpeg_core::decode::ResourceLimit {
                scope: cadmpeg_core::decode::LimitScope::Session,
                ..
            })
    )
}

pub(super) fn classify_members<'a>(
    ctx: &DecodeContext<'a>,
    scan: &ContainerScan<'a>,
    identities: &BTreeMap<String, cadmpeg_ir::ExternalDocument>,
    with_metadata: bool,
) -> Result<ArchiveSession, CodecError> {
    let lineage = std::sync::Arc::new(LineageMembers::new(
        identities,
        scan.entries.iter().map(|entry| entry.name.as_str()),
        |path| crate::container::is_f3d_name(path) && scan.lists_entry(path),
    ));
    let mut members = BTreeMap::new();
    let primary = scan.kind.dialect().clone();
    let mut layers = DialectLayers::of(primary);
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let member_paths: Vec<&str> = scan
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .filter(|name| crate::container::is_f3d_name(name))
        .collect();
    let stored_sizes: BTreeMap<&str, u64> = scan
        .entries
        .iter()
        .filter_map(|entry| Some((entry.name.as_str(), entry.storage.stored_size()?)))
        .collect();
    let classify_one = |run_ctx: &DecodeContext<'_>, member_path: &str| {
        let mut opened = false;
        let result = crate::f3z_observer::classifying(member_path, |timing| {
            let local_checkpoint = run_ctx.checkpoint();
            let arena = DecodeArena::new();
            let classified = run_ctx.run_part(|| {
                let root = crate::f3z_observer::timed(&mut timing.nested_scan, || {
                    if scan.has_entry(member_path) {
                        scan.member_view(&arena, member_path)
                    } else {
                        Err(CodecError::malformed(format_args!(
                            "f3z document member {member_path} is not readable"
                        )))
                    }
                });
                root.and_then(|view| {
                    opened = true;
                    run_ctx.with_arena(&arena, |local| {
                        let mut member_scan =
                            crate::f3z_observer::timed(&mut timing.nested_scan, || {
                                crate::container::scan_with(
                                    local,
                                    view,
                                    crate::container::ScanOptions {
                                        member_path: Some(member_path),
                                        ..crate::container::ScanOptions::new(
                                            crate::container::ScanScope::Metadata,
                                            1,
                                        )
                                    },
                                )
                            })?;
                        member_scan.set_lineage_members(lineage.clone());
                        let (layers, losses) =
                            crate::f3z_observer::timed(&mut timing.layers, || {
                                crate::report::classify_layers(&member_scan)
                            });
                        let metadata = with_metadata.then(|| {
                            crate::f3z_observer::timed(&mut timing.metadata, || {
                                Box::new(member_metadata(&local_checkpoint, &arena, &member_scan))
                            })
                        });
                        Ok((
                            layers,
                            losses,
                            member_scan.declared_working_bytes(),
                            metadata,
                            member_scan.design_asset_guid().map(str::to_owned),
                        ))
                    })
                })
            });
            classified.and_then(|inner| inner)
        });
        (opened, result)
    };
    let mut commit_one = |member_path: &str,
                          checkpoint: DecodeCheckpoint,
                          opened: bool,
                          classified: Result<ClassifiedOutput, CodecError>|
     -> Result<(), CodecError> {
        let classified = match classified {
            Ok(classified) => classified,
            Err(error) if is_session_fatal(&error) => return Err(error),
            Err(error) => {
                let message = format!("{error}");
                let why = format!(
                    "xref {member_path:?}: member could not be scanned as an F3D document ({message})"
                );
                let mut given = !scan.has_entry(member_path);
                if opened {
                    let cause = cadmpeg_ir::unknown::part::Cause::Unreadable.of(&error);
                    if let Some(part) =
                        scan.give_up_entry(ctx, member_path, cause, cause.error(&why))?
                    {
                        given = true;
                        let held = |kept: &GivenUpPart| kept.id() == part.id();
                        if !given_up.iter().any(held) && !scan.given_up.iter().any(held) {
                            losses.push(part.loss());
                            given_up.push(part);
                        }
                    }
                }
                if !given {
                    losses.push(
                        F3dLossCode::XrefMemberUndecoded
                            .note(format!("{why}; its source bytes remain retained")),
                    );
                }
                members.insert(
                    member_path.to_owned(),
                    ClassifiedMember::Unreadable(message),
                );
                return Ok(());
            }
        };
        let (member_layers, mut member_losses, working_bytes, metadata, asset) = classified;
        if let Some(metadata) = &metadata {
            let facts =
                u64_from_index(metadata.references.len().checked_add(1).ok_or_else(|| {
                    CodecError::malformed("F3Z member metadata reference count overflow")
                })?);
            ctx.charge_entities(facts, "cache F3Z member metadata")?;
        }
        for loss in &mut member_losses {
            loss.message = format!("archive member {member_path:?}: {}", loss.message);
        }
        losses.append(&mut member_losses);
        losses.extend(merge_member_layers(
            &mut layers,
            &member_layers,
            member_path,
        ));
        members.insert(
            member_path.to_owned(),
            ClassifiedMember::Scanned {
                asset,
                checkpoint: Box::new(checkpoint),
                working_bytes,
                metadata,
            },
        );
        Ok(())
    };
    let workers = cadmpeg_core::parallelism().min(8);
    #[cfg(test)]
    let allow_parallel = !crate::test_support::scan_counts::active();
    #[cfg(not(test))]
    let allow_parallel = true;
    let mut done = 0_usize;
    if workers > 1 && member_paths.len() > 1 && !crate::f3z_observer::installed() && allow_parallel
    {
        const CLASSIFY_INFLIGHT_WEIGHT: u64 = 128 << 20;
        let forks = ctx.fork_each_with(
            cadmpeg_core::decode::ForkOptions {
                workers,
                max_inflight_weight: Some(CLASSIFY_INFLIGHT_WEIGHT),
            },
            &member_paths,
            |&path| estimate_working_bytes(stored_sizes.get(path).copied(), 1 << 20),
            |local, &member_path| {
                let (opened, result) = classify_one(local, member_path);
                if local.resource_refusal().is_some()
                    || matches!(&result, Err(error) if is_session_fatal(error))
                {
                    return None;
                }
                Some((opened, result))
            },
        );
        for (member_path, fork) in member_paths.iter().zip(forks) {
            let checkpoint = ctx.checkpoint();
            if !ctx.commit_fork(&fork) {
                break;
            }
            let (opened, result) = fork.value;
            commit_one(member_path, checkpoint, opened, result)?;
            done = done
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("F3Z classified member index overflow"))?;
        }
    }
    for &member_path in &member_paths[done..] {
        let checkpoint = ctx.checkpoint();
        let (opened, result) = classify_one(ctx, member_path);
        commit_one(member_path, checkpoint, opened, result)?;
    }
    losses.extend(crate::dialect::dialect_losses(&layers));
    crate::report::header_losses(scan, &mut losses)?;
    Ok(ArchiveSession {
        members,
        layers,
        losses,
        lineage,
        given_up,
        history_pool: std::sync::Arc::clone(scan.history_pool()),
    })
}

pub(super) fn merge_member_layers(
    target: &mut DialectLayers,
    member: &DialectLayers,
    member_path: &str,
) -> Vec<LossNote> {
    let mut losses = Vec::new();
    for matched in member.iter() {
        let instance = match matched.instance() {
            Some(nested) => format!("{member_path}/{nested}"),
            None => member_path.to_owned(),
        };
        let matched = matched
            .clone()
            .with_declared_entry(
                cadmpeg_core::nonblank_const!(crate::dialect::DECLARED_ARCHIVE_MEMBER),
                member_path,
            )
            .with_instance(instance);
        if let Err(duplicate) = target.insert(matched) {
            losses.push(
                F3dLossCode::DialectLayerCollision
                    .note(duplicate.omission(format_args!("archive member {member_path:?}"))),
            );
        }
    }
    losses
}

fn model_root_member(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    archive_root: &str,
) -> Result<(String, Option<String>), CodecError> {
    if crate::container::is_f3d_name(archive_root) {
        return Ok((archive_root.to_owned(), None));
    }

    let description_bytes = scan.entry_bytes(DESIGN_DESCRIPTION_ENTRY)?;

    let text = std::str::from_utf8(description_bytes).map_err(|error| {
        CodecError::malformed(format_args!(
            "{DESIGN_DESCRIPTION_ENTRY} is not valid JSON: {error}"
        ))
    })?;
    let description: DesignDescriptionJson = ctx
        .parse_json(text, "match F3Z derived model reference")
        .map_err(|error| {
            let CodecError::Malformed(error) = error else {
                return error;
            };
            CodecError::malformed(format_args!(
                "{DESIGN_DESCRIPTION_ENTRY} is not valid JSON: {error}"
            ))
        })?;
    let mut candidates = Vec::new();
    for graph in description.design_description.design_graphs {
        let mut root = None;
        for object in &graph.design_objects {
            let mut is_root = false;
            for id in &graph.root_ids {
                if *id == object.id {
                    is_root = true;
                    break;
                }
            }
            if is_root && object.relative_path == archive_root {
                root = Some(object);
                break;
            }
        }
        let Some(root) = root else {
            continue;
        };
        for object in &graph.design_objects {
            if !object.content_type.eq_ignore_ascii_case("f3d")
                || !crate::container::is_f3d_name(&object.relative_path)
                || !scan.has_entry(&object.relative_path)
            {
                continue;
            }
            let mut derived = false;
            for reference in root
                .references
                .iter()
                .filter(|reference| reference.reference_type == "DERIVED")
            {
                for id in &reference.ids {
                    if *id == object.id {
                        derived = true;
                        break;
                    }
                }
                if derived {
                    break;
                }
            }
            if derived {
                candidates.push(object.relative_path.clone());
            }
        }
    }
    candidates.sort_by(Ord::cmp);
    candidates.dedup();
    match candidates.as_slice() {
        [model_root] => Ok((
            model_root.to_owned(),
            Some(archive_root.to_owned()),
        )),
        _ => Err(CodecError::malformed(format_args!(
            "f3z root member {archive_root} is not an f3d document and has {} unambiguous derived f3d model members",
            candidates.len()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::merge_identity_field;
    use cadmpeg_core::text::NonBlankString;

    #[test]
    fn manifest_extensions_preserve_depth_refusal() {
        let bytes = crate::test_support::assembly_fixture::f3z_archive(
            r#"model.f3d","extension":[[[0]]],"spare":"unused"#,
            &[("model.f3d", b"model")],
        );
        crate::test_support::with_decode_context(|scan_ctx| {
            let root = cadmpeg_core::decode::View::over_retained(&bytes);
            let scan = crate::container::scan(scan_ctx, root).unwrap();
            let mut policy = cadmpeg_core::decode::DecodePolicy::service();
            policy.limits.max_recursion_depth = 1;
            crate::test_support::with_decode_policy(&policy, |ctx| {
                let error = super::model_root(ctx, &scan).unwrap_err();
                let cadmpeg_core::CodecError::ResourceLimit(limit) = error else {
                    panic!("manifest scan must refuse");
                };
                assert_eq!(
                    limit.dimension,
                    cadmpeg_core::decode::ResourceDimension::RecursionDepth
                );
                assert_eq!(limit.operation, "parse F3Z manifest JSON");
                assert_eq!(Some(limit), ctx.resource_refusal());
            });
        });
    }

    #[test]
    fn f3z_document_identity_conflict_defers_to_member() {
        let mut stored = NonBlankString::new("urn:lineage:first");
        let mut conflicts = std::collections::BTreeSet::new();
        let mut losses = Vec::new();
        for value in ["urn:lineage:second", "urn:lineage:first"] {
            merge_identity_field(
                "target.f3d",
                &std::collections::BTreeSet::new(),
                "lineage",
                &mut stored,
                NonBlankString::new(value),
                &mut conflicts,
                &mut losses,
            );
            assert!(stored.is_none());
        }
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code.local_code(),
            "xref.archive-identity-disagrees"
        );
        assert!(losses[0].message.contains("target.f3d"));
    }
}
