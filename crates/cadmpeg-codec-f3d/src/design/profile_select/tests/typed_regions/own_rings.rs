// SPDX-License-Identifier: Apache-2.0

use super::super::super::own_rings::{resolve_group, OwnRings};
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

#[derive(Debug, PartialEq)]
enum Reading {
    Area { regions: usize, assumed: bool },
    OlderShape,
    Native,
}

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
fn read(sides: [(u64, [u32; 3]); 4], hole: Option<Shape>, extra: &[(Shape, u32)]) -> Reading {
    let placements = [placement()];
    let sketch_id = neutral_sketch_id(&placements[0]);
    let mut shapes = (1u64..)
        .zip(SIDES)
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
        if hole.is_some() {
            region.push(DesignProfileCurveLoop {
                outer: false,
                entries: vec![entry(9, 548 + 40 * 4 + 5, [1, 1, 1])],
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
        resolve_group(&group(), &resolution, &curves, scoped)
    })
    .unwrap();
    match own {
        Some(OwnRings::Area {
            profile: PlanarProfileRef::SketchRegions { regions, .. },
            assumed,
        }) => Reading::Area {
            regions: regions.iter().count(),
            assumed,
        },
        Some(OwnRings::Area { .. }) => panic!("an area of whole sketches"),
        Some(OwnRings::OlderShape) => Reading::OlderShape,
        None => Reading::Native,
    }
}

const WHOLE_SIDES: [(u64, [u32; 3]); 4] = [
    (1, [0, 1, 1]),
    (2, [0, 1, 1]),
    (3, [0, 1, 1]),
    (4, [0, 1, 1]),
];

#[test]
fn an_unlisted_open_curve_does_not_divide_the_stored_ring() {
    for line in [
        Shape::Line((8.0, 0.0), (8.0, 10.0)),
        Shape::Line((8.0, -4.0), (8.0, 14.0)),
        Shape::Line((0.0, 5.0), (8.0, 5.0)),
        Shape::Line((8.0, 0.0), (8.0, -6.0)),
    ] {
        for record in [OLDER, LATER] {
            assert_eq!(
                read(WHOLE_SIDES, None, &[(line, record)]),
                Reading::Area {
                    regions: 1,
                    assumed: false
                }
            );
        }
    }
}

#[test]
fn a_later_closed_shape_makes_no_hole_and_an_older_one_keeps_the_profile_native() {
    let inside = Shape::Circle((14.0, 5.0), 2.0);
    assert_eq!(
        read(WHOLE_SIDES, None, &[(inside, LATER)]),
        Reading::Area {
            regions: 1,
            assumed: false
        }
    );
    assert_eq!(
        read(WHOLE_SIDES, None, &[(inside, OLDER)]),
        Reading::OlderShape
    );
    for outside in [
        Shape::Circle((30.0, 5.0), 2.0),
        Shape::Circle((20.0, 10.0), 4.0),
    ] {
        assert_eq!(
            read(WHOLE_SIDES, None, &[(outside, OLDER)]),
            Reading::Area {
                regions: 1,
                assumed: false
            }
        );
    }
}

#[test]
fn a_ring_with_a_hole_that_an_unlisted_curve_reaches_is_assumed() {
    let hole = Some(Shape::Circle((10.0, 5.0), 2.0));
    for (line, assumed) in [
        (Shape::Line((10.0, 0.0), (10.0, 10.0)), true),
        (Shape::Line((8.0, 0.0), (8.0, -6.0)), false),
        (Shape::Circle((10.0, 5.0), 1.0), false),
    ] {
        assert_eq!(
            read(WHOLE_SIDES, hole, &[(line, LATER)]),
            Reading::Area {
                regions: 1,
                assumed
            }
        );
    }
}

#[test]
fn a_changed_ring_keeps_the_profile_native() {
    let divider = [(Shape::Line((8.0, 0.0), (8.0, 10.0)), LATER)];
    let mut missing = WHOLE_SIDES;
    missing[3].0 = 77;
    assert_eq!(read(missing, None, &divider), Reading::Native);
    let mut pieces = WHOLE_SIDES;
    pieces[0].1 = [0, 1, 2];
    assert_eq!(read(pieces, None, &divider), Reading::Native);
    let mut open = WHOLE_SIDES;
    open[3] = (5, [0, 1, 1]);
    assert_eq!(
        read(open, None, &[(Shape::Line((0.0, 9.0), (0.0, 0.0)), LATER)]),
        Reading::Native
    );
}
