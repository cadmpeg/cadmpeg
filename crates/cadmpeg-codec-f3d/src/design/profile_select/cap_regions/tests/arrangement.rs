// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::profile_select::cap_regions as cap;
use crate::design::profile_select::ScopedExtrudeProfileResolution;

fn split_rectangle_after_state(
    ambiguous: bool,
    recorded_left: bool,
) -> Option<ResolvedProfileSelection> {
    let sketch = xy_sketch();
    let outline = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 4.0), (0.0, 4.0)];
    let mut entities = polygon("outline", &outline);
    entities.push(line("divider", (5.0, 0.0), (5.0, 4.0)));
    entities.push(line("free", (12.0, 0.0), (12.0, 3.7)));
    let left = vec![(0.0, 0.0), (5.0, 0.0), (5.0, 4.0), (0.0, 4.0)];
    let right = vec![(5.0, 0.0), (10.0, 0.0), (10.0, 4.0), (5.0, 4.0)];
    let mut faces = vec![(1, 0.0, vec![left])];
    if ambiguous {
        faces.push((2, 0.0, vec![right]));
    }
    let history = cut_history(AsmHistoricalTopology::default(), plane_faces(&faces));
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let work = ProfileGeometryWork::new();
    let resolution = ScopedExtrudeProfileResolution {
        entities: &entities,
        spatial_entities: &[],
        histories: std::slice::from_ref(&history),
        linear_tolerance: TOLERANCE,
        angular_tolerance: 1e-9,
        profile_work: &work,
        ctx: &ctx,
    };
    let required = if recorded_left {
        std::collections::HashSet::from([entities[3].id().clone()])
    } else {
        std::collections::HashSet::new()
    };
    let selected = cap::after_state_selection(&sketch, resolution, 2, &[0.0], &required).unwrap();
    if let Some(ResolvedProfileSelection::Regions(regions)) = &selected {
        for region in regions {
            let SketchProfileRegion::Trimmed {
                outer_boundary,
                hole_boundaries,
            } = region
            else {
                panic!("trimmed region required");
            };
            let holes = hole_boundaries
                .iter()
                .map(|hole| hole.to_vec())
                .collect::<Vec<_>>();
            let neutral = crate::design::trimmed_regions::TrimmedRegions::within(TOLERANCE)
                .region(&entities, &sketch.id, outer_boundary, &holes)
                .expect("T-junction cuts must become neutral fragments");
            assert_eq!(neutral.outer.len(), 4);
            assert_eq!(
                neutral
                    .outer
                    .iter()
                    .filter(|usage| usage.fragment.is_some())
                    .count(),
                2
            );
        }
    }
    selected
}

#[test]
fn after_state_cap_selects_t_junction_rectangle_region() {
    let Some(ResolvedProfileSelection::Regions(regions)) =
        split_rectangle_after_state(false, false)
    else {
        panic!("one cap must select one bounded region");
    };
    assert_eq!(regions.len(), 1);
    let SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    } = &regions[0]
    else {
        panic!("trimmed region required");
    };
    assert_eq!(outer_boundary.len(), 4);
    assert!(hole_boundaries.is_empty());
}

#[test]
fn crossing_circles_bound_disc_minus_two_lunes() {
    let sketch = xy_sketch();
    let entities = vec![
        circle("disc", (0.0, 0.0), 5.0),
        circle("left", (-5.0, 0.0), 2.0),
        circle("right", (5.0, 0.0), 2.0),
    ];
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let work = ProfileGeometryWork::new();
    let regions =
        crate::design::geometry::atomic_sketch_regions(&sketch, &entities, TOLERANCE, &work, &ctx)
            .unwrap()
            .unwrap();
    let sampled = sample_regions(&regions, TOLERANCE, &work);
    let central: Vec<_> = sampled
        .iter()
        .filter(|region| {
            encloses(
                region.region.polyline.iter().copied(),
                Point2::new(0.0, 0.0),
            )
        })
        .collect();
    assert_eq!(central.len(), 1);
    for point in [
        Point2::new(-4.0, 0.0),
        Point2::new(4.0, 0.0),
        Point2::new(0.0, 6.0),
    ] {
        assert!(!encloses(central[0].region.polyline.iter().copied(), point));
    }
    assert!(encloses(
        central[0].region.polyline.iter().copied(),
        Point2::new(0.0, 4.0)
    ));
    let boundary = &central[0].region.boundary;
    let no_holes: &[Vec<_>] = &[];
    let neutral = crate::design::trimmed_regions::TrimmedRegions::within(TOLERANCE)
        .region(&entities, &sketch.id, boundary, no_holes)
        .expect("crossing-circle boundary must become a neutral region");
    assert!(neutral.holes.is_empty());
    assert!(neutral.outer.iter().all(|use_| use_.fragment.is_some()));

    for entity in &entities {
        assert!(boundary.iter().any(|use_| use_.entity == *entity.id()));
    }
    assert!(boundary
        .iter()
        .all(|use_| use_.parameter_range.endpoints()[0] != use_.parameter_range.endpoints()[1]));
}

#[test]
fn recorded_boundary_member_disambiguates_after_state_caps() {
    assert!(
        matches!(split_rectangle_after_state(true, true), Some(ResolvedProfileSelection::Regions(regions)) if regions.len() == 1)
    );
}

#[test]
fn cap_membership_uses_circle_carriers_between_display_chords() {
    let topology = circle_topology((0.0, 0.0), 5.0, Vector3::new(0.0, 0.0, 1.0));
    let cap = face_cap(&xy_frame(), &topology, CAP, TOLERANCE).unwrap();
    let angle = std::f64::consts::PI / 64.0;
    let point = Point2::new(4.9985 * angle.cos(), 4.9985 * angle.sin());
    assert!(!cap.contains(point));
    assert!(cap.contains_carriers(point, TOLERANCE));
    assert!(!cap.contains_carriers(Point2::new(5.01, 0.0), TOLERANCE));
}

#[test]
fn sampled_cap_matches_a_short_arc_with_an_uncertain_carrier() {
    let angle: f64 = 0.01;
    let lower = Point2::new(10.0 * angle.cos(), -10.0 * angle.sin());
    let upper = Point2::new(lower.u, -lower.v);
    let entities = vec![
        circle("arc", (0.0, 0.0), 10.0),
        line("chord", (upper.u, upper.v), (lower.u, lower.v)),
    ];
    let region = region(&entities, &[[-angle, angle], [0.0, 1.0]]);
    let samples = sampled(&region, (f64::midpoint(lower.u, 10.0), 0.0));
    let guessed_angle = upper.v.atan2(upper.u - 0.01);
    let cap = cap::Cap::new(
        vec![vec![lower, Point2::new(10.0, 0.0), upper]],
        vec![
            cap::PlanarSegment::Arc {
                center: Point2::new(0.01, 0.0),
                radius: cadmpeg_ir::scalar::PositiveLength::try_from(9.99).unwrap(),
                start_angle: -guessed_angle,
                end_angle: guessed_angle,
            },
            cap::PlanarSegment::Line {
                start: upper,
                end: lower,
            },
        ],
        vec![lower, upper],
        50.0 * (2.0 * angle - (2.0 * angle).sin()),
        vec![Some(vec![lower, Point2::new(10.0, 0.0), upper]), None],
    );
    assert_eq!(agreement_of(&cap, &samples, &[0], &entities), Agreement::No);
    assert!(sampled_agrees(&cap, &samples, &[0], &entities));
}

#[test]
fn after_state_cap_selects_disc_minus_two_lunes() {
    let sketch = xy_sketch();
    let entities = vec![
        circle("disc", (0.0, 0.0), 5.0),
        circle("left", (-5.0, 0.0), 2.0),
        circle("right", (5.0, 0.0), 2.0),
    ];
    let height = 3.84_f64.sqrt();
    let mut topology = loop_topology(
        &[
            (4.6, height),
            (-4.6, height),
            (-4.6, -height),
            (4.6, -height),
        ],
        &[(0, 1), (1, 2), (2, 3), (3, 0)],
    );
    topology.face_surfaces.push(AsmHistoricalCarrierBinding {
        entity: CAP,
        carrier: 900,
    });
    topology
        .surface_planes
        .push(cadmpeg_f3d_native::history_records::AsmHistoricalPlane {
            surface: 900,
            origin: Point3::new(0.0, 0.0, 2.0),
            normal: Vector3::new(0.0, 0.0, 1.0),
        });
    for (index, (center, radius, middle)) in [
        ((0.0, 0.0), 5.0, (0.0, 5.0)),
        ((-5.0, 0.0), 2.0, (-3.0, 0.0)),
        ((0.0, 0.0), 5.0, (0.0, -5.0)),
        ((5.0, 0.0), 2.0, (3.0, 0.0)),
    ]
    .into_iter()
    .enumerate()
    {
        let index = slot(index);
        topology.face_loops.push(AsmHistoricalRelation {
            owner_ref: 101 + index,
            member_refs: vec![201 + index],
        });
        topology.coedge_topology.push(AsmHistoricalCoedge {
            coedge: 350 + index,
            owner_loop: 201 + index,
            edge: 400 + index,
            next: 0,
            previous: 0,
            radial_next: 0,
        });
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: 101 + index,
            carrier: 700 + index,
        });
        topology.surface_cylinders.push(AsmHistoricalCylinder {
            surface: 700 + index,
            origin: Point3::new(center.0, center.1, -5.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
            radius,
        });
        topology.edge_samples.push(AsmHistoricalEdgeSample::compact(
            400 + index,
            Point3::new(middle.0, middle.1, 2.0),
            None,
        ));
    }
    topology.faces = (100..=104).collect();
    topology.surfaces = vec![700, 701, 702, 703, 900].into();
    topology.loops = (200..=204).collect();
    topology.coedges = (300..304).chain(350..354).collect();
    topology.edges = (400..404).collect();
    topology.vertices = (500..504).collect();
    topology.points = (600..604).collect();
    for index in 0..4 {
        topology.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: 201 + index,
            member_refs: vec![350 + index],
        });
    }
    let history = cut_history(AsmHistoricalTopology::default(), topology);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let work = ProfileGeometryWork::new();
    let resolution = ScopedExtrudeProfileResolution {
        entities: &entities,
        spatial_entities: &[],
        histories: std::slice::from_ref(&history),
        linear_tolerance: TOLERANCE,
        angular_tolerance: 1e-9,
        profile_work: &work,
        ctx: &ctx,
    };
    let required = entities.iter().map(|entity| entity.id().clone()).collect();
    let Some(ResolvedProfileSelection::Regions(regions)) =
        cap::after_state_selection(&sketch, resolution, 2, &[2.0], &required).unwrap()
    else {
        panic!("the cap must select the disc with two overlap lunes removed");
    };
    assert_eq!(regions.len(), 1);
    let SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    } = &regions[0]
    else {
        panic!("trimmed region required");
    };
    assert!(hole_boundaries.is_empty());
    assert_eq!(outer_boundary.len(), 4);
    let no_holes: &[Vec<_>] = &[];
    let neutral = crate::design::trimmed_regions::TrimmedRegions::within(TOLERANCE)
        .region(&entities, &sketch.id, outer_boundary, no_holes)
        .unwrap();
    assert_eq!(neutral.outer.len(), 4);
    assert!(neutral.holes.is_empty());
}

#[test]
fn after_state_cap_rejects_a_region_that_encloses_an_island() {
    let sketch = xy_sketch();
    let outline = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 4.0), (0.0, 4.0)];
    let mut entities = polygon("outline", &outline);
    entities.push(circle("island", (5.0, 2.0), 1.0));
    let history = cut_history(
        AsmHistoricalTopology::default(),
        plane_faces(&[(1, 0.0, vec![outline])]),
    );
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let work = ProfileGeometryWork::new();
    let resolution = ScopedExtrudeProfileResolution {
        entities: &entities,
        spatial_entities: &[],
        histories: std::slice::from_ref(&history),
        linear_tolerance: TOLERANCE,
        angular_tolerance: 1e-9,
        profile_work: &work,
        ctx: &ctx,
    };
    let selected = cap::after_state_selection(
        &sketch,
        resolution,
        2,
        &[0.0],
        &std::collections::HashSet::new(),
    )
    .unwrap();
    assert!(selected.is_none());
}

/// The curves on the boundaries of `regions`.
fn boundary_names(regions: &[SketchProfileRegion]) -> std::collections::BTreeSet<String> {
    regions
        .iter()
        .flat_map(|region| match region {
            SketchProfileRegion::Trimmed { outer_boundary, .. } => outer_boundary.iter(),
            SketchProfileRegion::Loops { .. } => panic!("trimmed region required"),
        })
        .map(|usage| usage.entity.to_string())
        .collect()
}

/// An elliptical arc on one side of a rectangle divides it. No part beside the
/// arc has a line or a circle for each edge, so the cap over both parts selects
/// the rectangle of the arrangement without the arc.
#[test]
fn a_cap_over_a_region_that_an_elliptical_arc_divides_selects_the_whole_region() {
    let outline = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 4.0), (0.0, 4.0)];
    let mut entities = polygon("outline", &outline);
    let sides = entities
        .iter()
        .map(|side| side.id().to_string())
        .collect::<std::collections::BTreeSet<_>>();
    entities.push(SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#dome").unwrap(),
        xy_sketch().id,
        SketchGeometry::Curve(PlanarCurve::Ellipse {
            center: cadmpeg_ir::scalar::FinitePoint2::new(Point2::new(5.0, 0.0)).unwrap(),
            major: cadmpeg_ir::scalar::UnitVector2::new([1.0, 0.0]).unwrap(),
            radii: [3.0, 2.0].map(|radius| PositiveLength::new(radius).unwrap()),
            range: Some(
                [0.0, std::f64::consts::PI]
                    .map(|angle| cadmpeg_ir::scalar::Angle::new(angle).unwrap()),
            ),
        }),
    ));
    let history = cut_history(
        AsmHistoricalTopology::default(),
        plane_faces(&[(1, 0.0, vec![outline])]),
    );
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let work = ProfileGeometryWork::new();
    let resolution = ScopedExtrudeProfileResolution {
        entities: &entities,
        spatial_entities: &[],
        histories: std::slice::from_ref(&history),
        linear_tolerance: TOLERANCE,
        angular_tolerance: 1e-9,
        profile_work: &work,
        ctx: &ctx,
    };
    let selected = cap::after_state_selection(
        &xy_sketch(),
        resolution,
        2,
        &[0.0],
        &std::collections::HashSet::new(),
    )
    .unwrap();
    let Some(ResolvedProfileSelection::Regions(regions)) = selected else {
        panic!("the cap must select the rectangle");
    };
    assert_eq!(regions.len(), 1);
    assert_eq!(boundary_names(&regions), sides);
    assert!(work.assumed().holds(ProfileNotes::ISLAND_ABSENCE));
}
