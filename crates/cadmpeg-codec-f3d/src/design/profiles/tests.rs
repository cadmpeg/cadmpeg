// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::scalar::DirectedParameterRange;

fn curve(name: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap()
}

fn names(ring: RegionRing<'_>) -> Vec<SketchEntityId> {
    ring.curves().cloned().collect()
}

#[test]
fn stored_rings_are_one_outer_loop_and_its_holes_in_any_order() {
    let loops = SketchProfileLoops::of_rings([Some((4, true)), Some((2, false)), Some((7, true))])
        .expect("one outer ring");
    assert_eq!(loops.indices().collect::<Vec<_>>(), [2, 4, 7]);
    for rings in [
        vec![],
        vec![Some((4, true))],
        vec![Some((2, false)), Some((3, false))],
        vec![Some((2, false)), Some((2, true))],
        vec![Some((2, false)), None],
    ] {
        assert!(SketchProfileLoops::of_rings(rings).is_none());
    }
}

#[test]
fn the_rings_of_a_region_are_its_outer_ring_then_its_holes() {
    let id = SketchId::mint("synthetic:test:sketch#rings").unwrap();
    let sketch = crate::design::test_support::sketch_of_loops(
        id,
        vec![vec![curve("hole")], vec![curve("a"), curve("b")]],
    );
    let whole = SketchProfileRegion::loops(1, vec![0]).unwrap();
    let rings: Vec<_> = whole
        .rings(&sketch)
        .unwrap()
        .into_iter()
        .map(names)
        .collect();
    assert_eq!(rings, [vec![curve("a"), curve("b")], vec![curve("hole")]]);
    assert_eq!(whole.trimmed_uses().count(), 0);
    let missing = SketchProfileRegion::loops(1, vec![9]).unwrap();
    assert!(missing.rings(&sketch).is_none());

    let use_ = |name: &str| TrimmedBoundaryUse {
        entity: curve(name),
        parameter_range: DirectedParameterRange::new([0.0, 1.0]).unwrap(),
        reversed: false,
    };
    let trimmed =
        SketchProfileRegion::trimmed(vec![use_("c")], vec![vec![use_("d"), use_("e")]]).unwrap();
    let rings: Vec<_> = trimmed
        .rings(&sketch)
        .unwrap()
        .into_iter()
        .map(names)
        .collect();
    assert_eq!(rings, [vec![curve("c")], vec![curve("d"), curve("e")]]);
    assert_eq!(trimmed.trimmed_uses().count(), 3);
}
