// SPDX-License-Identifier: Apache-2.0
//! Arena records that a pretty JSON walk renders on worker threads.
//!
//! An arena serializes as the JSON array of its records. Inside a walk of
//! `cadmpeg_core::finite_json::write_pretty_json_erased` without struct
//! callbacks, a large arena's records render in chunks on worker threads
//! (`render_pretty_at`, at the indentation the walk writes them at) and the
//! walk writes each chunk as raw text: the bytes the walk writes itself.
//!
//! The walk passes each chunk to [`crate::bounds::Measure`] as whole records
//! (`note_records`), which it reads only where a record could pass a bound.
//!
//! The walk writes a chunk's records itself, at the chunk's position, where
//! a worker refuses one, where a record notes an expression past its bound
//! (`crate::bounds`), or where the walk's admission would refuse the depth
//! of a record. Any refusal, and what a measure of the text finds, is then
//! the walk's own.

use cadmpeg_core::finite_json::{CurrentWalkView, JsonFloats, PrettyBatch};
use cadmpeg_core::parallelism::{stream, Window};
use serde::ser::{SerializeSeq, Serializer};
use serde::Serialize;

#[cfg(test)]
mod tests;

/// The fewest records an arena holds before its records render on workers.
const PARALLEL_RECORDS: usize = 256;

/// The most and the fewest records one worker renders into one chunk of
/// text. An arena of few records splits into chunks of fewer records, so
/// that a few large records do not render on one worker.
const CHUNK_RECORDS: usize = 512;
const MIN_CHUNK_RECORDS: usize = 4;

/// Thresholds for arenas holding large per-record payloads (such as
/// `design.evaluations` and `process.states`).
const HEAVY_PARALLEL_RECORDS: usize = 4;
const HEAVY_CHUNK_RECORDS: usize = 16;
const HEAVY_MIN_CHUNK_RECORDS: usize = 1;

/// Relative weight packed into one worker chunk.
const STD_CHUNK_WEIGHT_LIMIT: usize = 2048;
const HEAVY_CHUNK_WEIGHT_LIMIT: usize = 2048;

/// Heavy records at or above this weight emit on the calling thread after
/// flushing prior parallel chunks so all pool workers are free to parallelize
/// their inner arenas.
pub(crate) const INTRA_PARALLEL_WEIGHT: usize = 4096;

/// The chunks per worker that an arena of few records splits into.
const CHUNKS_PER_WORKER: usize = 8;

/// The most bytes of rendered text that wait for the walk.
const WAITING_BYTES: usize = 32 << 20;

/// Capacity retained by a recycled chunk buffer.
const POOLED_CHUNK_BYTES_LIMIT: usize = 4 << 20;

pub(crate) trait RecordWeight {
    const HEAVY: bool;

    /// Relative serialization cost estimate used to balance chunk sizes.
    fn weight(&self) -> usize {
        1
    }
}

impl<T: RecordWeight + ?Sized> RecordWeight for &T {
    const HEAVY: bool = T::HEAVY;

    fn weight(&self) -> usize {
        (**self).weight()
    }
}

struct ArenaConfig {
    heavy: bool,
    parallel: usize,
    min_chunk: usize,
    chunk: usize,
    max_chunk_weight: usize,
}

const STANDARD_ARENA: ArenaConfig = ArenaConfig {
    heavy: false,
    parallel: PARALLEL_RECORDS,
    min_chunk: MIN_CHUNK_RECORDS,
    chunk: CHUNK_RECORDS,
    max_chunk_weight: STD_CHUNK_WEIGHT_LIMIT,
};

const HEAVY_ARENA: ArenaConfig = ArenaConfig {
    heavy: true,
    parallel: HEAVY_PARALLEL_RECORDS,
    min_chunk: HEAVY_MIN_CHUNK_RECORDS,
    chunk: HEAVY_CHUNK_RECORDS,
    max_chunk_weight: HEAVY_CHUNK_WEIGHT_LIMIT,
};

/// Serializes `records` as the JSON array of its records, as `collect_seq`
/// does, rendering a large arena on worker threads inside a pretty walk.
pub(crate) fn records<V, T, S>(records: &V, serializer: S) -> Result<S::Ok, S::Error>
where
    V: AsRef<[T]> + ?Sized,
    T: Serialize + Sync + RecordWeight,
    S: Serializer,
{
    if T::HEAVY {
        heavy_records(records, serializer)
    } else {
        records_with_config(
            records.as_ref(),
            serializer,
            cadmpeg_core::parallelism(),
            &STANDARD_ARENA,
            T::weight,
        )
    }
}

/// Serializes heavy-record arenas (`design.evaluations`, `process.states`) in
/// parallel starting at 4 records.
pub(crate) fn heavy_records<V, T, S>(records: &V, serializer: S) -> Result<S::Ok, S::Error>
where
    V: AsRef<[T]> + ?Sized,
    T: Serialize + Sync + RecordWeight,
    S: Serializer,
{
    records_with_config(
        records.as_ref(),
        serializer,
        cadmpeg_core::parallelism(),
        &HEAVY_ARENA,
        T::weight,
    )
}

/// [`records`] on up to `workers` threads.
#[cfg(test)]
fn records_on<T, S>(records: &[T], serializer: S, workers: usize) -> Result<S::Ok, S::Error>
where
    T: Serialize + Sync,
    S: Serializer,
{
    records_with_config(records, serializer, workers, &STANDARD_ARENA, |_| 1)
}

#[cfg(test)]
pub(crate) fn records_with_standard_for_test<T, S>(
    records: &[T],
    serializer: S,
    workers: usize,
) -> Result<S::Ok, S::Error>
where
    T: Serialize + Sync,
    S: Serializer,
{
    records_with_config(records, serializer, workers, &STANDARD_ARENA, |_| 1)
}

#[cfg(test)]
pub(crate) fn heavy_records_for_test<T, S>(
    records: &[T],
    serializer: S,
    workers: usize,
) -> Result<S::Ok, S::Error>
where
    T: Serialize + Sync,
    S: Serializer,
{
    records_with_config(records, serializer, workers, &HEAVY_ARENA, |_| 1)
}

#[cfg(test)]
pub(crate) fn heavy_records_weighted_for_test<T, S>(
    records: &[T],
    serializer: S,
    workers: usize,
    weight_of: impl Fn(&T) -> usize,
) -> Result<S::Ok, S::Error>
where
    T: Serialize + Sync,
    S: Serializer,
{
    records_with_config(records, serializer, workers, &HEAVY_ARENA, weight_of)
}

fn build_chunks<T>(
    records: &[T],
    workers: usize,
    cfg: &ArenaConfig,
    weight_of: &impl Fn(&T) -> usize,
) -> Vec<std::ops::Range<usize>> {
    let mut total_weight = 0usize;
    for record in records {
        let w = weight_of(record);
        match total_weight.checked_add(w) {
            Some(next) => total_weight = next,
            None => {
                total_weight = cfg
                    .max_chunk_weight
                    .checked_mul(CHUNKS_PER_WORKER * workers)
                    .unwrap_or(cfg.max_chunk_weight);
                break;
            }
        }
    }
    let target = (total_weight / (CHUNKS_PER_WORKER * workers))
        .max(cfg.min_chunk)
        .min(cfg.max_chunk_weight);
    let mut chunks = Vec::new();
    let (mut first, mut acc) = (0usize, 0usize);
    for (at, record) in records.iter().enumerate() {
        let w = weight_of(record).max(1);
        let overflowed = acc.checked_add(w).is_none_or(|sum| sum > target);
        if at > first && (at - first >= cfg.chunk || overflowed) {
            chunks.push(first..at);
            first = at;
            acc = w;
        } else {
            acc = acc.checked_add(w).unwrap_or(target);
        }
    }
    if first < records.len() {
        chunks.push(first..records.len());
    }
    chunks
}

fn emit_stream<T, Q>(
    seq: &mut Q,
    walk: &CurrentWalkView,
    records: &[T],
    workers: usize,
    cfg: &ArenaConfig,
    weight_of: &impl Fn(&T) -> usize,
) -> Result<(), Q::Error>
where
    T: Serialize + Sync,
    Q: SerializeSeq,
{
    if records.is_empty() {
        return Ok(());
    }
    if records.len() == 1 {
        return seq.serialize_element(&records[0]);
    }
    let level = walk.level();
    let floats = walk.floats();
    let chunks = build_chunks(records, workers, cfg, weight_of);
    let pool_cap = workers.min(chunks.len());
    let pool = std::sync::Mutex::new(Vec::<Vec<u8>>::with_capacity(pool_cap));
    let mut written = Ok(());
    stream(
        chunks.len(),
        workers,
        Window {
            items: 4 * workers,
            weight: WAITING_BYTES,
        },
        |at| {
            let spare = pool
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .pop()
                .unwrap_or_default();
            render(&records[chunks[at].clone()], level, floats, spare)
        },
        |rendered| rendered.as_ref().map_or(0, |rendered| rendered.text.len()),
        |at, rendered| {
            let (res, recycled) = write(seq, walk, &records[chunks[at].clone()], rendered);
            written = res;
            if let Some(mut buf) = recycled {
                if buf.capacity() <= POOLED_CHUNK_BYTES_LIMIT {
                    let mut guard = pool
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if guard.len() < pool_cap {
                        buf.clear();
                        guard.push(buf);
                    }
                }
            }
            written.is_ok()
        },
    );
    written
}

fn records_with_config<T, S>(
    records: &[T],
    serializer: S,
    workers: usize,
    cfg: &ArenaConfig,
    weight_of: impl Fn(&T) -> usize,
) -> Result<S::Ok, S::Error>
where
    T: Serialize + Sync,
    S: Serializer,
{
    let walk = (records.len() >= cfg.parallel && workers > 1)
        .then(cadmpeg_core::finite_json::current_walk)
        .flatten();
    let Some(walk) = walk else {
        if records.len() >= cfg.parallel
            && workers > 1
            && crate::bounds::probe::can_parallel_arena()
        {
            let size =
                (records.len() / (CHUNKS_PER_WORKER * workers)).clamp(cfg.min_chunk, cfg.chunk);
            if let Some(first_err) =
                crate::bounds::probe::probe_arena_chunks(records, workers, size)
            {
                let mut seq = serializer.serialize_seq(Some(records.len()))?;
                for record in &records[first_err..] {
                    seq.serialize_element(record)?;
                }
                return seq.end();
            }
        }
        return serializer.collect_seq(records);
    };
    let entered = walk.depth();
    let mut seq = serializer.serialize_seq(Some(records.len()))?;
    if walk.depth() != entered + 1 {
        // Another serializer, inside a value of the walk, opened the array.
        for record in records {
            seq.serialize_element(record)?;
        }
        return seq.end();
    }
    if cfg.heavy {
        let mut run_start = 0usize;
        for (at, record) in records.iter().enumerate() {
            if weight_of(record) >= INTRA_PARALLEL_WEIGHT {
                if at > run_start {
                    emit_stream(
                        &mut seq,
                        &walk,
                        &records[run_start..at],
                        workers,
                        cfg,
                        &weight_of,
                    )?;
                }
                // Run with all pool workers free so inner arenas parallelize.
                seq.serialize_element(record)?;
                run_start = at + 1;
            }
        }
        if run_start < records.len() {
            emit_stream(
                &mut seq,
                &walk,
                &records[run_start..],
                workers,
                cfg,
                &weight_of,
            )?;
        }
    } else {
        emit_stream(&mut seq, &walk, records, workers, cfg, &weight_of)?;
    }
    seq.end()
}

/// A chunk of records as pretty JSON text, and the deepest nesting of one of
/// them.
struct Rendered {
    text: String,
    nesting: usize,
}

/// Renders `records` as the elements of an array written at `level`,
/// separated as the walk separates them. `None` where a record does not
/// render, or notes an expression past its bound.
fn render<T: Serialize>(
    records: &[T],
    level: usize,
    floats: JsonFloats,
    mut text: Vec<u8>,
) -> Option<Rendered> {
    crate::bounds::take_expression_past();
    text.clear();
    let mut batch = PrettyBatch::new(floats);
    let mut nesting = 0;
    for (at, record) in records.iter().enumerate() {
        if at > 0 {
            text.extend_from_slice(b",\n");
            text.resize(text.len() + 2 * level, b' ');
        }
        let deepest = batch
            .render_at(level, &mut text, &|serializer| record.serialize(serializer))
            .ok()?;
        if crate::bounds::take_expression_past() {
            return None;
        }
        nesting = nesting.max(deepest);
    }
    Some(Rendered {
        text: String::from_utf8(text).ok()?,
        nesting,
    })
}

/// Writes one chunk: its rendered text where the walk admits its depth, and
/// its records one by one otherwise. Returns the chunk's backing buffer for
/// recycling when present.
fn write<Q: SerializeSeq, T: Serialize>(
    seq: &mut Q,
    walk: &CurrentWalkView,
    records: &[T],
    rendered: Option<Rendered>,
) -> (Result<(), Q::Error>, Option<Vec<u8>>) {
    match rendered {
        // Raw text enters two levels (its struct and its string); a record
        // that nests less is written by the walk.
        Some(rendered) if rendered.nesting >= 2 && walk.admits(rendered.nesting) => {
            walk.charge_next(rendered.nesting - 1);
            crate::bounds::note_records(rendered.text.len(), rendered.nesting, records.len());
            let written = seq.serialize_element(&crate::hash::RawJsonChunk(&rendered.text));
            crate::bounds::clear_balanced();
            (written, Some(rendered.text.into_bytes()))
        }
        other => (
            records
                .iter()
                .try_for_each(|record| seq.serialize_element(record)),
            other.map(|r| r.text.into_bytes()),
        ),
    }
}
