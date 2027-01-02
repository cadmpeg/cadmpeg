// SPDX-License-Identifier: Apache-2.0

use crate::design::geometry::profile_notes::ProfileNotes;
use std::cell::RefCell;

use super::*;
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;
use cadmpeg_ir::report::loss::LossNote;

const EPS_DENSIFICATION_REGION: f64 = 1.0e-6;
/// A tolerance that no curved piece meets within the chord limit.
const EPS_BELOW_CHORD_LIMIT: f64 = 1.0e-30;
const EPS_SHARED_ARRANGEMENT: f64 = 1.0e-6;

/// The knots of three poles of degree one and of degree two.
const LINEAR: [f64; 5] = [0.0, 0.0, 0.5, 1.0, 1.0];
const QUADRATIC: [f64; 6] = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];

fn features_of(work: &ProfileGeometryWork, note: ProfileNotes) -> NamedRecords {
    work.counted_features.borrow()[note.ordinals().next().unwrap()].clone()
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
    assert_eq!(work.count(ProfileNotes::DENSIFICATION_SKIPPED), 1);
}

fn spline_triangle_sketch(knots: Vec<f64>, with_circle: bool) -> (Sketch, Vec<SketchEntity>) {
    let sketch_id = SketchId::mint("synthetic:test:id#densification").unwrap();
    let spline_id = SketchEntityId::mint("synthetic:test:id#densification-spline").unwrap();
    let closing_id = SketchEntityId::mint("synthetic:test:id#densification-closing").unwrap();
    let circle_id = SketchEntityId::mint("synthetic:test:id#densification-circle").unwrap();
    let spline = PcurveNurbs::from_lanes(
        u32::try_from(knots.len()).unwrap() - 4,
        knots,
        vec![
            Point2::new(0.0, 0.0),
            Point2::new(4.0, 0.0),
            Point2::new(4.0, 4.0),
        ],
        None,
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

#[test]
fn region_containing_points_skips_a_curved_nurbs_past_max_subdivisions() {
    let (sketch, entities) = spline_triangle_sketch(QUADRATIC.to_vec(), true);
    let work = super::local_profile_work();
    let region = super::region_containing_points(
        &sketch,
        &entities,
        &[Point3::new(1.0, 0.5, 0.0)],
        EPS_BELOW_CHORD_LIMIT,
        &work,
    );
    assert_eq!(region, None);
    work.finish_selection();
    assert_one_densification_loss(&work);
}

#[test]
fn a_selection_holds_the_assumptions_of_a_reading_that_it_takes() {
    let selections = |takes: bool| {
        let work = super::local_profile_work();
        work.note(ProfileNotes::POLYLINE_SIDE);
        work.record(ProfileNotes::REGION_HOLE_INFERRED);
        let ((), assumptions) = work.reading(|| {
            work.note(ProfileNotes::ISLAND_ABSENCE);
            work.record(ProfileNotes::REGION_HOLE_INFERRED);
        });
        if takes {
            work.assume(assumptions);
        }
        work.finish_selection();
        work.assumptions()
    };
    assert_eq!(selections(false), 2);
    assert_eq!(selections(true), 4);
}

#[test]
fn island_assumptions_report_one_loss_per_selection() {
    let work = super::local_profile_work();
    work.note(ProfileNotes::ISLAND_ABSENCE);
    work.note(ProfileNotes::POLYLINE_SIDE);
    work.finish_selection();
    work.note(ProfileNotes::POLYLINE_SIDE);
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

fn shared_region_selections(
    knots: &[f64],
    with_circle: bool,
    point: Point3,
    tolerance: f64,
) -> (Vec<Option<SketchProfileRegion>>, Vec<LossNote>, usize) {
    let (sketch, entities) = spline_triangle_sketch(knots.to_vec(), with_circle);
    let work = super::local_profile_work();
    let regions = work.sharing_arrangements(std::slice::from_ref(&sketch), &entities, || {
        (0..2)
            .map(|_| {
                let region =
                    super::region_containing_points(&sketch, &entities, &[point], tolerance, &work);
                work.finish_selection();
                region
            })
            .collect()
    });
    (
        regions,
        work.losses(),
        work.count(ProfileNotes::DENSIFICATION_SKIPPED),
    )
}

#[test]
fn shared_profile_layouts_answer_and_flag_each_selection_as_its_own_layout() {
    let (regions, losses, count) = shared_region_selections(
        &LINEAR,
        false,
        Point3::new(3.0, 1.0, 0.0),
        EPS_DENSIFICATION_REGION,
    );
    assert_eq!(count, 0);
    let region = Some(SketchProfileRegion::loops(0, Vec::new()).unwrap());
    assert_eq!(regions, vec![region.clone(), region]);
    assert!(losses.is_empty());

    let (regions, losses, count) = shared_region_selections(
        &QUADRATIC,
        true,
        Point3::new(1.0, 0.5, 0.0),
        EPS_BELOW_CHORD_LIMIT,
    );
    assert_eq!(regions, vec![None, None]);
    assert_eq!(count, 2);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        F3dLossCode::FeatureProfileDensificationCapped.kind()
    );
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
        local.note(ProfileNotes::ARRANGEMENT_SKIPPED);
        local.finish_selection();
        work.merge(&local.completed(&forks).unwrap());
        assert!(work.arrangement.exhausted());
        assert_eq!(work.count(ProfileNotes::ARRANGEMENT_SKIPPED), 1);
    });
}

#[test]
fn selection_forks_wait_for_the_selection_that_closes_an_open_flag() {
    let work = ProfileGeometryWork::new();
    work.sharing_arrangements(&[], &[], || {
        work.note(ProfileNotes::PIECE_PARTITION);
        assert!(work.forks(2).is_none());
        work.finish_selection();
        assert_eq!(work.count(ProfileNotes::PIECE_PARTITION), 1);
        assert!(work.forks(2).is_some());
    });
}

#[test]
fn each_selection_assumption_is_charged_under_its_own_code() {
    let cases = [
        (
            ProfileNotes::PIECE_PARTITION,
            F3dLossCode::FeatureProfilePiecePartitionAssumed,
        ),
        (
            ProfileNotes::SHORTEST_LOOP,
            F3dLossCode::FeatureProfileShortestLoopAssumed,
        ),
        (
            ProfileNotes::LATER_CURVE_BOUNDARY,
            F3dLossCode::FeatureProfileLaterCurveBoundaryAssumed,
        ),
        (
            ProfileNotes::REVOLVE_AXIS_SIDE,
            F3dLossCode::FeatureProfileRevolveAxisSideAssumed,
        ),
        (
            ProfileNotes::CROSSING_RUNS,
            F3dLossCode::FeatureProfileCrossingRunsAssumed,
        ),
    ];
    for (note, code) in cases {
        let work = super::local_profile_work();
        work.note(note);
        work.finish_selection();
        work.finish_selection();
        work.note(note);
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
            work.note(ProfileNotes::PIECE_PARTITION);
            work.note(ProfileNotes::COINCIDENT);
            work.note(ProfileNotes::COINCIDENT_CIRCLE_PIECE);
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
    assert_eq!(
        features_of(&work, ProfileNotes::PIECE_PARTITION),
        ["Feature a"].into_iter().collect()
    );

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

#[test]
fn a_selection_count_names_its_features_across_forks() {
    let select = |work: &ProfileGeometryWork, feature: &str, assumed: bool| {
        let coincident = RefCell::new(Vec::new());
        let _selection = work.open_selection(feature.to_owned(), &coincident);
        if assumed {
            work.note(ProfileNotes::CUT_REGIONS);
        }
    };
    let work = ProfileGeometryWork::new();
    work.sharing_arrangements(&[], &[], || {
        select(&work, "first", true);
        select(&work, "plain", false);
        let forks = work.forks(2).unwrap();
        let local = forks.local();
        select(&local, "forked", true);
        work.merge(&local.completed(&forks).unwrap());
    });
    assert_eq!(work.count(ProfileNotes::CUT_REGIONS), 2);
    assert_eq!(
        features_of(&work, ProfileNotes::CUT_REGIONS),
        ["first", "forked"].into_iter().collect()
    );
    let losses = work.losses();
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        F3dLossCode::FeatureProfileCutRegionsAssumed.kind()
    );
}

#[test]
fn a_join_envelope_cap_names_its_selections_across_forks() {
    let work = ProfileGeometryWork::new();
    work.sharing_arrangements(&[], &[], || {
        let forks = work.forks(2).unwrap();
        for feature in ["first", "second"] {
            let local = forks.local();
            let coincident = RefCell::new(Vec::new());
            {
                let _selection = local.open_selection(feature.to_owned(), &coincident);
                local.note_join_envelope_capped(7);
            }
            work.merge(&local.completed(&forks).unwrap());
        }
    });
    assert_eq!(work.join_envelope_limit.get(), Some(7));
    assert_eq!(
        *work.join_envelope_features.borrow(),
        ["first", "second"].into_iter().collect()
    );
    let losses = work.losses();
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        F3dLossCode::FeatureProfileJoinEnvelopeCapped.kind()
    );
}

#[test]
fn arrangement_faces_cache_nurbs_spans_lazily_within_the_byte_limit() {
    let (sketch, entities) = spline_triangle_sketch(QUADRATIC.to_vec(), false);
    let spline_index = entities
        .iter()
        .position(|entity| matches!(entity.geometry.curve(), Some(PlanarCurve::Nurbs(_))))
        .expect("spline entity");
    let PlanarCurve::Nurbs(curve) = entities[spline_index].geometry.curve().unwrap() else {
        unreachable!();
    };
    let work = super::local_profile_work();
    let interior = [Point2::new(2.0, 1.0)];
    let on_spline = Point2::new(3.0, 1.0);

    crate::test_support::with_decode_context(|ctx| {
        let faces = super::super::sketch_arrangement_faces(
            &sketch,
            &entities,
            EPS_DENSIFICATION_REGION,
            &work,
            ctx,
        )
        .unwrap()
        .expect("faces");

        let bounded = super::super::ArrangementFaces::new(faces, &entities, 0);
        assert!(bounded.nurbs_spans.slots.is_empty());
        assert!(bounded.faces[0].on_ring(
            on_spline,
            &entities,
            &bounded.nurbs_spans,
            EPS_DENSIFICATION_REGION
        ));
        assert!(!bounded.faces[0].on_ring(
            interior[0],
            &entities,
            &bounded.nurbs_spans,
            EPS_DENSIFICATION_REGION
        ));

        let cached = super::super::ArrangementFaces::new(
            bounded.faces,
            &entities,
            super::super::MAX_CACHED_ARRANGEMENT_SPAN_BYTES,
        );
        let slot = cached.nurbs_spans.slots.get(&spline_index).expect("slot");
        assert!(slot.get().is_none(), "spans must stay lazy until queried");

        let mut first_ptr = None;
        for _ in 0..2 {
            let hit = cached.nurbs_spans.with_spans(spline_index, curve, |spans| {
                let ptr = std::ptr::from_ref(spans);
                match first_ptr {
                    None => first_ptr = Some(ptr),
                    Some(prev) => assert_eq!(ptr, prev, "spans rebuilt instead of reused"),
                }
                spans.passes([0.0, 1.0], on_spline, EPS_DENSIFICATION_REGION)
            });
            assert!(hit);
        }
        assert!(slot.get().is_some());

        let work_shared = super::local_profile_work();
        let work_plain = super::local_profile_work();
        let expected = arrangement_region_containing_points(
            &sketch,
            &entities,
            &interior,
            EPS_DENSIFICATION_REGION,
            &work_plain,
            ctx,
        )
        .unwrap()
        .map(|found| found.region);
        let shared =
            work_shared.sharing_arrangements(std::slice::from_ref(&sketch), &entities, || {
                (0..3)
                    .map(|_| {
                        work_shared.reusing_arrangement(
                            &sketch,
                            &entities,
                            EPS_DENSIFICATION_REGION,
                            || {
                                arrangement_region_containing_points(
                                    &sketch,
                                    &entities,
                                    &interior,
                                    EPS_DENSIFICATION_REGION,
                                    &work_shared,
                                    ctx,
                                )
                                .unwrap()
                                .map(|found| found.region)
                            },
                        )
                    })
                    .collect::<Vec<_>>()
            });
        assert!(expected.is_some());
        assert_eq!(shared, vec![expected.clone(), expected.clone(), expected]);
        assert_eq!(
            work_shared.arrangement.consumed(),
            work_plain.arrangement.consumed()
        );
    });

    let (square, square_entities) = square_sketch();
    crate::test_support::with_decode_context(|ctx| {
        let faces = super::super::sketch_arrangement_faces(
            &square,
            &square_entities,
            EPS_SHARED_ARRANGEMENT,
            &super::local_profile_work(),
            ctx,
        )
        .unwrap()
        .expect("square faces");
        let arranged = super::super::ArrangementFaces::new(
            faces,
            &square_entities,
            super::super::MAX_CACHED_ARRANGEMENT_SPAN_BYTES,
        );
        assert!(arranged.nurbs_spans.slots.is_empty());
    });
}
