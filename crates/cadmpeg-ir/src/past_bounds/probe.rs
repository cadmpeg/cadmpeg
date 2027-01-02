// SPDX-License-Identifier: Apache-2.0
//! The records of a document past a bound of §2.5, found from the calls that
//! write its canonical JSON instead of from the text.
//!
//! The decode wrapper finds them with [`Measure`](super::Measure) while it
//! writes the canonical JSON for the content digest. A decode whose caller
//! reads no digest still gives them up, and [`probe`] finds them without the
//! text: it takes the same walk through the same `Serialize` code, opens and
//! closes the JSON containers each call writes as `serde_json` writes them,
//! and enters the walk's depth admission at each call as the canonical writer

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
//! does. It therefore finds the records and values that [`Measure`] finds,
//! and stops with the error the writer stops with, without formatting a
//! number or hashing a byte.
//!
//! [`Measure`]: super::Measure

use cadmpeg_core::decode::{DecodeContext, DepthGuard, ResourceLimit};
use serde::ser::Error as _;

use super::{Measured, Places, FOLLOWED, KEYED};
use crate::arena_records::probe::{
    admission_refused, Floats, Open, Probe, ProbeMode, ProbeRun, Probing, PENDING_ARENA, PROBE_RUN,
};
use crate::bounds::{clear_balanced, take_expression_past, Bound};
use crate::hash::finite_json::admission::CanonicalAdmission;
use crate::hash::finite_json::CanonicalJsonError;

pub(crate) fn probe(
    admission: CanonicalAdmission<'_, '_>,
    floats: Floats,
    write: &dyn Fn(
        cadmpeg_core::serde_erase::SerAdapter<'_>,
    ) -> Result<(), cadmpeg_core::serde_erase::SerError>,
) -> (Result<(), CanonicalJsonError>, Measured) {
    probe_with_workers(admission, floats, cadmpeg_core::parallelism(), write)
}

pub(crate) fn probe_with_workers(
    admission: CanonicalAdmission<'_, '_>,
    floats: Floats,
    workers: usize,
    write: &dyn Fn(
        cadmpeg_core::serde_erase::SerAdapter<'_>,
    ) -> Result<(), cadmpeg_core::serde_erase::SerError>,
) -> (Result<(), CanonicalJsonError>, Measured) {
    let headroom = admission.context().map(|(ctx, _)| ctx.nesting_headroom());
    let _probing = Probing::start_with_run(ProbeRun {
        workers,
        floats,
        initial_headroom: headroom,
        depth_at_arena: 0,
        local_depth_at_arena: 0,
    });
    take_expression_past();
    clear_balanced();
    let mut probe = Probe {
        floats,
        headroom,
        local_depth: 0,
        depth: 0,
        open: Vec::new(),
        mode: FullMode {
            admission: admission.context(),
            places: Places {
                levels: Vec::new(),
                found: Measured::default(),
            },
            guards: Vec::new(),
            refused: None,
            resource: None,
        },
    };
    let outcome = cadmpeg_core::serde_erase::serialize_with(&mut probe, write);
    let FullMode {
        places,
        mut guards,
        refused,
        resource,
        ..
    } = probe.mode;
    drop(guards.drain(..));
    let mut measured = places.found;
    if take_expression_past() {
        measured
            .outside
            .entry(super::Outside {
                field: String::new(),
                entry: None,
            })
            .or_insert(Bound::Expression);
    }
    let result = if let Some(limit) = resource {
        Err(CanonicalJsonError::Resource(limit.into()))
    } else if let Some(value) = refused {
        Err(CanonicalJsonError::NonFinite { value })
    } else {
        outcome.map_err(CanonicalJsonError::Serialize)
    };
    (result, measured)
}

struct FullMode<'c, 'i> {
    admission: Option<(&'c DecodeContext<'i>, &'static str)>,
    places: Places,
    guards: Vec<DepthGuard<'c>>,
    refused: Option<f64>,
    resource: Option<ResourceLimit>,
}

impl ProbeMode for FullMode<'_, '_> {
    fn push_overflow(&mut self, headroom: Option<u64>) -> Result<(), serde_json::Error> {
        let (Some(headroom), Some((ctx, operation))) = (headroom, self.admission) else {
            return Ok(());
        };
        while cadmpeg_core::decode::u64_from_index(self.guards.len()) < headroom {
            match ctx.enter_nested_limit(operation) {
                Ok(guard) => self.guards.push(guard),
                Err(limit) => {
                    self.resource.get_or_insert(limit);
                    return Err(admission_refused());
                }
            }
        }
        match ctx.enter_nested_limit(operation) {
            Ok(guard) => {
                self.guards.push(guard);
                Ok(())
            }
            Err(limit) => {
                self.resource.get_or_insert(limit);
                Err(admission_refused())
            }
        }
    }

    fn pop_to(&mut self, local_depth: u64) {
        while cadmpeg_core::decode::u64_from_index(self.guards.len()) > local_depth {
            self.guards.pop();
        }
    }

    fn refuse_float(&mut self, value: f64) -> serde_json::Error {
        self.refused = Some(value);
        serde_json::Error::custom(format_args!("non-finite float {value}"))
    }

    fn open(&mut self, depth: &mut usize, array: bool) {
        self.places.open(depth, array);
    }

    fn close(&mut self, depth: &mut usize, array: bool) {
        self.places.close(depth, array);
    }

    fn comma(&mut self, depth: usize) {
        self.places.comma(depth);
    }

    fn key(&mut self, depth: usize, key: &str) {
        self.places.key(depth, key);
    }

    fn keyed(&self, depth: usize) -> bool {
        self.places.levels.len() == depth && depth <= KEYED
    }

    fn mark_doc(&mut self) {
        self.places.mark(Bound::Document);
    }

    fn sync_arena_state(&self, depth: usize, local_depth: u64) {
        if depth <= 4 {
            PROBE_RUN.with(|slot| {
                if let Some(mut run) = slot.get() {
                    run.depth_at_arena = depth;
                    run.local_depth_at_arena = local_depth;
                    slot.set(Some(run));
                }
            });
        }
    }

    fn apply_pending_parallel(&mut self, depth: usize, open: &mut [Open]) {
        PENDING_ARENA.with(|slot| {
            let mut pending = slot.borrow_mut();
            if pending.0.is_empty() && pending.1 == 0 {
                return;
            }
            let findings = std::mem::take(&mut pending.0);
            let advance = std::mem::replace(&mut pending.1, 0);
            if self.places.record_level() == Some(depth) && self.places.levels.len() == depth {
                for (idx, bound) in findings {
                    if let Some(level) = self.places.levels.last_mut() {
                        level.index = idx;
                    }
                    self.places.mark(bound);
                }
                if advance > 0 {
                    if let Some(level) = self.places.levels.last_mut() {
                        level.index = advance - 1;
                    }
                    if let Some(open) = open.last_mut() {
                        open.written = advance;
                    }
                }
            }
        });
    }
}

impl Places {
    fn key(&mut self, depth: usize, key: &str) {
        if self.levels.len() != depth || depth > KEYED {
            return;
        }
        if let Some(level) = self.levels.last_mut().filter(|level| level.expect_key) {
            level.expect_key = false;
            level.key.clear();
            push_escaped(&mut level.key, key);
        }
    }
}

fn push_escaped(out: &mut Vec<u8>, text: &str) {
    if text
        .bytes()
        .any(|byte| byte < 0x20 || byte == b'"' || byte == b'\\')
    {
        let quoted = serde_json::to_string(text).unwrap_or_default();
        out.extend_from_slice(quoted.trim_matches('"').as_bytes());
    } else {
        out.extend_from_slice(text.as_bytes());
    }
}

#[cfg(test)]
mod tests;
