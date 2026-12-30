// SPDX-License-Identifier: Apache-2.0
//! Read a history into its state headers, ordered changes and revision table.
//! The writer reads the full child records from the source image on demand.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::state_at;
use cadmpeg_asm::history::{
    frame_state_records, BulletinBoardItem, DeltaStateHeader, DeltaStateView, SnapshotBinding,
    SnapshotCensus, StateRecords,
};
use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, Forked};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::framing::{
    delta_state_from_header, delta_state_record_id, HistoryFraming,
};
use cadmpeg_f3d_native::history_records::AsmDeltaState;

pub(super) struct Compact {
    pub headers: Vec<AsmDeltaState>,
    pub views: Vec<DeltaStateView<'static>>,
    pub frames: Vec<StateRecords>,
    pub errors: Vec<String>,
    pub edges: Vec<(u64, u64)>,
    pub active_count: Option<usize>,
    pub revisions: Vec<i64>,
    /// The active records framed on a fork beside the state spans. The fork
    /// commits only where [`Compact::archive`] reads the archive: a serial
    /// read charges the active records there and nowhere else.
    active_prefix: Option<Forked<Vec<cadmpeg_asm::sab::Record>>>,
}

struct Span {
    header: DeltaStateHeader,
    view: DeltaStateView<'static>,
    frames: StateRecords,
}

fn span(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    stream: &str,
    width: RefWidth,
    offsets: &[usize],
    ordinal: usize,
) -> Result<Option<Span>, CodecError> {
    let mut changes = Vec::new();
    let Some((header, end)) = state_at(bytes, offsets[ordinal], stream, width, |item| {
        if let BulletinBoardItem::Change { kind, .. } = item {
            changes.push(kind);
        }
    })?
    else {
        return Ok(None);
    };
    Ok(Some(Span {
        header,
        view: DeltaStateView {
            state_id: header.state_id,
            node_index: header.node_index,
            previous_ref: header.previous_ref(),
            next_ref: header.next_ref(),
            changes,
            records: Vec::new(),
        },
        frames: frame_state_records(
            ctx,
            bytes,
            end,
            ordinal
                .checked_add(1)
                .and_then(|next| offsets.get(next).copied()),
            width,
        )?,
    }))
}

pub(super) fn read_states_compact(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    stream: &str,
    width: RefWidth,
    framing: &HistoryFraming,
    workers: usize,
    bind: bool,
) -> Result<Compact, CodecError> {
    const PREFETCH_MIN_BYTES: usize = 256 << 10;
    let offsets = &framing.delta_offsets;
    let read = |local: &DecodeContext<'_>, &ordinal: &usize| {
        span(local, bytes, stream, width, offsets, ordinal)
    };
    let mut spans = Vec::with_capacity(offsets.len());
    let mut committed = 0_usize;
    let mut active_prefix = None;
    if workers > 1 && offsets.len() >= 16 && bytes.len() >= PREFETCH_MIN_BYTES {
        let indices = (0..offsets.len()).collect::<Vec<_>>();
        let active_range = cadmpeg_asm::asm_header::record_stream_start(bytes).map(|start| {
            let limit = cadmpeg_asm::asm_header::solved_record_limit(bytes).unwrap_or(bytes.len());
            (start, limit)
        });
        let beside = active_range.map(|(start, limit)| {
            move |local: &DecodeContext<'_>| {
                cadmpeg_asm::sab::frame_parallel(local, bytes, start, limit, width, workers).ok()
            }
        });
        let (forks, active_fork) = ctx.fork_each_beside(
            workers,
            &indices,
            |local, ordinal| read(local, ordinal).ok(),
            beside,
        );
        for fork in forks {
            if !ctx.commit_fork(&fork) {
                break;
            }
            spans.extend(fork.value);
            committed = committed
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("compact state count overflow"))?;
        }
        if committed == offsets.len() {
            active_prefix = active_fork;
        }
    }
    for ordinal in committed..offsets.len() {
        spans.extend(read(ctx, &ordinal)?);
    }
    let history_id = framing.history_id(stream);
    let mut headers = Vec::new();
    let mut views = Vec::with_capacity(spans.len());
    let mut frames = Vec::with_capacity(spans.len());
    let mut errors = Vec::new();
    let mut edges = Vec::new();
    let mut census = SnapshotCensus::default();
    for Span {
        header,
        view,
        frames: records,
    } in spans
    {
        if bind {
            headers.push(delta_state_from_header(
                header,
                delta_state_record_id(header.offset, stream),
                &history_id,
                Vec::new(),
                Vec::new(),
            ));
        }
        views.push(view);
        match &records {
            StateRecords::Empty => (),
            StateRecords::Unframed { error, .. } => {
                census.count_unframed();
                if bind {
                    errors.push(error.clone());
                    edges.push((0, 0));
                }
            }
            StateRecords::Framed(rows) => {
                for row in rows {
                    census.count(&row.name);
                    if bind {
                        edges.push((
                            u64_from_index(row.index),
                            if row.name == "edge" {
                                u64_from_index(census.snapshots())
                            } else {
                                0
                            },
                        ));
                    }
                }
            }
        }
        frames.push(records);
    }
    let SnapshotBinding {
        ids,
        active: active_count,
    } = census.bind(views.iter().flat_map(|view| view.changes.iter().copied()));
    for (_, revision) in &mut edges {
        if *revision != 0 {
            let Some(start) = ids.as_ref().and_then(|ids| u64::try_from(ids.start).ok()) else {
                *revision = 0;
                continue;
            };
            let offset = (*revision)
                .checked_sub(1)
                .ok_or_else(|| CodecError::malformed("edge revision ordinal underflow"))?;
            *revision = start
                .checked_add(offset)
                .ok_or_else(|| CodecError::malformed("edge revision id overflow"))?;
        }
    }
    Ok(Compact {
        headers,
        views,
        frames,
        errors,
        edges,
        active_count,
        revisions: ids.into_iter().flatten().collect(),
        active_prefix,
    })
}

impl Compact {
    pub(super) fn archive(
        &mut self,
        ctx: &DecodeContext<'_>,
        bytes: &[u8],
        width: RefWidth,
    ) -> Result<Option<cadmpeg_f3d_native::history_records::CachedRecordArchive>, CodecError> {
        let active_prefix = self
            .active_prefix
            .take()
            .filter(|fork| ctx.commit_fork(fork))
            .map(|fork| fork.value);
        let Some(records) = cadmpeg_asm::history::dense_record_archive_with_prefix(
            ctx,
            bytes,
            width,
            &self.views,
            std::mem::take(&mut self.frames),
            (self.active_count, self.revisions.len()),
            active_prefix,
        )?
        else {
            return Ok(None);
        };
        let version = cadmpeg_asm::asm_header::parse(bytes)
            .and_then(|header| header.metadata.save_format_version);
        let subtypes = cadmpeg_asm::nurbs::toks::SubtypeTable::from_records(&records)
            .with_save_format_version(version);
        let active_count = records
            .len()
            .checked_sub(self.revisions.len())
            .ok_or_else(|| CodecError::malformed("archived revision count exceeds record count"))
            .and_then(|count| {
                i64::try_from(count)
                    .map_err(|_| CodecError::malformed("active revision count exceeds i64"))
            })?;
        Ok(Some(
            cadmpeg_f3d_native::history_records::CachedRecordArchive {
                archive:
                    cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive::from_rows(
                        records,
                    ),
                active_count,
                archived_ids: std::mem::take(&mut self.revisions),
                subtypes,
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{history_stream::DesignScale, with_decode_context};

    /// A history long and large enough that a read on several workers frames
    /// the active records on a fork beside the state spans.
    fn prefetched_history(stated: bool) -> Vec<u8> {
        const MARKER: &[u8] = b"\x0d\x0bdelta_state";
        const HEADER: usize = 8 * (1 + size_of::<i64>());
        let mut bytes = DesignScale {
            states: 24,
            bodies: 24,
            faces_per_body: 16,
            updates_per_state: 2,
        }
        .history_smbh();
        if !stated {
            let markers = bytes
                .windows(MARKER.len())
                .enumerate()
                .filter(|(_, window)| *window == MARKER)
                .map(|(at, _)| at + MARKER.len() + HEADER)
                .collect::<Vec<_>>();
            assert_eq!(markers.len(), 24);
            for body in markers {
                assert_eq!(bytes[body], 0x0b, "the state body marker");
                bytes[body] = 0x0a;
            }
        }
        let framing = HistoryFraming::scan(&bytes, RefWidth::Eight, 0);
        assert!(framing.delta_offsets.len() >= 16 && bytes.len() >= 256 << 10);
        bytes
    }

    #[test]
    fn the_active_records_framed_beside_the_states_charge_only_where_the_archive_is_read() {
        let width = RefWidth::Eight;
        for stated in [true, false] {
            let bytes = prefetched_history(stated);
            let bound = |workers| {
                with_decode_context(|ctx| {
                    let work = cadmpeg_core::decode::WorkBudget::new(usize::MAX);
                    let mut retained = 0;
                    let history = super::super::decode_framed(
                        ctx,
                        &bytes,
                        "test",
                        width,
                        0,
                        &mut super::super::BindingBudget {
                            retained: &mut retained,
                            work: &work,
                            pool: None,
                            workers,
                        },
                    )
                    .expect("the history frames");
                    let read = history
                        .map(|history| (history.binding_budget_exceeded, history.states().len()));
                    (read, ctx.usage(), ctx.resource_refusal())
                })
            };
            let unbound = |workers| {
                with_decode_context(|ctx| {
                    let read = super::super::decode_unbound(ctx, &bytes, "test", width, 0, workers)
                        .expect("the history frames")
                        .map(|(views, archive)| {
                            (views.len(), archive.active_count, archive.archived_ids)
                        });
                    (read, ctx.usage(), ctx.resource_refusal())
                })
            };
            let serial = bound(1);
            match &serial.0 {
                Some((skipped, states)) => assert!(*skipped && *states == 24),
                None => assert!(!stated),
            }
            let serial_unbound = unbound(1);
            assert_eq!(serial_unbound.0.is_some(), stated);
            for workers in [2, 16] {
                assert_eq!(bound(workers), serial, "{workers} workers, stated {stated}");
                assert_eq!(
                    unbound(workers),
                    serial_unbound,
                    "{workers} workers, stated {stated}"
                );
            }
        }
    }

    #[test]
    fn parallel_spans_match_the_writer_and_charge_in_source_order() {
        let mut bytes = vec![0; 4 << 20];
        bytes.extend(
            DesignScale {
                states: 24,
                bodies: 24,
                faces_per_body: 1,
                updates_per_state: 2,
            }
            .history_smbh(),
        );
        let stream = "test";
        let width = RefWidth::Eight;
        let framing = HistoryFraming::scan(&bytes, width, 0);
        let (states, usage) = with_decode_context(|ctx| {
            let states =
                super::super::read_states(ctx, &bytes, stream, width, &framing, None).unwrap();
            (states, ctx.usage())
        });
        assert_eq!(states.len(), 24);
        let full = super::super::delta_state_views(&states);
        for workers in [1, 4] {
            with_decode_context(|ctx| {
                let read = read_states_compact(ctx, &bytes, stream, width, &framing, workers, true)
                    .unwrap();
                assert_eq!(ctx.usage(), usage);
                assert_eq!(read.headers.len(), states.len());
                assert_eq!(read.views.len(), full.len());
                for (compact, original) in read.views.iter().zip(&full) {
                    assert_eq!(compact.state_id, original.state_id);
                    assert_eq!(compact.changes, original.changes);
                    assert!(compact.records.is_empty());
                }
                assert_eq!(
                    read.revisions,
                    full.iter()
                        .flat_map(|v| &v.records)
                        .filter_map(|row| row.revision_id)
                        .collect::<Vec<_>>()
                );
                assert_eq!(
                    read.active_count,
                    cadmpeg_asm::history::archived_active_record_count(&full).unwrap()
                );
            });
        }
    }
}
