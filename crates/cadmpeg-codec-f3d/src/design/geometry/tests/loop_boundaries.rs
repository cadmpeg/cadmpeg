// SPDX-License-Identifier: Apache-2.0
//! The one boundary that all readers of a sketch loop use.

use super::super::profile_nesting;
use super::*;
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::test_support::sketch_with_loops;

const TOLERANCE: f64 = 1.0e-6;

fn sketch_id() -> SketchId {
    SketchId::mint("synthetic:test:id#loop-boundaries").unwrap()
}

fn line(name: &str, start: (f64, f64), end: (f64, f64)) -> SketchEntity {
    line_entity(
        &sketch_id(),
        &format!("synthetic:test:id#{name}"),
        start,
        end,
    )
}

fn spline(name: &str, curve: PcurveNurbs) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
        sketch_id(),
        SketchGeometry::Curve(PlanarCurve::Nurbs(curve)),
    )
}

fn periodic_spline(name: &str) -> SketchEntity {
    let corners = [(5.0, 0.0), (0.0, 5.0), (-5.0, 0.0), (0.0, -5.0)];
    spline(
        name,
        PcurveNurbs::from_lanes(
            3,
            (0..11).map(f64::from).collect::<Vec<_>>(),
            corners
                .into_iter()
                .cycle()
                .take(7)
                .map(|(u, v)| Point2::new(u, v))
                .collect(),
            None,
            true,
        )
        .unwrap(),
    )
}

fn arch(name: &str, start: (f64, f64), top: (f64, f64), end: (f64, f64)) -> SketchEntity {
    spline(
        name,
        PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            [start, top, end].map(|(u, v)| Point2::new(u, v)).to_vec(),
            None,
            false,
        )
        .unwrap(),
    )
}

fn region_at(
    loops: &[&[SketchEntity]],
    entities: &[SketchEntity],
    point: (f64, f64),
) -> Option<SketchProfileRegion> {
    region_containing_points(
        &sketch_with_loops(sketch_id(), loops),
        entities,
        &[Point3::new(point.0, point.1, 0.0)],
        TOLERANCE,
        &local_profile_work(),
    )
}

#[test]
fn a_periodic_spline_loop_nests_and_holds_its_points() {
    let loops = [[periodic_spline("ring")]];
    let sketch = sketch_with_loops(sketch_id(), &[&loops[0]]);
    let work = local_profile_work();
    assert!(profile_nesting(&sketch, &loops[0], TOLERANCE, &work).is_some());
    let whole = SketchProfileRegion::loops(0, Vec::new()).ok();
    assert_eq!(region_at(&[&loops[0]], &loops[0], (0.5, 0.5)), whole);
    assert_eq!(region_at(&[&loops[0]], &loops[0], (4.9, 4.9)), None);
}

#[test]
fn a_periodic_spline_bounds_an_arrangement_face() {
    let outline = [periodic_spline("ring")];
    let sketch = sketch_with_loops(sketch_id(), &[&outline]);
    let work = local_profile_work();
    let regions = crate::test_support::with_decode_context(|ctx| {
        super::super::atomic_sketch_regions(&sketch, &outline, TOLERANCE, &work, ctx)
    })
    .unwrap()
    .expect("the arrangement of one closed spline");
    assert_eq!(regions.len(), 1);
}

#[test]
fn a_distant_construction_curve_does_not_blur_a_spline_loop() {
    let outline = [
        line("base", (0.0, 0.0), (10.0, 0.0)),
        arch("arch", (10.0, 0.0), (5.0, 10.0), (0.0, 0.0)),
    ];
    let whole = SketchProfileRegion::loops(0, Vec::new()).ok();
    assert_eq!(region_at(&[&outline], &outline, (5.0, 2.0)), whole);
    let far = line("far", (1.0e9, 0.0), (1.0e9, 1.0)).with_construction(true);
    let entities = [outline.as_slice(), &[far]].concat();
    assert_eq!(region_at(&[&outline], &entities, (5.0, 2.0)), whole);
}

#[test]
fn a_loop_nesting_reports_the_subdivision_limit() {
    let outline = [
        line("base", (0.0, 0.0), (10.0, 0.0)),
        arch("arch", (10.0, 0.0), (5.0, 1.0e6), (0.0, 0.0)),
    ];
    let sketch = sketch_with_loops(sketch_id(), &[&outline]);
    let work = local_profile_work();
    assert!(profile_nesting(&sketch, &outline, 1.0e-30, &work).is_none());
    assert!(work.notes.get().holds(ProfileNotes::DENSIFICATION_SKIPPED));
}

#[test]
fn a_doubly_wound_loop_holds_its_middle_with_and_without_an_arc() {
    let corners = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
    let mut lines = Vec::new();
    for turn in 0..2 {
        for index in 0..4 {
            lines.push(line(
                &format!("side-{turn}-{index}"),
                corners[index],
                corners[(index + 1) % 4],
            ));
        }
    }
    let radius = 1000.0_f64;
    let half = (5.0 / radius).asin();
    let mut bent = lines.clone();
    bent[0] = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#bent").unwrap(),
        sketch_id(),
        SketchGeometry::arc(
            Point2::new(5.0, radius * half.cos()),
            Length::new(radius).unwrap(),
            Angle::new(-std::f64::consts::FRAC_PI_2 - half).unwrap(),
            Angle::new(-std::f64::consts::FRAC_PI_2 + half).unwrap(),
        )
        .unwrap(),
    );
    for entities in [lines, bent] {
        let sketch = sketch_with_loops(sketch_id(), &[&entities]);
        let held = super::super::profile_loop_contains_points(
            &sketch.profiles[0],
            &entities,
            &[Point2::new(5.0, 5.0)],
            TOLERANCE,
            &local_profile_work(),
        );
        assert_eq!(held, Some(vec![true]));
    }
}
