// SPDX-License-Identifier: Apache-2.0
//! The faces and edges of one historical state by the Design pick whose record
//! index their tracking attributes store.

use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;

/// The tagged faces and edges of one state. The index holds one entry for each
/// stored tag, so its work is that of reading the rows once.
pub(super) struct PickTagIndex {
    entities: FastMap<(AsmHistoricalEntityKind, u32), Vec<i64>>,
}

impl PickTagIndex {
    pub(super) fn new(topology: &AsmHistoricalTopology) -> Self {
        let mut entities = FastMap::<_, Vec<_>>::default();
        for row in &topology.pick_tags {
            for &pick in &row.picks {
                entities
                    .entry((row.entity_kind, pick))
                    .or_default()
                    .push(row.entity_ref);
            }
        }
        Self { entities }
    }

    /// The entities of `kind` that are tagged with the pick of record index
    /// `pick`, in slot order.
    pub(super) fn entities(&self, kind: AsmHistoricalEntityKind, pick: u32) -> &[i64] {
        self.entities.get(&(kind, pick)).map_or(&[], Vec::as_slice)
    }

    /// The one entity of [`Self::entities`]. Several entities, the pieces of a
    /// split one or its copies, give none.
    pub(super) fn sole(&self, kind: AsmHistoricalEntityKind, pick: u32) -> Option<i64> {
        match self.entities(kind, pick) {
            [entity] => Some(*entity),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_f3d_native::history_records::AsmHistoricalPickTags;

    #[test]
    fn a_pick_gives_its_entities_by_kind() {
        use AsmHistoricalEntityKind::{Edge, Face};

        let row = |entity_ref, entity_kind, picks: &[u32]| AsmHistoricalPickTags {
            entity_ref,
            entity_kind,
            picks: picks.to_vec(),
        };
        let topology = AsmHistoricalTopology {
            pick_tags: vec![
                row(3, Edge, &[52]),
                row(5, Face, &[41, 52]),
                row(7, Face, &[41]),
            ]
            .into(),
            ..AsmHistoricalTopology::default()
        };
        let index = PickTagIndex::new(&topology);
        assert_eq!(index.entities(Face, 41), [5, 7]);
        assert_eq!(index.sole(Face, 41), None);
        assert_eq!(index.sole(Face, 52), Some(5));
        assert_eq!(index.sole(Edge, 52), Some(3));
        assert_eq!(index.sole(Edge, 41), None);
        assert!(index.entities(Face, 9).is_empty());
    }
}
