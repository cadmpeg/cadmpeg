// SPDX-License-Identifier: Apache-2.0
//! Topology roots built on several threads.
//!
//! Each root is built from the same immutable sources in its own decode
//! context resumed from one checkpoint. The results are accepted in root
//! order while each root's build succeeds and its resource trace replays
//! against the caller's context. From the first root that fails either, the
//! roots are built on the calling thread, so the outcomes, losses, charges
//! and any refusal are those of a serial build.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use cadmpeg_core::decode::{DecodeArena, DecodeCheckpoint, DecodeContext, DecodeTrace};
use cadmpeg_core::CodecError;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::report::loss::LossNote;

use super::{
    build, BuildOutcome, BuildSources, EdgeDef, PcurveSeedCache, RootKey, ShellDef, VertexDef,
};
use crate::parse::{Exchange, RawRecord};
use crate::reader::index::CarrierIndex;

/// Exchanges with fewer DATA instances build their roots on the calling
/// thread alone.
const MIN_PARALLEL_RECORDS: usize = 50_000;
/// The stack of each building thread; the main thread's usual stack.
const ROOT_STACK_BYTES: usize = 8 << 20;

/// One distinct topology root and the body name it takes.
pub(super) struct Root<'a> {
    pub(super) key: RootKey,
    pub(super) id: u64,
    pub(super) record: &'a RawRecord,
    pub(super) name: Option<String>,
}

/// The sources every root reads; none of them changes while roots build.
#[derive(Clone, Copy)]
pub(super) struct SharedSources<'a, 'm> {
    pub(super) exchange: &'a Exchange,
    pub(super) index: Option<&'a ModelIndex<'m>>,
    pub(super) vdefs: &'a BTreeMap<u64, VertexDef>,
    pub(super) edefs: &'a BTreeMap<u64, Arc<EdgeDef>>,
    pub(super) shell_definitions: &'a BTreeMap<u64, ShellDef>,
    pub(super) decoded_pcurves: &'a BTreeSet<u64>,
    pub(super) point_positions: &'a CarrierIndex,
}

impl<'a, 'm> SharedSources<'a, 'm> {
    fn with<'s, 'b>(
        self,
        seed_cache: &'s RefCell<PcurveSeedCache>,
        ctx: &'s DecodeContext<'b>,
    ) -> BuildSources<'s, 'b, 'm>
    where
        'a: 's,
    {
        BuildSources {
            exchange: self.exchange,
            index: self.index,
            vdefs: self.vdefs,
            edefs: self.edefs,
            shell_definitions: self.shell_definitions,
            decoded_pcurves: self.decoded_pcurves,
            point_positions: self.point_positions,
            seed_cache,
            ctx,
        }
    }
}

type RootBuild = (BuildOutcome, Vec<LossNote>);

/// Builds every root in `roots` and returns each outcome with its losses,
/// keyed by root.
pub(super) fn build_roots(
    roots: Vec<Root<'_>>,
    sources: SharedSources<'_, '_>,
    scope_distinct_roots: bool,
    ctx: &DecodeContext<'_>,
) -> Result<BTreeMap<RootKey, RootBuild>, CodecError> {
    let mut parallel = parallel_builds(&roots, sources, scope_distinct_roots, ctx).into_iter();
    let seed_cache = RefCell::new(PcurveSeedCache::default());
    let mut outcomes = BTreeMap::new();
    let mut serial = false;
    for root in roots {
        let accepted = if serial {
            None
        } else {
            match parallel.next().flatten() {
                Some((Ok(built), trace)) if ctx.accept_trace(&trace) => Some(built),
                _ => None,
            }
        };
        let built = match accepted {
            Some(built) => built,
            None => {
                serial = true;
                build_root(&root, sources.with(&seed_cache, ctx), scope_distinct_roots)?
            }
        };
        outcomes.insert(root.key, built);
    }
    Ok(outcomes)
}

fn build_root(
    root: &Root<'_>,
    sources: BuildSources<'_, '_, '_>,
    scope_distinct_roots: bool,
) -> Result<RootBuild, CodecError> {
    let mut losses = Vec::new();
    let outcome = build(
        root.id,
        root.record,
        root.name.as_deref(),
        sources,
        scope_distinct_roots,
        &mut losses,
    )?;
    Ok((outcome, losses))
}

/// A root's build in a resumed context, with that context's trace.
type Attempt = (Result<RootBuild, CodecError>, DecodeTrace);

/// Each root's build in a context resumed from the caller's checkpoint, in
/// root order. Empty when the roots are built on the calling thread; `None`
/// for a root that no thread built.
fn parallel_builds(
    roots: &[Root<'_>],
    sources: SharedSources<'_, '_>,
    scope_distinct_roots: bool,
    ctx: &DecodeContext<'_>,
) -> Vec<Option<Attempt>> {
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(roots.len());
    let large = sources.exchange.records().len() >= MIN_PARALLEL_RECORDS;
    #[cfg(test)]
    let large = FORCE.with(std::cell::Cell::get).unwrap_or(large);
    if threads < 2 || !large {
        return Vec::new();
    }
    let checkpoint = ctx.checkpoint();
    let next = AtomicUsize::new(0);
    let mut attempts = (0..roots.len())
        .map(|_| None)
        .collect::<Vec<Option<Attempt>>>();
    std::thread::scope(|scope| {
        let handles = (0..threads)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(ROOT_STACK_BYTES)
                    .spawn_scoped(scope, || {
                        build_claimed(roots, sources, scope_distinct_roots, &checkpoint, &next)
                    })
            })
            .collect::<Vec<_>>();
        for handle in handles {
            let Some(built) = handle.ok().and_then(|handle| handle.join().ok()) else {
                continue;
            };
            for (index, attempt) in built {
                if let Some(slot) = attempts.get_mut(index) {
                    *slot = Some(attempt);
                }
            }
        }
    });
    attempts
}

/// Builds the roots this thread claims from `next` until none is left.
fn build_claimed(
    roots: &[Root<'_>],
    sources: SharedSources<'_, '_>,
    scope_distinct_roots: bool,
    checkpoint: &DecodeCheckpoint,
    next: &AtomicUsize,
) -> Vec<(usize, Attempt)> {
    let seed_cache = RefCell::new(PcurveSeedCache::default());
    let mut built = Vec::new();
    loop {
        let index = next.fetch_add(1, Ordering::Relaxed);
        let Some(root) = roots.get(index) else {
            return built;
        };
        let arena = DecodeArena::new();
        let ctx = checkpoint.resume(&arena);
        let outcome = build_root(root, sources.with(&seed_cache, &ctx), scope_distinct_roots);
        built.push((index, (outcome, ctx.take_trace())));
    }
}

#[cfg(test)]
thread_local! {
    static FORCE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Runs `work` with roots built on several threads when `parallel` is true
/// and on the calling thread alone when it is false, whatever the exchange
/// size.
#[cfg(test)]
pub(crate) fn with_root_threads<T>(parallel: bool, work: impl FnOnce() -> T) -> T {
    FORCE.with(|force| force.set(Some(parallel)));
    let result = work();
    FORCE.with(|force| force.set(None));
    result
}
