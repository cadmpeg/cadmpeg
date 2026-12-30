// SPDX-License-Identifier: Apache-2.0
//! Items measured in order until a decision taken over their results, in
//! that order, no longer needs the items after them.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, ResourceLimit};
use cadmpeg_ir::topology::{Body, Face};

use super::frontier::{run_frontier, FrontierMode, FrontierOutcome, FrontierRun};
use crate::body::{closure, shell_closed};
use crate::boundary::EdgeGeometry;
use crate::budget::{ItemBudget, ItemKind, PassAllowance};
use crate::face::{FaceResult, Verdict};
use crate::owners::Owners;
use crate::value::Quantity;
use crate::{FastMap, MIN_PARALLEL_ITEMS};

pub(crate) trait Cut<I, T> {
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

#[derive(Clone, Copy)]
pub(crate) struct Every;

impl<I, T> Cut<I, T> for Every {
    const ALWAYS_FULL: bool = true;

    type Mark = ();

    fn mark(&self, _: &I, _: &T) {}

    fn read(&mut self, (): ()) {}

    fn ended(&self) -> bool {
        false
    }
}

#[derive(Clone, Copy)]
pub(crate) struct MeasureRun<'a, 'ctx> {
    pub(crate) ctx: &'a DecodeContext<'ctx>,
    pub(crate) pass: &'a PassAllowance,
    pub(crate) kind: ItemKind,
    pub(crate) workers: usize,
}

fn claim_work(used: &AtomicUsize, amount: usize, spare: usize) -> Option<()> {
    let mut total = used.load(Ordering::Relaxed);
    loop {
        let next = total.checked_add(amount).filter(|next| *next <= spare)?;
        match used.compare_exchange_weak(total, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return Some(()),
            Err(actual) => total = actual,
        }
    }
}

impl MeasureRun<'_, '_> {
    pub(super) fn measure_all<'i, I: Sync, T: Send>(
        self,
        items: &'i [I],
        measure: impl Fn(&DecodeContext<'_>, &ItemBudget<'_>, &'i I) -> Result<T, ResourceLimit> + Sync,
    ) -> Result<Vec<(T, bool)>, ResourceLimit> {
        self.measure_until_weighted(items, |_| 0, measure, Every)
    }

    pub(crate) fn measure_until_weighted<
        'i,
        I: Sync,
        T: Send,
        C: Cut<I, T> + Clone + Send + Sync,
    >(
        self,
        items: &'i [I],
        weigh: impl Fn(&I) -> u64,
        measure: impl Fn(&DecodeContext<'_>, &ItemBudget<'_>, &'i I) -> Result<T, ResourceLimit> + Sync,
        mut cut: C,
    ) -> Result<Vec<(T, bool)>, ResourceLimit> {
        let Self {
            ctx,
            pass,
            kind,
            workers,
        } = self;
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
                && EDGE_BATCH
                    .checked_mul(edge_limit)
                    .is_some_and(|needed| spare >= needed)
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
                    claim_work(&used, chunk_used, spare)?;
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
                    let checkpoint = ctx.checkpoint();
                    let (committed, _) = run_frontier(
                        FrontierRun {
                            ctx: Some(ctx),
                            pass,
                            total: items.len(),
                            item_limit: face_limit,
                            spare,
                            workers,
                            min_enqueued: MIN_PARALLEL_ITEMS,
                            mode: FrontierMode::WeightedHeap { weights: &weights },
                        },
                        |start, _end| {
                            let local_pass =
                                PassAllowance::with_limits(remaining, face_limit, edge_limit);
                            let arena = DecodeArena::new();
                            let local_ctx = checkpoint.resume(&arena);
                            let (value, slice_exhausted) =
                                in_slice(&local_ctx, &local_pass, &items[start]).ok()?;
                            if local_ctx.resource_refusal().is_some() {
                                return None;
                            }
                            let trace = local_ctx.take_trace();
                            let actual_work = local_pass.used();
                            Some(vec![FrontierOutcome {
                                value: (value, slice_exhausted),
                                actual_work,
                                trace: Some(trace),
                            }])
                        },
                    );
                    measured.extend(committed);
                }
                while workers >= 2 && measured.len() < items.len() {
                    let tail_remaining = pass.remaining();
                    let Some(tail_spare) =
                        tail_remaining
                            .checked_sub(face_limit)
                            .filter(|&tail_spare| {
                                tail_spare > 0
                                    && items
                                        .len()
                                        .checked_sub(measured.len())
                                        .is_some_and(|rem| rem >= MIN_PARALLEL_ITEMS)
                            })
                    else {
                        break;
                    };
                    let start = measured.len();
                    let Some(rem) = items.len().checked_sub(start) else {
                        break;
                    };
                    let wave_len = workers.min(rem);
                    let Some(wave_end) = start.checked_add(wave_len) else {
                        break;
                    };
                    let mut wave: Vec<(usize, &'i I)> =
                        items[start..wave_end].iter().enumerate().collect();
                    wave.sort_by(|&(left_idx, left_item), &(right_idx, right_item)| {
                        weigh(right_item)
                            .cmp(&weigh(left_item))
                            .then_with(|| left_idx.cmp(&right_idx))
                    });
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
                        if claim_work(&tail_used, item_used, tail_spare).is_none() {
                            abort_at.fetch_min(idx, Ordering::Relaxed);
                            return None;
                        }
                        Some((idx, result, slice_exhausted, item_used))
                    });
                    let mut ordered_forks: Vec<Option<_>> = (0..wave_len).map(|_| None).collect();
                    for forked in forks {
                        let orig_idx = forked.value.0;
                        ordered_forks[orig_idx] = Some(forked);
                    }
                    let mut committed = 0_usize;
                    for slot in ordered_forks {
                        let Some(forked) = slot else {
                            break;
                        };
                        if !ctx.commit_fork(&forked) {
                            break;
                        }
                        let (_, result, slice_exhausted, item_used) = forked.value;
                        // discarded-value: the forks left at least a full slice of the pass.
                        let _ = pass.charge_committed(item_used);
                        measured.push((result, slice_exhausted));
                        if let Some(next) = committed.checked_add(1_usize) {
                            committed = next;
                        }
                    }
                    if committed < wave_len {
                        break;
                    }
                }
            } else if C::ALWAYS_FULL {
                measured.reserve(items.len());
                let slices = ctx.fork_prefix(workers, items, |ctx, item| {
                    let local_pass = PassAllowance::with_limits(remaining, face_limit, edge_limit);
                    let (result, slice_exhausted) = in_slice(ctx, &local_pass, item).ok()?;
                    let item_used = local_pass.used();
                    claim_work(&used, item_used, spare)?;
                    Some((result, slice_exhausted, item_used))
                });
                for (result, slice_exhausted, item_used) in slices {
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
                    claim_work(&used, item_used, spare)?;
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
        if !cut.ended() {
            if let Some(needed) = items.len().checked_sub(measured.len()).filter(|&n| n > 0) {
                measured.reserve(needed);
            }
        }
        while let Some(item) = items.get(measured.len()).filter(|_| !cut.ended()) {
            let (result, slice_exhausted) = in_slice(ctx, pass, item)?;
            cut.read(cut.mark(item, &result));
            measured.push((result, slice_exhausted));
        }
        Ok(measured)
    }
}

struct Ahead<C, M> {
    last: Arc<AtomicUsize>,
    state: Mutex<AheadState<C, M>>,
}

struct AheadState<C, M> {
    marks: Vec<Option<M>>,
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
            let Some(next) = state.read.checked_add(1_usize) else {
                return;
            };
            state.read = next;
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct BodyReads {
    pub(crate) area: bool,
    pub(crate) volume: bool,
    pub(crate) every: bool,
}

impl BodyReads {
    pub(crate) const fn union(self, other: Self) -> Self {
        Self {
            area: self.area || other.area,
            volume: self.volume || other.volume,
            every: self.every || other.every,
        }
    }
}

#[derive(Debug, Clone)]
enum VolumeNeed<'ir> {
    Decided,
    Flux {
        positions: Arc<FastMap<&'ir str, usize>>,
        available: Vec<Option<bool>>,
        next: usize,
    },
    Closure,
}

#[derive(Debug, Clone)]
pub(super) struct FaceCut<'ir> {
    area: bool,
    witnessed: Vec<&'ir str>,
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
            if !shell_closed(owners, &no_faces, edges, shell) {
                open.insert(shell.id.as_str());
            }
        }
        let volume = if reads.volume && complete && open.is_empty() {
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

    pub(super) fn needs_closure(&self) -> bool {
        matches!(self.volume, VolumeNeed::Closure)
    }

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

    pub(super) fn witnessed(&self) -> &[&'ir str] {
        &self.witnessed
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct FaceMark<'ir> {
    face: &'ir str,
    unavailable_area: bool,
    missing_flux: bool,
    verdict: Verdict,
    shell: &'ir str,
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
                    let Some(after) = next.checked_add(1_usize) else {
                        break;
                    };
                    *next = after;
                }
                if available.get(*next) == Some(&Some(false)) {
                    self.volume = VolumeNeed::Closure;
                }
            }
        }
    }

    fn ended(&self) -> bool {
        !self.area && !matches!(self.volume, VolumeNeed::Flux { .. })
    }
}

pub(super) fn measure_witness_neighbourhood<'ir>(
    owners: &Owners<'_, 'ir>,
    edges: &FastMap<&'ir str, EdgeGeometry<'_>>,
    witnessed: &[&'ir str],
    faces: &mut FastMap<&'ir str, FaceResult<'ir>>,
    mut measure: impl FnMut(&[(&'ir str, &'ir Face)]) -> Result<Vec<FaceResult<'ir>>, ResourceLimit>,
) -> Result<(), ResourceLimit> {
    let mut seen: BTreeSet<&'ir str> = witnessed.iter().copied().collect();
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

fn edge_neighbours<'a, 'ir>(
    owners: &'a Owners<'a, 'ir>,
    face: &'ir str,
) -> impl Iterator<Item = &'ir str> + 'a {
    owners
        .face(face)
        .into_iter()
        .flat_map(|face| owners.face_edges(face))
        .flat_map(|edge| owners.edge_coedges(edge))
        .filter_map(|coedge| owners.coedge_face(coedge))
        .filter(move |other| *other != face)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use super::{Cut, MeasureRun};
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
        let measured = MeasureRun {
            ctx: &ctx,
            pass: &pass,
            kind: ItemKind::Face,
            workers: 2,
        }
        .measure_until_weighted(
            &items,
            |_| 0,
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
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};

        let items: Vec<usize> = (0..320).collect();

        let run_normal = |workers: usize| {
            let ctx = service_context();
            let pass = PassAllowance::new(1 << 30);
            let out = MeasureRun {
                ctx: &ctx,
                pass: &pass,
                kind: ItemKind::Edge,
                workers,
            }
            .measure_all(&items, |_, slice, &item| {
                assert!(slice.charge((item % 7) + 1).is_ok());
                Ok(item * 3 + 1)
            })
            .expect("normal completion");
            (out, pass.used())
        };
        let (parallel_out, parallel_used) = run_normal(4);
        let (serial_out, serial_used) = run_normal(1);
        assert_eq!(parallel_out, serial_out);
        assert_eq!(parallel_used, serial_used);

        let run_exhausted = |workers: usize| {
            let ctx = service_context();
            let pass = PassAllowance::with_limits(1 << 30, 1 << 26, 5);
            let out = MeasureRun {
                ctx: &ctx,
                pass: &pass,
                kind: ItemKind::Edge,
                workers,
            }
            .measure_all(&items, |_, slice, &item| {
                let _exhausted = slice.charge((item % 8) + 1).is_err();
                Ok(item)
            })
            .expect("exhaustion completion");
            (out, pass.used())
        };
        let (parallel_ex, parallel_ex_used) = run_exhausted(4);
        let (serial_ex, serial_ex_used) = run_exhausted(1);
        assert_eq!(parallel_ex, serial_ex);
        assert_eq!(parallel_ex_used, serial_ex_used);

        let run_refusal = |workers: usize| {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::service();
            policy.limits.max_entities = 300;
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("ctx");
            let pass = PassAllowance::with_limits(1 << 30, 1 << 26, 1 << 20);
            MeasureRun {
                ctx: &ctx,
                pass: &pass,
                kind: ItemKind::Edge,
                workers,
            }
            .measure_all(&items, |ctx, slice, &item| {
                assert!(slice.charge(1).is_ok());
                ctx.charge_entities(1, "edge batch refusal")
                    .map_err(|err| match err {
                        cadmpeg_core::CodecError::ResourceLimit(limit) => limit,
                        other => panic!("unexpected error: {other:?}"),
                    })?;
                Ok(item)
            })
        };
        let par_err = run_refusal(4).expect_err("refusal");
        let ser_err = run_refusal(1).expect_err("refusal");
        assert_eq!(par_err.dimension, ResourceDimension::Entities);
        assert_eq!(par_err, ser_err);
    }

    #[test]
    fn guaranteed_safe_wave_lpt_never_executes_past_tight_allowance() {
        use super::Every;

        let items: Vec<(usize, u64)> = (0..10)
            .map(|i| (i, if i == 9 { 1_000_000 } else { 1 }))
            .collect();
        let tail_ran_with_budget = AtomicBool::new(false);
        let run_tight = |workers: usize| {
            let ctx = service_context();
            let pass = PassAllowance::with_limits(200, 100, 100);
            let out = MeasureRun {
                ctx: &ctx,
                pass: &pass,
                kind: ItemKind::Face,
                workers,
            }
            .measure_until_weighted(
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

        let generous_items: Vec<(usize, u64)> = (0..24)
            .map(|i| {
                let idx = u64::try_from(i).unwrap();
                (i, if i >= 18 { 1_000_000 + idx } else { idx + 1 })
            })
            .collect();
        let run_generous = |workers: usize| {
            let ctx = service_context();
            let pass = PassAllowance::with_limits(1 << 20, 100, 100);
            let out = MeasureRun {
                ctx: &ctx,
                pass: &pass,
                kind: ItemKind::Face,
                workers,
            }
            .measure_until_weighted(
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
        use super::Every;

        let items: Vec<(usize, u64)> = (0..64)
            .map(|i| {
                let idx = u64::try_from(i).unwrap();
                (i, if i % 7 == 0 { 10_000 + idx } else { idx + 1 })
            })
            .collect();
        let run_frontier = |workers: usize, allowance: usize| {
            let ctx = service_context();
            let pass = PassAllowance::with_limits(allowance, 100, 100);
            let out = MeasureRun {
                ctx: &ctx,
                pass: &pass,
                kind: ItemKind::Face,
                workers,
            }
            .measure_until_weighted(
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

        let (tight_ser, tight_ser_used) = run_frontier(1, 1800);
        for workers in [2, 4, 16] {
            let (tight_par, tight_par_used) = run_frontier(workers, 1800);
            assert_eq!(tight_par, tight_ser, "tight mismatch at workers={workers}");
            assert_eq!(
                tight_par_used, tight_ser_used,
                "tight used mismatch at workers={workers}"
            );
        }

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
        use super::Every;

        let items: Vec<(usize, u64)> = (0..64).map(|i| (i, 1)).collect();
        let run = |workers: usize, allowance: usize| {
            let started = AtomicUsize::new(0);
            let ctx = service_context();
            let pass = PassAllowance::with_limits(allowance, 100, 100);
            let out = MeasureRun {
                ctx: &ctx,
                pass: &pass,
                kind: ItemKind::Face,
                workers,
            }
            .measure_until_weighted(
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
            assert!(
                par_started <= ser_started + workers,
                "unbounded speculative fan-out at workers={workers}: started={par_started}, ser={ser_started}"
            );
        }
    }
}
