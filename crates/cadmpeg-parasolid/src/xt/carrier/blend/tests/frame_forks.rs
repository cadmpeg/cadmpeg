// SPDX-License-Identifier: Apache-2.0
//! Unit tests of fork caches of the blend surface-frame certificates.

use super::super::{
    BlendSectionFrame, BlendSurfaceFrameCache, SettledRailOrder,
    MAX_BLEND_SURFACE_FRAME_CACHE_ENTRIES,
};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point3, Vector3};

fn surface(name: &str) -> SurfaceId {
    SurfaceId::mint(format!("test:model:entity#synthetic:{name}")).expect("identity grammar")
}

/// A section frame whose centre lies at `x` on the x axis.
fn frame(x: f64) -> BlendSectionFrame {
    (
        (
            Point3::new(x, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            1.0,
        ),
        0,
    )
}

/// A cache that holds `names` at spine parameter 0, in that order.
fn cache_with(names: &[&str]) -> BlendSurfaceFrameCache {
    let mut cache = BlendSurfaceFrameCache::default();
    for (ordinal, name) in names.iter().enumerate() {
        let x = cadmpeg_core::convert::f64_from_index(ordinal).expect("small fixture index");
        cache.remember(&surface(name), 0.0, false, frame(x), 3);
    }
    cache
}

/// A cache filled to its bound with frames at spine parameter 0 of
/// `filled-0` to `filled-{bound - 1}`, inserted in that order.
fn full_cache() -> BlendSurfaceFrameCache {
    let mut cache = BlendSurfaceFrameCache::default();
    for ordinal in 0..MAX_BLEND_SURFACE_FRAME_CACHE_ENTRIES {
        let x = cadmpeg_core::convert::f64_from_index(ordinal).expect("bounded fixture index");
        cache.remember(
            &surface(&format!("filled-{ordinal}")),
            0.0,
            false,
            frame(x),
            3,
        );
    }
    cache
}

#[test]
fn a_fork_that_reads_what_it_reads_in_order_is_admitted_and_absorbed_in_order() {
    let mut serial = cache_with(&["a", "b"]);
    let mut parallel = cache_with(&["a", "b"]);
    let frozen = parallel
        .frozen()
        .expect("a cache that is not a fork freezes");
    let mut fork = BlendSurfaceFrameCache::fork(&frozen);
    assert!(fork.frozen().is_none());

    for cache in [&mut serial, &mut parallel] {
        cache.remember(&surface("c"), 0.0, false, frame(2.0), 5);
    }
    let steps = |cache: &mut BlendSurfaceFrameCache| {
        let hit = cache.get(&surface("a"), 0.0, false);
        cache.remember(&surface("d"), 0.0, false, frame(3.0), 7);
        let own = cache.get(&surface("d"), 0.0, false);
        let missing = cache.get(&surface("e"), 0.0, false);
        (hit, own, missing)
    };
    let in_order = steps(&mut serial);
    assert_eq!(steps(&mut fork), in_order);
    assert_eq!(
        in_order,
        (Some((frame(0.0), 3)), Some((frame(3.0), 7)), None)
    );

    assert!(parallel.admits(&fork));
    parallel.absorb(fork);
    for name in ["a", "b", "c", "d", "e"] {
        assert_eq!(
            parallel.get(&surface(name), 0.0, false),
            serial.get(&surface(name), 0.0, false),
            "{name}"
        );
    }
}

#[test]
fn a_fork_whose_lookup_an_earlier_item_rewrote_is_not_admitted() {
    let mut parallel = cache_with(&["a"]);
    let frozen = parallel
        .frozen()
        .expect("a cache that is not a fork freezes");
    let mut fork = BlendSurfaceFrameCache::fork(&frozen);
    assert_eq!(fork.get(&surface("a"), 0.0, false), Some((frame(0.0), 3)));
    assert!(parallel.admits(&fork));

    parallel.remember(&surface("a"), 0.0, false, frame(9.0), 3);
    assert!(!parallel.admits(&fork));
}

#[test]
fn a_fork_that_only_rewrites_an_entry_an_earlier_item_rewrote_is_admitted() {
    let mut parallel = cache_with(&["a"]);
    let frozen = parallel
        .frozen()
        .expect("a cache that is not a fork freezes");
    let mut fork = BlendSurfaceFrameCache::fork(&frozen);
    fork.remember(&surface("a"), 0.0, false, frame(2.0), 4);

    parallel.remember(&surface("a"), 0.0, false, frame(1.0), 3);
    assert!(parallel.admits(&fork));
    parallel.absorb(fork);
    assert_eq!(
        parallel.get(&surface("a"), 0.0, false),
        Some((frame(2.0), 4))
    );
}

#[test]
fn a_fork_whose_missing_entry_an_earlier_item_inserted_is_not_admitted() {
    let mut parallel = BlendSurfaceFrameCache::default();
    let frozen = parallel
        .frozen()
        .expect("a cache that is not a fork freezes");
    let mut fork = BlendSurfaceFrameCache::fork(&frozen);
    assert!(fork.get(&surface("a"), 0.0, false).is_none());

    parallel.remember(&surface("a"), 0.0, false, frame(0.0), 3);
    assert!(!parallel.admits(&fork));
}

#[test]
fn a_fork_whose_hit_an_earlier_insertion_evicted_is_not_admitted() {
    let mut parallel = full_cache();
    let frozen = parallel
        .frozen()
        .expect("a cache that is not a fork freezes");
    let mut fork = BlendSurfaceFrameCache::fork(&frozen);
    assert_eq!(
        fork.get(&surface("filled-0"), 0.0, false),
        Some((frame(0.0), 3))
    );
    assert!(parallel.admits(&fork));

    parallel.remember(&surface("newest"), 0.0, false, frame(0.5), 3);
    assert!(parallel.get(&surface("filled-0"), 0.0, false).is_none());
    assert!(!parallel.admits(&fork));
}

#[test]
fn a_fork_that_evicts_with_its_own_insertions_reads_and_absorbs_as_in_order() {
    let mut serial = full_cache();
    let mut parallel = full_cache();
    let frozen = parallel
        .frozen()
        .expect("a cache that is not a fork freezes");
    let mut fork = BlendSurfaceFrameCache::fork(&frozen);

    // An earlier item rewrites an entry, which keeps its place.
    for cache in [&mut serial, &mut parallel] {
        cache.remember(&surface("filled-1"), 0.0, false, frame(-1.0), 2);
    }
    let steps = |cache: &mut BlendSurfaceFrameCache| {
        cache.remember(&surface("new"), 0.0, false, frame(0.5), 3);
        [
            cache.get(&surface("filled-0"), 0.0, false),
            cache.get(&surface("filled-2"), 0.0, false),
            cache.get(&surface("new"), 0.0, false),
        ]
    };
    let in_order = steps(&mut serial);
    assert_eq!(steps(&mut fork), in_order);
    assert!(in_order[0].is_none());

    assert!(parallel.admits(&fork));
    parallel.absorb(fork);
    for name in ["filled-0", "filled-1", "filled-2", "new"] {
        assert_eq!(
            parallel.get(&surface(name), 0.0, false),
            serial.get(&surface(name), 0.0, false),
            "{name}"
        );
    }
}

#[test]
fn a_fork_whose_unsettled_rail_order_an_earlier_item_settled_is_not_admitted() {
    let mut parallel = BlendSurfaceFrameCache::default();
    let frozen = parallel
        .frozen()
        .expect("a cache that is not a fork freezes");
    let mut fork = BlendSurfaceFrameCache::fork(&frozen);
    assert!(fork.settled_section_start(&surface("blend")).is_none());
    fork.settle_section_start(&surface("blend"), SettledRailOrder::Read(1));
    assert!(parallel.admits(&fork));

    parallel.settle_section_start(&surface("blend"), SettledRailOrder::Read(1));
    assert!(!parallel.admits(&fork));
}
