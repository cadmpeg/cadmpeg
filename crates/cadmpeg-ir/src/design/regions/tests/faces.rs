// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeSet;
use std::f64::consts::{PI, TAU};

use cadmpeg_core::nonblank_literal;

use super::{
    arc, arrange, circle, construction, entity, entity_id, line, point, sketch, square_and_cut,
    unread_segment,
};
use crate::design::evaluation::EvaluationStatus;
use crate::design::ids::{FeatureId, SketchId};
use crate::design::names::{NativeName, NativeNameValue};
use crate::design::ops::sketch::{
    Planar, PlanarCurve, Sketch, SketchEntity, SketchLoop, SketchPlane, SketchSolve,
};
use crate::design::options::{LoopNesting, ProfileRef};
use crate::design::regions::faces::LOOPS_MEET;
use crate::design::regions::{Arrangement, Face, FaceUse, Projected, UNREAD_CURVE};
use crate::design::selection::{
    Anchor, BoundaryUse, Fragment, Members, NativeOwner, PickDomain, PickTarget, Picked, Picks,
    SketchRegion,
};
use crate::geometry::pcurve::PcurveNurbs;
use crate::scalar::FiniteReal;
use crate::units::UnitVector2;

fn key(entity: &crate::design::ids::SketchEntityId) -> &str {
    entity.as_str().rsplit('#').next().expect("key")
}

/// A use as `key`, `-key` against the entity, and `key i/n` for a piece.
fn usage(usage: &FaceUse) -> String {
    let sign = if usage.reversed { "-" } else { "" };
    let piece = usage.fragment.map_or(String::new(), |piece| {
        format!(" {}/{}", piece.index, piece.count)
    });
    format!("{sign}{}{piece}", key(&usage.entity))
}

/// A ring from its first use in alphabetical order.
fn ring(ring: &[FaceUse]) -> Vec<String> {
    let mut uses = ring.iter().map(usage).collect::<Vec<_>>();
    let first = (0..uses.len())
        .min_by(|left, right| uses[*left].cmp(&uses[*right]))
        .expect("a ring");
    uses.rotate_left(first);
    uses
}

/// The outer ring and the holes of a face.
type Shape = (Vec<String>, Vec<Vec<String>>);

/// The shape of each face.
fn shapes(arrangement: &Arrangement) -> Vec<Shape> {
    let mut found = arrangement
        .faces()
        .expect("faces")
        .faces()
        .iter()
        .map(shape)
        .collect::<Vec<_>>();
    found.sort();
    found
}

fn shape(face: &Face) -> Shape {
    let mut holes = face.holes.iter().map(|hole| ring(hole)).collect::<Vec<_>>();
    holes.sort();
    (ring(&face.outer), holes)
}

fn row(outer: &[&str], holes: &[&[&str]]) -> Shape {
    let strings = |row: &[&str]| row.iter().map(|text| (*text).to_owned()).collect();
    (
        strings(outer),
        holes.iter().map(|hole| strings(hole)).collect(),
    )
}

fn pick(target: PickTarget) -> Picked {
    Picked {
        target,
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

fn profile(targets: Vec<PickTarget>) -> ProfileRef {
    ProfileRef {
        at: Anchor::Input,
        picks: Picks::Named(
            Members::new(targets.into_iter().map(pick).collect()).expect("distinct picks"),
        ),
        native: None,
    }
}

fn entities(keys: &[&str]) -> ProfileRef {
    profile(
        keys.iter()
            .map(|key| PickTarget::SketchEntity(entity_id(key)))
            .collect(),
    )
}

fn whole() -> ProfileRef {
    profile(vec![PickTarget::Sketch(sketch())])
}

type Use<'a> = (&'a str, Option<(u32, u32)>);

fn region(outer: &[Use<'_>], holes: &[&[Use<'_>]]) -> PickTarget {
    let ring = |ring: &[Use<'_>]| {
        ring.iter()
            .map(|(key, piece)| BoundaryUse {
                fragment: piece.map(|(index, count)| Fragment::of(index, count)),
                ..BoundaryUse::whole(entity_id(key))
            })
            .collect::<Vec<_>>()
    };
    PickTarget::SketchRegion {
        sketch: sketch(),
        region: SketchRegion {
            outer: ring(outer),
            holes: holes.iter().map(|hole| ring(hole)).collect(),
        },
    }
}

#[test]
fn a_profile_lies_on_the_one_sketch_of_all_its_picks() {
    let drawn = rectangle("a", (0.0, 0.0), (2.0, 1.0));
    let other = SketchId::mint("test:design:sketch#other").expect("identity");
    let mut elsewhere = line("b", (0.0, 0.0), (1.0, 0.0));
    elsewhere.sketch = other.clone();
    let drawn = [drawn, vec![elsewhere]].concat();
    let ring: [Use<'_>; 4] = [("as", None), ("ae", None), ("an", None), ("aw", None)];
    let stored = PickTarget::SketchLoopRegion {
        sketch: sketch(),
        outer: 0,
        holes: Vec::new(),
    };

    for on_one in [
        whole(),
        entities(&["as", "an"]),
        profile(vec![region(&ring, &[]), stored.clone()]),
        profile(vec![PickTarget::SketchEntity(entity_id("as")), stored]),
    ] {
        assert_eq!(on_one.sketch(&drawn), Some(&sketch()));
    }
    assert_eq!(entities(&["b"]).sketch(&drawn), Some(&other));
    for on_none in [
        entities(&["as", "b"]),
        entities(&["as", "absent"]),
        profile(vec![
            PickTarget::Sketch(sketch()),
            PickTarget::Sketch(other),
        ]),
        profile(vec![PickTarget::Sketch(sketch()), PickTarget::Component]),
        profile(Vec::new()),
    ] {
        assert_eq!(on_none.sketch(&drawn), None);
    }
}

/// The faces of each taken region.
fn taken(arrangement: &Arrangement, profile: &ProfileRef) -> Projected<Vec<Vec<Shape>>> {
    let faces = arrangement.faces()?.faces();
    let mut regions = arrangement
        .taken(profile)?
        .into_iter()
        .map(|region| {
            let mut region = region
                .into_iter()
                .map(|face| shape(&faces[face]))
                .collect::<Vec<_>>();
            region.sort();
            region
        })
        .collect::<Vec<_>>();
    regions.sort();
    Ok(regions)
}

/// A rectangle from `low` to `high`, counterclockwise, with the keys `s`,
/// `e`, `n` and `w` after `name`.
fn rectangle(name: &str, low: (f64, f64), high: (f64, f64)) -> Vec<SketchEntity<Planar>> {
    let corners = [low, (high.0, low.1), high, (low.0, high.1)];
    ["s", "e", "n", "w"]
        .into_iter()
        .enumerate()
        .map(|(at, side)| {
            line(
                &format!("{name}{side}"),
                corners[at],
                corners[(at + 1) % corners.len()],
            )
        })
        .collect()
}

#[test]
fn a_line_across_a_rectangle_bounds_two_faces() {
    let arrangement = arrange(&square_and_cut());
    let left = row(&["bottom 0/2", "cut 1/3", "top 1/2", "left"], &[]);
    let right = row(&["-cut 1/3", "bottom 1/2", "right", "top 0/2"], &[]);
    // The pieces of the line above and below the rectangle bound nothing.
    assert_eq!(shapes(&arrangement), vec![right.clone(), left.clone()]);
    // Each face is a closed region of the sketch.
    assert_eq!(
        taken(&arrangement, &profile(vec![PickTarget::Sketch(sketch())])),
        Ok(vec![vec![right.clone()], vec![left.clone()]])
    );
    // A picked region is its own face.
    assert_eq!(
        taken(
            &arrangement,
            &profile(vec![region(
                &[
                    ("bottom", Some((0, 2))),
                    ("cut", Some((1, 3))),
                    ("top", Some((1, 2))),
                    ("left", None),
                ],
                &[],
            )])
        ),
        Ok(vec![vec![left.clone()]])
    );
    // The whole curves of the rectangle bound one region of both faces.
    let whole = ["bottom", "right", "top", "left"];
    assert_eq!(
        taken(
            &arrangement,
            &profile(vec![region(&whole.map(|key| (key, None)), &[])])
        ),
        Ok(vec![vec![right.clone(), left.clone()]])
    );
    assert_eq!(
        taken(&arrangement, &entities(&whole)),
        Ok(vec![vec![right, left]])
    );
}

fn definition(loops: Vec<SketchLoop>) -> Sketch {
    Sketch {
        id: sketch(),
        owner: FeatureId::mint("inventor:design:feature#synthetic").unwrap(),
        name: None,
        plane: SketchPlane::Block,
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        loops,
        native_options: crate::design::options::NativeOptions::new(),
        source_settings: crate::design::options::NativeOptions::new(),
        native_ref: None,
    }
}

#[test]
fn every_level_can_use_alternating_nesting_only_for_a_whole_single_face() {
    let definition = definition(vec![]);
    let rule = Some(LoopNesting::EveryLevel);
    let outer = circle("outer", (0.0, 0.0), 3.0);
    let disc = arrange(std::slice::from_ref(&outer));
    assert_eq!(
        disc.taken_as_alternate(&whole(), &definition, rule)
            .unwrap(),
        disc.taken(&whole()).unwrap()
    );
    assert!(disc
        .taken_as_alternate(&entities(&["outer"]), &definition, rule)
        .is_err());
    let nested = arrange(&[outer, circle("inner", (0.0, 0.0), 1.0)]);
    assert!(nested
        .taken_as_alternate(&whole(), &definition, rule)
        .is_err());
    assert_eq!(
        nested
            .taken_as_alternate(&whole(), &definition, Some(LoopNesting::Alternate))
            .unwrap(),
        nested.taken(&whole()).unwrap()
    );
}

#[test]
fn one_level_can_use_alternating_nesting_only_without_an_island() {
    let definition = definition(vec![]);
    let rule = Some(LoopNesting::OneLevel);
    let ring = |name: &str, center, radius| circle(name, center, radius);
    let plate = arrange(&[
        ring("outer", (0.0, 0.0), 5.0),
        ring("left", (-2.0, 0.0), 1.0),
        ring("right", (2.0, 0.0), 1.0),
        ring("apart", (20.0, 0.0), 1.0),
    ]);
    assert_eq!(
        plate
            .taken_as_alternate(&whole(), &definition, rule)
            .unwrap(),
        plate.taken(&whole()).unwrap()
    );
    let nested = arrange(&[
        ring("outer", (0.0, 0.0), 5.0),
        ring("hole", (0.0, 0.0), 3.0),
        ring("island", (0.0, 0.0), 1.0),
    ]);
    assert!(nested
        .taken_as_alternate(&whole(), &definition, rule)
        .is_err());
    let picked = entities(&["outer", "hole"]);
    assert_eq!(
        nested
            .taken_as_alternate(&picked, &definition, rule)
            .unwrap(),
        nested.taken(&picked).unwrap()
    );
}

#[test]
fn loop_indices_select_stored_boundaries_not_face_numbers() {
    let arrangement = arrange(&[
        circle("inner", (0.0, 0.0), 1.0),
        circle("middle", (0.0, 0.0), 2.0),
        circle("outer", (0.0, 0.0), 3.0),
    ]);
    let ring = |key| SketchLoop::Boundary(vec![BoundaryUse::whole(entity_id(key))]);
    let mut definition = definition(vec![
        SketchLoop::Unread,
        ring("inner"),
        ring("middle"),
        ring("outer"),
        SketchLoop::Boundary(vec![]),
    ]);
    let indexed = |outer, holes| {
        profile(vec![PickTarget::SketchLoopRegion {
            sketch: sketch(),
            outer,
            holes,
        }])
    };
    let selected = indexed(3, vec![1]);
    let explicit = profile(vec![region(&[("outer", None)], &[&[("inner", None)]])]);
    let expected = arrangement.taken(&explicit).unwrap();
    assert_eq!(expected[0].len(), 2);
    assert_eq!(
        arrangement.taken_in(&selected, &definition).unwrap(),
        expected
    );
    assert!(arrangement.taken(&selected).is_err());
    for invalid in [
        indexed(0, vec![]),
        indexed(3, vec![0]),
        indexed(3, vec![3]),
        indexed(3, vec![1, 1]),
        indexed(4, vec![]),
        indexed(u32::MAX, vec![]),
        indexed(1, vec![3]),
    ] {
        assert!(arrangement.taken_in(&invalid, &definition).is_err());
    }
    definition.id = SketchId::mint("inventor:design:sketch#other").unwrap();
    assert!(arrangement.taken_in(&selected, &definition).is_err());
}

#[test]
fn nested_loops_bound_regions_alternately() {
    let arrangement = arrange(&[
        circle("inner", (0.0, 0.0), 1.0),
        circle("middle", (0.0, 0.0), 2.0),
        circle("outer", (0.0, 0.0), 3.0),
    ]);
    let disc = row(&["inner"], &[]);
    let ring = row(&["middle"], &[&["-inner"]]);
    let rim = row(&["outer"], &[&["-middle"]]);
    assert_eq!(
        shapes(&arrangement),
        vec![disc.clone(), ring.clone(), rim.clone()]
    );
    assert_eq!(
        taken(&arrangement, &profile(vec![PickTarget::Sketch(sketch())])),
        Ok(vec![vec![disc.clone()], vec![rim.clone()]])
    );
    // The middle circle is no boundary of the picked loops.
    assert_eq!(
        taken(&arrangement, &entities(&["inner", "outer"])),
        Ok(vec![vec![ring.clone(), rim.clone()]])
    );
    assert_eq!(
        taken(&arrangement, &entities(&["middle"])),
        Ok(vec![vec![disc, ring.clone()]])
    );
    assert_eq!(
        taken(
            &arrangement,
            &profile(vec![region(&[("outer", None)], &[&[("inner", None)]])])
        ),
        Ok(vec![vec![ring, rim]])
    );
}

#[test]
fn a_loop_in_a_taken_region_is_a_hole_whatever_bounds_its_inside() {
    // A rectangle that holds a rectangle cut in two.
    let mut drawn = rectangle("o", (0.0, 0.0), (10.0, 10.0));
    drawn.extend(rectangle("i", (2.0, 2.0), (8.0, 8.0)));
    drawn.push(line("cut", (5.0, 2.0), (5.0, 8.0)));
    let arrangement = arrange(&drawn);
    let around = row(
        &["oe", "on", "ow", "os"],
        &[&["-ie", "-is 1/2", "-is 0/2", "-iw", "-in 1/2", "-in 0/2"]],
    );
    assert_eq!(
        taken(&arrangement, &profile(vec![PickTarget::Sketch(sketch())])),
        Ok(vec![vec![around]])
    );
}

#[test]
fn faces_side_by_side_are_one_loop_deep() {
    // Two rectangles that share the middle line.
    let mut drawn = rectangle("a", (0.0, 0.0), (5.0, 5.0));
    drawn.extend(rectangle("b", (5.0, 0.0), (10.0, 5.0)).into_iter().take(3));
    let arrangement = arrange(&drawn);
    let left = row(&["ae", "an", "aw", "as"], &[]);
    let right = row(&["-ae", "bs", "be", "bn"], &[]);
    assert_eq!(
        taken(&arrangement, &profile(vec![PickTarget::Sketch(sketch())])),
        Ok(vec![vec![right], vec![left]])
    );
}

#[test]
fn two_circles_that_cross_bound_three_faces() {
    let arrangement = arrange(&[
        circle("first", (0.0, 0.0), 10.0),
        circle("second", (10.0, 0.0), 10.0),
    ]);
    // The cuts are at pi/3 and 5 pi/3 of the first circle and 2 pi/3 and
    // 4 pi/3 of the second.
    assert_eq!(
        shapes(&arrangement),
        vec![
            row(&["-first 1/2", "second 1/2"], &[]),
            row(&["-second 0/2", "first 0/2"], &[]),
            row(&["first 1/2", "second 0/2"], &[]),
        ]
    );
}

#[test]
fn an_arc_holds_what_its_chord_leaves_out() {
    // A circle beyond the chord of a half disc, within its arc.
    let arrangement = arrange(&[
        arc("bend", (0.0, 0.0), 10.0, 0.0, PI),
        line("chord", (-10.0, 0.0), (10.0, 0.0)),
        circle("hole", (0.0, 6.0), 2.0),
        circle("apart", (0.0, 14.0), 2.0),
    ]);
    assert_eq!(
        shapes(&arrangement),
        vec![
            row(&["apart"], &[]),
            row(&["bend", "chord"], &[&["-hole"]]),
            row(&["hole"], &[]),
        ]
    );
}

#[test]
fn a_curve_with_one_face_on_both_sides_bounds_nothing() {
    // A bridge from the outer rectangle to the inner one, a spur, and a
    // line apart.
    let mut drawn = rectangle("o", (0.0, 0.0), (10.0, 10.0));
    drawn.extend(rectangle("i", (4.0, 4.0), (6.0, 6.0)));
    drawn.push(line("bridge", (0.0, 5.0), (4.0, 5.0)));
    drawn.push(line("spur", (10.0, 5.0), (8.0, 5.0)));
    drawn.push(line("apart", (20.0, 0.0), (20.0, 5.0)));
    let arrangement = arrange(&drawn);
    assert_eq!(
        shapes(&arrangement),
        vec![
            row(&["ie", "in", "iw 0/2", "iw 1/2", "is"], &[]),
            row(
                &["oe 0/2", "oe 1/2", "on", "ow 0/2", "ow 1/2", "os"],
                &[&["-ie", "-is", "-iw 1/2", "-iw 0/2", "-in"]]
            ),
        ]
    );
    let open = |name: &str| {
        let faces = arrangement.faces().expect("faces").faces();
        faces
            .iter()
            .find(|face| face.holes.is_empty() == (name == "inner"))
            .map(|face| face.open.iter().map(key).collect::<Vec<_>>())
    };
    assert_eq!(open("outer"), Some(vec!["bridge", "spur"]));
    assert_eq!(open("inner"), Some(Vec::new()));
    assert_eq!(
        taken(&arrangement, &entities(&["apart", "spur"])),
        Ok(Vec::new())
    );
    // A ring that bounds nothing is no region.
    assert!(taken(
        &arrangement,
        &profile(vec![region(&[("bridge", None)], &[])])
    )
    .is_err());
}

#[test]
fn a_construction_curve_bounds_nothing() {
    let mut drawn = square_and_cut();
    drawn[4] = construction(drawn[4].clone());
    let arrangement = arrange(&drawn);
    assert_eq!(
        shapes(&arrangement),
        vec![row(&["bottom", "right", "top", "left"], &[])]
    );
    assert!(taken(&arrangement, &entities(&["cut"])).is_err());
}

#[test]
fn a_ring_that_meets_itself_is_pinched() {
    // A circle that touches a larger one from inside.
    let arrangement = arrange(&[
        circle("large", (0.0, 0.0), 10.0),
        circle("small", (5.0, 0.0), 5.0),
    ]);
    let faces = arrangement.faces().expect("faces").faces();
    let mut found = faces
        .iter()
        .map(|face| (shape(face), face.pinched))
        .collect::<Vec<_>>();
    found.sort();
    assert_eq!(
        found,
        vec![
            (row(&["-small", "large"], &[]), true),
            (row(&["small"], &[]), false),
        ]
    );
}

#[test]
fn squares_that_touch_at_a_corner_are_not_pinched() {
    let mut drawn = rectangle("a", (0.0, 0.0), (5.0, 5.0));
    drawn.extend(rectangle("b", (5.0, 5.0), (10.0, 10.0)));
    let arrangement = arrange(&drawn);
    let faces = arrangement.faces().expect("faces").faces();
    assert_eq!(faces.len(), 2);
    assert!(faces.iter().all(|face| !face.pinched));
}

/// The whole loops of `arrangement`: the curves of each, and the loop around
/// it by its first curve.
fn whole_loops(arrangement: &Arrangement) -> Option<Vec<(Vec<String>, Option<String>)>> {
    let loops = arrangement.whole_loops()?;
    let mut found = loops
        .iter()
        .map(|held| {
            let around = held.parent.map(|parent| ring(loops[parent].uses).remove(0));
            (ring(held.uses), around)
        })
        .collect::<Vec<_>>();
    found.sort();
    Some(found)
}

#[test]
fn whole_loops_hold_each_curve_once_and_name_the_loop_around_them() {
    let mut drawn = rectangle("a", (0.0, 0.0), (20.0, 20.0));
    drawn.push(circle("in", (10.0, 10.0), 5.0));
    drawn.push(circle("inner", (10.0, 10.0), 2.0));
    drawn.push(circle("apart", (40.0, 10.0), 2.0));
    let arrangement = arrange(&drawn);
    let side = ring(
        arrangement.faces().expect("faces").faces()[0]
            .outer
            .as_slice(),
    );
    assert_eq!(side.len(), 4);
    assert_eq!(
        whole_loops(&arrangement),
        Some(vec![
            (side.clone(), None),
            (vec!["apart".to_owned()], None),
            (vec!["in".to_owned()], Some(side[0].clone())),
            (vec!["inner".to_owned()], Some("in".to_owned())),
        ])
    );
}

#[test]
fn curves_that_are_open_or_cut_or_repeated_or_touch_inside_make_no_whole_loops() {
    let square = || rectangle("a", (0.0, 0.0), (20.0, 20.0));
    let with = |more: SketchEntity<Planar>| {
        let mut drawn = square();
        drawn.push(more);
        whole_loops(&arrange(&drawn))
    };
    assert!(whole_loops(&arrange(&square())).is_some());
    assert_eq!(whole_loops(&arrange(&square()[..3])), None, "open");
    let inside = line("x", (5.0, 5.0), (6.0, 6.0));
    assert_eq!(with(inside), None, "a loose line in a loop");
    let outside = line("x", (30.0, 5.0), (31.0, 6.0));
    assert_eq!(with(outside), None, "a loose line outside all loops");
    assert_eq!(with(line("x", (-1.0, 5.0), (21.0, 5.0))), None, "cut");
    assert_eq!(with(line("x", (0.0, 0.0), (20.0, 0.0))), None, "repeated");
    assert_eq!(with(circle("x", (10.0, 5.0), 5.0)), None, "touch inside");
}

#[test]
fn loops_side_by_side_that_touch_pinch_the_outside() {
    let touching = arrange(&[circle("a", (0.0, 0.0), 3.0), circle("b", (5.0, 0.0), 2.0)]);
    assert!(touching.faces().expect("faces").pinched_outside());
    assert_eq!(whole_loops(&touching).expect("whole loops").len(), 2);
    let apart = arrange(&[circle("a", (0.0, 0.0), 3.0), circle("b", (6.0, 0.0), 2.0)]);
    assert!(!apart.faces().expect("faces").pinched_outside());
}

#[test]
fn a_piece_drawn_twice_is_one_doubled_piece() {
    // Two rectangles drawn whole on both sides of one line.
    let mut drawn = rectangle("a", (0.0, 0.0), (5.0, 5.0));
    drawn.extend(rectangle("b", (5.0, 0.0), (10.0, 5.0)));
    let arrangement = arrange(&drawn);
    assert_eq!(
        shapes(&arrangement),
        vec![
            row(&["-ae", "bs", "be", "bn"], &[]),
            row(&["ae", "an", "aw", "as"], &[]),
        ]
    );
    for face in arrangement.faces().expect("faces").faces() {
        for usage in &face.outer {
            assert_eq!(usage.doubled, key(&usage.entity) == "ae");
        }
    }
    // The second drawing names the same piece.
    assert_eq!(
        taken(&arrangement, &entities(&["bs", "be", "bn", "bw"])),
        Ok(vec![vec![row(&["-ae", "bs", "be", "bn"], &[])]])
    );
}

/// A clamped curve of degree one through its poles.
fn polyline(key: &str, poles: &[(f64, f64)]) -> SketchEntity<Planar> {
    let knots = (0..poles.len())
        .map(|at| f64::from(u32::try_from(at).expect("count")))
        .collect::<Vec<_>>();
    let clamped = [&knots[..1], &knots, &knots[knots.len() - 1..]].concat();
    entity(
        key,
        PlanarCurve::Nurbs(
            PcurveNurbs::from_lanes(
                1,
                clamped,
                poles.iter().map(|at| point(*at).get()).collect(),
                None,
                false,
            )
            .expect("curve"),
        ),
    )
}

#[test]
fn a_line_no_longer_than_the_tolerance_bounds_no_face() {
    let with = |extra: Vec<SketchEntity<Planar>>| {
        let mut drawn = square_and_cut();
        drawn.extend(extra);
        taken(&arrange(&drawn), &whole()).map(|regions| regions.len())
    };
    let dot = |key: &str, at: (f64, f64)| line(key, at, (at.0 + 5.0e-6, at.1));
    assert_eq!(with(vec![dot("apart", (20.0, 0.0))]), Ok(2));
    assert_eq!(
        with(vec![dot("one", (20.0, 0.0)), dot("two", (20.0, 0.0))]),
        Ok(2)
    );
    assert_eq!(with(vec![dot("over", (5.0, 2.0))]), Ok(2));
    // Such a line closes no loop.
    let mut drawn = rectangle("", (0.0, 0.0), (10.0, 10.0));
    assert!(arrange(&drawn).whole_loops().is_some());
    drawn.push(dot("apart", (20.0, 0.0)));
    assert_eq!(arrange(&drawn).whole_loops(), None);
    // A curve that is not read may bound a face.
    assert_eq!(
        with(vec![unread_segment("closed", (20.0, 0.0), (25.0, 5.0))]),
        Err(UNREAD_CURVE)
    );
    assert_eq!(
        with(vec![entity(
            "endless",
            PlanarCurve::InfiniteLine {
                through: point((100.0, 0.0)),
                direction: UnitVector2::new([0.0, 1.0]).expect("direction"),
            },
        )]),
        Err(UNREAD_CURVE)
    );
}

#[test]
fn a_chain_of_short_lines_closes_an_outline() {
    let with = |gap: f64, chain: u32| {
        let mut drawn = rectangle("", (0.0, 0.0), (20.0, 20.0));
        drawn.extend([
            line("low", (5.0, 5.0), (10.0, 5.0)),
            line("side", (10.0, 5.0), (10.0, 10.0)),
            line("high", (10.0, 10.0), (5.0, 10.0)),
            line("back", (5.0, 10.0), (5.0, 5.0 + gap)),
        ]);
        let step = gap / f64::from(chain.max(1));
        drawn.extend((0..chain).map(|at| {
            let [from, to] = [at, at + 1].map(|at| (5.0, 5.0 + step * f64::from(at)));
            line(&format!("short{at}"), from, to)
        }));
        taken(&arrange(&drawn), &whole())
    };
    let closed = with(0.0, 0);
    assert!(closed
        .as_ref()
        .is_ok_and(|regions| regions.iter().flatten().any(|face| !face.1.is_empty())));
    assert_eq!(with(5.4e-5, 6), closed);
    // Without the chain the inner outline is open.
    assert_ne!(with(5.4e-5, 0), closed);
}

#[test]
fn splines_bound_faces_as_lines_do() {
    let with = |extra: Vec<SketchEntity<Planar>>| {
        let mut drawn = square_and_cut();
        drawn.extend(extra);
        taken(&arrange(&drawn), &whole()).map(|regions| regions.len())
    };
    let open = |key: &str| polyline(key, &[(20.0, 0.0), (25.0, 5.0)]);
    assert_eq!(with(vec![open("apart")]), Ok(2));
    // Two along each other are one edge.
    assert_eq!(with(vec![open("one"), open("two")]), Ok(2));
    assert_eq!(
        with(vec![polyline(
            "closed",
            &[(20.0, 0.0), (25.0, 5.0), (20.0, 5.0), (20.0, 0.0)]
        )]),
        Ok(3)
    );
    // From inside the left half it leaves through the right side.
    assert_eq!(
        with(vec![polyline("over", &[(1.0, 1.0), (20.0, 5.0)])]),
        Ok(3)
    );
}

#[test]
fn a_bent_spline_divides_a_square_into_its_two_faces() {
    // From side to side of the square, lowest at (5, 2.5).
    let bend = entity(
        "bend",
        PlanarCurve::Nurbs(
            PcurveNurbs::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                [(0.0, 5.0), (5.0, 0.0), (10.0, 5.0)]
                    .map(|at| point(at).get())
                    .to_vec(),
                None,
                false,
            )
            .expect("curve"),
        ),
    );
    let mut drawn = rectangle("", (0.0, 0.0), (10.0, 10.0));
    drawn.push(bend);
    // Above the curve and below the line v = 5.
    drawn.push(circle("hole", (5.0, 4.0), 0.5));
    let arrangement = arrange(&drawn);
    assert_eq!(
        shapes(&arrangement),
        vec![
            row(&["-bend", "w 1/2", "s", "e 0/2"], &[]),
            row(&["bend", "e 1/2", "n", "w 0/2"], &[&["-hole"]]),
            row(&["hole"], &[]),
        ]
    );
}

#[test]
fn a_profile_that_is_no_list_of_whole_picks_of_the_sketch_takes_nothing() {
    let arrangement = arrange(&square_and_cut());
    let other = SketchId::mint("inventor:design:sketch#other").expect("sketch");
    for target in [
        PickTarget::Sketch(other),
        PickTarget::SketchEntity(entity_id("absent")),
    ] {
        assert!(arrangement.taken(&profile(vec![target])).is_err());
    }
    let mut native = pick(PickTarget::Native {
        within: Some(NativeOwner::Sketch(sketch())),
    });
    native.native = Some(NativeName {
        codec: crate::codec_id!("inventor"),
        value: NativeNameValue::Text(nonblank_literal!("region")),
    });
    let mut part = pick(PickTarget::SketchEntity(entity_id("left")));
    part.domain = Some(PickDomain::EdgeInterval {
        start: FiniteReal::new(0.0).expect("start"),
        end: FiniteReal::new(0.5).expect("end"),
    });
    for pick in [native, part] {
        let mut profile = profile(Vec::new());
        profile.picks = Picks::Named(Members::new(vec![pick]).expect("picks"));
        assert!(arrangement.taken(&profile).is_err());
    }
    let mut unread = profile(Vec::new());
    unread.picks = Picks::Unread;
    assert!(arrangement.taken(&unread).is_err());
    // A fragment of another count names no piece.
    assert!(arrangement
        .taken(&profile(vec![region(&[("bottom", Some((0, 3)))], &[])]))
        .is_err());
}

#[test]
fn two_uses_of_one_piece_in_a_ring_cancel() {
    // A square of side 10 and a square of side 4 in its upper left corner,
    // drawn over the sides of the first.
    let mut drawn = rectangle("a", (0.0, 0.0), (10.0, 10.0));
    drawn.extend(rectangle("b", (0.0, 6.0), (4.0, 10.0)));
    let arrangement = arrange(&drawn);
    let whole = ["as", "ae", "an", "aw", "bs", "be", "bn", "bw"].map(|key| (key, None));
    // The overlaps cancel and leave the first square without its corner:
    // round it, up the right side, along the top to the corner square, down
    // and left about it, and down the left side.
    assert_eq!(
        taken(&arrangement, &profile(vec![region(&whole, &[])])),
        Ok(vec![vec![row(
            &["-be", "-bs", "aw 1/2", "as", "ae", "an 0/2"],
            &[]
        )]])
    );
}

#[test]
fn a_hole_outside_its_region_is_refused() {
    let arrangement = arrange(&[
        circle("disc", (0.0, 0.0), 5.0),
        circle("apart", (20.0, 0.0), 5.0),
    ]);
    assert!(arrangement
        .taken(&profile(vec![region(
            &[("disc", None)],
            &[&[("apart", None)]]
        )]))
        .is_err());
    assert_eq!(
        arrangement.taken(&profile(vec![region(&[("disc", None)], &[])])),
        Ok(vec![BTreeSet::from([0])])
    );
}

#[test]
fn a_sketch_of_too_many_pieces_has_no_faces() {
    // 64 lines across 64 lines make 64 * 65 pieces in each direction.
    let mut drawn = Vec::new();
    for at in 0..64 {
        let along = f64::from(at) + 1.0;
        drawn.push(line(&format!("u{at}"), (0.0, along), (65.0, along)));
        drawn.push(line(&format!("v{at}"), (along, 0.0), (along, 65.0)));
    }
    let arrangement = Arrangement::new(&drawn, &sketch()).expect("arrangement");
    assert!(arrangement.faces().is_err());
}

#[test]
fn a_circle_cut_once_stays_whole() {
    let arrangement = arrange(&[
        circle("round", (0.0, 0.0), 10.0),
        line("spoke", (0.0, 0.0), (10.0, 0.0)),
    ]);
    assert_eq!(shapes(&arrangement), vec![row(&["round"], &[])]);
    assert_eq!(
        arrangement.cover(0, [0.0, TAU]).map(|pieces| pieces.len()),
        Ok(1)
    );
}

#[test]
fn an_unread_curve_leaves_the_picked_regions_of_whole_curves() {
    let square = ["s", "e", "n", "w"];
    let face = row(&["e", "n", "w", "s"], &[]);
    let picked = [
        profile(vec![region(&square.map(|key| (key, None)), &[])]),
        entities(&square),
    ];
    // Beside the square, inside it, across its side, and at no known place.
    for unread in [
        unread_segment("unread", (50.0, 5.0), (53.0, 7.0)),
        unread_segment("unread", (5.0, 5.0), (8.0, 7.0)),
        unread_segment("unread", (10.0, 5.0), (13.0, 7.0)),
        entity(
            "unread",
            PlanarCurve::InfiniteLine {
                through: point((100.0, 0.0)),
                direction: UnitVector2::new([0.0, 1.0]).expect("direction"),
            },
        ),
    ] {
        let mut drawn = rectangle("", (0.0, 0.0), (10.0, 10.0));
        drawn.push(unread);
        let arrangement = arrange(&drawn);
        for profile in &picked {
            assert_eq!(taken(&arrangement, profile), Ok(vec![vec![face.clone()]]));
        }
        assert_eq!(taken(&arrangement, &whole()), Err(UNREAD_CURVE));
        assert_eq!(
            taken(&arrangement, &entities(&["unread"])),
            Err(UNREAD_CURVE)
        );
    }
}

/// The curve v = u * u / 10 from u = -50 to u = 50, `apart` too low at its
/// start and too high at its end, and by u * u * u between them.
fn bend(key: &str, apart: f64) -> SketchEntity<Planar> {
    let poles = [
        (-50.0, 250.0 - apart),
        (-50.0 / 3.0, -250.0 / 3.0 + apart),
        (50.0 / 3.0, -250.0 / 3.0 - apart),
        (50.0, 250.0 + apart),
    ];
    entity(
        key,
        PlanarCurve::Nurbs(
            PcurveNurbs::from_lanes(
                3,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                poles.map(|at| point(at).get()).to_vec(),
                None,
                false,
            )
            .expect("curve"),
        ),
    )
}

#[test]
fn a_curve_with_a_crossing_that_is_not_found_is_picked_in_no_way() {
    let square = ["s", "e", "n", "w"];
    let mut drawn = rectangle("", (100.0, 0.0), (110.0, 10.0));
    drawn.extend([
        bend("bend", 0.0),
        line("lid", (50.0, 250.0), (-50.0, 250.0)),
    ]);
    let cap = [("bend", None), ("lid", None)];
    let picks = [
        entities(&["bend", "lid"]),
        profile(vec![region(&cap, &[])]),
        whole(),
    ];
    let found = arrange(&drawn);
    for pick in &picks {
        assert!(taken(&found, pick).is_ok_and(|regions| !regions.is_empty()));
    }
    assert!(found.whole_loops().is_some());
    // The other curve runs within the tolerance for the 20 mm about u = 0.
    drawn.push(bend("beside", 1.0e-3));
    let lost = arrange(&drawn);
    for pick in &picks {
        assert_eq!(taken(&lost, pick), Err(UNREAD_CURVE));
    }
    assert_eq!(lost.borders(&entity_id("bend")), Err(UNREAD_CURVE));
    assert_eq!(lost.whole_loops(), None);
    assert_eq!(
        taken(&lost, &entities(&square)),
        Ok(vec![vec![row(&["e", "n", "w", "s"], &[])]])
    );
}

#[test]
fn an_unread_curve_refuses_the_pieces_it_may_cut() {
    let left = [
        ("bottom", Some((0, 2))),
        ("cut", Some((1, 3))),
        ("top", Some((1, 2))),
        ("left", None),
    ];
    let with = |origin: (f64, f64)| {
        let mut drawn = square_and_cut();
        drawn.push(unread_segment(
            "unread",
            origin,
            (origin.0 + 0.5, origin.1 + 0.25),
        ));
        taken(&arrange(&drawn), &profile(vec![region(&left, &[])])).map(|regions| regions.len())
    };
    assert_eq!(with((50.0, 5.0)), Ok(1));
    assert_eq!(with((1.0, 0.0)), Err(UNREAD_CURVE));
}

#[test]
fn a_circle_cut_at_one_point_holds_its_hole() {
    let disc = row(&["outer"], &[&["-hole"]]);
    let check = |center: (f64, f64), stray: SketchEntity<Planar>| {
        let drawn = [
            circle("outer", center, 5.0),
            circle("hole", center, 2.0),
            stray,
        ];
        let arrangement = Arrangement::new(&drawn, &sketch()).expect("arrangement");
        let picked = region(&[("outer", None)], &[&[("hole", None)]]);
        for profile in [whole(), profile(vec![picked])] {
            assert_eq!(
                taken(&arrangement, &profile),
                Ok(vec![vec![disc.clone()]]),
                "{:?}",
                drawn[2].definition
            );
        }
    };
    // A line that ends on the disc, all round it.
    for step in 0..720_u32 {
        let angle = f64::from(step) * TAU / 720.0;
        let at = |radius: f64| (100.0 + radius * angle.cos(), 100.0 + radius * angle.sin());
        check((100.0, 100.0), line("stray", at(5.0), at(9.0)));
    }
    // A line that touches the disc at its foot, at many places.
    for step in 0..400_u32 {
        let (u, v) = (f64::from(step % 20) * 12.7, f64::from(step / 20) * 12.7);
        check(
            (u, v),
            line("stray", (u - 9.0, v - 5.0), (u + 9.0, v - 5.0)),
        );
    }
}

#[test]
fn a_loose_square_far_from_the_origin_runs_counterclockwise() {
    for (away, gap) in [(1.0e4, 2.0e-5), (1.0e5, 1.0e-5), (1.0e5, -1.0e-5)] {
        let corners = [(0.0, 0.0), (0.5, 0.0), (0.5, 0.5), (0.0, 0.5)]
            .map(|(u, v): (f64, f64)| (away + u, away + v));
        // The first two lines end beside the start of the line after them.
        let mut drawn = ["s", "e", "n", "w"]
            .into_iter()
            .enumerate()
            .map(|(at, key)| {
                let end = corners[(at + 1) % 4];
                let gap = if at < 2 { gap } else { 0.0 };
                line(key, corners[at], (end.0 + gap, end.1))
            })
            .collect::<Vec<_>>();
        assert_eq!(
            shapes(&arrange(&drawn)),
            vec![row(&["e", "n", "w", "s"], &[])],
            "{away} {gap}"
        );
        drawn.push(circle("hole", (away + 0.25, away + 0.25), 0.1));
        assert_eq!(
            taken(&arrange(&drawn), &whole()),
            Ok(vec![vec![row(&["e", "n", "w", "s"], &[&["-hole"]])]]),
            "{away} {gap}"
        );
    }
}

#[test]
fn a_loop_that_meets_the_loop_around_it_is_refused() {
    let square = |name: &str| rectangle(name, (0.0, 0.0), (10.0, 10.0));
    let with = |mut drawn: Vec<SketchEntity<Planar>>, more: Vec<SketchEntity<Planar>>| {
        drawn.extend(more);
        drawn
    };
    let polygon = |corners: [(f64, f64); 4]| {
        (0..4)
            .map(|at| line(&format!("p{at}"), corners[at], corners[(at + 1) % 4]))
            .collect::<Vec<_>>()
    };
    let cases = [
        // A circle that touches a larger one from inside.
        vec![
            circle("large", (0.0, 0.0), 10.0),
            circle("small", (5.0, 0.0), 5.0),
        ],
        // A circle that touches each side of its square.
        with(square(""), vec![circle("round", (5.0, 5.0), 5.0)]),
        // A square with its corners on the sides of another.
        with(
            square(""),
            polygon([(5.0, 0.0), (10.0, 5.0), (5.0, 10.0), (0.0, 5.0)]),
        ),
        // A square that shares one corner of another, and one that also
        // runs along its sides.
        with(
            square(""),
            polygon([(0.0, 0.0), (4.0, 2.0), (6.0, 6.0), (2.0, 4.0)]),
        ),
        with(square("a"), rectangle("b", (0.0, 0.0), (4.0, 4.0))),
        // A circle that a line across connects to the square around it.
        with(
            square(""),
            vec![
                circle("round", (5.0, 5.0), 2.0),
                line("across", (0.0, 5.0), (10.0, 5.0)),
            ],
        ),
    ];
    for drawn in cases {
        let arrangement = arrange(&drawn);
        assert_eq!(taken(&arrangement, &whole()), Err(LOOPS_MEET));
        let all = profile(
            drawn
                .iter()
                .map(|entity| PickTarget::SketchEntity(entity.id.clone()))
                .collect(),
        );
        assert_eq!(taken(&arrangement, &all), Err(LOOPS_MEET));
    }
    // A picked region, and the outer loop alone, nest nothing.
    let arrangement = arrange(&[
        circle("large", (0.0, 0.0), 10.0),
        circle("small", (5.0, 0.0), 5.0),
    ]);
    let crescent = row(&["-small", "large"], &[]);
    let disc = row(&["small"], &[]);
    assert_eq!(
        taken(
            &arrangement,
            &profile(vec![region(&[("large", None)], &[&[("small", None)]])])
        ),
        Ok(vec![vec![crescent.clone()]])
    );
    assert_eq!(
        taken(&arrangement, &entities(&["large"])),
        Ok(vec![vec![crescent, disc]])
    );
}

#[test]
fn loops_that_meet_side_by_side_bound_their_regions() {
    let regions = |drawn: &[SketchEntity<Planar>]| {
        taken(&arrange(drawn), &whole()).map(|regions| regions.len())
    };
    // Squares that share a corner.
    let mut corner = rectangle("a", (0.0, 0.0), (5.0, 5.0));
    corner.extend(rectangle("b", (5.0, 5.0), (10.0, 10.0)));
    assert_eq!(regions(&corner), Ok(2));
    // Two holes that touch.
    let holes = [
        circle("outer", (0.0, 0.0), 10.0),
        circle("left", (-2.0, 0.0), 2.0),
        circle("right", (2.0, 0.0), 2.0),
    ];
    assert_eq!(regions(&holes), Ok(1));
    // Two circles that cross.
    let crossing = [
        circle("first", (0.0, 0.0), 10.0),
        circle("second", (10.0, 0.0), 10.0),
    ];
    assert_eq!(regions(&crossing), Ok(3));
    // A square divided from corner to corner.
    let mut divided = rectangle("", (0.0, 0.0), (10.0, 10.0));
    divided.push(line("divider", (0.0, 0.0), (10.0, 10.0)));
    assert_eq!(regions(&divided), Ok(2));
    // A hole that touches another square at a corner of the hole, outside
    // the region that holds it.
    let mut island = rectangle("o", (0.0, 0.0), (20.0, 20.0));
    island.extend(rectangle("a", (2.0, 2.0), (6.0, 6.0)));
    island.extend(rectangle("b", (6.0, 6.0), (9.0, 9.0)));
    island.push(circle("within", (4.0, 4.0), 1.0));
    assert_eq!(regions(&island), Ok(2));
}

#[test]
fn a_loose_ring_far_from_the_origin_is_oriented_by_its_own_area() {
    let (away, gap) = (1.0e5, 1.0e-5);
    let corners = [(0.0, 0.0), (0.5, 0.0), (0.5, 0.5), (0.0, 0.5)]
        .map(|(u, v): (f64, f64)| (away + u, away + v));
    let keys = ["s", "e", "n", "w"];
    let drawn = (0..4)
        .map(|at| {
            let end = corners[(at + 1) % 4];
            line(
                keys[at],
                corners[at],
                (end.0 + if at < 2 { gap } else { 0.0 }, end.1),
            )
        })
        .collect::<Vec<_>>();
    let uses = keys.map(|key| super::stored(key, [0.0, 1.0], false));
    let region = super::region_of(&drawn, &uses, super::NO_HOLES).expect("a region");
    let order = region.outer.iter().map(|usage| key(&usage.entity));
    assert_eq!(order.collect::<Vec<_>>(), keys);
}

/// The left side of `a` runs along the right side of `b`, the chord `cut`
/// divides `a`, and its end outside `a` bounds nothing.
#[test]
fn a_piece_has_the_edge_of_the_piece_it_runs_along() {
    let mut drawn = rectangle("a", (0.0, 0.0), (5.0, 5.0));
    drawn.extend(rectangle("b", (-5.0, 0.0), (0.0, 5.0)));
    drawn.push(line("cut", (2.0, 0.0), (2.0, 9.0)));
    let arrangement = arrange(&drawn);
    let edges = |key: &str| arrangement.borders(&entity_id(key)).expect("borders");
    assert_eq!(edges("aw"), edges("be"));
    assert!(edges("aw")[0].is_some());
    assert_ne!(edges("aw"), edges("bw"));
    let cut = edges("cut");
    assert_eq!(cut.len(), 2);
    assert!(cut[0].is_some() && cut[1].is_none());
    assert!(arrangement.borders(&entity_id("none")).is_err());
}

#[test]
fn nested_ellipses_build_faces_with_holes_and_refuse_outside_holes() {
    let drawn = [
        super::ellipse(
            "outer",
            (10.0, 10.0),
            (9.0, 6.0),
            std::f64::consts::FRAC_PI_2,
        ),
        super::ellipse(
            "inner",
            (10.0, 10.0),
            (3.0, 2.0),
            std::f64::consts::FRAC_PI_2,
        ),
        super::ellipse("apart", (50.0, 10.0), (2.0, 1.0), 0.0),
    ];
    let arrangement = arrange(&drawn);
    assert_eq!(
        shapes(&arrangement),
        vec![
            row(&["apart"], &[]),
            row(&["inner"], &[]),
            row(&["outer"], &[&["-inner"]]),
        ]
    );
    assert_eq!(
        taken(&arrangement, &whole()),
        Ok(vec![
            vec![row(&["apart"], &[])],
            vec![row(&["outer"], &[&["-inner"]])],
        ])
    );
    assert!(arrangement
        .taken(&profile(vec![region(
            &[("outer", None)],
            &[&[("apart", None)]]
        )]))
        .is_err());
}

#[test]
fn an_ellipse_cut_by_two_chords_builds_three_faces_across_its_seam() {
    let drawn = [
        super::ellipse("oval", (0.0, 0.0), (10.0, 5.0), 0.0),
        line("upper", (-8.0, 3.0), (8.0, 3.0)),
        line("lower", (-8.0, -3.0), (8.0, -3.0)),
    ];
    let arrangement = arrange(&drawn);
    let faces = arrangement.faces().expect("faces");
    assert_eq!(faces.faces().len(), 3);
    assert_eq!(
        taken(
            &arrangement,
            &profile(vec![region(
                &[
                    ("oval", Some((1, 4))),
                    ("lower", None),
                    ("oval", Some((3, 4))),
                    ("upper", None),
                ],
                &[]
            )])
        ),
        Ok(vec![vec![row(
            &["-upper", "oval 1/4", "lower", "oval 3/4"],
            &[]
        )]])
    );
}

#[test]
fn intersecting_ellipses_bound_three_faces() {
    let arrangement = arrange(&[
        super::ellipse("e1", (-2.0, 0.0), (6.0, 4.0), 0.0),
        super::ellipse("e2", (2.0, 0.0), (6.0, 4.0), 0.0),
    ]);
    assert_eq!(
        shapes(&arrangement),
        vec![
            row(&["-e1 1/2", "e2 1/2"], &[]),
            row(&["-e2 0/2", "e1 0/2"], &[]),
            row(&["e1 1/2", "e2 0/2"], &[]),
        ]
    );
}
