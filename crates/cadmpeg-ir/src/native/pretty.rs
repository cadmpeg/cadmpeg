// SPDX-License-Identifier: Apache-2.0
//! Native arenas written as pretty JSON from the stored text of their records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use crate::json_text::pretty::{pretty_format_compact_json, Pretty, PrettyText};
use crate::json_text::{Nesting, RawJsonChunk};
use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use serde::Serialize;

use super::{Native, NativeRecord};

impl PrettyRecords<'_, '_> {
    fn serialize_on<R: std::borrow::Borrow<NativeRecord> + Sync, S: serde::Serializer>(
        &self,
        records: &[R],
        serializer: S,
        workers: usize,
    ) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;

        const PARALLEL_RECORDS: usize = 128;
        const PARALLEL_BYTES: usize = 64 << 10;
        const CHUNK_RECORDS: usize = 512;
        const CHUNK_BYTES: usize = 256 << 10;
        const WAITING_BYTES: usize = 64 << 20;

        let mut seq = serializer.serialize_seq(Some(records.len()))?;
        let serial = |seq: &mut S::SerializeSeq, records: &[R]| {
            records.iter().try_for_each(|record| {
                seq.serialize_element(&DigestNativeRecord {
                    ctx: self.ctx,
                    record: record.borrow(),
                })
            })
        };
        if crate::arena_records::probe::probing() {
            let headroom = crate::arena_records::probe::current_headroom();
            let check = |r: &R| {
                let n = r.borrow().nesting();
                n.levels
                    .checked_add(NATIVE_RECORD_INDENT_LEVEL)
                    .is_some_and(|d| d <= crate::bounds::MAX_DOCUMENT_DEPTH)
                    && n.containers
                        .checked_add(NATIVE_RECORD_INDENT_LEVEL)
                        .is_some_and(|d| d <= crate::bounds::MAX_DOCUMENT_DEPTH)
                    && headroom.is_none_or(|limit| {
                        cadmpeg_core::decode::u64_from_index(n.levels.max(2)) <= limit
                    })
            };
            let all_ok = if workers > 1 && records.len() >= 2048 {
                let chunk_len = records
                    .len()
                    .checked_sub(1)
                    .and_then(|n| n.checked_div(workers))
                    .and_then(|q| q.checked_add(1))
                    .map_or(512, |q| q.max(512));
                let chunks: Vec<&[R]> = records.chunks(chunk_len).collect();
                cadmpeg_core::parallelism::Schedule::at_once(workers)
                    .map(chunks.len(), |at| chunks[at].iter().all(check))
                    .into_iter()
                    .all(|ok| ok)
            } else {
                records.iter().all(check)
            };
            if all_ok {
                return seq.end();
            }
            serial(&mut seq, records)?;
            return seq.end();
        }
        if workers <= 1
            || cfg!(target_arch = "wasm32")
            || records.len() < 2
            || (records.len() < PARALLEL_RECORDS
                && records
                    .iter()
                    .try_fold(0_usize, |acc, r| acc.checked_add(r.borrow().text_len()))
                    .is_some_and(|total| total < PARALLEL_BYTES))
        {
            serial(&mut seq, records)?;
            return seq.end();
        }
        let chunks = cadmpeg_core::parallelism::weighted_runs(
            records.iter().map(|record| record.borrow().text_len()),
            CHUNK_RECORDS,
            CHUNK_BYTES,
        );
        let workers = workers.min(chunks.len());
        let pool = std::sync::Mutex::new(Vec::<String>::with_capacity(workers));
        let Some(window_items) = workers.checked_mul(4) else {
            serial(&mut seq, records)?;
            return seq.end();
        };
        let mut written = Ok(());
        cadmpeg_core::parallelism::stream(
            chunks.len(),
            workers,
            cadmpeg_core::parallelism::Window {
                items: window_items,
                weight: WAITING_BYTES,
            },
            |at| {
                let spare = pool
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .pop()
                    .unwrap_or_default();
                NativeChunk::format_into(&records[chunks[at].clone()], spare)
            },
            |chunk| chunk.as_ref().map_or(0, |chunk| chunk.text.len()),
            |at, chunk| {
                let records = &records[chunks[at].clone()];
                written = match chunk {
                    Some(chunk) => {
                        let res = if self.ctx.is_none_or(|ctx| {
                            cadmpeg_core::decode::u64_from_index(chunk.nesting.levels)
                                <= ctx.nesting_headroom()
                        }) {
                            chunk.write(&mut seq, self.ctx, records.len())
                        } else {
                            serial(&mut seq, records)
                        };
                        let mut text = chunk.text;
                        if text.capacity() <= POOLED_CHUNK_BYTES_LIMIT {
                            let mut guard = pool
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            if guard.len() < workers {
                                text.clear();
                                guard.push(text);
                            }
                        }
                        res
                    }
                    None => serial(&mut seq, records),
                };
                written.is_ok()
            },
        );
        written?;
        seq.end()
    }
}

const POOLED_CHUNK_BYTES_LIMIT: usize = 4 << 20;

const LARGEST_CHUNK_RECORD: usize = 64 << 20;

struct NativeChunk {
    text: String,
    nesting: Nesting,
}

impl NativeChunk {
    fn format_into<R: std::borrow::Borrow<NativeRecord>>(
        records: &[R],
        mut text: String,
    ) -> Option<Self> {
        if records.first()?.borrow().text_len() > LARGEST_CHUNK_RECORD {
            return None;
        }
        let reserve = records.iter().try_fold(0_usize, |acc, record| {
            let len = record.borrow().text_len().checked_mul(2)?.checked_add(12)?;
            acc.checked_add(len)
        })?;
        text.clear();
        if let Some(extra) = reserve.checked_sub(text.capacity()).filter(|&n| n > 0) {
            text.reserve(extra);
        }
        let mut nesting = Nesting {
            levels: 1,
            containers: 0,
        };
        for (at, record) in records.iter().enumerate() {
            if at > 0 {
                text.push_str(",\n");
                for _ in 0..const { 2 * NATIVE_RECORD_INDENT_LEVEL } {
                    text.push(' ');
                }
            }
            let record =
                pretty_format_record(record.borrow(), NATIVE_RECORD_INDENT_LEVEL, &mut text);
            if record
                .levels
                .checked_add(NATIVE_RECORD_INDENT_LEVEL)
                .is_none_or(|d| d > crate::bounds::MAX_DOCUMENT_DEPTH)
            {
                return None;
            }
            nesting.levels = nesting.levels.max(record.levels);
            nesting.containers = nesting.containers.max(record.containers);
        }
        Some(Self { text, nesting })
    }

    fn write<Q: serde::ser::SerializeSeq>(
        &self,
        seq: &mut Q,
        ctx: Option<&DecodeContext<'_>>,
        count: usize,
    ) -> Result<(), Q::Error> {
        let mut held = Vec::new();
        if let Some(ctx) = ctx {
            for _ in 2..self.nesting.levels {
                held.push(ctx.enter_nested("walk document digest").map_err(|_| {
                    serde::ser::Error::custom("canonical JSON resource admission refused")
                })?);
            }
        }
        crate::bounds::note_records(self.text.len(), self.nesting.containers, count);
        let written = seq.serialize_element(&RawJsonChunk(&self.text));
        crate::bounds::clear_balanced();
        written
    }
}

struct DigestNativeRecord<'a, 'input> {
    ctx: Option<&'a DecodeContext<'input>>,
    record: &'a NativeRecord,
}

pub(crate) struct PrettyNative<'a, 'input> {
    pub(crate) ctx: Option<&'a DecodeContext<'input>>,
    pub(crate) native: &'a Native,
}

impl Serialize for PrettyNative<'_, '_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.native.0.iter().map(|(codec, namespace)| {
            (
                codec,
                PrettyArenas {
                    ctx: self.ctx,
                    arenas: namespace.arenas(),
                },
            )
        }))
    }
}

struct PrettyArenas<'a, 'input> {
    ctx: Option<&'a DecodeContext<'input>>,
    arenas: &'a BTreeMap<cadmpeg_core::text::NonBlankString, Vec<NativeRecord>>,
}

impl Serialize for PrettyArenas<'_, '_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.arenas.iter().map(|(arena, records)| {
            (
                arena,
                PrettyRecords {
                    ctx: self.ctx,
                    records,
                },
            )
        }))
    }
}

pub(crate) struct PrettyRecords<'a, 'input> {
    pub(crate) ctx: Option<&'a DecodeContext<'input>>,
    pub(crate) records: &'a [NativeRecord],
}

impl Serialize for PrettyRecords<'_, '_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let workers = crate::arena_records::effective_workers();
        if self.records.is_sorted_by(|a, b| a.id() <= b.id()) {
            self.serialize_on(self.records, serializer, workers)
        } else {
            let mut sorted: Vec<_> = self.records.iter().collect();
            sorted.sort_by(|left, right| left.id().cmp(right.id()));
            self.serialize_on(&sorted, serializer, workers)
        }
    }
}

const NATIVE_RECORD_INDENT_LEVEL: usize = 4;

fn pretty_format_record<T: PrettyText>(
    record: &NativeRecord,
    base_indent: usize,
    out: &mut T,
) -> Nesting {
    let (id, fields) = record.format_parts();
    let Some(id) = id else {
        return pretty_format_compact_json(fields, base_indent, out);
    };
    let member_indent = base_indent.checked_add(1).unwrap_or(base_indent);
    out.push('{');
    out.push_line(false, member_indent);
    out.push_str("\"id\": \"");
    out.push_str(id);
    out.push('"');
    if fields != "}" {
        out.push_line(true, member_indent);
    }
    let mut pretty = Pretty {
        depth: 1,
        max_depth: 2,
        containers: 1,
    };
    pretty.feed(fields, base_indent, out);
    pretty.nesting()
}

impl Serialize for DigestNativeRecord<'_, '_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        use std::cell::RefCell;

        thread_local! {
            static PRETTY_SCRATCH: RefCell<String> = const { RefCell::new(String::new()) };
        }

        let nesting = self.record.nesting();
        let max_depth = nesting.levels;
        let probing = crate::arena_records::probe::probing();
        let headroom = if probing {
            crate::arena_records::probe::current_headroom()
        } else {
            self.ctx.map(DecodeContext::nesting_headroom)
        };
        if (max_depth
            .checked_add(NATIVE_RECORD_INDENT_LEVEL)
            .is_none_or(|d| d > crate::bounds::MAX_DOCUMENT_DEPTH)
            && (!probing
                || (self.ctx.is_some()
                    && headroom.is_some_and(|limit| {
                        cadmpeg_core::decode::u64_from_index(max_depth) > limit
                    }))))
            || (probing
                && self.ctx.is_some()
                && max_depth > 2
                && headroom
                    .is_some_and(|limit| cadmpeg_core::decode::u64_from_index(max_depth) > limit))
        {
            return self.record.serialize(serializer);
        }
        if !probing {
            if let (Some(ctx), Some(extra)) =
                (self.ctx, max_depth.checked_sub(2).filter(|&e| e > 0))
            {
                let enter = || {
                    ctx.enter_nested("walk document digest").map_err(|_| {
                        serde::ser::Error::custom("canonical JSON resource admission refused")
                    })
                };
                match extra {
                    1 => {
                        let _g1 = enter()?;
                    }
                    2 => {
                        let _g1 = enter()?;
                        let _g2 = enter()?;
                    }
                    3 => {
                        let _g1 = enter()?;
                        let _g2 = enter()?;
                        let _g3 = enter()?;
                    }
                    4 => {
                        let _g1 = enter()?;
                        let _g2 = enter()?;
                        let _g3 = enter()?;
                        let _g4 = enter()?;
                    }
                    _ => {
                        let mut guards = Vec::new();
                        guards.try_reserve_exact(extra).map_err(|_| {
                            serde::ser::Error::custom("native pretty guard allocation failed")
                        })?;
                        for _ in 0..extra {
                            guards.push(enter()?);
                        }
                    }
                }
            }
        }
        let mut state = serializer.serialize_struct("$serde_json::private::RawValue", 1)?;
        let mut write = |text: &str| {
            crate::bounds::note_balanced(text.len(), nesting.containers);
            let written = state.serialize_field("$serde_json::private::RawValue", text);
            crate::bounds::clear_balanced();
            written
        };
        if probing {
            write("")?;
        } else {
            PRETTY_SCRATCH.with(|scratch| {
                let mut buf = scratch.borrow_mut();
                buf.clear();
                buf.reserve(
                    self.record
                        .text_len()
                        .checked_add(128)
                        .unwrap_or(self.record.text_len()),
                );
                pretty_format_record(self.record, NATIVE_RECORD_INDENT_LEVEL, &mut *buf);
                let result = write(&buf);
                if buf.capacity() > const { 64 * 1024 } {
                    *buf = String::new();
                }
                result
            })?;
        }
        state.end()
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn pretty_format_parts_matches_full_text_and_handles_large_records() {
        let records = [
            cadmpeg_core::json!({"id": "test:scope:kind#0"}),
            cadmpeg_core::json!({
                "id": "test:scope:kind#1",
                "nested": {"k": [1, -0.0, {"x": []}]},
                "text": "a\"b{}[],:"
            }),
            cadmpeg_core::json!({
                "id": "test:scope:kind#2",
                "large": "x".repeat(3 << 20)
            }),
        ];
        for value in &records {
            let record = crate::native::NativeRecord::from_typed(value).unwrap();
            assert!(record.format_parts().0.is_some());
            for indent in [0, super::NATIVE_RECORD_INDENT_LEVEL] {
                let mut parts = String::new();
                let nesting = super::pretty_format_record(&record, indent, &mut parts);
                let mut full = String::new();
                let expected = crate::json_text::pretty::pretty_format_compact_json(
                    &record.full_text(),
                    indent,
                    &mut full,
                );
                assert_eq!(parts, full);
                assert_eq!(nesting.levels, expected.levels);
                assert_eq!(nesting.containers, expected.containers);
            }
        }
    }

    #[test]
    fn pretty_records_replay_the_exact_depth_refusal() {
        use crate::hash::finite_json::admission::CanonicalAdmission;
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        struct Arena<'a, 'input>(super::PrettyRecords<'a, 'input>, usize);
        impl serde::Serialize for Arena<'_, '_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                self.0.serialize_on(self.0.records, serializer, self.1)
            }
        }
        let records: Vec<_> = (0..1050)
            .map(|at| {
                let nested = if at == 800 {
                    cadmpeg_core::json!([[[[1]]]])
                } else {
                    cadmpeg_core::json!([])
                };
                let value =
                    cadmpeg_core::json!({"id":format!("test:model:item#{at}"), "nested":nested});
                let record = crate::native::NativeRecord::from_typed(&value).unwrap();
                assert_eq!(
                    record.nesting(),
                    crate::json_text::pretty::compact_nesting(&record.full_text())
                );
                record
            })
            .collect();
        let run = |workers, depth| {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::default();
            policy.limits.max_recursion_depth = depth;
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            let mut out = Vec::new();
            let records = Arena(
                super::PrettyRecords {
                    ctx: Some(&ctx),
                    records: &records,
                },
                workers,
            );
            let result = crate::hash::finite_json::write_json_erased(
                CanonicalAdmission::limited(&ctx, "walk document digest"),
                crate::hash::finite_json::JsonFloats::Canonical,
                None,
                &mut out,
                &|serializer| serde::Serialize::serialize(&[[[&records]]], serializer),
            );
            (result.is_ok(), ctx.resource_refusal(), out)
        };
        for depth in [5, 7, 10, 256] {
            let serial = run(1, depth);
            let parallel = run(4, depth);
            assert_eq!((serial.0, &serial.1), (parallel.0, &parallel.1));
            assert!(serial.2 == parallel.2, "different bytes at depth {depth}");
            assert_eq!(serial.1.is_some(), depth < 8);
        }
    }
}
