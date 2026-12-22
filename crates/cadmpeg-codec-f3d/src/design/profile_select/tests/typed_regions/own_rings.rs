// SPDX-License-Identifier: Apache-2.0

use super::super::super::own_rings::resolve_group;
use super::*;
use crate::design::profiles::PlanarProfileRef;

const LINEAR_TOLERANCE: f64 = 1.0e-7;
const ANGULAR_TOLERANCE: f64 = 1.0e-9;
/// The selection records of `group` are 10 and 11.
const OLDER: u32 = 3;
const LATER: u32 = 40;

/// A line of the Sketch, or a circle given by its centre and radius.
#[derive(Clone, Copy)]
enum Shape {
    Line((f64, f64), (f64, f64)),
    Circle((f64, f64), f64),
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
    shapes.extend(hole.map(|(shape, _)| (9, shape, OLDER)));
    let mut curves = Vec::new();
    let mut entities = Vec::new();
    for (id, shape, record) in shapes {
        let mut identity = curve(record, id, 0);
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
    let mut selections = [selection(10, 0, 1, true), selection(11, 1, 1, true)];
    for value in &mut selections {
        let region = &mut value.groups[0].region;
        region[0].entries = (0u64..)
            .zip(sides)
            .map(|(k, (id, fields))| entry(id, 548 + 40 * k, fields))
            .collect();
        if let Some((_, fields)) = hole {
            region.push(DesignProfileCurveLoop {
                outer: false,
                entries: vec![entry(9, 548 + 40 * 4 + 5, fields)],
            });
        }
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
        resolve_group(&group(), &resolution, scoped)
    })
    .unwrap();
    own.map(|profile| match profile {
        PlanarProfileRef::SketchRegions { regions, .. } => regions.iter().count(),
        other => panic!("sketch regions: {other:?}"),
    })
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
    for (fields, regions) in [([1, 1, 1], Some(1)), ([1, 1, 2], None), ([1, 2, 2], None)] {
        assert_eq!(
            read_sketch(SIDES, WHOLE_SIDES, Some((hole, fields)), &divider),
            regions,
            "hole fields {fields:?}"
        );
    }
}
