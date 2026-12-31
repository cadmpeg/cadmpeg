// SPDX-License-Identifier: Apache-2.0
//! A loop traversed the other way.

use std::collections::HashMap;

use super::{AnchoredVertexUse, CoedgeId, LoopBoundary, LoopRing, PcurveUse, Sense};
use crate::identity_hash::FastBuildHasher;
use crate::scalar::{DirectedParameterRange, UnitVector3};

impl Sense {
    /// The sense of a use that a record flags as reversed or not.
    #[must_use]
    pub const fn from_reversed(reversed: bool) -> Self {
        if reversed {
            Self::Reversed
        } else {
            Self::Forward
        }
    }

    /// The other sense.
    #[must_use]
    pub const fn reversed(self) -> Self {
        match self {
            Self::Forward => Self::Reversed,
            Self::Reversed => Self::Forward,
        }
    }

    /// 1 for forward and -1 for reversed: the factor that turns a normal or a
    /// signed measure of the carrier into that of its use.
    #[must_use]
    pub const fn sign(self) -> f64 {
        match self {
            Self::Forward => 1.0,
            Self::Reversed => -1.0,
        }
    }

    /// The normal of a use of a carrier with `normal`: the outward normal of a
    /// face on a plane.
    #[must_use]
    pub fn orient(self, normal: UnitVector3) -> UnitVector3 {
        match self {
            Self::Forward => normal,
            Self::Reversed => normal.reversed(),
        }
    }

    /// The two ends of a carrier in the order in which a use in this sense
    /// reaches them.
    #[must_use]
    pub fn along<T>(self, [start, end]: [T; 2]) -> [T; 2] {
        match self {
            Self::Forward => [start, end],
            Self::Reversed => [end, start],
        }
    }
}

/// Turns the pcurve uses of one coedge or pole the other way: the last comes
/// first, and each runs over its interval from the end to the start.
/// `unstated` gives the interval of a use that states none. A use that it
/// gives none stays without one.
///
/// # Errors
///
/// The first error of `unstated`, before a use changes its direction.
pub fn reverse_uses<E>(
    uses: &mut [PcurveUse],
    unstated: impl FnMut(&PcurveUse) -> Result<Option<DirectedParameterRange>, E>,
) -> Result<(), E> {
    state_intervals(uses.iter_mut(), unstated)?;
    turn(uses);
    Ok(())
}

fn state_intervals<'a, E>(
    uses: impl IntoIterator<Item = &'a mut PcurveUse>,
    mut unstated: impl FnMut(&PcurveUse) -> Result<Option<DirectedParameterRange>, E>,
) -> Result<(), E> {
    for use_ in uses {
        if use_.parameter_range.is_none() {
            use_.parameter_range = unstated(use_)?;
        }
    }
    Ok(())
}

fn turn(uses: &mut [PcurveUse]) {
    uses.reverse();
    for use_ in uses {
        use_.parameter_range = use_.parameter_range.map(DirectedParameterRange::reversed);
    }
}

impl LoopBoundary {
    /// Turns this boundary the other way: the coedges in reverse order, each
    /// pole after the coedge that now comes before it, and the uses of each
    /// pole as [`reverse_uses`] turns them. The sense and the uses of each
    /// coedge turn with its own record.
    ///
    /// # Errors
    ///
    /// The first error of `unstated`, before the boundary changes its direction.
    pub fn reverse<E>(
        &mut self,
        unstated: impl FnMut(&PcurveUse) -> Result<Option<DirectedParameterRange>, E>,
    ) -> Result<(), E> {
        state_intervals(self.vertex_pcurves_mut(), unstated)?;
        match self {
            Self::Vertex { pcurves, .. } => turn(pcurves),
            Self::Ring(ring) => ring.turn(),
        }
        Ok(())
    }
}

impl LoopRing {
    fn turn(&mut self) {
        self.coedges.reverse();
        if self.vertex_uses.is_empty() {
            return;
        }
        let places: HashMap<&CoedgeId, usize, FastBuildHasher> = self
            .coedges
            .iter()
            .enumerate()
            .map(|(place, coedge)| (coedge, place))
            .collect();
        let count = self.coedges.len();
        let mut placed: Vec<(usize, AnchoredVertexUse)> = std::mem::take(&mut self.vertex_uses)
            .into_iter()
            .rev()
            .map(|mut vertex| {
                turn(&mut vertex.pcurves);
                let place = (places[&vertex.after] + count - 1) % count;
                vertex.after = self.coedges[place].clone();
                (place, vertex)
            })
            .collect();
        placed.sort_by_key(|(place, _)| *place);
        self.vertex_uses = placed.into_iter().map(|(_, vertex)| vertex).collect();
    }
}

#[cfg(test)]
mod tests;
