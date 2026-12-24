// SPDX-License-Identifier: Apache-2.0
//! Ring traversal by oriented vertex identity.
//!
//! A ring lists its coedges in traversal order by contract. A ring that does
//! not has the one order that [`loop_order`] finds, or none.

use cadmpeg_ir::topology::loop_order::{loop_order, loop_order_within, LoopOrderError};

use crate::report::ListedOrder;

/// One closed traversal of a ring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Traversal {
    /// Listed indices in traversal order, starting at the first listed
    /// coedge.
    pub(crate) order: Vec<usize>,
    /// The listed order against the traversal.
    pub(crate) listed: ListedOrder,
}

impl From<Vec<usize>> for Traversal {
    fn from(order: Vec<usize>) -> Self {
        let reversed = |(position, index): (usize, &usize)| *index == position + 1;
        let listed = if order.iter().copied().eq(0..order.len()) {
            ListedOrder::Traversal
        } else if order.iter().skip(1).rev().enumerate().all(reversed) {
            ListedOrder::Reversed
        } else {
            ListedOrder::Other
        };
        Self { order, listed }
    }
}

/// The traversal of a ring whose coedges run from `ends[i].0` to `ends[i].1`.
pub(crate) fn traverse(ends: &[(&str, &str)]) -> Result<Traversal, LoopOrderError> {
    loop_order(ends).map(Traversal::from)
}

/// The traversal of a ring with a search of at most `steps` steps, and the
/// work it took: one unit per listed coedge for the continuity test plus
/// one per search step.
pub(crate) fn traverse_counted(
    ends: &[(&str, &str)],
    steps: usize,
) -> (Result<Traversal, LoopOrderError>, usize) {
    let (order, taken) = loop_order_within(ends, steps);
    (order.map(Traversal::from), ends.len() + taken)
}

#[cfg(test)]
mod tests {
    use super::{traverse, traverse_counted};
    use crate::report::ListedOrder;
    use cadmpeg_ir::topology::loop_order::LoopOrderError;

    #[test]
    fn a_continuous_listed_order_is_the_traversal() {
        let ends = [("a", "b"), ("b", "c"), ("c", "a")];
        let traversal = traverse(&ends).unwrap();
        assert_eq!(traversal.order, [0, 1, 2]);
        assert_eq!(traversal.listed, ListedOrder::Traversal);
    }

    #[test]
    fn a_ring_listed_out_of_order_is_reported() {
        // The coedges run a→b, d→a, b→c, c→d, listed in that order.
        let ends = [("a", "b"), ("d", "a"), ("b", "c"), ("c", "d")];
        let traversal = traverse(&ends).unwrap();
        assert_eq!(traversal.order, [0, 2, 3, 1]);
        assert_eq!(traversal.listed, ListedOrder::Other);
    }

    #[test]
    fn a_reversed_listing_is_reported() {
        // Coedges 1, 2, 3, 4 whose traversal is 1, 4, 3, 2.
        let ends = [("a", "b"), ("d", "a"), ("c", "d"), ("b", "c")];
        let traversal = traverse(&ends).unwrap();
        assert_eq!(traversal.order, [0, 3, 2, 1]);
        assert_eq!(traversal.listed, ListedOrder::Reversed);
    }

    #[test]
    fn a_counted_traversal_charges_the_listing_and_the_search() {
        let continuous = [("a", "b"), ("b", "c"), ("c", "a")];
        assert_eq!(traverse_counted(&continuous, 0).1, 3);
        let reversed = [("a", "b"), ("d", "a"), ("c", "d"), ("b", "c")];
        let (result, work) = traverse_counted(&reversed, usize::MAX);
        assert_eq!(result.unwrap().listed, ListedOrder::Reversed);
        assert!(work > reversed.len());
        let (result, work) = traverse_counted(&reversed, 1);
        assert_eq!(result, Err(LoopOrderError::Exhausted));
        assert_eq!(work, reversed.len() + 2);
    }
}
