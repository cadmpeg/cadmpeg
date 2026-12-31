// SPDX-License-Identifier: Apache-2.0
//! Which closed loops lie inside which others, and the regions they bound.

use std::convert::Infallible;

/// Checks that the `count` edges of a closed ring are nondegenerate, no
/// non-adjacent pair meets, and every adjacent pair meets cleanly.
///
/// # Errors
///
/// Returns `degenerate_err` if `degenerate` is true for any edge,
/// `intersect_err` if a non-adjacent pair is not separated or an adjacent pair
/// fails `adjacent_ok`, or the first error from `separated` or `adjacent_ok`.
pub fn admit_simple_ring<E>(
    count: usize,
    mut degenerate: impl FnMut(usize) -> bool,
    mut separated: impl FnMut(usize, usize) -> Result<bool, E>,
    mut adjacent_ok: impl FnMut(usize, usize) -> Result<bool, E>,
    degenerate_err: impl FnOnce() -> E,
    intersect_err: impl FnOnce() -> E,
) -> Result<(), E> {
    for i in 0..count {
        if degenerate(i) {
            return Err(degenerate_err());
        }
        for j in 0..i {
            let adjacent = i == j + 1 || (j == 0 && i + 1 == count);
            if separated(i, j)? {
                continue;
            }
            if !adjacent || !adjacent_ok(i, j)? {
                return Err(intersect_err());
            }
        }
    }
    Ok(())
}

/// The nesting of closed loops, each named by its position.
///
/// A loop is next inside another where no third loop lies between them. Two
/// loops that cross can both be next around a third.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nesting {
    around: Vec<Vec<usize>>,
    inside: Vec<Vec<usize>>,
}

impl Nesting {
    /// The nesting of `count` loops, where `contains` tells whether its first
    /// loop holds its second.
    pub fn new(count: usize, mut contains: impl FnMut(usize, usize) -> bool) -> Self {
        let Ok(found) = Self::try_new(count, |outer, inner| {
            Ok::<_, Infallible>(contains(outer, inner))
        });
        found
    }

    /// As [`Self::new`], where a pair can have no answer.
    ///
    /// # Errors
    ///
    /// The first error of `contains`.
    pub fn try_new<E>(
        count: usize,
        mut contains: impl FnMut(usize, usize) -> Result<bool, E>,
    ) -> Result<Self, E> {
        let mut found = Self {
            around: Vec::with_capacity(count),
            inside: (0..count).map(|_| Vec::new()).collect(),
        };
        for inner in 0..count {
            let mut around = Vec::new();
            for outer in (0..count).filter(|outer| *outer != inner) {
                if contains(outer, inner)? {
                    around.push(outer);
                }
            }
            found.around.push(around);
        }
        for inner in 0..count {
            for outer in found.next_around(inner).collect::<Vec<_>>() {
                found.inside[outer].push(inner);
            }
        }
        Ok(found)
    }

    /// The loops around `inner`, in ascending order.
    pub fn around(&self, inner: usize) -> &[usize] {
        &self.around[inner]
    }

    /// Whether loop `outer` holds loop `inner`.
    pub fn contains(&self, outer: usize, inner: usize) -> bool {
        self.around[inner].binary_search(&outer).is_ok()
    }

    /// Whether one of two loops holds the other.
    pub fn related(&self, left: usize, right: usize) -> bool {
        self.contains(left, right) || self.contains(right, left)
    }

    /// The loops next inside `outer`, in ascending order.
    pub fn inside(&self, outer: usize) -> &[usize] {
        &self.inside[outer]
    }

    /// The loop next around `inner`. `None` where no loop or more than one
    /// is.
    pub fn parent(&self, inner: usize) -> Option<usize> {
        let mut next = self.next_around(inner);
        next.next().filter(|_| next.next().is_none())
    }

    fn next_around(&self, inner: usize) -> impl Iterator<Item = usize> + '_ {
        let around = &self.around[inner];
        around
            .iter()
            .copied()
            .filter(|outer| !around.iter().any(|between| self.contains(*outer, *between)))
    }

    /// The loop around `inner` that `size` ranks least, among the loops that
    /// `size` ranks. The lowest position of equal ones.
    pub fn least_around(
        &self,
        inner: usize,
        size: impl FnMut(usize) -> Option<f64>,
    ) -> Option<usize> {
        Self::least(self.around(inner).iter().copied(), size)
    }

    /// [`Self::least_around`] for a caller that has the loops around one loop
    /// and no nesting of all of them.
    pub fn least(
        around: impl IntoIterator<Item = usize>,
        mut size: impl FnMut(usize) -> Option<f64>,
    ) -> Option<usize> {
        around
            .into_iter()
            .filter_map(|outer| Some((outer, size(outer)?)))
            .min_by(|left, right| left.1.total_cmp(&right.1).then(left.0.cmp(&right.0)))
            .map(|(outer, _)| outer)
    }

    /// The one loop that no other loop holds. `None` where no loop or more
    /// than one is.
    pub fn outermost(&self) -> Option<usize> {
        let mut free = (0..self.around.len()).filter(|at| self.around[*at].is_empty());
        free.next().filter(|_| free.next().is_none())
    }

    /// The most loops around one loop.
    pub fn deepest(&self) -> usize {
        self.around.iter().map(Vec::len).max().unwrap_or(0)
    }

    /// The regions of alternating nesting: each loop with an even number of
    /// loops around it, in ascending order, and the loops next inside it as
    /// its holes.
    pub fn alternating(&self) -> impl Iterator<Item = (usize, &[usize])> {
        self.around
            .iter()
            .zip(&self.inside)
            .enumerate()
            .filter(|(_, (around, _))| around.len().is_multiple_of(2))
            .map(|(outer, (_, holes))| (outer, holes.as_slice()))
    }
}

#[cfg(test)]
mod tests;
