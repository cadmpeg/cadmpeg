// SPDX-License-Identifier: Apache-2.0

use super::super::{PlaneFrame, Sampled};
use super::{changed_regions, Change};
use crate::design::extrude_travel::{ExtrudeTravel, TravelEnd, TravelSides, TravelStart};
use crate::design::geometry::{AtomicSketchRegion, ProfileGeometryWork};
use crate::design::profile_select::ScopedExtrudeProfileResolution;
use crate::design::profiles::{PlanarProfileRef, SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry};
use crate::design::test_support::empty_sketch;
use crate::test_support::extrusion::{distance, travel};
use crate::test_support::history::{delta_state, history, plane_faces};
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCurveAxis, AsmHistoricalEdge,
    AsmHistoricalEntityDelta, AsmHistoricalOptionalCarrierBinding, AsmHistoricalPlane,
    AsmHistoricalPoint, AsmHistoricalRelation, AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::math::{Point2, Point3};
use std::collections::BTreeSet;

const TOLERANCE: f64 = 1.0e-6;
const BODY: i64 = 1;
const REGION: i64 = 2;
const SHELL: i64 = 3;

/// A block over `x` and over y from zero to `depth`, from height `bottom` to a
/// top that runs from `tops[0]` to `tops[1]` along x.
#[derive(Clone, Copy)]
pub(in crate::design::profile_select) struct Block {
    pub(in crate::design::profile_select) slot: i64,
    pub(in crate::design::profile_select) x: [f64; 2],
    pub(in crate::design::profile_select) depth: f64,
    pub(in crate::design::profile_select) bottom: f64,
    pub(in crate::design::profile_select) tops: [f64; 2],
}

fn block(slot: i64, x: [f64; 2], bottom: f64, top: f64) -> Block {
    Block {
        slot,
        x,
        depth: 1.0,
        bottom,
        tops: [top, top],
    }
}

/// One body of blocks that lie beside each other.
pub(in crate::design::profile_select) fn body(blocks: &[Block]) -> AsmHistoricalTopology {
    let mut topology = AsmHistoricalTopology::default();
    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let mut faces = Vec::new();
    for block in blocks {
        let base = block.slot * 1000;
        let ([low, high], [top, high_top]) = (block.x, block.tops);
        let points = [
            Point3::new(low, 0.0, block.bottom),
            Point3::new(high, 0.0, block.bottom),
            Point3::new(high, block.depth, block.bottom),
            Point3::new(low, block.depth, block.bottom),
            Point3::new(low, 0.0, top),
            Point3::new(high, 0.0, high_top),
            Point3::new(high, block.depth, high_top),
            Point3::new(low, block.depth, top),
        ];
        for (index, position) in points.into_iter().enumerate() {
            let vertex = base + 100 + i64::try_from(index).unwrap();
            topology.vertex_points.push(AsmHistoricalCarrierBinding {
                entity: vertex,
                carrier: vertex + 100,
            });
            topology.point_positions.push(AsmHistoricalPoint {
                point: vertex + 100,
                position,
            });
        }
        let facets = [
            [0, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ];
        for (index, corners) in facets.into_iter().enumerate() {
            let face = base + i64::try_from(index).unwrap();
            let [surface, ring] = [face + 300, face + 400];
            faces.push(face);
            topology.faces.push(face);
            topology.face_surfaces.push(AsmHistoricalCarrierBinding {
                entity: face,
                carrier: surface,
            });
            let origin = points[corners[0]];
            topology.surface_planes.push(AsmHistoricalPlane {
                surface,
                origin,
                normal: points[corners[1]]
                    .vector_from(origin)
                    .cross(points[corners[3]].vector_from(origin))
                    .unit()
                    .unwrap(),
            });
            topology.face_loops.push(relation(face, vec![ring]));
            let mut coedges = Vec::new();
            for side in 0..4 {
                let edge = base + 500 + i64::try_from(index * 4 + side).unwrap();
                let [start, end] = [corners[side], corners[(side + 1) % 4]];
                coedges.push(edge);
                topology.coedge_topology.push(AsmHistoricalCoedge {
                    coedge: edge,
                    owner_loop: ring,
                    edge,
                    next: 0,
                    previous: 0,
                    radial_next: 0,
                });
                topology.edge_vertices.push(AsmHistoricalEdge {
                    edge,
                    start_vertex: base + 100 + i64::try_from(start).unwrap(),
                    end_vertex: base + 100 + i64::try_from(end).unwrap(),
                });
                topology
                    .edge_curves
                    .push(AsmHistoricalOptionalCarrierBinding {
                        entity: edge,
                        carrier: Some(edge + 100),
                    });
                topology.curve_axes.push(AsmHistoricalCurveAxis {
                    curve: edge + 100,
                    origin: points[start],
                    direction: points[end].vector_from(points[start]),
                });
            }
            topology.loop_coedges.push(relation(ring, coedges));
        }
    }
    if !blocks.is_empty() {
        topology.bodies.push(BODY);
        topology.regions.push(REGION);
        topology.shells.push(SHELL);
        topology.body_regions.push(relation(BODY, vec![REGION]));
        topology.region_shells.push(relation(REGION, vec![SHELL]));
        topology.shell_faces.push(relation(SHELL, faces));
    }
    topology
}

fn sketch() -> Sketch {
    empty_sketch(SketchId::mint("synthetic:test:sketch#changed-material").unwrap())
}

/// Three unit cells side by side.
fn cells() -> Vec<SketchEntity> {
    lines(&[
        ("bottom", (0.0, 0.0), (3.0, 0.0)),
        ("right", (3.0, 0.0), (3.0, 1.0)),
        ("top", (3.0, 1.0), (0.0, 1.0)),
        ("left", (0.0, 1.0), (0.0, 0.0)),
        ("first", (1.0, 0.0), (1.0, 1.0)),
        ("second", (2.0, 0.0), (2.0, 1.0)),
    ])
}

/// The name, the start, and the end of a line.
type Line<'a> = (&'a str, (f64, f64), (f64, f64));

fn lines(lines: &[Line<'_>]) -> Vec<SketchEntity> {
    let sketch = sketch();
    lines
        .iter()
        .map(|(name, start, end)| {
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:curve#{name}")).unwrap(),
                sketch.id.clone(),
                SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1))
                    .unwrap(),
            )
        })
        .collect()
}

/// The names of the curves around each picked region.
fn picked(
    before: &[Block],
    after: &[Block],
    operation: DesignExtrudeOperation,
) -> Option<Vec<BTreeSet<String>>> {
    let through = travel(operation, TravelSides::One(TravelEnd::ThroughAll));
    picked_by(before, after, &through)
}

fn picked_by(
    before: &[Block],
    after: &[Block],
    travel: &ExtrudeTravel,
) -> Option<Vec<BTreeSet<String>>> {
    picked_between([body(before), body(after)], travel)
}

fn picked_between(
    states: [AsmHistoricalTopology; 2],
    travel: &ExtrudeTravel,
) -> Option<Vec<BTreeSet<String>>> {
    Some(
        picked_regions(&cells(), states, travel)?
            .iter()
            .map(|region| {
                let SketchProfileRegion::Trimmed { outer_boundary, .. } = region else {
                    panic!("trimmed region");
                };
                names(outer_boundary)
            })
            .collect(),
    )
}

fn names(boundary: &[SketchProfileBoundaryUse]) -> BTreeSet<String> {
    boundary
        .iter()
        .map(|use_| {
            let id = use_.entity.as_str();
            id[id.rfind('#').unwrap() + 1..].to_owned()
        })
        .collect()
}

fn picked_regions(
    entities: &[SketchEntity],
    [before, after]: [AsmHistoricalTopology; 2],
    travel: &ExtrudeTravel,
) -> Option<Vec<SketchProfileRegion>> {
    let states = [(2, after), (1, before)]
        .into_iter()
        .map(|(state, topology)| {
            (
                delta_state(
                    format!("synthetic:test:state#{state}"),
                    "synthetic:test:history#changed-material",
                    state,
                ),
                Some(topology),
                Vec::new(),
            )
        })
        .collect();
    let history = history(
        "synthetic:test:history#changed-material".into(),
        0,
        None,
        false,
        states,
    );
    let shown = crate::test_support::with_decode_context(|ctx| {
        let work = ProfileGeometryWork::new();
        changed_regions(
            &sketch(),
            ScopedExtrudeProfileResolution {
                entities,
                spatial_entities: &[],
                histories: std::slice::from_ref(&history),
                linear_tolerance: TOLERANCE,
                angular_tolerance: TOLERANCE,
                profile_work: &work,
                ctx,
            },
            (2, 1),
            travel,
        )
    })
    .unwrap()?;
    let PlanarProfileRef::SketchRegions { regions, .. } = shown else {
        panic!("sketch regions");
    };
    Some(regions.as_slice().to_vec())
}

fn middle_cell() -> Vec<BTreeSet<String>> {
    vec![["bottom", "first", "second", "top"]
        .map(str::to_owned)
        .into()]
}

#[test]
fn a_cut_through_a_body_shows_the_region_whose_material_it_removes() {
    let before = [block(10, [0.0, 3.0], -1.0, 2.0)];
    let after = [
        block(11, [0.0, 1.0], -1.0, 2.0),
        block(12, [2.0, 3.0], -1.0, 2.0),
    ];
    assert_eq!(
        picked(&before, &after, DesignExtrudeOperation::Cut),
        Some(middle_cell())
    );
}

#[test]
fn a_slanted_face_shows_the_material_that_a_cut_removes() {
    let slanted = |slot, x: [f64; 2]| Block {
        slot,
        x,
        depth: 1.0,
        bottom: -1.0,
        tops: [1.0 + x[0], 1.0 + x[1]],
    };
    assert_eq!(
        picked(
            &[slanted(10, [0.0, 3.0])],
            &[slanted(11, [0.0, 1.0]), slanted(12, [2.0, 3.0])],
            DesignExtrudeOperation::Cut
        ),
        Some(middle_cell())
    );
}

#[test]
fn a_join_shows_the_region_whose_air_it_fills() {
    let left = block(10, [0.0, 1.0], 0.0, 1.0);
    assert_eq!(
        picked(
            &[left],
            &[left, block(11, [1.0, 2.0], 0.0, 2.0)],
            DesignExtrudeOperation::Join
        ),
        Some(middle_cell())
    );
}

#[test]
fn a_new_body_shows_its_region() {
    assert_eq!(
        picked(
            &[],
            &[block(10, [1.0, 2.0], 0.0, 2.0)],
            DesignExtrudeOperation::NewBody
        ),
        Some(middle_cell())
    );
}

/// A new body with a square hole, over a rectangle that holds the square.
fn picked_around_a_hole(divided: bool) -> Option<Vec<SketchProfileRegion>> {
    let mut entities = lines(&[
        ("bottom", (0.0, 0.0), (6.0, 0.0)),
        ("right", (6.0, 0.0), (6.0, 6.0)),
        ("top", (6.0, 6.0), (0.0, 6.0)),
        ("left", (0.0, 6.0), (0.0, 0.0)),
        ("inner-bottom", (2.0, 2.0), (4.0, 2.0)),
        ("inner-right", (4.0, 2.0), (4.0, 4.0)),
        ("inner-top", (4.0, 4.0), (2.0, 4.0)),
        ("inner-left", (2.0, 4.0), (2.0, 2.0)),
    ]);
    if divided {
        entities.extend(lines(&[("divider", (3.0, 2.0), (3.0, 4.0))]));
    }
    let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
    let hole = vec![(2.0, 2.0), (2.0, 4.0), (4.0, 4.0), (4.0, 2.0)];
    let mut after = plane_faces(&[
        (11, 0.0, vec![outer.clone(), hole.clone()]),
        (12, 1.0, vec![outer, hole]),
    ]);
    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    after.bodies = vec![BODY].into();
    after.regions = vec![REGION].into();
    after.shells = vec![SHELL].into();
    after.body_regions = vec![relation(BODY, vec![REGION])].into();
    after.region_shells = vec![relation(REGION, vec![SHELL])].into();
    after.shell_faces = vec![relation(SHELL, vec![11, 12])].into();
    let through = travel(
        DesignExtrudeOperation::NewBody,
        TravelSides::One(TravelEnd::ThroughAll),
    );
    picked_regions(&entities, [body(&[]), after], &through)
}

#[test]
fn a_new_body_with_a_hole_shows_its_region_with_the_whole_hole() {
    for divided in [false, true] {
        let regions = picked_around_a_hole(divided).expect("one region");
        let [SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        }] = regions.as_slice()
        else {
            panic!("one trimmed region: {regions:?}");
        };
        assert_eq!(
            names(outer_boundary),
            ["bottom", "left", "right", "top"].map(str::to_owned).into()
        );
        let [hole] = hole_boundaries.as_slice() else {
            panic!("one hole: {hole_boundaries:?}");
        };
        assert_eq!(
            names(hole),
            ["inner-bottom", "inner-left", "inner-right", "inner-top"]
                .map(str::to_owned)
                .into()
        );
        // The lines of the hole run counterclockwise and the hole clockwise.
        assert!(hole.iter().all(|use_| use_.reversed));
    }
}

#[test]
fn a_region_over_air_leaves_a_cut_undecided() {
    let before = [block(10, [0.0, 2.0], -1.0, 2.0)];
    let after = [block(11, [0.0, 1.0], -1.0, 2.0)];
    assert_eq!(picked(&before, &after, DesignExtrudeOperation::Cut), None);
}

#[test]
fn a_region_inside_the_body_leaves_a_join_undecided() {
    let right = block(10, [2.0, 3.0], 0.0, 2.0);
    assert_eq!(
        picked(
            &[right],
            &[right, block(11, [1.0, 2.0], 0.0, 2.0)],
            DesignExtrudeOperation::Join
        ),
        None
    );
}

#[test]
fn a_change_that_ends_inside_a_region_shows_no_region() {
    let before = [block(10, [0.0, 3.0], -1.0, 2.0)];
    for edge in [1.25, 1.75] {
        let after = [
            block(11, [0.0, 1.0], -1.0, 2.0),
            block(12, [edge, 3.0], -1.0, 2.0),
        ];
        assert_eq!(picked(&before, &after, DesignExtrudeOperation::Cut), None);
    }
}

#[test]
fn a_new_wall_off_the_outline_shows_no_region() {
    let before = [block(10, [0.0, 3.0], -1.0, 2.0)];
    let after = [
        block(11, [0.0, 1.0], -1.0, 2.0),
        block(12, [2.0, 2.1], -1.0, 2.0),
        block(13, [2.2, 3.0], -1.0, 2.0),
    ];
    assert_eq!(picked(&before, &after, DesignExtrudeOperation::Cut), None);
}

#[test]
fn a_change_longer_than_the_travel_shows_no_region() {
    let middle = |high| [block(10, [1.0, 2.0], 0.0, high)];
    let join = |start| ExtrudeTravel {
        start,
        ..travel(
            DesignExtrudeOperation::Join,
            TravelSides::One(distance(2.0)),
        )
    };
    let faces = || TravelStart::Faces {
        group: "synthetic:test:group#start".into(),
        offset: 0.0,
    };
    for start in [TravelStart::ProfilePlane, faces()] {
        let join = join(start);
        assert_eq!(picked_by(&[], &middle(2.0), &join), Some(middle_cell()));
        assert_eq!(picked_by(&[], &middle(3.0), &join), None);
    }
    let apart = [
        block(10, [0.0, 1.0], 0.0, 2.0),
        block(11, [1.0, 2.0], 3.0, 5.0),
    ];
    assert_eq!(
        picked_by(&[], &apart, &join(TravelStart::ProfilePlane)),
        None
    );
    let regions = picked_by(&[], &apart, &join(faces())).map(|regions| regions.len());
    assert_eq!(regions, Some(2));
}

#[test]
fn a_change_beside_the_sketch_shows_no_region() {
    let before = [block(10, [0.0, 5.0], -1.0, 2.0)];
    let after = [block(11, [0.0, 2.0], -1.0, 2.0)];
    assert_eq!(picked(&before, &after, DesignExtrudeOperation::Cut), None);
}

#[test]
fn a_cut_that_adds_material_shows_no_region() {
    let before = [block(10, [0.0, 3.0], -1.0, 2.0)];
    let after = [
        block(11, [0.0, 1.0], -1.0, 2.0),
        block(12, [2.0, 3.0], -1.0, 4.0),
    ];
    assert_eq!(picked(&before, &after, DesignExtrudeOperation::Cut), None);
}

/// The same faces, with those of block `slot` in a body of their own.
fn with_own_body(mut topology: AsmHistoricalTopology, slot: i64) -> AsmHistoricalTopology {
    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let (own, others) = topology
        .faces
        .iter()
        .copied()
        .partition::<Vec<_>, _>(|face| face / 1000 == slot);
    let shells = vec![relation(SHELL, others), relation(SHELL + 3, own)];
    topology.shell_faces = shells.into();
    topology.bodies.push(BODY + 3);
    topology.regions.push(REGION + 3);
    topology.shells.push(SHELL + 3);
    topology
        .body_regions
        .push(relation(BODY + 3, vec![REGION + 3]));
    topology
        .region_shells
        .push(relation(REGION + 3, vec![SHELL + 3]));
    topology
}

#[test]
fn a_join_that_copies_another_target_body_shows_no_region() {
    let shown = |other: Block, operation| {
        let target = block(10, [0.0, 1.0], 0.0, 1.0);
        let joined = [
            target,
            other,
            block(12, [1.0, 2.0], 0.0, 2.0),
            block(13, [2.0, 3.0], 0.0, 3.0),
        ];
        let states =
            [&[target, other][..], &joined].map(|blocks| with_own_body(body(blocks), other.slot));
        let through = travel(operation, TravelSides::One(TravelEnd::ThroughAll));
        picked_between(states, &through).map(|regions| regions.len())
    };
    let whole = block(11, [1.0, 2.0], 0.0, 2.0);
    let lower = block(11, [1.0, 2.0], 0.0, 1.0);
    let beside = block(11, [4.0, 5.0], 0.0, 2.0);
    assert_eq!(shown(whole, DesignExtrudeOperation::Join), None);
    assert_eq!(shown(lower, DesignExtrudeOperation::Join), Some(2));
    assert_eq!(shown(beside, DesignExtrudeOperation::Join), Some(2));
    assert_eq!(shown(whole, DesignExtrudeOperation::NewBody), Some(2));
}

/// Whether a Cut under two unit cells picks both when its new wall ends within
/// their shared edge, which the second cell traces against the first one when
/// `opposite`.
fn picks_beside_a_wall_on_the_shared_edge(opposite: bool) -> bool {
    let ring = |low: f64| {
        let high = low + 1.0;
        [(low, 0.0), (high, 0.0), (high, 1.0), (low, 1.0)].map(|(u, v)| Point2::new(u, v))
    };
    let [first, second] = [ring(0.0), ring(1.0)];
    let mut entities = Vec::new();
    let mut side = |start: Point2, end: Point2| {
        let id = format!("synthetic:test:curve#side-{}", entities.len());
        let entity = SketchEntity::new(
            SketchEntityId::mint(id).unwrap(),
            sketch().id,
            SketchGeometry::line(start, end).unwrap(),
        );
        let use_ = SketchProfileBoundaryUse {
            entity: entity.id().clone(),
            parameter_range: DirectedParameterRange::new([0.0, 1.0]).unwrap(),
            reversed: false,
        };
        entities.push(entity);
        use_
    };
    let shared = side(first[1], first[2]);
    let left = [(0, 1), (2, 3), (3, 0)].map(|(from, to)| side(first[from], first[to]));
    let right = [(0, 1), (1, 2), (2, 3)].map(|(from, to)| side(second[from], second[to]));
    let region = |sides: [SketchProfileBoundaryUse; 3], reversed, ring: [Point2; 4]| {
        let shared = SketchProfileBoundaryUse {
            reversed,
            ..shared.clone()
        };
        AtomicSketchRegion {
            boundary: sides.into_iter().chain([shared]).collect(),
            polyline: ring.to_vec(),
            holes: Some(Vec::new()),
            island_absence_assumed: false,
        }
    };
    let regions = [region(left, false, first), region(right, opposite, second)];
    let sampled = [0.5, 1.5].map(|u| Point2::new(u, 0.5));
    let sampled: Vec<Sampled<'_>> = regions
        .iter()
        .zip(sampled)
        .map(|(region, point)| Sampled {
            region,
            point: Some(point),
            nested: Vec::new(),
        })
        .collect();
    let before = body(&[block(10, [0.0, 2.0], -1.0, 2.0)]);
    let after = body(&[Block {
        depth: 0.4,
        ..block(11, [1.0, 2.0], -1.0, 0.5)
    }]);
    let faces = AsmHistoricalEntityDelta {
        inserted: after.faces.to_vec(),
        deleted: before.faces.to_vec(),
        updated: Vec::new(),
    };
    let frame = PlaneFrame::of_sketch(&sketch());
    let change = Change::of(&frame, [&before, &after], &faces, false, TOLERANCE).unwrap();
    let cut = DesignExtrudeOperation::Cut;
    let through = travel(cut, TravelSides::One(TravelEnd::ThroughAll));
    let work = ProfileGeometryWork::new();
    super::picked(&change, &through, &sampled, &entities, &work, TOLERANCE).is_some()
}

#[test]
fn a_shared_edge_leaves_the_outline_only_when_its_uses_run_in_opposite_directions() {
    assert!(picks_beside_a_wall_on_the_shared_edge(false));
    assert!(!picks_beside_a_wall_on_the_shared_edge(true));
}
