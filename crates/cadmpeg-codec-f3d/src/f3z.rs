// SPDX-License-Identifier: Apache-2.0
//! Decode a multi-document `.f3z` archive
//! ([spec §1.5](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#15-multi-document-archives-f3z)).
//!
//! A `.f3z` holds one manifest-selected root and one member per document.
//! [`decode`] classifies every member, decodes the model root, and delegates
//! occurrence-scoped graph composition to [`merge`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_asm::history::ExecutionAuthority;
use cadmpeg_core::decode::{wave_ranges, ArenaClass, DecodeContext, DecodeDepth, Product};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

use crate::container::ContainerScan;
use crate::design::scope_histories::ScopeHistories;
use crate::loss::F3dLossCode;
use cadmpeg_ir::report::loss::LossNote;

mod archive;
mod derives;
mod member_keys;
pub(crate) mod merge;
pub(crate) use crate::native_ids;
mod session;

pub use session::{F3zDecodedMember, F3zMember, F3zMemberKind, F3zSession};

pub(crate) fn decode_input<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    root: cadmpeg_core::decode::View<'a>,
) -> Result<Decoded, CodecError> {
    decode_input_with(ctx, token, root, false)
}

pub(crate) fn decode_input_with<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    root: cadmpeg_core::decode::View<'a>,
    full_native: bool,
) -> Result<Decoded, CodecError> {
    let design = cadmpeg_core::decode::DecodeArena::new();
    let scan_arena = cadmpeg_core::decode::DecodeArena::new();
    let mut buffers = crate::container::ProjectionBuffers {
        design: &design,
        breps: std::collections::BTreeMap::default(),
        solved: std::collections::BTreeMap::new(),
    };
    let scan = crate::f3z_observer::phase(crate::f3z_observer::F3zPhase::Scan, || {
        ctx.with_arena(&scan_arena, |local| {
            crate::container::scan_for_projection(local, root, &mut buffers)
        })
    })?;
    if matches!(
        scan.kind,
        crate::container::F3dContainerKind::MultiDocument { .. }
    ) {
        return decode_with_compact(ctx, token, &scan, full_native);
    }
    let followed = derives::single::resolve(ctx, &scan)?;
    let prepared = crate::decode::start_standalone(ctx, token, &scan, &mut buffers, full_native)?;
    drop(scan);
    drop(buffers);
    drop(design);
    let mut decoded =
        crate::decode::finish_standalone(ctx, token, root.window(), prepared, full_native)?;
    link_derives(ctx, token, &followed, &mut decoded)?;
    drop(scan_arena);
    Ok(decoded)
}

pub(crate) fn decode_scanned(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &ContainerScan<'_>,
) -> Result<Decoded, CodecError> {
    if matches!(
        scan.kind,
        crate::container::F3dContainerKind::MultiDocument { .. }
    ) {
        return decode_full(ctx, token, scan);
    }
    let followed = derives::single::resolve(ctx, scan)?;
    let mut decoded = crate::decode::decode_scanned_single(ctx, token, scan)?;
    link_derives(ctx, token, &followed, &mut decoded)?;
    Ok(decoded)
}

/// Links the derives of the single document `decoded` to the definitions of
/// their source documents. The two forms of a derive record give one document
/// at one version one definition.
fn link_derives(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    followed: &derives::Followed,
    decoded: &mut Decoded,
) -> Result<(), CodecError> {
    derives::single::apply(ctx, token, followed, decoded)?;
    let removed = crate::design_v11::derived_context::unite(
        &mut decoded.ir,
        false,
        &mut decoded.body.losses,
    )?;
    if !removed.is_empty() {
        let removed = removed
            .iter()
            .map(cadmpeg_ir::ids::ProductDefinitionId::as_str)
            .collect::<std::collections::BTreeSet<_>>();
        let annotations = &mut decoded.source_fidelity.annotations;
        annotations.retain_entities(|id| !removed.contains(id));
        decoded.ir.finalize();
    }
    Ok(())
}

fn push_loss(losses: &mut Vec<LossNote>, code: F3dLossCode, args: std::fmt::Arguments<'_>) {
    losses.push(code.note(args.to_string()));
}

pub(crate) fn inspect<'a>(
    ctx: &DecodeContext<'a>,
    scan: &ContainerScan<'a>,
) -> Result<ContainerSummary, CodecError> {
    let (model_root, _) = archive::model_root(ctx, scan)?;
    scan.has_entry(&model_root).then_some(()).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "f3z root member {model_root} is not present in the archive"
        ))
    })?;
    let classified =
        archive::classify_members(ctx, scan, &std::collections::BTreeMap::new(), false)?;
    let member_count = scan
        .entries
        .iter()
        .filter(|entry| crate::container::is_f3d_name(&entry.name))
        .count();
    let mut notes = Vec::new();
    notes.push(format!(
        "f3z archive: {member_count} document member(s); model root {model_root}"
    ));
    Ok(ContainerSummary::new(
        classified.layers,
        cadmpeg_ir::ContainerKind::Zip,
        scan.entries.clone(),
        classified.losses,
        notes,
    ))
}

#[cfg(test)]
pub(crate) fn decode<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    scan: &ContainerScan<'a>,
) -> Result<Decoded, CodecError> {
    decode_with_compact(ctx, token, scan, false)
}

pub(crate) fn decode_full<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    scan: &ContainerScan<'a>,
) -> Result<Decoded, CodecError> {
    decode_with_compact(ctx, token, scan, true)
}

fn decode_with_compact<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    scan: &ContainerScan<'a>,
    full_native: bool,
) -> Result<Decoded, CodecError> {
    let mut session = F3zSession::open_scanned(ctx, token, scan.fork())?;
    session.full_native = full_native;
    let mut members = if ctx.container_only() {
        std::collections::BTreeMap::new()
    } else {
        session.decode_reachable_members()
    };
    compose(ctx, &session, &mut members)
}

fn compose(
    ctx: &DecodeContext<'_>,
    session: &F3zSession<'_>,
    members: &mut std::collections::BTreeMap<String, F3zDecodedMember>,
) -> Result<Decoded, CodecError> {
    compose_with_workers(ctx, session, members, cadmpeg_core::parallelism())
}

#[cfg(test)]
static F3Z_MEMBER_RESERVATION_DENIALS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
static F3Z_LATER_MEMBER_EVICTIONS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
static F3Z_LIGHT_WAVES_LAUNCHED: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
fn reset_f3z_wave_counters() {
    use std::sync::atomic::Ordering::Relaxed;
    F3Z_MEMBER_RESERVATION_DENIALS.store(0, Relaxed);
    F3Z_LATER_MEMBER_EVICTIONS.store(0, Relaxed);
    F3Z_LIGHT_WAVES_LAUNCHED.store(0, Relaxed);
}

fn compose_with_workers(
    ctx: &DecodeContext<'_>,
    session: &F3zSession<'_>,
    members: &mut std::collections::BTreeMap<String, F3zDecodedMember>,
    workers: usize,
) -> Result<Decoded, CodecError> {
    let scan = &session.scan;
    let model_root = session.model_root.clone();
    let mut outer_losses = session.archive.losses.clone();
    let (
        Decoded {
            mut ir,
            body: mut report,
            source_fidelity: mut fidelity,
        },
        poses,
        mut scene_sources,
        joints,
        walk,
    ) = session.take_member(ctx, &model_root, members, false)?;
    let source = ir
        .source
        .take()
        .ok_or_else(|| CodecError::malformed("F3Z root has no source metadata"))?;
    inline_given_up_parts(ctx, &mut fidelity, &model_root)?;
    fidelity.decode_digest = Sha256Digest::digest(scan.source_image);
    let root_untyped = fidelity
        .remove_retained_record(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID)
        .map(|image| image.untyped().clone())
        .unwrap_or_default();
    fidelity.retain_unknown_records(
        "f3d",
        [crate::decode::preserve_source_image_with_ctx(
            ctx,
            scan.source_image,
            scan.source_image_arc.as_ref(),
        )],
    )?;
    let archive_untyped = if ctx.container_only() {
        [ArenaClass::Model, ArenaClass::Design].into()
    } else {
        root_untyped
    };
    if !archive_untyped.is_empty() {
        fidelity.mark_untyped(
            cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID,
            archive_untyped,
        )?;
    }
    crate::decode::commit_parts(
        ctx,
        scan.given_up
            .iter()
            .chain(&session.archive.given_up)
            .cloned(),
        &mut ir,
        &mut fidelity,
        &mut Vec::new(),
    )?;
    if let Some(drawing_root) = &session.omitted_drawing_root {
        push_loss(&mut report.losses, F3dLossCode::DrawingDocumentOmitted, format_args!(
            "drawing root {drawing_root} is omitted; decoded its unambiguous derived model {model_root}"
        ));
    }
    let member_count = scan
        .entries
        .iter()
        .filter(|entry| crate::container::is_f3d_name(&entry.name))
        .count();
    report.notes.push(format!(
        "f3z archive: {member_count} document member(s); root {model_root}"
    ));
    if ctx.container_only() {
        members.clear();
        report.losses.append(&mut outer_losses);
        return finalize_result(
            ctx,
            ir,
            source,
            report,
            fidelity,
            merge::Stated::default(),
            FinalizeReads {
                token: session.token,
                followed: &derives::Followed::default(),
                root: None,
                workers,
                compact: !session.full_native,
            },
        );
    }

    let mut followed = derives::resolve(ctx, session)?;
    let (merged, stated) = merge::merge_archive(
        ctx,
        session,
        members,
        (poses, &mut scene_sources, joints, &mut followed),
        &mut ir,
        &mut report,
        &mut fidelity,
    )?;
    if merged > 0 {
        inline_given_up_parts(ctx, &mut fidelity, "")?;
        fidelity.remove_retained_record(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID);
        report.notes.push(format!(
            "{merged} resolved external occurrence(s) retain shared member definitions, native records, and source bytes"
        ));
    }
    report.notes.push(format!(
        "merged {merged} external occurrence(s) from the f3z archive"
    ));
    crate::scene::bind(
        ctx,
        session.token,
        &mut ir,
        &scene_sources,
        &stated.instance_scopes,
        &mut report.losses,
    )?;
    report.losses.append(&mut outer_losses);
    finalize_result(
        ctx,
        ir,
        source,
        report,
        fidelity,
        stated,
        FinalizeReads {
            token: session.token,
            followed: &followed,
            root: Some((session, walk)),
            workers,
            compact: !session.full_native,
        },
    )
}

fn inline_given_up_parts(
    ctx: &DecodeContext<'_>,
    fidelity: &mut cadmpeg_ir::SourceFidelity,
    stream: &str,
) -> Result<(), CodecError> {
    let Some(image) = fidelity
        .retained_record(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID)
        .and_then(cadmpeg_ir::source_fidelity::RetainedSourceRecord::data)
    else {
        return Ok(());
    };
    let mut inlined = Vec::new();
    for (id, record) in fidelity.retained_records() {
        if record.data().is_some()
            || record.stream() != stream
            || !id.as_str().contains(":source:part#")
        {
            continue;
        }
        let bytes = usize::try_from(record.offset())
            .ok()
            .zip(usize::try_from(record.end_offset()).ok())
            .and_then(|(start, end)| image.get(start..end))
            .ok_or_else(|| CodecError::malformed("given-up F3D part escapes its source image"))?;
        ctx.retain_bytes(
            cadmpeg_core::decode::u64_from_index(bytes.len()),
            "given-up part source bytes",
        )?;
        let mut data = ctx.alloc_filled(bytes.len(), 0_u8, "given-up part source bytes")?;
        data.copy_from_slice(bytes);
        let retained = cadmpeg_ir::source_fidelity::RetainedSourceRecord::from_bytes(
            stream.to_owned(),
            record.offset(),
            cadmpeg_ir::source_fidelity::RetainedBytes::Inline { data: data.into() },
        )?
        .with_untyped(record.untyped().iter().copied());
        inlined.push((id.clone(), retained));
    }
    for (id, retained) in inlined {
        fidelity.remove_retained_record(id.as_str());
        fidelity.insert_retained_record(id, retained)?;
    }
    Ok(())
}

struct FinalizeReads<'a, 's> {
    token: NativeToken,
    followed: &'a derives::Followed,
    root: Option<(&'a F3zSession<'s>, session::RootWalk)>,
    workers: usize,
    compact: bool,
}

fn with_member_walk<R>(
    scan: &ContainerScan<'_>,
    (scope_histories, history_owners): (
        &ScopeHistories,
        &std::collections::HashMap<String, crate::design::components::HistoryPairOwner>,
    ),
    source_fidelity: &cadmpeg_ir::SourceFidelity,
    tails_index: &crate::design_v11::StateTailsIndex<'_>,
    (pool, path): (
        &std::sync::Arc<crate::archive_pool::HistoryArchivePool>,
        &str,
    ),
    run: impl FnOnce(&crate::design_v11::Walk<'_>, &crate::design_v11::states::Tails<'_>) -> R,
) -> R {
    let sources = scan.history_brep_sources();
    let empty_records = crate::design_v11::records::Records::default();
    let held = crate::design_v11::states::HistoryBreps::from_scan(scan, &sources, &empty_records);
    let walk = crate::design_v11::Walk {
        histories: crate::design_v11::states::HistorySource::Standalone(&held),
        scope_histories,
        history_owners,
        fidelity: source_fidelity,
    };
    let tails = tails_index.tails(|id| scope_histories.of(id));
    crate::archive_pool::with_active_pool(pool, path, || run(&walk, &tails))
}

fn finalize_result(
    ctx: &DecodeContext<'_>,
    mut ir: cadmpeg_ir::CadIr,
    source: cadmpeg_ir::SourceMeta,
    mut body: DecodeBody,
    mut source_fidelity: cadmpeg_ir::SourceFidelity,
    stated: merge::Stated,
    reads: FinalizeReads<'_, '_>,
) -> Result<Decoded, CodecError> {
    let FinalizeReads {
        token,
        followed,
        mut root,
        workers,
        compact,
    } = reads;
    let mut history_facts = root
        .as_mut()
        .map(|(_, walk)| std::mem::take(&mut walk.facts))
        .unwrap_or_default();
    let root = root.as_ref().map(|(session, walk)| (*session, walk));
    let merge::Stated {
        instance_scopes,
        mut histories,
        mut joints,
        linear_tolerances,
        replaced,
    } = stated;
    let members = member_keys::MemberKeys::new(&ir.model, &instance_scopes, &replaced);
    let mut scopes = match ir.native.own(token) {
        Some(namespace) => {
            cadmpeg_f3d_native::native::load_design_parameter_scopes(ctx, namespace)?
        }
        None => Vec::new(),
    };
    let crate::tree::Owned {
        losses,
        folded,
        renamed,
    } = crate::tree::own_once(
        ctx,
        token,
        &mut ir,
        &mut joints,
        &mut scopes,
        &instance_scopes,
    )?;
    body.losses.extend(losses);
    body.losses
        .extend(merge::charge_placement_bound_joints(&ir.model, &joints));
    body.losses
        .extend(crate::tree::state_root_definition(ctx, token, &mut ir)?);
    let renamed_occurrences = members.apply(
        ctx,
        token,
        &mut ir,
        &mut joints,
        &mut source_fidelity,
        &mut body.losses,
    )?;
    let linear_tolerances = linear_tolerances
        .into_iter()
        .map(|(prefix, tolerance)| (members.map_prefix(&prefix).unwrap_or(prefix), tolerance))
        .collect();
    let mut removed_occurrences =
        crate::design::decode::removed_occurrences::RemovalTargets::default();
    if let Some((_, walk)) = root {
        removed_occurrences.extend_mapped(&walk.removed_occurrences, |id| {
            let id = renamed.get(id).map_or(id, String::as_str);
            renamed_occurrences
                .get(id)
                .cloned()
                .or_else(|| members.map(id))
                .unwrap_or_else(|| id.to_owned())
        })?;
    }
    let mut member_scope_histories = root
        .map(|(_, walk)| walk.scope_histories.clone())
        .unwrap_or_default();
    let mut member_body_tails = Vec::new();
    for (prefix, (_, member)) in &mut histories {
        let Some(key) = prefix.strip_suffix('@') else {
            continue;
        };
        let map = |id: &str| {
            let scoped = merge::rescope(id, key).unwrap_or_else(|| id.to_owned());
            members.map(&scoped).unwrap_or(scoped)
        };
        removed_occurrences.extend_mapped(&member.removed_occurrences, |id| {
            let scoped = merge::rescope(id, key).unwrap_or_else(|| id.to_owned());
            let stated = renamed.get(&scoped).unwrap_or(&scoped);
            renamed_occurrences
                .get(stated)
                .cloned()
                .or_else(|| members.map(stated))
                .unwrap_or_else(|| stated.clone())
        })?;
        member_scope_histories = member_scope_histories.joined(member.scope_histories.mapped(map));
        history_facts.merge_mapped(std::mem::take(&mut member.facts), map);
        for tail in &mut member.body_tails {
            tail.tail_id = map(&tail.tail_id);
        }
        member_body_tails.extend_from_slice(&member.body_tails);
    }
    let depth = body.transfer.depth();
    let held_assets = root.and_then(|(session, _)| session.archive.held_assets());
    let mut project = |ctx: &DecodeContext<'_>, walk: Option<&crate::design_v11::Walk<'_>>| {
        cadmpeg_ir::changes::projection::project_layer(
            ctx,
            &cadmpeg_ir::codec_id!("f3d"),
            &mut ir,
            &mut body.losses,
            |ir, losses| {
                crate::design_v11::project(
                    ctx,
                    token,
                    ir,
                    depth,
                    &linear_tolerances,
                    crate::design_v11::Reads {
                        scope_joints: &joints,
                        document: None,
                        walk,
                        retain_member_scopes: true,
                        member_scope_histories: Some(&member_scope_histories),
                        held_assets: held_assets.as_ref(),
                        removed_occurrences: Some(&removed_occurrences),
                        history_facts: std::mem::take(&mut history_facts),
                        root_body_tails: root
                            .map_or(&[][..], |(_, walk)| walk.body_tails.as_slice()),
                        member_body_tails: &member_body_tails,
                        pre_compact: None,
                        pre_compact_annotations: None,
                    },
                    losses,
                )
            },
        )
    };
    let walked = root
        .filter(|_| depth == DecodeDepth::Design && ctx.wants(Product::StoredStates))
        .map(|(session, root)| {
            session.archive.with_charged_member_history_scan(
                ctx,
                &session.scan,
                &session.model_root,
                workers,
                |local, scan| {
                    let sources = scan.history_brep_sources();
                    let empty_records = crate::design_v11::records::Records::default();
                    let held = crate::design_v11::states::HistoryBreps::from_scan(
                        scan,
                        &sources,
                        &empty_records,
                    );
                    crate::archive_pool::with_active_pool(
                        &session.archive.history_pool,
                        &session.model_root,
                        || {
                            Ok(project(
                                local,
                                Some(&crate::design_v11::Walk {
                                    histories: crate::design_v11::states::HistorySource::Standalone(
                                        &held,
                                    ),
                                    scope_histories: &root.scope_histories,
                                    history_owners: &root.history_owners,
                                    fidelity: &source_fidelity,
                                }),
                            ))
                        },
                    )
                },
            )
        });
    let mut projected = match walked {
        Some(Ok(projection)) => projection?,
        Some(Err(error)) if error.is_fatal() => return Err(error),
        Some(Err(_)) | None => project(ctx, None)?,
    }
    .unwrap_or_default();
    let walks_states = ctx.wants(Product::StoredStates);
    if histories.values().any(|(_, member)| member.skipped_history) {
        projected.states_omitted = true;
        projected.modeling_history_omitted |= !ctx.wants(Product::ModelingHistory);
    }
    if let Some((session, _)) = root.filter(|_| walks_states) {
        struct CommittedMember {
            job_index: usize,
            ok: bool,
            head_consumed: std::collections::BTreeMap<(String, u64), cadmpeg_ir::ids::BodyId>,
            head_working: std::collections::BTreeSet<cadmpeg_ir::ids::BodyId>,
            restated: crate::design_v11::Restated,
            losses: Vec<cadmpeg_ir::report::loss::LossNote>,
            marks: Vec<crate::design_v11::exactness::Mark>,
        }
        struct MemberHistoryJob {
            path: String,
            scope_index: usize,
            scopes: ScopeHistories,
            owners: std::collections::HashMap<String, crate::design::components::HistoryPairOwner>,
            body_tails: Vec<crate::design::decode::body_reference_tails::TailBodyNodes>,
        }
        let records = match projected.loaded_records.take() {
            Some(loaded) => loaded,
            None => ir
                .native
                .own(token)
                .map(|namespace| crate::design_v11::records::Records::load(ctx, namespace))
                .transpose()?
                .unwrap_or_default(),
        };
        for (prefix, scope) in &projected.member_scopes {
            if !histories
                .keys()
                .any(|old| members.map_prefix(old).as_ref().unwrap_or(old) == prefix)
            {
                body.losses
                    .push(F3dLossCode::HistoryStatesUnread.note(format!(
                        "scope {}: its document has no history sources.",
                        scope.definition
                    )));
            }
        }
        let mut jobs = Vec::new();
        for (old_prefix, (path, member)) in histories {
            let prefix = members
                .map_prefix(&old_prefix)
                .unwrap_or(old_prefix.clone());
            let Some(key) = old_prefix.strip_suffix('@') else {
                continue;
            };
            let map = |id: &str| {
                let scoped = merge::rescope(id, key).unwrap_or_else(|| id.to_owned());
                members.map(&scoped).unwrap_or(scoped)
            };
            let body_tails = member.body_tails;
            let scopes = member.scope_histories.mapped(map);
            let owners = member
                .history_owners
                .iter()
                .map(|(id, owner)| {
                    let mut owner = owner.clone();
                    owner.peers = owner
                        .peers
                        .iter()
                        .map(|id| {
                            cadmpeg_ir::ids::BodyId::mint(map(id.as_str()))
                                .map_err(CodecError::malformed)
                        })
                        .collect::<Result<_, _>>()?;
                    owner.definition = owner
                        .definition
                        .map(|id| {
                            let id = merge::rescope(id.as_str(), key)
                                .unwrap_or_else(|| id.as_str().to_owned());
                            let id = folded.get(&id).unwrap_or(&id);
                            cadmpeg_ir::ids::ProductDefinitionId::mint(
                                members.map(id).unwrap_or_else(|| id.clone()),
                            )
                            .map_err(CodecError::malformed)
                        })
                        .transpose()?;
                    owner.root_component = owner
                        .root_component
                        .map(|id| {
                            cadmpeg_ir::ids::ProductDefinitionId::mint(map(id.as_str()))
                                .map_err(CodecError::malformed)
                        })
                        .transpose()?;
                    owner.container_owner = owner
                        .container_owner
                        .map(|id| {
                            cadmpeg_ir::ids::ProductDefinitionId::mint(map(id.as_str()))
                                .map_err(CodecError::malformed)
                        })
                        .transpose()?;
                    Ok((map(id), owner))
                })
                .collect::<Result<std::collections::HashMap<_, _>, CodecError>>()?;
            for (scope_index, (scope_prefix, _)) in projected.member_scopes.iter().enumerate() {
                if scope_prefix == &prefix {
                    jobs.push(MemberHistoryJob {
                        path: path.clone(),
                        scope_index,
                        scopes: scopes.clone(),
                        owners: owners.clone(),
                        body_tails: body_tails.clone(),
                    });
                }
            }
        }
        let owning: Vec<bool> = jobs
            .iter()
            .map(|job| {
                let (_, scope) = &projected.member_scopes[job.scope_index];
                crate::design_v11::states::owns_states(&records, &job.scopes, scope)
            })
            .collect();
        let shared_ids = crate::design_v11::states::SharedDocumentIds::new(session.token);
        let tails_index = crate::design_v11::StateTailsIndex::new(&records);
        let run_job = |run_ctx: &DecodeContext<'_>,
                       ir_ref: &cadmpeg_ir::CadIr,
                       job_index: usize,
                       inner_workers: usize,
                       authority: ExecutionAuthority|
         -> Result<crate::design_v11::states::MemberOutcome, CodecError> {
            let job = &jobs[job_index];
            let (_, scope) = &projected.member_scopes[job.scope_index];
            session.archive.with_member_history_scan(
                &session.scan,
                &job.path,
                inner_workers,
                |scan| {
                    with_member_walk(
                        scan,
                        (&job.scopes, &job.owners),
                        &source_fidelity,
                        &tails_index,
                        (&session.archive.history_pool, &job.path),
                        |walk, tails| {
                            crate::design_v11::states::prepare_pending_projection(
                                run_ctx,
                                ir_ref,
                                &records,
                                walk,
                                (scope, tails),
                                (inner_workers, &shared_ids),
                                crate::design_v11::states::PendingOptions {
                                    authority,
                                    scan_mode:
                                        crate::design_v11::states::MemberScanMode::MemberHistoryScan,
                                    member_path: Some(job.path.clone()),
                                    memo_enabled: owning[job_index],
                                    ledger: session.archive.history_pool.ledger().clone(),
                                },
                            )
                        },
                    )
                },
            )
        };
        let replay_spilled_member =
            |ir_ref: &cadmpeg_ir::CadIr,
             job: &MemberHistoryJob,
             scope: &crate::design_v11::states::Scope,
             receipt: &crate::design_v11::states::ReplayReceipt,
             scope_index: &mut Option<
                std::sync::Arc<crate::design_v11::states::ScopeCurrentIndex>,
            >|
             -> Result<crate::design_v11::states::PreparedScope, CodecError> {
                let run_with_scan = |scan: &ContainerScan<'_>| {
                    with_member_walk(
                        scan,
                        (&job.scopes, &job.owners),
                        &source_fidelity,
                        &tails_index,
                        (&session.archive.history_pool, &job.path),
                        |walk, tails| {
                            crate::design_v11::states::replay_spilled_pass1(
                                receipt,
                                ir_ref,
                                &records,
                                walk,
                                (scope, tails),
                                (workers, &shared_ids),
                                scope_index,
                            )
                        },
                    )
                };
                match receipt.scan_mode {
                    crate::design_v11::states::MemberScanMode::MemberHistoryScan => session
                        .archive
                        .with_member_history_scan(&session.scan, &job.path, workers, run_with_scan),
                    crate::design_v11::states::MemberScanMode::Standalone => session
                        .archive
                        .with_member_scan(&session.scan, &job.path, run_with_scan),
                }
            };
        let mut owed = crate::design_v11::states::attach_bound(&projected.carried);
        let mut pending_picks: Vec<CommittedMember> = Vec::with_capacity(jobs.len());
        let mut commit_one = |ir_mut: &mut cadmpeg_ir::CadIr,
                              job_index: usize,
                              result: Result<crate::design_v11::states::PreparedScope, String>|
         -> Result<(), CodecError> {
            let job = &jobs[job_index];
            let (_, scope) = &projected.member_scopes[job.scope_index];
            let mut job_losses = Vec::new();
            match result {
                Ok(prepared) => {
                    let projection = crate::design_v11::states::commit_projection(
                        ctx,
                        ir_mut,
                        scope,
                        prepared,
                        &mut job_losses,
                    )?;
                    projected.carried.extend(projection.carried);
                    projected.line_endpoints = projected
                        .line_endpoints
                        .checked_add(projection.projected_ends)
                        .ok_or_else(|| {
                            CodecError::malformed("F3Z projected line endpoint count overflow")
                        })?;
                    projected.stated_outputs.extend(projection.stated_outputs);
                    pending_picks.push(CommittedMember {
                        job_index,
                        ok: true,
                        head_consumed: projection.head_consumed,
                        head_working: projection.head_working,
                        restated: projection.restated,
                        losses: job_losses,
                        marks: projection.marks,
                    });
                }
                Err(error) => {
                    job_losses.push(F3dLossCode::HistoryStatesUnread.note(format!(
                        "scope {}: its stored states are not read: {error}",
                        scope.definition
                    )));
                    pending_picks.push(CommittedMember {
                        job_index,
                        ok: false,
                        head_consumed: std::collections::BTreeMap::new(),
                        head_working: std::collections::BTreeSet::new(),
                        restated: crate::design_v11::Restated::default(),
                        losses: job_losses,
                        marks: Vec::new(),
                    });
                }
            }
            Ok(())
        };
        let mut held: Vec<(usize, crate::design_v11::states::PendingScope)> = Vec::new();
        let mut settle = |ir_mut: &mut cadmpeg_ir::CadIr,
                          held_mut: &mut Vec<(usize, crate::design_v11::states::PendingScope)>,
                          job_index: usize,
                          result: Result<crate::design_v11::states::PendingScope, String>|
         -> Result<(), CodecError> {
            match result {
                Ok(pending) => {
                    owed = owed
                        .zip(pending.owed())
                        .and_then(|(owed, own)| owed.checked_add(own));
                    if owning[job_index] {
                        held_mut.push((job_index, pending));
                        crate::design_v11::states::spill_pending_if_exceeded(held_mut);
                        Ok(())
                    } else {
                        let materialized = pending
                            .materialize(&ir_mut.geometry, |_, _| {
                                Err(CodecError::malformed(
                                    "non-owning member scope cannot be spilled",
                                ))
                            })
                            .map_err(|error| error.to_string());
                        commit_one(ir_mut, job_index, materialized)
                    }
                }
                Err(error) => commit_one(ir_mut, job_index, Err(error)),
            }
        };
        let run_coordinator = |ir_ref: &cadmpeg_ir::CadIr,
                               job_index: usize,
                               inner_workers: usize|
         -> Result<crate::design_v11::states::PendingScope, String> {
            match run_job(
                ctx,
                ir_ref,
                job_index,
                inner_workers,
                ExecutionAuthority::GlobalCoordinator,
            ) {
                Ok(crate::design_v11::states::MemberOutcome::Complete(res)) => {
                    res.map(|pending| *pending)
                }
                Ok(crate::design_v11::states::MemberOutcome::ReservationDenied) => {
                    Err("global coordinator unexpectedly denied member reservation".to_owned())
                }
                Err(error) => Err(error.to_string()),
            }
        };
        let mut committed = 0;
        if workers > 1 && jobs.len() > 1 {
            const HEAVY_MEMBER_WORKING_BYTES: u64 = 8 << 20;
            const MODERATE_HEAVY_MEMBER_BYTES: u64 = 48 << 20;
            const LIGHT_WAVE_WORKING_BYTES: u64 = 24 << 20;
            const LIGHT_WAVE_INFLIGHT_WEIGHT: u64 = 24 << 20;

            let stored_sizes: std::collections::HashMap<&str, u64> = session
                .scan
                .entries
                .iter()
                .filter_map(|entry| Some((entry.name.as_str(), entry.storage.stored_size()?)))
                .collect();
            let job_weights: Vec<u64> = jobs
                .iter()
                .map(|job| {
                    session.member_working_bytes(
                        &job.path,
                        stored_sizes.get(job.path.as_str()).copied(),
                        HEAVY_MEMBER_WORKING_BYTES,
                    )
                })
                .collect();
            let max_light_wave = workers.min(8);
            let pool_ledger = session.archive.history_pool.ledger();
            'member_waves: while committed < jobs.len() {
                let (wave_end, outer_workers, inner_workers, inflight_weight) =
                    if job_weights[committed] >= HEAVY_MEMBER_WORKING_BYTES {
                        let next_job = committed.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("F3Z member wave index overflow")
                        })?;
                        let moderate_pair = job_weights[committed] < MODERATE_HEAVY_MEMBER_BYTES
                            && next_job < jobs.len()
                            && job_weights[next_job] >= HEAVY_MEMBER_WORKING_BYTES
                            && job_weights[next_job] < MODERATE_HEAVY_MEMBER_BYTES;
                        if moderate_pair {
                            let wave_end = committed.checked_add(2).ok_or_else(|| {
                                CodecError::malformed("F3Z member wave end overflow")
                            })?;
                            let inner = workers
                                .checked_div(2)
                                .ok_or_else(|| CodecError::malformed("F3Z worker count is zero"))?
                                .max(1);
                            let inflight =
                                MODERATE_HEAVY_MEMBER_BYTES.checked_mul(2).ok_or_else(|| {
                                    CodecError::malformed("F3Z inflight weight overflow")
                                })?;
                            (wave_end, 2, inner, Some(inflight))
                        } else {
                            let result = run_coordinator(&ir, committed, workers);
                            settle(&mut ir, &mut held, committed, result)?;
                            committed = committed.checked_add(1).ok_or_else(|| {
                                CodecError::malformed("F3Z committed member index overflow")
                            })?;
                            continue;
                        }
                    } else {
                        let light = job_weights[committed..]
                            .iter()
                            .take(max_light_wave)
                            .take_while(|&&weight| weight < HEAVY_MEMBER_WORKING_BYTES)
                            .count();
                        let light_end = committed
                            .checked_add(light)
                            .ok_or_else(|| CodecError::malformed("F3Z light wave end overflow"))?;
                        let wave_count = wave_ranges(
                            &job_weights[committed..light_end],
                            max_light_wave,
                            LIGHT_WAVE_WORKING_BYTES,
                            |&weight| weight,
                        )
                        .next()
                        .map_or(0, |wave| wave.len());
                        if wave_count < 2 {
                            let result = run_coordinator(&ir, committed, workers);
                            settle(&mut ir, &mut held, committed, result)?;
                            committed = committed.checked_add(1).ok_or_else(|| {
                                CodecError::malformed("F3Z committed member index overflow")
                            })?;
                            continue;
                        }
                        let outer = wave_count.min(max_light_wave);
                        let inner = workers
                            .checked_div(outer)
                            .ok_or_else(|| {
                                CodecError::malformed("F3Z light wave worker count is zero")
                            })?
                            .clamp(1, 4);
                        let wave_end = committed
                            .checked_add(wave_count)
                            .ok_or_else(|| CodecError::malformed("F3Z light wave end overflow"))?;
                        (wave_end, outer, inner, Some(LIGHT_WAVE_INFLIGHT_WEIGHT))
                    };
                let wave: Vec<usize> = (committed..wave_end).collect();
                #[cfg(test)]
                F3Z_LIGHT_WAVES_LAUNCHED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let forks = ctx.fork_each_with(
                    cadmpeg_core::decode::ForkOptions {
                        workers: outer_workers,
                        max_inflight_weight: inflight_weight,
                    },
                    &wave,
                    |&idx| job_weights[idx],
                    |local, &idx| {
                        let result = run_job(
                            local,
                            &ir,
                            idx,
                            inner_workers,
                            ExecutionAuthority::SpeculativeWorker,
                        );
                        if local.resource_refusal().is_some()
                            || matches!(&result, Err(error) if error.is_fatal())
                        {
                            return None;
                        }
                        match result {
                            Ok(outcome) => Some(outcome),
                            Err(error) => Some(crate::design_v11::states::MemberOutcome::Complete(
                                Err(error.to_string()),
                            )),
                        }
                    },
                );
                let mut held_forks: std::collections::BTreeMap<
                    usize,
                    cadmpeg_core::decode::Forked<crate::design_v11::states::MemberOutcome>,
                > = wave.iter().copied().zip(forks).collect();
                let mut active_wave_end = wave_end;
                while committed < active_wave_end {
                    let Some(fork) = held_forks.remove(&committed) else {
                        // Wave truncated early due to a real resource refusal (`None`).
                        break 'member_waves;
                    };
                    match &fork.value {
                        crate::design_v11::states::MemberOutcome::ReservationDenied => {
                            #[cfg(test)]
                            F3Z_MEMBER_RESERVATION_DENIALS
                                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            // Do NOT commit the denied member's trace!
                            drop(fork);
                            // Deterministically drop uncommitted later-index member payloads
                            // (highest index first) if ledger pressure persists, so dropped
                            // later members re-queue cleanly into subsequent parallel waves.
                            let spill_threshold = pool_ledger
                                .budget_bytes()
                                .checked_div(4)
                                .and_then(|quarter| quarter.checked_mul(3))
                                .ok_or_else(|| {
                                    CodecError::malformed("F3Z spill threshold overflow")
                                })?;
                            let evict_threshold =
                                pool_ledger.budget_bytes().checked_div(2).ok_or_else(|| {
                                    CodecError::malformed("F3Z evict threshold overflow")
                                })?;
                            for (_, pending) in &mut held {
                                if pool_ledger.live_bytes() < spill_threshold {
                                    break;
                                }
                                pending.spill(false);
                            }
                            while let Some((evicted_idx, evicted_fork)) = held_forks.pop_last() {
                                if pool_ledger.live_bytes() < evict_threshold {
                                    held_forks.insert(evicted_idx, evicted_fork);
                                    break;
                                }
                                #[cfg(test)]
                                F3Z_LATER_MEMBER_EVICTIONS
                                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                drop(evicted_fork);
                                active_wave_end = active_wave_end.min(evicted_idx);
                            }
                            let result = run_coordinator(&ir, committed, workers);
                            settle(&mut ir, &mut held, committed, result)?;
                            committed = committed.checked_add(1).ok_or_else(|| {
                                CodecError::malformed("F3Z committed member index overflow")
                            })?;
                        }
                        crate::design_v11::states::MemberOutcome::Complete(_) => {
                            let pre_checkpoint = ctx.checkpoint();
                            if !ctx.commit_fork(&fork) {
                                break 'member_waves;
                            }
                            if let crate::design_v11::states::MemberOutcome::Complete(res) =
                                fork.value
                            {
                                let mut res = res.map(|pending| *pending);
                                if let Ok(pending) = &mut res {
                                    pending.set_pre_checkpoint(pre_checkpoint);
                                }
                                settle(&mut ir, &mut held, committed, res)?;
                                committed = committed.checked_add(1).ok_or_else(|| {
                                    CodecError::malformed("F3Z committed member index overflow")
                                })?;
                            }
                        }
                    }
                }
            }
        }
        for job_index in committed..jobs.len() {
            let result = run_coordinator(&ir, job_index, workers);
            settle(&mut ir, &mut held, job_index, result)?;
        }
        for (job_index, prepared) in held {
            let job = &jobs[job_index];
            let (_, scope) = &projected.member_scopes[job.scope_index];
            let others = owed
                .zip(prepared.owed())
                .and_then(|(owed, own)| owed.checked_sub(own));
            let settled = session
                .archive
                .with_member_history_scan(&session.scan, &job.path, workers, |scan| {
                    with_member_walk(
                        scan,
                        (&job.scopes, &job.owners),
                        &source_fidelity,
                        &tails_index,
                        (&session.archive.history_pool, &job.path),
                        |walk, tails| {
                            crate::design_v11::states::add_owned_states_pending(
                                ctx,
                                &ir,
                                &records,
                                walk,
                                (scope, tails),
                                (workers, &shared_ids),
                                (others, prepared),
                            )
                        },
                    )
                })
                .map_err(|error| error.to_string());
            let result = settled.and_then(|pending| {
                pending
                    .materialize(&ir.geometry, |receipt, scope_index| {
                        replay_spilled_member(&ir, job, scope, receipt, scope_index)
                    })
                    .map_err(|error| error.to_string())
            });
            owed = result.as_ref().map_or(others, |prepared| {
                others
                    .zip(prepared.owed())
                    .and_then(|(others, own)| others.checked_add(own))
            });
            commit_one(&mut ir, job_index, result)?;
        }
        pending_picks.sort_by_key(|member| member.job_index);
        let requests: Vec<_> = pending_picks
            .iter()
            .filter(|member| member.ok)
            .map(|member| {
                let job = &jobs[member.job_index];
                let (_, scope) = &projected.member_scopes[job.scope_index];
                crate::design_v11::state_picks::ScopePickRequest {
                    scope_definition: &scope.definition,
                    inputs: crate::design_v11::state_picks::Inputs {
                        scope_histories: &job.scopes,
                        body_tails: &job.body_tails,
                        bound_move_faces: &projected.bound_move_faces,
                    },
                    head_consumed: &member.head_consumed,
                    head_working: &member.head_working,
                    placed_sources: &projected.placed_sources,
                }
            })
            .collect();
        let mut resolved = crate::design_v11::state_picks::resolve_scopes(
            &mut ir,
            &records,
            &requests,
            &ctx.policy().limits,
        )?
        .into_iter();
        let mut cleared = std::collections::BTreeSet::new();
        for member in pending_picks {
            body.losses.extend(member.losses);
            projected.marks.extend(member.marks);
            let Some(picks) = member.ok.then(|| resolved.next()).flatten() else {
                continue;
            };
            let resolved = picks.settle(&mut projected.marks, &mut body.losses);
            member
                .restated
                .note(&mut body.losses, &mut projected.incomplete, &mut cleared);
            cleared.extend(resolved);
        }
        crate::design_v11::finish_restating(
            &records,
            &mut ir.design,
            &mut crate::design_v11::RestateState {
                absent_limits: &mut projected.absent_limits,
                marks: &mut projected.marks,
                incomplete: &mut projected.incomplete,
                native_incomplete: &mut projected.native_incomplete,
                cleared: &mut cleared,
            },
            None,
            true,
            &mut body.losses,
        );
        crate::design_v11::lost_references::charge(
            ctx,
            &records.lost_references,
            &projected.bound_move_faces,
            &ir.design.features,
            &mut body.losses,
        )?;
        crate::design_v11::failed_steps::charge(
            &records.failed_steps,
            &ir.design.features,
            &mut body.losses,
        );
    } else if root.is_some() {
        let records = match projected.loaded_records.take() {
            Some(loaded) => loaded,
            None => ir
                .native
                .own(token)
                .map(|namespace| crate::design_v11::records::Records::load(ctx, namespace))
                .transpose()?
                .unwrap_or_default(),
        };
        let empty_consumed = std::collections::BTreeMap::new();
        let empty_working = std::collections::BTreeSet::new();
        let requests: Vec<_> = projected
            .member_scopes
            .iter()
            .map(
                |(_, scope)| crate::design_v11::state_picks::ScopePickRequest {
                    scope_definition: &scope.definition,
                    inputs: crate::design_v11::state_picks::Inputs {
                        scope_histories: &member_scope_histories,
                        body_tails: &member_body_tails,
                        bound_move_faces: &projected.bound_move_faces,
                    },
                    head_consumed: &empty_consumed,
                    head_working: &empty_working,
                    placed_sources: &projected.placed_sources,
                },
            )
            .collect();
        let mut cleared = std::collections::BTreeSet::new();
        if !requests.is_empty() {
            for picks in crate::design_v11::state_picks::resolve_scopes(
                &mut ir,
                &records,
                &requests,
                &ctx.policy().limits,
            )? {
                cleared.extend(picks.settle(&mut projected.marks, &mut body.losses));
            }
        }
        crate::design_v11::finish_restating(
            &records,
            &mut ir.design,
            &mut crate::design_v11::RestateState {
                absent_limits: &mut projected.absent_limits,
                marks: &mut projected.marks,
                incomplete: &mut projected.incomplete,
                native_incomplete: &mut projected.native_incomplete,
                cleared: &mut cleared,
            },
            None,
            true,
            &mut body.losses,
        );
    }
    projected.stated_outputs.note(&mut body.losses);
    if projected.modeling_history_omitted {
        body.omit(Product::ModelingHistory);
    }
    if projected.states_omitted {
        body.omit(Product::StoredStates);
    }
    crate::decode::refresh_parameter_unit_loss(ctx, token, &ir, &mut body.losses)?;
    if ctx.wants(Product::ModelingHistory) {
        crate::decode::report_unstated_embosses(&ir, &mut body.losses);
    }
    crate::design_v11::mark_incomplete_scopes(&mut ir, &mut body.losses);
    crate::geometry_admission::record_projected(&mut body.coverage, projected.line_endpoints);
    source_fidelity.attach_native_unknown_records(&mut ir, "f3d", projected.carried, ctx)?;
    derives::apply(
        ctx,
        token,
        &mut ir,
        followed,
        &mut body.losses,
        &mut body.notes,
    )?;
    crate::design_v11::derived_context::unite(&mut ir, true, &mut body.losses)?;
    crate::design_v11::exactness::annotate(
        &ir,
        &mut source_fidelity.annotations,
        projected.marks,
        &projected.chosen_names,
    )?;
    crate::decode::release_projection_inputs(ctx, token, &mut ir, &mut source_fidelity.annotations);
    if compact {
        crate::decode::compact_source_backed_native(token, &mut ir, &mut source_fidelity);
    }
    ir.finalize();
    ir.source = Some(source);
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod wave_protocol_tests {
    use std::sync::atomic::Ordering::Relaxed;
    use std::sync::Arc;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use super::*;
    use crate::archive_pool::HistoryArchivePool;

    /// T25: `.f3z` outer member wave triggering `MemberOutcome::ReservationDenied`
    /// under a tight `MemoryLedger` WITHOUT emitting an unread loss or aborting
    /// remaining waves, replaying on `GlobalCoordinator`, resuming waves, and
    /// matching `1T` unlimited output bit-for-bit!
    #[test]
    fn t25_f3z_outer_member_wave_reservation_denied_replays_and_matches_serial() {
        let bytes = include_bytes!("../../../corpus/f3d/component_insert_moved_by_joint.f3z");
        let run = |workers: usize, pool_budget: Option<u64>| {
            reset_f3z_wave_counters();
            let policy = DecodePolicy::default();
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(bytes, &arena, &policy).expect("root bytes");
            let scan = crate::container::scan(&ctx, root).expect("scan f3z");
            let mut session = F3zSession::open_scanned(
                &ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                scan.fork(),
            )
            .expect("open session");
            if let Some(budget) = pool_budget {
                session.archive.history_pool = Arc::new(HistoryArchivePool::with_budget(budget));
            }
            let mut members = session.decode_reachable_members();
            let decoded = compose_with_workers(&ctx, &session, &mut members, workers)
                .expect("compose succeeds");
            (
                decoded.ir.design.evaluations,
                decoded.body.losses,
                F3Z_MEMBER_RESERVATION_DENIALS.load(Relaxed),
                F3Z_LATER_MEMBER_EVICTIONS.load(Relaxed),
                F3Z_LIGHT_WAVES_LAUNCHED.load(Relaxed),
            )
        };

        let (serial_evals, serial_losses, _, _, _) = run(1, None);
        assert!(serial_evals.len() >= 9);

        // Tight ledger (16 bytes) forces EVERY speculative light member fork to return
        // `MemberOutcome::ReservationDenied`, which must NOT emit any unread loss or
        // abort waves — each denied member replays on `GlobalCoordinator` and matches 1T!
        let (tight_evals, tight_losses, denials, _evictions, waves) = run(4, Some(16));
        assert!(
            waves >= 1,
            "outer .f3z light member wave must launch under workers=4"
        );
        assert!(
            denials >= 1,
            "tight ledger must trigger MemberOutcome::ReservationDenied in outer .f3z wave"
        );
        assert_eq!(
            tight_evals, serial_evals,
            "MemberOutcome::ReservationDenied replay must match 1T evaluations bit-for-bit"
        );
        assert_eq!(
            tight_losses, serial_losses,
            "MemberOutcome::ReservationDenied must emit ZERO extra unread losses"
        );
    }
}
