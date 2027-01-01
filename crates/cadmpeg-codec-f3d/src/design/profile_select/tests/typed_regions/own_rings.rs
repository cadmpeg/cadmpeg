// SPDX-License-Identifier: Apache-2.0

use super::super::super::own_rings::{group_regions, resolve_group, Coincident};
use super::*;
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::scope_histories::ScopeHistories;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::scalar::Angle;
use std::f64::consts::{FRAC_PI_2, TAU};

const LINEAR_TOLERANCE: f64 = 1.0e-7;
const ANGULAR_TOLERANCE: f64 = 1.0e-9;
const OLDER: u32 = 3;
const LATER: u32 = 40;

#[derive(Clone, Copy)]
enum Shape {
    Line((f64, f64), (f64, f64)),
    Circle((f64, f64), f64),
    Arc((f64, f64), f64, [f64; 2]),
    /// A counterclockwise spline that starts and ends at (12, 5) and crosses
    /// y = 0 and y = 10 at x = 13 and x = 31.
    ClosedSpline,
}

fn closed_spline() -> SketchGeometry {
    let poles = [
        (12.0, 5.0),
        (12.0, -6.0),
        (34.0, -6.0),
        (34.0, 16.0),
        (12.0, 16.0),
        (12.0, 5.0),
    ];
    let curve = PcurveNurbs::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 3.0, 3.0],
        poles.map(|(u, v)| Point2::new(u, v)).to_vec(),
        None,
        false,
    )
    .unwrap();
    SketchGeometry::Curve(PlanarCurve::Nurbs(curve))
}

const SIDES: [Shape; 4] = [
    Shape::Line((0.0, 0.0), (20.0, 0.0)),
    Shape::Line((20.0, 0.0), (20.0, 10.0)),
    Shape::Line((20.0, 10.0), (0.0, 10.0)),
    Shape::Line((0.0, 10.0), (0.0, 0.0)),
];

fn entry(primary_id: u64, at: u64, entry_fields: [u32; 3]) -> DesignProfileCurveEntry {
    DesignProfileCurveEntry {
        primary_id,
        primary_id_offset: at,
        secondary_id: 0,
        entry_fields,
        assumed_kind: None,
    }
}

fn read(sides: [(u64, [u32; 3]); 4], hole: Option<Shape>, extra: &[(Shape, u32)]) -> Option<usize> {
    read_sketch(SIDES, sides, hole.map(|shape| (shape, [1, 1, 1])), extra)
}

fn read_sketch(
    outline: [Shape; 4],
    sides: [(u64, [u32; 3]); 4],
    hole: Option<(Shape, [u32; 3])>,
    extra: &[(Shape, u32)],
) -> Option<usize> {
    let mut rings = vec![sides.to_vec()];
    rings.extend(hole.map(|(_, fields)| vec![(9, fields)]));
    read_group(outline, hole.map(|(shape, _)| shape), extra, &rings, &[])
}

type Ring = Vec<(u64, [u32; 3])>;

fn stored_region(rings: &[Ring], cursor: &mut u64) -> Vec<DesignProfileCurveLoop> {
    *cursor += 4;
    (0..)
        .zip(rings)
        .map(|(ordinal, ring): (usize, _)| {
            *cursor += 4;
            let entries = ring
                .iter()
                .map(|(id, fields)| {
                    let stored = entry(*id, *cursor + 4, *fields);
                    *cursor += 40;
                    stored
                })
                .collect();
            *cursor += 1;
            DesignProfileCurveLoop {
                outer: ordinal == 0,
                entries,
            }
        })
        .collect()
}

fn read_group(
    outline: [Shape; 4],
    hole: Option<Shape>,
    extra: &[(Shape, u32)],
    first: &[Ring],
    further: &[Vec<Ring>],
) -> Option<usize> {
    read_group_with(outline, hole, extra, (first, further), Coincident::Refused).0
}

fn read_group_with(
    outline: [Shape; 4],
    hole: Option<Shape>,
    extra: &[(Shape, u32)],
    stored: (&[Ring], &[Vec<Ring>]),
    coincident: Coincident,
) -> (Option<usize>, bool) {
    let (regions, assumed) = read_regions(outline, hole, extra, stored, coincident);
    (regions.map(|regions| regions.len()), assumed)
}

fn read_regions(
    outline: [Shape; 4],
    hole: Option<Shape>,
    extra: &[(Shape, u32)],
    (first, further): (&[Ring], &[Vec<Ring>]),
    coincident: Coincident,
) -> (Option<Vec<SketchProfileRegion>>, bool) {
    let placements = [placement()];
    let sketch_id = neutral_sketch_id(&placements[0]);
    let mut shapes = (1u64..)
        .zip(outline)
        .map(|(id, shape)| (id, shape, OLDER))
        .collect::<Vec<_>>();
    shapes.extend(
        (5u64..)
            .zip(extra)
            .map(|(id, (shape, record))| (id, *shape, *record)),
    );
    shapes.extend(hole.map(|shape| (9, shape, OLDER)));
    let mut curves = Vec::new();
    let mut entities = Vec::new();
    for (id, shape, record) in shapes {
        let mut identity = stream_sketch_curve(record, id, 0);
        identity.id = format!("stream:curve-{id}");
        let mut entity = SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, id, 0),
            sketch_id.clone(),
            match shape {
                Shape::Line(from, to) => {
                    SketchGeometry::line(Point2::new(from.0, from.1), Point2::new(to.0, to.1))
                        .unwrap()
                }
                Shape::Circle(centre, radius) => SketchGeometry::circle(
                    Point2::new(centre.0, centre.1),
                    Length::new(radius).unwrap(),
                )
                .unwrap(),
                Shape::Arc(centre, radius, [start, end]) => SketchGeometry::arc(
                    Point2::new(centre.0, centre.1),
                    Length::new(radius).unwrap(),
                    Angle::new(start).unwrap(),
                    Angle::new(end).unwrap(),
                )
                .unwrap(),
                Shape::ClosedSpline => closed_spline(),
            },
        );
        entity.native_ref = Some(identity.id.clone());
        curves.push(identity);
        entities.push(entity);
    }
    let sketches = [Sketch {
        id: sketch_id,
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    }];
    let mut selections = [
        loop_selection(10, 0, &[1], true),
        loop_selection(11, 1, &[1], true),
    ];
    for value in &mut selections {
        let mut cursor = 536;
        value.groups[0].region = stored_region(first, &mut cursor);
        cursor += 4;
        value.groups[0].further = further
            .iter()
            .map(|region| stored_region(region, &mut cursor))
            .collect();
        value.identity_end_offset = value.lists_end().unwrap();
    }
    let work = ProfileGeometryWork::new();
    let scope_histories = ScopeHistories::default();
    let mut resolution = planar_resolution(&[], &placements, &curves, &sketches, &entities).paths;
    resolution.profile_curves = &selections;
    let own = crate::test_support::with_decode_context(|ctx| {
        let scoped = ExtrudeProfileResolution {
            entities: &entities,
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: &[],
            scope_histories: &scope_histories,
            linear_tolerance: LINEAR_TOLERANCE,
            angular_tolerance: ANGULAR_TOLERANCE,
            profile_work: &work,
            ctx,
        }
        .scoped(&[]);
        resolve_group(&group(), &resolution, scoped, coincident)
    })
    .unwrap();
    let regions = own.map(|profile| match profile {
        PlanarProfileRef::SketchRegions { regions, .. } => regions.to_vec(),
        other => panic!("sketch regions: {other:?}"),
    });
    (regions, work.assumed().holds(ProfileNotes::COINCIDENT))
}

const WHOLE_SIDES: [(u64, [u32; 3]); 4] = [
    (1, [0, 1, 1]),
    (2, [0, 1, 1]),
    (3, [0, 1, 1]),
    (4, [0, 1, 1]),
];

#[test]
fn an_unlisted_curve_neither_divides_the_stored_rings_nor_cuts_a_hole_in_them() {
    let hole = Shape::Circle((10.0, 5.0), 2.0);
    for (hole, shapes) in [
        (
            None,
            vec![
                Shape::Line((8.0, 0.0), (8.0, 10.0)),
                Shape::Line((8.0, -4.0), (8.0, 14.0)),
                Shape::Line((0.0, 5.0), (8.0, 5.0)),
                Shape::Line((8.0, 0.0), (8.0, -6.0)),
                Shape::Circle((14.0, 5.0), 2.0),
                Shape::Circle((20.0, 10.0), 4.0),
            ],
        ),
        (
            Some(hole),
            vec![
                Shape::Line((10.0, 0.0), (10.0, 10.0)),
                Shape::Circle((10.0, 5.0), 3.0),
                Shape::Line((0.0, 5.0), (8.0, 5.0)),
                Shape::Circle((4.0, 5.0), 1.0),
            ],
        ),
    ] {
        for (number, shape) in shapes.into_iter().enumerate() {
            for record in [OLDER, LATER] {
                assert_eq!(
                    read(WHOLE_SIDES, hole, &[(shape, record)]),
                    Some(1),
                    "hole {}, shape {number}, record {record}",
                    hole.is_some()
                );
            }
        }
    }
}

#[test]
fn each_entry_names_its_piece_in_the_partition_of_its_own_ring() {
    let mut outline = SIDES;
    outline[0] = Shape::Line((0.0, 0.0), (26.0, 0.0));
    let divider = [(Shape::Line((8.0, 0.0), (8.0, 10.0)), LATER)];
    let first = |fields| {
        let mut sides = WHOLE_SIDES;
        sides[0].1 = fields;
        sides
    };
    for (fields, regions) in [
        ([0, 1, 2], Some(1)),
        ([0, 2, 2], None),
        ([0, 1, 1], None),
        ([0, 1, 3], None),
        ([1, 1, 2], None),
    ] {
        for extra in [&divider[..], &[]] {
            assert_eq!(
                read_sketch(outline, first(fields), None, extra),
                regions,
                "fields {fields:?}, {} unlisted curves",
                extra.len()
            );
        }
    }
    let hole = Shape::Circle((14.0, 5.0), 2.0);
    for (fields, regions) in [
        ([1, 1, 1], Some(1)),
        ([0, 1, 1], None),
        ([1, 1, 2], None),
        ([1, 2, 2], None),
    ] {
        assert_eq!(
            read_sketch(SIDES, WHOLE_SIDES, Some((hole, fields)), &divider),
            regions,
            "hole fields {fields:?}"
        );
    }
}

#[test]
fn the_direction_and_the_piece_of_each_entry_tell_the_parts_of_two_circles_apart() {
    let shapes = [
        (Shape::Circle((8.0, 5.0), 4.0), OLDER),
        (Shape::Circle((12.0, 5.0), 4.0), OLDER),
        (Shape::Line((-4.0, 5.0), (24.0, 5.0)), LATER),
    ];
    for (left, right, regions) in [
        ([0, 1, 2], [0, 2, 2], Some(1)),
        ([0, 2, 2], [1, 2, 2], Some(1)),
        ([1, 1, 2], [0, 1, 2], Some(1)),
        ([0, 1, 2], [1, 2, 2], None),
        ([0, 1, 2], [0, 1, 2], None),
        ([0, 1, 1], [0, 2, 2], None),
    ] {
        assert_eq!(
            read_group(SIDES, None, &shapes, &[vec![(5, left), (6, right)]], &[]),
            regions,
            "left {left:?}, right {right:?}"
        );
    }
}

#[test]
fn a_composed_first_region_with_two_exterior_loops_has_no_reading() {
    let sketch_id = neutral_sketch_id(&placement());
    let read = |second_is_outer: bool| {
        let rings = [vec![(1, [0, 1, 1])], vec![(2, [0, 1, 1])]];
        let mut selections = [
            loop_selection(10, 0, &[1], true),
            loop_selection(11, 1, &[1], true),
        ];
        let mut cursor = 536;
        let stored = &mut selections[0].groups[0];
        stored.region = stored_region(&rings, &mut cursor);
        stored.region[1].outer = second_is_outer;
        stored.further = vec![stored_region(&rings, &mut cursor)];
        let named = [1, 2, 1, 2, 1]
            .map(|id| neutral_sketch_curve_id(&sketch_id, id, 0))
            .to_vec();
        group_regions(&group(), &selections, named).map(|regions| regions.len())
    };
    assert_eq!(read(false), Some(2));
    assert_eq!(read(true), None);
}

fn loop_lengths(
    outline: [Shape; 4],
    extra: &[(Shape, u32)],
    rings: &[Ring],
    coincident: Coincident,
) -> (Option<Vec<usize>>, bool) {
    let (regions, assumed) = read_regions(outline, None, extra, (rings, &[]), coincident);
    let lengths = regions.map(|regions| match regions.as_slice() {
        [SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        }] => std::iter::once(outer_boundary.len())
            .chain(hole_boundaries.iter().map(|hole| hole.len()))
            .collect(),
        other => panic!("one trimmed region: {other:?}"),
    });
    (lengths, assumed)
}

#[test]
fn an_edge_of_several_pieces_has_one_entry_for_each_of_its_curves() {
    let shapes = [
        (Shape::Line((0.0, 0.0), (12.0, 0.0)), OLDER),
        (Shape::Line((20.0, 0.0), (8.0, 0.0)), OLDER),
    ];
    let ring = [vec![
        (1, [0, 2, 3]),
        (2, [0, 1, 1]),
        (3, [0, 1, 1]),
        (4, [0, 1, 1]),
        (5, [0, 2, 2]),
        (6, [0, 2, 2]),
    ]];
    for (unlisted, lengths) in [
        (None, Some(vec![6])),
        (Some(Shape::Line((8.0, 0.0), (9.0, 0.0))), Some(vec![6])),
        (Some(Shape::Line((8.0, 0.0), (8.0, 10.0))), None),
        (Some(Shape::Circle((8.0, -2.0), 2.0)), None),
    ] {
        let mut shapes = shapes.to_vec();
        shapes.extend(unlisted.map(|shape| (shape, LATER)));
        let assumed = lengths.is_some();
        assert_eq!(
            loop_lengths(SIDES, &shapes, &ring, Coincident::Assumed),
            (lengths, assumed),
            "{} curves beside the sides",
            shapes.len()
        );
    }
}

#[test]
fn a_stored_hole_ring_can_make_several_holes() {
    let circle = |centre, radius| (Shape::Circle(centre, radius), OLDER);
    let first = circle((5.0, 5.0), 2.0);
    let rings = [WHOLE_SIDES.to_vec(), vec![(5, [1, 1, 1]), (6, [1, 1, 1])]];
    for (second, lengths) in [
        (circle((14.0, 5.0), 3.0), Some(vec![4, 1, 1])),
        (circle((5.0, 5.0), 1.0), None),
        (circle((30.0, 5.0), 3.0), None),
    ] {
        assert_eq!(
            loop_lengths(SIDES, &[first, second], &rings, Coincident::Assumed),
            (lengths, false),
        );
    }
}

#[test]
fn lines_can_run_against_the_flags_of_a_ring_on_request() {
    let mut rounded = SIDES;
    rounded[1] = Shape::Arc((20.0, 5.0), 5.0, [-FRAC_PI_2, FRAC_PI_2]);
    let flags = Coincident::AssumedWithLinesAgainstFlags;
    for (outline, against, lengths) in [
        (SIDES, &[1][..], Some(vec![4])),
        (SIDES, &[1, 3][..], Some(vec![4])),
        (SIDES, &[1, 2, 3, 4][..], Some(vec![4])),
        (rounded, &[1, 3, 4][..], Some(vec![4])),
        (rounded, &[2][..], None),
        (rounded, &[1, 2, 3, 4][..], None),
    ] {
        let ring = WHOLE_SIDES.map(|(id, _)| (id, [u32::from(against.contains(&id)), 1, 1]));
        let rings = [ring.to_vec()];
        assert_eq!(
            loop_lengths(outline, &[], &rings, flags),
            (lengths, false),
            "against {against:?}"
        );
        assert_eq!(
            loop_lengths(outline, &[], &rings, Coincident::Assumed),
            (None, false),
            "against {against:?}"
        );
    }
}

#[test]
fn the_end_of_an_arc_that_touches_a_line_cuts_it() {
    let outline = [
        Shape::Line((0.0, -1.0), (7.0, -1.0)),
        Shape::Arc(
            (10.0, -5.0 - 1.0e-11),
            5.0,
            [FRAC_PI_2, 4.0_f64.atan2(-3.0)],
        ),
        Shape::Line((20.0, 0.0), (0.0, 0.0)),
        Shape::Line((0.0, 0.0), (0.0, -1.0)),
    ];
    for (bottom, piece, coincident, lengths) in [
        (0, 2, Coincident::Refused, Some(vec![4])),
        (0, 1, Coincident::Assumed, None),
        (
            1,
            2,
            Coincident::AssumedWithLinesAgainstFlags,
            Some(vec![4]),
        ),
    ] {
        let ring = [vec![
            (1, [bottom, 1, 1]),
            (2, [1, 1, 1]),
            (3, [0, piece, 2]),
            (4, [0, 1, 1]),
        ]];
        assert_eq!(
            loop_lengths(outline, &[], &ring, coincident),
            (lengths, false),
            "bottom flag {bottom}, piece {piece}"
        );
    }
}

/// The arc over two uprights runs on past the end of the left one, which it
/// touches. When the arc is a little too large, it crosses this side just
/// before the end. The side can also end a little past the contact.
#[test]
fn a_side_that_ends_where_it_touches_an_arc_is_one_piece() {
    let ring = [vec![
        (1, [0, 1, 1]),
        (2, [0, 1, 1]),
        (3, [0, 1, 2]),
        (4, [0, 1, 1]),
    ]];
    for (radius, top, lengths) in [
        (5.0, 5.0, Some(vec![4])),
        (5.0 + 5.0e-11, 5.0, Some(vec![4])),
        (5.0 + 5.0e-11, 5.0 + 3.0e-4, Some(vec![4])),
        (5.0 - 5.0e-11, 5.0, Some(vec![4])),
        (5.0 + 1.0e-6, 5.0, None),
        (5.0 - 1.0e-6, 5.0, None),
    ] {
        let outline = [
            Shape::Line((0.0, 0.0), (10.0, 0.0)),
            Shape::Line((10.0, 0.0), (10.0, 5.0)),
            Shape::Arc((5.0, 5.0), radius, [0.0, std::f64::consts::PI + 0.5]),
            Shape::Line((0.0, top), (0.0, 0.0)),
        ];
        assert_eq!(
            loop_lengths(outline, &[], &ring, Coincident::Assumed),
            (lengths, false),
            "radius {radius}, top {top}"
        );
    }
}

/// The last side of the ring is a short chord of the arc. The arc runs on along
/// it to its end, and the first end of the chord divides the arc.
#[test]
fn both_ends_of_a_chord_that_an_arc_runs_along_divide_the_arc() {
    let half = 1.5e-4_f64;
    let v = 5.0 * half.sin();
    // The chord misses the arc, or crosses it twice between its ends.
    for (beyond, pieces, lengths) in [
        (6.0e-8, 2, Some(vec![4])),
        (6.0e-8, 3, None),
        (5.5e-8, 2, Some(vec![4])),
    ] {
        let u = 5.0 * half.cos() + beyond;
        let outline = [
            Shape::Arc((0.0, 0.0), 5.0, [-FRAC_PI_2, half]),
            Shape::Line((u, -v), (u, v)),
            Shape::Line((u, v), (0.0, v)),
            Shape::Line((0.0, v), (0.0, -5.0)),
        ];
        let ring = [vec![
            (1, [0, 1, pieces]),
            (2, [0, 1, 1]),
            (3, [0, 1, 1]),
            (4, [0, 1, 1]),
        ]];
        assert_eq!(
            loop_lengths(outline, &[], &ring, Coincident::Assumed).0,
            lengths,
            "{beyond} beyond, {pieces} pieces"
        );
    }
}

/// The corner between two sides and an open arc that touches them away from
/// its ends.
#[test]
fn a_side_that_touches_an_open_arc_divides_both_once() {
    let corner = [vec![(1, [0, 1, 2]), (4, [0, 2, 2]), (5, [1, 2, 3])]];
    for (radius, lengths) in [
        (5.0, Some(vec![3])),
        (5.0 - 5.0e-8, Some(vec![3])),
        (5.0 + 5.0e-8, Some(vec![3])),
        (5.0 - 1.0e-6, None),
        (5.0 + 1.0e-6, None),
    ] {
        let arc = (Shape::Arc((5.0, 5.0), radius, [2.0, 6.0]), OLDER);
        assert_eq!(
            loop_lengths(SIDES, &[arc], &corner, Coincident::Assumed),
            (lengths, false),
            "radius {radius}"
        );
    }
}

/// The corner between two sides and the circle that touches them.
#[test]
fn a_side_that_touches_a_circle_within_the_tolerance_divides_both_once() {
    let corner = [vec![(1, [0, 1, 2]), (4, [0, 2, 2]), (5, [1, 2, 2])]];
    for (radius, lengths) in [
        (5.0, Some(vec![3])),
        (5.0 - 5.0e-8, Some(vec![3])),
        (5.0 + 5.0e-8, Some(vec![3])),
        (5.0 - 1.0e-6, None),
        (5.0 + 1.0e-6, None),
    ] {
        let circle = (Shape::Circle((5.0, 5.0), radius), OLDER);
        assert_eq!(
            loop_lengths(SIDES, &[circle], &corner, Coincident::Assumed),
            (lengths, false),
            "radius {radius}"
        );
    }
}

/// A small circle between two concentric ones touches both. The ring is the area
/// from the small circle to a line across the band.
#[test]
fn a_circle_that_touches_a_circle_within_the_tolerance_divides_both_once() {
    let beside = [vec![
        (6, [1, 2, 2]),
        (8, [0, 2, 3]),
        (7, [0, 2, 2]),
        (5, [1, 1, 2]),
    ]];
    for (radius, lengths) in [
        (3.0, Some(vec![4])),
        (3.0 - 5.0e-8, Some(vec![4])),
        (3.0 + 5.0e-8, Some(vec![4])),
        (3.0 - 1.0e-6, None),
        (3.0 + 1.0e-6, None),
    ] {
        let shapes = [
            Shape::Circle((60.0, 60.0), radius),
            Shape::Circle((60.0, 40.0), 17.0),
            Shape::Circle((60.0, 40.0), 23.0),
            Shape::Line((65.0, 50.0), (65.0, 70.0)),
        ]
        .map(|shape| (shape, OLDER));
        assert_eq!(
            loop_lengths(SIDES, &shapes, &beside, Coincident::Assumed),
            (lengths, false),
            "radius {radius}"
        );
    }
}

/// The bottom side touches both circles. It crosses the larger one twice and
/// misses the smaller one, so its crossings make as many pieces as its touches.
#[test]
fn a_side_that_crosses_one_circle_and_misses_another_is_divided_where_it_touches_them() {
    let between = [vec![
        (1, [0, 2, 3]),
        (6, [1, 2, 2]),
        (7, [1, 2, 3]),
        (5, [1, 2, 2]),
    ]];
    for larger_by in [5.0e-8, -5.0e-8] {
        let shapes = [
            Shape::Circle((4.0, 4.0), 4.0 + larger_by),
            Shape::Circle((16.0, 4.0), 4.0 - larger_by),
            Shape::Line((2.0, 4.0), (18.0, 4.0)),
        ]
        .map(|shape| (shape, OLDER));
        assert_eq!(
            loop_lengths(SIDES, &shapes, &between, Coincident::Assumed),
            (Some(vec![4]), false),
            "first circle larger by {larger_by}"
        );
    }
}

/// A curve that was changed after the pick has another number of pieces than
/// its entries count. When it divides the area, the pick can be either part.
#[test]
fn a_changed_curve_bounds_the_ring_with_other_pieces_or_not_at_all() {
    let fields = |id| (id, [0, 1, 1]);
    // A line that ran along the bottom side was moved away.
    let moved = (Shape::Line((0.0, -3.0), (20.0, -3.0)), OLDER);
    // The arc below the top side ended at the right side. Now it runs on.
    let [from, corner] = [(-6.0_f64).atan2(-8.0), (-6.0_f64).atan2(8.0)].map(|angle| angle + TAU);
    let extended = [
        SIDES[0],
        SIDES[1],
        Shape::Arc((12.0, 16.0), 10.0, [from, corner + 0.3]),
        Shape::Line((4.0, 10.0), (0.0, 10.0)),
    ];
    let left = (Shape::Line((0.0, 10.0), (0.0, 0.0)), OLDER);
    // Side 3 ended at the inner corner. Now it runs on to `end`.
    let stepped = |end| {
        [
            SIDES[0],
            Shape::Line((20.0, 0.0), (20.0, 6.0)),
            Shape::Line((20.0, 6.0), end),
            SIDES[3],
        ]
    };
    let step = [
        (Shape::Line((12.0, 6.0), (12.0, 10.0)), OLDER),
        (Shape::Line((12.0, 10.0), (0.0, 10.0)), OLDER),
    ];
    // The arc ended at the top side. Now it runs on and cuts off a corner.
    let cut_corner = [
        Shape::Line((-2.0, 0.0), (16.0, 0.0)),
        Shape::Line((16.0, 0.0), (16.0, 6.0)),
        Shape::Arc((6.0, 6.0), 10.0, [0.0, 2.7]),
        Shape::Line((-2.0, 14.0), (-2.0, 0.0)),
    ];
    let top = (Shape::Line((0.0, 14.0), (-2.0, 14.0)), OLDER);
    // The arc runs on and crosses the top side again: it closes two areas.
    let twice = [
        SIDES[0],
        SIDES[1],
        Shape::Arc((15.0, 10.0), 5.0, [0.0, 4.0_f64.atan2(-3.0) + 0.2]),
        Shape::Line((0.0, 14.0), (0.0, 0.0)),
    ];
    let across = (Shape::Line((18.0, 14.0), (0.0, 14.0)), OLDER);
    let cut_back = (1, [0, 2, 2]);
    let notch = [
        (Shape::Line((8.0, 0.0), (8.0, 3.0)), OLDER),
        (Shape::Line((8.0, 3.0), (12.0, 3.0)), OLDER),
        (Shape::Line((12.0, 3.0), (12.0, 0.0)), OLDER),
    ];
    for (name, outline, extra, ring, lengths) in [
        (
            "moved away",
            SIDES,
            vec![moved],
            [&WHOLE_SIDES[..], &[(5, [0, 2, 3])]].concat(),
            Some(vec![4]),
        ),
        (
            "moved into the area",
            SIDES,
            vec![(Shape::Circle((10.0, 5.0), 2.0), OLDER)],
            [&WHOLE_SIDES[..], &[(5, [0, 1, 2])]].concat(),
            None,
        ),
        (
            "extended",
            extended,
            vec![left],
            vec![fields(1), fields(2), (3, [1, 1, 1]), fields(4), fields(5)],
            Some(vec![5]),
        ),
        (
            "extended into the area",
            stepped((5.0, 6.0)),
            step.to_vec(),
            [1, 2, 3, 4, 5, 6].map(fields).to_vec(),
            Some(vec![6]),
        ),
        (
            "extended across the area",
            stepped((0.0, 6.0)),
            step.to_vec(),
            [1, 2, 3, 4, 5, 6].map(fields).to_vec(),
            None,
        ),
        (
            "extended across a corner",
            cut_corner,
            vec![top],
            [1, 2, 3, 4, 5].map(fields).to_vec(),
            None,
        ),
        (
            "cut back",
            SIDES,
            Vec::new(),
            [&[cut_back][..], &WHOLE_SIDES[1..]].concat(),
            Some(vec![4]),
        ),
        (
            "two areas",
            twice,
            vec![across],
            [1, 2, 3, 4, 5].map(fields).to_vec(),
            None,
        ),
        (
            "three curves cut back",
            SIDES,
            Vec::new(),
            [
                &[cut_back, (2, [0, 2, 2]), (3, [0, 1, 2])][..],
                &WHOLE_SIDES[3..],
            ]
            .concat(),
            Some(vec![4]),
        ),
        (
            "every curve cut back",
            SIDES,
            Vec::new(),
            WHOLE_SIDES.map(|(id, _)| (id, [0, 1, 2])).to_vec(),
            None,
        ),
        (
            "two entries of one curve",
            SIDES,
            Vec::new(),
            [&[cut_back, (1, [0, 1, 2])][..], &WHOLE_SIDES[1..]].concat(),
            Some(vec![4]),
        ),
        (
            "two entries in two directions",
            SIDES,
            Vec::new(),
            [&[cut_back, (1, [1, 1, 2])][..], &WHOLE_SIDES[1..]].concat(),
            None,
        ),
        (
            "two entries on both sides of a notch",
            SIDES,
            notch.to_vec(),
            [
                &[(1, [0, 1, 4]), (1, [0, 4, 4])][..],
                &WHOLE_SIDES[1..],
                &[5, 6, 7].map(fields),
            ]
            .concat(),
            Some(vec![8]),
        ),
    ] {
        let rings = [ring];
        let changed = Coincident::AssumedWithChangedCurves;
        assert_eq!(
            loop_lengths(outline, &extra, &rings, changed),
            (lengths, false),
            "{name}"
        );
        assert_eq!(
            loop_lengths(outline, &extra, &rings, Coincident::Assumed),
            (None, false),
            "{name}"
        );
    }
}

/// Two lines run along the bottom and two along the left side. One of each two
/// was cut back at the corner between them, and the choices of pieces are too
/// many to compare. A bottom that also runs past the ring has a piece on no loop.
#[test]
fn a_ring_with_many_changed_pieces_is_read_when_every_piece_bounds_it() {
    let along = [
        (Shape::Line((0.0, 6.0), (0.0, 4.0)), OLDER),
        (Shape::Line((0.0, 10.0), (0.0, 8.0)), OLDER),
        (Shape::Line((0.0, 0.0), (12.0, 0.0)), OLDER),
        (Shape::Line((4.0, 0.0), (20.0, 0.0)), OLDER),
    ];
    let ring = [vec![
        (1, [0, 1, 2]),
        (1, [0, 2, 2]),
        (2, [0, 1, 1]),
        (3, [0, 1, 1]),
        (4, [0, 1, 3]),
        (4, [0, 2, 3]),
        (4, [0, 3, 3]),
        (5, [0, 1, 1]),
        (6, [0, 1, 1]),
        (7, [0, 1, 1]),
        (8, [0, 1, 2]),
        (8, [0, 2, 2]),
    ]];
    let mut past = SIDES;
    past[0] = Shape::Line((0.0, 0.0), (25.0, 0.0));
    for (name, outline, read) in [
        ("on the ring", SIDES, (Some(vec![9]), true)),
        ("past the ring", past, (None, false)),
    ] {
        assert_eq!(
            loop_lengths(outline, &along, &ring, Coincident::Assumed),
            (None, false),
            "{name}"
        );
        assert_eq!(
            loop_lengths(outline, &along, &ring, Coincident::AssumedWithChangedCurves),
            read,
            "{name}"
        );
    }
}

#[test]
fn a_ring_with_a_changed_curve_can_have_lines_against_their_flags() {
    let moved = [(Shape::Line((0.0, -3.0), (20.0, -3.0)), OLDER)];
    let mut rounded = SIDES;
    rounded[1] = Shape::Arc((20.0, 5.0), 5.0, [-FRAC_PI_2, FRAC_PI_2]);
    for (name, outline, against, changed, lengths) in [
        ("a line against", SIDES, 1, None, Some(vec![4])),
        ("an arc against", rounded, 2, None, None),
        ("none against", SIDES, 0, Some(vec![4]), Some(vec![4])),
    ] {
        let mut ring = WHOLE_SIDES
            .map(|(id, _)| (id, [u32::from(id == against), 1, 1]))
            .to_vec();
        ring.push((5, [0, 2, 3]));
        let rings = [ring];
        for (coincident, lengths) in [
            (Coincident::AssumedWithLinesAgainstFlags, None),
            (Coincident::AssumedWithChangedCurves, changed),
            (
                Coincident::AssumedWithChangedCurvesAndLinesAgainstFlags,
                lengths,
            ),
        ] {
            assert_eq!(
                loop_lengths(outline, &moved, &rings, coincident),
                (lengths, false),
                "{name}"
            );
        }
    }
}

/// The parameter ranges of the closed spline around the one region of `ring`.
fn spline_ranges(ring: Ring) -> Option<Vec<[f64; 2]>> {
    let spline = neutral_sketch_curve_id(&neutral_sketch_id(&placement()), 5, 0);
    let extra = [(Shape::ClosedSpline, OLDER)];
    let (regions, assumed) = read_regions(SIDES, None, &extra, (&[ring], &[]), Coincident::Refused);
    assert!(!assumed);
    let regions = regions?;
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("one trimmed region: {regions:?}");
    };
    assert!(hole_boundaries.is_empty());
    let mut ranges = outer_boundary
        .iter()
        .filter(|use_| use_.entity == spline)
        .map(|use_| use_.parameter_range.endpoints())
        .collect::<Vec<_>>();
    ranges.sort_by(|left, right| left[0].total_cmp(&right[0]));
    Some(ranges)
}

/// The part of the rectangle left of the closed spline, the part in it, and
/// the part of the spline outside the rectangle.
fn rings_beside_a_closed_spline() -> [Ring; 3] {
    [
        vec![
            (1, [0, 1, 2]),
            (5, [1, 1, 2]),
            (5, [1, 2, 2]),
            (3, [0, 2, 2]),
            (4, [0, 1, 1]),
        ],
        vec![
            (1, [0, 2, 2]),
            (2, [0, 1, 1]),
            (3, [0, 1, 2]),
            (5, [0, 1, 2]),
            (5, [0, 2, 2]),
        ],
        vec![
            (5, [0, 2, 2]),
            (3, [1, 1, 2]),
            (2, [1, 1, 1]),
            (1, [1, 2, 2]),
        ],
    ]
}

#[test]
fn a_ring_lists_both_parts_of_the_piece_through_the_ends_of_a_closed_spline() {
    let [left, inside, outside] = rings_beside_a_closed_spline();
    for (name, ring) in [("left", left), ("inside", inside)] {
        let ranges = spline_ranges(ring).unwrap_or_else(|| panic!("the part {name}"));
        let [[start, first], [last, end]] = ranges[..] else {
            panic!("two parts {name}: {ranges:?}");
        };
        assert!(
            start <= 0.0 && first < 1.0 && last > 2.0 && end >= 3.0,
            "{name}: {ranges:?}"
        );
    }
    let ranges = spline_ranges(outside).expect("the part outside");
    let [[start, end]] = ranges[..] else {
        panic!("one piece: {ranges:?}");
    };
    assert!(start > 0.0 && start < 1.0 && end > 2.0 && end < 3.0);
}

#[test]
fn a_piece_of_a_closed_spline_that_does_not_bound_the_ring_gives_no_region() {
    let [left, _, outside] = rings_beside_a_closed_spline();
    for dropped in [1, 2] {
        let mut ring = left.clone();
        ring.remove(dropped);
        assert_eq!(spline_ranges(ring), None, "without entry {dropped}");
    }
    for fields in [[0, 1, 2], [1, 2, 2], [0, 1, 1]] {
        let mut ring = outside.clone();
        ring[0].1 = fields;
        assert_eq!(spline_ranges(ring), None, "fields {fields:?}");
    }
}

#[test]
fn parts_beside_a_closed_spline_state_the_area_of_their_outline() {
    let first = vec![
        (1, [0, 1, 2]),
        (5, [0, 2, 2]),
        (3, [0, 2, 2]),
        (4, [0, 1, 1]),
    ];
    let further = rings_beside_a_closed_spline().map(|ring| vec![ring]);
    let extra = [(Shape::ClosedSpline, OLDER)];
    assert_eq!(read_group(SIDES, None, &extra, &[first], &further), Some(3));
}
