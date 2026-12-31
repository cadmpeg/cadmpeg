// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::transform::Transform;

use super::{
    legacy, legacy_part, modern, modern_part, work, FeatureObject, RecordKey, Shape, SpecialSweep,
};
use crate::legacy::AccessNode;
use crate::shape_fixtures::{
    circle_item, curve_item, frame_item, rectangle_item, streams, table, words, Dialect, Object,
    Slot,
};
use crate::sweep::{Curve, End, Extent};

const DIALECTS: [Dialect; 2] = [Dialect::Modern, Dialect::Legacy];

/// The end of the kernel record and its start.
const RECORD: (u64, u32) = (400, 90);

fn sweep_item(dialect: Dialect, slots: &[(u32, Slot<'_>)], ends: [u32; 2]) -> Vec<u8> {
    let mut out = words(&[1, 1, RECORD.1]);
    // A topology block with bytes of a marker that opens no table.
    out.extend([0xff; 9]);
    out.extend(table(dialect, 13, slots));
    out.extend(words(&[0, 1, 9, 9, ends[0], ends[1]]));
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
        lead: vec![(10, words(&[0])), (14, sweep_item(dialect, slots, [0, 0]))],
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

fn node(id: u32, children: Vec<AccessNode>) -> AccessNode {
    AccessNode {
        id,
        copy_path: Vec::new(),
        children,
    }
}

fn leaves(ids: &[u32]) -> Vec<AccessNode> {
    ids.iter().map(|&id| node(id, Vec::new())).collect()
}

/// The shapes of the part `7`, which all objects before it are.
fn read(dialect: Dialect, objects: &[Object<'_>]) -> Vec<FeatureObject> {
    let (contents, data) = streams(dialect, objects);
    match dialect {
        Dialect::Modern => modern_part(&modern(&contents), 100..1000, &data, &work(&data)),
        Dialect::Legacy => {
            let shapes: Vec<u32> = objects
                .iter()
                .map(|object| object.id)
                .filter(|id| ![0, 7].contains(id))
                .collect();
            let part = node(7, leaves(&shapes));
            legacy_part(&legacy(&contents), &part, &data, &work(&data))
        }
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
                behind: End::At(2.0),
                ahead: End::At(3.0)
            }
        );
        let [Curve::Chain(outline), Curve::Circle {
            center,
            radius,
            construction: false,
        }] = &swept.profile.curves[..]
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
fn a_shape_with_a_turn_is_revolved() {
    for dialect in DIALECTS {
        let curves = || vec![rectangle_item(dialect, [0.0, 0.0], [0.05, 0.04])];
        let turn = |angle| one_sweep(dialect, curves(), &[(37, Slot::Angle(angle))]).shape;
        for angle in [std::f64::consts::TAU, 0.75] {
            let shape = turn(angle);
            assert!(matches!(shape, Shape::Sweep { revolved: true, .. }));
            assert_eq!(
                swept(&shape).map(|swept| swept.extent),
                Some(Extent::Turn(angle))
            );
        }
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
    assert!(!typed(&[(38, Slot::Lengths(&[0.001]))]), "a shell slot");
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
fn a_part_takes_the_shapes_of_its_node_in_the_scene_tree() {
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
    let objects = legacy(&contents);
    let shapes = |part: &AccessNode| legacy_part(&objects, part, &data, &work(&data));
    let ids = |part: &AccessNode| {
        shapes(part)
            .iter()
            .map(|shape| shape.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&node(6, leaves(&[12]))), [12]);
    let link = |copy_path: &[u32]| {
        let mut children = leaves(&[13, 12]);
        children[0].copy_path = copy_path.to_vec();
        node(7, children)
    };
    assert_eq!(ids(&link(&[7, 12])), [12, 13], "the stored order");
    let linked = |copy_path: &[u32]| shapes(&link(copy_path)).remove(1);
    let shape = linked(&[7, 12]);
    assert_eq!((&shape.shape, shape.record), (&Shape::Other, None));
    assert_eq!(shape.source, Some(12));
    assert_eq!(linked(&[6, 12]).source, None, "a shape of another part");
    assert_eq!(linked(&[]).source, None);
    assert_eq!(ids(&node(7, leaves(&[12]))), [0; 0], "an object too many");
    assert_eq!(ids(&node(7, leaves(&[12, 13, 14]))), [0; 0]);
    assert_eq!(ids(&node(7, leaves(&[12, 13, 13]))), [0; 0]);
    assert_eq!(ids(&node(8, Vec::new())), [0; 0], "no object");
}

#[test]
fn a_part_in_a_part_is_one_shape_and_keeps_its_own_shapes() {
    let dialect = Dialect::Legacy;
    let curve = || vec![circle_item(dialect, [0.0, 0.0], 0.006)];
    let at = |id| Object {
        id,
        ..shape(dialect, &DEPTHS)
    };
    let inner = Object {
        items: shape(dialect, &DEPTHS).items,
        ..part(5, 0)
    };
    let objects = [
        profile(dialect, 0.0, curve()),
        at(12),
        profile(dialect, 0.0, curve()),
        at(13),
        inner,
        profile(dialect, 0.0, curve()),
        at(14),
        part(7, 0),
    ];
    let (contents, data) = streams(dialect, &objects);
    let children = vec![node(14, Vec::new()), node(5, leaves(&[12, 13]))];
    let tree = node(7, children);
    let shapes = legacy_part(&legacy(&contents), &tree, &data, &work(&data));
    let [inner, last] = &shapes[..] else {
        panic!("two shapes: {shapes:?}");
    };
    assert_eq!((inner.id, last.id), (5, 14));
    assert_eq!(inner.shape, Shape::Part);
    assert_eq!(inner.record, Some(RecordKey::Start(300)));
    assert_eq!(inner.placement, last.placement);
    assert!(inner.placement.is_some());
}

#[test]
fn a_sweep_end_through_the_part_has_no_length() {
    for dialect in DIALECTS {
        for (kinds, [ahead, behind]) in [
            ([1, 0], [End::ThroughAll, End::At(2.0)]),
            ([0, 1], [End::At(3.0), End::ThroughAll]),
        ] {
            let curve = vec![circle_item(dialect, [0.0, 0.0], 0.006)];
            let mut shape = shape(dialect, &DEPTHS);
            shape.lead[1].1 = sweep_item(dialect, &DEPTHS, kinds);
            let objects = [profile(dialect, 0.0, curve), shape, part(7, 1000)];
            let feature = read(dialect, &objects).remove(0);
            assert_eq!(
                swept(&feature.shape).map(|swept| swept.extent),
                Some(Extent::Length { behind, ahead }),
                "{kinds:?}"
            );
        }
        let curve = vec![circle_item(dialect, [0.0, 0.0], 0.006)];
        let mut shape = shape(dialect, &DEPTHS);
        shape.lead[1].1 = sweep_item(dialect, &DEPTHS, [2, 0]);
        let objects = [profile(dialect, 0.0, curve), shape, part(7, 1000)];
        let feature = read(dialect, &objects).remove(0);
        assert_eq!(
            feature.shape,
            Shape::Sweep {
                revolved: false,
                swept: None,
                special: Some(SpecialSweep::UpToFace { removes: true }),
            }
        );
    }
}

#[test]
fn a_negative_draft_angle_leans_the_sides_to_the_material() {
    for dialect in DIALECTS {
        let draft = |slots: &[(u32, Slot<'_>)]| {
            let curve = vec![circle_item(dialect, [0.0, 0.0], 0.006)];
            let feature = one_sweep(dialect, curve, slots);
            swept(&feature.shape).map(|swept| swept.draft)
        };
        let drafted = [&DEPTHS[..], &[(47, Slot::Angle(-0.1))]].concat();
        assert_eq!(draft(&drafted), Some(0.1));
        assert_eq!(draft(&DEPTHS), Some(0.0));
        let turned = [(37, Slot::Angle(1.0)), (47, Slot::Angle(-0.1))];
        assert_eq!(draft(&turned), None, "a revolution");
    }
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
    let tree = node(7, leaves(&[12]));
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
                    legacy_part(&legacy(&contents[..end]), &tree, &data, &work(&data));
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
                    legacy_part(&objects, &tree, &data[..end], &work(&data[..end]));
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
            let Some(Curve::Circle { center, radius, .. }) = one_curve(dialect, item) else {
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
fn a_construction_line_of_one_point_is_no_curve() {
    let zero = [[0.0, 0.0]; 2];
    let item = curve_item(Dialect::Legacy, &zero, 0.0, &[1.0, 0.0], 2.0, &[0]);
    let Some(Curve::Chain(chain)) = one_curve(Dialect::Legacy, item) else {
        panic!("an empty chain");
    };
    assert!(chain.segments.is_empty());
}

#[test]
fn a_legacy_circle_with_the_code_of_a_guide_is_construction() {
    for (dialect, code, expected) in [
        (Dialect::Legacy, 0.0, false),
        (Dialect::Legacy, 1.0, true),
        (Dialect::Modern, 1.0, false),
    ] {
        let points = [[0.0, 0.0]; 2];
        let item = curve_item(dialect, &points, 0.004, &[1.0, -1.0], code, &[3]);
        let Some(Curve::Circle { construction, .. }) = one_curve(dialect, item) else {
            panic!("a circle");
        };
        assert_eq!(construction, expected, "{dialect:?} {code}");
    }
}

/// A square of 10 mm whose stored chain has the rounded corner `at` its start
/// or at its end.
fn rounded_square(at_start: bool) -> Vec<u8> {
    let square = [[0.01, 0.0], [0.01, 0.01], [0.0, 0.01], [0.0, 0.0]];
    let mut points = vec![[0.0, 0.0]];
    points.extend(square);
    let (corner, edges) = if at_start {
        (1, [7, 0, 0, 0, 0])
    } else {
        (5, [0, 0, 0, 0, 7])
    };
    points.insert(corner, [0.0, 0.0]);
    let column = |axis: usize| points.iter().map(|point| point[axis]).collect::<Vec<_>>();
    let mut radii = [0.0; 6];
    radii[corner] = 0.002;
    stored_curve(
        Dialect::Legacy,
        &[
            (1, &column(0)),
            (2, &column(1)),
            (3, &radii),
            (9, &[0.0; 6]),
            (10, &[0.0; 6]),
        ],
        &edges,
    )
}

#[test]
fn a_corner_at_the_ends_of_a_closed_chain_rounds_its_last_and_first_line() {
    for at_start in [true, false] {
        let Some(Curve::Chain(chain)) = one_curve(Dialect::Legacy, rounded_square(at_start)) else {
            panic!("a chain");
        };
        assert!(chain.is_closed(), "{at_start}: {chain:?}");
        assert_eq!(chain.segments.len(), 5);
        let arcs: Vec<_> = chain
            .segments
            .iter()
            .filter_map(crate::sweep::Segment::arc)
            .collect();
        let [arc] = &arcs[..] else {
            panic!("one arc: {arcs:?}");
        };
        let [x, y] = arc.center;
        assert!((x - 2.0).hypot(y - 2.0) < 1.0e-9, "{arc:?}");
    }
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

fn item_with_table(kind: u32, slots: &[(u32, Slot<'_>)], tail: &[u32]) -> Vec<u8> {
    let mut out = words(&[1, 1, RECORD.1]);
    out.extend([0xff; 9]);
    out.extend(table(Dialect::Legacy, kind, slots));
    out.extend(words(tail));
    out
}

fn legacy_shape_with_item<'a>(id: u32, item_kind: u16, body: Vec<u8>) -> Object<'a> {
    let identity = |kind| frame_item(Dialect::Legacy, kind, [0.0; 3], [0.0, 0.0, 1.0], 0.0);
    Object {
        id,
        name: "Shape",
        end: RECORD.0,
        lead: vec![(10, words(&[0])), (item_kind, body)],
        items: vec![(5, identity(5)), (4, identity(6))],
    }
}

#[test]
fn loft_item_parses_record_and_boolean_sense() {
    let cases = [
        (item_with_table(14, &[], &[0, 1, 1]), Some(false)),
        (
            item_with_table(14, &[(1, Slot::Integer(1))], &[0, 1, 1]),
            Some(true),
        ),
        (
            item_with_table(14, &[(1, Slot::Integer(2))], &[0, 1, 1]),
            None,
        ),
        (
            item_with_table(14, &[(1, Slot::Lengths(&[1.0]))], &[0, 1, 1]),
            None,
        ),
        (words(&[1, 1, RECORD.1]), None),
    ];
    for (body, expected) in cases {
        let objects = [legacy_shape_with_item(8, 30, body), part(7, 1000)];
        let shapes = read(Dialect::Legacy, &objects);
        assert_eq!(shapes.len(), 1);
        assert_eq!(
            shapes[0].record,
            Some(RecordKey::Start(usize::try_from(RECORD.1).unwrap()))
        );
        assert_eq!(shapes[0].shape, Shape::Loft { removes: expected });
    }
}

#[test]
fn shell_item_parses_record_and_wall_thickness() {
    let cases = [
        (
            item_with_table(
                50,
                &[(1, Slot::Integer(1)), (57, Slot::Lengths(&[0.001]))],
                &[1, 11],
            ),
            Some(1.0),
        ),
        (
            item_with_table(
                50,
                &[(1, Slot::Integer(1)), (57, Slot::Lengths(&[0.0]))],
                &[1, 11],
            ),
            None,
        ),
        (
            item_with_table(50, &[(1, Slot::Integer(1)), (57, Slot::Unset)], &[1, 11]),
            None,
        ),
        (
            item_with_table(50, &[(57, Slot::Lengths(&[0.001]))], &[1, 11]),
            None,
        ),
        (words(&[1, 1, RECORD.1]), None),
    ];
    for (body, expected) in cases {
        let objects = [legacy_shape_with_item(3, 32, body), part(7, 1000)];
        let shapes = read(Dialect::Legacy, &objects);
        assert_eq!(shapes.len(), 1);
        assert_eq!(
            shapes[0].record,
            Some(RecordKey::Start(usize::try_from(RECORD.1).unwrap()))
        );
        assert_eq!(
            shapes[0].shape,
            Shape::Shell {
                thickness: expected,
            }
        );
    }
}

#[test]
fn up_to_face_and_hollow_sweeps_parse_special_metadata() {
    // Extrude with end kind 2 (up-to-face) ahead and distance behind.
    let mut up_to_face = legacy_shape_with_item(
        2,
        14,
        sweep_item(Dialect::Legacy, &[(55, Slot::Lengths(&[0.01]))], [2, 0]),
    );
    up_to_face.name = "Cut";
    let objects = [up_to_face, part(7, 1000)];
    let shapes = read(Dialect::Legacy, &objects);
    assert_eq!(
        shapes[0].shape,
        Shape::Sweep {
            revolved: false,
            swept: None,
            special: Some(SpecialSweep::UpToFace { removes: false }),
        }
    );

    // Cut with end kind 2 on both ends.
    let both = legacy_shape_with_item(
        3,
        14,
        sweep_item(
            Dialect::Legacy,
            &[(1, Slot::Integer(1)), (55, Slot::Lengths(&[0.02]))],
            [2, 2],
        ),
    );
    let shapes = read(Dialect::Legacy, &[both, part(7, 1000)]);
    assert_eq!(
        shapes[0].shape,
        Shape::Sweep {
            revolved: false,
            swept: None,
            special: Some(SpecialSweep::UpToFace { removes: true }),
        }
    );

    // Unknown end kind (> 2) leaves special unset.
    let unknown_end = legacy_shape_with_item(
        4,
        14,
        sweep_item(Dialect::Legacy, &[(55, Slot::Lengths(&[0.01]))], [3, 0]),
    );
    let shapes = read(Dialect::Legacy, &[unknown_end, part(7, 1000)]);
    assert_eq!(
        shapes[0].shape,
        Shape::Sweep {
            revolved: false,
            swept: None,
            special: None,
        }
    );

    // Hollow revolved sweep with slot 13 in 1..=3 and positive slot 14 (metres -> mm).
    let hollow = legacy_shape_with_item(
        5,
        14,
        sweep_item(
            Dialect::Legacy,
            &[
                (13, Slot::Integer(1)),
                (14, Slot::Lengths(&[0.004])),
                (37, Slot::Angle(std::f64::consts::TAU)),
                (38, Slot::Integer(1)),
            ],
            [0, 0],
        ),
    );
    let shapes = read(Dialect::Legacy, &[hollow, part(7, 1000)]);
    assert_eq!(
        shapes[0].shape,
        Shape::Sweep {
            revolved: true,
            swept: None,
            special: Some(SpecialSweep::Hollow {
                removes: false,
                thickness: 4.0,
            }),
        }
    );

    // Hollow sweep with invalid mode (4) or non-positive thickness (0.0) stays unrecognized.
    for slots in [
        &[
            (13, Slot::Integer(4)),
            (14, Slot::Lengths(&[0.004])),
            (55, Slot::Lengths(&[0.01])),
        ][..],
        &[
            (13, Slot::Integer(2)),
            (14, Slot::Lengths(&[0.0])),
            (55, Slot::Lengths(&[0.01])),
        ][..],
        &[
            (13, Slot::Integer(2)),
            (14, Slot::Unset),
            (55, Slot::Lengths(&[0.01])),
        ][..],
        &[
            (1, Slot::Integer(2)),
            (13, Slot::Integer(1)),
            (14, Slot::Lengths(&[0.004])),
            (55, Slot::Lengths(&[0.01])),
        ][..],
    ] {
        let bad = legacy_shape_with_item(6, 14, sweep_item(Dialect::Legacy, slots, [0, 0]));
        let shapes = read(Dialect::Legacy, &[bad, part(7, 1000)]);
        assert_eq!(
            shapes[0].shape,
            Shape::Sweep {
                revolved: false,
                swept: None,
                special: None,
            }
        );
    }
}

#[test]
fn legacy_linked_group_uses_unique_sibling_when_anchor_has_no_record() {
    let part_id = 7;
    let empty_shape = |id| Object {
        id,
        name: "Linked",
        end: 0,
        lead: Vec::new(),
        items: vec![
            (
                4,
                frame_item(Dialect::Legacy, 6, [0.0; 3], [0.0, 0.0, 1.0], 0.0),
            ),
            (
                5,
                frame_item(Dialect::Legacy, 5, [0.0; 3], [0.0, 0.0, 1.0], 0.0),
            ),
        ],
    };
    let objects = [
        legacy_shape_with_item(
            1,
            14,
            sweep_item(Dialect::Legacy, &[(55, Slot::Lengths(&[0.01]))], [0, 0]),
        ),
        empty_shape(6),
        legacy_shape_with_item(
            3,
            14,
            sweep_item(Dialect::Legacy, &[(55, Slot::Lengths(&[0.01]))], [0, 0]),
        ),
        empty_shape(4),
        empty_shape(5),
        part(part_id, 1000),
    ];
    let (contents, data) = streams(Dialect::Legacy, &objects);
    let items = legacy(&contents);
    let node = AccessNode {
        id: part_id,
        copy_path: Vec::new(),
        children: vec![
            AccessNode {
                id: 1,
                copy_path: Vec::new(),
                children: Vec::new(),
            },
            AccessNode {
                id: 6,
                copy_path: Vec::new(),
                children: Vec::new(),
            },
            AccessNode {
                id: 3,
                copy_path: vec![part_id, 6],
                children: Vec::new(),
            },
            AccessNode {
                id: 4,
                copy_path: vec![part_id, 6],
                children: Vec::new(),
            },
            AccessNode {
                id: 5,
                copy_path: vec![part_id, 6],
                children: Vec::new(),
            },
        ],
    };
    let shapes = legacy_part(&items, &node, &data, &work(&data));
    assert_eq!(
        shapes
            .iter()
            .map(|shape| (shape.id, shape.source))
            .collect::<Vec<_>>(),
        vec![
            (1, None),
            (6, Some(3)),
            (3, None),
            (4, Some(3)),
            (5, Some(3))
        ]
    );

    // Ambiguous group (two siblings with records referencing the same recordless
    // anchor) falls back to the raw anchor id instead of guessing.
    let ambig_objects = [
        legacy_shape_with_item(
            1,
            14,
            sweep_item(Dialect::Legacy, &[(55, Slot::Lengths(&[0.01]))], [0, 0]),
        ),
        empty_shape(6),
        legacy_shape_with_item(
            3,
            14,
            sweep_item(Dialect::Legacy, &[(55, Slot::Lengths(&[0.01]))], [0, 0]),
        ),
        legacy_shape_with_item(
            4,
            14,
            sweep_item(Dialect::Legacy, &[(55, Slot::Lengths(&[0.02]))], [0, 0]),
        ),
        empty_shape(5),
        part(part_id, 1000),
    ];
    let (contents, data) = streams(Dialect::Legacy, &ambig_objects);
    let items = legacy(&contents);
    let shapes = legacy_part(&items, &node, &data, &work(&data));
    assert_eq!(
        shapes
            .iter()
            .map(|shape| (shape.id, shape.source))
            .collect::<Vec<_>>(),
        vec![(1, None), (6, None), (3, None), (4, None), (5, Some(6))]
    );
}
