// SPDX-License-Identifier: Apache-2.0
//! Which closed loops lie inside which others, and the regions they bound.

use std::convert::Infallible;

/// The nesting of closed loops, each named by its position.
///
/// A loop is next inside another where no third loop lies between them. Two
/// loops that cross can both be next around a third.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nesting {
    around: Vec<Vec<usize>>,
    inside: Vec<Vec<usize>>,
}

/// The loop that holds all others: the first of the largest of `areas`, where
/// each other loop lies inside it and no two of the others cross. `lies_inside`
/// takes the inner loop first. `None` where there is no such loop.
///
/// # Errors
///
/// The first error of `lies_inside` or `cross`.
pub fn outer_of_all<E>(
    areas: &[f64],
    mut lies_inside: impl FnMut(usize, usize) -> Result<bool, E>,
    mut cross: impl FnMut(usize, usize) -> Result<bool, E>,
) -> Result<Option<usize>, E> {
    let Some(outer) = (0..areas.len()).reduce(|best, at| {
        if areas[at].abs() > areas[best].abs() {
            at
        } else {
            best
        }
    }) else {
        return Ok(None);
    };
    for inner in (0..areas.len()).filter(|&at| at != outer) {
        if !lies_inside(inner, outer)? {
            return Ok(None);
        }
        for other in (0..areas.len()).skip(inner).skip(1) {
            if other != outer && cross(inner, other)? {
                return Ok(None);
            }
        }
    }
    Ok(Some(outer))
}

impl Nesting {
    /// The owner of a hole: of `outers`, the one of least area for which `holds`
    /// answers, with that answer. `holds` is asked in ascending order of area,
    /// and `outers` is left in that order.
    ///
    /// # Errors
    ///
    /// The first error of `holds`.
    pub fn nearest_owner<'a, T, R, E>(
        outers: &'a mut [T],
        area: impl Fn(&T) -> f64,
        mut holds: impl FnMut(&T) -> Result<Option<R>, E>,
    ) -> Result<Option<(&'a T, R)>, E> {
        outers.sort_by(|left, right| area(left).total_cmp(&area(right)));
        for outer in outers.iter() {
            if let Some(answer) = holds(outer)? {
                return Ok(Some((outer, answer)));
            }
        }
        Ok(None)
    }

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

    /// The faces of the material inside loop `outer` without its `holes`:
    /// `outer` and each loop in it that is in no hole, in ascending order, each
    /// with the loops next inside it as its holes.
    pub fn faces<'a>(
        &'a self,
        outer: usize,
        holes: &'a [usize],
    ) -> impl Iterator<Item = (usize, &'a [usize])> {
        (0..self.around.len())
            .filter(move |&face| face == outer || self.contains(outer, face))
            .filter(move |&face| {
                !holes
                    .iter()
                    .any(|&hole| face == hole || self.contains(hole, face))
            })
            .map(|face| (face, self.inside(face)))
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
