// SPDX-License-Identifier: Apache-2.0
//! Whether faces close at the edges they use.

use std::collections::HashMap;
use std::hash::Hash;

use super::Sense;
use crate::index::FastBuildHasher;

/// The uses of each edge by a set of faces: the forward uses less the
/// reversed uses.
#[derive(Debug, Clone)]
pub struct EdgeBalance<K> {
    edges: HashMap<K, i64, FastBuildHasher>,
}

impl<K> Default for EdgeBalance<K> {
    fn default() -> Self {
        Self {
            edges: HashMap::default(),
        }
    }
}

impl<K: Eq + Hash> EdgeBalance<K> {
    /// Adds one use of `edge` in the direction `sense`. The caller leaves out
    /// the uses of an edge that collapses to a point, which bounds no area.
    pub fn add(&mut self, edge: K, sense: Sense) {
        *self.edges.entry(edge).or_default() += match sense {
            Sense::Forward => 1,
            Sense::Reversed => -1,
        };
    }

    /// Whether the faces close at every edge: each edge is used as often
    /// forward as reversed. An edge where two parts of a boundary touch has
    /// two uses each way and closes them as an edge of two faces does. `None`
    /// where no use was added.
    #[must_use]
    pub fn closes(&self) -> Option<bool> {
        (!self.edges.is_empty()).then(|| self.edges.values().all(|balance| *balance == 0))
    }
}

#[cfg(test)]
mod tests {
    use super::EdgeBalance;
    use crate::topology::Sense::{self, Forward, Reversed};

    fn closes(uses: &[(&str, Sense)]) -> Option<bool> {
        let mut balance = EdgeBalance::default();
        for (edge, sense) in uses {
            balance.add(*edge, *sense);
        }
        balance.closes()
    }

    #[test]
    fn faces_close_where_each_edge_is_used_as_often_each_way() {
        let touching = [
            ("shared", Forward),
            ("shared", Reversed),
            ("touching", Forward),
            ("touching", Reversed),
            ("touching", Forward),
            ("touching", Reversed),
        ];
        assert_eq!(closes(&touching), Some(true));
        assert_eq!(closes(&touching[..5]), Some(false));
        assert_eq!(closes(&[("edge", Forward), ("edge", Forward)]), Some(false));
        assert_eq!(closes(&[("edge", Reversed)]), Some(false));
        assert_eq!(closes(&[]), None);
    }
}
