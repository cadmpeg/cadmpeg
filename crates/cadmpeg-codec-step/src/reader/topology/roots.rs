// SPDX-License-Identifier: Apache-2.0
//! Topology roots built on several threads.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::{parallelism, Schedule};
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
    let large = sources.exchange.records().len() >= MIN_PARALLEL_RECORDS;
    #[cfg(test)]
    let large = FORCE.with(std::cell::Cell::get).unwrap_or(large);
    let schedule = Schedule::at_once(parallelism()).when(large);
    let built = ctx.try_map_ordered_with(schedule, &roots, |ctx, root| {
        build_root(root, sources, scope_distinct_roots, ctx)
    })?;
    Ok(roots.into_iter().map(|root| root.key).zip(built).collect())
}

fn build_root(
    root: &Root<'_>,
    sources: SharedSources<'_, '_>,
    scope_distinct_roots: bool,
    ctx: &DecodeContext<'_>,
) -> Result<RootBuild, CodecError> {
    #[cfg(test)]
    BUILT_HERE.with(|built| built.set(built.get() + 1));
    let seed_cache = RefCell::new(PcurveSeedCache::default());
    let mut losses = Vec::new();
    let outcome = build(
        root.id,
        root.record,
        root.name.as_deref(),
        sources.with(&seed_cache, ctx),
        scope_distinct_roots,
        &mut losses,
    )?;
    Ok((outcome, losses))
}

#[cfg(test)]
thread_local! {
    static FORCE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    static BUILT_HERE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The number of roots that `work` built on this thread, with roots of an
/// exchange of any size open to several threads.
#[cfg(test)]
pub(crate) fn roots_built_on_this_thread(work: impl FnOnce()) -> usize {
    BUILT_HERE.with(|built| built.set(0));
    with_root_threads(true, work);
    BUILT_HERE.with(std::cell::Cell::get)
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
