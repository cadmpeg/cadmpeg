// SPDX-License-Identifier: Apache-2.0

use super::super::MAX_SUBDIVISIONS;
use super::*;
use crate::loss::F3dLossCode;

const EPS_DENSIFICATION_REGION: f64 = 1.0e-6;
const EPS_SHARED_ARRANGEMENT: f64 = 1.0e-6;

fn densification_loss_message(selections: usize) -> String {
    format!(
        "{selections} extrude profile selection(s) skipped a certified profile test because a curve span needed more than MAX_SUBDIVISIONS ({MAX_SUBDIVISIONS}) tubes."
    )
}

fn assert_one_densification_loss(work: &ProfileGeometryWork) {
    let losses = work.losses();
    let [loss] = losses.as_slice() else {
        panic!("expected one loss, got {losses:?}");
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureProfileDensificationCapped.kind()
    );
    assert_eq!(loss.message, densification_loss_message(1));
}

#[test]
fn subdivision_count_skips_a_span_past_max_subdivisions() {
    let work = super::local_profile_work();
    assert_eq!(
        super::super::subdivision_count(MAX_SUBDIVISIONS, 1.0, &work),
        Some(100_000)
    );
    work.finish_selection();
    assert!(work.losses().is_empty());

    assert_eq!(
        super::super::subdivision_count(MAX_SUBDIVISIONS + 1.0, 1.0, &work),
        None
    );
    work.finish_selection();
    assert_one_densification_loss(&work);
}

/// A triangle bounded by a NURBS with optional `weights` and a line, so its
/// boundary is a certified loop, and optionally a circle inside it.
fn spline_triangle_sketch(
    weights: Option<Vec<f64>>,
    with_circle: bool,
) -> (Sketch, Vec<SketchEntity>) {
    let sketch_id = SketchId::mint("synthetic:test:id#densification").unwrap();
    let spline_id = SketchEntityId::mint("synthetic:test:id#densification-spline").unwrap();
    let closing_id = SketchEntityId::mint("synthetic:test:id#densification-closing").unwrap();
    let circle_id = SketchEntityId::mint("synthetic:test:id#densification-circle").unwrap();
    let spline = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 0.5, 1.0, 1.0],
        vec![
            Point2::new(0.0, 0.0),
            Point2::new(4.0, 0.0),
            Point2::new(4.0, 4.0),
        ],
        weights,
        false,
    )
    .unwrap();
    let mut entities = vec![
        SketchEntity::new(
            spline_id.clone(),
            sketch_id.clone(),
            SketchGeometry::Curve(PlanarCurve::Nurbs(spline)),
        ),
        SketchEntity::new(
            closing_id.clone(),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(4.0, 4.0), Point2::new(0.0, 0.0)).unwrap(),
        ),
    ];
    let mut profiles = vec![vec![
        SketchEntityUse {
            entity: spline_id,
            reversed: false,
        },
        SketchEntityUse {
            entity: closing_id,
            reversed: false,
        },
    ]];
    if with_circle {
        entities.push(SketchEntity::new(
            circle_id.clone(),
            sketch_id.clone(),
            SketchGeometry::circle(Point2::new(3.0, 1.0), Length::new(0.5).unwrap()).unwrap(),
        ));
        profiles.push(vec![SketchEntityUse {
            entity: circle_id,
            reversed: false,
        }]);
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
    (sketch, entities)
}

fn region_at(
    sketch: &Sketch,
    entities: &[SketchEntity],
    point: Point3,
    work: &ProfileGeometryWork,
) -> Result<Option<SketchProfileRegion>, cadmpeg_core::CodecError> {
    crate::test_support::with_decode_context(|ctx| {
        super::region_containing_points(
            sketch,
            entities,
            &[point],
            EPS_DENSIFICATION_REGION,
            work,
            ctx,
        )
    })
}

#[test]
fn region_containing_points_resolves_a_certified_loop_within_max_subdivisions() {
    let (sketch, entities) = spline_triangle_sketch(None, false);
    let work = super::local_profile_work();
    let region = region_at(&sketch, &entities, Point3::new(3.0, 1.0, 0.0), &work).unwrap();
    assert_eq!(
        region,
        Some(SketchProfileRegion::loops(0, Vec::new()).unwrap())
    );
    work.finish_selection();
    assert!(work.losses().is_empty());
}

#[test]
fn region_containing_points_resolves_a_circle_inside_a_certified_loop() {
    let (sketch, entities) = spline_triangle_sketch(None, true);
    let work = super::local_profile_work();
    let region = region_at(&sketch, &entities, Point3::new(1.0, 0.5, 0.0), &work).unwrap();
    assert_eq!(
        region,
        Some(SketchProfileRegion::loops(0, vec![1]).unwrap())
    );
    work.finish_selection();
    assert!(work.losses().is_empty());
}

/// A near-zero interior weight leaves the triangle unchanged but makes the
/// rational speed bound so large that a span needs more than
/// `MAX_SUBDIVISIONS` tubes.
#[test]
fn region_containing_points_skips_a_near_degenerate_nurbs_past_max_subdivisions() {
    let (sketch, entities) = spline_triangle_sketch(Some(vec![1.0, 1.0e-9, 1.0]), true);
    let work = super::local_profile_work();
    let region = region_at(&sketch, &entities, Point3::new(1.0, 0.5, 0.0), &work).unwrap();
    assert_eq!(region, None);
    work.finish_selection();
    assert_one_densification_loss(&work);
}

#[test]
fn island_assumptions_report_one_loss_per_selection() {
    let work = super::local_profile_work();
    work.note_island_absence_assumed();
    work.note_polyline_side_assumed();
    work.finish_selection();
    work.note_polyline_side_assumed();
    work.finish_selection();
    work.finish_selection();
    let losses = work
        .losses()
        .into_iter()
        .map(|loss| {
            (
                loss.code,
                loss.message.split(' ').next().unwrap_or("").to_owned(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        losses,
        [
            (
                F3dLossCode::FeatureProfileIslandAbsenceAssumed.kind(),
                "1".to_owned()
            ),
            (
                F3dLossCode::FeatureProfilePolylineSideAssumed.kind(),
                "2".to_owned()
            ),
        ]
    );
}

fn square_corners() -> [Point2; 4] {
    [
        Point2::new(0.0, 0.0),
        Point2::new(10.0, 0.0),
        Point2::new(10.0, 10.0),
        Point2::new(0.0, 10.0),
    ]
}

/// A square of four lines in a sketch with no profile loops.
fn square_sketch() -> (Sketch, Vec<SketchEntity>) {
    let sketch_id = SketchId::mint("synthetic:test:id#shared-square").unwrap();
    let corners = square_corners();
    let entities = (0..corners.len())
        .map(|side| {
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:id#shared-square-{side}")).unwrap(),
                sketch_id.clone(),
                SketchGeometry::line(corners[side], corners[(side + 1) % corners.len()]).unwrap(),
            )
        })
        .collect();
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
    (sketch, entities)
}

/// The region of each of three lookups of the square's corners, the
/// arrangement work left, and the loss messages, with the lookups inside one
/// shared arrangement when `shared` holds.
fn square_lookups(
    limit: usize,
    shared: bool,
) -> (Vec<Option<SketchProfileRegion>>, usize, Vec<String>) {
    let (sketch, entities) = square_sketch();
    let corners = square_corners();
    let work = ProfileGeometryWork::with_arrangement_work(limit);
    let lookups = || {
        crate::test_support::with_decode_context(|decode_ctx| {
            (0..3)
                .map(|_| {
                    arrangement_region_containing_points(
                        &sketch,
                        &entities,
                        &corners,
                        EPS_SHARED_ARRANGEMENT,
                        &work,
                        decode_ctx,
                    )
                    .unwrap()
                    .map(|found| found.region)
                })
                .collect::<Vec<_>>()
        })
    };
    let regions = if shared {
        work.reusing_arrangement(&sketch, &entities, EPS_SHARED_ARRANGEMENT, lookups)
    } else {
        lookups()
    };
    work.finish_selection();
    let losses = work.losses().into_iter().map(|loss| loss.message).collect();
    (regions, work.arrangement.remaining(), losses)
}

/// Three lookups of the square's region, each inside its own
/// [`ProfileGeometryWork::reusing_arrangement`] call, all inside one
/// [`ProfileGeometryWork::sharing_arrangements`] call that holds the sketch
/// and its entities.
fn square_scoped_lookups(limit: usize) -> (Vec<Option<SketchProfileRegion>>, usize, Vec<String>) {
    let (sketch, entities) = square_sketch();
    let corners = square_corners();
    let work = ProfileGeometryWork::with_arrangement_work(limit);
    let regions = crate::test_support::with_decode_context(|decode_ctx| {
        work.sharing_arrangements(std::slice::from_ref(&sketch), &entities, || {
            (0..3)
                .map(|_| {
                    work.reusing_arrangement(&sketch, &entities, EPS_SHARED_ARRANGEMENT, || {
                        arrangement_region_containing_points(
                            &sketch,
                            &entities,
                            &corners,
                            EPS_SHARED_ARRANGEMENT,
                            &work,
                            decode_ctx,
                        )
                        .unwrap()
                        .map(|found| found.region)
                    })
                })
                .collect::<Vec<_>>()
        })
    });
    work.finish_selection();
    let losses = work.losses().into_iter().map(|loss| loss.message).collect();
    (regions, work.arrangement.remaining(), losses)
}

/// Three selections, each one lookup of the square's region, with each
/// lookup inside its own [`ProfileGeometryWork::reusing_arrangement`] call
/// inside one [`ProfileGeometryWork::sharing_arrangements`] call when
/// `shared` holds.
fn square_selections(
    limit: usize,
    shared: bool,
) -> (Vec<Option<SketchProfileRegion>>, usize, Vec<String>) {
    let (sketch, entities) = square_sketch();
    let corners = square_corners();
    let work = ProfileGeometryWork::with_arrangement_work(limit);
    let regions = crate::test_support::with_decode_context(|decode_ctx| {
        let lookup = || {
            arrangement_region_containing_points(
                &sketch,
                &entities,
                &corners,
                EPS_SHARED_ARRANGEMENT,
                &work,
                decode_ctx,
            )
            .unwrap()
            .map(|found| found.region)
        };
        let selections = || {
            (0..3)
                .map(|_| {
                    let region = if shared {
                        work.reusing_arrangement(&sketch, &entities, EPS_SHARED_ARRANGEMENT, lookup)
                    } else {
                        lookup()
                    };
                    work.finish_selection();
                    region
                })
                .collect::<Vec<_>>()
        };
        if shared {
            work.sharing_arrangements(std::slice::from_ref(&sketch), &entities, selections)
        } else {
            selections()
        }
    });
    let losses = work.losses().into_iter().map(|loss| loss.message).collect();
    (regions, work.arrangement.remaining(), losses)
}

/// Three lookups that share one build answer at every limit, charge the
/// build once, and state what three builds state when the limit holds none.
fn assert_shared_lookups_charge_one_build(
    shared: impl Fn(usize) -> (Vec<Option<SketchProfileRegion>>, usize, Vec<String>),
    own: impl Fn(usize) -> (Vec<Option<SketchProfileRegion>>, usize, Vec<String>),
) {
    let (regions, left, losses) = own(MAX_ARRANGEMENT_WALK_WORK);
    assert!(regions.iter().all(Option::is_some));
    let one_build = (MAX_ARRANGEMENT_WALK_WORK - left) / 3;
    assert!(one_build > 0);
    for limit in [MAX_ARRANGEMENT_WALK_WORK, 2 * one_build - 1, one_build] {
        assert_eq!(
            shared(limit),
            (regions.clone(), limit - one_build, losses.clone()),
            "arrangement work limit {limit}"
        );
    }
    for limit in [one_build - 1, 0] {
        assert_eq!(shared(limit), own(limit), "arrangement work limit {limit}");
    }
}

#[test]
fn selections_that_share_an_arrangement_charge_one_build() {
    assert_shared_lookups_charge_one_build(
        |limit| square_selections(limit, true),
        |limit| square_selections(limit, false),
    );
}

#[test]
fn reuse_scopes_that_share_an_arrangement_charge_one_build() {
    assert_shared_lookups_charge_one_build(square_scoped_lookups, |limit| {
        square_lookups(limit, false)
    });
}

#[test]
fn lookups_of_one_reuse_scope_charge_one_build() {
    assert_shared_lookups_charge_one_build(
        |limit| square_lookups(limit, true),
        |limit| square_lookups(limit, false),
    );
}

#[test]
fn forked_selections_that_share_an_arrangement_charge_as_selections_in_order() {
    let (sketch, entities) = square_sketch();
    let regions = |work: &ProfileGeometryWork| {
        crate::test_support::with_decode_context(|ctx| {
            super::super::atomic_sketch_regions(
                &sketch,
                &entities,
                EPS_SHARED_ARRANGEMENT,
                work,
                ctx,
            )
            .unwrap()
            .map(|regions| regions.len())
        })
    };
    let limited = |limit: usize, earlier: bool, forked: bool| {
        let work = ProfileGeometryWork::with_arrangement_work(limit);
        work.sharing_arrangements(std::slice::from_ref(&sketch), &entities, || {
            let first = earlier.then(|| regions(&work));
            let rest = if forked {
                let forks = work.forks(2).expect("no flag is set");
                let locals = [forks.local(), forks.local()];
                let found = [regions(&locals[1]), regions(&locals[0])];
                for local in &locals {
                    work.merge(&local.completed(&forks).expect("the cap holds both"));
                }
                found
            } else {
                [regions(&work), regions(&work)]
            };
            (first, rest, work.arrangement.consumed())
        })
    };
    let (_, [Some(count), _], one_build) = limited(MAX_ARRANGEMENT_WALK_WORK, false, false) else {
        panic!("the square bounds a region");
    };
    assert!(count > 0 && one_build > 0);
    for earlier in [false, true] {
        for limit in [MAX_ARRANGEMENT_WALK_WORK, 3 * one_build] {
            let in_order = limited(limit, earlier, false);
            assert_eq!(in_order.2, one_build);
            assert_eq!(limited(limit, earlier, true), in_order);
        }
    }
}

#[test]
fn entity_lookups_follow_the_entities_of_each_call() {
    let (sketch, mut entities) = square_sketch();
    assert!(entities.len() >= 4);
    let work = super::local_profile_work();
    let moved = entities[1].id().clone();
    let found = |work: &ProfileGeometryWork, entities: &[SketchEntity]| {
        work.find_entity(entities, &moved)
            .map(|entity| std::ptr::from_ref(entity).addr())
    };
    assert_eq!(
        found(&work, &entities),
        Some(std::ptr::from_ref(&entities[1]).addr())
    );
    // A reordered slice at the same address, with the same length and the
    // same first and last entities, answers from its own order.
    entities.swap(1, 2);
    assert_eq!(
        found(&work, &entities),
        Some(std::ptr::from_ref(&entities[2]).addr())
    );
    let shared = work.sharing_arrangements(std::slice::from_ref(&sketch), &entities, || {
        entities
            .iter()
            .map(|entity| work.entity_position(&entities, entity.id()))
            .collect::<Vec<_>>()
    });
    let linear = entities
        .iter()
        .map(|entity| entities.iter().position(|other| other.id() == entity.id()))
        .collect::<Vec<_>>();
    assert_eq!(shared, linear);
}

/// Two selections over one sketch inside one `sharing_arrangements` call,
/// each testing whether `point` lies in a profile region.
fn shared_region_selections(
    nurbs_weights: Option<Vec<f64>>,
    rational: bool,
    point: Point3,
) -> (Vec<Option<SketchProfileRegion>>, Vec<String>) {
    let (sketch, entities) = spline_triangle_sketch(nurbs_weights, rational);
    let work = super::local_profile_work();
    let regions = crate::test_support::with_decode_context(|decode_ctx| {
        work.sharing_arrangements(std::slice::from_ref(&sketch), &entities, || {
            (0..2)
                .map(|_| {
                    let region = super::region_containing_points(
                        &sketch,
                        &entities,
                        &[point],
                        EPS_DENSIFICATION_REGION,
                        &work,
                        decode_ctx,
                    )
                    .unwrap();
                    work.finish_selection();
                    region
                })
                .collect()
        })
    });
    let losses = work.losses().into_iter().map(|loss| loss.message).collect();
    (regions, losses)
}

#[test]
fn shared_profile_layouts_answer_and_flag_each_selection_as_its_own_layout() {
    let (regions, losses) = shared_region_selections(None, false, Point3::new(3.0, 1.0, 0.0));
    let region = Some(SketchProfileRegion::loops(0, Vec::new()).unwrap());
    assert_eq!(regions, vec![region.clone(), region]);
    assert!(losses.is_empty());

    let (regions, losses) = shared_region_selections(
        Some(vec![1.0, 1.0e-9, 1.0]),
        true,
        Point3::new(1.0, 0.5, 0.0),
    );
    assert_eq!(regions, vec![None, None]);
    assert_eq!(losses, vec![densification_loss_message(2)]);
}

#[test]
fn selection_forks_replay_new_refusals_and_keep_an_exhausted_cap() {
    let work = ProfileGeometryWork::with_arrangement_work(5);
    work.sharing_arrangements(&[], &[], || {
        let forks = work.forks(2).unwrap();
        let local = forks.local();
        assert!(!local.arrangement.charge_by(6));
        assert!(local.completed(&forks).is_none());
        assert_eq!(work.arrangement.remaining(), 5);

        assert!(!work.arrangement.charge_by(6));
        let forks = work.forks(2).unwrap();
        let local = forks.local();
        assert!(local.arrangement.exhausted());
        local.arrangement_skipped.set(true);
        local.finish_selection();
        work.merge(&local.completed(&forks).unwrap());
        assert!(work.arrangement.exhausted());
        assert_eq!(work.arrangement_skipped_selections.get(), 1);
    });
}

#[test]
fn selection_forks_wait_for_the_selection_that_closes_an_open_flag() {
    let work = ProfileGeometryWork::new();
    work.sharing_arrangements(&[], &[], || {
        work.note_piece_partition_assumed();
        assert!(work.forks(2).is_none());
        work.finish_selection();
        assert_eq!(work.piece_partition_assumed_selections.get(), 1);
        assert!(work.forks(2).is_some());
    });
}

/// Each assumption counts the selections that made it, under its own code.
#[test]
fn each_selection_assumption_is_charged_under_its_own_code() {
    type Note = fn(&ProfileGeometryWork);
    let cases: [(Note, F3dLossCode); 5] = [
        (
            ProfileGeometryWork::note_piece_partition_assumed,
            F3dLossCode::FeatureProfilePiecePartitionAssumed,
        ),
        (
            ProfileGeometryWork::note_shortest_loop_assumed,
            F3dLossCode::FeatureProfileShortestLoopAssumed,
        ),
        (
            ProfileGeometryWork::note_later_curve_boundary_assumed,
            F3dLossCode::FeatureProfileLaterCurveBoundaryAssumed,
        ),
        (
            ProfileGeometryWork::note_revolve_axis_side_assumed,
            F3dLossCode::FeatureProfileRevolveAxisSideAssumed,
        ),
        (
            ProfileGeometryWork::note_crossing_runs_assumed,
            F3dLossCode::FeatureProfileCrossingRunsAssumed,
        ),
    ];
    for (note, code) in cases {
        let work = super::local_profile_work();
        note(&work);
        work.finish_selection();
        work.finish_selection();
        note(&work);
        work.finish_selection();
        let losses = work.losses();
        let [loss] = losses.as_slice() else {
            panic!("one {code:?}: {losses:?}");
        };
        assert_eq!(loss.code, code.kind());
        assert!(loss.message.starts_with("2 "), "{}", loss.message);
    }
}

/// The end of an open selection closes it, also when the selection returns
/// early, so its flags are counted and the next selection takes none
/// of them. The assumptions on coincident curves go to its owner.
#[test]
fn an_open_selection_counts_its_own_flags_and_leaves_none_to_the_next_one() {
    let work = ProfileGeometryWork::new();
    let coincident = std::cell::RefCell::new(Vec::new());
    let select = |owner: &str, assumed: bool| -> Option<()> {
        let _selection = work.open_selection(owner.to_owned(), &coincident);
        if assumed {
            work.note_piece_partition_assumed();
            work.note_coincident_direction_assumed();
            work.note_coincident_circle_piece_assumed();
            return None;
        }
        Some(())
    };
    assert!(select("Feature a", true).is_none());
    assert!(select("Feature b", false).is_some());
    let losses = work.losses();
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureProfilePiecePartitionAssumed.kind()
    );
    assert!(loss.message.starts_with("1 "), "{}", loss.message);

    // A second selection of the same owner adds no second loss.
    assert!(select("Feature a", true).is_none());
    let coincident = coincident.into_inner();
    let [direction, circle_piece] = coincident.as_slice() else {
        panic!("two losses: {coincident:?}");
    };
    assert_eq!(
        direction.code,
        F3dLossCode::FeatureProfileCoincidentDirectionAssumed.kind()
    );
    assert_eq!(
        circle_piece.code,
        F3dLossCode::FeatureProfileCoincidentCirclePieceAssumed.kind()
    );
    for loss in [direction, circle_piece] {
        assert!(
            loss.message.starts_with("Feature a selects a profile "),
            "{}",
            loss.message
        );
    }
}
