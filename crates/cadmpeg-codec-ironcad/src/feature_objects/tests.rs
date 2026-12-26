// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::transform::Transform;

use super::{legacy, legacy_parts, modern, modern_part, work, FeatureObject, RecordKey, Shape};
use crate::shape_fixtures::{
    circle_item, curve_item, frame_item, rectangle_item, streams, table, words, Dialect, Object,
    Slot,
};
use crate::sweep::{Curve, Extent};

const DIALECTS: [Dialect; 2] = [Dialect::Modern, Dialect::Legacy];

/// The end of the kernel record and its start.
const RECORD: (u64, u32) = (400, 90);

fn sweep_item(dialect: Dialect, slots: &[(u32, Slot<'_>)]) -> Vec<u8> {
    let mut out = words(&[1, 1, RECORD.1]);
    // A topology block with bytes of a marker that opens no table.
    out.extend([0xff; 9]);
    out.extend(table(dialect, 13, slots));
    out
}

fn profile<'a>(dialect: Dialect, depth: f64, curves: Vec<Vec<u8>>) -> Object<'a> {
    let identity = |kind| frame_item(dialect, kind, [0.0; 3], [0.0, 0.0, 1.0], 0.0);
    let mut lead = vec![
        (1, words(&[0])),
        (
            4,
            frame_item(dialect, 6, [0.0, 0.0, depth], [0.0, 0.0, 1.0], 0.0),
        ),
        (5, identity(5)),
    ];
    lead.extend(curves.into_iter().map(|curve| (3, curve)));
    Object {
        id: 0,
        name: if dialect == Dialect::Modern {
            "2D Profile1"
        } else {
            ""
        },
        end: RECORD.0,
        lead,
        items: Vec::new(),
    }
}

fn shape<'a>(dialect: Dialect, slots: &[(u32, Slot<'_>)]) -> Object<'a> {
    let turn = std::f64::consts::FRAC_PI_2;
    Object {
        id: 12,
        name: "H Block3",
        end: RECORD.0,
        lead: vec![(10, words(&[0])), (14, sweep_item(dialect, slots))],
        items: vec![
            (
                5,
                frame_item(dialect, 5, [0.01, 0.0, 0.0], [0.0, 0.0, 1.0], 0.0),
            ),
            (
                4,
                frame_item(dialect, 6, [0.0, 0.0, 0.1], [0.0, 0.0, 1.0], turn),
            ),
        ],
    }
}

fn part<'a>(id: u32, end: u64) -> Object<'a> {
    Object {
        id,
        name: "Part1",
        end,
        lead: vec![(12, words(&[1, 1, 300]))],
        items: vec![(5, Vec::new()), (4, Vec::new())],
    }
}

fn read(dialect: Dialect, objects: &[Object<'_>]) -> Vec<FeatureObject> {
    let (contents, data) = streams(dialect, objects);
    match dialect {
        Dialect::Modern => modern_part(&modern(&contents), 100..1000, &data, &work(&data)),
        Dialect::Legacy => legacy_parts(&legacy(&contents), &data, &work(&data))
            .into_iter()
            .find_map(|(id, shapes)| (id == 7).then_some(shapes))
            .expect("the part"),
    }
}

fn one_sweep(dialect: Dialect, curves: Vec<Vec<u8>>, slots: &[(u32, Slot<'_>)]) -> FeatureObject {
    let objects = [
        profile(dialect, 0.002, curves),
        shape(dialect, slots),
        part(7, 1000),
    ];
    let mut shapes = read(dialect, &objects);
    assert_eq!(shapes.len(), 1, "{dialect:?}");
    shapes.remove(0)
}

fn swept(shape: &Shape) -> Option<&crate::sweep::Swept> {
    match shape {
        Shape::Sweep { swept, .. } => swept.as_ref(),
        _ => None,
    }
}

const DEPTHS: [(u32, Slot<'_>); 3] = [
    (1, Slot::Integer(1)),
    (55, Slot::Lengths(&[0.003])),
    (56, Slot::Lengths(&[0.002])),
];

#[test]
fn an_extruded_shape_gives_its_profile_its_depths_and_its_record() {
    for dialect in DIALECTS {
        let curves = vec![
            rectangle_item(dialect, [0.0, 0.0], [0.05, 0.04]),
            circle_item(dialect, [0.02, 0.01], 0.006),
        ];
        let feature = one_sweep(dialect, curves, &DEPTHS);
        assert_eq!((feature.id, feature.name.as_str()), (12, "H Block3"));
        let record = match dialect {
            Dialect::Modern => RecordKey::End(400),
            Dialect::Legacy => RecordKey::Start(90),
        };
        assert_eq!(feature.record, Some(record));
        let swept = swept(&feature.shape).expect("a sweep");
        assert!(swept.removes);
        assert_eq!(
            swept.extent,
            Extent::Length {
                behind: 2.0,
                ahead: 3.0
            }
        );
        let [Curve::Chain(outline), Curve::Circle { center, radius }] = &swept.profile.curves[..]
        else {
            panic!("a loop and a circle: {:?}", swept.profile.curves);
        };
        assert!(outline.is_closed());
        assert_eq!(outline.segments.len(), 4);
        assert_eq!(outline.segments[1].start, [50.0, 0.0]);
        assert_eq!((*center, *radius), ([20.0, 10.0], 6.0));
        let origin = swept.profile.frame.apply_point(Point3::new(0.0, 0.0, 0.0));
        assert_eq!(origin.expect("finite").get(), Point3::new(0.0, 0.0, 2.0));
    }
}

#[test]
fn a_placement_carries_the_anchor_to_the_placed_frame() {
    for dialect in DIALECTS {
        let curves = vec![circle_item(dialect, [0.0, 0.0], 0.006)];
        let feature = one_sweep(dialect, curves, &DEPTHS);
        let placement = feature.placement.expect("a placement");
        // Less the anchor (10, 0, 0) mm, turned by 90° about z, plus 100 mm.
        let at = placement.apply_point(Point3::new(12.0, 0.0, 0.0));
        let at = at.expect("finite").get();
        assert!(
            at.distance(Point3::new(0.0, 2.0, 100.0)) < 1.0e-9,
            "{dialect:?}: {at:?}"
        );
    }
}

fn matrix_item(rows: [[f64; 4]; 4]) -> Vec<u8> {
    let mut out = table(Dialect::Modern, 19, &[]);
    out.extend(words(&[0; 4]));
    out.extend(rows.iter().flatten().flat_map(|value| value.to_le_bytes()));
    out
}

#[test]
fn a_stored_matrix_must_be_the_placement_of_the_two_tables() {
    let curve = || vec![circle_item(Dialect::Modern, [0.0, 0.0], 0.006)];
    let with = |rows| {
        let mut shape = shape(Dialect::Modern, &DEPTHS);
        shape.items.push((20, matrix_item(rows)));
        let objects = [profile(Dialect::Modern, 0.002, curve()), shape];
        read(Dialect::Modern, &objects).remove(0).placement
    };
    let quarter = |y: f64| {
        with([
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, y, 0.1, 1.0],
        ])
    };
    let expected = Transform::affine([
        [0.0, -1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, -10.0],
        [0.0, 0.0, 1.0, 100.0],
    ]);
    assert_eq!(quarter(-0.01), expected);
    assert_eq!(quarter(-0.011), None, "another translation");
}

#[test]
fn a_shape_of_a_full_turn_is_revolved() {
    for dialect in DIALECTS {
        let curves = || vec![rectangle_item(dialect, [0.0, 0.0], [0.05, 0.04])];
        let turn = |angle| one_sweep(dialect, curves(), &[(37, Slot::Angle(angle))]).shape;
        let full = turn(std::f64::consts::TAU);
        assert_eq!(
            swept(&full).map(|swept| swept.extent),
            Some(Extent::FullTurn)
        );
        let half = turn(std::f64::consts::PI);
        assert_eq!(
            half,
            Shape::Sweep {
                revolved: true,
                swept: None
            }
        );
    }
}

#[test]
fn a_value_without_an_established_meaning_leaves_the_sweep_untyped() {
    let curves = || vec![circle_item(Dialect::Modern, [0.0, 0.0], 0.006)];
    let typed = |extra: &[(u32, Slot<'_>)]| {
        let slots = [&DEPTHS[..], extra].concat();
        let feature = one_sweep(Dialect::Modern, curves(), &slots);
        assert!(matches!(
            feature.shape,
            Shape::Sweep {
                revolved: false,
                ..
            }
        ));
        swept(&feature.shape).is_some()
    };
    assert!(typed(&[(62, Slot::Integer(3)), (75, Slot::Integer(1))]));
    assert!(typed(&[(47, Slot::Unset)]));
    assert!(!typed(&[(62, Slot::Integer(2))]), "another constant");
    assert!(!typed(&[(47, Slot::Angle(0.1))]), "a draft angle");
    let operation = [(1, Slot::Integer(2)), DEPTHS[1], DEPTHS[2]];
    let feature = one_sweep(Dialect::Modern, curves(), &operation);
    assert_eq!(swept(&feature.shape), None, "another operation");
}

#[test]
fn a_shape_with_a_turn_and_a_depth_is_no_sweep() {
    let slots = [DEPTHS[1], (37, Slot::Angle(std::f64::consts::TAU))];
    let curves = vec![circle_item(Dialect::Modern, [0.0, 0.0], 0.006)];
    let feature = one_sweep(Dialect::Modern, curves, &slots);
    assert_eq!(feature.shape, Shape::Other);
}

#[test]
fn curves_keep_their_kind_and_a_curve_that_does_not_read_leaves_the_profile_unread() {
    let dialect = Dialect::Legacy;
    let points = [[0.0, 0.0], [0.01, 0.0]];
    let arc = curve_item(dialect, &points, 0.0, &[1.0, 0.25], 0.0, &[1]);
    let line = curve_item(dialect, &points, 0.0, &[1.0, 0.0], 2.0, &[0]);
    let feature = one_sweep(dialect, vec![arc, line], &DEPTHS);
    let curves = &swept(&feature.shape).expect("a sweep").profile.curves;
    let [Curve::Chain(arc), Curve::Construction { points }] = &curves[..] else {
        panic!("an arc and a construction line: {curves:?}");
    };
    assert_eq!(arc.segments[0].bulge, 0.25);
    assert!(!arc.is_closed());
    assert_eq!(*points, [[0.0, 0.0], [10.0, 0.0]]);

    let points = [[0.0, 0.0], [0.01, 0.0]];
    for (what, curve) in [
        (
            "a radius on a line",
            curve_item(dialect, &points, 0.004, &[1.0, 0.0], 0.0, &[0]),
        ),
        (
            "an edge kind",
            curve_item(dialect, &points, 0.0, &[1.0, 0.0], 0.0, &[2]),
        ),
        (
            "more edges than points",
            curve_item(dialect, &points, 0.0, &[1.0, 0.0], 0.0, &[0, 0]),
        ),
        (
            "a circle of two points",
            curve_item(dialect, &points, 0.004, &[1.0, -1.0], 0.0, &[3]),
        ),
        ("no table", words(&[0, 1, 2, 3])),
    ] {
        let feature = one_sweep(dialect, vec![curve], &DEPTHS);
        assert_eq!(swept(&feature.shape), None, "{what}");
    }
}

#[test]
fn an_edge_treatment_gives_its_kind_and_sizes() {
    for dialect in DIALECTS {
        let slots = [
            (1, Slot::Integer(3)),
            (3, Slot::Lengths(&[0.002])),
            (4, Slot::Lengths(&[0.001])),
        ];
        let blend = Object {
            id: 5,
            name: "Blend1",
            end: 408,
            lead: vec![(13, table(dialect, 17, &slots))],
            items: vec![(5, Vec::new()), (4, Vec::new())],
        };
        let shapes = read(dialect, &[blend, part(7, 1000)]);
        assert_eq!(shapes.len(), 1);
        assert_eq!(
            shapes[0].shape,
            Shape::EdgeTreatment {
                kind: Some(3),
                sizes: [Some(2.0), Some(1.0)]
            }
        );
        assert_eq!(shapes[0].placement, None);
    }
}

#[test]
fn an_edge_treatment_states_no_size_that_it_does_not_store() {
    for dialect in DIALECTS {
        let slots = [(3, Slot::Lengths(&[0.002])), (4, Slot::Unset)];
        let blend = Object {
            id: 5,
            name: "Blend1",
            end: 408,
            lead: vec![(13, table(dialect, 17, &slots))],
            items: vec![(5, Vec::new())],
        };
        let shapes = read(dialect, &[blend, part(7, 1000)]);
        let expected = Shape::EdgeTreatment {
            kind: None,
            sizes: [Some(2.0), None],
        };
        assert_eq!(shapes[0].shape, expected);
    }
}

#[test]
fn shapes_that_repeat_the_same_bytes_stop_at_the_work_of_the_stream() {
    let dialect = Dialect::Modern;
    let curve = vec![circle_item(dialect, [0.0, 0.0], 0.006)];
    let objects = [profile(dialect, 0.0, curve), shape(dialect, &DEPTHS)];
    let (contents, data) = streams(dialect, &objects);
    let objects = modern(&contents);
    let work = work(&data);
    let read = || modern_part(&objects, 0..2000, &data, &work).remove(0).shape;
    let sweeps = std::iter::repeat_with(read)
        .take(4)
        .take_while(|shape| matches!(shape, Shape::Sweep { .. }))
        .count();
    assert_eq!(sweeps, 1);
    assert!(work.exhausted());
}

#[test]
fn each_part_takes_the_shapes_before_it() {
    let dialect = Dialect::Legacy;
    let curve = || vec![circle_item(dialect, [0.0, 0.0], 0.006)];
    let linked = Object {
        lead: Vec::new(),
        id: 13,
        ..shape(dialect, &DEPTHS)
    };
    let objects = [
        profile(dialect, 0.0, curve()),
        shape(dialect, &DEPTHS),
        part(6, 0),
        profile(dialect, 0.0, curve()),
        shape(dialect, &DEPTHS),
        linked,
        part(7, 0),
    ];
    let (contents, data) = streams(dialect, &objects);
    let parts = legacy_parts(&legacy(&contents), &data, &work(&data));
    let ids = |shapes: &[FeatureObject]| shapes.iter().map(|shape| shape.id).collect::<Vec<_>>();
    assert_eq!(parts.len(), 2);
    assert_eq!((parts[0].0, ids(&parts[0].1)), (6, vec![12]));
    assert_eq!((parts[1].0, ids(&parts[1].1)), (7, vec![12, 13]));
    let linked = &parts[1].1[1];
    assert_eq!((&linked.shape, linked.record), (&Shape::Other, None));
}

#[test]
fn a_modern_part_takes_the_shapes_that_end_in_its_child_node() {
    let dialect = Dialect::Modern;
    let curve = || vec![circle_item(dialect, [0.0, 0.0], 0.006)];
    let at = |id, end| Object {
        id,
        end,
        ..shape(dialect, &DEPTHS)
    };
    let objects = [
        profile(dialect, 0.0, curve()),
        at(1, 400),
        profile(dialect, 0.0, curve()),
        at(2, 600),
        part(3, 700),
    ];
    let (contents, data) = streams(dialect, &objects);
    let objects = modern(&contents);
    let ids = |span| {
        modern_part(&objects, span, &data, &work(&data))
            .iter()
            .map(|shape| shape.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(100..500), [1]);
    assert_eq!(ids(500..700), [2], "the part itself is no shape of it");
    assert_eq!(ids(400..600), [0; 0], "the bounds are outside");
}

#[test]
fn damaged_contents_do_not_stop_the_walk() {
    for dialect in DIALECTS {
        let curves = vec![circle_item(dialect, [0.0, 0.0], 0.006)];
        let objects = [
            profile(dialect, 0.0, curves),
            shape(dialect, &DEPTHS),
            part(7, 1000),
        ];
        let (contents, data) = streams(dialect, &objects);
        for end in 0..contents.len() {
            match dialect {
                Dialect::Modern => {
                    modern_part(&modern(&contents[..end]), 0..2000, &data, &work(&data));
                }
                Dialect::Legacy => {
                    legacy_parts(&legacy(&contents[..end]), &data, &work(&data));
                }
            }
        }
        let objects = match dialect {
            Dialect::Modern => modern(&contents),
            Dialect::Legacy => legacy(&contents),
        };
        for end in 0..data.len() {
            match dialect {
                Dialect::Modern => {
                    modern_part(&objects, 0..2000, &data[..end], &work(&data[..end]));
                }
                Dialect::Legacy => {
                    legacy_parts(&objects, &data[..end], &work(&data[..end]));
                }
            }
        }
    }
}

/// A curve item with the numbers of each stored slot.
fn stored_curve(dialect: Dialect, slots: &[(u32, &[f64])], edges: &[u32]) -> Vec<u8> {
    let slots: Vec<_> = slots
        .iter()
        .map(|&(index, values)| (index, Slot::Lengths(values)))
        .collect();
    let mut out = words(&[0, 1]);
    out.extend(table(dialect, 4, &slots));
    out.extend(words(&[u32::try_from(edges.len()).unwrap()]));
    for &kind in edges {
        out.extend(words(&[kind, 3]));
    }
    out.extend(words(&[0]));
    out
}

fn one_curve(dialect: Dialect, item: Vec<u8>) -> Option<Curve> {
    let feature = one_sweep(dialect, vec![item], &DEPTHS);
    swept(&feature.shape).map(|swept| swept.profile.curves[0].clone())
}

#[test]
fn the_radius_of_a_circle_is_the_length_of_its_radius_vector() {
    for dialect in DIALECTS {
        for end in [[0.02, 0.01], [0.023, 0.014]] {
            let item = stored_curve(
                dialect,
                &[
                    (1, &[0.02, end[0]]),
                    (2, &[0.01, end[1]]),
                    (3, &[0.0, 0.003]),
                    (4, &[0.0, 0.004]),
                    (10, &[0.0, 1.0]),
                ],
                &[3],
            );
            let Some(Curve::Circle { center, radius }) = one_curve(dialect, item) else {
                panic!("a circle whose second point is {end:?}");
            };
            assert_eq!(center, [20.0, 10.0]);
            assert!((radius - 5.0).abs() < 1.0e-12, "{radius}");
        }
    }
}

/// Three edges on two perpendicular lines of 10 mm and 6 mm. The second edge
/// starts and ends at the corner.
fn cornered(radius: f64, bulge: f64) -> Vec<u8> {
    stored_curve(
        Dialect::Legacy,
        &[
            (1, &[0.0, 0.01, 0.01, 0.01]),
            (2, &[0.0, 0.0, 0.0, 0.006]),
            (3, &[0.0, 0.0, radius, 0.0]),
            (9, &[1.0, 0.0, 0.0, bulge]),
            (10, &[0.0, 1.0, 0.0, 1.0]),
        ],
        &[0, 7, 0],
    )
}

#[test]
fn an_edge_without_length_rounds_its_corner_by_its_radius() {
    let Some(Curve::Chain(chain)) = one_curve(Dialect::Legacy, cornered(0.002, 0.0)) else {
        panic!("a chain");
    };
    let [first, corner, last] = &chain.segments[..] else {
        panic!("three segments: {chain:?}");
    };
    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) < 1.0e-9;
    assert!(near(first.end, [8.0, 0.0]) && near(corner.start, first.end));
    assert!(near(corner.end, [10.0, 2.0]) && near(last.start, corner.end));
    let arc = corner.arc().expect("an arc");
    assert!(near(arc.center, [8.0, 2.0]), "{arc:?}");
    assert!((arc.radius - 2.0).abs() < 1.0e-9);
}

#[test]
fn a_corner_that_its_radius_does_not_fit_leaves_the_profile_unread() {
    let dialect = Dialect::Legacy;
    assert_eq!(one_curve(dialect, cornered(0.007, 0.0)), None, "too large");
    assert_eq!(one_curve(dialect, cornered(0.002, 0.25)), None, "an arc");
    let last = stored_curve(
        dialect,
        &[
            (1, &[0.0, 0.01, 0.01]),
            (2, &[0.0, 0.0, 0.0]),
            (3, &[0.0, 0.0, 0.002]),
            (10, &[0.0, 1.0, 0.0]),
        ],
        &[0, 7],
    );
    assert_eq!(one_curve(dialect, last), None, "no line after it");
}

#[test]
fn an_edge_without_length_and_radius_is_no_segment() {
    let Some(Curve::Chain(chain)) = one_curve(Dialect::Legacy, cornered(0.0, 0.0)) else {
        panic!("a chain");
    };
    assert_eq!(chain.segments.len(), 2);
    assert_eq!(chain.segments[0].end, chain.segments[1].start);
}

#[test]
fn numbers_after_the_stored_edges_are_no_points() {
    let item = stored_curve(
        Dialect::Legacy,
        &[
            (1, &[0.0, 0.01, 0.01, 0.5, 0.0]),
            (2, &[0.0, 0.0, 0.01, 0.5, 0.0]),
            (3, &[0.0; 5]),
            (9, &[1.0, 0.0, 0.0, 0.25, 0.0]),
            (10, &[0.0, 1.0, 1.0, 1.0, 0.0]),
        ],
        &[0, 0],
    );
    let Some(Curve::Chain(chain)) = one_curve(Dialect::Legacy, item) else {
        panic!("a chain");
    };
    let ends: Vec<_> = chain.segments.iter().map(|segment| segment.end).collect();
    assert_eq!(ends, [[10.0, 0.0], [10.0, 10.0]]);
}

#[test]
fn a_construction_line_of_one_point_leaves_the_profile_unread() {
    let zero = [[0.0, 0.0]; 2];
    let item = curve_item(Dialect::Legacy, &zero, 0.0, &[1.0, 0.0], 2.0, &[0]);
    assert_eq!(one_curve(Dialect::Legacy, item), None);
}

#[test]
fn zero_bytes_and_a_profile_before_a_part_keep_its_shapes() {
    let dialect = Dialect::Legacy;
    let curve = || vec![circle_item(dialect, [0.0, 0.0], 0.006)];
    let zeros = Object {
        id: 0,
        name: "",
        end: 0,
        lead: Vec::new(),
        items: Vec::new(),
    };
    let mut unanchored = profile(dialect, 0.0, curve());
    unanchored.lead.retain(|(kind, _)| *kind != 5);
    let objects = [
        profile(dialect, 0.002, curve()),
        shape(dialect, &DEPTHS),
        zeros,
        unanchored,
        part(7, 1000),
    ];
    let ids: Vec<_> = read(dialect, &objects)
        .iter()
        .map(|shape| shape.id)
        .collect();
    assert_eq!(ids, [12]);
}
