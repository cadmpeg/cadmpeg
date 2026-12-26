// SPDX-License-Identifier: Apache-2.0

use super::*;

fn stored(outer: bool, ids: &[u64]) -> Loop {
    Loop {
        entries: ids
            .iter()
            .map(|id| Entry {
                primary_id: *id,
                secondary_id: 0,
                reversed: id % 2 == 0,
                piece: [1, 2],
            })
            .collect(),
        outer,
    }
}

fn entity(entry: &Entry) -> Option<SketchEntityId> {
    (entry.primary_id < 9)
        .then(|| SketchEntityId::mint(format!("synthetic:test:id#{}", entry.primary_id)).unwrap())
}

#[test]
fn a_region_has_its_one_exterior_ring_first() {
    let ring = |ids: &[u64]| -> Ring {
        stored(false, ids)
            .entries
            .iter()
            .map(|entry| {
                let use_ = SketchEntityUse {
                    entity: entity(entry).unwrap(),
                    reversed: entry.reversed,
                };
                (use_, entry.piece)
            })
            .collect()
    };
    let hole = stored(false, &[1]);
    let outer = stored(true, &[2, 3]);
    assert_eq!(
        rings(&[hole.clone(), outer.clone()], entity),
        Some(vec![ring(&[2, 3]), ring(&[1])])
    );
    assert_eq!(rings(std::slice::from_ref(&hole), entity), None);
    assert_eq!(rings(&[outer.clone(), hole, outer], entity), None);
    // The Sketch has no curve 9.
    assert_eq!(rings(&[stored(true, &[2, 9])], entity), None);
}

#[test]
fn the_further_regions_name_every_curve_of_the_first() {
    let region = |further: &[&[u64]]| StoredRegion {
        first: vec![stored(true, &[1, 2])],
        further: further.iter().map(|ids| vec![stored(true, ids)]).collect(),
    };
    assert!(region(&[]).is_composed());
    assert!(region(&[&[1, 3], &[3, 2]]).is_composed());
    assert!(!region(&[&[1, 3]]).is_composed());
}
