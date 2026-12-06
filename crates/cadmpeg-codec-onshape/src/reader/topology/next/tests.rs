// SPDX-License-Identifier: Apache-2.0
use super::{
    chain, charge, profile_cost, read_profile, Outline, Point, Ring, Segment, Shape, WORK_LIMIT,
};

fn polygon(corners: &[Point]) -> Vec<Segment> {
    corners
        .iter()
        .copied()
        .zip(corners.iter().copied().cycle().skip(1))
        .take(corners.len())
        .collect()
}

fn ring(corners: &[Point]) -> Ring {
    let segments = polygon(corners);
    Ring::new(&segments, &chain(&segments).unwrap()).unwrap()
}

fn square(low: Point, high: Point) -> Ring {
    ring(&[low, [high[0], low[1]], high, [low[0], high[1]]])
}

fn outline(outer: Ring, holes: Vec<Ring>) -> Outline {
    Outline::new(
        std::iter::once((true, outer))
            .chain(holes.into_iter().map(|hole| (false, hole)))
            .collect(),
    )
    .unwrap()
}

#[test]
fn a_chain_reorders_and_reverses_segments_into_one_closed_boundary() {
    let mut segments = polygon(&[[0.0, 0.0], [4.0, 0.0], [4.0, 3.0], [0.0, 3.0]]);
    segments.swap(0, 2);
    segments[1] = (segments[1].1, segments[1].0);
    let ring = Ring::new(&segments, &chain(&segments).unwrap()).unwrap();
    assert_eq!(ring.0.len(), 4);
    ring.admit().unwrap();
    assert!(ring.contains([2.0, 1.5]));
    assert!(!ring.contains([5.0, 1.5]));
}

#[test]
fn an_open_or_forked_chain_is_refused() {
    let mut open = polygon(&[[0.0, 0.0], [4.0, 0.0], [4.0, 3.0], [0.0, 3.0]]);
    open.pop();
    assert!(chain(&open).is_err());
    let mut fork = polygon(&[[0.0, 0.0], [4.0, 0.0], [4.0, 3.0], [0.0, 3.0]]);
    fork.push(([4.0, 0.0], [9.0, 9.0]));
    assert!(chain(&fork).is_err());
}

#[test]
fn a_bowtie_boundary_is_not_a_simple_polygon() {
    ring(&[[0.0, 0.0], [4.0, 4.0], [4.0, 0.0], [0.0, 4.0]])
        .admit()
        .unwrap_err();
    ring(&[[0.0, 0.0], [4.0, 0.0], [8.0, 0.0]])
        .admit()
        .unwrap_err();
}

#[test]
fn a_hole_must_lie_inside_the_outer_boundary_without_touching_it() {
    let outer = || square([0.0, 0.0], [10.0, 10.0]);
    for hole in [
        square([11.0, 1.0], [12.0, 2.0]),
        square([0.0, 1.0], [2.0, 2.0]),
        square([4.0, 4.0], [12.0, 6.0]),
    ] {
        Outline::new(vec![(true, outer()), (false, hole)]).unwrap_err();
    }
    Outline::new(vec![
        (true, outer()),
        (false, square([2.0, 2.0], [3.0, 3.0])),
        (false, square([2.5, 2.5], [2.75, 2.75])),
    ])
    .unwrap_err();
}

#[test]
fn a_convex_face_covers_a_profile_inside_or_on_its_rim() {
    let face = outline(square([0.0, 0.0], [20.0, 10.0]), vec![]);
    assert!(face.covers(&square([0.0, 0.0], [20.0, 10.0])).unwrap());
    assert!(face.covers(&square([1.0, 1.0], [5.0, 5.0])).unwrap());
    assert!(!face.covers(&square([1.0, 1.0], [21.0, 5.0])).unwrap());
}

#[test]
fn a_concave_face_covers_only_a_profile_in_one_arm() {
    let face = outline(
        ring(&[
            [-4.0, -4.0],
            [4.0, -4.0],
            [4.0, 0.0],
            [0.0, 0.0],
            [0.0, 4.0],
            [-4.0, 4.0],
        ]),
        vec![],
    );
    assert!(face.covers(&square([-3.0, -3.0], [-1.0, 3.0])).unwrap());
    assert!(!face.covers(&square([1.0, 1.0], [3.0, 3.0])).unwrap());
    assert!(!face.covers(&square([-1.0, -1.0], [2.0, 2.0])).unwrap());
    assert!(face.overlaps(&square([-1.0, -1.0], [2.0, 2.0])).unwrap());
    assert!(!face.overlaps(&square([1.0, 1.0], [3.0, 3.0])).unwrap());
}

#[test]
fn a_hole_in_the_footprint_defeats_coverage_wherever_it_lies() {
    let face = outline(
        square([0.0, 0.0], [20.0, 10.0]),
        vec![square([9.0, 4.0], [11.0, 6.0])],
    );
    // The hole sits inside the profile, on its boundary, or around it.
    assert!(!face.covers(&square([0.0, 0.0], [20.0, 10.0])).unwrap());
    assert!(!face.covers(&square([10.0, 5.0], [15.0, 8.0])).unwrap());
    assert!(!face.covers(&square([9.5, 4.5], [10.5, 5.5])).unwrap());
    assert!(face.covers(&square([12.0, 1.0], [15.0, 9.0])).unwrap());
    assert!(face.overlaps(&square([10.0, 5.0], [15.0, 8.0])).unwrap());
    assert!(!face.overlaps(&square([9.5, 4.5], [10.5, 5.5])).unwrap());
}

#[test]
fn a_distant_profile_does_not_overlap_the_footprint() {
    let face = outline(square([0.0, 0.0], [20.0, 10.0]), vec![]);
    assert!(!face.overlaps(&square([30.0, 0.0], [31.0, 1.0])).unwrap());
    assert!(face.overlaps(&square([-5.0, -5.0], [30.0, 30.0])).unwrap());
}

#[test]
fn profile_work_is_charged_to_the_shared_budget() {
    let mut work = WORK_LIMIT;
    charge(&mut work, profile_cost(700)).unwrap();
    assert_eq!(work, WORK_LIMIT - 2 * 700 * 700);
    // A second charge from the same budget runs out before a profile of this size would.
    charge(&mut work, profile_cost(700)).unwrap_err();
    let mut fresh = WORK_LIMIT;
    charge(&mut fresh, profile_cost(1_100)).unwrap_err();
    charge(&mut fresh, profile_cost(usize::MAX)).unwrap_err();
}

#[test]
fn a_convex_face_covers_a_disk_only_when_every_edge_clears_it() {
    let face = outline(square([0.0, 0.0], [20.0, 10.0]), vec![]);
    assert!(face.covers_disk([10.0, 5.0], 5.0));
    assert!(face.covers_disk([10.0, 5.0], 4.0));
    assert!(!face.covers_disk([10.0, 5.0], 5.5));
    assert!(!face.covers_disk([2.0, 5.0], 3.0));
    assert!(!face.covers_disk([30.0, 5.0], 1.0));
}

#[test]
fn a_concave_face_and_a_hole_bound_a_disk() {
    let face = outline(
        ring(&[
            [-4.0, -4.0],
            [4.0, -4.0],
            [4.0, 0.0],
            [0.0, 0.0],
            [0.0, 4.0],
            [-4.0, 4.0],
        ]),
        vec![],
    );
    assert!(face.covers_disk([-2.0, 0.0], 1.5));
    assert!(!face.covers_disk([-2.0, 0.0], 2.5));
    assert!(!face.covers_disk([2.0, 2.0], 0.5));
    assert!(face.overlaps_disk([-2.0, 0.0], 2.5));
    assert!(!face.overlaps_disk([2.0, 2.0], 1.0));
    let holed = outline(
        square([0.0, 0.0], [20.0, 10.0]),
        vec![square([9.0, 4.0], [11.0, 6.0])],
    );
    // The hole lies inside, on the rim of, or around the disk.
    assert!(!holed.covers_disk([10.0, 5.0], 3.0));
    assert!(!holed.covers_disk([10.0, 5.0], 0.5));
    assert!(holed.covers_disk([15.0, 5.0], 3.0));
    assert!(holed.overlaps_disk([12.0, 5.0], 1.5));
    assert!(!holed.overlaps_disk([10.0, 5.0], 0.5));
}

mod circular_profile {
    use super::{read_profile, Shape, WORK_LIMIT};
    use crate::reader::selection::{Profile, RingUse, TrimmedRegion};
    use crate::reader::sketch::{SketchFrame, SolvedEntity, SolvedGeometry, SolvedSketch};
    use cadmpeg_core::json;
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;

    fn entity(name: &str, geometry: SolvedGeometry) -> SolvedEntity {
        SolvedEntity {
            id: SketchEntityId::mint(format!("onshape:model:entity#{name}")).unwrap(),
            construction: false,
            endpoint_refs: Vec::new(),
            geometry,
        }
    }

    fn sketch(entities: Vec<SolvedEntity>) -> SolvedSketch {
        SolvedSketch {
            id: SketchId::mint("onshape:model:sketch#s".to_owned()).unwrap(),
            owner: "onshape:model:feature#s".to_owned(),
            name: None,
            frame: SketchFrame {
                origin: [0.0; 3],
                normal: [0.0, 0.0, 1.0],
                u_axis: [1.0, 0.0, 0.0],
            },
            entities,
            carriers: Vec::new(),
            relations: Vec::new(),
            unread: false,
        }
    }

    fn circle(name: &str) -> SolvedEntity {
        entity(
            name,
            SolvedGeometry::Circle {
                center: Point2 { u: 3.0, v: 4.0 },
                radius: 2.0,
            },
        )
    }

    fn line(name: &str, start: [f64; 2], end: [f64; 2]) -> SolvedEntity {
        entity(
            name,
            SolvedGeometry::Line {
                start: Point2 {
                    u: start[0],
                    v: start[1],
                },
                end: Point2 {
                    u: end[0],
                    v: end[1],
                },
            },
        )
    }

    fn trimmed(sketch: &SolvedSketch, uses: &[(usize, [f64; 2])]) -> TrimmedRegion {
        TrimmedRegion {
            outer: uses
                .iter()
                .map(|&(index, interval)| RingUse {
                    entity: sketch.entities[index].id.clone(),
                    interval,
                    reversed: false,
                })
                .collect(),
            holes: Vec::new(),
        }
    }

    fn region(sketch: &SolvedSketch, uses: &[(usize, [f64; 2])]) -> Profile {
        Profile::Regions {
            sketch: sketch.id.clone(),
            regions: vec![trimmed(sketch, uses)],
        }
    }

    fn read(profile: &Profile, sketch: SolvedSketch) -> Result<super::super::Profile, String> {
        let feature = json!({"parameters": []});
        let mut work = WORK_LIMIT;
        read_profile(&feature, profile, &[sketch], &mut work)
    }

    #[test]
    fn one_full_circle_region_is_a_disk() {
        let sketch = sketch(vec![circle("c")]);
        let profile = region(&sketch, &[(0, [0.0, std::f64::consts::TAU])]);
        let read = read(&profile, sketch).unwrap();
        assert!(matches!(read.shape, Shape::Disk { .. }));
        assert_eq!(read.shape.bounds(), [1.0, 5.0, 2.0, 6.0]);
    }

    #[test]
    fn a_whole_sketch_of_one_circle_is_a_disk() {
        let sketch = sketch(vec![circle("c")]);
        let profile = Profile::Sketch(sketch.id.clone());
        assert!(matches!(
            read(&profile, sketch).unwrap().shape,
            Shape::Disk { .. }
        ));
    }

    #[test]
    fn a_partial_circle_or_a_region_with_holes_or_siblings_is_refused() {
        let sketch = sketch(vec![circle("c"), circle("d")]);
        let partial = region(&sketch, &[(0, [0.0, 3.0])]);
        assert!(read(&partial, sketch.clone()).is_err());
        let full = [(0, [0.0, std::f64::consts::TAU])];
        let mut holed = trimmed(&sketch, &full);
        holed.holes.push(trimmed(&sketch, &full).outer);
        let holed = Profile::Regions {
            sketch: sketch.id.clone(),
            regions: vec![holed],
        };
        assert!(read(&holed, sketch.clone()).is_err());
        let siblings = Profile::Regions {
            sketch: sketch.id.clone(),
            regions: vec![trimmed(&sketch, &full), trimmed(&sketch, &[(1, full[0].1)])],
        };
        assert!(read(&siblings, sketch.clone()).is_err());
        // A whole sketch of two circles is no single boundary.
        assert!(read(&Profile::Sketch(sketch.id.clone()), sketch).is_err());
    }

    #[test]
    fn a_region_of_full_lines_is_the_polygon_of_those_lines() {
        // The unused fourth line shows that only the region's curves bound the profile.
        let sketch = sketch(vec![
            line("a", [0.0, 0.0], [4.0, 0.0]),
            line("b", [4.0, 0.0], [4.0, 3.0]),
            line("c", [4.0, 3.0], [0.0, 0.0]),
            line("d", [9.0, 9.0], [10.0, 9.0]),
        ]);
        let profile = region(
            &sketch,
            &[(0, [0.0, 1.0]), (1, [0.0, 1.0]), (2, [0.0, 1.0])],
        );
        let read = read(&profile, sketch).unwrap();
        assert!(matches!(read.shape, Shape::Polygon(_)));
        assert_eq!(read.shape.bounds(), [0.0, 4.0, 0.0, 3.0]);
    }
}
