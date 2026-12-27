// SPDX-License-Identifier: Apache-2.0
//! Regions without work for the step that a stored hole ring bounds.

use super::{body, lines, names, shown_in_component, Block};
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::profile_select::ring_names::RingNames;
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::test_support::extrusion::travel;
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::design::ids::SketchEntityId;
use std::collections::BTreeSet;

const OUTER: [&str; 4] = ["bottom", "left", "right", "top"];
const INNER: [&str; 4] = ["inner-bottom", "inner-left", "inner-right", "inner-top"];

/// The hole of a Cut through a frame around a square of air, when the stored
/// hole ring holds `ring`, each curve with the length of its parameter range.
/// Also how many regions the omitted curves rule out, and whether names decide
/// a region.
fn hole_of_frame(ring: &[(&str, f64)]) -> Option<(Vec<BTreeSet<String>>, usize, bool)> {
    let entities = lines(&[
        ("bottom", (0.0, 0.0), (7.0, 0.0)),
        ("right", (7.0, 0.0), (7.0, 4.0)),
        ("top", (7.0, 4.0), (0.0, 4.0)),
        ("left", (0.0, 4.0), (0.0, 0.0)),
        ("inner-bottom", (2.0, 1.0), (4.0, 1.0)),
        ("inner-right", (4.0, 1.0), (4.0, 3.0)),
        ("inner-top", (4.0, 3.0), (2.0, 3.0)),
        ("inner-left", (2.0, 3.0), (2.0, 1.0)),
    ]);
    let id = |name: &str| SketchEntityId::mint(format!("synthetic:test:curve#{name}")).unwrap();
    let named = entities
        .iter()
        .map(|entity| (entity.id().clone(), entity.geometry.segment().unwrap()))
        .collect();
    let holes = vec![ring
        .iter()
        .map(|(name, range)| (id(name), *range))
        .collect()];
    let rings = RingNames::new(named, FastSet::default()).with_holes(holes);
    let block = |slot, x, y| Block {
        slot,
        x,
        y,
        bottom: -1.0,
        tops: [2.0, 2.0],
    };
    let around = [
        block(11, [0.0, 2.0], [0.0, 4.0]),
        block(12, [4.0, 7.0], [0.0, 4.0]),
        block(13, [2.0, 4.0], [0.0, 1.0]),
        block(14, [2.0, 4.0], [3.0, 4.0]),
    ];
    let through = travel(
        DesignExtrudeOperation::Cut,
        TravelSides::One(TravelEnd::ThroughAll),
    );
    let states = [&around[..], &[]].map(|blocks| (body(blocks), Vec::new()));
    let shown = shown_in_component(&entities, states, &through, Some(&rings), None)?;
    let (ruled_out, uses_names) = (shown.ruled_out, shown.uses_names());
    let PlanarProfileRef::SketchRegions { regions, .. } = shown.profile else {
        panic!("sketch regions");
    };
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("one trimmed region: {regions:?}");
    };
    assert_eq!(names(outer_boundary.as_slice()), named_set(OUTER));
    let holes = hole_boundaries.iter().map(|hole| names(hole.as_slice()));
    Some((holes.collect(), ruled_out, uses_names))
}

fn named_set(names: [&str; 4]) -> BTreeSet<String> {
    names.map(str::to_owned).into()
}

#[test]
fn a_region_that_a_stored_hole_ring_bounds_is_not_picked() {
    let whole = INNER.map(|name| (name, 1.0));
    assert_eq!(
        hole_of_frame(&whole),
        Some((vec![named_set(INNER)], 0, true))
    );
    assert_eq!(hole_of_frame(&whole[1..]), None);
    let mut longer = whole;
    longer[2].1 = 2.0;
    assert_eq!(hole_of_frame(&longer), None);
    let mut further = whole.to_vec();
    further.push(("top", 1.0));
    assert_eq!(hole_of_frame(&further), None);
    assert_eq!(hole_of_frame(&[]), None);
}
