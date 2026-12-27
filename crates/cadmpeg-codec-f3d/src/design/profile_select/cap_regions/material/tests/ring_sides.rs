// SPDX-License-Identifier: Apache-2.0
//! Regions without work for the step around which the stored rings run.

use super::{block, body, cells, names, regions_with_names, SketchProfileRegion};
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::profile_select::ring_names::RingNames;
use crate::test_support::extrusion::travel;
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::design::ids::SketchEntityId;
use std::collections::BTreeSet;

const FIRST: [&str; 4] = ["bottom", "first", "left", "top"];
const MIDDLE: [&str; 4] = ["bottom", "first", "second", "top"];

/// The regions of a Cut that takes the middle cell, while the first one lies
/// over air and the last one keeps its material. `shares` holds how much of a
/// curve the rings name with the picked area on its left and on its right.
fn cut(shares: &[(&str, [f64; 2])]) -> Option<BTreeSet<BTreeSet<String>>> {
    let entities = cells();
    let named = entities
        .iter()
        .map(|entity| (entity.id().clone(), entity.geometry.segment().unwrap()))
        .collect();
    let shares = shares.iter().map(|(name, shares)| {
        let id = SketchEntityId::mint(format!("synthetic:test:curve#{name}")).unwrap();
        (id, *shares)
    });
    let rings = RingNames::new(named, FastSet::default()).with_shares(shares.collect());
    let states = [
        body(&[block(10, [1.0, 3.0], -1.0, 2.0)]),
        body(&[block(11, [2.0, 3.0], -1.0, 2.0)]),
    ];
    let through = travel(
        DesignExtrudeOperation::Cut,
        TravelSides::One(TravelEnd::ThroughAll),
    );
    let states = states.map(|topology| (topology, Vec::new()));
    let (regions, _) = regions_with_names(&entities, states, &through, Some(&rings))?;
    let curves = regions.iter().map(|region| {
        let SketchProfileRegion::Trimmed { outer_boundary, .. } = region else {
            panic!("trimmed region");
        };
        names(outer_boundary.as_slice())
    });
    Some(curves.collect())
}

/// The curves run counterclockwise around the three cells, and the lines
/// between the cells run upwards.
#[test]
fn a_region_over_air_is_picked_when_the_rings_name_most_of_its_sides() {
    let both = [FIRST, MIDDLE].map(|cell| BTreeSet::from(cell.map(str::to_owned)));
    let left = [1.0, 0.0];
    let outer = ["bottom", "left", "top"].map(|name| (name, left));
    let with = |further: (&'static str, [f64; 2])| [&outer[..], &[further]].concat();
    assert_eq!(cut(&outer), Some(both.clone().into()));
    assert_eq!(cut(&with(("first", left))), Some(both.clone().into()));
    let half = [("bottom", [0.5, 0.0]), ("left", left), ("top", [0.5, 0.0])];
    assert_eq!(cut(&half), None);
    let half = [&half[..], &[("first", [0.0, 1.0])]].concat();
    assert_eq!(cut(&half), None);
    let half = [&half[..3], &[("first", [0.5, 0.0])]].concat();
    assert_eq!(cut(&half), Some(both.into()));
    let right = outer.map(|(name, _)| (name, [0.0, 1.0]));
    assert_eq!(cut(&right), None);
    assert_eq!(cut(&[]), None);
}
