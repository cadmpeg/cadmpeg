// SPDX-License-Identifier: Apache-2.0

mod cast_limits;
mod profile_program;

use super::analytic_segment_intersections;
use super::angle_strictly_inside_arc;
use super::arrangement_region_containing_points;
use super::closed_sketch_profiles;
use super::point_on_sketch_curve;
use super::region_containing_points;
use super::sketch_arrangement_faces;
use super::ProfileBoundary;
use super::ProfileBoundarySegment;
use super::ProfileGeometryWork;
use super::MAX_ARRANGEMENT_WALK_WORK;
use crate::design::dimensions::point_lies_on_sketch_geometry;
use crate::design::profiles::SketchProfileRegion;
use crate::design::sketches::Sketch;
use crate::design::sketches::SketchEntity;
use crate::design::sketches::SketchEntityUse;
use crate::design::sketches::SketchGeometry;
use cadmpeg_core::decode::DecodeArena;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::{FinitePoint2, UnitVector2};

const EPS_ARRANGEMENT_SESSION: f64 = 1.0e-7;

fn line_entity(sketch: &SketchId, id: &str, start: (f64, f64), end: (f64, f64)) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(id).expect("fixture edge ID"),
        sketch.clone(),
        SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1))
            .expect("valid line geometry"),
    )
}

#[test]
fn subdivision_count_requires_positive_target_error() {
    let work = local_profile_work();
    assert_eq!(super::subdivision_count(100.0, -1.0, &work), None);
    assert_eq!(super::subdivision_count(0.0, 0.0, &work), None);
    assert_eq!(super::subdivision_count(100.0, 10.0, &work), Some(10));
    work.finish_selection();
    assert!(work.losses().is_empty());
}

fn local_profile_work() -> ProfileGeometryWork {
    ProfileGeometryWork::new()
}

fn positive_radius(value: f64) -> PositiveLength {
    PositiveLength::try_from(value).unwrap()
}

/// The linear NURBS from `(0, 0)` to `(1, 0)` over `[low, high]`.
fn unit_segment_nurbs(low: f64, high: f64) -> PcurveNurbs {
    PcurveNurbs::from_lanes(
        1,
        vec![low, low, high, high],
        vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
        None,
        false,
    )
    .unwrap()
}

/// The profile polyline of the whole of [`unit_segment_nurbs`].
fn unit_segment_polyline(name: &str, low: f64, high: f64) -> Vec<Point2> {
    let entity = SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:id#{name}-curve")).unwrap(),
        SketchId::mint(format!("synthetic:test:id#{name}")).unwrap(),
        SketchGeometry::Curve(PlanarCurve::Nurbs(unit_segment_nurbs(low, high))),
    );
    crate::test_support::with_decode_context(|decode_ctx| {
        super::profile_use_polyline(&entity, [low, high], false, 0.01, decode_ctx)
    })
    .unwrap()
    .expect("finite NURBS profile samples")
}

#[test]
fn profile_polyline_keeps_finite_samples_in_a_wide_nurbs_domain() {
    let points = unit_segment_polyline("wide-profile", -f64::MAX, f64::MAX);
    assert_eq!(points.first(), Some(&Point2::new(0.0, 0.0)));
    assert_eq!(points.last(), Some(&Point2::new(1.0, 0.0)));
    assert!(points.iter().all(Point2::is_finite));
}

#[test]
fn certified_nurbs_tubes_cover_a_wide_finite_parameter_span() {
    let curve = unit_segment_nurbs(-f64::MAX, f64::MAX);
    let tubes = crate::test_support::with_decode_context(|decode_ctx| {
        super::certified_nurbs_tubes(&curve, 0.5, &local_profile_work(), decode_ctx)
    })
    .unwrap()
    .expect("finite wide-domain tubes");
    assert_eq!(
        tubes.first().map(|tube| tube.start),
        Some(Point2::new(0.0, 0.0))
    );
    assert_eq!(
        tubes.last().map(|tube| tube.end),
        Some(Point2::new(1.0, 0.0))
    );
    assert!(tubes
        .iter()
        .all(|tube| { tube.start.is_finite() && tube.end.is_finite() && tube.error.is_finite() }));
}

#[test]
fn profile_polyline_keeps_a_finite_midpoint_near_the_float_limit() {
    let lower = f64::MAX * 0.5;
    let points = unit_segment_polyline("high-domain-profile", lower, f64::MAX);
    assert_eq!(points.first(), Some(&Point2::new(0.0, 0.0)));
    assert_eq!(points.last(), Some(&Point2::new(1.0, 0.0)));
    assert!(points.iter().any(|point| point.u > 0.0 && point.u < 1.0));
}

#[test]
fn empty_profile_table_arranges_face_around_open_sketch_branch() {
    let sketch_id = SketchId::mint("synthetic:test:id#sketch-with-overhang").unwrap();
    let line = |id: &str, start: Point2, end: Point2, construction: bool| {
        SketchEntity::new(
            SketchEntityId::mint(id).unwrap(),
            sketch_id.clone(),
            SketchGeometry::line(start, end).unwrap(),
        )
        .with_construction(construction)
    };
    let entities = vec![
        line(
            "synthetic:test:id#bottom",
            Point2::new(0.0, 0.0),
            Point2::new(37.0, 0.0),
            false,
        ),
        line(
            "synthetic:test:id#right",
            Point2::new(31.0, 0.0),
            Point2::new(31.0, 19.0),
            false,
        ),
        line(
            "synthetic:test:id#top",
            Point2::new(31.0, 19.0),
            Point2::new(0.0, 19.0),
            false,
        ),
        line(
            "synthetic:test:id#left",
            Point2::new(0.0, 19.0),
            Point2::new(0.0, 0.0),
            false,
        ),
        line(
            "synthetic:test:id#construction",
            Point2::new(0.0, 0.0),
            Point2::new(0.0, 19.0),
            true,
        ),
    ];
    let sketch = Sketch {
        id: sketch_id,
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    };
    let profile_work = local_profile_work();

    let Some(SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }) = crate::test_support::with_decode_context(|decode_ctx| {
        arrangement_region_containing_points(
            &sketch,
            &entities,
            &[
                Point2::new(0.0, 0.0),
                Point2::new(31.0, 0.0),
                Point2::new(31.0, 19.0),
                Point2::new(0.0, 19.0),
            ],
            1.0e-6,
            &profile_work,
            decode_ctx,
        )
    })
    .expect("arrangement collection admitted")
    .map(|found| found.region)
    else {
        panic!("selected face must resolve from raw sketch geometry")
    };
    assert!(hole_boundaries.is_empty());
    let mut boundary_entities = outer_boundary
        .iter()
        .map(|use_| use_.entity.as_str())
        .collect::<Vec<_>>();
    boundary_entities.sort_unstable();
    assert_eq!(
        boundary_entities,
        [
            "synthetic:test:id#bottom",
            "synthetic:test:id#left",
            "synthetic:test:id#right",
            "synthetic:test:id#top"
        ]
    );
}

#[test]
fn historical_point_inside_unique_closed_line_profile_selects_region() {
    let sketch_id = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let mut entities = Vec::new();
    let mut profile = Vec::new();
    for (ordinal, (start, end)) in [
        (Point2::new(0.0, 0.0), Point2::new(4.0, 0.0)),
        (Point2::new(4.0, 0.0), Point2::new(4.0, 3.0)),
        (Point2::new(4.0, 3.0), Point2::new(0.0, 3.0)),
        (Point2::new(0.0, 3.0), Point2::new(0.0, 0.0)),
    ]
    .into_iter()
    .enumerate()
    {
        let id = SketchEntityId::mint(format!("synthetic:test:id#line-{ordinal}")).unwrap();
        profile.push(SketchEntityUse {
            entity: id.clone(),
            reversed: false,
        });
        entities.push(SketchEntity::new(
            id,
            sketch_id.clone(),
            SketchGeometry::line(start, end).unwrap(),
        ));
    }
    let circle_id = SketchEntityId::mint("synthetic:test:id#unrelated-circle").unwrap();
    let profiles = vec![
        profile,
        vec![SketchEntityUse {
            entity: circle_id.clone(),
            reversed: false,
        }],
    ];
    entities.push(SketchEntity::new(
        circle_id,
        sketch_id.clone(),
        SketchGeometry::circle(Point2::new(20.0, 20.0), Length::new(1.0).unwrap()).unwrap(),
    ));
    let sketch = Sketch {
        id: sketch_id,
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(10.0, 20.0, 5.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles,
        native_ref: None,
    };

    assert_eq!(
        crate::test_support::with_decode_context(|decode_ctx| region_containing_points(
            &sketch,
            &entities,
            &[Point3::new(12.0, 21.0, 12.0)],
            1.0e-6,
            &local_profile_work(),
            decode_ctx
        ))
        .unwrap(),
        Some(SketchProfileRegion::loops(0, Vec::new(),).unwrap())
    );
    assert_eq!(
        crate::test_support::with_decode_context(|decode_ctx| region_containing_points(
            &sketch,
            &entities,
            &[Point3::new(15.0, 21.0, 12.0)],
            1.0e-6,
            &local_profile_work(),
            decode_ctx
        ))
        .unwrap(),
        None
    );

    let mut incomplete = sketch.clone();
    let unsupported = SketchEntityId::mint("synthetic:test:id#unsupported-line").unwrap();
    incomplete.profiles.push(vec![SketchEntityUse {
        entity: unsupported.clone(),
        reversed: false,
    }]);
    entities.push(SketchEntity::new(
        unsupported,
        incomplete.id.clone(),
        SketchGeometry::Curve(PlanarCurve::InfiniteLine {
            through: FinitePoint2::new(Point2::new(30.0, 30.0)).unwrap(),
            direction: UnitVector2::new([1.0, 0.0]).unwrap(),
        }),
    ));
    assert_eq!(
        crate::test_support::with_decode_context(|decode_ctx| region_containing_points(
            &incomplete,
            &entities,
            &[Point3::new(12.0, 21.0, 12.0)],
            1.0e-6,
            &local_profile_work(),
            decode_ctx
        ))
        .unwrap(),
        None
    );
}

#[test]
fn nested_line_profiles_resolve_atomic_regions_and_immediate_holes() {
    let sketch_id = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let mut entities = Vec::new();
    let mut profiles = Vec::new();
    for (profile_index, (minimum, maximum)) in [
        (Point2::new(0.0, 0.0), Point2::new(10.0, 10.0)),
        (Point2::new(2.0, 2.0), Point2::new(8.0, 8.0)),
        (Point2::new(4.0, 4.0), Point2::new(6.0, 6.0)),
    ]
    .into_iter()
    .enumerate()
    {
        let corners = [
            minimum,
            Point2::new(maximum.u, minimum.v),
            maximum,
            Point2::new(minimum.u, maximum.v),
        ];
        let mut profile = Vec::new();
        for edge_index in 0..corners.len() {
            let id = SketchEntityId::mint(format!(
                "synthetic:test:id#line-{profile_index}-{edge_index}"
            ))
            .unwrap();
            profile.push(SketchEntityUse {
                entity: id.clone(),
                reversed: false,
            });
            entities.push(SketchEntity::new(
                id,
                sketch_id.clone(),
                SketchGeometry::line(
                    corners[edge_index],
                    corners[(edge_index + 1) % corners.len()],
                )
                .unwrap(),
            ));
        }
        profiles.push(profile);
    }
    let sketch = Sketch {
        id: sketch_id,
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles,
        native_ref: None,
    };

    assert_eq!(
        crate::test_support::with_decode_context(|decode_ctx| region_containing_points(
            &sketch,
            &entities,
            &[Point3::new(1.0, 1.0, 0.0)],
            1.0e-6,
            &local_profile_work(),
            decode_ctx
        ))
        .unwrap(),
        Some(SketchProfileRegion::loops(0, vec![1]).unwrap())
    );
    assert_eq!(
        crate::test_support::with_decode_context(|decode_ctx| region_containing_points(
            &sketch,
            &entities,
            &[Point3::new(3.0, 3.0, 0.0)],
            1.0e-6,
            &local_profile_work(),
            decode_ctx
        ))
        .unwrap(),
        Some(SketchProfileRegion::loops(1, vec![2]).unwrap())
    );
    assert_eq!(
        crate::test_support::with_decode_context(|decode_ctx| region_containing_points(
            &sketch,
            &entities,
            &[Point3::new(5.0, 5.0, 0.0)],
            1.0e-6,
            &local_profile_work(),
            decode_ctx
        ))
        .unwrap(),
        Some(SketchProfileRegion::loops(2, Vec::new(),).unwrap())
    );
    assert_eq!(
        crate::test_support::with_decode_context(|decode_ctx| region_containing_points(
            &sketch,
            &entities,
            &[Point3::new(0.0, 5.0, 0.0), Point3::new(2.0, 5.0, 0.0)],
            1.0e-6,
            &local_profile_work(),
            decode_ctx
        ))
        .unwrap(),
        Some(SketchProfileRegion::loops(0, vec![1]).unwrap())
    );
    assert_eq!(
        crate::test_support::with_decode_context(|decode_ctx| region_containing_points(
            &sketch,
            &entities,
            &[Point3::new(2.0, 5.0, 0.0)],
            1.0e-6,
            &local_profile_work(),
            decode_ctx
        ))
        .unwrap(),
        None
    );
}

#[test]
fn nonperiodic_nurbs_boundary_resolves_atomic_region() {
    let sketch_id = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let definitions = [
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)).unwrap(),
        SketchGeometry::line(Point2::new(10.0, 0.0), Point2::new(10.0, 10.0)).unwrap(),
        SketchGeometry::Curve(PlanarCurve::Nurbs(
            cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![
                    Point2::new(10.0, 10.0),
                    Point2::new(5.0, 12.0),
                    Point2::new(0.0, 10.0),
                ],
                Some(vec![1.0, 0.75, 1.0]),
                false,
            )
            .unwrap(),
        )),
        SketchGeometry::line(Point2::new(0.0, 10.0), Point2::new(0.0, 0.0)).unwrap(),
    ];
    let mut entities = Vec::new();
    let outer = definitions
        .into_iter()
        .enumerate()
        .map(|(index, geometry)| {
            let id = SketchEntityId::mint(format!("synthetic:test:id#outer-{index}")).unwrap();
            entities.push(SketchEntity::new(id.clone(), sketch_id.clone(), geometry));
            SketchEntityUse {
                entity: id,
                reversed: false,
            }
        })
        .collect::<Vec<_>>();
    let corners = [
        Point2::new(3.0, 3.0),
        Point2::new(7.0, 3.0),
        Point2::new(7.0, 7.0),
        Point2::new(3.0, 7.0),
    ];
    let inner = (0..corners.len())
        .map(|index| {
            let id = SketchEntityId::mint(format!("synthetic:test:id#inner-{index}")).unwrap();
            entities.push(SketchEntity::new(
                id.clone(),
                sketch_id.clone(),
                SketchGeometry::line(corners[index], corners[(index + 1) % corners.len()]).unwrap(),
            ));
            SketchEntityUse {
                entity: id,
                reversed: false,
            }
        })
        .collect::<Vec<_>>();
    let sketch = Sketch {
        id: sketch_id,
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: vec![outer, inner],
        native_ref: None,
    };

    assert_eq!(
        crate::test_support::with_decode_context(|decode_ctx| region_containing_points(
            &sketch,
            &entities,
            &[Point3::new(1.0, 1.0, 0.0)],
            1.0e-6,
            &local_profile_work(),
            decode_ctx
        ))
        .unwrap(),
        Some(SketchProfileRegion::loops(0, vec![1]).unwrap())
    );
}

fn coincident_circle_arc_arrangement() -> (Sketch, Vec<SketchEntity>, SketchEntityId, SketchEntityId)
{
    let sketch_id = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let line_id = SketchEntityId::mint("synthetic:test:id#diameter").unwrap();
    let arc_id = SketchEntityId::mint("synthetic:test:id#left-arc").unwrap();
    let circle_id = SketchEntityId::mint("synthetic:test:id#circle").unwrap();
    let entity = |id, geometry| SketchEntity::new(id, sketch_id.clone(), geometry);
    let entities = vec![
        entity(
            line_id.clone(),
            SketchGeometry::line(Point2::new(0.0, -1.0), Point2::new(0.0, 1.0)).unwrap(),
        ),
        entity(
            arc_id.clone(),
            SketchGeometry::arc(
                Point2::new(0.0, 0.0),
                Length::new(1.0).unwrap(),
                Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
                Angle::new(3.0 * std::f64::consts::FRAC_PI_2).unwrap(),
            )
            .unwrap(),
        ),
        entity(
            circle_id.clone(),
            SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(1.0).unwrap()).unwrap(),
        ),
    ];
    let sketch = Sketch {
        id: sketch_id,
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: vec![
            vec![
                SketchEntityUse {
                    entity: line_id.clone(),
                    reversed: false,
                },
                SketchEntityUse {
                    entity: arc_id.clone(),
                    reversed: false,
                },
            ],
            vec![SketchEntityUse {
                entity: circle_id,
                reversed: false,
            }],
        ],
        native_ref: None,
    };
    (sketch, entities, line_id, arc_id)
}

#[test]
fn coincident_circle_arc_arrangement_resolves_trimmed_faces() {
    let (sketch, entities, line_id, arc_id) = coincident_circle_arc_arrangement();
    let profile_work = local_profile_work();
    let faces = crate::test_support::with_decode_context(|decode_ctx| {
        sketch_arrangement_faces(&sketch, &entities, 1.0e-7, &profile_work, decode_ctx)
    })
    .expect("arrangement collection admitted")
    .expect("endpoint arrangement faces");
    assert_eq!(faces.len(), 2);
    let selected = crate::test_support::with_decode_context(|decode_ctx| {
        arrangement_region_containing_points(
            &sketch,
            &entities,
            &[
                Point2::new(0.0, -1.0),
                Point2::new(0.0, 1.0),
                Point2::new(-1.0, 0.0),
            ],
            1.0e-7,
            &profile_work,
            decode_ctx,
        )
    })
    .expect("arrangement collection admitted")
    .expect("left half-disk arrangement face");
    let SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    } = selected.region
    else {
        panic!("arrangement selection must emit a trimmed boundary")
    };
    assert!(hole_boundaries.is_empty());
    assert_eq!(outer_boundary.len(), 2);
    assert!(outer_boundary.iter().any(|use_| use_.entity == line_id));
    assert!(outer_boundary.iter().any(|use_| use_.entity == arc_id));
}

#[test]
fn analytic_arrangement_intersections_include_hidden_second_crossing() {
    let line = ProfileBoundarySegment::Line {
        start: Point2::new(-2.0, 0.0),
        end: Point2::new(2.0, 0.0),
    };
    let circle = ProfileBoundarySegment::Arc {
        center: Point2::new(0.0, 0.0),
        radius: positive_radius(1.0),
        start_angle: 0.0,
        end_angle: std::f64::consts::TAU,
    };

    assert_eq!(
        analytic_segment_intersections(&line, &circle)
            .expect("analytic intersection family")
            .into_iter()
            .flatten()
            .count(),
        2
    );
}

#[test]
fn polygon_and_circle_boundaries_resolve_one_atomic_region() {
    let sketch_id = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let corners = [
        Point2::new(-5.0, -5.0),
        Point2::new(5.0, -5.0),
        Point2::new(5.0, 5.0),
        Point2::new(-5.0, 5.0),
    ];
    let mut entities = Vec::new();
    let mut outer = Vec::new();
    for index in 0..corners.len() {
        let id = SketchEntityId::mint(format!("synthetic:test:id#line-{index}")).unwrap();
        outer.push(SketchEntityUse {
            entity: id.clone(),
            reversed: false,
        });
        entities.push(SketchEntity::new(
            id,
            sketch_id.clone(),
            SketchGeometry::line(corners[index], corners[(index + 1) % corners.len()]).unwrap(),
        ));
    }
    let circle = SketchEntityId::mint("synthetic:test:id#circle").unwrap();
    entities.push(SketchEntity::new(
        circle.clone(),
        sketch_id.clone(),
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(2.0).unwrap()).unwrap(),
    ));
    let sketch = Sketch {
        id: sketch_id,
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: vec![
            outer,
            vec![SketchEntityUse {
                entity: circle,
                reversed: false,
            }],
        ],
        native_ref: None,
    };
    let expected = SketchProfileRegion::loops(0, vec![1]).unwrap();

    assert_eq!(
        crate::test_support::with_decode_context(|decode_ctx| region_containing_points(
            &sketch,
            &entities,
            &[Point3::new(4.0, 0.0, 0.0)],
            1.0e-6,
            &local_profile_work(),
            decode_ctx
        ))
        .unwrap(),
        Some(expected.clone())
    );
    assert_eq!(
        crate::test_support::with_decode_context(|decode_ctx| region_containing_points(
            &sketch,
            &entities,
            &[Point3::new(0.0, 0.0, 0.0)],
            1.0e-6,
            &local_profile_work(),
            decode_ctx
        ))
        .unwrap(),
        Some(SketchProfileRegion::loops(1, Vec::new(),).unwrap())
    );
}

#[test]
fn circular_arc_loop_uses_analytic_containment_and_distance() {
    let segments = vec![
        ProfileBoundarySegment::Line {
            start: Point2::new(0.0, -2.0),
            end: Point2::new(0.0, 2.0),
        },
        ProfileBoundarySegment::Arc {
            center: Point2::new(0.0, 0.0),
            radius: positive_radius(2.0),
            start_angle: std::f64::consts::FRAC_PI_2,
            end_angle: 3.0 * std::f64::consts::FRAC_PI_2,
        },
    ];
    let boundary = ProfileBoundary::CircularArcLoop(segments);
    let hole = ProfileBoundary::Circle {
        center: Point2::new(-1.0, 0.0),
        radius: positive_radius(0.5),
    };

    assert!(boundary.contains_point(Point2::new(-1.0, 0.0)));
    assert!(!boundary.contains_point(Point2::new(1.0, 0.0)));
    assert!(!boundary.contains_point(Point2::new(-1.0, -2.0)));
    assert!(!boundary.contains_point(Point2::new(-1.0, 2.0)));
    assert!(boundary.strictly_contains(&hole));
}

#[test]
fn polygon_and_arc_loop_containment_requires_disjoint_boundaries() {
    let polygon = ProfileBoundary::Polygon(vec![
        Point2::new(-2.0, -2.0),
        Point2::new(2.0, -2.0),
        Point2::new(2.0, 2.0),
        Point2::new(-2.0, 2.0),
    ]);
    let arc_loop = ProfileBoundary::CircularArcLoop(vec![
        ProfileBoundarySegment::Line {
            start: Point2::new(-1.0, 0.0),
            end: Point2::new(1.0, 0.0),
        },
        ProfileBoundarySegment::Arc {
            center: Point2::new(0.0, 0.0),
            radius: positive_radius(1.0),
            start_angle: 0.0,
            end_angle: std::f64::consts::PI,
        },
    ]);

    assert!(polygon.strictly_contains(&arc_loop));
    assert!(!arc_loop.strictly_contains(&polygon));

    let crossing = ProfileBoundary::CircularArcLoop(vec![
        ProfileBoundarySegment::Line {
            start: Point2::new(-3.0, 0.0),
            end: Point2::new(3.0, 0.0),
        },
        ProfileBoundarySegment::Arc {
            center: Point2::new(0.0, 0.0),
            radius: positive_radius(3.0),
            start_angle: 0.0,
            end_angle: std::f64::consts::PI,
        },
    ]);
    assert!(!polygon.strictly_contains(&crossing));
    assert!(!crossing.strictly_contains(&polygon));
}

#[test]
fn arc_loop_containment_rejects_crossing_and_touching_segments() {
    let d_loop = |center_u: f64, radius: f64| {
        ProfileBoundary::CircularArcLoop(vec![
            ProfileBoundarySegment::Line {
                start: Point2::new(center_u, -radius),
                end: Point2::new(center_u, radius),
            },
            ProfileBoundarySegment::Arc {
                center: Point2::new(center_u, 0.0),
                radius: positive_radius(radius),
                start_angle: std::f64::consts::FRAC_PI_2,
                end_angle: 3.0 * std::f64::consts::FRAC_PI_2,
            },
        ])
    };
    let outer = d_loop(0.0, 2.0);
    let inner = d_loop(-0.5, 0.5);
    let crossing = d_loop(-1.5, 1.0);
    let touching = d_loop(-1.0, 1.0);

    assert!(outer.strictly_contains(&inner));
    assert!(!inner.strictly_contains(&outer));
    assert!(!outer.strictly_contains(&crossing));
    assert!(!outer.strictly_contains(&touching));
}

#[test]
fn historical_edge_positions_require_a_complete_state_chain() {
    let mut topology = crate::history_records::AsmHistoricalTopology {
        edges: vec![7],
        vertices: vec![8, 9],
        points: vec![18, 19],
        edge_vertices: vec![crate::history_records::AsmHistoricalEdge {
            edge: 7,
            start_vertex: 8,
            end_vertex: 9,
        }]
        .into(),
        vertex_points: vec![
            crate::history_records::AsmHistoricalCarrierBinding {
                entity: 8,
                carrier: 18,
            },
            crate::history_records::AsmHistoricalCarrierBinding {
                entity: 9,
                carrier: 19,
            },
        ]
        .into(),
        point_positions: vec![
            crate::history_records::AsmHistoricalPoint {
                point: 18,
                position: Point3::new(1.0, 2.0, 3.0),
            },
            crate::history_records::AsmHistoricalPoint {
                point: 19,
                position: Point3::new(4.0, 5.0, 6.0),
            },
        ]
        .into(),
        ..crate::history_records::AsmHistoricalTopology::default()
    };
    assert_eq!(
        crate::design::geometry::historical_entity_positions(
            crate::records::topology::body_recipe::AsmHistoricalEntityKind::Edge,
            7,
            &topology,
        ),
        Some(vec![Point3::new(1.0, 2.0, 3.0), Point3::new(4.0, 5.0, 6.0),])
    );
    topology.point_positions.pop();
    assert_eq!(
        crate::design::geometry::historical_entity_positions(
            crate::records::topology::body_recipe::AsmHistoricalEntityKind::Edge,
            7,
            &topology,
        ),
        None
    );
}

#[test]
fn historical_region_faces_follow_complete_ownership_hierarchy() {
    use crate::history_records::{AsmHistoricalRelation, AsmHistoricalTopology};
    use crate::records::topology::body_recipe::AsmHistoricalEntityKind;

    let topology = AsmHistoricalTopology {
        body_regions: vec![AsmHistoricalRelation {
            owner_ref: 1,
            member_refs: vec![2],
        }]
        .into(),
        region_shells: vec![AsmHistoricalRelation {
            owner_ref: 2,
            member_refs: vec![3, 4],
        }]
        .into(),
        shell_faces: vec![
            AsmHistoricalRelation {
                owner_ref: 3,
                member_refs: vec![7, 5],
            },
            AsmHistoricalRelation {
                owner_ref: 4,
                member_refs: vec![6, 7],
            },
        ]
        .into(),
        ..AsmHistoricalTopology::default()
    };

    assert_eq!(
        crate::design::geometry::historical_owned_faces(
            AsmHistoricalEntityKind::Body,
            1,
            &topology,
        ),
        Some(vec![5, 6, 7])
    );
    assert_eq!(
        crate::design::geometry::historical_owned_faces(
            AsmHistoricalEntityKind::Region,
            2,
            &topology,
        ),
        Some(vec![5, 6, 7])
    );
    assert_eq!(
        crate::design::geometry::historical_owned_faces(
            AsmHistoricalEntityKind::Shell,
            3,
            &topology,
        ),
        Some(vec![5, 7])
    );
}

#[test]
fn historical_point_membership_respects_conic_domains_and_nurbs_endpoints() {
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let entity = |geometry| {
        SketchEntity::new(
            SketchEntityId::mint("synthetic:test:id#curve").unwrap(),
            sketch.clone(),
            geometry,
        )
    };
    let arc = entity(
        SketchGeometry::arc(
            Point2::new(0.0, 0.0),
            Length::new(2.0).unwrap(),
            cadmpeg_ir::scalar::Angle::new(0.0).unwrap(),
            cadmpeg_ir::scalar::Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        )
        .unwrap(),
    );
    assert!(point_on_sketch_curve(
        Point2::new(0.0, 2.0),
        &arc.geometry,
        EPS_CONTAINMENT_LINEAR,
    ));
    assert!(!point_on_sketch_curve(
        Point2::new(-2.0, 0.0),
        &arc.geometry,
        EPS_CONTAINMENT_LINEAR,
    ));
    let clockwise_arc = entity(
        SketchGeometry::arc(
            Point2::new(0.0, 0.0),
            Length::new(2.0).unwrap(),
            cadmpeg_ir::scalar::Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
            cadmpeg_ir::scalar::Angle::new(0.0).unwrap(),
        )
        .unwrap(),
    );
    assert!(point_lies_on_sketch_geometry(
        Point2::new(std::f64::consts::SQRT_2, std::f64::consts::SQRT_2),
        &clockwise_arc.geometry,
    ));
    assert!(!point_lies_on_sketch_geometry(
        Point2::new(-2.0, 0.0),
        &clockwise_arc.geometry,
    ));

    let nurbs = entity(SketchGeometry::Curve(PlanarCurve::Nurbs(
        cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point2::new(1.0, 2.0),
                Point2::new(2.0, 4.0),
                Point2::new(3.0, 2.0),
            ],
            Some(vec![1.0, 0.5, 1.0]),
            false,
        )
        .unwrap(),
    )));
    assert!(point_on_sketch_curve(
        Point2::new(3.0, 2.0),
        &nurbs.geometry,
        EPS_CONTAINMENT_LINEAR,
    ));
    assert!(!point_on_sketch_curve(
        Point2::new(2.0, 4.0),
        &nurbs.geometry,
        EPS_CONTAINMENT_LINEAR,
    ));
    let SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) = &nurbs.geometry else {
        panic!("unexpected branch")
    };
    let control_points = curve.pole_rows().raw_points();
    let weights = curve.pole_rows().weights();
    let interior = cadmpeg_ir::eval::nurbs_pcurve_uv(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        curve.degree(),
        curve.knots(),
        &control_points,
        weights.as_deref(),
        0.375,
    )
    .unwrap();
    assert!(point_on_sketch_curve(
        *interior.as_raw(),
        &nurbs.geometry,
        EPS_CONTAINMENT_DISTANCE,
    ));
}

#[test]
fn a_point_past_the_end_of_a_long_line_is_off_it_by_its_distance() {
    let line = SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(100.0, 0.0)).unwrap();
    let on = |u| point_on_sketch_curve(Point2::new(u, 0.0), &line, EPS_CONTAINMENT_LINEAR);
    for past in [0.5, 1.5, 50.0].map(|factor| factor * EPS_CONTAINMENT_LINEAR) {
        let within = past <= EPS_CONTAINMENT_LINEAR;
        assert_eq!(on(-past), within, "{past}");
        assert_eq!(on(100.0 + past), within, "{past}");
    }
}

#[test]
fn both_ends_of_an_arc_take_the_same_tolerance() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let radius = 2.0;
    let at = |angle: f64| Point2::new(radius * angle.cos(), radius * angle.sin());
    for [start, end] in [[0.0, FRAC_PI_2], [FRAC_PI_2, 0.0], [-FRAC_PI_2, PI]] {
        let arc = SketchGeometry::arc(
            Point2::new(0.0, 0.0),
            Length::new(radius).unwrap(),
            cadmpeg_ir::scalar::Angle::new(start).unwrap(),
            cadmpeg_ir::scalar::Angle::new(end).unwrap(),
        )
        .unwrap();
        let outward = if end > start { 1.0 } else { -1.0 };
        for (angle, outward) in [(start, -outward), (end, outward)] {
            for (factor, within) in [(-50.0, true), (0.5, true), (1.5, false)] {
                let beyond = outward * factor * EPS_CONTAINMENT_LINEAR / radius;
                assert_eq!(
                    point_on_sketch_curve(at(angle + beyond), &arc, EPS_CONTAINMENT_LINEAR),
                    within,
                    "[{start}, {end}] at {angle}, {factor}"
                );
            }
        }
    }
}

#[test]
fn unbranched_closed_sketch_components_project_as_ordered_profiles() {
    let sketch = SketchId::mint("f3d:model:sketch#profile").unwrap();
    let line = |id: &str, start: Point2, end: Point2| {
        SketchEntity::new(
            SketchEntityId::mint(id).unwrap(),
            sketch.clone(),
            SketchGeometry::line(start, end).unwrap(),
        )
    };
    let entities = vec![
        line(
            "synthetic:test:id#line-a",
            Point2::new(0.0, 0.0),
            Point2::new(2.0, 0.0),
        ),
        line(
            "synthetic:test:id#line-b",
            Point2::new(2.0, 2.0),
            Point2::new(2.0, 0.0),
        ),
        line(
            "synthetic:test:id#line-c",
            Point2::new(2.0, 2.0),
            Point2::new(0.0, 2.0),
        ),
        line(
            "synthetic:test:id#line-d",
            Point2::new(0.0, 2.0 + 5.0e-7),
            Point2::new(0.0, 0.0),
        ),
        line(
            "synthetic:test:id#open-line",
            Point2::new(10.0, 0.0),
            Point2::new(11.0, 0.0),
        ),
        SketchEntity::new(
            SketchEntityId::mint("synthetic:test:id#circle").unwrap(),
            sketch.clone(),
            SketchGeometry::circle(Point2::new(20.0, 20.0), Length::new(3.0).unwrap()).unwrap(),
        ),
    ];

    let profiles = crate::test_support::with_decode_context(|decode_ctx| {
        closed_sketch_profiles(decode_ctx, &sketch, &entities, 1.0e-6)
    })
    .unwrap();
    assert_eq!(profiles.len(), 2);
    assert_eq!(profiles[0].len(), 1);
    assert_eq!(
        profiles[0][0].entity,
        SketchEntityId::mint("synthetic:test:id#circle").unwrap()
    );
    assert_eq!(
        profiles[1]
            .iter()
            .map(|entity_use| (entity_use.entity.as_str(), entity_use.reversed))
            .collect::<Vec<_>>(),
        [
            ("synthetic:test:id#line-a", false),
            ("synthetic:test:id#line-b", true),
            ("synthetic:test:id#line-c", false),
            ("synthetic:test:id#line-d", false),
        ]
    );
}

#[test]
fn branched_line_graph_projects_each_bounded_face() {
    let sketch = SketchId::mint("f3d:model:sketch#branched-profile").unwrap();
    let entities = vec![
        line_entity(
            &sketch,
            "synthetic:test:id#bottom-left",
            (0.0, 0.0),
            (1.0, 0.0),
        ),
        line_entity(
            &sketch,
            "synthetic:test:id#bottom-right",
            (1.0, 0.0),
            (2.0, 0.0),
        ),
        line_entity(&sketch, "synthetic:test:id#right", (2.0, 0.0), (2.0, 1.0)),
        line_entity(
            &sketch,
            "synthetic:test:id#top-right",
            (2.0, 1.0),
            (1.0, 1.0),
        ),
        line_entity(
            &sketch,
            "synthetic:test:id#top-left",
            (1.0, 1.0),
            (0.0, 1.0),
        ),
        line_entity(&sketch, "synthetic:test:id#left", (0.0, 1.0), (0.0, 0.0)),
        line_entity(&sketch, "synthetic:test:id#divider", (1.0, 0.0), (1.0, 1.0)),
    ];

    let profiles = crate::test_support::with_decode_context(|decode_ctx| {
        closed_sketch_profiles(decode_ctx, &sketch, &entities, 1.0e-6)
    })
    .unwrap();
    assert_eq!(profiles.len(), 2);
    assert!(profiles.iter().all(|profile| profile.len() == 4));
    assert!(profiles.iter().all(|profile| profile
        .iter()
        .any(|entity_use| entity_use.entity.as_str() == "synthetic:test:id#divider")));
}

#[test]
fn branched_line_graph_with_a_shared_corner_projects_bounded_faces() {
    let sketch = SketchId::mint("f3d:model:sketch#shared-corner-profile").unwrap();
    let entities = vec![
        line_entity(
            &sketch,
            "synthetic:test:id#outer-bottom",
            (0.0, 0.0),
            (31.0, 0.0),
        ),
        line_entity(
            &sketch,
            "synthetic:test:id#outer-right",
            (31.0, 0.0),
            (31.0, 47.0),
        ),
        line_entity(
            &sketch,
            "synthetic:test:id#outer-top",
            (31.0, 47.0),
            (0.0, 47.0),
        ),
        line_entity(
            &sketch,
            "synthetic:test:id#outer-left",
            (0.0, 47.0),
            (0.0, 0.0),
        ),
        line_entity(
            &sketch,
            "synthetic:test:id#inner-top",
            (0.0, 47.0),
            (9.0, 47.0),
        ),
        line_entity(
            &sketch,
            "synthetic:test:id#inner-right",
            (9.0, 47.0),
            (9.0, 41.0),
        ),
        line_entity(
            &sketch,
            "synthetic:test:id#inner-bottom",
            (9.0, 41.0),
            (0.0, 41.0),
        ),
        line_entity(
            &sketch,
            "synthetic:test:id#inner-left",
            (0.0, 41.0),
            (0.0, 47.0),
        ),
    ];

    let profiles = crate::test_support::with_decode_context(|decode_ctx| {
        closed_sketch_profiles(decode_ctx, &sketch, &entities, 1.0e-6)
    })
    .unwrap();
    assert_eq!(
        profiles
            .iter()
            .flat_map(|profile| profile
                .iter()
                .map(|entity_use| (entity_use.entity.as_str(), entity_use.reversed)))
            .collect::<Vec<_>>(),
        [
            ("synthetic:test:id#outer-left", false),
            ("synthetic:test:id#outer-bottom", false),
            ("synthetic:test:id#outer-right", false),
            ("synthetic:test:id#outer-top", false),
            ("synthetic:test:id#inner-top", false),
            ("synthetic:test:id#inner-right", false),
            ("synthetic:test:id#inner-bottom", false),
            ("synthetic:test:id#inner-left", false),
        ]
    );
}

#[test]
fn an_arc_shorter_than_twice_the_tolerance_has_no_strict_interior() {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    let tolerance = 0.1;

    // A unit quarter arc is much longer than twice the tolerance, so its
    // midpoint lies strictly inside it and both endpoints do not.
    assert!(angle_strictly_inside_arc(
        FRAC_PI_2 / 2.0,
        0.0,
        FRAC_PI_2,
        1.0,
        tolerance
    ));
    assert!(!angle_strictly_inside_arc(
        0.0, 0.0, FRAC_PI_2, 1.0, tolerance
    ));
    assert!(!angle_strictly_inside_arc(
        FRAC_PI_2, 0.0, FRAC_PI_2, 1.0, tolerance
    ));

    // Exactly twice the tolerance: the interval closes and its own midpoint is
    // outside. The boundary answers false; it does not answer with a capped
    // fraction of the span.
    let end = 2.0 * tolerance;
    assert!(!angle_strictly_inside_arc(
        end / 2.0,
        0.0,
        end,
        1.0,
        tolerance
    ));
    // A hair longer, and the midpoint is strictly inside again.
    let end = 2.0 * tolerance * (1.0 + 1e-9);
    assert!(angle_strictly_inside_arc(
        end / 2.0,
        0.0,
        end,
        1.0,
        tolerance
    ));

    // A tiny radius shortens the arc the same way a tiny angular span does.
    assert!(!angle_strictly_inside_arc(PI, 0.0, TAU, 1e-9, tolerance));

    // A zero tolerance leaves every interior angle strictly inside, and the
    // endpoints outside, with no division by a capped span.
    assert!(angle_strictly_inside_arc(FRAC_PI_2, 0.0, PI, 1.0, 0.0));
    assert!(!angle_strictly_inside_arc(0.0, 0.0, PI, 1.0, 0.0));
}

#[test]
fn numerical_audit_line_circle_intersections_are_scale_invariant() {
    for radius in [1.0e-150, 1.0e-4, 1.0, 1.0e150] {
        let circle = ProfileBoundarySegment::Arc {
            center: Point2::new(0.0, 0.0),
            radius: positive_radius(radius),
            start_angle: 0.0,
            end_angle: std::f64::consts::TAU,
        };
        assert!(super::line_arc_intersection_points(
            (
                Point2::new(-radius, 2.0 * radius),
                Point2::new(radius, 2.0 * radius)
            ),
            &circle
        )
        .unwrap()
        .iter()
        .all(Option::is_none));
        let tangent = super::line_arc_intersection_points(
            (Point2::new(-radius, radius), Point2::new(radius, radius)),
            &circle,
        )
        .unwrap();
        assert_eq!(
            tangent.into_iter().flatten().collect::<Vec<_>>(),
            vec![Point2::new(0.0, radius)]
        );
    }
}

#[test]
fn numerical_followup_profile_speed_bound_retains_common_weights() {
    for weight in [1.0, 1e-200, 1e200] {
        let curve = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![0., 0., 1., 1.],
            vec![Point2::new(0., 0.), Point2::new(1., 0.)],
            Some(vec![weight; 2]),
            false,
        )
        .unwrap();
        assert_eq!(super::nurbs_speed_bound(&curve), Some(1.0));
    }
}

#[test]
fn implicit_profile_unit_weights_match_explicit_units() {
    let points = vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)];
    let implicit = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        points.clone(),
        None,
        false,
    )
    .expect("polynomial pcurve");
    let explicit = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        points,
        Some(vec![1.0, 1.0]),
        false,
    )
    .expect("unit-weight pcurve");
    assert_eq!(
        super::nurbs_speed_bound(&implicit),
        super::nurbs_speed_bound(&explicit)
    );
}

#[test]
fn numerical_followup_boolean_line_arc_matches_point_intersections() {
    let radius = 1e-4;
    let arc = ProfileBoundarySegment::Arc {
        center: Point2::new(0., 0.),
        radius: positive_radius(radius),
        start_angle: 0.,
        end_angle: std::f64::consts::TAU,
    };
    let line = ProfileBoundarySegment::Line {
        start: Point2::new(-radius, 2. * radius),
        end: Point2::new(radius, 2. * radius),
    };
    assert!(!super::boundary_segments_intersect(&line, &arc));
    let point = ProfileBoundarySegment::Line {
        start: Point2::new(radius, 0.),
        end: Point2::new(radius, 0.),
    };
    assert!(super::boundary_segments_intersect(&point, &arc));
}

#[test]
fn scaled_planar_intersections_preserve_separation_and_witnesses() {
    for r in [1e-200, 1e-100, 1., 1e200] {
        let a = Point2::new(0., 0.);
        let b = Point2::new(r, 0.);
        assert!(!super::segments_intersect(
            (a, b),
            (Point2::new(0., 2. * r), Point2::new(r, 2. * r))
        ));
        assert!(super::segments_intersect(
            (a, Point2::new(r, r)),
            (Point2::new(0., r), b)
        ));
        assert_eq!(super::point_distance(a, b), r);
        assert_eq!(
            super::point_segment_distance(Point2::new(0.5 * r, r), (a, b)),
            r
        );
        let arc = |x| ProfileBoundarySegment::Arc {
            center: Point2::new(x, 0.),
            radius: positive_radius(r),
            start_angle: 0.,
            end_angle: std::f64::consts::TAU,
        };
        let points = super::arc_intersection_points(&arc(0.), &arc(r)).unwrap();
        assert_eq!(points.iter().flatten().count(), 2);
        assert!(super::boundary_segments_intersect(&arc(0.), &arc(r)));
        for point in points.into_iter().flatten() {
            assert!((point.u / r - 0.5).abs() <= 4. * f64::EPSILON);
        }
    }
}

#[test]
fn disparate_segment_and_point_scales_preserve_distance() {
    let segment = (Point2::new(0., 0.), Point2::new(1e-200, 0.));
    assert_eq!(
        super::point_segment_distance(Point2::new(0., 1e200), segment),
        1e200
    );
    let arc = ProfileBoundarySegment::Arc {
        center: Point2::new(0., 0.),
        radius: positive_radius(1e-6),
        start_angle: 0.,
        end_angle: std::f64::consts::TAU,
    };
    assert!(super::line_arc_intersection_points(
        (Point2::new(-1e200, 1.), Point2::new(1e200, 1.)),
        &arc
    )
    .unwrap()
    .iter()
    .all(Option::is_none));
}

const LARGE_LINE_TOLERANCE: f64 = 1e-6;
#[test]
fn numerical_0922b_line_arc_crossings() {
    let arc = ProfileBoundarySegment::Arc {
        center: Point2::new(0., 0.),
        radius: positive_radius(0.001),
        start_angle: 0.,
        end_angle: std::f64::consts::TAU,
    };
    for half in [0.001, 1., 1e4] {
        let points = super::line_arc_intersection_points(
            (Point2::new(-half, 0.), Point2::new(half, 0.)),
            &arc,
        )
        .unwrap();
        println!("Fusion line[-{half},{half}],r=.001 => {points:?}");
        assert_eq!(
            points.into_iter().flatten().collect::<Vec<_>>(),
            vec![Point2::new(-0.001, 0.), Point2::new(0.001, 0.)]
        );
    }
}
#[test]
fn numerical_0922b_large_line_crossing() {
    for s in [1., 1e200] {
        let a = ProfileBoundarySegment::Line {
            start: Point2::new(-s, 0.),
            end: Point2::new(s, 0.),
        };
        let b = ProfileBoundarySegment::Line {
            start: Point2::new(0., -s),
            end: Point2::new(0., s),
        };
        let r = analytic_segment_intersections(&a, &b).unwrap();
        println!("Fusion crossing scale{s:e}: {r:?}");
        assert_eq!(
            r.into_iter().flatten().collect::<Vec<_>>(),
            vec![Point2::new(0., 0.)]
        );
    }
}
#[test]
fn numerical_0922b_large_line_split() {
    for scale in [1., 1e200] {
        let line = SketchGeometry::line(Point2::new(0., 0.), Point2::new(scale, 0.)).unwrap();
        let r = super::arrangement_split_parameters(
            &line,
            [0., 1.],
            &[Point2::new(0.5 * scale, 0.)],
            LARGE_LINE_TOLERANCE,
        )
        .unwrap()
        .unwrap();
        println!("Fusion split scale{scale:e}: {r:?}");
        assert_eq!(r, vec![0., 0.5, 1.]);
    }
}
#[test]
fn numerical_0922b_wide_segment_incidence() {
    for scale in [1., 1e308] {
        let r = super::point_segment_distance(
            Point2::new(0., 0.),
            (Point2::new(-scale, 0.), Point2::new(scale, 0.)),
        );
        println!("Fusion segment[-{scale:e},{scale:e}],origin distance{r:e}");
        assert_eq!(r, 0.);
    }
}

mod arrangement_routes;
mod branched_profiles;
mod certified_boundaries;
mod circular_regions;
mod exact_arc_containment;
mod predicates;
mod profile_work;
const EPS_CONTAINMENT_LINEAR: f64 = 1.0e-6;
const EPS_CONTAINMENT_DISTANCE: f64 = 1.0e-9;

mod loop_containment;

#[test]
fn arrangement_cycle_work_admits_linear_ring_bound() {
    assert_eq!(super::arrangement_cycle_work(1_000, 1_000), Some(2_001));
}

#[test]
fn sketch_arrangement_faces_skips_the_arrangement_when_local_work_runs_out() {
    let (sketch, entities, _, _) = coincident_circle_arc_arrangement();
    let work = ProfileGeometryWork::with_arrangement_work(0);
    crate::test_support::with_decode_context(|ctx| {
        let faces =
            sketch_arrangement_faces(&sketch, &entities, EPS_ARRANGEMENT_SESSION, &work, ctx)
                .expect("an exhausted local slice skips the arrangement");
        assert!(faces.is_none());
        assert!(ctx.resource_refusal().is_none());
    });
    work.finish_selection();
    let losses = work.losses();
    let [loss] = losses.as_slice() else {
        panic!("expected one loss, got {losses:?}");
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::FeatureProfileArrangementCapped.kind()
    );
    assert_eq!(
        loss.message,
        format!(
            "1 extrude profile selection(s) skipped the sketch arrangement search because the arrangement walks exceeded MAX_ARRANGEMENT_WALK_WORK ({MAX_ARRANGEMENT_WALK_WORK})."
        )
    );
}

#[test]
fn sketch_arrangement_faces_within_local_work_reports_no_loss() {
    let (sketch, entities, _, _) = coincident_circle_arc_arrangement();
    let work = local_profile_work();
    let faces = crate::test_support::with_decode_context(|ctx| {
        sketch_arrangement_faces(&sketch, &entities, EPS_ARRANGEMENT_SESSION, &work, ctx)
    })
    .expect("arrangement collection admitted");
    assert!(faces.is_some());
    work.finish_selection();
    assert!(work.losses().is_empty());
}

/// `count` edges of one entity that close into a ring.
fn ring_edges(count: usize) -> Vec<super::SketchArrangementEdge> {
    let entity = SketchEntityId::mint("synthetic:test:id#ring").unwrap();
    let boundary = forward_boundary_use(entity, [0.0, 1.0]);
    (0..count)
        .map(|index| super::SketchArrangementEdge {
            nodes: [index, (index + 1) % count],
            boundary: boundary.clone(),
            entity: 0,
            polyline: Vec::new(),
            coincident: Vec::new(),
        })
        .collect()
}

#[test]
fn arrangement_cycle_scan_skips_when_its_work_count_overflows() {
    let mut edges = ring_edges(3);
    assert_eq!(super::arrangement_cycle_work(edges.len(), usize::MAX), None);
    // An unlimited counter shows the overflow, not the limit, ends the scan.
    let budget = WorkBudget::new(usize::MAX);
    crate::test_support::with_decode_context(|ctx| {
        super::arrangement_retain_cycle_edges(&mut edges, usize::MAX, &budget, ctx).unwrap();
        assert!(ctx.resource_refusal().is_none());
    });
    assert!(budget.exhausted());
    assert_eq!(edges.len(), 3);
}

#[test]
fn arrangement_ring_cycle_scan_skips_past_local_budget() {
    let mut edges = ring_edges(500);
    let budget = cadmpeg_core::decode::WorkBudget::new(1);
    crate::test_support::with_decode_context(|ctx| {
        super::arrangement_retain_cycle_edges(&mut edges, 500, &budget, ctx).unwrap();
    });
    assert!(budget.exhausted());
    assert_eq!(edges.len(), 500);
}

#[test]
fn arrangement_focus_keeps_only_curves_with_connected_boxes() {
    let (mut sketch, mut entities, line_id, _) = coincident_circle_arc_arrangement();
    let far_id = SketchEntityId::mint("synthetic:test:id#far-circle").unwrap();
    entities.push(SketchEntity::new(
        far_id.clone(),
        sketch.id.clone(),
        SketchGeometry::circle(Point2::new(50.0, 0.0), Length::new(1.0).unwrap()).unwrap(),
    ));
    let mut loops = sketch.profiles.clone();
    loops.push(vec![SketchEntityUse {
        entity: far_id.clone(),
        reversed: false,
    }]);
    sketch.profiles = loops;

    let focus = std::collections::HashSet::from([line_id]);
    let (near, near_entities) =
        super::arrangement_focus(&sketch, &entities, &focus, 1.0e-7).expect("far circle dropped");
    assert_eq!(near_entities.len(), 3);
    assert_eq!(near.profiles.len(), 2);
    let profile_work = local_profile_work();
    let faces = crate::test_support::with_decode_context(|decode_ctx| {
        sketch_arrangement_faces(&near, &near_entities, 1.0e-7, &profile_work, decode_ctx)
    })
    .unwrap()
    .expect("faces of the near curves");
    assert_eq!(faces.len(), 2);

    let focus = std::collections::HashSet::from([far_id]);
    let (far, far_entities) =
        super::arrangement_focus(&sketch, &entities, &focus, 1.0e-7).expect("near curves dropped");
    assert_eq!(far_entities.len(), 1);
    assert_eq!(far.profiles.len(), 1);

    // A focus in both groups keeps the whole arrangement.
    let focus =
        std::collections::HashSet::from([entities[0].id().clone(), entities[3].id().clone()]);
    assert!(super::arrangement_focus(&sketch, &entities, &focus, 1.0e-7).is_none());
}

fn forward_boundary_use(
    entity: SketchEntityId,
    parameter_range: [f64; 2],
) -> crate::design::profiles::SketchProfileBoundaryUse {
    crate::design::profiles::SketchProfileBoundaryUse {
        entity,
        parameter_range: cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new(
            parameter_range,
        )
        .unwrap(),
        reversed: false,
    }
}

fn boundary_overlap_entity(name: &str, geometry: SketchGeometry) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
        SketchId::mint("synthetic:test:id#boundary-overlap").unwrap(),
        geometry,
    )
}

#[test]
fn coincident_line_boundary_requires_positive_length_overlap() {
    let line = |name, start, end| {
        boundary_overlap_entity(
            name,
            SketchGeometry::line(Point2::new(start, 0.0), Point2::new(end, 0.0)).unwrap(),
        )
    };
    let carrier = line("carrier", 0.0, 2.0);
    let boundary = forward_boundary_use(carrier.id().clone(), [0.25, 0.75]);
    let entities = [carrier];
    for (name, start, end, expected) in [
        ("reversed", 1.25, 0.75, true),
        ("partial", 1.0, 3.0, true),
        ("touching", 1.5, 2.0, false),
        ("apart", 2.0, 3.0, false),
    ] {
        assert_eq!(
            super::curve_overlaps_boundary_use(
                &line(name, start, end),
                &boundary,
                &entities,
                EPS_ARRANGEMENT_SESSION
            ),
            expected
        );
    }
}

#[test]
fn coincident_circle_boundary_checks_center_radius_and_arc_length() {
    let circle = |name, u, radius| {
        boundary_overlap_entity(
            name,
            SketchGeometry::circle(Point2::new(u, 0.0), Length::new(radius).unwrap()).unwrap(),
        )
    };
    let carrier = circle("carrier", 0.0, 2.0);
    let boundary = forward_boundary_use(carrier.id().clone(), [0.0, std::f64::consts::FRAC_PI_2]);
    let entities = [carrier];
    for (name, center, radius, expected) in [
        ("coincident", 0.0, 2.0, true),
        ("other-center", 1.0, 2.0, false),
        ("other-radius", 0.0, 3.0, false),
    ] {
        assert_eq!(
            super::curve_overlaps_boundary_use(
                &circle(name, center, radius),
                &boundary,
                &entities,
                EPS_ARRANGEMENT_SESSION
            ),
            expected
        );
    }
}

/// A call reports its own assumption, and the open selection keeps both.
#[test]
fn a_call_reports_the_assumption_that_it_makes() {
    let work = ProfileGeometryWork::new();
    let flags = |at: usize| std::array::from_fn(|flag| flag == at);
    work.set_assumed_flags(flags(1));
    assert!(!work.assuming(|| ()).1);
    assert!(work.assuming(|| work.set_assumed_flags(flags(2))).1);
    let both = std::array::from_fn(|flag| flag == 1 || flag == 2);
    assert_eq!(work.assumed_flags(), both);
}

#[test]
fn profile_bounds_keep_the_tolerance_band_of_rational_curves() {
    let tolerance = 1.0e-5;
    let curve = |weight| {
        SketchEntity::new(
            SketchEntityId::mint("synthetic:test:id#curve").unwrap(),
            SketchId::mint("synthetic:test:id#sketch").unwrap(),
            SketchGeometry::Curve(PlanarCurve::Nurbs(
                cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
                    Some(vec![1.0, weight]),
                    false,
                )
                .unwrap(),
            )),
        )
    };
    let positive = curve(1.0e12);
    let bounds = super::Bounds::curve(&positive.geometry, tolerance).unwrap();
    assert!(!bounds.excludes(Point2::new(1.0 + tolerance - 1.0e-12, 0.0)));
    assert!(bounds.excludes(Point2::new(1.0 + tolerance + 1.0e-12, 0.0)));
    assert!(super::Bounds::curve(&curve(-1.0).geometry, tolerance).is_none());
}

#[test]
fn boundary_and_outside_witness_points_leave_region_selection_unresolved() {
    let sketch_id = SketchId::mint("synthetic:test:id#witness-negatives").unwrap();
    let entities = vec![
        line_entity(&sketch_id, "synthetic:test:id#l0", (0.0, 0.0), (2.0, 0.0)),
        line_entity(&sketch_id, "synthetic:test:id#l1", (2.0, 0.0), (2.0, 2.0)),
        line_entity(&sketch_id, "synthetic:test:id#l2", (2.0, 2.0), (0.0, 2.0)),
        line_entity(&sketch_id, "synthetic:test:id#l3", (0.0, 2.0), (0.0, 0.0)),
        line_entity(&sketch_id, "synthetic:test:id#l4", (2.0, 0.0), (4.0, 0.0)),
        line_entity(&sketch_id, "synthetic:test:id#l5", (4.0, 0.0), (4.0, 2.0)),
        line_entity(&sketch_id, "synthetic:test:id#l6", (4.0, 2.0), (2.0, 2.0)),
    ];
    let sketch = Sketch {
        id: sketch_id,
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 10.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    };
    let work = local_profile_work();
    crate::test_support::with_decode_context(|ctx| {
        let inside = arrangement_region_containing_points(
            &sketch,
            &entities,
            &[Point2::new(1.0, 1.0)],
            1.0e-7,
            &work,
            ctx,
        )
        .unwrap();
        assert!(inside.is_some());
        let boundary = arrangement_region_containing_points(
            &sketch,
            &entities,
            &[Point2::new(2.0, 1.0)],
            1.0e-7,
            &work,
            ctx,
        )
        .unwrap();
        assert!(boundary.is_none());
        let outside = arrangement_region_containing_points(
            &sketch,
            &entities,
            &[Point2::new(10.0, 10.0)],
            1.0e-7,
            &work,
            ctx,
        )
        .unwrap();
        assert!(outside.is_none());
    });
}

#[test]
fn closed_nonperiodic_nurbs_loop_resolves_its_region() {
    let sketch_id = SketchId::mint("synthetic:test:id#closed-nurbs").unwrap();
    let nurbs = |name: &str, degree: u32, knots: Vec<f64>, poles: Vec<(f64, f64)>| {
        SketchEntity::new(
            SketchEntityId::mint(name).unwrap(),
            sketch_id.clone(),
            SketchGeometry::Curve(PlanarCurve::Nurbs(
                cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                    degree,
                    knots,
                    poles.into_iter().map(|(u, v)| Point2::new(u, v)).collect(),
                    None,
                    false,
                )
                .unwrap(),
            )),
        )
    };
    let line = |name: &str, a: (f64, f64), b: (f64, f64), construction: bool| {
        SketchEntity::new(
            SketchEntityId::mint(name).unwrap(),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(a.0, a.1), Point2::new(b.0, b.1)).unwrap(),
        )
        .with_construction(construction)
    };
    let closed_a = nurbs(
        "synthetic:test:id#loop-a",
        2,
        vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
        vec![(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 0.0)],
    );
    let closed_b = nurbs(
        "synthetic:test:id#loop-b",
        2,
        vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
        vec![(10.0, 0.0), (12.0, 0.0), (12.0, 2.0), (10.0, 0.0)],
    );
    // Construction control-frame chord sitting inside loop-a must not split it.
    let frame_chord = line("synthetic:test:id#frame", (0.0, 0.0), (2.0, 0.0), true);
    let sketch = Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    };
    let work = local_profile_work();
    let tolerance = 1.0e-5;
    crate::test_support::with_decode_context(|ctx| {
        use super::arrangement_region_matching_curve_program;
        let two_loops = vec![closed_a.clone(), closed_b.clone(), frame_chord];
        let matched = arrangement_region_matching_curve_program(
            &sketch,
            &two_loops,
            &[closed_a.id().clone()],
            tolerance,
            &work,
            ctx,
        )
        .unwrap()
        .expect("single closed nonperiodic NURBS loop should resolve");
        let crate::design::profiles::SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } = &matched.region
        else {
            panic!("expected trimmed region");
        };
        assert!(hole_boundaries.is_empty());
        assert_eq!(outer_boundary.len(), 2);
        assert!(outer_boundary
            .iter()
            .all(|use_| use_.entity == *closed_a.id()));
        // Open NURBS curve alone bounds no region.
        let open = nurbs(
            "synthetic:test:id#open",
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![(0.0, 0.0), (1.0, 2.0), (2.0, 0.0)],
        );
        assert!(arrangement_region_matching_curve_program(
            &sketch,
            std::slice::from_ref(&open),
            &[open.id().clone()],
            tolerance,
            &work,
            ctx,
        )
        .unwrap()
        .is_none());
        // Multi-curve NURBS + line loop with a control-frame construction chord.
        let cap = line("synthetic:test:id#cap", (2.0, 0.0), (0.0, 0.0), false);
        let frame = line("synthetic:test:id#ctrl", (0.0, 0.0), (1.0, 2.0), true);
        let mixed = vec![open.clone(), cap.clone(), frame];
        let mixed_region = arrangement_region_matching_curve_program(
            &sketch,
            &mixed,
            &[open.id().clone(), cap.id().clone()],
            tolerance,
            &work,
            ctx,
        )
        .unwrap()
        .expect("NURBS+line loop should ignore construction control frame");
        let crate::design::profiles::SketchProfileRegion::Trimmed {
            outer_boundary: mixed_outer,
            hole_boundaries: mixed_holes,
        } = &mixed_region.region
        else {
            panic!("expected trimmed mixed region");
        };
        assert!(mixed_holes.is_empty());
        assert_eq!(mixed_outer.len(), 2);
        // Selecting only one curve of a two-curve loop matches no region.
        assert!(arrangement_region_matching_curve_program(
            &sketch,
            &mixed,
            &[open.id().clone()],
            tolerance,
            &work,
            ctx,
        )
        .unwrap()
        .is_none());
    });
}
