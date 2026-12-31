// SPDX-License-Identifier: Apache-2.0
use crate::design::feature_project::sweep_loft::closed_spatial_sketch_profiles;
use crate::design::sketch_project::SPATIAL_PROFILE_SEARCH_WORK;
use crate::design::sketches::{SpatialSketchEntity, SpatialSketchGeometry, SpatialSketchProfile};
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::design::ids::{SpatialSketchEntityId, SpatialSketchId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};

const EPS_PROFILE_CLOSE: f64 = 1.0e-6;

fn fixture() -> (SpatialSketchId, Vec<SpatialSketchEntity>) {
    let sketch = SpatialSketchId::mint("synthetic:test:spatial-profile#sketch").unwrap();
    let points = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(0.0, 2.0, 0.0),
    ];
    let mut entities = Vec::new();
    for index in 0..3 {
        entities.push(SpatialSketchEntity::new(
            SpatialSketchEntityId::mint(format!("synthetic:test:spatial-profile#line-{index}"))
                .unwrap(),
            sketch.clone(),
            SpatialSketchGeometry::line(points[index], points[(index + 1) % 3]).unwrap(),
        ));
    }
    entities.push(SpatialSketchEntity::new(
        SpatialSketchEntityId::mint("synthetic:test:spatial-profile#circle").unwrap(),
        sketch.clone(),
        SpatialSketchGeometry::circle(
            Point3::new(4.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            Length::new(1.0).unwrap(),
        )
        .unwrap(),
    ));
    (sketch, entities)
}

#[test]
fn spatial_profile_closed_loop_and_circle_keep_order() {
    let (_, entities) = fixture();
    let entities: Vec<_> = entities.iter().collect();
    let profiles = crate::test_support::with_decode_context(|decode_ctx| {
        closed_spatial_sketch_profiles(
            decode_ctx,
            &entities,
            EPS_PROFILE_CLOSE,
            &WorkBudget::new(SPATIAL_PROFILE_SEARCH_WORK),
        )
    })
    .unwrap()
    .expect("the search stays within its cap");
    assert_eq!(profiles.len(), 2);
    assert_eq!(profiles[0].boundary.len(), 1);
    assert_eq!(profiles[1].boundary.len(), 3);
}

#[test]
fn ends_that_a_chain_of_near_ends_joins_close_a_spatial_profile() {
    let (sketch, _) = fixture();
    let line = |key: &str, from: [f64; 2], to: [f64; 2]| {
        SpatialSketchEntity::new(
            SpatialSketchEntityId::mint(format!("synthetic:test:spatial-profile#{key}")).unwrap(),
            sketch.clone(),
            SpatialSketchGeometry::line(
                Point3::new(from[0], from[1], 0.0),
                Point3::new(to[0], to[1], 0.0),
            )
            .unwrap(),
        )
    };
    // The corner of the first and the third line is wider than the tolerance;
    // the near end of the fourth line, which hangs free, lies between their ends.
    let gap = EPS_PROFILE_CLOSE;
    let entities = [
        line("a", [0.0, 0.0], [2.0, 0.0]),
        line("b", [2.0, 0.0], [0.0, 2.0]),
        line("c", [0.0, 2.0], [1.8 * gap, 0.0]),
        line("d", [0.9 * gap, 0.0], [1.0, -3.0]),
    ];
    let entities: Vec<_> = entities.iter().collect();
    let profiles = crate::test_support::with_decode_context(|decode_ctx| {
        closed_spatial_sketch_profiles(
            decode_ctx,
            &entities,
            EPS_PROFILE_CLOSE,
            &WorkBudget::new(SPATIAL_PROFILE_SEARCH_WORK),
        )
    })
    .unwrap()
    .expect("the search stays within its cap");
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].boundary.len(), 3);
}

#[test]
fn spatial_profile_search_skips_the_sketch_when_its_cap_runs_out() {
    let (_, entities) = fixture();
    let entities: Vec<_> = entities.iter().collect();
    let budget = WorkBudget::new(1);
    let profiles = crate::test_support::with_decode_context(|decode_ctx| {
        closed_spatial_sketch_profiles(decode_ctx, &entities, EPS_PROFILE_CLOSE, &budget)
    })
    .unwrap();
    assert_eq!(profiles, None);
    assert!(budget.exhausted());
}

#[test]
fn an_elliptical_arc_closes_a_spatial_profile_loop() {
    let sketch = SpatialSketchId::mint("synthetic:test:spatial-profile#sketch").unwrap();
    let entity = |key: &str, geometry: Option<SpatialSketchGeometry>| {
        SpatialSketchEntity::new(
            SpatialSketchEntityId::mint(format!("synthetic:test:spatial-profile#{key}")).unwrap(),
            sketch.clone(),
            geometry.unwrap(),
        )
    };
    let origin = Point3::new(0.0, 0.0, 0.0);
    let major_end = Point3::new(2.0, 0.0, 0.0);
    let minor_end = Point3::new(0.0, 1.0, 0.0);
    let entities = [
        entity(
            "arc",
            SpatialSketchGeometry::ellipse(
                origin,
                [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)],
                [
                    PositiveLength::new(2.0).unwrap(),
                    PositiveLength::new(1.0).unwrap(),
                ],
                Some([
                    Angle::new(0.0).unwrap(),
                    Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
                ]),
            ),
        ),
        entity("minor", SpatialSketchGeometry::line(minor_end, origin)),
        entity("major", SpatialSketchGeometry::line(origin, major_end)),
    ];
    let entities: Vec<_> = entities.iter().collect();
    let profiles = crate::test_support::with_decode_context(|decode_ctx| {
        closed_spatial_sketch_profiles(
            decode_ctx,
            &entities,
            EPS_PROFILE_CLOSE,
            &WorkBudget::new(SPATIAL_PROFILE_SEARCH_WORK),
        )
    })
    .unwrap()
    .expect("the search stays within its cap");
    let [profile] = profiles.as_slice() else {
        panic!("one profile, got {profiles:?}");
    };
    assert_eq!(profile.boundary.len(), 3);
}

fn profiles_of(curves: &[SpatialSketchGeometry]) -> Vec<SpatialSketchProfile> {
    let sketch = SpatialSketchId::mint("synthetic:test:spatial-profile#sketch").unwrap();
    let entities = curves
        .iter()
        .enumerate()
        .map(|(index, geometry)| {
            let id = format!("synthetic:test:spatial-profile#curve-{index}");
            SpatialSketchEntity::new(
                SpatialSketchEntityId::mint(id).unwrap(),
                sketch.clone(),
                geometry.clone(),
            )
        })
        .collect::<Vec<_>>();
    crate::test_support::with_decode_context(|decode_ctx| {
        closed_spatial_sketch_profiles(
            decode_ctx,
            &entities.iter().collect::<Vec<_>>(),
            EPS_PROFILE_CLOSE,
            &WorkBudget::new(SPATIAL_PROFILE_SEARCH_WORK),
        )
    })
    .unwrap()
    .expect("the search stays within its cap")
}

#[test]
fn an_arc_and_its_chord_are_a_spatial_profile_and_two_lines_are_none() {
    let (left, right) = (Point3::new(-1.0, 0.0, 3.0), Point3::new(1.0, 0.0, 3.0));
    let chord = SpatialSketchGeometry::line(left, right).unwrap();
    let arc = SpatialSketchGeometry::arc(
        Point3::new(0.0, 0.0, 3.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        Length::new(1.0).unwrap(),
        [0.0, std::f64::consts::PI].map(|angle| Angle::new(angle).unwrap()),
    )
    .unwrap();
    let half_disc = profiles_of(&[chord.clone(), arc]);
    let [profile] = half_disc.as_slice() else {
        panic!("one profile: {half_disc:?}");
    };
    assert_eq!(
        profile
            .boundary
            .iter()
            .map(|usage| usage.reversed)
            .collect::<Vec<_>>(),
        [false, false]
    );
    let normal = profile.normal.as_raw();
    assert!((normal.z - 1.0).abs() < 1.0e-12, "{normal:?}");
    assert!(profiles_of(&[chord.clone(), chord]).is_empty());
}

#[test]
fn a_line_that_hangs_on_a_spatial_loop_does_not_take_its_profile() {
    let points = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(0.0, 2.0, 0.0),
        Point3::new(5.0, 5.0, 5.0),
    ];
    let line =
        |from: usize, to: usize| SpatialSketchGeometry::line(points[from], points[to]).unwrap();
    for hanging in [line(3, 0), line(1, 3)] {
        for last in [false, true] {
            let mut curves = vec![line(0, 1), line(1, 2), line(2, 0)];
            curves.insert(if last { 3 } else { 0 }, hanging.clone());
            let profiles = profiles_of(&curves);
            assert_eq!(profiles.len(), 1);
            assert_eq!(profiles[0].boundary.len(), 3);
        }
    }
}

#[test]
fn small_planar_spatial_loop_is_not_dropped_by_area_length_mismatch() {
    let sketch = SpatialSketchId::mint("synthetic:test:spatial-profile#small").unwrap();
    let corners = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(0.02, 0.0, 0.0),
        Point3::new(0.02, 0.02, 0.0),
        Point3::new(0.0, 0.02, 0.0),
    ];
    let entities = (0..4)
        .map(|i| {
            SpatialSketchEntity::new(
                SpatialSketchEntityId::mint(format!("synthetic:test:spatial-profile#s-{i}"))
                    .unwrap(),
                sketch.clone(),
                SpatialSketchGeometry::line(corners[i], corners[(i + 1) % 4]).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    let refs = entities.iter().collect::<Vec<_>>();
    let profiles = crate::test_support::with_decode_context(|decode_ctx| {
        closed_spatial_sketch_profiles(
            decode_ctx,
            &refs,
            1.0e-3,
            &WorkBudget::new(SPATIAL_PROFILE_SEARCH_WORK),
        )
    })
    .unwrap()
    .expect("within budget");
    assert_eq!(profiles.len(), 1);
}

#[test]
fn non_planar_arc_in_loop_is_rejected_as_spatial_profile() {
    let planar_curves = [
        SpatialSketchGeometry::line(Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0))
            .unwrap(),
        SpatialSketchGeometry::arc(
            Point3::new(5.0, 0.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Length::new(5.0).unwrap(),
            [
                Angle::new(0.0).unwrap(),
                Angle::new(std::f64::consts::PI).unwrap(),
            ],
        )
        .unwrap(),
    ];
    let planar = profiles_of(&planar_curves);
    assert_eq!(planar.len(), 1, "line and semicircle lie in y=0 plane");
    assert!((planar[0].normal.as_raw().y.abs() - 1.0).abs() < EPS_PROFILE_CLOSE);
    let three_curves = [
        SpatialSketchGeometry::line(Point3::new(-5.0, 0.0, 0.0), Point3::new(0.0, -5.0, 0.0))
            .unwrap(),
        SpatialSketchGeometry::line(Point3::new(0.0, -5.0, 0.0), Point3::new(5.0, 0.0, 0.0))
            .unwrap(),
        SpatialSketchGeometry::arc(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Length::new(5.0).unwrap(),
            [
                Angle::new(0.0).unwrap(),
                Angle::new(std::f64::consts::PI).unwrap(),
            ],
        )
        .unwrap(),
    ];
    assert!(
        profiles_of(&three_curves).is_empty(),
        "3-curve loop has arc bowing out of z=0 plane"
    );
}
