// SPDX-License-Identifier: Apache-2.0

use super::super::super::own_rings::{resolve_group, Coincident};
use super::*;
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use cadmpeg_ir::scalar::Angle;
use std::f64::consts::{FRAC_PI_2, TAU};

const LINEAR_TOLERANCE: f64 = 1.0e-7;
const ANGULAR_TOLERANCE: f64 = 1.0e-9;
/// The selection records of `group` are 10 and 11.
const OLDER: u32 = 3;
const LATER: u32 = 40;

/// A line of the Sketch, a circle given by its centre and radius, or an arc
/// with its start and end angle.
#[derive(Clone, Copy)]
enum Shape {
    Line((f64, f64), (f64, f64)),
    Circle((f64, f64), f64),
    Arc((f64, f64), f64, [f64; 2]),
}

/// The four sides of a rectangle, with identities 1 to 4.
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

/// Read a selection of `sides`, given as identity and stored fields, and the
/// `hole` circle of identity 9, in a Sketch of the rectangle and `extra`
/// shapes with identities from 5 and the given record indices.
fn read(sides: [(u64, [u32; 3]); 4], hole: Option<Shape>, extra: &[(Shape, u32)]) -> Option<usize> {
    read_sketch(SIDES, sides, hole.map(|shape| (shape, [1, 1, 1])), extra)
}

/// [`read`] in a Sketch whose curves 1 to 4 are `outline`, with the stored
/// fields of the hole.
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

/// The entries of a ring, each given as identity and stored fields.
type Ring = Vec<(u64, [u32; 3])>;

/// The loops of `rings`, the exterior one first. Their region starts at
/// `cursor`, which moves to its end.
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

/// Read a region group of `first` and its `further` regions in a Sketch of
/// `outline`, the `hole` circle, and the `extra` shapes.
fn read_group(
    outline: [Shape; 4],
    hole: Option<Shape>,
    extra: &[(Shape, u32)],
    first: &[Ring],
    further: &[Vec<Ring>],
) -> Option<usize> {
    read_group_with(outline, hole, extra, (first, further), Coincident::Refused).0
}

/// [`read_group`] with a reading of coincident curves, and whether the reading
/// depends on the flags of such curves.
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

/// The regions that [`read_group_with`] counts.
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
    let scope_histories = HashMap::new();
    let mut resolution =
        planar_resolution(&[], &placements, &curves, &sketches, &entities).path_resolution();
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
    (regions, work.coincident_direction_assumed())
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
fn a_changed_ring_keeps_the_profile_native() {
    let divider = [(Shape::Line((8.0, 0.0), (8.0, 10.0)), LATER)];
    let mut missing = WHOLE_SIDES;
    missing[3].0 = 77;
    assert_eq!(read(missing, None, &divider), None);
    let mut pieces = WHOLE_SIDES;
    pieces[0].1 = [0, 1, 2];
    assert_eq!(read(pieces, None, &divider), None);
    let mut open = WHOLE_SIDES;
    open[3] = (5, [0, 1, 1]);
    assert_eq!(
        read(open, None, &[(Shape::Line((0.0, 9.0), (0.0, 0.0)), LATER)]),
        None
    );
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
fn further_regions_state_the_area_when_they_name_every_curve_of_the_first_region() {
    let shapes = [
        (Shape::Line((8.0, 0.0), (8.0, 10.0)), OLDER),
        (Shape::Line((0.0, 5.0), (20.0, 5.0)), LATER),
    ];
    let first = vec![WHOLE_SIDES.to_vec()];
    let left = vec![vec![
        (1, [0, 1, 2]),
        (5, [0, 1, 1]),
        (3, [0, 2, 2]),
        (4, [0, 1, 1]),
    ]];
    let right = vec![vec![
        (1, [0, 2, 2]),
        (2, [0, 1, 1]),
        (3, [0, 1, 2]),
        (5, [1, 1, 1]),
    ]];
    assert_eq!(
        read_group(SIDES, None, &shapes, &first, &[left.clone(), right]),
        Some(2)
    );
    assert_eq!(read_group(SIDES, None, &shapes, &first, &[left]), None);
}

#[test]
fn a_ring_with_a_lengthened_line_is_read_on_request_only() {
    let mut outline = SIDES;
    outline[0] = Shape::Line((0.0, 0.0), (26.0, 0.0));
    let read = |outline, coincident| {
        let first = [WHOLE_SIDES.to_vec()];
        read_group_with(outline, None, &[], (&first, &[]), coincident).0
    };
    let lengthened = Coincident::AssumedWithLengthenedLines;
    assert_eq!(read(outline, lengthened), Some(1));
    assert_eq!(read(outline, Coincident::Assumed), None);
    assert_eq!(read(SIDES, lengthened), None);
}

#[test]
fn a_curve_along_a_side_of_the_ring_names_its_own_piece() {
    let longer = Shape::Line((-4.0, 0.0), (26.0, 0.0));
    let shapes = [(longer, OLDER)];
    for (fields, regions) in [
        ([0, 2, 3], Some(1)),
        ([1, 2, 3], Some(1)),
        ([0, 1, 3], None),
        ([0, 1, 1], None),
    ] {
        let mut ring = WHOLE_SIDES.to_vec();
        ring.push((5, fields));
        let first = [ring];
        let read = |coincident| read_group_with(SIDES, None, &shapes, (&first, &[]), coincident);
        assert_eq!(
            read(Coincident::Assumed),
            (regions, regions.is_some()),
            "fields {fields:?}"
        );
        assert_eq!(
            read(Coincident::Refused),
            (None, false),
            "fields {fields:?}"
        );
    }
}

/// The number of uses of the exterior loop and of each hole loop of the one
/// region that `rings` state.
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
fn a_curve_of_a_ring_can_run_on_through_the_area() {
    let mut outline = SIDES;
    outline[1] = Shape::Line((20.0, 0.0), (20.0, 5.0));
    outline[2] = Shape::Line((20.0, 5.0), (0.0, 5.0));
    let shapes = [
        (Shape::Line((10.0, 5.0), (10.0, 10.0)), OLDER),
        (Shape::Line((10.0, 10.0), (0.0, 10.0)), OLDER),
    ];
    let ring = |fields| {
        [vec![
            (1, [0, 1, 1]),
            (2, [0, 1, 1]),
            (3, fields),
            (4, [0, 1, 2]),
            (4, [0, 2, 2]),
            (5, [0, 1, 1]),
            (6, [0, 1, 1]),
        ]]
    };
    for (fields, lengths) in [
        ([0, 1, 2], Some(vec![7])),
        ([1, 1, 2], None),
        ([0, 2, 2], None),
        ([0, 1, 1], None),
    ] {
        let rings = ring(fields);
        assert_eq!(
            loop_lengths(outline, &shapes, &rings, Coincident::Assumed),
            (lengths, false),
            "fields {fields:?}"
        );
        assert_eq!(
            loop_lengths(outline, &shapes, &rings, Coincident::Refused),
            (None, false),
            "fields {fields:?}"
        );
    }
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
fn a_ring_curve_without_an_entry_on_an_edge_still_makes_it_coincident() {
    let outline = [
        Shape::Line((0.0, 0.0), (12.0, 0.0)),
        Shape::Line((8.0, 0.0), (30.0, 0.0)),
        Shape::Line((12.0, 0.0), (12.0, 3.0)),
        Shape::Line((12.0, 3.0), (20.0, 3.0)),
    ];
    let shapes = [
        (Shape::Line((20.0, 3.0), (20.0, 0.0)), OLDER),
        (Shape::Line((30.0, 0.0), (30.0, 10.0)), OLDER),
        (Shape::Line((30.0, 10.0), (0.0, 10.0)), OLDER),
        (Shape::Line((0.0, 10.0), (0.0, 0.0)), OLDER),
    ];
    let ring = [vec![
        (1, [0, 2, 2]),
        (3, [0, 1, 1]),
        (4, [0, 1, 1]),
        (5, [0, 1, 1]),
        (2, [0, 3, 3]),
        (6, [0, 1, 1]),
        (7, [0, 1, 1]),
        (8, [0, 1, 1]),
    ]];
    assert_eq!(
        loop_lengths(outline, &shapes, &ring, Coincident::Assumed),
        (Some(vec![9]), true)
    );
}

#[test]
fn hole_loops_that_share_a_node_have_no_reading() {
    // Two squares, clockwise, the second one moved along its diagonal.
    let squares = |at: f64| {
        [
            Shape::Line((3.0, 2.0), (3.0, 4.0)),
            Shape::Line((3.0, 4.0), (5.0, 4.0)),
            Shape::Line((5.0, 4.0), (5.0, 2.0)),
            Shape::Line((5.0, 2.0), (3.0, 2.0)),
            Shape::Line((at, at - 1.0), (at, at + 1.0)),
            Shape::Line((at, at + 1.0), (at + 2.0, at + 1.0)),
            Shape::Line((at + 2.0, at + 1.0), (at + 2.0, at - 1.0)),
            Shape::Line((at + 2.0, at - 1.0), (at, at - 1.0)),
        ]
        .map(|shape| (shape, OLDER))
    };
    let mut hole = (5..=12).map(|id| (id, [0, 1, 1])).collect::<Vec<_>>();
    hole.push((13, [1, 1, 1]));
    let rings = [WHOLE_SIDES.to_vec(), hole];
    for (at, lengths) in [(6.0, Some(vec![4, 1, 4, 4])), (5.0, None)] {
        let mut shapes = squares(at).to_vec();
        shapes.push((Shape::Circle((14.0, 5.0), 3.0), OLDER));
        assert_eq!(
            loop_lengths(SIDES, &shapes, &rings, Coincident::Assumed),
            (lengths, false),
            "second square at {at}"
        );
    }
}

#[test]
fn an_entry_against_its_hole_loop_has_no_reading() {
    let circles = [
        (Shape::Circle((5.0, 5.0), 2.0), OLDER),
        (Shape::Circle((14.0, 5.0), 3.0), OLDER),
    ];
    let rings = [WHOLE_SIDES.to_vec(), vec![(5, [1, 1, 1]), (6, [0, 1, 1])]];
    assert_eq!(
        loop_lengths(SIDES, &circles, &rings, Coincident::Assumed),
        (None, false)
    );
}

#[test]
fn an_arc_along_a_circle_makes_coincident_edges_of_a_hole() {
    let shapes = [
        (Shape::Circle((5.0, 5.0), 2.0), OLDER),
        (
            Shape::Arc((5.0, 5.0), 2.0, [0.0, std::f64::consts::PI]),
            OLDER,
        ),
        (Shape::Circle((14.0, 5.0), 3.0), OLDER),
    ];
    let rings = [
        WHOLE_SIDES.to_vec(),
        vec![
            (5, [1, 1, 2]),
            (5, [1, 2, 2]),
            (6, [1, 1, 1]),
            (7, [1, 1, 1]),
        ],
    ];
    assert_eq!(
        loop_lengths(SIDES, &shapes, &rings, Coincident::Assumed),
        (Some(vec![4, 1, 1]), true)
    );
}

#[test]
fn few_lines_can_run_against_the_flags_of_a_ring_on_request() {
    let mut rounded = SIDES;
    rounded[1] = Shape::Arc((20.0, 5.0), 5.0, [-FRAC_PI_2, FRAC_PI_2]);
    let flags = Coincident::AssumedWithLinesAgainstFlags;
    for (outline, against, lengths) in [
        (SIDES, &[1][..], Some(vec![4])),
        (SIDES, &[1, 3][..], None),
        (SIDES, &[1, 2, 3, 4][..], None),
        (rounded, &[3][..], Some(vec![4])),
        (rounded, &[2][..], None),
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

/// The arc ends below the top line by more than rounding noise and by less than
/// the tolerance, so the two have no crossing.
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
/// its entry counts. When it divides the area, the pick can be either part.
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
            "half of the curves",
            SIDES,
            Vec::new(),
            [&[cut_back, (2, [0, 2, 2])][..], &WHOLE_SIDES[2..]].concat(),
            None,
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
