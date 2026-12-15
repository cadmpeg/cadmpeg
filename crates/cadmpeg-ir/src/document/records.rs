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

use cadmpeg_core::finite_json::{render_pretty_at, CurrentWalkView, JsonFloats};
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
const CHUNK_RECORDS: usize = 256;
const MIN_CHUNK_RECORDS: usize = 4;

/// Thresholds for arenas holding large per-record payloads (such as
/// `design.evaluations` and `process.states`).
const HEAVY_PARALLEL_RECORDS: usize = 4;
const HEAVY_CHUNK_RECORDS: usize = 8;
const HEAVY_MIN_CHUNK_RECORDS: usize = 1;

/// The chunks per worker that an arena of few records splits into.
const CHUNKS_PER_WORKER: usize = 8;

/// The most bytes of rendered text that wait for the walk.
const WAITING_BYTES: usize = 64 << 20;

pub(super) trait RecordWeight {
    const HEAVY: bool;
}

impl<T: RecordWeight + ?Sized> RecordWeight for &T {
    const HEAVY: bool = T::HEAVY;
}

struct ArenaConfig {
    parallel: usize,
    min_chunk: usize,
    chunk: usize,
}

const STANDARD_ARENA: ArenaConfig = ArenaConfig {
    parallel: PARALLEL_RECORDS,
    min_chunk: MIN_CHUNK_RECORDS,
    chunk: CHUNK_RECORDS,
};

const HEAVY_ARENA: ArenaConfig = ArenaConfig {
    parallel: HEAVY_PARALLEL_RECORDS,
    min_chunk: HEAVY_MIN_CHUNK_RECORDS,
    chunk: HEAVY_CHUNK_RECORDS,
};

/// Serializes `records` as the JSON array of its records, as `collect_seq`
/// does, rendering a large arena on worker threads inside a pretty walk.
pub(super) fn records<V, T, S>(records: &V, serializer: S) -> Result<S::Ok, S::Error>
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
        )
    }
}

/// Serializes heavy-record arenas (`design.evaluations`, `process.states`) in
/// parallel starting at 4 records.
pub(super) fn heavy_records<V, T, S>(records: &V, serializer: S) -> Result<S::Ok, S::Error>
where
    V: AsRef<[T]> + ?Sized,
    T: Serialize + Sync,
    S: Serializer,
{
    records_with_config(
        records.as_ref(),
        serializer,
        cadmpeg_core::parallelism(),
        &HEAVY_ARENA,
    )
}

/// [`records`] on up to `workers` threads.
#[cfg(test)]
fn records_on<T, S>(records: &[T], serializer: S, workers: usize) -> Result<S::Ok, S::Error>
where
    T: Serialize + Sync,
    S: Serializer,
{
    records_with_config(records, serializer, workers, &STANDARD_ARENA)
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
    records_with_config(records, serializer, workers, &STANDARD_ARENA)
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
    records_with_config(records, serializer, workers, &HEAVY_ARENA)
}

fn records_with_config<T, S>(
    records: &[T],
    serializer: S,
    workers: usize,
    cfg: &ArenaConfig,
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
    let level = walk.level();
    let floats = walk.floats();
    let size = (records.len() / (CHUNKS_PER_WORKER * workers)).clamp(cfg.min_chunk, cfg.chunk);
    let chunk = |at: usize| &records[at * size..records.len().min((at + 1) * size)];
    let mut written = Ok(());
    stream(
        records.len().div_ceil(size),
        workers,
        Window {
            items: 4 * workers,
            weight: WAITING_BYTES,
        },
        |at| render(chunk(at), level, floats),
        |rendered| rendered.as_ref().map_or(0, |rendered| rendered.text.len()),
        |at, rendered| {
            written = write(&mut seq, &walk, chunk(at), rendered);
            written.is_ok()
        },
    );
    written?;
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
fn render<T: Serialize>(records: &[T], level: usize, floats: JsonFloats) -> Option<Rendered> {
    crate::bounds::take_expression_past();
    let mut text = Vec::new();
    let mut nesting = 0;
    for (at, record) in records.iter().enumerate() {
        if at > 0 {
            text.extend_from_slice(b",\n");
            text.resize(text.len() + 2 * level, b' ');
        }
        let deepest = render_pretty_at(level, floats, &mut text, &|serializer| {
            record.serialize(serializer)
        })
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
/// its records one by one otherwise.
fn write<Q: SerializeSeq, T: Serialize>(
    seq: &mut Q,
    walk: &CurrentWalkView,
    records: &[T],
    rendered: Option<Rendered>,
) -> Result<(), Q::Error> {
    match rendered {
        // Raw text enters two levels (its struct and its string); a record
        // that nests less is written by the walk.
        Some(rendered) if rendered.nesting >= 2 && walk.admits(rendered.nesting) => {
            walk.charge_next(rendered.nesting - 1);
            crate::bounds::note_records(rendered.text.len(), rendered.nesting, records.len());
            let written = seq.serialize_element(&crate::hash::RawJsonChunk(&rendered.text));
            crate::bounds::clear_balanced();
            written
        }
        _ => records
            .iter()
            .try_for_each(|record| seq.serialize_element(record)),
    }
}
