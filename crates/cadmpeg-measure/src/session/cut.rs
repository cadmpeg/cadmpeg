// SPDX-License-Identifier: Apache-2.0
//! Items measured in order until a decision taken over their results, in
//! that order, no longer needs the items after them.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::topology::Face;

use crate::budget::{ItemBudget, ItemKind, PassAllowance};
use crate::face::{FaceResult, Verdict};
use crate::value::Quantity;
use crate::MIN_PARALLEL_ITEMS;

/// A decision taken over item results in item order.
pub(super) trait Cut<I, T> {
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
    type Mark = ();

    fn mark(&self, _: &I, _: &T) {}

    fn read(&mut self, (): ()) {}

    fn ended(&self) -> bool {
        false
    }
}

/// The decision that ends at the first item whose result is `true`.
#[derive(Clone, Copy, Default)]
pub(super) struct First {
    found: bool,
}

impl<I> Cut<I, bool> for First {
    type Mark = bool;

    fn mark(&self, _: &I, &result: &bool) -> bool {
        result
    }

    fn read(&mut self, mark: bool) {
        self.found |= mark;
    }

    fn ended(&self) -> bool {
        self.found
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
/// have finished, ends before an item; the results commit in item order
/// ([`DecodeContext::commit_fork`]) until `cut` ends, and the items after the
/// committed ones are measured in order on this thread until it ends. No
/// item after the end reaches the pass or the context.
pub(super) fn measured_until<'i, I: Sync, T: Send, C: Cut<I, T> + Clone + Send + Sync>(
    ctx: &DecodeContext<'_>,
    pass: &PassAllowance,
    kind: ItemKind,
    workers: usize,
    items: &'i [I],
    measure: impl Fn(&DecodeContext<'_>, &ItemBudget<'_>, &'i I) -> Result<T, ResourceLimit> + Sync,
    mut cut: C,
) -> Result<Vec<(T, bool)>, ResourceLimit> {
    let in_slice = |ctx: &DecodeContext<'_>, pass: &PassAllowance, item: &'i I| {
        let slice = pass.item_slice(kind);
        let result = measure(ctx, &slice, item)?;
        Ok((result, slice.exhausted()))
    };
    let mut measured = Vec::with_capacity(items.len());
    let remaining = pass.remaining();
    if let Some(spare) = remaining
        .checked_sub(pass.limit(kind))
        .filter(|_| items.len() >= MIN_PARALLEL_ITEMS && !cut.ended())
    {
        let used = AtomicUsize::new(0);
        let (face_limit, edge_limit) = (pass.face_limit(), pass.edge_limit());
        let ahead = Ahead::new(items, cut.clone());
        let positioned: Vec<(usize, &'i I)> = items.iter().enumerate().collect();
        let marker = &cut;
        let forks = ctx.fork_each(workers, &positioned, |ctx, &(position, item)| {
            if ahead.past_end(position) {
                return None;
            }
            let local_pass = PassAllowance::with_limits(remaining, face_limit, edge_limit);
            let (result, slice_exhausted) = in_slice(ctx, &local_pass, item).ok()?;
            let item_used = local_pass.used();
            used.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |total| {
                total.checked_add(item_used).filter(|total| *total <= spare)
            })
            .ok()?;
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
    while let Some(item) = items.get(measured.len()).filter(|_| !cut.ended()) {
        let (result, slice_exhausted) = in_slice(ctx, pass, item)?;
        cut.read(cut.mark(item, &result));
        measured.push((result, slice_exhausted));
    }
    Ok(measured)
}

/// A copy of a cut read ahead of the commits, over the items the forks have
/// finished, which tells the forks the first item it no longer needs.
struct Ahead<C, M> {
    /// The position of the last item the cut needs; every item once unknown.
    last: AtomicUsize,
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
            last: AtomicUsize::new(usize::MAX),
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
    /// The body's volume.
    pub(crate) volume: bool,
    /// Every other quantity, which needs every face.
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

/// How far a quantity of a body row needs the body's faces, taken in ID
/// order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Need {
    /// No further face.
    Met,
    /// Faces up to the first that decides it.
    Pending,
    /// Every face.
    Every,
}

/// The faces of one body, in ID order, that its area and volume read.
///
/// The area is the sum over the faces in ID order and names the first face
/// whose area is unavailable; that face decides it when no face before it
/// awaits a witness, whose verdict could change its reported area. The
/// volume of a body whose shells are complete is unavailable as soon as one
/// shell is open; a shell that every edge closes is open when one of its
/// faces reaches a natural domain edge, so that face decides it.
#[derive(Debug, Clone)]
pub(super) struct FaceCut<'ir> {
    area: Need,
    /// The shells whose closure a natural face decides, while the volume
    /// awaits one.
    volume: Option<BTreeSet<&'ir str>>,
}

impl<'ir> FaceCut<'ir> {
    /// The cut of a body whose rows read `reads`, where `open_shells` gives
    /// the shells a natural face would open, `None` where the volume is
    /// decided whatever the faces measure.
    pub(super) fn new(
        reads: BodyReads,
        open_shells: impl FnOnce() -> Option<BTreeSet<&'ir str>>,
    ) -> Self {
        let area = if reads.every {
            Need::Every
        } else if reads.area {
            Need::Pending
        } else {
            Need::Met
        };
        let volume = (reads.volume && !reads.every).then(open_shells).flatten();
        Self { area, volume }
    }
}

/// What a face cut reads of one face.
#[derive(Debug, Clone, Copy)]
pub(super) struct FaceMark<'ir> {
    unavailable_area: bool,
    unconfirmed: bool,
    /// The face's shell, where its region reaches a natural domain edge.
    natural_shell: Option<&'ir str>,
}

impl<'ir> FaceCut<'ir> {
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

    /// The shells whose closure a natural face decides, once the area needs
    /// no further face while the volume awaits one.
    pub(super) fn volume_after_area(&self) -> Option<&BTreeSet<&'ir str>> {
        (self.area == Need::Met)
            .then_some(self.volume.as_ref())
            .flatten()
    }

    /// This cut, ending once the area needs no further face.
    pub(super) const fn until_area(self) -> AreaCut<'ir> {
        AreaCut(self)
    }
}

/// A face cut that ends once the area needs no further face, whatever the
/// volume still awaits.
#[derive(Debug, Clone)]
pub(super) struct AreaCut<'ir>(FaceCut<'ir>);

impl<'ir> Cut<(&'ir str, &'ir Face), FaceResult<'ir>> for AreaCut<'ir> {
    type Mark = FaceMark<'ir>;

    fn mark(&self, face: &(&'ir str, &'ir Face), result: &FaceResult<'ir>) -> FaceMark<'ir> {
        self.0.mark(face, result)
    }

    fn read(&mut self, mark: FaceMark<'ir>) {
        self.0.read(mark);
    }

    fn ended(&self) -> bool {
        self.0.area == Need::Met
    }
}

impl<'ir> Cut<(&'ir str, &'ir Face), FaceResult<'ir>> for FaceCut<'ir> {
    type Mark = FaceMark<'ir>;

    fn mark(&self, &(_, face): &(&'ir str, &'ir Face), result: &FaceResult<'ir>) -> FaceMark<'ir> {
        FaceMark {
            unavailable_area: matches!(result.row.measures.area, Quantity::Unavailable(_)),
            unconfirmed: result.verdict == Verdict::Unconfirmed,
            natural_shell: result.natural.then_some(face.shell.as_str()),
        }
    }

    fn read(&mut self, mark: FaceMark<'ir>) {
        if self.area == Need::Pending {
            if mark.unconfirmed {
                self.area = Need::Every;
            } else if mark.unavailable_area {
                self.area = Need::Met;
            }
        }
        if let (Some(shells), Some(shell)) = (&self.volume, mark.natural_shell) {
            if shells.contains(shell) {
                self.volume = None;
            }
        }
    }

    fn ended(&self) -> bool {
        self.area == Need::Met && self.volume.is_none()
    }
}
