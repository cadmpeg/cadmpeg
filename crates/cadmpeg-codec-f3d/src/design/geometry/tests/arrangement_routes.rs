// SPDX-License-Identifier: Apache-2.0

use super::*;

const ARRANGEMENT_FACE_TEST_TOLERANCE: f64 = 1.0e-7;

#[test]
fn arrangement_admitted_route_keeps_two_faces() {
    let (sketch, entities, _, _) = super::coincident_circle_arc_arrangement();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let work = super::local_profile_work();
    let faces = super::sketch_arrangement_faces(
        &sketch,
        &entities,
        ARRANGEMENT_FACE_TEST_TOLERANCE,
        &work,
        &ctx,
    )
    .unwrap()
    .unwrap();
    assert_eq!(faces.len(), 2);
}

#[test]
fn every_curve_arrangement_joins_collinear_runs_and_t_junctions() {
    // A 10 x 4 rectangle whose top runs as two collinear lines, split by a
    // divider that ends on the one-piece bottom line, with a profile table
    // that knows only the outline.
    let sketch_id = SketchId::mint("synthetic:test:id#collinear-plate").unwrap();
    let entities = vec![
        line_entity(
            &sketch_id,
            "synthetic:test:id#bottom",
            (0.0, 0.0),
            (10.0, 0.0),
        ),
        line_entity(
            &sketch_id,
            "synthetic:test:id#right",
            (10.0, 0.0),
            (10.0, 4.0),
        ),
        line_entity(
            &sketch_id,
            "synthetic:test:id#top-right",
            (10.0, 4.0),
            (5.0, 4.0),
        ),
        line_entity(
            &sketch_id,
            "synthetic:test:id#top-left",
            (5.0, 4.0),
            (0.0, 4.0),
        ),
        line_entity(&sketch_id, "synthetic:test:id#left", (0.0, 4.0), (0.0, 0.0)),
        line_entity(
            &sketch_id,
            "synthetic:test:id#divider",
            (5.0, 4.0),
            (5.0, 0.0),
        ),
    ];
    let outline = ["bottom", "right", "top-right", "top-left", "left"]
        .iter()
        .map(|name| SketchEntityUse {
            entity: SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
            reversed: false,
        })
        .collect::<Vec<_>>();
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
        profiles: vec![outline],
        native_ref: None,
    };
    let work = super::local_profile_work();
    let regions = crate::test_support::with_decode_context(|ctx| {
        super::super::atomic_sketch_regions(&sketch, &entities, 1.0e-6, &work, ctx)
    })
    .unwrap()
    .expect("the arrangement of every curve");
    let mut areas: Vec<f64> = regions
        .iter()
        .map(|region| {
            cadmpeg_ir::math::planar::polygon_area_twice(&region.polyline)
                .unwrap()
                .get()
                .abs()
                / 2.0
        })
        .collect();
    areas.sort_by(f64::total_cmp);
    assert_eq!(areas.len(), 2, "{areas:?}");
    assert!(
        areas.iter().all(|area| (area - 20.0).abs() < 1e-9),
        "{areas:?}"
    );
}

#[test]
fn node_index_matches_linear_arrangement_node_order() {
    let tol = 1.0e-5;
    let pts = [
        Point2::new(0.0, 0.0),
        Point2::new(4.0e-5, 0.0),
        Point2::new(4.0e-5 - 0.5e-5, 0.2e-5),
        Point2::new(-1.0e-6, 1.0e-6),
        Point2::new(0.2e-5, -0.3e-5),
        Point2::new(10.0, -20.0),
        Point2::new(10.0 + 0.9e-5, -20.0),
        Point2::new(10.0 + 1.5e-5, -20.0),
        Point2::new(10.0 + 0.4e-5, -20.0),
        Point2::new(-4.0e-5, -4.0e-5),
        Point2::new(-4.0e-5 + 0.6e-5, -4.0e-5 + 0.6e-5),
    ];
    let mut linear = Vec::new();
    let mut indexed = super::super::NodeIndex::new(tol);
    for pt in pts {
        let a = super::super::arrangement_node(&mut linear, pt, tol);
        let b = indexed.insert_or_get(pt, tol);
        assert_eq!(a, b);
    }
    assert_eq!(indexed.nodes.len(), linear.len());
    for (a, b) in indexed.nodes.iter().zip(linear.iter()) {
        assert_eq!(a.u.to_bits(), b.u.to_bits());
        assert_eq!(a.v.to_bits(), b.v.to_bits());
    }
}

#[test]
fn sweep_candidate_pairs_matches_brute_force_overlapping_order() {
    let boxes = vec![
        Some([Point2::new(0.0, 0.0), Point2::new(2.0, 2.0)]),
        Some([Point2::new(5.0, 5.0), Point2::new(6.0, 6.0)]),
        Some([Point2::new(1.5, -1.0), Point2::new(5.5, 1.0)]),
        Some([Point2::new(2.0 + 0.4e-5, 0.5), Point2::new(3.0, 1.5)]),
        None,
        Some([Point2::new(-10.0, 4.0), Point2::new(10.0, 4.5)]),
    ];
    let tol = 1.0e-5;
    let swept = super::super::sweep_candidate_pairs(&boxes, tol);
    let mut expected = Vec::new();
    for i in 0..boxes.len() {
        for j in (i + 1)..boxes.len() {
            let overlaps = match (boxes[i], boxes[j]) {
                (Some([a0, a1]), Some([b0, b1])) => {
                    !(a1.u + tol < b0.u
                        || b1.u + tol < a0.u
                        || a1.v + tol < b0.v
                        || b1.v + tol < a0.v)
                }
                _ => true,
            };
            if overlaps {
                expected.push((i, j));
            }
        }
    }
    assert!(swept.windows(2).all(|w| w[0] < w[1]));
    for pair in expected {
        assert!(swept.contains(&pair), "missing pair {pair:?} in {swept:?}");
    }
}

#[test]
fn cached_atomic_and_trimmed_regions_keep_work_charge_parity() {
    let (sketch, entities, _, _) = super::coincident_circle_arc_arrangement();
    let tol = ARRANGEMENT_FACE_TEST_TOLERANCE;
    let work_first = super::local_profile_work();
    let work_cached = super::local_profile_work();
    crate::test_support::with_decode_context(|ctx| {
        let mut first_consumed = 0;
        let mut second_consumed = 0;
        let (first_len, second_len) =
            work_cached.sharing_arrangements(std::slice::from_ref(&sketch), &entities, || {
                let first = super::super::atomic_sketch_regions_cached(
                    &sketch,
                    &entities,
                    tol,
                    &work_cached,
                    ctx,
                )
                .unwrap()
                .expect("first cached build");
                first_consumed = work_cached.arrangement.consumed();
                let second = super::super::atomic_sketch_regions_cached(
                    &sketch,
                    &entities,
                    tol,
                    &work_cached,
                    ctx,
                )
                .unwrap()
                .expect("second cached build");
                second_consumed = work_cached.arrangement.consumed() - first_consumed;
                assert_eq!(first.len(), second.len());
                (first.len(), second.len())
            });
        let uncached =
            super::super::atomic_sketch_regions(&sketch, &entities, tol, &work_first, ctx)
                .unwrap()
                .expect("uncached build");
        assert_eq!(first_len, uncached.len());
        assert_eq!(second_len, uncached.len());
        assert_eq!(first_consumed, work_first.arrangement.consumed());
        assert_eq!(second_consumed, first_consumed);
    });
}
