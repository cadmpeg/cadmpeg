// SPDX-License-Identifier: Apache-2.0
//! A sketch's loop inventory, the direction and ends of boundary uses, and
//! regions picked by loop index (§6.1).

use super::*;
use cadmpeg_ir::design::ops::sketch::SketchLoop;
use cadmpeg_ir::design::selection::{BoundaryUse, Fragment};
use cadmpeg_ir::read::ReadOptions;

const LOOP_REGION: &str = "design.sketchloopregion";

fn line(key: &str, start: [f64; 2], end: [f64; 2]) -> SketchEntity<Planar> {
    sketch_entity(
        key,
        PlanarCurve::Line {
            start: point(start[0], start[1]),
            end: point(end[0], end[1]),
        },
        Vec::new(),
    )
}

fn entity(key: &str) -> SketchEntityId {
    id("sketch-entity", key)
}

fn whole(key: &str, reversed: bool) -> BoundaryUse {
    BoundaryUse {
        reversed: Some(reversed),
        ..BoundaryUse::whole(entity(key))
    }
}

fn piece(key: &str, index: u32, ends: [[f64; 2]; 2], reversed: bool) -> BoundaryUse {
    BoundaryUse {
        fragment: Some(Fragment {
            ends: Some(ends.map(|[x, y]| point(x, y))),
            ..Fragment::of(index, 2)
        }),
        reversed: Some(reversed),
        ..BoundaryUse::new(entity(key))
    }
}

fn entities() -> Vec<SketchEntity<Planar>> {
    vec![
        line("o0", [0.0, 0.0], [40.0, 0.0]),
        line("o1", [40.0, 0.0], [40.0, 20.0]),
        line("o2", [40.0, 20.0], [0.0, 20.0]),
        line("o3", [0.0, 20.0], [0.0, 0.0]),
        line("b", [10.0, 5.0], [30.0, 5.0]),
        line("r", [30.0, 5.0], [30.0, 15.0]),
        line("t", [30.0, 15.0], [10.0, 15.0]),
        line("l", [10.0, 15.0], [10.0, 5.0]),
        line("d", [20.0, 5.0], [20.0, 15.0]),
        line("s0", [50.0, 0.0], [55.0, 0.0]),
        line("s1", [55.0, 0.0], [55.0, 5.0]),
        line("s2", [55.0, 5.0], [50.0, 5.0]),
        line("s3", [50.0, 5.0], [50.0, 0.0]),
    ]
}

fn left_hole() -> SketchLoop {
    SketchLoop::Boundary(vec![
        whole("l", true),
        piece("t", 1, [[20.0, 15.0], [10.0, 15.0]], true),
        whole("d", true),
        piece("b", 0, [[10.0, 5.0], [20.0, 5.0]], true),
    ])
}

fn right_hole() -> SketchLoop {
    SketchLoop::Boundary(vec![
        whole("d", false),
        piece("t", 0, [[30.0, 15.0], [20.0, 15.0]], true),
        whole("r", true),
        piece("b", 1, [[20.0, 5.0], [30.0, 5.0]], true),
    ])
}

fn loops(holes: [SketchLoop; 2]) -> Vec<SketchLoop> {
    let [left, right] = holes;
    vec![
        SketchLoop::Boundary(["o0", "o1", "o2", "o3"].map(|key| whole(key, false)).into()),
        left,
        right,
        SketchLoop::Boundary(["s0", "s1", "s2", "s3"].map(|key| whole(key, false)).into()),
    ]
}

fn loop_region(outer: u32, holes: Vec<u32>) -> PickTarget {
    PickTarget::SketchLoopRegion {
        sketch: sketch_id("profile"),
        outer,
        holes,
    }
}

fn extruding_region(loops: Vec<SketchLoop>, target: PickTarget) -> CadIr {
    let mut ir = sketched();
    ir.design.sketch_entities = entities();
    ir.design.sketch_constraints.clear();
    ir.design.sketches[0].loops = loops;
    let mut picking = extrude();
    picking.profile = named(vec![Picked::new(target)]);
    ir.design.features[1].definition.operation = FeatureOperation::Extrude(Box::new(picking));
    ir
}

fn written_and_read(ir: &CadIr) -> CadIr {
    let text = ir.to_canonical_json().expect("the document writes");
    let (read, report, _) = CadIr::read(text.as_bytes(), &ReadOptions::default())
        .expect("the document reads")
        .without_sidecar();
    assert!(report.is_empty(), "the read repaired {report:#?}");
    assert_eq!(read.to_canonical_json().expect("the read writes"), text);
    read
}

fn profile_target(ir: &CadIr) -> &PickTarget {
    let FeatureOperation::Extrude(extrude) = &ir.design.features[1].definition.operation else {
        panic!("the second feature is the extrude");
    };
    let Picks::Named(picks) = &extrude.profile.picks else {
        panic!("the profile names its picks");
    };
    &picks.as_slice()[0].target
}

fn loop_findings(ir: &CadIr) -> Vec<String> {
    design_findings(ir)
        .into_iter()
        .filter(|finding| {
            finding.rule.as_str().starts_with(LOOP_REGION)
                || finding.rule.as_str().starts_with("design.sketch-loop-")
        })
        .map(|finding| finding.message)
        .collect()
}

#[test]
fn loops_directions_ends_and_a_loop_region_survive_the_wire() {
    let ir = extruding_region(
        loops([left_hole(), right_hole()]),
        loop_region(0, vec![1, 2]),
    );
    assert!(loop_findings(&ir).is_empty(), "{:#?}", loop_findings(&ir));
    let read = written_and_read(&ir);
    assert_eq!(read.design.sketches, ir.design.sketches);
    let sketch = &read.design.sketches[0];
    assert_eq!(sketch.loops, loops([left_hole(), right_hole()]));
    let divider = |profile: &SketchLoop| match profile {
        SketchLoop::Boundary(uses) => uses
            .iter()
            .find(|boundary| boundary.entity == entity("d"))
            .and_then(|boundary| boundary.reversed),
        SketchLoop::Unread => None,
    };
    assert_eq!(divider(&sketch.loops[1]), Some(true));
    assert_eq!(divider(&sketch.loops[2]), Some(false));
    let SketchLoop::Boundary(left) = &sketch.loops[1] else {
        panic!("the left hole states its boundary");
    };
    let piece = left[1].fragment.expect("the top piece states its fragment");
    assert_eq!((piece.index, piece.count), (1, 2));
    assert_eq!(piece.ends, Some([point(20.0, 15.0), point(10.0, 15.0)]));
    assert_eq!(profile_target(&read), &loop_region(0, vec![1, 2]));
}

#[test]
fn hole_identities_survive_an_edit_that_states_unread_boundaries() {
    let unread = extruding_region(
        loops([SketchLoop::Unread, SketchLoop::Unread]),
        loop_region(0, vec![1, 2]),
    );
    assert!(
        loop_findings(&unread).is_empty(),
        "{:#?}",
        loop_findings(&unread)
    );
    let mut edited = written_and_read(&unread);
    assert_eq!(edited.design.sketches, unread.design.sketches);
    edited.design.sketches[0].loops[1] = left_hole();
    edited.design.sketches[0].loops[2] = right_hole();
    let read = written_and_read(&edited);
    assert_eq!(profile_target(&read), &loop_region(0, vec![1, 2]));
    assert_eq!(
        read.design.sketches[0].loops,
        loops([left_hole(), right_hole()])
    );
}

#[test]
fn a_loop_that_no_operation_selects_stays_in_the_inventory() {
    let ir = extruding_region(loops([left_hole(), right_hole()]), loop_region(0, vec![2]));
    let read = written_and_read(&ir);
    let sketch = &read.design.sketches[0];
    assert_eq!(sketch.loops.len(), 4);
    assert_eq!(sketch.loops[1], left_hole());
    assert_eq!(sketch.loops[3], loops([left_hole(), right_hole()])[3]);
}

#[test]
fn a_loop_region_names_each_loop_of_the_inventory_once() {
    let past = extruding_region(loops([left_hole(), right_hole()]), loop_region(0, vec![4]));
    assert_finding(&past, "design.sketchloopregion-names-no-loop");
    let twice = extruding_region(
        loops([left_hole(), right_hole()]),
        loop_region(1, vec![2, 1]),
    );
    assert_finding(&twice, "design.sketchloopregion-names-loop-twice");
    let ruled = |ir: &CadIr| {
        design_findings(ir)
            .into_iter()
            .filter(|finding| finding.rule.as_str().starts_with(LOOP_REGION))
            .count()
    };
    assert_eq!(ruled(&past), 1);
    assert_eq!(ruled(&twice), 1);
}

#[test]
fn a_stated_loop_boundary_names_curves_of_its_sketch() {
    let mut stated = loops([left_hole(), right_hole()]);
    stated[1] = SketchLoop::Boundary(Vec::new());
    stated[2] = SketchLoop::Boundary(vec![
        BoundaryUse::whole(entity("start")),
        BoundaryUse {
            fragment: Some(Fragment::of(2, 2)),
            ..BoundaryUse::whole(entity("b"))
        },
    ]);
    let mut ir = extruding_region(stated, loop_region(0, vec![1, 2]));
    ir.design.sketch_entities.push(sketch_entity(
        "start",
        PlanarCurve::Point(point(0.0, 0.0)),
        Vec::new(),
    ));
    assert_finding(&ir, "design.sketch-loop-boundary-empty");
    assert_finding(&ir, "design.sketch-loop-boundary-use-names-no-non");
    assert_finding(&ir, "design.sketch-loop-boundary-fragment-index-not-below");
}

#[test]
fn a_left_handed_sketch_resolved_frame_is_rejected() {
    use cadmpeg_ir::design::construction::FrameValue;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

    let with_z = |z: Vector3| {
        let mut ir = sketched();
        ir.design.sketches[0].plane = SketchPlane::Placed(Box::new(Construction {
            resolved: Some(FrameValue {
                origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                x_axis: UnitVector3::X_AXIS,
                y_axis: UnitVector3::Y_AXIS,
                z_axis: UnitVector3::new(z).unwrap(),
            }),
            ..unsolved_construction()
        }));
        ir
    };
    assert_no_finding(
        &with_z(Vector3::new(0.0, 0.0, 1.0)),
        "design.sketch-resolved-frame-axes-not-orthonormal",
    );
    assert_finding(
        &with_z(Vector3::new(0.0, 0.0, -1.0)),
        "design.sketch-resolved-frame-axes-not-orthonormal",
    );
}
