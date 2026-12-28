// SPDX-License-Identifier: Apache-2.0

use super::super::{PlaneFrame, Sampled};
use super::{changed_regions, outlines, Change, ChangedRegions};
use crate::design::extrude_travel::{ExtrudeTravel, TravelEnd, TravelSides, TravelStart};
use crate::design::geometry::{
    sketch_geometry_parameter_range, AtomicSketchRegion, ProfileGeometryWork,
};
use crate::design::profile_select::ring_names::RingNames;
use crate::design::profile_select::ScopedExtrudeProfileResolution;
use crate::design::profiles::{PlanarProfileRef, SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry};
use crate::design::test_support::empty_sketch;
use crate::test_support::extrusion::{distance, travel};
use crate::test_support::history::{delta_state, edge_sample, history, plane_faces};
use cadmpeg_f3d_native::history_records::{
    AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCurveAxis,
    AsmHistoricalEdge, AsmHistoricalEntityDelta, AsmHistoricalEnvelope, AsmHistoricalFaceSense,
    AsmHistoricalOptionalCarrierBinding, AsmHistoricalPlane, AsmHistoricalPoint,
    AsmHistoricalRelation, AsmHistoricalTopology, AsmHistoricalTopologyDelta,
};
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::{Angle, DirectedParameterRange, Length};
use std::collections::BTreeSet;

mod cylinders;
mod idle_regions;
mod islands;
mod other_component;
mod ring_sides;
mod splines;
mod stored_holes;

const TOLERANCE: f64 = 1.0e-6;
const BODY: i64 = 1;
const REGION: i64 = 2;
const SHELL: i64 = 3;

/// A block over `x` and `y`, from height `bottom` to a top that runs from
/// `tops[0]` to `tops[1]` along x.
#[derive(Clone, Copy)]
pub(in crate::design::profile_select) struct Block {
    pub(in crate::design::profile_select) slot: i64,
    pub(in crate::design::profile_select) x: [f64; 2],
    pub(in crate::design::profile_select) y: [f64; 2],
    pub(in crate::design::profile_select) bottom: f64,
    pub(in crate::design::profile_select) tops: [f64; 2],
}

fn block(slot: i64, x: [f64; 2], bottom: f64, top: f64) -> Block {
    Block {
        slot,
        x,
        y: [0.0, 1.0],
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
        let ([low, high], [near, far], [top, high_top]) = (block.x, block.y, block.tops);
        let points = [
            Point3::new(low, near, block.bottom),
            Point3::new(high, near, block.bottom),
            Point3::new(high, far, block.bottom),
            Point3::new(low, far, block.bottom),
            Point3::new(low, near, top),
            Point3::new(high, near, high_top),
            Point3::new(high, far, high_top),
            Point3::new(low, far, top),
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
            topology.face_senses.push(AsmHistoricalFaceSense {
                face,
                forward: true,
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

type Segment<'a> = (&'a str, (f64, f64), (f64, f64));

fn lines(segments: &[Segment<'_>]) -> Vec<SketchEntity> {
    let sketch = sketch();
    segments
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
    let states = [before, after].map(|blocks| (body(blocks), Vec::new()));
    picked_between(states, travel)
}

fn picked_between(
    states: [(AsmHistoricalTopology, Vec<AsmEntityVersion>); 2],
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
    states: [(AsmHistoricalTopology, Vec<AsmEntityVersion>); 2],
    travel: &ExtrudeTravel,
) -> Option<Vec<SketchProfileRegion>> {
    regions_with_names(entities, states, travel, None).map(|(regions, _)| regions)
}

/// The picked regions, and how many regions the names rule out.
fn regions_with_names(
    entities: &[SketchEntity],
    [before, after]: [(AsmHistoricalTopology, Vec<AsmEntityVersion>); 2],
    travel: &ExtrudeTravel,
    names: Option<&RingNames>,
) -> Option<(Vec<SketchProfileRegion>, usize)> {
    regions_in_component(entities, [before, after], travel, names, None)
}

/// As [`regions_with_names`], for a Sketch in another component.
fn regions_in_component(
    entities: &[SketchEntity],
    [before, after]: [(AsmHistoricalTopology, Vec<AsmEntityVersion>); 2],
    travel: &ExtrudeTravel,
    names: Option<&RingNames>,
    places: Option<&DesignProfilePlaces>,
) -> Option<(Vec<SketchProfileRegion>, usize)> {
    let shown = shown_in_component(entities, [before, after], travel, names, places)?;
    let PlanarProfileRef::SketchRegions { regions, .. } = shown.profile else {
        panic!("sketch regions");
    };
    Some((regions.as_slice().to_vec(), shown.ruled_out))
}

fn shown_in_component(
    entities: &[SketchEntity],
    [before, after]: [(AsmHistoricalTopology, Vec<AsmEntityVersion>); 2],
    travel: &ExtrudeTravel,
    names: Option<&RingNames>,
    places: Option<&DesignProfilePlaces>,
) -> Option<ChangedRegions> {
    let states = [(2, after), (1, before)]
        .into_iter()
        .map(|(state, (topology, versions))| {
            (
                delta_state(
                    format!("synthetic:test:state#{state}"),
                    "synthetic:test:history#changed-material",
                    state,
                ),
                Some(topology),
                versions,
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
    crate::test_support::with_decode_context(|ctx| {
        let work = ProfileGeometryWork::new();
        changed_regions(
            (&sketch(), places),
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
            names,
        )
    })
    .unwrap()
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
        y: [0.0, 1.0],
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
    picked_regions(
        &entities,
        [body(&[]), after].map(|topology| (topology, Vec::new())),
        &through,
    )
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

/// The outer side wall of the last cell, and the slots of its surface and of
/// one of its curves.
const UNREAD: i64 = 13_003;
const UNREAD_SURFACE: i64 = UNREAD + 300;
const UNREAD_CURVE: i64 = 13_612;

/// A body whose face `face` has no surface that is read, and no box.
fn unread(blocks: &[Block], face: i64) -> AsmHistoricalTopology {
    let mut topology = body(blocks);
    topology
        .surface_planes
        .retain(|plane| plane.surface != face + 300);
    topology
}

/// Three blocks over the three cells, the outer two with the given heights.
fn row([first, last]: [[f64; 2]; 2]) -> [Block; 3] {
    [
        block(11, [0.0, 1.0], first[0], first[1]),
        block(12, [1.0, 2.0], -1.0, 2.0),
        block(13, [2.0, 3.0], last[0], last[1]),
    ]
}

/// The bodies with and without the middle block, each with the unread face.
fn full_and_open(outer: [[f64; 2]; 2]) -> [AsmHistoricalTopology; 2] {
    let blocks = row(outer);
    [
        unread(&blocks, UNREAD),
        unread(&[blocks[0], blocks[2]], UNREAD),
    ]
}

fn picked_from(
    states: [AsmHistoricalTopology; 2],
    operation: DesignExtrudeOperation,
) -> Option<Vec<BTreeSet<String>>> {
    let through = travel(operation, TravelSides::One(TravelEnd::ThroughAll));
    picked_between(states.map(|topology| (topology, Vec::new())), &through)
}

#[test]
fn a_face_that_a_cut_leaves_hides_no_change() {
    assert_eq!(
        picked_from(full_and_open([[-1.0, 2.0]; 2]), DesignExtrudeOperation::Cut),
        Some(middle_cell())
    );
}

#[test]
fn a_face_that_a_join_leaves_hides_no_change() {
    let [full, open] = full_and_open([[-1.0, 1.0]; 2]);
    assert_eq!(
        picked_from([open, full], DesignExtrudeOperation::Join),
        Some(middle_cell())
    );
}

#[test]
fn a_region_without_a_face_in_the_reach_stays_open_under_an_unread_face() {
    for outside in [[-3.0, -2.0], [3.0, 4.0]] {
        for outer in [[[-1.0, 2.0], outside], [outside, [-1.0, 2.0]]] {
            assert_eq!(
                picked_from(full_and_open(outer), DesignExtrudeOperation::Cut),
                None
            );
        }
        let [full, open] = full_and_open([[-1.0, 1.0], outside]);
        assert_eq!(
            picked_from([open, full], DesignExtrudeOperation::Join),
            None
        );
    }
}

#[test]
fn a_join_shows_no_region_beside_material_that_fills_its_reach() {
    let [full, open] = full_and_open([[-1.0, 1.0], [-1.0, 2.0]]);
    assert_eq!(
        picked_from([open, full], DesignExtrudeOperation::Join),
        None
    );
}

#[test]
fn a_change_under_an_unread_face_needs_the_direction_of_the_operation() {
    let [full, open] = full_and_open([[-1.0, 2.0]; 2]);
    assert_eq!(picked_from([open, full], DesignExtrudeOperation::Cut), None);
    let states = full_and_open([[-1.0, 2.0]; 2]).map(|mut topology| {
        topology.face_senses.retain(|row| row.face / 1000 != 12);
        topology
    });
    assert_eq!(picked_from(states, DesignExtrudeOperation::Cut), None);
}

#[test]
fn an_unread_face_that_the_step_changes_hides_the_change() {
    let blocks = row([[-1.0, 2.0]; 2]);
    let taken = [
        unread(&blocks, 12_003),
        unread(&[blocks[0], blocks[2]], 12_003),
    ];
    assert_eq!(picked_from(taken, DesignExtrudeOperation::Cut), None);

    let changes: [fn(&mut AsmHistoricalTopology); 4] = [
        |after| {
            for row in &mut after.face_surfaces {
                if row.entity == UNREAD {
                    row.carrier += 50;
                }
            }
        },
        |after| {
            for row in &mut after.loop_coedges {
                if row.owner_ref == UNREAD + 400 {
                    row.member_refs.rotate_left(1);
                }
            }
        },
        |after| {
            for row in &mut after.edge_curves {
                if row.carrier == Some(UNREAD_CURVE) {
                    row.carrier = Some(UNREAD_CURVE + 50);
                }
            }
        },
        |after| {
            after.edge_samples.push(edge_sample(
                UNREAD_CURVE - 100,
                Point3::new(3.0, 0.5, -1.0),
                None,
            ));
        },
    ];
    for change in changes {
        let [before, mut after] = full_and_open([[-1.0, 2.0]; 2]);
        change(&mut after);
        assert_eq!(
            picked_from([before, after], DesignExtrudeOperation::Cut),
            None
        );
    }
}

#[test]
fn a_revised_carrier_hides_the_change_under_an_unread_face() {
    let through = travel(
        DesignExtrudeOperation::Cut,
        TravelSides::One(TravelEnd::ThroughAll),
    );
    let shown = |surface_revision, curve_revision| {
        let mut revisions = [[1, 1], [surface_revision, curve_revision]].into_iter();
        let states = full_and_open([[-1.0, 2.0]; 2]).map(|mut topology| {
            topology.surfaces.push(UNREAD_SURFACE);
            topology.curves.push(UNREAD_CURVE);
            let [surface, curve] = revisions.next().unwrap();
            let versions = [(UNREAD_SURFACE, surface), (UNREAD_CURVE, curve)]
                .map(|(entity_ref, record_ref)| AsmEntityVersion {
                    entity_ref,
                    record_ref,
                })
                .to_vec();
            (topology, versions)
        });
        picked_between(states, &through)
    };
    assert_eq!(shown(1, 1), Some(middle_cell()));
    assert_eq!(shown(2, 1), None);
    assert_eq!(shown(1, 2), None);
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
fn two_changed_bodies_with_an_unread_face_show_no_region() {
    let through = travel(
        DesignExtrudeOperation::Cut,
        TravelSides::One(TravelEnd::ThroughAll),
    );
    let [before, after] = full_and_open([[-1.0, 2.0]; 2]);
    let before = with_own_body(before, 12);
    let revised = |record_ref| {
        vec![AsmEntityVersion {
            entity_ref: 11_000,
            record_ref,
        }]
    };
    assert_eq!(
        picked_between([(before, revised(1)), (after, revised(2))], &through),
        None
    );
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
        let states = [&[target, other][..], &joined]
            .map(|blocks| (with_own_body(body(blocks), other.slot), Vec::new()));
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

/// Heights beyond every block.
const OFF: [f64; 2] = [20.0, 30.0];

/// As [`part_of_the_middle_under`], where the unread face lies off the blocks.
fn part_of_the_middle(outer: f64, rest: &[Block]) -> [AsmHistoricalTopology; 2] {
    part_of_the_middle_under(OFF, outer, rest)
}

/// The outer cells hold material from -1 to `outer`, the middle cell the block
/// that the step takes or adds up to x 1.8, and `rest` stands in both states.
/// The outer wall of the last cell is not read. Its box lies over all cells,
/// from `hidden[0]` to `hidden[1]`.
fn part_of_the_middle_under(
    hidden: [f64; 2],
    outer: f64,
    rest: &[Block],
) -> [AsmHistoricalTopology; 2] {
    let step = block(12, [1.0, 1.8], 0.0, 5.0);
    let mut open = vec![
        block(11, [0.0, 1.0], -1.0, outer),
        block(13, [2.0, 3.0], -1.0, outer),
    ];
    open.extend(rest);
    let mut full = open.clone();
    full.insert(1, step);
    [full, open].map(|blocks| {
        let mut topology = unread(&blocks, UNREAD);
        topology.face_envelopes.push(AsmHistoricalEnvelope {
            entity: UNREAD,
            boundary: Vec::new(),
            low: Point3::new(-1.0, -1.0, hidden[0]),
            high: Point3::new(4.0, 2.0, hidden[1]),
        });
        topology
    })
}

fn solid_strip() -> Vec<Block> {
    vec![block(14, [1.8, 2.0], -2.0, 12.0)]
}

fn open_strip() -> Vec<Block> {
    vec![
        block(14, [1.8, 2.0], -4.0, -2.0),
        block(15, [1.8, 2.0], 12.0, 14.0),
    ]
}

fn cut_part(rest: &[Block]) -> Option<Vec<BTreeSet<String>>> {
    picked_from(part_of_the_middle(5.0, rest), DesignExtrudeOperation::Cut)
}

fn join_part(rest: &[Block]) -> Option<Vec<BTreeSet<String>>> {
    let [full, open] = part_of_the_middle(2.0, rest);
    picked_from([open, full], DesignExtrudeOperation::Join)
}

#[test]
fn a_part_that_the_step_leaves_under_an_unread_face_refuses_its_region() {
    assert_eq!(cut_part(&solid_strip()), None);
    assert_eq!(join_part(&open_strip()), None);
}

#[test]
fn a_part_without_work_for_the_step_stays_in_the_picked_region() {
    assert_eq!(cut_part(&open_strip()), Some(middle_cell()));
    assert_eq!(join_part(&solid_strip()), Some(middle_cell()));
}

#[test]
fn one_side_shows_a_part_without_work_for_the_step() {
    assert_eq!(cut_part(&[]), Some(middle_cell()));
    for face in open_strip() {
        assert_eq!(cut_part(&[face]), Some(middle_cell()));
    }
    for (faces, expected) in [
        (14_000..=14_000, Some(middle_cell())),
        (14_001..=14_001, Some(middle_cell())),
        (14_000..=14_001, None),
    ] {
        let [full, open] =
            part_of_the_middle(2.0, &solid_strip()).map(|body| without_senses(body, faces.clone()));
        assert_eq!(
            picked_from([open, full], DesignExtrudeOperation::Join),
            expected,
            "{faces:?}"
        );
    }
}

/// Beyond the last face is air, which a Join would fill.
#[test]
fn a_part_without_a_face_under_it_refuses_the_region_of_a_join() {
    let [full, open] = part_of_the_middle(2.0, &[block(15, [1.8, 2.0], 12.0, 14.0)])
        .map(|body| without_senses(body, 15_000..=15_000));
    assert_eq!(
        picked_from([open, full], DesignExtrudeOperation::Join),
        None
    );
}

#[test]
fn sides_that_disagree_refuse_a_part_without_work_for_the_step() {
    for face in [14_001, 15_000] {
        let states = part_of_the_middle(5.0, &open_strip()).map(|body| turned(body, face));
        assert_eq!(picked_from(states, DesignExtrudeOperation::Cut), None);
    }
    let mut inner = open_strip();
    inner.push(block(16, [1.8, 2.0], 1.0, 2.0));
    let states = part_of_the_middle(5.0, &inner).map(|body| without_senses(body, 16_000..=16_999));
    assert_eq!(picked_from(states, DesignExtrudeOperation::Cut), None);
}

/// The nearest read faces of both strips are at -2 and 12, and the step reaches
/// from 0 to 5.
#[test]
fn an_unread_face_in_the_reach_refuses_its_region() {
    let shown = |hidden| {
        let cut = part_of_the_middle_under(hidden, 5.0, &open_strip());
        let [full, open] = part_of_the_middle_under(hidden, 2.0, &solid_strip());
        [
            picked_from(cut, DesignExtrudeOperation::Cut),
            picked_from([open, full], DesignExtrudeOperation::Join),
        ]
    };
    let within = 0.5 * TOLERANCE;
    for hidden in [
        [2.4, 2.6],
        [2.5, 2.5],
        [-1.0, 1.0],
        [4.0, 8.0],
        [-9.0, 19.0],
    ] {
        assert_eq!(shown(hidden), [None, None], "{hidden:?}");
    }
    for hidden in [
        [-4.0, -3.0],
        [13.0, 14.0],
        [-3.0, -2.0],
        [12.0, 13.0],
        [-3.0, -1.0],
        [11.0, 13.0],
        [-1.5, -1.0],
        [7.0, 8.0],
        [-1.0, within],
        [5.0 - within, 7.0],
    ] {
        assert_eq!(
            shown(hidden),
            [Some(middle_cell()), Some(middle_cell())],
            "{hidden:?}"
        );
    }
}

/// The ends of the strip next to the reach, at -1 and 7, are not read.
#[test]
fn unread_faces_on_both_sides_of_the_reach_refuse_its_region() {
    let states = |outer, rest: &[Block], hidden: [i64; 2]| {
        part_of_the_middle(outer, rest).map(|mut topology| {
            topology
                .surface_planes
                .retain(|plane| !hidden.contains(&(plane.surface - 300)));
            for (entity, height) in hidden.into_iter().zip([-1.0, 7.0]) {
                topology.face_envelopes.push(AsmHistoricalEnvelope {
                    entity,
                    boundary: Vec::new(),
                    low: Point3::new(1.8, 0.0, height),
                    high: Point3::new(2.0, 1.0, height),
                });
            }
            topology
        })
    };
    let mut solid = open_strip();
    solid.push(block(16, [1.8, 2.0], -1.0, 7.0));
    let cut = states(5.0, &solid, [16_000, 16_001]);
    assert_eq!(picked_from(cut, DesignExtrudeOperation::Cut), None);
    let open = [
        block(14, [1.8, 2.0], -2.0, -1.0),
        block(15, [1.8, 2.0], 7.0, 12.0),
    ];
    let [full, open] = states(2.0, &open, [14_001, 15_000]);
    assert_eq!(
        picked_from([open, full], DesignExtrudeOperation::Join),
        None
    );
}

const LOOSE_EDGE: i64 = 16_504;

/// The step takes a part of the middle cell. The top of a slab over the last
/// cell from x `low` on is a plane. One edge of it has a sampled point off its
/// chord, and an axis that this point contradicts, or no axis.
fn beside_a_loose_edge(low: f64, heights: [f64; 2], has_axis: bool) -> [AsmHistoricalTopology; 2] {
    let [bottom, top] = heights;
    let mut rest = open_strip();
    rest.push(block(16, [low, 3.0], bottom, top));
    let interior = Point3::new(0.5 * (low + 3.0), 0.1, top);
    part_of_the_middle(5.0, &rest).map(|mut topology| {
        topology
            .edge_samples
            .push(edge_sample(LOOSE_EDGE, interior, None));
        topology
            .curve_axes
            .retain(|axis| has_axis || axis.curve != LOOSE_EDGE + 100);
        topology
    })
}

/// Without a stored box the edge can lie anywhere, so the slab can too.
#[test]
fn a_plane_with_an_unread_edge_hides_only_its_own_height() {
    for (heights, expected) in [
        ([12.2, 12.5], Some(middle_cell())),
        ([2.2, 2.5], None),
        ([-3.0, -2.5], Some(middle_cell())),
    ] {
        for low in [2.0, 2.6] {
            for has_axis in [true, false] {
                let states = beside_a_loose_edge(low, heights, has_axis);
                assert_eq!(
                    picked_from(states, DesignExtrudeOperation::Cut),
                    expected,
                    "{heights:?} from {low}, axis {has_axis}"
                );
            }
        }
    }
}

#[test]
fn the_box_of_an_edge_read_from_samples_bounds_where_its_plane_can_lie() {
    for (reach, expected) in [(2.0, Some(middle_cell())), (1.9, None)] {
        let states = beside_a_loose_edge(2.0, [2.2, 2.5], false).map(|mut topology| {
            topology.edge_envelopes.push(AsmHistoricalEnvelope {
                entity: LOOSE_EDGE,
                boundary: Vec::new(),
                low: Point3::new(reach, 0.0, 2.5),
                high: Point3::new(3.0, 0.6, 2.5),
            });
            topology
        });
        assert_eq!(
            picked_from(states, DesignExtrudeOperation::Cut),
            expected,
            "edge from {reach}"
        );
    }
}

/// A face under or above the reach has a short edge across the strip that is
/// read from samples and has no box, so the face can end before the point.
#[test]
fn nearest_faces_with_loose_edges_refuse_a_part_without_work_for_the_step() {
    let near = |v, height| Point3::new(1.9, v, height);
    let under = [(14_504, near(0.01, -2.0)), (14_506, near(0.99, -2.0))];
    let above = [(15_501, near(0.99, 12.0)), (15_503, near(0.01, 12.0))];
    let shown = |edges: &[(i64, Point3)]| {
        let states = part_of_the_middle(5.0, &open_strip()).map(|mut topology| {
            for (edge, interior) in edges {
                topology.curve_axes.retain(|axis| axis.curve != edge + 100);
                topology
                    .edge_samples
                    .push(edge_sample(*edge, *interior, None));
            }
            topology
        });
        picked_from(states, DesignExtrudeOperation::Cut)
    };
    for low in under {
        assert_eq!(shown(&[low]), Some(middle_cell()), "{low:?}");
        for high in above {
            assert_eq!(shown(&[high]), Some(middle_cell()), "{high:?}");
            assert_eq!(shown(&[low, high]), None, "{low:?} {high:?}");
        }
    }
}

#[test]
fn an_unread_face_without_a_box_refuses_a_part_without_work_for_the_step() {
    let states = part_of_the_middle(5.0, &open_strip()).map(|mut topology| {
        topology.face_envelopes.retain(|_| false);
        topology
    });
    assert_eq!(picked_from(states, DesignExtrudeOperation::Cut), None);
}

fn without_senses(
    mut topology: AsmHistoricalTopology,
    faces: std::ops::RangeInclusive<i64>,
) -> AsmHistoricalTopology {
    topology
        .face_senses
        .retain(|row| !faces.contains(&row.face));
    topology
}

fn turned(mut topology: AsmHistoricalTopology, face: i64) -> AsmHistoricalTopology {
    for row in &mut topology.face_senses {
        row.forward ^= row.face == face;
    }
    topology
}

/// The first cell holds air for a Join and material for a Cut, all over the
/// reach of the step from -1 to 2. The unread face shows no more than its box.
#[test]
fn a_face_that_is_clear_of_the_reach_on_one_side_hides_no_region_that_is_not_picked() {
    let states = |first: &[Block], heights: [f64; 2]| {
        let open = [first, &[block(13, [2.0, 3.0], -1.0, 1.0)]].concat();
        let mut full = open.clone();
        full.push(block(14, [1.0, 2.0], -1.0, 2.0));
        [full, open].map(|blocks| {
            let mut topology = unread(&blocks, UNREAD);
            let [low, high] = over_all(heights);
            topology.face_envelopes.push(AsmHistoricalEnvelope {
                entity: UNREAD,
                boundary: Vec::new(),
                low,
                high,
            });
            topology
        })
    };
    for (heights, shown) in [([-9.0, -3.0], Some(middle_cell())), ([-9.0, 0.0], None)] {
        let [full, open] = states(&[], heights);
        assert_eq!(
            picked_from([open, full], DesignExtrudeOperation::Join),
            shown
        );
    }
    let around = [block(11, [0.0, 1.0], -4.0, 4.0)];
    for (heights, shown) in [([-9.0, -5.0], Some(middle_cell())), ([-9.0, 9.0], None)] {
        let states = states(&around, heights);
        assert_eq!(picked_from(states, DesignExtrudeOperation::Cut), shown);
    }
}

/// The step takes the middle cell. The first cell holds material up to x 0.2,
/// and `rest` in both states.
fn beside_part_of_the_first(rest: &[Block]) -> [AsmHistoricalTopology; 2] {
    let mut open = vec![
        block(11, [0.0, 0.2], -1.0, 2.0),
        block(13, [2.0, 3.0], -1.0, 2.0),
    ];
    open.extend(rest);
    let mut full = open.clone();
    full.insert(1, block(12, [1.0, 2.0], -1.0, 2.0));
    [unread(&full, UNREAD), unread(&open, UNREAD)]
}

#[test]
fn material_over_a_part_of_a_region_shows_that_it_is_not_picked() {
    for rest in [vec![], vec![block(14, [0.2, 1.0], -4.0, -3.0)]] {
        assert_eq!(
            picked_from(beside_part_of_the_first(&rest), DesignExtrudeOperation::Cut),
            Some(middle_cell())
        );
    }
}

#[test]
fn a_change_without_a_direction_shows_no_region() {
    let [full, open] = beside_part_of_the_first(&[]);
    let loose = block(14, [0.4, 0.6], 0.0, 1.0);
    let mut blocks = vec![
        block(11, [0.0, 0.2], -1.0, 2.0),
        block(12, [1.0, 2.0], -1.0, 2.0),
        block(13, [2.0, 3.0], -1.0, 2.0),
    ];
    assert_eq!(
        picked_from([full, open.clone()], DesignExtrudeOperation::Cut),
        Some(middle_cell())
    );
    blocks.push(loose);
    let full = unread(&blocks, UNREAD);
    for full in [
        without_senses(full.clone(), 14_000..=14_999),
        turned(full, 14_000),
    ] {
        assert_eq!(
            picked_from([full, open.clone()], DesignExtrudeOperation::Cut),
            None
        );
    }
}

/// The box of the unread face over all cells, from `heights[0]` to `heights[1]`.
fn over_all(heights: [f64; 2]) -> [Point3; 2] {
    [
        Point3::new(-1.0, -1.0, heights[0]),
        Point3::new(4.0, 2.0, heights[1]),
    ]
}

/// The bodies with and without the blocks `step`. The outer cells hold material
/// from -1 to `outer`, and `rest` stands in both states. The outer wall of the
/// last cell is not read and has the box `hidden`.
fn step_beside(
    step: &[Block],
    rest: &[Block],
    outer: f64,
    [low, high]: [Point3; 2],
) -> [AsmHistoricalTopology; 2] {
    let mut open = vec![
        block(11, [0.0, 1.0], -1.0, outer),
        block(13, [2.0, 3.0], -1.0, outer),
    ];
    open.extend(rest);
    let mut full = [open.as_slice(), step].concat();
    full.sort_by_key(|block| block.slot);
    [full, open].map(|blocks| {
        let mut topology = unread(&blocks, UNREAD);
        topology.face_envelopes.push(AsmHistoricalEnvelope {
            entity: UNREAD,
            boundary: Vec::new(),
            low,
            high,
        });
        topology
    })
}

/// The step takes or adds the middle cell but for the strip between `strip[0]`
/// and `strip[1]`, over which no edge of the cell has its middle.
fn around_a_strip(strip: [f64; 2]) -> [Block; 2] {
    [
        block(12, [1.0, strip[0]], 0.0, 5.0),
        block(16, [strip[1], 2.0], 0.0, 5.0),
    ]
}

#[test]
fn a_strip_that_the_step_leaves_inside_a_region_refuses_it() {
    let x = [1.2, 1.3];
    for depth in [1.0, 5.0] {
        let long = |slot, bottom, top| Block {
            y: [0.0, depth],
            ..block(slot, x, bottom, top)
        };
        let solid = vec![long(14, -2.0, 12.0)];
        let open = vec![long(14, -4.0, -2.0), long(15, 12.0, 14.0)];
        let shown = |rest: &[Block]| {
            let cut = step_beside(&around_a_strip(x), rest, 5.0, over_all(OFF));
            let [full, air] = step_beside(&around_a_strip(x), rest, 2.0, over_all(OFF));
            [
                picked_from(cut, DesignExtrudeOperation::Cut),
                picked_from([air, full], DesignExtrudeOperation::Join),
            ]
        };
        assert_eq!(shown(&solid), [None, Some(middle_cell())], "{depth}");
        assert_eq!(shown(&open), [Some(middle_cell()), None], "{depth}");
    }
}

#[test]
fn an_unread_face_inside_a_region_refuses_it_in_the_reach() {
    let x = [1.2, 1.4];
    let cell = [1.0, 2.0];
    let rest = [block(14, cell, -4.0, -2.0), block(15, cell, 12.0, 14.0)];
    for (heights, expected) in [([2.4, 2.6], None), ([13.0, 14.0], Some(middle_cell()))] {
        let hidden = [
            Point3::new(x[0], 0.0, heights[0]),
            Point3::new(x[1], 1.0, heights[1]),
        ];
        let states = step_beside(&around_a_strip(x), &rest, 5.0, hidden);
        assert_eq!(
            picked_from(states, DesignExtrudeOperation::Cut),
            expected,
            "{heights:?}"
        );
    }
}

#[test]
fn a_change_in_a_narrow_part_off_the_picked_region_shows_no_region() {
    for (x, expected) in [
        ([0.2, 0.3], None),
        ([3.2, 3.3], None),
        ([1.2, 1.3], Some(middle_cell())),
    ] {
        let step = [block(12, [1.0, 2.0], 0.0, 5.0), block(16, x, 5.0, 6.0)];
        let states = step_beside(&step, &[], 5.0, over_all(OFF));
        assert_eq!(
            picked_from(states, DesignExtrudeOperation::Cut),
            expected,
            "{x:?}"
        );
    }
}

fn cut_by(drafted: bool) -> ExtrudeTravel {
    let end = TravelEnd::Distance {
        length: 5.0,
        drafted,
    };
    travel(DesignExtrudeOperation::Cut, TravelSides::One(end))
}

fn cut_between(
    states: [AsmHistoricalTopology; 2],
    travel: &ExtrudeTravel,
) -> Option<Vec<BTreeSet<String>>> {
    picked_between(states.map(|topology| (topology, Vec::new())), travel)
}

const PART: [f64; 2] = [1.8, 2.0];

/// The step takes the middle cell from 0 to 5, but over [`PART`] only the
/// heights `taken`.
fn less_over_a_part(
    taken: &[[f64; 2]],
    rest: &[Block],
    hidden: [f64; 2],
) -> [AsmHistoricalTopology; 2] {
    let mut step = vec![block(12, [1.0, PART[0]], 0.0, 5.0)];
    step.extend(
        (16..)
            .zip(taken)
            .map(|(slot, [low, high])| block(slot, PART, *low, *high)),
    );
    step_beside(&step, rest, 5.0, over_all(hidden))
}

#[test]
fn an_unread_face_beside_the_changed_heights_refuses_its_region() {
    let through = travel(
        DesignExtrudeOperation::Cut,
        TravelSides::One(TravelEnd::ThroughAll),
    );
    let bar = [2.4, 2.6];
    let low = [[0.0, 0.5]];
    let both = [[0.0, 2.0], [3.0, 5.0]];
    let shown = Some(middle_cell());
    for (taken, hidden, travel, expected) in [
        (&low[..], bar, &through, None),
        (&low[..], bar, &cut_by(false), None),
        (&low[..], bar, &cut_by(true), shown.clone()),
        (&low[..], OFF, &through, shown.clone()),
        (&both[..], bar, &cut_by(true), None),
        (&both[..], OFF, &cut_by(true), shown),
    ] {
        let states = less_over_a_part(taken, &[], hidden);
        assert_eq!(
            cut_between(states, travel),
            expected,
            "{taken:?} {hidden:?} {travel:?}"
        );
    }
}

#[test]
fn material_under_the_changed_heights_refuses_the_region_of_a_level_step() {
    let states = || less_over_a_part(&[[4.0, 5.0]], &[block(14, PART, 0.0, 4.0)], OFF);
    assert_eq!(cut_between(states(), &cut_by(false)), None);
    assert_eq!(cut_between(states(), &cut_by(true)), Some(middle_cell()));
}

#[test]
fn a_slanted_wall_over_a_part_keeps_the_region_of_a_cut() {
    for (tops, expected) in [([1.0, 4.0], Some(middle_cell())), ([4.0, 4.0], None)] {
        let [full, _] = less_over_a_part(&[[0.0, 5.0]], &[], OFF);
        let wall = Block {
            tops,
            ..block(14, PART, 0.0, 5.0)
        };
        let [_, open] = less_over_a_part(&[], &[wall], OFF);
        assert_eq!(
            picked_from([full, open], DesignExtrudeOperation::Cut),
            expected,
            "{tops:?}"
        );
    }
}

/// The only material over the first cell ends in a face with an edge that is
/// read from samples. Without a box the edge can lie anywhere, so the face can
/// end before the points that are asked.
#[test]
fn a_face_with_a_loose_edge_does_not_show_that_a_region_is_not_picked() {
    const EDGE: i64 = 11_504;
    let blocks = [
        block(11, [0.0, 0.2], -4.0, 2.0),
        block(12, [1.0, 2.0], -1.0, 2.0),
        block(13, [2.0, 3.0], -1.0, 2.0),
    ];
    for (has_box, expected) in [(true, Some(middle_cell())), (false, None)] {
        let states = [&blocks[..], &[blocks[0], blocks[2]]].map(|blocks| {
            let mut topology = unread(blocks, UNREAD);
            topology.curve_axes.retain(|axis| axis.curve != EDGE + 100);
            let interior = Point3::new(0.1, 0.01, 2.0);
            topology
                .edge_samples
                .push(edge_sample(EDGE, interior, None));
            if has_box {
                topology.edge_envelopes.push(AsmHistoricalEnvelope {
                    entity: EDGE,
                    boundary: Vec::new(),
                    low: Point3::new(0.0, 0.0, 2.0),
                    high: Point3::new(0.2, 0.02, 2.0),
                });
            }
            topology
        });
        assert_eq!(
            picked_from(states, DesignExtrudeOperation::Cut),
            expected,
            "{has_box}"
        );
    }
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
        y: [0.0, 0.4],
        ..block(11, [1.0, 2.0], -1.0, 0.5)
    }]);
    let delta = AsmHistoricalTopologyDelta {
        faces: AsmHistoricalEntityDelta {
            inserted: after.faces.to_vec(),
            deleted: before.faces.to_vec(),
            updated: Vec::new(),
        },
        ..Default::default()
    };
    let frame = PlaneFrame::of_sketch(&sketch());
    let change = Change::of(&frame, [&before, &after], &delta, false, TOLERANCE).unwrap();
    let cut = DesignExtrudeOperation::Cut;
    let through = travel(cut, TravelSides::One(TravelEnd::ThroughAll));
    let work = ProfileGeometryWork::new();
    crate::test_support::with_decode_context(|ctx| {
        let resolution = ScopedExtrudeProfileResolution {
            entities: &entities,
            spatial_entities: &[],
            histories: &[],
            linear_tolerance: TOLERANCE,
            angular_tolerance: TOLERANCE,
            profile_work: &work,
            ctx,
        };
        let outlines = outlines(&sampled, resolution).unwrap().unwrap();
        let read = (sampled.as_slice(), outlines.as_slice());
        let shown = super::picked(&change, &through, read, resolution, None);
        shown.is_some_and(|(shown, ..)| {
            let regions = shown.iter().map(|picked| picked.region).collect::<Vec<_>>();
            super::holds_corners(&change, read, &regions, resolution)
        })
    })
}

/// A Cut of one cell beside a region between a line and a flat arc that holds no
/// point clear of both.
#[test]
fn a_region_too_thin_for_a_point_stays_without_work() {
    let mut entities = lines(&[
        ("bottom", (1.0, 0.0), (2.0, 0.0)),
        ("right", (2.0, 0.0), (2.0, 1.0)),
        ("top", (2.0, 1.0), (1.0, 1.0)),
        ("left", (1.0, 1.0), (1.0, 0.0)),
        ("chord", (5.0, 1.0), (5.0, 0.0)),
    ]);
    let radius = 62_500.0_f64;
    let half = (0.5 / radius).asin();
    let arc = SketchEntityId::mint("synthetic:test:curve#arc").unwrap();
    entities.push(SketchEntity::new(
        arc.clone(),
        sketch().id,
        SketchGeometry::arc(
            Point2::new(5.0 - radius * half.cos(), 0.5),
            Length::new(radius).unwrap(),
            Angle::new(-half).unwrap(),
            Angle::new(half).unwrap(),
        )
        .unwrap(),
    ));
    let region = |curves: &[SketchEntity], polyline: Vec<Point2>| AtomicSketchRegion {
        boundary: curves
            .iter()
            .map(|entity| SketchProfileBoundaryUse {
                entity: entity.id().clone(),
                parameter_range: DirectedParameterRange::new(
                    sketch_geometry_parameter_range(&entity.geometry).unwrap(),
                )
                .unwrap(),
                reversed: false,
            })
            .collect(),
        polyline,
        holes: Some(Vec::new()),
        island_absence_assumed: false,
    };
    let points = |points: &[(f64, f64)]| -> Vec<Point2> {
        points.iter().map(|(u, v)| Point2::new(*u, *v)).collect()
    };
    let cell = points(&[(1.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0, 1.0)]);
    let thin = points(&[(5.0, 0.0), (5.000_002, 0.5), (5.0, 1.0)]);
    let regions = [region(&entities[..4], cell), region(&entities[4..], thin)];
    let sampled: Vec<Sampled<'_>> = regions
        .iter()
        .zip([Some(Point2::new(1.5, 0.5)), None])
        .map(|(region, point)| Sampled {
            region,
            point,
            nested: Vec::new(),
        })
        .collect();
    let before = body(&[block(10, [1.0, 2.0], -1.0, 2.0)]);
    let after = body(&[]);
    let delta = AsmHistoricalTopologyDelta {
        faces: AsmHistoricalEntityDelta {
            inserted: Vec::new(),
            deleted: before.faces.to_vec(),
            updated: Vec::new(),
        },
        ..Default::default()
    };
    let frame = PlaneFrame::of_sketch(&sketch());
    let change = Change::of(&frame, [&before, &after], &delta, false, TOLERANCE).unwrap();
    let cut = DesignExtrudeOperation::Cut;
    let through = travel(cut, TravelSides::One(TravelEnd::ThroughAll));
    let named = entities[..4]
        .iter()
        .map(|entity| (entity.id().clone(), entity.geometry.segment().unwrap()))
        .collect();
    let names = RingNames::new(named, [arc].into_iter().collect());
    let work = ProfileGeometryWork::new();
    let shown = crate::test_support::with_decode_context(|ctx| {
        let resolution = ScopedExtrudeProfileResolution {
            entities: &entities,
            spatial_entities: &[],
            histories: &[],
            linear_tolerance: TOLERANCE,
            angular_tolerance: TOLERANCE,
            profile_work: &work,
            ctx,
        };
        let outlines = outlines(&sampled, resolution).unwrap().unwrap();
        let read = (sampled.as_slice(), outlines.as_slice());
        let (shown, idle, _) = super::picked(&change, &through, read, resolution, Some(&names))?;
        Some((shown.first()?.region, shown.len(), idle))
    });
    assert_eq!(shown, Some((0, 1, vec![1])));
}

#[test]
fn a_shared_edge_leaves_the_outline_only_when_its_uses_run_in_opposite_directions() {
    assert!(picks_beside_a_wall_on_the_shared_edge(false));
    assert!(!picks_beside_a_wall_on_the_shared_edge(true));
}
