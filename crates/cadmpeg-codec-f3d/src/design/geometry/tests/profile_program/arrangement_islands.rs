// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::units::{FinitePoint2, UnitVector2};

fn selection(
    sketch: &Sketch,
    entities: &[SketchEntity],
    rings: &[Vec<(&SketchEntity, bool)>],
) -> super::super::super::MemberRingRegions {
    member_selection(sketch, entities, rings).expect("selected rings")
}

fn face_with(
    faces: &[super::super::super::SketchArrangementFace],
    curve: &SketchEntity,
) -> Option<usize> {
    let face = faces
        .iter()
        .find(|face| face.ring.curves().any(|candidate| candidate == curve.id()))
        .expect("the face");
    face.holes.as_ref().map(Vec::len)
}

fn all_faces(
    sketch: &Sketch,
    entities: &[SketchEntity],
) -> Vec<super::super::super::SketchArrangementFace> {
    crate::test_support::with_decode_context(|ctx| {
        super::super::super::curve_arrangement_faces(
            sketch,
            entities,
            PROFILE_PROGRAM_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
            true,
        )
    })
    .unwrap()
    .expect("the arrangement")
}

fn outside_curve(
    sketch: &SketchId,
    name: &str,
    center: (f64, f64),
    reach: (f64, f64),
) -> SketchEntity {
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

    let corner = |u: f64, v: f64| Point2::new(center.0 + u * reach.0, center.1 + v * reach.1);
    let curve = PcurveNurbs::from_lanes(
        2,
        vec![-2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
        vec![
            corner(-1.0, -1.0),
            corner(1.0, -1.0),
            corner(1.0, 1.0),
            corner(-1.0, 1.0),
            corner(-1.0, -1.0),
            corner(1.0, -1.0),
        ],
        None,
        true,
    )
    .unwrap();
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
        sketch.clone(),
        SketchGeometry::Curve(PlanarCurve::Nurbs(curve)),
    )
}

#[test]
fn an_outside_curve_leaves_counted_members_without_a_region() {
    let id = SketchId::mint("synthetic:test:id#curve-island").unwrap();
    let outer = rectangle(&id, "outer", (0.0, 0.0), (40.0, 30.0));
    let sketch = sketch_with_loops(id.clone(), &[&outer]);
    let mut entities = outer.clone();
    entities.push(outside_curve(&id, "outside", (20.0, 15.0), (6.0, 3.0)));
    assert_eq!(
        member_regions(&sketch, &entities, &[ring(&outer, false)]),
        None
    );
}

fn large_curve(sketch: &SketchId, center: (f64, f64)) -> SketchEntity {
    outside_curve(sketch, "large-curve", center, (6.0, 3.0))
}

#[test]
fn an_outside_curve_beside_the_selected_face_keeps_the_selection() {
    let id = SketchId::mint("synthetic:test:id#curve-far").unwrap();
    let outer = rectangle(&id, "outer", (0.0, 0.0), (40.0, 30.0));
    let sketch = sketch_with_loops(id.clone(), &[&outer]);
    let rings = [ring(&outer, false)];
    let mut far = outer.clone();
    far.push(large_curve(&id, (100.0, 100.0)));
    let (exterior, holes) = single_region(&sketch, &far, &rings);
    assert_eq!(exterior.len(), 4);
    assert!(holes.is_empty());
    assert!(!selection(&sketch, &far, &rings)
        .assumptions
        .holds(RingAssumptions::ISLAND_ABSENCE));
    let mut near = outer.clone();
    near.push(large_curve(&id, (45.0, 15.0)));
    assert!(
        selection(&sketch, &near, &rings)
            .assumptions
            .holds(RingAssumptions::ISLAND_ABSENCE),
        "the face cannot exclude the curve"
    );
    let mut turned = outer.clone();
    turned.push(outside_curve(&id, "turned", (44.0, 15.0), (3.0, 6.0)));
    assert!(!selection(&sketch, &turned, &rings)
        .assumptions
        .holds(RingAssumptions::ISLAND_ABSENCE));
    let mut unbounded = outer.clone();
    unbounded.push(SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#far-reference").unwrap(),
        id,
        SketchGeometry::Curve(PlanarCurve::InfiniteLine {
            through: FinitePoint2::new(Point2::new(100.0, 100.0)).unwrap(),
            direction: UnitVector2::new([1.0, 0.0]).unwrap(),
        }),
    ));
    assert!(
        selection(&sketch, &unbounded, &rings)
            .assumptions
            .holds(RingAssumptions::ISLAND_ABSENCE),
        "a reference line has no box"
    );
}

#[test]
fn a_split_ring_states_that_a_possible_island_is_assumed_absent() {
    let id = SketchId::mint("synthetic:test:id#split-near").unwrap();
    let outer = rectangle(&id, "outer", (0.0, 0.0), (40.0, 30.0));
    let sketch = sketch_with_loops(id.clone(), &[&outer]);
    let ids = outer
        .iter()
        .map(|entity| entity.id().clone())
        .collect::<Vec<_>>();
    let rings = [super::super::super::SplitMemberRing {
        concrete: ids[1..].to_vec(),
        split_carriers: vec![vec![ids[0].clone()]],
    }];
    let select = |center| {
        let mut entities = outer.clone();
        entities.push(large_curve(&id, center));
        crate::test_support::with_decode_context(|ctx| {
            super::super::super::arrangement_regions_matching_split_rings(
                &sketch,
                &entities,
                &rings,
                &[entities[4].id().clone()].into(),
                PROFILE_PROGRAM_TOLERANCE,
                &ProfileGeometryWork::new(),
                ctx,
            )
        })
        .unwrap()
        .expect("the split ring")
    };
    let (far, assumed) = select((100.0, 100.0));
    assert_eq!((far.len(), assumed), (1, RingAssumptions::NONE));
    let (near, assumed) = select((45.0, 15.0));
    assert_eq!(near, far);
    assert_eq!(assumed, RingAssumptions::ISLAND_ABSENCE);
}

fn tiny_curve(sketch: &SketchId, center: (f64, f64)) -> SketchEntity {
    outside_curve(sketch, "tiny-curve", center, (3.0e-5, 2.0e-5))
}

#[test]
fn an_outside_curve_beyond_the_sampled_bounds_of_a_curved_face_is_found_by_the_exact_arc() {
    let id = SketchId::mint("synthetic:test:id#d-face").unwrap();
    let point = |degrees: f64| {
        let angle = degrees.to_radians();
        (10.0 * angle.cos(), 10.0 * angle.sin())
    };
    for (start, extreme) in [(-80.507_812_5, (10.0, 0.0)), (99.492_187_5, (-10.0, 0.0))] {
        let arc = SketchEntity::new(
            SketchEntityId::mint("synthetic:test:id#d-arc").unwrap(),
            id.clone(),
            SketchGeometry::arc(
                Point2::new(0.0, 0.0),
                Length::new(10.0).unwrap(),
                Angle::new(f64::to_radians(start)).unwrap(),
                Angle::new(f64::to_radians(start + 180.0)).unwrap(),
            )
            .unwrap(),
        );
        let (top, bottom) = (point(start + 180.0), point(start));
        let middle = (
            f64::midpoint(top.0, bottom.0),
            f64::midpoint(top.1, bottom.1),
        );
        let upper = line_entity(&id, "d-upper", top, middle);
        let lower = line_entity(&id, "d-lower", middle, bottom);
        let curves = vec![arc.clone(), upper.clone(), lower.clone()];
        let sketch = sketch_with_loops(id.clone(), &[&curves]);
        let rings = [vec![(&arc, false), (&upper, false), (&lower, false)]];
        let (exterior, holes) = single_region(&sketch, &curves, &rings);
        assert_eq!(exterior.len(), 3, "arc from {start} degrees");
        assert!(holes.is_empty());
        for center in [(3.0 * extreme.0, 0.0), (0.8 * extreme.0, 8.0)] {
            let mut beside = curves.clone();
            beside.push(tiny_curve(&id, center));
            assert!(
                !selection(&sketch, &beside, &rings)
                    .assumptions
                    .holds(RingAssumptions::ISLAND_ABSENCE),
                "curve at {center:?}"
            );
        }
        let mut inside = curves.clone();
        inside.push(tiny_curve(&id, (0.999_99 * extreme.0, 0.0)));
        assert_eq!(
            member_regions(&sketch, &inside, &rings),
            None,
            "the face holds an island that no ring names"
        );
        let mut straddling = curves.clone();
        straddling.push(tiny_curve(&id, extreme));
        let (exterior, holes) = single_region(&sketch, &straddling, &rings);
        assert_eq!(exterior.len(), 3, "arc from {start} degrees");
        assert!(holes.is_empty());
        assert!(
            selection(&sketch, &straddling, &rings)
                .assumptions
                .holds(RingAssumptions::ISLAND_ABSENCE),
            "arc from {start} degrees"
        );
    }
}
#[test]
fn the_innermost_container_holds_the_island() {
    let id = SketchId::mint("synthetic:test:id#nested-disks").unwrap();
    let circle = |name: &str, radius: f64| {
        SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
            id.clone(),
            SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(radius).unwrap()).unwrap(),
        )
    };
    let square = rectangle(&id, "core", (-1.0, -1.0), (1.0, 1.0));
    let inner_disk = |inner_radius: f64, outer_radius: f64| {
        let inner = circle("inner-disk", inner_radius);
        let outer = circle("outer-disk", outer_radius);
        let mut entities = vec![inner.clone(), outer.clone()];
        entities.extend(square.iter().cloned());
        let sketch = sketch_with_loops(
            id.clone(),
            &[
                std::slice::from_ref(&inner),
                std::slice::from_ref(&outer),
                &square,
            ],
        );
        face_with(&all_faces(&sketch, &entities), &inner)
    };
    assert_eq!(inner_disk(10.0, 13.0), Some(1));
    assert_eq!(inner_disk(10.0, 10.1), Some(1), "a thin wall still nests");
    assert_eq!(inner_disk(1.0e4, 1.0e4 + 0.15), Some(1));
}
#[test]
fn an_island_near_a_face_boundary_takes_the_side_its_pieces_give() {
    let id = SketchId::mint("synthetic:test:id#near-island").unwrap();
    let disk = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#disk").unwrap(),
        id.clone(),
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(1.0e4).unwrap()).unwrap(),
    );
    let faces = |island: &[SketchEntity]| {
        let mut entities = vec![disk.clone()];
        entities.extend(island.iter().cloned());
        let sketch = sketch_with_loops(id.clone(), &[std::slice::from_ref(&disk), island]);
        all_faces(&sketch, &entities)
    };
    let inside = rectangle(&id, "near", (9_999.85, -0.005), (9_999.86, 0.005));
    assert_eq!(face_with(&faces(&inside), &disk), Some(1));
    let frame = rectangle(&id, "frame", (-2.0e4, -2.0e4), (2.0e4, 2.0e4));
    let outside = rectangle(&id, "outside", (10_000.14, -0.005), (10_000.15, 0.005));
    let mut framed = frame.clone();
    framed.extend(outside.iter().cloned());
    let arranged = faces(&framed);
    assert_eq!(face_with(&arranged, &frame[0]), Some(2));
    assert_eq!(face_with(&arranged, &disk), Some(0));

    let small = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#small-disk").unwrap(),
        id.clone(),
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(10.0).unwrap()).unwrap(),
    );
    let tip = (0.0, 10.0 - 5.0e-8);
    let triangle = vec![
        line_entity(&id, "tip-left", (-1.0, 9.0), tip),
        line_entity(&id, "tip-right", tip, (1.0, 9.0)),
        line_entity(&id, "tip-back", (1.0, 9.0), (-1.0, 9.0)),
    ];
    let mut entities = vec![small.clone()];
    entities.extend(triangle.iter().cloned());
    let sketch = sketch_with_loops(id.clone(), &[std::slice::from_ref(&small), &triangle]);
    assert_eq!(face_with(&all_faces(&sketch, &entities), &small), Some(0));

    let mut entities = vec![disk.clone()];
    entities.extend(outside.iter().cloned());
    let sketch = sketch_with_loops(id.clone(), &[std::slice::from_ref(&disk), &outside]);
    let found = crate::test_support::with_decode_context(|ctx| {
        super::super::super::arrangement_region_matching_curve_program(
            &sketch,
            &entities,
            std::slice::from_ref(disk.id()),
            PROFILE_PROGRAM_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
    .expect("the disk region");
    assert!(!found.island_absence_assumed);
}
#[test]
fn an_outside_curve_clear_of_the_exact_face_box_keeps_the_selection() {
    let id = SketchId::mint("synthetic:test:id#upper-half").unwrap();
    let disk = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#half-disk").unwrap(),
        id.clone(),
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(10.0).unwrap()).unwrap(),
    );
    let diameter = line_entity(&id, "diameter", (-10.0, 0.0), (10.0, 0.0));
    let outside = |center: (f64, f64)| outside_curve(&id, "clear", center, (0.01, 0.005));
    let curves = vec![disk.clone(), diameter.clone()];
    let sketch = sketch_with_loops(id.clone(), &[&curves]);
    let ring = [vec![(&disk, false), (&diameter, false)]];
    let (exterior, _) = single_region(&sketch, &curves, &ring);
    assert_eq!(exterior.len(), 2);
    for center in [(10.04, 0.0), (0.0, -5.0)] {
        let mut with_curve = curves.clone();
        with_curve.push(outside(center));
        assert!(
            !selection(&sketch, &with_curve, &ring)
                .assumptions
                .holds(RingAssumptions::ISLAND_ABSENCE),
            "curve at {center:?}"
        );
    }
}

#[test]
fn a_point_beside_an_exact_edge_of_a_face_with_a_curved_edge_selects_the_face() {
    use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};

    let id = SketchId::mint("synthetic:test:id#nurbs-top").unwrap();
    let top = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#nurbs-top-curve").unwrap(),
        id.clone(),
        SketchGeometry::Curve(PlanarCurve::Nurbs(
            PcurveNurbs::new(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                PcurveNurbsPoles::from_lanes(
                    vec![
                        Point2::new(100.0, 10.0),
                        Point2::new(50.0, 12.0),
                        Point2::new(0.0, 10.0),
                    ],
                    None,
                )
                .unwrap(),
                false,
            )
            .unwrap(),
        )),
    );
    let entities = vec![
        line_entity(&id, "nurbs-bottom", (0.0, 0.0), (100.0, 0.0)),
        line_entity(&id, "nurbs-right", (100.0, 0.0), (100.0, 10.0)),
        top,
        line_entity(&id, "nurbs-left", (0.0, 10.0), (0.0, 0.0)),
    ];
    let sketch = sketch_with_loops(id, &[&entities]);
    let region = crate::test_support::with_decode_context(|ctx| {
        super::super::super::arrangement_region_containing_points(
            &sketch,
            &entities,
            &[Point2::new(50.0, 0.1)],
            PROFILE_PROGRAM_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
    .expect("the face");
    assert!(!region.polyline_side_assumed);
    let region = crate::test_support::with_decode_context(|ctx| {
        super::super::super::arrangement_region_containing_points(
            &sketch,
            &entities,
            &[Point2::new(1.0e-5, 10.0 + 1.5e-7)],
            PROFILE_PROGRAM_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
    .expect("the face");
    assert!(region.polyline_side_assumed);
    let above = crate::test_support::with_decode_context(|ctx| {
        super::super::super::arrangement_region_containing_points(
            &sketch,
            &entities,
            &[Point2::new(1.0e-5, 10.0 + 6.0e-7)],
            PROFILE_PROGRAM_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap();
    assert!(above.is_none(), "2e-7 above the top");
}

#[test]
fn a_point_between_an_arc_and_its_polyline_selects_the_face_the_arc_bounds() {
    let id = SketchId::mint("synthetic:test:id#bulge").unwrap();
    let radius = 200.0_f64.sqrt();
    let arc = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#bulge-arc").unwrap(),
        id.clone(),
        SketchGeometry::arc(
            Point2::new(0.0, 10.0),
            Length::new(radius).unwrap(),
            Angle::new(-std::f64::consts::FRAC_PI_4).unwrap(),
            Angle::new(std::f64::consts::FRAC_PI_4).unwrap(),
        )
        .unwrap(),
    );
    let mut entities = rectangle(&id, "frame", (0.0, 0.0), (20.0, 20.0));
    let right = entities[1].id().clone();
    entities.push(arc.clone());
    let sketch = sketch_with_loops(id, &[&entities]);
    let region = |point: Point2| {
        let found = crate::test_support::with_decode_context(|ctx| {
            super::super::super::arrangement_region_containing_points(
                &sketch,
                &entities,
                &[point],
                PROFILE_PROGRAM_TOLERANCE,
                &ProfileGeometryWork::new(),
                ctx,
            )
        })
        .unwrap()
        .expect("one face");
        let SketchProfileRegion::Trimmed { outer_boundary, .. } = found.region else {
            panic!("a trimmed region");
        };
        let on_right = outer_boundary.iter().any(|use_| use_.entity == right);
        (on_right, found.polyline_side_assumed)
    };
    assert_eq!(region(Point2::new(5.0, 10.0)), (false, false));
    assert_eq!(region(Point2::new(17.0, 10.0)), (true, false));
    let half_step = std::f64::consts::PI / 1024.0;
    let inside = radius - 3.0e-5;
    assert_eq!(
        region(Point2::new(
            inside * half_step.cos(),
            10.0 + inside * half_step.sin()
        )),
        (false, false)
    );
}

#[test]
fn a_reversed_arc_use_keeps_the_face_its_arc_bounds() {
    let id = SketchId::mint("synthetic:test:id#reversed-bulge").unwrap();
    let arc = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#reversed-arc").unwrap(),
        id.clone(),
        SketchGeometry::arc(
            Point2::new(0.0, 10.0),
            Length::new(200.0_f64.sqrt()).unwrap(),
            Angle::new(-std::f64::consts::FRAC_PI_4).unwrap(),
            Angle::new(std::f64::consts::FRAC_PI_4).unwrap(),
        )
        .unwrap(),
    );
    let mut entities = rectangle(&id, "frame", (0.0, 0.0), (20.0, 20.0));
    let right = entities[1].id().clone();
    entities.push(arc.clone());
    let mut sketch = sketch_with_loops(id, &[&entities]);
    sketch.profiles = vec![entities
        .iter()
        .map(|entity| SketchEntityUse {
            entity: entity.id().clone(),
            reversed: entity.id() == arc.id(),
        })
        .collect::<Vec<_>>()];
    for (point, on_right) in [((12.0, 10.0), false), ((17.0, 10.0), true)] {
        let found = crate::test_support::with_decode_context(|ctx| {
            super::super::super::arrangement_region_containing_points(
                &sketch,
                &entities,
                &[Point2::new(point.0, point.1)],
                PROFILE_PROGRAM_TOLERANCE,
                &ProfileGeometryWork::new(),
                ctx,
            )
        })
        .unwrap()
        .expect("one face");
        let SketchProfileRegion::Trimmed { outer_boundary, .. } = found.region else {
            panic!("a trimmed region");
        };
        assert_eq!(
            outer_boundary.iter().any(|use_| use_.entity == right),
            on_right,
            "point {point:?}"
        );
    }
}

#[test]
fn an_outside_curve_across_a_face_of_every_curve_reaches_each_path_as_an_assumption() {
    let id = SketchId::mint("synthetic:test:id#square-and-ellipse").unwrap();
    let square = rectangle(&id, "square", (0.0, 0.0), (10.0, 10.0));
    let mut entities = square.clone();
    entities.push(large_curve(&id, (10.0, 5.0)));
    let sketch = empty_sketch(id);
    let found = crate::test_support::with_decode_context(|ctx| {
        super::super::super::arrangement_region_containing_points(
            &sketch,
            &entities,
            &[Point2::new(2.0, 2.0)],
            PROFILE_PROGRAM_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
    .expect("the square");
    assert!(found.island_absence_assumed);
    let program = square
        .iter()
        .map(|entity| entity.id().clone())
        .collect::<Vec<_>>();
    let found = crate::test_support::with_decode_context(|ctx| {
        super::super::super::arrangement_region_matching_curve_program(
            &sketch,
            &entities,
            &program,
            PROFILE_PROGRAM_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
    .expect("the square");
    assert!(found.island_absence_assumed);
}

#[test]
fn an_outside_curve_in_a_crossing_loop_face_shapes_the_split() {
    let (sketch, window) = x_braced_window();
    let program = curve_ids(
        &window,
        &[
            "bottom", "fall", "rise", "right", "rise", "fall", "top", "fall", "rise", "left",
            "rise", "fall",
        ],
    );
    let split = |curve: SketchEntity| {
        let mut entities = window.clone();
        entities.push(curve);
        crate::test_support::with_decode_context(|ctx| {
            super::super::super::arrangement_regions_of_crossing_loop(
                &sketch,
                &entities,
                &program,
                PROFILE_PROGRAM_TOLERANCE,
                &ProfileGeometryWork::new(),
                ctx,
            )
        })
        .unwrap()
    };
    let across = split(large_curve(&sketch.id, (10.0, 5.0))).expect("four triangles");
    assert_eq!(across.regions.len(), 4);
    assert!(across.island_absence_assumed);
    assert!(split(tiny_curve(&sketch.id, (5.0, 2.0))).is_none());
}

#[test]
fn an_outside_curve_lies_in_the_smallest_face_that_holds_it() {
    let id = SketchId::mint("synthetic:test:id#curve-with-hole").unwrap();
    let outer = rectangle(&id, "outer", (0.0, 0.0), (40.0, 30.0));
    let island = rectangle(&id, "island", (5.0, 5.0), (10.0, 10.0));
    let sketch = sketch_with_loops(id.clone(), &[&outer, &island]);
    let rings = [ring(&outer, false), ring(&island, true)];
    let with_curve = |center: (f64, f64)| {
        let mut entities = outer.clone();
        entities.extend(island.iter().cloned());
        entities.push(tiny_curve(&id, center));
        entities
    };
    assert_eq!(
        member_regions(&sketch, &with_curve((30.0, 20.0)), &rings),
        None
    );
    let in_island = with_curve((7.5, 7.5));
    let (_, holes) = single_region(&sketch, &in_island, &rings);
    assert_eq!(holes.len(), 1);
    assert!(!selection(&sketch, &in_island, &rings)
        .assumptions
        .holds(RingAssumptions::ISLAND_ABSENCE));
}

#[test]
fn an_island_takes_its_side_from_a_node_clear_of_the_face_boundary() {
    let id = SketchId::mint("synthetic:test:id#corner-sliver").unwrap();
    let square = rectangle(&id, "square", (0.0, 0.0), (10.0, 10.0));
    let near = (9.0e-8, 9.0e-8);
    let triangle = vec![
        line_entity(&id, "sliver-in", (1.0, 0.5), near),
        line_entity(&id, "sliver-out", near, (0.5, 1.0)),
        line_entity(&id, "sliver-back", (0.5, 1.0), (1.0, 0.5)),
    ];
    let mut entities = square.clone();
    entities.extend(triangle.iter().cloned());
    let sketch = sketch_with_loops(id, &[&square, &triangle]);
    assert_eq!(
        face_with(&all_faces(&sketch, &entities), &square[0]),
        Some(1)
    );
}

#[test]
fn a_ray_through_a_fillet_end_counts_the_boundary_once() {
    let id = SketchId::mint("synthetic:test:id#fillet-ray").unwrap();
    let fillet = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#fillet").unwrap(),
        id.clone(),
        SketchGeometry::arc(
            Point2::new(14.0, 10.0),
            Length::new(2.0).unwrap(),
            Angle::new(std::f64::consts::PI).unwrap(),
            Angle::new(1.5 * std::f64::consts::PI).unwrap(),
        )
        .unwrap(),
    );
    let mut outline = vec![
        line_entity(&id, "l-bottom", (0.0, 0.0), (20.0, 0.0)),
        line_entity(&id, "l-right", (20.0, 0.0), (20.0, 8.0)),
        line_entity(&id, "l-step", (20.0, 8.0), (14.0, 8.0)),
        line_entity(&id, "l-inner", (12.0, 10.0), (12.0, 20.0)),
        line_entity(&id, "l-top", (12.0, 20.0), (0.0, 20.0)),
        line_entity(&id, "l-left", (0.0, 20.0), (0.0, 0.0)),
    ];
    outline.push(fillet);
    let island = rectangle(&id, "l-island", (4.0, 10.0), (6.0, 12.0));
    let mut entities = outline.clone();
    entities.extend(island.iter().cloned());
    let sketch = sketch_with_loops(id, &[&outline, &island]);
    assert_eq!(
        face_with(&all_faces(&sketch, &entities), &outline[0]),
        Some(1)
    );
}
