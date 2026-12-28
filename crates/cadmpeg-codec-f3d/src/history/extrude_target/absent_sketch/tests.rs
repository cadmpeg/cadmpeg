// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::test_support::extrusion::{distance, extrusion, prologue, travel};
use crate::test_support::history::{cut_history, history_scope};
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCurveAxis, AsmHistoricalEdge,
    AsmHistoricalFaceSense, AsmHistoricalOptionalCarrierBinding, AsmHistoricalPlane,
    AsmHistoricalPoint, AsmHistoricalRelation,
};
use cadmpeg_f3d_native::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudeStart};
use cadmpeg_f3d_native::records::feature::scope::{DesignExtrudeScope, DesignFeatureKind};
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignProfileCurveEntry, DesignProfileCurveLoop,
};
use cadmpeg_ir::scalar::PositiveLength;
use DesignExtrudeOperation::{Cut, Join, NewBody};

const STREAM: &str = "f3d:Design/BulkStream.dat";
const ASSET: &str = "e72ed0d8-58b4-4b8e-800d-5eaeea9c0c4b";

type Corner = [i32; 3];

/// A planar face: its slot, its outward axis, the sign on it, and its loops.
type Face = (i64, usize, bool, Vec<Vec<Corner>>);

fn vertex([x, y, z]: Corner) -> i64 {
    1_000_000 + i64::from(x) * 10_000 + i64::from(y) * 100 + i64::from(z)
}

fn point([x, y, z]: Corner) -> Point3 {
    Point3::new(f64::from(x), f64::from(y), f64::from(z))
}

fn unit(axis: usize) -> Vector3 {
    let mut parts = [0.0; 3];
    parts[axis] = 1.0;
    Vector3::new(parts[0], parts[1], parts[2])
}

fn binding(entity: i64, carrier: i64) -> AsmHistoricalCarrierBinding {
    AsmHistoricalCarrierBinding { entity, carrier }
}

fn solid(faces: &[Face]) -> AsmHistoricalTopology {
    const POINTS: i64 = 10_000_000;
    const COEDGES: i64 = 100_000_000;
    const LOOPS: i64 = 200_000_000;
    const SURFACES: i64 = 300_000_000;
    const EDGES: i64 = 1_000_000_000_000_000;
    const EDGE_STEP: i64 = 10_000_000;
    let mut topology = AsmHistoricalTopology::default();
    let mut corners = std::collections::BTreeSet::new();
    let mut edges = std::collections::BTreeSet::new();
    for (face, axis, forward, loops) in faces {
        topology.faces.push(*face);
        topology.surfaces.push(SURFACES + face);
        topology.face_surfaces.push(binding(*face, SURFACES + face));
        topology.surface_planes.push(AsmHistoricalPlane {
            surface: SURFACES + face,
            origin: point(loops[0][0]),
            normal: unit(*axis),
        });
        topology.face_senses.push(AsmHistoricalFaceSense {
            face: *face,
            forward: *forward,
        });
        let mut slots = Vec::new();
        let mut coedge = COEDGES + face * 1_000;
        for ring in loops {
            let slot = LOOPS + coedge;
            slots.push(slot);
            topology.loops.push(slot);
            let mut members = Vec::new();
            for (from, to) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                corners.insert(*from);
                let (low, high) = (*from.min(to), *from.max(to));
                edges.insert((low, high));
                coedge += 1;
                members.push(coedge);
                topology.coedges.push(coedge);
                topology.coedge_topology.push(AsmHistoricalCoedge {
                    coedge,
                    owner_loop: slot,
                    edge: EDGES + vertex(low) * EDGE_STEP + vertex(high),
                    next: 0,
                    previous: 0,
                    radial_next: 0,
                });
            }
            topology.loop_coedges.push(AsmHistoricalRelation {
                owner_ref: slot,
                member_refs: members,
            });
        }
        topology.face_loops.push(AsmHistoricalRelation {
            owner_ref: *face,
            member_refs: slots,
        });
    }
    for corner in corners {
        let slot = vertex(corner);
        topology.vertices.push(slot);
        topology.points.push(POINTS + slot);
        topology.vertex_points.push(binding(slot, POINTS + slot));
        topology.point_positions.push(AsmHistoricalPoint {
            point: POINTS + slot,
            position: point(corner),
        });
    }
    for (low, high) in edges {
        let slot = EDGES + vertex(low) * EDGE_STEP + vertex(high);
        let curve = EDGES + slot;
        topology.edges.push(slot);
        topology.curves.push(curve);
        topology.edge_vertices.push(AsmHistoricalEdge {
            edge: slot,
            start_vertex: vertex(low),
            end_vertex: vertex(high),
        });
        topology
            .edge_curves
            .push(AsmHistoricalOptionalCarrierBinding {
                entity: slot,
                carrier: Some(curve),
            });
        topology.curve_axes.push(AsmHistoricalCurveAxis {
            curve,
            origin: point(low),
            direction: point(high).vector_from(point(low)),
        });
    }
    topology.faces.sort_unstable();
    topology.loops.sort_unstable();
    topology.surfaces.sort_unstable();
    topology.coedges.sort_unstable();
    topology.face_senses.sort_by_key(|row| row.face);
    topology.face_surfaces.sort_by_key(|row| row.entity);
    topology.surface_planes.sort_by_key(|row| row.surface);
    topology.face_loops.sort_by_key(|row| row.owner_ref);
    topology.loop_coedges.sort_by_key(|row| row.owner_ref);
    topology.coedge_topology.sort_by_key(|row| row.coedge);
    topology
}

/// The rectangle `x` by `y` at the height `z`.
fn flat([x0, x1]: [i32; 2], [y0, y1]: [i32; 2], z: i32) -> Vec<Corner> {
    vec![[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]]
}

/// The four walls of a rectangle from one height to another, with slots from
/// `slot` on.
fn walls(slot: i64, x: [i32; 2], y: [i32; 2], [low, high]: [i32; 2], outward: bool) -> Vec<Face> {
    let ring = flat(x, y, low);
    (0..4_usize)
        .zip(slot..)
        .map(|(at, slot)| {
            let ([ax, ay, _], [bx, by, _]) = (ring[at], ring[(at + 1) % 4]);
            let wall = vec![[ax, ay, low], [bx, by, low], [bx, by, high], [ax, ay, high]];
            let high_side = at == 1 || at == 2;
            (slot, 1 - at % 2, high_side == outward, vec![wall])
        })
        .collect()
}

fn block(slot: i64, x: [i32; 2], y: [i32; 2], z: [i32; 2]) -> Vec<Face> {
    let mut faces = walls(slot, x, y, z, true);
    faces.push((slot + 4, 2, false, vec![flat(x, y, z[0])]));
    faces.push((slot + 5, 2, true, vec![flat(x, y, z[1])]));
    faces
}

fn rings(sizes: &[u64]) -> Vec<DesignProfileRegionGroup> {
    let region = sizes
        .iter()
        .enumerate()
        .map(|(at, size)| DesignProfileCurveLoop {
            entries: (0..*size)
                .map(|entry| DesignProfileCurveEntry {
                    primary_id: 40 + entry,
                    ..DesignProfileCurveEntry::default()
                })
                .collect(),
            outer: at == 0,
        })
        .collect();
    vec![DesignProfileRegionGroup {
        region,
        further: Vec::new(),
    }]
}

struct Case {
    record: u32,
    operation: DesignExtrudeOperation,
    length: f64,
    groups: Vec<DesignProfileRegionGroup>,
    is_foreign: bool,
}

impl Case {
    fn new(operation: DesignExtrudeOperation, length: f64, loops: &[u64]) -> Self {
        Self {
            record: 10,
            operation,
            length,
            groups: rings(loops),
            is_foreign: false,
        }
    }

    fn scope(&self) -> DesignParameterScope {
        let mut scope = history_scope(
            &format!("{STREAM}:design-parameter-scope#{}", self.record),
            DesignFeatureKind::Extrude,
            self.record,
            Some(2),
            Some(1),
        );
        let DesignScopePayloadMut::Extrude(payload) = scope.payload_mut() else {
            panic!("an Extrude scope")
        };
        *payload = Some(DesignExtrudeScope {
            extrude_prologue: Some(prologue(
                DesignExtrudeExtent::OneSidedDistance,
                DesignExtrudeStart::ProfilePlane,
            )),
            ..DesignExtrudeScope::default()
        });
        scope
    }

    fn selection(&self, scope: &DesignParameterScope) -> SketchlessProfile {
        SketchlessProfile {
            scope_id: scope.id.clone(),
            asset_guid: ASSET.to_owned(),
            is_foreign: self.is_foreign,
            owner_text: "77".to_owned(),
            normal: Vector3::new(0.0, 0.0, 1.0),
            groups: self.groups.clone(),
        }
    }
}

fn read_all(cases: &[Case], before: &[Face], after: &[Face]) -> Vec<CapProfile> {
    let history = cut_history(solid(before), solid(after));
    let scopes = cases.iter().map(Case::scope).collect::<Vec<_>>();
    let extrusions = cases
        .iter()
        .zip(&scopes)
        .map(|(case, scope)| {
            extrusion(
                scope,
                ProfileRef::Planar(PlanarProfileRef::Native("group".to_owned())),
                travel(case.operation, TravelSides::One(distance(case.length))),
            )
        })
        .collect::<Vec<_>>();
    let selections = cases
        .iter()
        .zip(&scopes)
        .map(|(case, scope)| case.selection(scope))
        .collect::<Vec<_>>();
    read(
        &extrusions,
        &selections,
        &Inputs {
            histories: &[history],
            scope_histories: &HashMap::new(),
            linear_tolerance: 1.0e-6,
            angular_tolerance: 1.0e-9,
        },
    )
}

fn one(case: Case, before: &[Face], after: &[Face]) -> Option<CapProfile> {
    read_all(&[case], before, after).pop()
}

/// The corners of one loop in sketch coordinates.
type Ring = Vec<(f64, f64)>;

/// The height of the profile plane, and for each region the corners of its
/// loops in sketch coordinates.
fn corners(read: &CapProfile) -> (f64, Vec<Vec<Ring>>) {
    let profile = &read.profile;
    let v_axis = profile.normal.cross(profile.u_axis);
    let regions = profile
        .regions
        .iter()
        .map(|region| {
            region
                .loops()
                .map(|ring| {
                    let mut places = ring
                        .iter()
                        .map(|curve| {
                            let PlanarCurve::Line { start, .. } = &curve.curve else {
                                panic!("a line")
                            };
                            let place = profile
                                .origin
                                .translated(profile.u_axis, start.get().u)
                                .translated(v_axis, start.get().v);
                            (place.x.round() + 0.0, place.y.round() + 0.0)
                        })
                        .collect::<Vec<_>>();
                    places.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
                    places
                })
                .collect()
        })
        .collect();
    (profile.origin.z, regions)
}

fn rectangle([x0, x1]: [f64; 2], [y0, y1]: [f64; 2]) -> Vec<(f64, f64)> {
    vec![(x0, y0), (x0, y1), (x1, y0), (x1, y1)]
}

#[test]
fn a_new_body_shows_its_profile_at_both_ends() {
    let body = block(10, [1, 5], [2, 4], [3, 9]);
    let read = one(Case::new(NewBody, 6.0, &[4]), &[], &body).unwrap();
    assert_eq!(
        corners(&read),
        (3.0, vec![vec![rectangle([1.0, 5.0], [2.0, 4.0])]])
    );
    assert!(matches!(read.source, Source::EndFaces { met: false }));
    let down = one(Case::new(NewBody, -6.0, &[4]), &[], &body).unwrap();
    assert!((down.profile.origin.z - 9.0).abs() < 1e-9);
    assert!(one(Case::new(NewBody, 5.0, &[4]), &[], &body).is_none());
}

#[test]
fn the_stored_rings_give_the_number_of_regions_and_loops() {
    let body = block(10, [1, 5], [2, 4], [3, 9]);
    assert!(one(Case::new(NewBody, 6.0, &[4, 4]), &[], &body).is_none());
    let mut two = Case::new(NewBody, 6.0, &[4]);
    two.groups.extend(rings(&[4]));
    assert!(one(two, &[], &body).is_none());
}

#[test]
fn a_profile_names_the_foreign_asset_of_its_selection() {
    let body = block(10, [1, 5], [2, 4], [3, 9]);
    for is_foreign in [false, true] {
        let mut case = Case::new(NewBody, 6.0, &[4]);
        case.is_foreign = is_foreign;
        let read = one(case, &[], &body).unwrap();
        let losses = read.losses().collect::<Vec<_>>();
        let [loss] = &losses[..] else {
            panic!("one loss: {losses:?}")
        };
        assert_eq!(
            loss.code,
            F3dLossCode::FeatureExtrudeProfileCapAssumed.kind()
        );
        assert_eq!(loss.message.contains(ASSET), is_foreign, "{loss:?}");
    }
}

#[test]
fn a_profile_with_an_assumed_entry_kind_reports_it() {
    let body = block(10, [1, 5], [2, 4], [3, 9]);
    let kinds = |case: Case| {
        let read = one(case, &[], &body).unwrap();
        let losses = read.losses().map(|loss| loss.code).collect::<Vec<_>>();
        losses.contains(&F3dLossCode::FeatureProfileEntryKindAssumed.kind())
    };
    assert!(!kinds(Case::new(NewBody, 6.0, &[4])));
    let mut first = Case::new(NewBody, 6.0, &[4]);
    first.groups[0].region[0].entries[1].assumed_kind = Some(0);
    assert!(kinds(first));
    let mut further = Case::new(NewBody, 6.0, &[4]);
    let mut region = further.groups[0].region.clone();
    region[0].entries[0].assumed_kind = Some(0);
    further.groups[0].further.push(region);
    assert!(kinds(further));
}

/// A block with a square pocket from its top to the height `floor`.
fn pocketed(floor: i32) -> Vec<Face> {
    let mut faces = block(10, [0, 9], [0, 9], [0, 9]);
    faces[5] = (
        30,
        2,
        true,
        vec![flat([0, 9], [0, 9], 9), flat([2, 5], [2, 5], 9)],
    );
    faces.extend(walls(40, [2, 5], [2, 5], [floor, 9], false));
    faces.push((50, 2, true, vec![flat([2, 5], [2, 5], floor)]));
    faces
}

#[test]
fn the_floor_of_a_blind_cut_shows_its_profile() {
    let before = block(10, [0, 9], [0, 9], [0, 9]);
    let read = one(Case::new(Cut, -4.0, &[4]), &before, &pocketed(5)).unwrap();
    assert_eq!(
        corners(&read),
        (9.0, vec![vec![rectangle([2.0, 5.0], [2.0, 5.0])]])
    );
    assert!(one(Case::new(Join, -4.0, &[4]), &before, &pocketed(5)).is_none());
}

#[test]
fn a_join_that_runs_onto_the_body_shows_its_profile_at_its_start() {
    let before = block(10, [0, 9], [0, 9], [0, 5]);
    let mut after = before.clone();
    after[5] = (
        30,
        2,
        true,
        vec![flat([0, 9], [0, 9], 5), flat([2, 4], [2, 4], 5)],
    );
    after.extend(walls(40, [2, 4], [2, 4], [5, 8], true));
    after.push((50, 2, true, vec![flat([2, 4], [2, 4], 8)]));
    for (length, start) in [(-3.0, 8.0), (3.0, 5.0)] {
        let read = one(Case::new(Join, length, &[4]), &before, &after).unwrap();
        assert_eq!(
            corners(&read),
            (start, vec![vec![rectangle([2.0, 4.0], [2.0, 4.0])]])
        );
    }
}

#[test]
fn a_floor_that_is_open_at_a_side_shows_no_profile() {
    let before = block(10, [0, 9], [0, 9], [0, 9]);
    let mut after = vec![
        before[1].clone(),
        before[2].clone(),
        before[3].clone(),
        before[4].clone(),
    ];
    after.push((
        20,
        1,
        false,
        vec![vec![
            [0, 0, 0],
            [9, 0, 0],
            [9, 0, 9],
            [5, 0, 9],
            [5, 0, 5],
            [2, 0, 5],
            [2, 0, 9],
            [0, 0, 9],
        ]],
    ));
    after.push((
        21,
        2,
        true,
        vec![vec![
            [0, 0, 9],
            [2, 0, 9],
            [2, 3, 9],
            [5, 3, 9],
            [5, 0, 9],
            [9, 0, 9],
            [9, 9, 9],
            [0, 9, 9],
        ]],
    ));
    after.extend(walls(40, [2, 5], [0, 3], [5, 9], false).into_iter().skip(1));
    after.push((50, 2, true, vec![flat([2, 5], [0, 3], 5)]));
    assert!(one(Case::new(Cut, -4.0, &[4]), &before, &after).is_none());
}

#[test]
fn a_cavity_of_the_body_is_no_hole_of_the_profile() {
    let mut before = pocketed(1);
    before.retain(|face| face.0 != 50 && face.0 != 14);
    before.push((
        14,
        2,
        false,
        vec![flat([0, 9], [0, 9], 0), flat([2, 5], [2, 5], 0)],
    ));
    before.retain(|face| !(40..44).contains(&face.0));
    before.extend(walls(40, [2, 5], [2, 5], [0, 9], false));
    let mut after = before.clone();
    after.retain(|face| face.0 != 30 && !(40..44).contains(&face.0));
    after.extend(walls(60, [2, 5], [2, 5], [0, 6], false));
    after.push((
        31,
        2,
        true,
        vec![flat([0, 9], [0, 9], 9), flat([1, 7], [1, 7], 9)],
    ));
    after.extend(walls(70, [1, 7], [1, 7], [6, 9], false));
    after.push((
        80,
        2,
        true,
        vec![flat([1, 7], [1, 7], 6), flat([2, 5], [2, 5], 6)],
    ));
    let read = one(Case::new(Cut, -3.0, &[4]), &before, &after).unwrap();
    assert_eq!(
        corners(&read),
        (9.0, vec![vec![rectangle([1.0, 7.0], [1.0, 7.0])]])
    );
    assert!(one(Case::new(Cut, -3.0, &[4, 4]), &before, &after).is_none());
}

fn posts() -> Vec<Face> {
    let mut faces = block(10, [0, 2], [0, 2], [0, 3]);
    faces.extend(block(20, [4, 6], [0, 2], [0, 3]));
    faces
}

#[test]
fn the_growth_of_an_end_face_shows_the_profile_between_two_bodies() {
    let after = block(30, [0, 6], [0, 2], [0, 3]);
    let read = one(Case::new(Join, 3.0, &[4]), &posts(), &after).unwrap();
    assert_eq!(
        corners(&read),
        (0.0, vec![vec![rectangle([2.0, 4.0], [0.0, 2.0])]])
    );
    assert!(matches!(read.source, Source::EndFaces { met: true }));
    assert!(read.loss().message.contains("grows"));
    assert!(one(Case::new(Join, 3.0, &[5]), &posts(), &after).is_none());
}

#[test]
fn equal_rings_of_one_sketch_share_one_profile() {
    let before = block(10, [0, 9], [0, 9], [0, 9]);
    let after = pocketed(5);
    let cut = || Case::new(Cut, -4.0, &[4]);
    let taker = |length| Case {
        record: 11,
        ..Case::new(DesignExtrudeOperation::Intersect, length, &[4])
    };
    let read = read_all(&[cut(), taker(-4.0)], &before, &after);
    let [own, shared] = &read[..] else {
        panic!("two profiles")
    };
    assert_eq!(own.profile, shared.profile);
    assert!(matches!(&shared.source, Source::SameRings(twin) if *twin == own.feature));
    assert_eq!(read_all(&[cut(), taker(-2.0)], &before, &after).len(), 1);
    let mut other = taker(-4.0);
    other.groups[0].region[0].entries[2].entry_fields = [0, 1, 2];
    assert_eq!(read_all(&[cut(), other], &before, &after).len(), 1);
}

#[test]
fn a_profile_settles_the_loss_of_its_own_feature() {
    let body = block(10, [1, 5], [2, 4], [3, 9]);
    let read = one(Case::new(NewBody, 6.0, &[4]), &[], &body).unwrap();
    let absent = |feature: &str| {
        F3dLossCode::FeatureExtrudeProfileSketchAbsent
            .note(format!("Feature {feature}: the profile stays native."))
    };
    assert!(read.settles(&absent(read.feature.as_str())));
    assert!(!read.settles(&absent(&format!("{}1", read.feature))));
    assert!(!read.settles(&read.loss()));
}

#[test]
fn an_arc_is_recorded_counterclockwise() {
    let arc = |start_angle, end_angle| PlanarSegment::Arc {
        center: cadmpeg_ir::math::Point2::new(1.0, 2.0),
        radius: PositiveLength::try_from(3.0).unwrap(),
        start_angle,
        end_angle,
    };
    let clockwise = curve(&arc(0.5, -1.0)).unwrap();
    assert!(clockwise.reversed);
    let PlanarCurve::Arc { start, end, .. } = clockwise.curve else {
        panic!("an arc")
    };
    assert!((start.get() - (TAU - 1.0)).abs() < 1e-12);
    assert!((end.get() - (TAU + 0.5)).abs() < 1e-12);
    assert!(!curve(&arc(-1.0, 0.5)).unwrap().reversed);
    assert!(matches!(
        curve(&arc(0.7, 0.7 + TAU)).unwrap().curve,
        PlanarCurve::Circle { .. }
    ));
}
