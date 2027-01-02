// SPDX-License-Identifier: Apache-2.0
//! Regions over which the step has nothing to do.

use super::{
    block, body, cells, lines, names, regions_by, unread, AsmHistoricalTopology, Block,
    SketchProfileRegion, Undecided, UNREAD,
};
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::profile_select::ring_names::RingNames;
use crate::design::sketches::SketchEntity;
use crate::test_support::extrusion::travel;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use std::collections::BTreeSet;

fn is_one_of(entity: &SketchEntity, curves: &[&str]) -> bool {
    let id = entity.id().as_str();
    curves.contains(&&id[id.rfind('#').unwrap() + 1..])
}

fn ring_names(entities: &[SketchEntity], named: &[&str], omitted: &[&str]) -> RingNames {
    RingNames::new(
        entities
            .iter()
            .filter(|entity| is_one_of(entity, named))
            .map(|entity| (entity.id().clone(), entity.geometry.clone()))
            .collect(),
        entities
            .iter()
            .filter(|entity| is_one_of(entity, omitted))
            .map(|entity| entity.id().clone())
            .collect(),
    )
}

type Shown = Option<(Vec<BTreeSet<String>>, usize)>;

/// The regions of a Cut through all, with the names of its rings.
fn cut(before: &[Block], after: &[Block], names_of: Option<(&[&str], &[&str])>) -> Shown {
    cut_between(&cells(), [body(before), body(after)], names_of)
}

pub(super) fn cut_between(
    entities: &[SketchEntity],
    states: [AsmHistoricalTopology; 2],
    names_of: Option<(&[&str], &[&str])>,
) -> Shown {
    cut_by(entities, states, names_of, Undecided::Refused)
}

fn cut_by(
    entities: &[SketchEntity],
    states: [AsmHistoricalTopology; 2],
    names_of: Option<(&[&str], &[&str])>,
    undecided: Undecided,
) -> Shown {
    let rings = names_of.map(|(named, omitted)| ring_names(entities, named, omitted));
    let through = travel(
        DesignExtrudeOperation::Cut,
        TravelSides::One(TravelEnd::ThroughAll),
    );
    let states = states.map(|topology| (topology, Vec::new()));
    let (regions, ruled_out) = regions_by(
        entities,
        states.into(),
        &through,
        (rings.as_ref(), undecided),
    )?;
    let curves = regions
        .iter()
        .map(|region| {
            let SketchProfileRegion::Trimmed { outer_boundary, .. } = region else {
                panic!("trimmed region");
            };
            names(outer_boundary.as_slice())
        })
        .collect();
    Some((curves, ruled_out))
}

fn cell(curves: [&str; 4]) -> BTreeSet<String> {
    curves.map(str::to_owned).into()
}

/// The Cut takes the middle cell. The first cell lies over air, and the last
/// one keeps its material.
fn beside_air(names_of: Option<(&[&str], &[&str])>) -> Shown {
    cut(
        &[block(10, [1.0, 3.0], -1.0, 2.0)],
        &[block(11, [2.0, 3.0], -1.0, 2.0)],
        names_of,
    )
}

const MIDDLE: [&str; 4] = ["bottom", "first", "second", "top"];

#[test]
fn an_omitted_side_rules_out_a_region_over_air() {
    assert_eq!(
        beside_air(Some((&MIDDLE, &["left"]))),
        Some((vec![cell(MIDDLE)], 1))
    );
}

/// The Cut takes a narrow strip over the first cell too. No edge of the cell has
/// its middle there.
#[test]
fn a_region_with_a_change_over_a_narrow_part_is_picked() {
    let last = block(12, [2.0, 3.0], -1.0, 2.0);
    let before = [
        block(10, [0.2, 0.3], -1.0, 2.0),
        block(11, [1.0, 2.0], -1.0, 2.0),
        last,
    ];
    let first = cell(["bottom", "first", "left", "top"]);
    for names_of in [None, Some((&MIDDLE[..], &["left"][..]))] {
        assert_eq!(
            cut(&before, &[last], names_of),
            Some((vec![first.clone(), cell(MIDDLE)], 0))
        );
    }
}

#[test]
fn a_region_over_air_stays_open_without_an_omitted_side() {
    assert_eq!(beside_air(None), None);
    assert_eq!(beside_air(Some((&MIDDLE, &[]))), None);
    assert_eq!(beside_air(Some((&MIDDLE, &["right"]))), None);
}

#[test]
fn a_side_along_a_named_curve_rules_out_no_region() {
    let named = ["bottom", "first", "second", "top", "left"];
    assert_eq!(beside_air(Some((&named, &["left"]))), None);
}

/// The named line bounds the picked cell too, so its name says nothing about
/// the first cell.
#[test]
fn a_side_along_a_named_side_of_the_picked_region_rules_out_no_region() {
    assert_eq!(beside_air(Some((&MIDDLE, &["bottom"]))), None);
}

#[test]
fn a_side_towards_a_picked_region_rules_out_no_region() {
    let named = ["bottom", "second", "top"];
    assert_eq!(beside_air(Some((&named, &["first"]))), None);
}

#[test]
fn a_region_is_ruled_out_after_the_region_across_its_side() {
    let before = [block(10, [2.0, 3.0], -1.0, 2.0)];
    let last = ["bottom", "right", "second", "top"];
    let shown = |omitted: &[&str]| cut(&before, &[], Some((&last, omitted)));
    assert_eq!(shown(&["left", "first"]), Some((vec![cell(last)], 2)));
    assert_eq!(shown(&["first"]), None);
    assert_eq!(shown(&["left"]), None);
}

#[test]
fn a_region_partly_over_air_needs_no_names() {
    let before = [block(10, [0.4, 3.0], -1.0, 2.0)];
    let after = [
        block(11, [0.4, 1.0], -1.0, 2.0),
        block(12, [2.0, 3.0], -1.0, 2.0),
    ];
    assert_eq!(
        cut(&before, &after, Some((&MIDDLE, &["left"]))),
        Some((vec![cell(MIDDLE)], 0))
    );
    let after = [block(12, [2.0, 3.0], -1.0, 2.0)];
    assert_eq!(
        cut(&before, &after, Some((&MIDDLE, &["left"]))),
        Some((
            vec![cell(["bottom", "first", "left", "top"]), cell(MIDDLE)],
            0
        ))
    );
}

/// Nothing changes over the first cell. An unread face that the Cut leaves can
/// bound material there, and one that the Cut takes can bound a change.
#[test]
fn an_omitted_side_rules_out_a_region_under_an_unread_face_that_the_cut_leaves() {
    let middle = block(12, [1.0, 2.0], -1.0, 2.0);
    let last = block(13, [2.0, 3.0], -1.0, 2.0);
    for (face, expected) in [(UNREAD, Some((vec![cell(MIDDLE)], 1))), (12_003, None)] {
        let states = [unread(&[middle, last], face), unread(&[last], face)];
        let shown = cut_between(&cells(), states, Some((&MIDDLE, &["left"])));
        assert_eq!(shown, expected, "{face}");
    }
}

/// The Sketch holds a separate part of three cells. The Cut takes the first
/// cell, and the region around the part lies over air. The line between the
/// two other cells is no side of that region.
#[test]
fn a_line_inside_a_separate_part_rules_out_no_region_around_it() {
    let entities = lines(&[
        ("bottom", (0.0, -2.0), (7.0, -2.0)),
        ("right", (7.0, -2.0), (7.0, 3.0)),
        ("top", (7.0, 3.0), (0.0, 3.0)),
        ("left", (0.0, 3.0), (0.0, -2.0)),
        ("inner-bottom", (2.0, 0.0), (5.0, 0.0)),
        ("inner-right", (5.0, 0.0), (5.0, 1.0)),
        ("inner-top", (5.0, 1.0), (2.0, 1.0)),
        ("inner-left", (2.0, 1.0), (2.0, 0.0)),
        ("first", (3.0, 0.0), (3.0, 1.0)),
        ("second", (4.0, 0.0), (4.0, 1.0)),
    ]);
    let picked = ["first", "inner-bottom", "inner-left", "inner-top"];
    let shown = |omitted: &[&str]| {
        let states = [[2.0, 5.0], [3.0, 5.0]]
            .iter()
            .zip(10..)
            .map(|(x, slot)| body(&[block(slot, *x, -1.0, 2.0)]))
            .collect::<Vec<_>>();
        let states = <[_; 2]>::try_from(states).unwrap();
        cut_between(&entities, states, Some((&picked, omitted)))
    };
    assert_eq!(shown(&["second"]), None);
    assert_eq!(shown(&["left"]), Some((vec![cell(picked)], 1)));
}

/// Two separate squares. The Cut takes the first one, and the second one lies
/// over air. A ring that names one side of it can have picked a part of it that
/// a lost curve bounded.
#[test]
fn a_region_with_a_named_side_of_its_own_is_not_ruled_out() {
    let entities = lines(&[
        ("bottom", (0.0, 0.0), (1.0, 0.0)),
        ("right", (1.0, 0.0), (1.0, 1.0)),
        ("top", (1.0, 1.0), (0.0, 1.0)),
        ("left", (0.0, 1.0), (0.0, 0.0)),
        ("other-bottom", (3.0, 2.0), (4.0, 2.0)),
        ("other-right", (4.0, 2.0), (4.0, 3.0)),
        ("other-top", (4.0, 3.0), (3.0, 3.0)),
        ("other-left", (3.0, 3.0), (3.0, 2.0)),
    ]);
    let first = ["bottom", "left", "right", "top"];
    let shown = |named: &[&str]| {
        let states = [body(&[block(10, [0.0, 1.0], -1.0, 2.0)]), body(&[])];
        cut_between(&entities, states, Some((named, &["other-right"])))
    };
    assert_eq!(shown(&first), Some((vec![cell(first)], 1)));
    let named = ["bottom", "left", "right", "top", "other-bottom"];
    assert_eq!(shown(&named), None);
}

/// The first cell lies over air and no omitted curve is on its side.
#[test]
fn a_region_that_no_ring_decides_is_assumed_to_be_out_of_the_profile() {
    let shown = |named: &[&str]| {
        let states = [
            body(&[block(10, [1.0, 3.0], -1.0, 2.0)]),
            body(&[block(11, [2.0, 3.0], -1.0, 2.0)]),
        ];
        cut_by(&cells(), states, Some((named, &[])), Undecided::Assumed)
    };
    assert_eq!(shown(&MIDDLE), Some((vec![cell(MIDDLE)], 1)));
    // A lost curve can have bounded a picked part of the first cell.
    assert_eq!(shown(&["bottom", "first", "left", "second", "top"]), None);
}
