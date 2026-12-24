// SPDX-License-Identifier: Apache-2.0
//! Items measured in order until a decision taken over their results, in
//! that order, no longer needs the items after them.

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeTrace, ResourceLimit};
use cadmpeg_ir::topology::{Body, Face};

use crate::body::closure;
use crate::budget::{ItemBudget, ItemKind, PassAllowance};
use crate::edges::EdgeGeometry;
use crate::face::{FaceResult, Verdict};
use crate::owners::Owners;
use crate::value::Quantity;
use crate::{FastMap, MIN_PARALLEL_ITEMS};

/// A decision taken over item results in item order.
pub(super) trait Cut<I, T> {
    /// Whether this decision always reads every item in the slice.
    const ALWAYS_FULL: bool = false;

    /// What the decision reads of one item's result.
    type Mark: Copy + Send;

    /// What the decision reads of `result`, the result of `item`.
    fn mark(&self, item: &I, result: &T) -> Self::Mark;

    /// Read the mark of the next item.
    fn read(&mut self, mark: Self::Mark);

    /// Whether the items after those read are not needed.
    fn ended(&self) -> bool;
}

/// The decision that needs every item.
#[derive(Clone, Copy)]
pub(super) struct Every;

impl<I, T> Cut<I, T> for Every {
    const ALWAYS_FULL: bool = true;

    type Mark = ();

    fn mark(&self, _: &I, _: &T) {}

    fn read(&mut self, (): ()) {}

    fn ended(&self) -> bool {
        false
    }
}

/// `measure` of the items in order, each under the slice of `kind` it draws
/// from `pass`, with whether that slice ran out, up to the item after which
/// `cut` needs no more.
///
/// While the work committed before an item leaves at least a full slice in
/// the pass, the item's slice is full and its result does not depend on the
/// items before it. Up to `workers` forks of the context therefore measure
/// the items under copies of the pass and stop once their total work leaves
/// less than a full slice, or once a copy of `cut`, read over the items they
/// have finished, ends before an item. A fork measuring an item after that
/// end has its charges refused and drops the item. The results commit in item order
/// ([`DecodeContext::commit_fork`]) until `cut` ends, and the items after the
/// committed ones are measured in order on this thread until it ends. No
/// item after the end reaches the pass or the context.
#[derive(Clone, Copy)]
pub(super) struct MeasureRun<'a, 'ctx> {
    pub(super) ctx: &'a DecodeContext<'ctx>,
    pub(super) pass: &'a PassAllowance,
    pub(super) kind: ItemKind,
    pub(super) workers: usize,
}

pub(super) fn measured_until<'i, I: Sync, T: Send, C: Cut<I, T> + Clone + Send + Sync>(
    ctx: &DecodeContext<'_>,
    pass: &PassAllowance,
    kind: ItemKind,
    workers: usize,
    items: &'i [I],
    measure: impl Fn(&DecodeContext<'_>, &ItemBudget<'_>, &'i I) -> Result<T, ResourceLimit> + Sync,
    cut: C,
) -> Result<Vec<(T, bool)>, ResourceLimit> {
    measured_until_weighted(
        MeasureRun {
            ctx,
            pass,
            kind,
            workers,
        },
        items,
        |_| 0,
        measure,
        cut,
    )
}

pub(super) fn measured_until_weighted<'i, I: Sync, T: Send, C: Cut<I, T> + Clone + Send + Sync>(
    run: MeasureRun<'_, '_>,
    items: &'i [I],
    weigh: impl Fn(&I) -> u64,
    measure: impl Fn(&DecodeContext<'_>, &ItemBudget<'_>, &'i I) -> Result<T, ResourceLimit> + Sync,
    mut cut: C,
) -> Result<Vec<(T, bool)>, ResourceLimit> {
    let MeasureRun {
        ctx,
        pass,
        kind,
        workers,
    } = run;
    let in_slice = |ctx: &DecodeContext<'_>, pass: &PassAllowance, item: &'i I| {
        let slice = pass.item_slice(kind);
        let result = measure(ctx, &slice, item)?;
        Ok((result, slice.exhausted()))
    };
    let mut measured = Vec::new();
    let remaining = pass.remaining();
    if let Some(spare) = remaining
        .checked_sub(pass.limit(kind))
        .filter(|_| items.len() >= MIN_PARALLEL_ITEMS && !cut.ended())
    {
        const EDGE_BATCH: usize = 32;
        const MIN_EDGE_BATCH_ITEMS: usize = 256;

        let used = AtomicUsize::new(0);
        let (face_limit, edge_limit) = (pass.face_limit(), pass.edge_limit());
        if C::ALWAYS_FULL
            && matches!(kind, ItemKind::Edge)
            && items.len() >= MIN_EDGE_BATCH_ITEMS
            && spare >= EDGE_BATCH * edge_limit
        {
            measured.reserve(items.len());
            let chunks: Vec<&'i [I]> = items.chunks(EDGE_BATCH).collect();
            let forks = ctx.fork_each(workers, &chunks, |ctx, &chunk| {
                let local_pass = PassAllowance::with_limits(remaining, face_limit, edge_limit);
                let mut batch = Vec::with_capacity(chunk.len());
                for item in chunk {
                    batch.push(in_slice(ctx, &local_pass, item).ok()?);
                }
                let chunk_used = local_pass.used();
                let mut total = used.load(Ordering::Relaxed);
                loop {
                    let next = total
                        .checked_add(chunk_used)
                        .filter(|next| *next <= spare)?;
                    match used.compare_exchange_weak(
                        total,
                        next,
                        Ordering::Relaxed,
                        Ordering::Relaxed,
                    ) {
                        Ok(_) => break,
                        Err(actual) => total = actual,
                    }
                }
                Some((batch, chunk_used))
            });
            for forked in forks {
                if !ctx.commit_fork(&forked) {
                    break;
                }
                let (batch, chunk_used) = forked.value;
                // discarded-value: the forks left at least a full slice of the pass.
                let _ = pass.charge_committed(chunk_used);
                measured.extend(batch);
            }
        } else if C::ALWAYS_FULL && matches!(kind, ItemKind::Face) {
            if workers >= 2 {
                let weights: Vec<u64> = items.iter().map(&weigh).collect();
                let mut state = FrontierState {
                    enqueued_up_to: 0,
                    spent_work: 0,
                    uncompleted_in_frontier: 0,
                    active_workers: 0,
                    peak_active: 0,
                    rejoin: false,
                    heap: BinaryHeap::new(),
                    aborted: false,
                    results: std::iter::repeat_with(|| None).take(items.len()).collect(),
                };
                advance_frontier(&mut state, items.len(), face_limit, spare, &weights);
                if state.enqueued_up_to >= MIN_PARALLEL_ITEMS {
                    const REJOIN_LIMIT: usize = 8;
                    let checkpoint = ctx.checkpoint();
                    let frontier = Mutex::new(state);
                    let cvar = Condvar::new();
                    let helpers = workers.min(items.len()).max(1) - 1;
                    let mut rejoins = 0_usize;
                    loop {
                        let worker_loop = || loop {
                            let idx = {
                                let mut state =
                                    frontier.lock().unwrap_or_else(PoisonError::into_inner);
                                loop {
                                    if state.aborted || state.rejoin {
                                        cvar.notify_all();
                                        return;
                                    }
                                    if let Some((_, Reverse(idx))) = state.heap.pop() {
                                        state.active_workers += 1;
                                        state.peak_active =
                                            state.peak_active.max(state.active_workers);
                                        break idx;
                                    }
                                    if state.active_workers == 0 {
                                        cvar.notify_all();
                                        return;
                                    }
                                    state =
                                        cvar.wait(state).unwrap_or_else(PoisonError::into_inner);
                                }
                            };
                            let local_pass =
                                PassAllowance::with_limits(remaining, face_limit, edge_limit);
                            let arena = DecodeArena::new();
                            let local_ctx = checkpoint.resume(&arena);
                            let outcome = in_slice(&local_ctx, &local_pass, &items[idx]);
                            let refused = local_ctx.resource_refusal().is_some();
                            let trace = local_ctx.take_trace();
                            let actual_work = local_pass.used();
                            let mut state = frontier.lock().unwrap_or_else(PoisonError::into_inner);
                            state.active_workers -= 1;
                            state.uncompleted_in_frontier -= 1;
                            match outcome {
                                Ok((value, slice_exhausted)) if !refused => {
                                    if let Some(next_spent) =
                                        state.spent_work.checked_add(actual_work)
                                    {
                                        state.spent_work = next_spent;
                                        state.results[idx] = Some(FrontierOutcome {
                                            value,
                                            slice_exhausted,
                                            actual_work,
                                            trace,
                                        });
                                        advance_frontier(
                                            &mut state,
                                            items.len(),
                                            face_limit,
                                            spare,
                                            &weights,
                                        );
                                        if !state.aborted
                                            && !state.rejoin
                                            && rejoins < REJOIN_LIMIT
                                            && state.peak_active < helpers + 1
                                            && state.heap.len() > state.active_workers
                                            && cadmpeg_core::parallelism::available_helpers() > 0
                                        {
                                            state.rejoin = true;
                                        }
                                    } else {
                                        state.aborted = true;
                                    }
                                }
                                _ => {
                                    state.aborted = true;
                                }
                            }
                            cvar.notify_all();
                        };
                        cadmpeg_core::parallelism::join_pool(helpers, &worker_loop, worker_loop);
                        let mut state = frontier.lock().unwrap_or_else(PoisonError::into_inner);
                        if !state.rejoin
                            || state.aborted
                            || state.heap.is_empty()
                            || rejoins >= REJOIN_LIMIT
                        {
                            break;
                        }
                        state.rejoin = false;
                        state.peak_active = 0;
                        rejoins += 1;
                    }
                    let state = frontier
                        .into_inner()
                        .unwrap_or_else(PoisonError::into_inner);
                    let limit = state.enqueued_up_to;
                    measured.reserve(limit);
                    for slot in state.results.into_iter().take(limit) {
                        let Some(outcome) = slot else {
                            break;
                        };
                        if !ctx.accept_trace(&outcome.trace) {
                            break;
                        }
                        // discarded-value: frontier invariant keeps at least one face slice.
                        let _ = pass.charge_committed(outcome.actual_work);
                        measured.push((outcome.value, outcome.slice_exhausted));
                    }
                }
            }
            while workers >= 2 && measured.len() < items.len() {
                let tail_remaining = pass.remaining();
                let Some(tail_spare) =
                    tail_remaining
                        .checked_sub(face_limit)
                        .filter(|&tail_spare| {
                            tail_spare > 0 && items.len() - measured.len() >= MIN_PARALLEL_ITEMS
                        })
                else {
                    break;
                };
                let start = measured.len();
                let wave_len = workers.min(items.len() - start);
                let wave: Vec<(usize, &'i I)> =
                    items[start..start + wave_len].iter().enumerate().collect();
                let tail_used = AtomicUsize::new(0);
                let abort_at = AtomicUsize::new(usize::MAX);
                let forks = ctx.fork_each(workers, &wave, |ctx, &(idx, item)| {
                    if idx >= abort_at.load(Ordering::Relaxed)
                        || tail_used.load(Ordering::Relaxed) >= tail_spare
                    {
                        abort_at.fetch_min(idx, Ordering::Relaxed);
                        return None;
                    }
                    let local_pass =
                        PassAllowance::with_limits(tail_remaining, face_limit, edge_limit);
                    let Ok((result, slice_exhausted)) = in_slice(ctx, &local_pass, item) else {
                        abort_at.fetch_min(idx, Ordering::Relaxed);
                        return None;
                    };
                    let item_used = local_pass.used();
                    let mut total = tail_used.load(Ordering::Relaxed);
                    loop {
                        let Some(next) = total
                            .checked_add(item_used)
                            .filter(|next| *next <= tail_spare)
                        else {
                            abort_at.fetch_min(idx, Ordering::Relaxed);
                            return None;
                        };
                        match tail_used.compare_exchange_weak(
                            total,
                            next,
                            Ordering::Relaxed,
                            Ordering::Relaxed,
                        ) {
                            Ok(_) => break,
                            Err(actual) => total = actual,
                        }
                    }
                    Some((result, slice_exhausted, item_used))
                });
                let mut committed = 0_usize;
                for forked in forks {
                    if !ctx.commit_fork(&forked) {
                        break;
                    }
                    let (result, slice_exhausted, item_used) = forked.value;
                    // discarded-value: the forks left at least a full slice of the pass.
                    let _ = pass.charge_committed(item_used);
                    measured.push((result, slice_exhausted));
                    committed += 1;
                }
                if committed < wave_len {
                    break;
                }
            }
        } else if C::ALWAYS_FULL {
            measured.reserve(items.len());
            let forks = ctx.fork_each(workers, items, |ctx, item| {
                let local_pass = PassAllowance::with_limits(remaining, face_limit, edge_limit);
                let (result, slice_exhausted) = in_slice(ctx, &local_pass, item).ok()?;
                let item_used = local_pass.used();
                let mut total = used.load(Ordering::Relaxed);
                loop {
                    let next = total.checked_add(item_used).filter(|next| *next <= spare)?;
                    match used.compare_exchange_weak(
                        total,
                        next,
                        Ordering::Relaxed,
                        Ordering::Relaxed,
                    ) {
                        Ok(_) => break,
                        Err(actual) => total = actual,
                    }
                }
                Some((result, slice_exhausted, item_used))
            });
            for forked in forks {
                if !ctx.commit_fork(&forked) {
                    break;
                }
                let (result, slice_exhausted, item_used) = forked.value;
                // discarded-value: the forks left at least a full slice of the pass.
                let _ = pass.charge_committed(item_used);
                measured.push((result, slice_exhausted));
            }
        } else {
            let ahead = Ahead::new(items, cut.clone());
            let positioned: Vec<(usize, &'i I)> = items.iter().enumerate().collect();
            let marker = &cut;
            let forks = ctx.fork_each(workers, &positioned, |ctx, &(position, item)| {
                if ahead.past_end(position) {
                    return None;
                }
                let local_pass = PassAllowance::with_limits(remaining, face_limit, edge_limit)
                    .wanted_up_to(position, Arc::clone(&ahead.last));
                let (result, slice_exhausted) = in_slice(ctx, &local_pass, item).ok()?;
                if ahead.past_end(position) {
                    return None;
                }
                let item_used = local_pass.used();
                let mut total = used.load(Ordering::Relaxed);
                loop {
                    let next = total.checked_add(item_used).filter(|next| *next <= spare)?;
                    match used.compare_exchange_weak(
                        total,
                        next,
                        Ordering::Relaxed,
                        Ordering::Relaxed,
                    ) {
                        Ok(_) => break,
                        Err(actual) => total = actual,
                    }
                }
                ahead.finish(position, marker.mark(item, &result));
                Some((result, slice_exhausted, item_used))
            });
            for forked in forks {
                if cut.ended() || !ctx.commit_fork(&forked) {
                    break;
                }
                let (result, slice_exhausted, item_used) = forked.value;
                // discarded-value: the forks left at least a full slice of the pass.
                let _ = pass.charge_committed(item_used);
                let position = measured.len();
                cut.read(cut.mark(&items[position], &result));
                measured.push((result, slice_exhausted));
            }
        }
    }
    if measured.len() < items.len() && !cut.ended() {
        measured.reserve(items.len() - measured.len());
    }
    while let Some(item) = items.get(measured.len()).filter(|_| !cut.ended()) {
        let (result, slice_exhausted) = in_slice(ctx, pass, item)?;
        cut.read(cut.mark(item, &result));
        measured.push((result, slice_exhausted));
    }
    Ok(measured)
}

struct FrontierOutcome<T> {
    value: T,
    slice_exhausted: bool,
    actual_work: usize,
    trace: DecodeTrace,
}

struct FrontierState<T> {
    enqueued_up_to: usize,
    spent_work: usize,
    uncompleted_in_frontier: usize,
    active_workers: usize,
    peak_active: usize,
    rejoin: bool,
    heap: BinaryHeap<(u64, Reverse<usize>)>,
    aborted: bool,
    results: Vec<Option<FrontierOutcome<T>>>,
}

fn advance_frontier<T>(
    state: &mut FrontierState<T>,
    total_items: usize,
    face_limit: usize,
    spare: usize,
    weights: &[u64],
) {
    while !state.aborted && state.enqueued_up_to < total_items {
        let Some(next_uncompleted) = state.uncompleted_in_frontier.checked_add(1) else {
            break;
        };
        let Some(reserved) = next_uncompleted.checked_mul(face_limit) else {
            break;
        };
        let Some(total_needed) = state.spent_work.checked_add(reserved) else {
            break;
        };
        if total_needed > spare {
            break;
        }
        let idx = state.enqueued_up_to;
        state.enqueued_up_to = idx + 1;
        state.uncompleted_in_frontier = next_uncompleted;
        state.heap.push((weights[idx], Reverse(idx)));
    }
}

/// A copy of a cut read ahead of the commits, over the items the forks have
/// finished, which tells the forks the first item it no longer needs.
struct Ahead<C, M> {
    /// The position of the last item the cut needs; every item once unknown.
    last: Arc<AtomicUsize>,
    state: Mutex<AheadState<C, M>>,
}

struct AheadState<C, M> {
    marks: Vec<Option<M>>,
    /// The items the copy has read, a prefix of those finished.
    read: usize,
    cut: C,
}

impl<C, M: Copy> Ahead<C, M> {
    fn new<I>(items: &[I], cut: C) -> Self {
        Self {
            last: Arc::new(AtomicUsize::new(usize::MAX)),
            state: Mutex::new(AheadState {
                marks: vec![None; items.len()],
                read: 0,
                cut,
            }),
        }
    }

    fn past_end(&self, position: usize) -> bool {
        position > self.last.load(Ordering::Relaxed)
    }

    /// Record the mark of the item at `position`, and read the copy on over
    /// the finished prefix.
    fn finish<I, T>(&self, position: usize, mark: M)
    where
        C: Cut<I, T, Mark = M>,
    {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let state = &mut *state;
        if let Some(slot) = state.marks.get_mut(position) {
            *slot = Some(mark);
        }
        while !state.cut.ended() {
            let Some(Some(mark)) = state.marks.get(state.read).copied() else {
                return;
            };
            state.cut.read(mark);
            if state.cut.ended() {
                self.last.store(state.read, Ordering::Relaxed);
            }
            state.read += 1;
        }
    }
}

/// What a body row's reader needs measured: its area, its volume, or every
/// quantity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct BodyReads {
    /// The body's area.
    pub(crate) area: bool,
    /// The body's volume or solid centroid.
    pub(crate) volume: bool,
    /// The sheet centroid needs the area moments of every face.
    pub(crate) every: bool,
}

impl BodyReads {
    /// The quantities either reader reads.
    pub(crate) const fn union(self, other: Self) -> Self {
        Self {
            area: self.area || other.area,
            volume: self.volume || other.volume,
            every: self.every || other.every,
        }
    }
}

/// What the declared volume and solid centroid can still read.
#[derive(Debug, Clone)]
enum VolumeNeed<'ir> {
    Decided,
    /// The first missing flux in shell order decides the failure.
    Flux {
        positions: Arc<FastMap<&'ir str, usize>>,
        available: Vec<Option<bool>>,
        next: usize,
    },
    /// A missing flux decides the sum, but an open shell takes precedence.
    Closure,
}

/// The faces of one body, in ID order, that its area and volume read.
///
/// The area is the sum over the faces in ID order and names the first face
/// whose area is unavailable. The first such face that awaits no witness
/// decides it, together with the verdicts of the faces before it that
/// await one, which their witnesses settle
/// ([`measure_witness_neighbourhood`]) over the shells they need.
/// The volume of a body whose shells are complete is unavailable as soon as
/// one shell is open; a shell that every edge closes is open when one of
/// its faces reaches a natural domain edge, so that face decides it.
#[derive(Debug, Clone)]
pub(super) struct FaceCut<'ir> {
    area: bool,
    /// The faces read before the area's decision that await a witness.
    witnessed: Vec<&'ir str>,
    /// The shells known open: by an edge, or by a face read whose region
    /// reaches a natural domain edge.
    open: BTreeSet<&'ir str>,
    volume: VolumeNeed<'ir>,
}

impl<'ir> FaceCut<'ir> {
    pub(super) fn new(
        reads: BodyReads,
        owners: &Owners<'_, 'ir>,
        edges: &FastMap<&'ir str, EdgeGeometry<'_>>,
        body: &Body,
        faces: &[(&'ir str, &'ir Face)],
    ) -> Self {
        let shells = owners.complete_body_shells(&body.id);
        let complete = shells.is_some();
        let mut open = BTreeSet::new();
        let no_faces = crate::fast_map();
        let shells = shells
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|id| owners.shell(id.as_str()));
        for shell in shells.clone() {
            if owners.stated_shell_faces(&shell.id).is_empty()
                || !closure(owners, &no_faces, edges, shell).closed()
            {
                open.insert(shell.id.as_str());
            }
        }
        let volume = if reads.volume && complete && open.is_empty() {
            // Keep small batches together instead of splitting off a
            // second pass to check for natural edges.
            let mut positions = crate::fast_map();
            let mut available = Vec::new();
            if faces.len() >= MIN_PARALLEL_ITEMS {
                for face in shells.flat_map(|shell| owners.stated_shell_faces(&shell.id)) {
                    positions.entry(face.id.as_str()).or_insert(available.len());
                    available.push(None);
                }
            }
            VolumeNeed::Flux {
                positions: Arc::new(positions),
                available,
                next: 0,
            }
        } else {
            VolumeNeed::Decided
        };
        Self {
            area: reads.area,
            witnessed: Vec::new(),
            open,
            volume,
        }
    }

    pub(super) fn needs_flux(&self, face: &Face) -> bool {
        !self.open.contains(face.shell.as_str())
    }

    /// After the first missing flux, a natural edge can still change the
    /// volume failure to an open shell.
    pub(super) fn needs_closure(&self) -> bool {
        matches!(self.volume, VolumeNeed::Closure)
    }

    /// The cut after reading `faces`, measured in order.
    pub(super) fn read_all<'a>(
        mut self,
        faces: impl IntoIterator<Item = (&'a (&'ir str, &'ir Face), &'a FaceResult<'ir>)>,
    ) -> Self
    where
        'ir: 'a,
    {
        for (face, result) in faces {
            self.read(self.mark(face, result));
        }
        self
    }

    /// The faces read before the area's decision that await a witness.
    pub(super) fn witnessed(&self) -> &[&'ir str] {
        &self.witnessed
    }
}

/// What a face cut reads of one face.
#[derive(Debug, Clone, Copy)]
pub(super) struct FaceMark<'ir> {
    face: &'ir str,
    unavailable_area: bool,
    missing_flux: bool,
    verdict: Verdict,
    shell: &'ir str,
    /// Whether the face's region reaches a natural domain edge.
    natural: bool,
}

impl<'ir> Cut<(&'ir str, &'ir Face), FaceResult<'ir>> for FaceCut<'ir> {
    type Mark = FaceMark<'ir>;

    fn mark(&self, &(id, face): &(&'ir str, &'ir Face), result: &FaceResult<'ir>) -> FaceMark<'ir> {
        FaceMark {
            face: id,
            missing_flux: matches!(result.flux, Some(Err(_))),
            unavailable_area: matches!(result.row.measures.area, Quantity::Unavailable(_)),
            verdict: result.verdict,
            shell: face.shell.as_str(),
            natural: result.natural,
        }
    }

    fn read(&mut self, mark: FaceMark<'ir>) {
        if self.area {
            if mark.verdict == Verdict::Unconfirmed {
                self.witnessed.push(mark.face);
            } else if mark.unavailable_area {
                self.area = false;
            }
        }
        if mark.natural {
            self.open.insert(mark.shell);
            self.volume = VolumeNeed::Decided;
        } else if let VolumeNeed::Flux {
            positions,
            available,
            next,
        } = &mut self.volume
        {
            if let Some(&at) = positions.get(mark.face) {
                available[at] = Some(!mark.missing_flux);
                while available.get(*next) == Some(&Some(true)) {
                    *next += 1;
                }
                if available.get(*next) == Some(&Some(false)) {
                    self.volume = VolumeNeed::Closure;
                }
            }
        }
    }

    /// A witness that needs a shell sign reads that whole shell in the
    /// neighbourhood pass. It need not keep unrelated shells in this pass.
    fn ended(&self) -> bool {
        !self.area && !matches!(self.volume, VolumeNeed::Flux { .. })
    }
}

/// Measure with `measure` the faces the witness pass reads to settle
/// `witnessed`, faces in `faces` that await a witness, so that it settles
/// them as over every face. A tangent-edge or shared-sphere witness of a
/// face reads its edge neighbours and, through those that await a witness
/// too, theirs; a shell sign reads every face of a shell that the faces
/// measured do not show open.
pub(super) fn measure_witness_neighbourhood<'ir>(
    owners: &Owners<'_, 'ir>,
    edges: &FastMap<&'ir str, EdgeGeometry<'_>>,
    witnessed: &[&'ir str],
    faces: &mut FastMap<&'ir str, FaceResult<'ir>>,
    mut measure: impl FnMut(&[(&'ir str, &'ir Face)]) -> Result<Vec<FaceResult<'ir>>, ResourceLimit>,
) -> Result<(), ResourceLimit> {
    let mut seen: BTreeSet<&'ir str> = witnessed.iter().copied().collect();
    // The shells whose openness the faces measured settle, once checked.
    let mut checked: BTreeSet<&'ir str> = BTreeSet::new();
    let mut frontier: Vec<&'ir str> = witnessed.to_vec();
    while !frontier.is_empty() {
        let mut next: BTreeSet<&'ir str> = BTreeSet::new();
        for id in frontier {
            next.extend(edge_neighbours(owners, id).filter(|other| seen.insert(other)));
            let Some(face) = owners.face(id) else {
                continue;
            };
            let shell = face.shell.as_str();
            // A shell sign needs every member's flux. A missing flux
            // leaves only edge-neighbour votes for this shell.
            if checked.insert(shell)
                && !owners.stated_shell_faces(&face.shell).iter().any(|member| {
                    faces
                        .get(member.id.as_str())
                        .is_some_and(|r| !matches!(r.flux, Some(Ok(_))))
                })
                && owners
                    .shell(shell)
                    .is_some_and(|shell| closure(owners, faces, edges, shell).closed())
            {
                next.extend(
                    owners
                        .stated_shell_faces(&face.shell)
                        .iter()
                        .map(|face| face.id.as_str())
                        .filter(|other| seen.insert(other)),
                );
            }
        }
        let missing: Vec<(&'ir str, &'ir Face)> = next
            .iter()
            .filter(|id| !faces.contains_key(*id))
            .filter_map(|id| owners.face(id).map(|face| (*id, face)))
            .collect();
        for (&(id, _), result) in missing.iter().zip(measure(&missing)?) {
            faces.insert(id, result);
        }
        frontier = next
            .into_iter()
            .filter(|id| {
                faces
                    .get(id)
                    .is_some_and(|result| result.verdict == Verdict::Unconfirmed)
            })
            .collect();
    }
    Ok(())
}

/// The faces other than `face` whose coedges use an edge of `face`.
fn edge_neighbours<'a, 'ir>(
    owners: &'a Owners<'a, 'ir>,
    face: &'ir str,
) -> impl Iterator<Item = &'ir str> + 'a {
    owners
        .face(face)
        .into_iter()
        .flat_map(|face| face.loops.stated())
        .filter_map(|loop_id| owners.loop_(loop_id.as_str()))
        .flat_map(cadmpeg_ir::topology::Loop::coedges)
        .filter_map(|coedge| owners.coedge(coedge.as_str()))
        .flat_map(|coedge| owners.edge_coedges(coedge.edge.as_str()))
        .filter_map(|coedge| owners.coedge_face(coedge))
        .filter(move |other| *other != face)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use super::{measured_until, Cut};
    use crate::budget::{ItemKind, PassAllowance};
    use crate::test_support::builders::service_context;
    use crate::MIN_PARALLEL_ITEMS;

    #[test]
    fn interleaved_shells_wait_for_the_first_missing_flux_in_shell_order() {
        use super::{FaceCut, FaceMark, Verdict, VolumeNeed};
        let positions = [("a", 0), ("c", 1), ("b", 2), ("d", 3)]
            .into_iter()
            .collect();
        let mut cut = FaceCut {
            area: false,
            open: std::collections::BTreeSet::new(),
            witnessed: Vec::new(),
            volume: VolumeNeed::Flux {
                positions: std::sync::Arc::new(positions),
                available: vec![None; 4],
                next: 0,
            },
        };
        let mark = |face, missing_flux| FaceMark {
            face,
            missing_flux,
            unavailable_area: false,
            verdict: Verdict::Settled,
            shell: if matches!(face, "a" | "c") {
                "first"
            } else {
                "second"
            },
            natural: false,
        };
        cut.read(mark("a", false));
        cut.read(mark("b", true));
        assert!(!cut.ended());
        cut.read(mark("c", false));
        assert!(cut.ended());
        assert!(cut.needs_closure());
    }

    /// A decision that needs only the first item.
    #[derive(Clone, Copy)]
    struct First {
        read: bool,
    }

    impl Cut<usize, ()> for First {
        type Mark = ();

        fn mark(&self, _: &usize, (): &()) {}

        fn read(&mut self, (): ()) {
            self.read = true;
        }

        fn ended(&self) -> bool {
            self.read
        }
    }

    #[test]
    fn a_fork_measuring_an_item_past_the_end_stops_charging() {
        let ctx = service_context();
        let items: Vec<usize> = (0..MIN_PARALLEL_ITEMS).collect();
        let pass = PassAllowance::new(1 << 40);
        let started = AtomicBool::new(false);
        let charged = AtomicUsize::new(0);
        let measured = measured_until(
            &ctx,
            &pass,
            ItemKind::Face,
            2,
            &items,
            |_, slice, &item| {
                match item {
                    0 => {
                        let since = Instant::now();
                        while !started.load(Ordering::Acquire)
                            && since.elapsed() < Duration::from_secs(10)
                        {
                            std::hint::spin_loop();
                        }
                    }
                    1 => {
                        started.store(true, Ordering::Release);
                        let mut units = 0;
                        while slice.charge(1).is_ok() {
                            units += 1;
                        }
                        charged.store(units, Ordering::Relaxed);
                    }
                    _ => {}
                }
                Ok(())
            },
            First { read: false },
        )
        .unwrap();
        assert_eq!(measured.len(), 1);
        assert!(charged.load(Ordering::Relaxed) < pass.face_limit());
    }

    #[test]
    fn measured_until_every_edge_batch_deterministic_refusal() {
        use super::Every;
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};

        let items: Vec<usize> = (0..320).collect();

        // 1. Normal completion: 4 workers vs 1 worker must match bit-for-bit.
        let run_normal = |workers: usize| {
            let ctx = service_context();
            let pass = PassAllowance::new(1 << 30);
            let out = measured_until(
                &ctx,
                &pass,
                ItemKind::Edge,
                workers,
                &items,
                |_, slice, &item| {
                    assert!(slice.charge((item % 7) + 1).is_ok());
                    Ok(item * 3 + 1)
                },
                Every,
            )
            .expect("normal completion");
            (out, pass.used())
        };
        let (parallel_out, parallel_used) = run_normal(4);
        let (serial_out, serial_used) = run_normal(1);
        assert_eq!(parallel_out, serial_out);
        assert_eq!(parallel_used, serial_used);

        // 2. Per-edge work exhaustion: passes small edge_limit and verifies bit-identical exhaustion flags.
        let run_exhausted = |workers: usize| {
            let ctx = service_context();
            let pass = PassAllowance::with_limits(1 << 30, 1 << 26, 5);
            let out = measured_until(
                &ctx,
                &pass,
                ItemKind::Edge,
                workers,
                &items,
                |_, slice, &item| {
                    let _exhausted = slice.charge((item % 8) + 1).is_err();
                    Ok(item)
                },
                Every,
            )
            .expect("exhaustion completion");
            (out, pass.used())
        };
        let (parallel_ex, parallel_ex_used) = run_exhausted(4);
        let (serial_ex, serial_ex_used) = run_exhausted(1);
        assert_eq!(parallel_ex, serial_ex);
        assert_eq!(parallel_ex_used, serial_ex_used);

        // 3. ResourceLimit mid-batch refusal (at item 300 inside chunk [288..320]).
        let run_refusal = |workers: usize| {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::service();
            policy.limits.max_entities = 300;
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("ctx");
            let pass = PassAllowance::with_limits(1 << 30, 1 << 26, 1 << 20);
            measured_until(
                &ctx,
                &pass,
                ItemKind::Edge,
                workers,
                &items,
                |ctx, slice, &item| {
                    assert!(slice.charge(1).is_ok());
                    ctx.charge_entities(1, "edge batch refusal")
                        .map_err(|err| match err {
                            cadmpeg_core::CodecError::ResourceLimit(limit) => limit,
                            other => panic!("unexpected error: {other:?}"),
                        })?;
                    Ok(item)
                },
                Every,
            )
        };
        let par_err = run_refusal(4).expect_err("refusal");
        let ser_err = run_refusal(1).expect_err("refusal");
        assert_eq!(par_err.dimension, ResourceDimension::Entities);
        assert_eq!(par_err, ser_err);
    }

    #[test]
    fn guaranteed_safe_wave_lpt_never_executes_past_tight_allowance() {
        use super::{measured_until_weighted, Every};

        // 1. Tight allowance: 200 total with face_limit=100 -> cutoff after item 1.
        // Tail item 9 carries a huge LPT weight and must never run with remaining > 0.
        let items: Vec<(usize, u64)> = (0..10)
            .map(|i| (i, if i == 9 { 1_000_000 } else { 1 }))
            .collect();
        let tail_ran_with_budget = AtomicBool::new(false);
        let run_tight = |workers: usize| {
            let ctx = service_context();
            let pass = PassAllowance::with_limits(200, 100, 100);
            let out = measured_until_weighted(
                super::MeasureRun {
                    ctx: &ctx,
                    pass: &pass,
                    kind: ItemKind::Face,
                    workers,
                },
                &items,
                |&(_, weight)| weight,
                |_, slice, &(idx, _)| {
                    if idx == 9 && slice.remaining() > 0 {
                        tail_ran_with_budget.store(true, Ordering::SeqCst);
                    }
                    for _ in 0..10 {
                        if slice.charge(10).is_err() {
                            break;
                        }
                    }
                    Ok(idx)
                },
                Every,
            )
            .unwrap();
            (out, pass.used())
        };
        let (tight_par, tight_par_used) = run_tight(4);
        let (tight_ser, tight_ser_used) = run_tight(1);
        assert!(!tail_ran_with_budget.load(Ordering::SeqCst));
        assert_eq!(tight_par, tight_ser);
        assert_eq!(tight_par_used, tight_ser_used);

        // 2. Generous allowance: wave LPT runs heavy tail items first in worker pool
        // while committing identical outputs, order, exhaustion flags, and work.
        let generous_items: Vec<(usize, u64)> = (0..24)
            .map(|i| {
                let idx = u64::try_from(i).unwrap();
                (i, if i >= 18 { 1_000_000 + idx } else { idx + 1 })
            })
            .collect();
        let run_generous = |workers: usize| {
            let ctx = service_context();
            let pass = PassAllowance::with_limits(1 << 20, 100, 100);
            let out = measured_until_weighted(
                super::MeasureRun {
                    ctx: &ctx,
                    pass: &pass,
                    kind: ItemKind::Face,
                    workers,
                },
                &generous_items,
                |&(_, weight)| weight,
                |_, slice, &(idx, _)| {
                    let units = (idx % 9 + 1) * 5;
                    slice.charge(units).unwrap();
                    Ok((idx, units))
                },
                Every,
            )
            .unwrap();
            (out, pass.used())
        };
        let (gen_par, gen_par_used) = run_generous(4);
        let (gen_ser, gen_ser_used) = run_generous(1);
        assert_eq!(gen_par, gen_ser);
        assert_eq!(gen_par_used, gen_ser_used);
    }

    #[test]
    fn safe_frontier_lpt_matches_serial_under_worker_counts_and_tight_allowance() {
        use super::{measured_until_weighted, Every};

        // 1. Dynamically expanding frontier with uneven weights & actual work >= MIN_PARALLEL_ITEMS.
        let items: Vec<(usize, u64)> = (0..64)
            .map(|i| {
                let idx = u64::try_from(i).unwrap();
                (i, if i % 7 == 0 { 10_000 + idx } else { idx + 1 })
            })
            .collect();
        let run_frontier = |workers: usize, allowance: usize| {
            let ctx = service_context();
            let pass = PassAllowance::with_limits(allowance, 100, 100);
            let out = measured_until_weighted(
                super::MeasureRun {
                    ctx: &ctx,
                    pass: &pass,
                    kind: ItemKind::Face,
                    workers,
                },
                &items,
                |&(_, weight)| weight,
                |_, slice, &(idx, _)| {
                    let units = (idx % 11 + 1) * 7;
                    if slice.charge(units).is_err() {
                        return Ok((idx, 0));
                    }
                    Ok((idx, units))
                },
                Every,
            )
            .unwrap();
            (out, pass.used())
        };
        let (ser_out, ser_used) = run_frontier(1, 2000);
        for workers in [2, 4, 16] {
            let (par_out, par_used) = run_frontier(workers, 2000);
            assert_eq!(par_out, ser_out, "mismatch at workers={workers}");
            assert_eq!(par_used, ser_used, "used mismatch at workers={workers}");
        }

        // 2. Tight allowance where frontier seeds >= MIN_PARALLEL_ITEMS, then tightens mid-run.
        let (tight_ser, tight_ser_used) = run_frontier(1, 1800);
        for workers in [2, 4, 16] {
            let (tight_par, tight_par_used) = run_frontier(workers, 1800);
            assert_eq!(tight_par, tight_ser, "tight mismatch at workers={workers}");
            assert_eq!(
                tight_par_used, tight_ser_used,
                "tight used mismatch at workers={workers}"
            );
        }

        // 3. Suffix fallthrough when initial spare / face_limit < MIN_PARALLEL_ITEMS.
        let (suffix_ser, suffix_ser_used) = run_frontier(1, 500);
        for workers in [2, 4, 16] {
            let (suffix_par, suffix_par_used) = run_frontier(workers, 500);
            assert_eq!(
                suffix_par, suffix_ser,
                "suffix mismatch at workers={workers}"
            );
            assert_eq!(
                suffix_par_used, suffix_ser_used,
                "suffix used mismatch at workers={workers}"
            );
        }
    }

    #[test]
    fn tail_wave_early_abort_matches_serial_and_caps_overshoot() {
        use super::{measured_until_weighted, Every};

        let items: Vec<(usize, u64)> = (0..64).map(|i| (i, 1)).collect();
        let run = |workers: usize, allowance: usize| {
            let started = AtomicUsize::new(0);
            let ctx = service_context();
            let pass = PassAllowance::with_limits(allowance, 100, 100);
            let out = measured_until_weighted(
                super::MeasureRun {
                    ctx: &ctx,
                    pass: &pass,
                    kind: ItemKind::Face,
                    workers,
                },
                &items,
                |&(_, weight)| weight,
                |_, slice, &(idx, _)| {
                    started.fetch_add(1, Ordering::Relaxed);
                    let cost = if idx == 6 { 95 } else { 20 };
                    let _exhausted = slice.charge(cost).is_err();
                    Ok((idx, slice.exhausted()))
                },
                Every,
            )
            .unwrap();
            (out, pass.used(), started.load(Ordering::Relaxed))
        };

        // allowance = 280, face_limit = 100 -> tail_spare = 180.
        // Frontier cannot seed MIN_PARALLEL_ITEMS (180 / 100 = 1), so execution
        // enters the bounded tail-wave loop directly.
        let (ser_out, ser_used, ser_started) = run(1, 280);
        for workers in [2, 4, 16] {
            let (par_out, par_used, par_started) = run(workers, 280);
            assert_eq!(
                par_out, ser_out,
                "tail output mismatch at workers={workers}"
            );
            assert_eq!(
                par_used, ser_used,
                "tail used mismatch at workers={workers}"
            );
            // Bounded wave discards at most `workers` speculative executions beyond serial.
            assert!(
                par_started <= ser_started + workers,
                "unbounded speculative fan-out at workers={workers}: started={par_started}, ser={ser_started}"
            );
        }
    }
}
