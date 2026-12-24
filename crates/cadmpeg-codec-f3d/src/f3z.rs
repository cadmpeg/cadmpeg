// SPDX-License-Identifier: Apache-2.0
//! Decode a multi-document `.f3z` archive
//! ([spec §1.5](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#15-multi-document-archives-f3z)).
//!
//! A `.f3z` holds one manifest-selected root and one member per document.
//! [`decode`] classifies every member, decodes the model root, and delegates
//! occurrence-scoped graph composition to [`merge`].

use cadmpeg_core::decode::{ArenaClass, DecodeContext, DecodeDepth, Product};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

use crate::container::ContainerScan;
use crate::loss::F3dLossCode;
use cadmpeg_ir::report::loss::LossNote;

mod archive;
mod derives;
mod member_keys;
pub(crate) mod merge;
mod session;

pub use session::{F3zDecodedMember, F3zMember, F3zMemberKind, F3zSession};

/// Decodes an F3D or F3Z reader.
pub(crate) fn decode_input<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    root: cadmpeg_core::decode::View<'a>,
) -> Result<Decoded, CodecError> {
    decode_input_with(ctx, token, root, false)
}

/// [`decode_input`]; `full_native` keeps every source-backed native arena
/// that a decode retaining the source image would otherwise omit.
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
    derives::single::apply(ctx, token, &followed, &mut decoded)?;
    drop(scan_arena);
    Ok(decoded)
}

/// Decodes an already-scanned F3D or F3Z container.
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
    derives::single::apply(ctx, token, &followed, &mut decoded)?;
    Ok(decoded)
}

fn push_loss(losses: &mut Vec<LossNote>, code: F3dLossCode, args: std::fmt::Arguments<'_>) {
    losses.push(code.note(args.to_string()));
}

/// Inspects every document member under the F3Z archive identity.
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
    Ok(ContainerSummary::classified(
        classified.layers,
        cadmpeg_ir::ContainerKind::Zip,
        scan.entries.clone(),
        classified.losses,
        notes,
    ))
}

/// Decodes a scanned `.f3z` archive into one occurrence-scoped document.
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
        .remove_retained_record(crate::ids::FILE_SOURCE_IMAGE_ID)
        .map(|image| image.untyped().clone())
        .unwrap_or_default();
    fidelity.retain_unknown_records(
        "f3d",
        [crate::decode::preserve_source_image(scan.source_image)],
    )?;
    // The archive image holds the root member's bytes, and with them what that
    // member's image left undecoded. At container depth no member is decoded,
    // so it is marked with every class a member's parts can hold.
    let archive_untyped = if ctx.container_only() {
        [ArenaClass::Model, ArenaClass::Design].into()
    } else {
        root_untyped
    };
    if !archive_untyped.is_empty() {
        fidelity.mark_untyped(crate::ids::FILE_SOURCE_IMAGE_ID, archive_untyped)?;
    }
    // `outer_losses` already holds the loss of each part the scan or the
    // member classification gave up.
    crate::decode::commit_parts(
        ctx,
        scan.given_up
            .iter()
            .chain(&session.archive.given_up)
            .cloned(),
        &mut ir,
        &mut fidelity,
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
        fidelity.remove_retained_record(crate::ids::FILE_SOURCE_IMAGE_ID);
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
            root: Some((session, &walk)),
            workers,
            compact: !session.full_native,
        },
    )
}

/// Gives each given-up part in `stream` that keeps only a digest a copy of
/// its bytes from the source image record, before that record is removed.
fn inline_given_up_parts(
    ctx: &DecodeContext<'_>,
    fidelity: &mut cadmpeg_ir::SourceFidelity,
    stream: &str,
) -> Result<(), CodecError> {
    let Some(image) = fidelity
        .retained_record(crate::ids::FILE_SOURCE_IMAGE_ID)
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

/// The reads that `finalize_result` applies to a merged document beyond the
/// archive's stated content: the derive sources the root follows, and the walk
/// of the stored states of the root member.
#[derive(Clone, Copy)]
struct FinalizeReads<'a, 's> {
    token: NativeToken,
    followed: &'a derives::Followed,
    root: Option<(&'a F3zSession<'s>, &'a session::RootWalk)>,
    workers: usize,
    compact: bool,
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
        root,
        workers,
        compact,
    } = reads;
    let merge::Stated {
        instance_scopes,
        histories,
        mut joints,
        linear_tolerances,
    } = stated;
    let members = member_keys::MemberKeys::new(&ir.model, &instance_scopes);
    let mut scopes = match ir.native.own(token) {
        Some(namespace) => namespace.arena_as_for_decode(ctx, "design_parameter_scopes")?,
        None => Vec::new(),
    };
    let crate::tree::Owned { losses, folded } = crate::tree::own_once(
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
    members.apply(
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
    let mut member_scope_histories = std::collections::HashMap::new();
    for (prefix, (_, member)) in &histories {
        let Some(key) = prefix.strip_suffix('@') else {
            continue;
        };
        let map = |id: &str| {
            let scoped = merge::rescope(id, key).unwrap_or_else(|| id.to_owned());
            members.map(&scoped).unwrap_or(scoped)
        };
        member_scope_histories.extend(
            member
                .scope_histories
                .iter()
                .map(|(id, history)| (map(id), map(history))),
        );
    }
    let depth = body.transfer.depth();
    let mut projected = crate::design_v11::Projected::default();
    let mut project = |ctx: &DecodeContext<'_>, walk: Option<&crate::design_v11::Walk<'_>>| {
        cadmpeg_ir::design::projection::project_layer(
            ctx,
            "f3d",
            &mut ir,
            &mut body.losses,
            |ir, losses| {
                projected = crate::design_v11::project_with_states(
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
                        root_body_slots: root.map(|(_, walk)| &walk.body_slots),
                        root_body_tails: root
                            .map_or(&[][..], |(_, walk)| walk.body_tails.as_slice()),
                        pre_compact: None,
                        pre_compact_annotations: None,
                    },
                    losses,
                )?;
                Ok(())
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
                    Ok(project(
                        local,
                        Some(&crate::design_v11::Walk {
                            histories: crate::design_v11::states::HistorySource::Member(scan),
                            scope_histories: &root.scope_histories,
                            history_owners: &root.history_owners,
                            fidelity: &source_fidelity,
                        }),
                    ))
                },
            )
        });
    match walked {
        Some(Ok(projection)) => projection?,
        Some(Err(error @ CodecError::ResourceLimit(_))) => return Err(error),
        Some(Err(_)) | None => project(ctx, None)?,
    }
    let walks_states = ctx.wants(Product::StoredStates);
    if histories.values().any(|(_, member)| member.skipped_history) {
        projected.states_omitted = true;
        projected.modeling_history_omitted |= !ctx.wants(Product::ModelingHistory);
    }
    if let Some((session, root)) = root.filter(|_| walks_states) {
        struct CommittedMember {
            job_index: usize,
            ok: bool,
            head_consumed: std::collections::BTreeMap<(String, u64), cadmpeg_ir::ids::BodyId>,
            restated: crate::design_v11::Restated,
            losses: Vec<cadmpeg_ir::report::loss::LossNote>,
            marks: Vec<crate::design_v11::exactness::Mark>,
        }
        struct MemberHistoryJob {
            path: String,
            scope_index: usize,
            scopes: std::collections::HashMap<String, String>,
            owners: std::collections::HashMap<String, crate::design::components::HistoryPairOwner>,
            body_tails: Vec<crate::design::decode::body_reference_tails::TailBodyNodes>,
        }
        let reused_records = projected.loaded_records.take();
        let reused = reused_records.is_some();
        let mut records = match reused_records {
            Some(loaded) => loaded,
            None => ir
                .native
                .own(token)
                .map(|namespace| crate::design_v11::records::Records::load(ctx, namespace))
                .transpose()?
                .unwrap_or_default(),
        };
        records.body_states.clone_from(&root.body_states);
        if !reused {
            records
                .body_slots
                .merge_mapped(&root.body_slots, str::to_owned);
        }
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
            records
                .body_states
                .extend(member.body_states.iter().map(|id| map(id)));
            records
                .body_slots
                .merge_mapped(&member.body_slots, |id| map(id));
            let body_tails: Vec<_> = member
                .body_tails
                .iter()
                .map(|tail| {
                    let mut cloned = tail.clone();
                    cloned.tail_id = map(&tail.tail_id);
                    cloned
                })
                .collect();
            let scopes: std::collections::HashMap<String, String> = member
                .scope_histories
                .iter()
                .map(|(id, history)| (map(id), map(history)))
                .collect();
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
        let shared_ids = crate::design_v11::states::SharedDocumentIds::new(session.token);
        let tails_index = crate::design_v11::StateTailsIndex::new(&records);
        let run_job = |run_ctx: &DecodeContext<'_>,
                       ir_ref: &cadmpeg_ir::CadIr,
                       job: &MemberHistoryJob,
                       inner_workers: usize| {
            let (_, scope) = &projected.member_scopes[job.scope_index];
            session.archive.with_member_history_scan(
                &session.scan,
                &job.path,
                inner_workers,
                |scan| {
                    let walk = crate::design_v11::Walk {
                        histories: crate::design_v11::states::HistorySource::Member(scan),
                        scope_histories: &job.scopes,
                        history_owners: &job.owners,
                        fidelity: &source_fidelity,
                    };
                    let tails = tails_index.tails(&job.scopes);
                    crate::design_v11::states::prepare_projection_with_workers_and_ids(
                        run_ctx,
                        ir_ref,
                        &records,
                        &walk,
                        scope,
                        &tails,
                        (inner_workers, &shared_ids),
                    )
                },
            )
        };
        let owning: Vec<bool> = jobs
            .iter()
            .map(|job| {
                let (_, scope) = &projected.member_scopes[job.scope_index];
                crate::design_v11::states::owns_states(&records, &job.scopes, scope)
            })
            .collect();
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
                    projected.line_endpoints += projection.projected_ends;
                    pending_picks.push(CommittedMember {
                        job_index,
                        ok: true,
                        head_consumed: projection.head_consumed,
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
                        restated: crate::design_v11::Restated::default(),
                        losses: job_losses,
                        marks: Vec::new(),
                    });
                }
            }
            Ok(())
        };
        // The states that items take from the scopes they own spend what the
        // other states of every member leave.
        let mut held = Vec::new();
        let mut settle = |ir_mut: &mut cadmpeg_ir::CadIr,
                          job_index: usize,
                          result: Result<crate::design_v11::states::PreparedScope, String>|
         -> Result<(), CodecError> {
            match result {
                Ok(prepared) => {
                    owed = owed
                        .zip(prepared.owed())
                        .and_then(|(owed, own)| owed.checked_add(own));
                    if owning[job_index] {
                        held.push((job_index, prepared));
                        Ok(())
                    } else {
                        commit_one(ir_mut, job_index, Ok(prepared))
                    }
                }
                unread => commit_one(ir_mut, job_index, unread),
            }
        };
        let mut committed = 0;
        if workers > 1 && jobs.len() > 1 {
            const HEAVY_MEMBER_WORKING_BYTES: u64 = 8 << 20;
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
                    if let Some(archive::ClassifiedMember::Scanned {
                        working_bytes: Some(bytes),
                        ..
                    }) = session.archive.members.get(job.path.as_str())
                    {
                        *bytes
                    } else {
                        stored_sizes
                            .get(job.path.as_str())
                            .copied()
                            .and_then(|size| size.checked_mul(8))
                            .unwrap_or(HEAVY_MEMBER_WORKING_BYTES)
                    }
                })
                .collect();
            let max_light_wave = workers.min(8);
            while committed < jobs.len() {
                if job_weights[committed] >= HEAVY_MEMBER_WORKING_BYTES {
                    let inner_workers = workers.min(8);
                    let result = run_job(ctx, &ir, &jobs[committed], inner_workers)
                        .map_err(|error| error.to_string());
                    settle(&mut ir, committed, result)?;
                    committed += 1;
                    continue;
                }
                let mut wave_end = committed + 1;
                let mut wave_bytes = job_weights[committed];
                while wave_end < jobs.len() && wave_end - committed < max_light_wave {
                    let w = job_weights[wave_end];
                    let Some(next_bytes) = wave_bytes.checked_add(w) else {
                        break;
                    };
                    if w >= HEAVY_MEMBER_WORKING_BYTES || next_bytes > LIGHT_WAVE_WORKING_BYTES {
                        break;
                    }
                    wave_bytes = next_bytes;
                    wave_end += 1;
                }
                let wave_count = wave_end - committed;
                if wave_count < 2 {
                    let inner_workers = workers.min(8);
                    let result = run_job(ctx, &ir, &jobs[committed], inner_workers)
                        .map_err(|error| error.to_string());
                    settle(&mut ir, committed, result)?;
                    committed += 1;
                    continue;
                }
                let order: Vec<usize> =
                    lpt_job_order(wave_count, |offset| job_weights[committed + offset])
                        .into_iter()
                        .map(|offset| committed + offset)
                        .collect();
                let outer_workers = wave_count.min(max_light_wave);
                let inner_workers = (workers / outer_workers).clamp(1, 4);
                let forks = ctx.fork_each_with(
                    cadmpeg_core::decode::ForkOptions {
                        workers: outer_workers,
                        max_inflight_weight: Some(LIGHT_WAVE_INFLIGHT_WEIGHT),
                    },
                    &order,
                    |&idx| job_weights[idx],
                    |local, &idx| {
                        let job = &jobs[idx];
                        let result = run_job(local, &ir, job, inner_workers);
                        if local.resource_refusal().is_some()
                            || matches!(result, Err(CodecError::ResourceLimit(_)))
                        {
                            return None;
                        }
                        Some(result.map_err(|error| error.to_string()))
                    },
                );
                let mut slots: Vec<Option<_>> = (0..wave_count).map(|_| None).collect();
                for (fork, &idx) in forks.into_iter().zip(&order) {
                    slots[idx - committed] = Some(fork);
                }
                let wave_start = committed;
                let mut wave_refused = false;
                for (offset, slot) in slots.iter_mut().enumerate() {
                    let Some(fork) = slot.take() else {
                        wave_refused = true;
                        break;
                    };
                    if !ctx.commit_fork(&fork) {
                        wave_refused = true;
                        break;
                    }
                    settle(&mut ir, wave_start + offset, fork.value)?;
                    committed += 1;
                }
                if wave_refused {
                    break;
                }
            }
        }
        for (job_index, job) in jobs.iter().enumerate().skip(committed) {
            let result = run_job(ctx, &ir, job, workers).map_err(|error| error.to_string());
            settle(&mut ir, job_index, result)?;
        }
        for (job_index, prepared) in held {
            let job = &jobs[job_index];
            let (_, scope) = &projected.member_scopes[job.scope_index];
            let others = owed
                .zip(prepared.owed())
                .and_then(|(owed, own)| owed.checked_sub(own));
            let result = session
                .archive
                .with_member_scan(&session.scan, &job.path, |scan| {
                    let walk = crate::design_v11::Walk {
                        histories: crate::design_v11::states::HistorySource::Member(scan),
                        scope_histories: &job.scopes,
                        history_owners: &job.owners,
                        fidelity: &source_fidelity,
                    };
                    let tails = tails_index.tails(&job.scopes);
                    crate::design_v11::states::add_owned_states(
                        ctx,
                        &ir,
                        &records,
                        &walk,
                        (scope, &tails),
                        (workers, &shared_ids),
                        (others, prepared),
                    )
                })
                .map_err(|error| error.to_string());
            owed = result.as_ref().map_or(others, |prepared| {
                others
                    .zip(prepared.owed())
                    .and_then(|(others, own)| others.checked_add(own))
            });
            commit_one(&mut ir, job_index, result)?;
        }
        pending_picks.sort_by_key(|member| member.job_index);
        // Build shared base geometry only after all member projection forks have
        // been committed and freed so peak memory does not overlap Wave 1.
        let shared_picks_base = (!pending_picks.is_empty())
            .then(|| crate::design_v11::state_picks::SharedBaseGeometry::new(&ir.geometry));
        let mut cleared = std::collections::BTreeSet::new();
        if let Some(base) = shared_picks_base.as_ref() {
            let active_indices: Vec<usize> = pending_picks
                .iter()
                .enumerate()
                .filter_map(|(idx, member)| member.ok.then_some(idx))
                .collect();
            let requests: Vec<_> = active_indices
                .iter()
                .map(|&idx| {
                    let member = &pending_picks[idx];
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
                    }
                })
                .collect();
            let walked = crate::design_v11::state_picks::walk_batch_with_base(
                &mut ir, base, &records, &requests,
            )?;
            let mut outcomes: crate::history_records::fast_map::FastMap<usize, _> = walked
                .map(|list| active_indices.into_iter().zip(list).collect())
                .unwrap_or_default();
            for (idx, mut member) in pending_picks.into_iter().enumerate() {
                let job = &jobs[member.job_index];
                let (_, scope) = &projected.member_scopes[job.scope_index];
                body.losses.extend(member.losses);
                projected.marks.extend(member.marks);
                if !member.ok {
                    continue;
                }
                let pick_inputs = crate::design_v11::state_picks::Inputs {
                    scope_histories: &job.scopes,
                    body_tails: &job.body_tails,
                    bound_move_faces: &projected.bound_move_faces,
                };
                let resolved = if let Some(outcome) = outcomes.remove(&idx) {
                    let request = crate::design_v11::state_picks::ScopePickRequest {
                        scope_definition: &scope.definition,
                        inputs: pick_inputs,
                        head_consumed: &member.head_consumed,
                    };
                    crate::design_v11::state_picks::apply_scope_outcome(
                        &mut ir,
                        base,
                        &records,
                        &request,
                        outcome,
                        &mut projected.marks,
                        &mut body.losses,
                    )
                } else {
                    crate::design_v11::state_picks::resolve_with_base_and_head_consumed(
                        &mut ir,
                        base,
                        &records,
                        &scope.definition,
                        (&pick_inputs, &member.head_consumed),
                        &mut projected.marks,
                        &mut body.losses,
                    )?
                };
                member
                    .restated
                    .note(&mut body.losses, &mut projected.incomplete, &mut cleared);
                member.head_consumed.clear();
                cleared.extend(resolved);
            }
        } else {
            for mut member in pending_picks {
                let job = &jobs[member.job_index];
                let (_, scope) = &projected.member_scopes[job.scope_index];
                body.losses.extend(member.losses);
                projected.marks.extend(member.marks);
                if !member.ok {
                    continue;
                }
                let pick_inputs = crate::design_v11::state_picks::Inputs {
                    scope_histories: &job.scopes,
                    body_tails: &job.body_tails,
                    bound_move_faces: &projected.bound_move_faces,
                };
                let resolved = crate::design_v11::state_picks::resolve_with_head_consumed(
                    &mut ir,
                    &records,
                    &scope.definition,
                    &pick_inputs,
                    &member.head_consumed,
                    &mut projected.marks,
                    &mut body.losses,
                )?;
                member
                    .restated
                    .note(&mut body.losses, &mut projected.incomplete, &mut cleared);
                member.head_consumed.clear();
                cleared.extend(resolved);
            }
        }
        crate::design_v11::restate_incomplete(
            &records,
            &ir.design,
            (&projected.incomplete, &mut projected.native_incomplete),
            &cleared,
            &mut body.losses,
        );
        crate::design_v11::restate_split_tool_faces(&ir.design, &mut body.losses);
        crate::design_v11::restate_sketch_derivation_sources(&ir.design, &mut body.losses);
        crate::design::decode::operands::native_profiles::charge_unheld_profiles(
            &ir.design.features,
            &mut body.losses,
        );
    }
    if projected.modeling_history_omitted {
        body.omit(Product::ModelingHistory);
    }
    if projected.states_omitted {
        body.omit(Product::StoredStates);
    }
    crate::design_v11::mark_incomplete_scopes(&mut ir, &mut body.losses);
    crate::geometry_admission::record_projected(&mut body.coverage, projected.line_endpoints);
    source_fidelity.attach_native_unknown_records(&mut ir, "f3d", projected.carried, ctx)?;
    crate::design_v11::exactness::annotate(&ir, &mut source_fidelity.annotations, projected.marks)?;
    derives::apply(
        ctx,
        token,
        &mut ir,
        followed,
        &mut body.losses,
        &mut body.notes,
    )?;
    crate::decode::release_projection_inputs(ctx, token, &mut ir);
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

fn lpt_job_order(count: usize, size: impl Fn(usize) -> u64) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by_key(|&idx| (std::cmp::Reverse(size(idx)), idx));
    order
}

#[cfg(test)]
mod lpt_tests {
    use super::lpt_job_order;

    #[test]
    fn lpt_job_order_sorts_descending_with_index_tie_break() {
        let sizes = [10_u64, 50, 50, 5, 100, 10];
        let order = lpt_job_order(sizes.len(), |idx| sizes[idx]);
        assert_eq!(order, vec![4, 1, 2, 0, 5, 3]);
    }
}

#[cfg(test)]
mod tests;
