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

const PARALLEL_RECORDS: usize = 128;

const CHUNK_RECORDS: usize = 512;
const MIN_CHUNK_RECORDS: usize = 4;

const HEAVY_PARALLEL_RECORDS: usize = 2;
const HEAVY_CHUNK_RECORDS: usize = 16;
const HEAVY_MIN_CHUNK_RECORDS: usize = 1;

const STD_CHUNK_WEIGHT_LIMIT: usize = 2048;
const HEAVY_CHUNK_WEIGHT_LIMIT: usize = 2048;

pub(crate) const INTRA_PARALLEL_WEIGHT: usize = 4096;
const FORCE_INTRA_PARALLEL_WEIGHT: usize = 32_768;

const CHUNKS_PER_WORKER: usize = 8;

const WAITING_BYTES: usize = 32 << 20;

const POOLED_CHUNK_BYTES_LIMIT: usize = 4 << 20;

#[cfg(test)]
std::thread_local! {
    static TEST_WORKERS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn with_test_workers<R>(workers: usize, f: impl FnOnce() -> R) -> R {
    struct Reset(Option<usize>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_WORKERS.with(|cell| cell.set(self.0));
        }
    }
    let prev = TEST_WORKERS.with(|cell| cell.replace(Some(workers)));
    let _reset = Reset(prev);
    f()
}

pub(crate) fn effective_workers() -> usize {
    #[cfg(test)]
    if let Some(workers) = TEST_WORKERS.with(std::cell::Cell::get) {
        return workers;
    }
    cadmpeg_core::parallelism()
}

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
            effective_workers(),
            &STANDARD_ARENA,
            T::weight,
        )
    }
}

pub(crate) fn heavy_records<V, T, S>(records: &V, serializer: S) -> Result<S::Ok, S::Error>
where
    V: AsRef<[T]> + ?Sized,
    T: Serialize + Sync + RecordWeight,
    S: Serializer,
{
    records_with_config(
        records.as_ref(),
        serializer,
        effective_workers(),
        &HEAVY_ARENA,
        T::weight,
    )
}

pub(crate) fn serialize_pairs<K, V, S>(
    map: &std::collections::BTreeMap<K, V>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    K: Serialize + Sync,
    V: Serialize + Sync,
    S: Serializer,
{
    struct Pair<'a, K, V>(&'a K, &'a V);

    impl<K: Serialize, V: Serialize> Serialize for Pair<'_, K, V> {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            use serde::ser::SerializeTuple;
            let mut tuple = s.serialize_tuple(2)?;
            tuple.serialize_element(self.0)?;
            tuple.serialize_element(self.1)?;
            tuple.end()
        }
    }

    impl<K, V> RecordWeight for Pair<'_, K, V> {
        const HEAVY: bool = false;
    }

    if map.len() >= PARALLEL_RECORDS
        && effective_workers() > 1
        && cadmpeg_core::finite_json::current_walk().is_some()
    {
        let pairs: Vec<Pair<'_, K, V>> = map.iter().map(|(k, v)| Pair(k, v)).collect();
        return records(&pairs, serializer);
    }
    cadmpeg_core::distinct_keys::pairs::serialize(map, serializer)
}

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
    let pool = std::sync::Mutex::new(Vec::<String>::with_capacity(pool_cap));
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
    let worth_parallel = workers > 1
        && records.len() >= 2
        && (records.len() >= cfg.parallel
            || records
                .iter()
                .map(&weight_of)
                .try_fold(0usize, usize::checked_add)
                .is_none_or(|sum| sum >= cfg.parallel));
    let walk = worth_parallel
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
        for record in records {
            seq.serialize_element(record)?;
        }
        return seq.end();
    }
    if cfg.heavy {
        let straggler_limit = records
            .iter()
            .map(&weight_of)
            .try_fold(0usize, usize::checked_add)
            .and_then(|total| total.checked_mul(2));
        let mut run_start = 0usize;
        for (at, record) in records.iter().enumerate() {
            let weight = weight_of(record);
            let is_straggler = straggler_limit.is_some_and(|limit| {
                weight
                    .checked_mul(workers)
                    .is_none_or(|scaled| scaled > limit)
            });
            let intra_parallel = weight >= INTRA_PARALLEL_WEIGHT
                && (weight >= FORCE_INTRA_PARALLEL_WEIGHT || records.len() < 2 || is_straggler);
            if intra_parallel {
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

struct Rendered {
    text: String,
    nesting: usize,
}

fn render<T: Serialize>(
    records: &[T],
    level: usize,
    floats: JsonFloats,
    mut text: String,
) -> Option<Rendered> {
    crate::bounds::take_expression_past();
    text.clear();
    let mut batch = PrettyBatch::new(floats);
    let mut nesting = 0;
    for (at, record) in records.iter().enumerate() {
        if at > 0 {
            let Ok(()) = cadmpeg_core::finite_json::line_break_str(level, true, |part| {
                text.push_str(part);
                Ok::<(), std::convert::Infallible>(())
            });
        }
        let deepest = batch
            .render_serialize_str_at(level, &mut text, record)
            .ok()?;
        if crate::bounds::take_expression_past() {
            return None;
        }
        nesting = nesting.max(deepest);
    }
    Some(Rendered { text, nesting })
}

fn write<Q: SerializeSeq, T: Serialize>(
    seq: &mut Q,
    walk: &CurrentWalkView,
    records: &[T],
    rendered: Option<Rendered>,
) -> (Result<(), Q::Error>, Option<String>) {
    match rendered {
        Some(rendered) if rendered.nesting >= 2 && walk.admits(rendered.nesting) => {
            walk.charge_next(rendered.nesting - 1);
            crate::bounds::note_records(rendered.text.len(), rendered.nesting, records.len());
            let written = seq.serialize_element(&crate::hash::RawJsonChunk(&rendered.text));
            crate::bounds::clear_balanced();
            (written, Some(rendered.text))
        }
        other => (
            records
                .iter()
                .try_for_each(|record| seq.serialize_element(record)),
            other.map(|r| r.text),
        ),
    }
}
