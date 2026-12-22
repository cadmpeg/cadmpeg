// SPDX-License-Identifier: Apache-2.0
//! Read a history into its state headers, ordered changes and revision table.
//! The writer reads the full child records from the source image on demand.

use super::{delta_state_from_header, delta_state_record_id, state_header, HistoryFraming};
use crate::history_records::AsmDeltaState;
use cadmpeg_asm::history::{
    frame_state_records, snapshot_revision_ids, walk_bulletin_boards, BulletinBoardItem,
    DeltaStateHeader, DeltaStateHeaderRead, DeltaStateView, StateRecords,
};
use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;

pub(super) struct Compact {
    pub headers: Vec<AsmDeltaState>,
    pub views: Vec<DeltaStateView<'static>>,
    pub frames: Vec<StateRecords>,
    pub errors: Vec<String>,
    pub edges: Vec<(u64, u64)>,
    pub active_count: Option<usize>,
    pub revisions: Vec<i64>,
    pub prefetched_prefix: Option<Vec<cadmpeg_asm::sab::Record>>,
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
    let offset = offsets[ordinal];
    let header = match state_header(bytes, offset, width) {
        DeltaStateHeaderRead::Framed(header) => header,
        DeltaStateHeaderRead::Unframed => return Ok(None),
        DeltaStateHeaderRead::Invalid => {
            return Err(CodecError::malformed(format_args!(
                "the ASM delta_state record at byte {offset} of {stream} has a missing or mistagged header integer"
            )));
        }
    };
    let mut changes = Vec::new();
    let end = walk_bulletin_boards(bytes, header.body_start, width, |item| {
        if let BulletinBoardItem::Change { kind, .. } = item {
            changes.push(kind);
        }
    }).ok_or_else(|| CodecError::malformed(format_args!(
        "the bulletin boards of the ASM delta_state record at byte {offset} of {stream} do not frame"
    )))?;
    Ok(Some(Span {
        header,
        view: DeltaStateView {
            state_id: header.state_id,
            node_index: header.node_index,
            previous_ref: (header.previous >= 0).then_some(header.previous),
            next_ref: (header.next >= 0).then_some(header.next),
            changes,
            records: Vec::new(),
        },
        frames: frame_state_records(ctx, bytes, end, offsets.get(ordinal + 1).copied(), width)?,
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
    let offsets = &framing.delta_offsets;
    let read = |local: &DecodeContext<'_>, &ordinal: &usize| {
        span(local, bytes, stream, width, offsets, ordinal)
    };
    let mut spans = Vec::with_capacity(offsets.len());
    let mut committed = 0;
    let mut prefetched_prefix = None;
    if workers > 1 && offsets.len() >= 16 && bytes.len() >= 256 << 10 {
        let indices = (0..offsets.len()).collect::<Vec<_>>();
        let active_range = cadmpeg_asm::asm_header::record_stream_start(bytes).map(|start| {
            let limit = cadmpeg_asm::asm_header::solved_record_limit(bytes).unwrap_or(bytes.len());
            (start, limit)
        });
        let beside = active_range.map(|(start, limit)| {
            move |local: &DecodeContext<'_>| {
                cadmpeg_asm::sab::frame(local, bytes, start, limit, width, None).ok()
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
            committed += 1;
        }
        if committed == offsets.len() {
            if let Some(active_fork) = active_fork {
                if ctx.commit_fork(&active_fork) {
                    prefetched_prefix = Some(active_fork.value);
                }
            }
        }
    }
    for ordinal in committed..offsets.len() {
        spans.extend(read(ctx, &ordinal)?);
    }
    let mut headers = Vec::new();
    let mut views = Vec::with_capacity(spans.len());
    let mut frames = Vec::with_capacity(spans.len());
    let mut errors = Vec::new();
    let mut edges = Vec::new();
    let mut count = 0;
    let mut boundary = false;
    let mut only_boundaries = true;
    for Span {
        header,
        view,
        frames: records,
    } in spans
    {
        if bind {
            headers.push(delta_state_from_header(
                header,
                delta_state_record_id(&header, stream),
                &framing.history_id,
                Vec::new(),
                Vec::new(),
            ));
        }
        views.push(view);
        match &records {
            StateRecords::Empty => (),
            StateRecords::Unframed { error, .. } => {
                count += 1;
                only_boundaries = false;
                if bind {
                    errors.push(error.clone());
                    edges.push((0, 0));
                }
            }
            StateRecords::Framed(rows) => {
                for row in rows {
                    let end = row.name == "End-of-ASM-data";
                    if !end {
                        count += 1;
                    }
                    boundary = true;
                    only_boundaries &= end || row.name == "End-of-ASM-History-Section";
                    if bind {
                        edges.push((
                            u64_from_index(row.index),
                            if row.name == "edge" {
                                u64_from_index(count)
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
    let ids = snapshot_revision_ids(views.iter().flat_map(|v| v.changes.iter().copied()), count);
    let active_count = match &ids {
        Some(ids) => usize::try_from(ids.start).ok().filter(|n| *n > 0),
        None if boundary && only_boundaries => cadmpeg_asm::history::inserted_record_count(&views),
        None => None,
    };
    for (_, revision) in &mut edges {
        if *revision != 0 {
            *revision = ids
                .as_ref()
                .and_then(|ids| u64::try_from(ids.start).ok())
                .map_or(0, |start| start + (*revision - 1));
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
        prefetched_prefix,
    })
}

impl Compact {
    pub(super) fn archive(
        &mut self,
        ctx: &DecodeContext<'_>,
        bytes: &[u8],
        width: RefWidth,
    ) -> Result<Option<crate::history_records::CachedRecordArchive>, CodecError> {
        let Some(records) = cadmpeg_asm::history::dense_record_archive_with_prefix(
            ctx,
            bytes,
            width,
            &self.views,
            std::mem::take(&mut self.frames),
            (self.active_count, self.revisions.len()),
            self.prefetched_prefix.take(),
        )?
        else {
            return Ok(None);
        };
        let version = cadmpeg_asm::asm_header::parse(bytes)
            .and_then(|header| header.metadata.save_format_version);
        let subtypes = cadmpeg_asm::nurbs::toks::SubtypeTable::from_records(&records)
            .with_save_format_version(version);
        let active_count = i64::try_from(records.len() - self.revisions.len())
            .map_err(|_| CodecError::malformed("active revision count exceeds i64"))?;
        Ok(Some(crate::history_records::CachedRecordArchive {
            archive: crate::history_records::archive::HistoricalRecordArchive::from_rows(records),
            active_count,
            archived_ids: std::mem::take(&mut self.revisions),
            subtypes,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{history_stream::DesignScale, with_decode_context};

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
        let framing = HistoryFraming::scan(&bytes, stream);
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
