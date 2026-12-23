// SPDX-License-Identifier: Apache-2.0
//! F3Z manifest resolution and archive-member dialect classification.

use std::collections::BTreeMap;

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
) -> Result<BTreeMap<String, cadmpeg_ir::products::ExternalDocument>, CodecError> {
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::products::ExternalDocument;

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
    match (stored.as_ref(), incoming) {
        (Some(previous), Some(value)) if previous != &value => {
            let name = message_name(path, paths.iter().copied());
            losses.push(F3dLossCode::XrefArchiveIdentityDisagrees.note(format!(
                "{name}: conflicting {field} identities {previous:?} and {value:?}; the member supplies its own {field}"
            )));
            *stored = None;
            conflicts.insert(key);
        }
        (None, value) => *stored = value,
        _ => {}
    }
}

/// Retains member classification and the checkpoints used to reopen each scan.
pub(super) struct ArchiveSession {
    pub(super) members: BTreeMap<String, ClassifiedMember>,
    pub(super) layers: DialectLayers,
    pub(super) losses: Vec<LossNote>,
    /// Members by document identity, for references without a redirection table.
    lineage: std::sync::Arc<LineageMembers>,
    /// Members that opened and then failed to scan, given up as archive
    /// entries. `losses` already holds each part's loss.
    pub(super) given_up: Vec<GivenUpPart>,
}

/// Facts read from a member's container scan during classification.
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
        let arena = DecodeArena::new();
        let root = outer.member_view(&arena, path)?;
        let local = self.member_checkpoint(path)?.resume(&arena);
        local.take_trace();
        let mut scan = crate::container::scan_member(&local, root, path)?;
        scan.set_lineage_members(self.lineage.clone());
        work(&scan)
    }

    /// Runs `work` on a history-BREP scan of member `path`, skipping unrelated
    /// payloads and redundant BREP hashes.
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
        let mut scan = crate::container::scan_member_history_breps(
            &local,
            &expand_arena,
            root,
            path,
            workers,
        )?;
        scan.set_lineage_members(self.lineage.clone());
        work(&scan)
    }

    /// Runs `work` on a new scan of member `path`, with the expansion and
    /// the scan charged to `ctx`. `work` reads the context that it receives.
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
            let scan = crate::container::scan_member_history_breps(
                local,
                &expand_arena,
                root,
                path,
                workers,
            )?;
            work(local, &scan)
        })
    }
}

/// Resolves the archive manifest to the F3D member that owns the model.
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

/// Reads the member list facts from one nested scan.
/// The work runs on a private context, so its charges stay out of the session.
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
        crate::xref::is_assembly(
            &metadata_ctx,
            member_scan,
            Some(&table),
            selection.explicitly_empty,
        )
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

/// Classifies all F3D members and attaches each nested layer to its archive path.
///
/// `identities` are the archive's document identities by member path; a member
/// reference without a redirection table resolves through them.
///
/// Each member is inflated and scanned once. With `with_metadata`, the same
/// scan also yields the member references and placement role for the member
/// list; the session keeps those owned facts and drops the scan.
pub(super) fn classify_members<'a>(
    ctx: &DecodeContext<'a>,
    scan: &ContainerScan<'a>,
    identities: &BTreeMap<String, cadmpeg_ir::products::ExternalDocument>,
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
            let classified = {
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
                                crate::container::scan_member_metadata(local, view, member_path)
                            })?;
                        member_scan.set_lineage_members(lineage.clone());
                        crate::f3z_observer::timed(&mut timing.layers, || {
                            crate::report::classify_layers(&member_scan)
                        })
                        .map(|(layers, losses)| {
                            let metadata = with_metadata.then(|| {
                                crate::f3z_observer::timed(&mut timing.metadata, || {
                                    Box::new(member_metadata(
                                        &local_checkpoint,
                                        &arena,
                                        &member_scan,
                                    ))
                                })
                            });
                            (
                                layers,
                                losses,
                                member_scan.declared_working_bytes(),
                                metadata,
                                member_scan.design_asset_guid().map(str::to_owned),
                            )
                        })
                    })
                })
            };
            classified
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
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => {
                let message = format!("{error}");
                let why = format!(
                    "xref {member_path}: member could not be scanned as an F3D document ({message})"
                );
                // The scan gave up an entry that it did not open.
                let mut given = !scan.has_entry(member_path);
                if opened {
                    let cause = cadmpeg_ir::unknown::part::Cause::Unreadable.of(&error);
                    if let Some(part) = scan.give_up_entry(
                        ctx,
                        member_path,
                        cause,
                        if crate::design::decode::record::is_fatal(&error) {
                            error
                        } else {
                            crate::loss::give_up_error(cause, &why)
                        },
                    )? {
                        given = true;
                        let held = |kept: &GivenUpPart| kept.id() == part.id();
                        // Two directory entries can name one stored span.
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
            let facts = u64_from_index(metadata.references.len() + 1);
            ctx.charge_entities(facts, "cache F3Z member metadata")?;
        }
        for loss in &mut member_losses {
            loss.message = format!("archive member {member_path}: {}", loss.message);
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
    let mut done = 0;
    if workers > 1 && member_paths.len() > 1 && !crate::f3z_observer::installed() && allow_parallel
    {
        const CLASSIFY_INFLIGHT_WEIGHT: u64 = 128 << 20;
        let forks = ctx.fork_each_with(
            cadmpeg_core::decode::ForkOptions {
                workers,
                max_inflight_weight: Some(CLASSIFY_INFLIGHT_WEIGHT),
            },
            &member_paths,
            |&path| {
                stored_sizes
                    .get(path)
                    .copied()
                    .and_then(|size| size.checked_mul(8))
                    .unwrap_or(1 << 20)
            },
            |local, &member_path| {
                let (opened, result) = classify_one(local, member_path);
                if local.resource_refusal().is_some()
                    || matches!(result, Err(CodecError::ResourceLimit(_)))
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
            done += 1;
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
    })
}

/// Attaches one archive member's identity and nested layers to its archive path.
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
        if let Err(cadmpeg_core::dialect::DuplicateDialectLayer(rejected)) = target.insert(matched)
        {
            let format = rejected.format();
            let collision_instance = rejected.instance().unwrap_or("unidentified");
            super::push_loss(&mut losses, F3dLossCode::DialectLayerCollision, format_args!(
                    "archive member {member_path} produced a duplicate {format} dialect layer at instance {collision_instance}; the later layer was omitted"
                ));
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
    fn f3z_document_identity_blank_and_present_keep_present() {
        for reverse in [false, true] {
            let present = NonBlankString::new("urn:lineage:target");
            let mut stored = if reverse { present.clone() } else { None };
            let incoming = if reverse { None } else { present.clone() };
            let mut conflicts = std::collections::BTreeSet::new();
            let mut losses = Vec::new();
            merge_identity_field(
                "target.f3d",
                &std::collections::BTreeSet::new(),
                "lineage",
                &mut stored,
                incoming,
                &mut conflicts,
                &mut losses,
            );
            assert_eq!(stored, present);
            assert!(losses.is_empty());
        }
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
