// SPDX-License-Identifier: Apache-2.0
use crate::design::scope_histories::ScopeHistories;
use std::f64::consts::FRAC_1_SQRT_2;

use super::*;
use crate::design::extrude_travel::TravelStart;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::test_support::extrusion::{distance, extrusion, prologue, travel};
use crate::test_support::history::{delta_state, history, history_scope};
use cadmpeg_f3d_native::history_records::{
    AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCurveAxis,
    AsmHistoricalEdge, AsmHistoricalEnvelope, AsmHistoricalFaceSense,
    AsmHistoricalOptionalCarrierBinding, AsmHistoricalPlane, AsmHistoricalPoint,
    AsmHistoricalRelation,
};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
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

/// The first slot of the faces without known bounds.
const UNBOUNDED: i64 = 900;

/// The axis of a face that is tipped by an eighth turn about the x axis.
const TIPPED: usize = 3;

/// The axis of a face that leans by more than the angular tolerance and stays
/// level within the linear tolerance.
const LEANING: usize = 4;

fn unit(axis: usize) -> Vector3 {
    if axis == TIPPED {
        return Vector3::new(0.0, -FRAC_1_SQRT_2, FRAC_1_SQRT_2);
    }
    if axis == LEANING {
        return Vector3::new(0.0, -2.0e-7, 1.0).unit().unwrap();
    }
    let mut parts = [0.0; 3];
    parts[axis] = 1.0;
    Vector3::new(parts[0], parts[1], parts[2])
}

fn binding(entity: i64, carrier: i64) -> AsmHistoricalCarrierBinding {
    AsmHistoricalCarrierBinding { entity, carrier }
}

fn envelope(entity: i64, loops: &[Vec<Corner>]) -> AsmHistoricalEnvelope {
    let along = |axis: usize| loops.iter().flatten().map(move |corner| corner[axis]);
    let low = [0, 1, 2].map(|axis| along(axis).min().unwrap());
    let high = [0, 1, 2].map(|axis| along(axis).max().unwrap());
    AsmHistoricalEnvelope {
        entity,
        boundary: Vec::new(),
        low: point(low),
        high: point(high),
    }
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
        if *face < UNBOUNDED {
            topology.face_envelopes.push(envelope(*face, loops));
        }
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
    topology.face_envelopes.sort_by_key(|row| row.entity);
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
        ..DesignProfileRegionGroup::default()
    }]
}

/// The profile of `scope` in the plane of a face that it moves by `end`.
pub(crate) fn moved_to(scope: &DesignParameterScope, end: f64) -> CapProfile {
    let shown = Shown {
        frame: frame(Vector3::new(0.0, 0.0, 1.0), 0.0).unwrap(),
        regions: Vec::new(),
        met: false,
    };
    CapProfile {
        scope_id: scope.id.clone(),
        feature: crate::record_ids::neutral_feature_id(scope),
        profile: record(&shown).unwrap(),
        source: Source::Moved {
            is_turned: false,
            target: FiniteReal::new(end),
        },
        foreign_asset: None,
        assumed_kind: None,
        from_cache: false,
    }
}

struct Case {
    record: u32,
    operation: DesignExtrudeOperation,
    start: TravelStart,
    length: f64,
    /// Another end than an undrafted distance, along the normal or against it.
    through: Option<(TravelEnd, bool)>,
    groups: Vec<DesignProfileRegionGroup>,
    cached_faces: Option<usize>,
    is_foreign: bool,
    is_turned: bool,
    /// The state after the step, and the state before it.
    states: [i64; 2],
    /// The stored place of the component at the pick.
    place: Option<[[f64; 4]; 4]>,
}

impl Case {
    fn new(operation: DesignExtrudeOperation, length: f64, loops: &[u64]) -> Self {
        Self {
            record: 10,
            operation,
            start: TravelStart::ProfilePlane,
            length,
            through: None,
            groups: rings(loops),
            cached_faces: None,
            is_foreign: false,
            is_turned: false,
            states: [2, 1],
            place: None,
        }
    }

    fn through(end: TravelEnd, reversed: bool, loops: &[u64]) -> Self {
        Self {
            through: Some((end, reversed)),
            ..Self::new(Cut, 0.0, loops)
        }
    }

    fn travel(&self) -> crate::design::extrude_travel::ExtrudeTravel {
        let (end, reversed) = self
            .through
            .clone()
            .unwrap_or_else(|| (distance(self.length), false));
        crate::design::extrude_travel::ExtrudeTravel {
            reversed: Some(reversed),
            start: self.start.clone(),
            ..travel(self.operation, TravelSides::One(end))
        }
    }

    fn scope(&self) -> DesignParameterScope {
        let mut scope = history_scope(
            &format!("{STREAM}:design-parameter-scope#{}", self.record),
            DesignFeatureKind::Extrude,
            self.record,
            Some(self.states[0]),
            Some(self.states[1]),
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
            cached_faces: self.cached_faces,
            is_turned: self.is_turned,
        }
    }
}

/// The history of the steps between `states`, in order. A slot that several
/// states hold with other loops has one record for each form of its loops.
fn step_history(states: &[&[Face]]) -> AsmHistory {
    let state = |state_id: i64, faces: &[Face]| {
        let versions = faces
            .iter()
            .filter(|(slot, _, _, loops)| {
                states
                    .iter()
                    .flat_map(|other| other.iter())
                    .any(|(held, _, _, rings)| held == slot && rings != loops)
            })
            .map(|(slot, _, _, loops)| {
                let first = (1..)
                    .zip(states)
                    .find(|(_, held)| {
                        held.iter()
                            .any(|(other, _, _, rings)| other == slot && rings == loops)
                    })
                    .map_or(state_id, |(first, _)| first);
                AsmEntityVersion {
                    entity_ref: *slot,
                    record_ref: first * 1_000 + slot,
                }
            })
            .collect();
        (
            delta_state(
                format!("synthetic:test:state#{state_id}"),
                "synthetic:test:history",
                state_id,
            ),
            Some(solid(faces)),
            versions,
        )
    };
    let mut held = (1..)
        .zip(states)
        .map(|(id, &faces)| state(id, faces))
        .collect::<Vec<_>>();
    held.reverse();
    history("synthetic:test:history".into(), 0, None, false, held)
}

fn read_all(cases: &[Case], before: &[Face], after: &[Face]) -> Vec<CapProfile> {
    read_states(cases, &[before, after])
}

fn read_states(cases: &[Case], states: &[&[Face]]) -> Vec<CapProfile> {
    let history = step_history(states);
    let scopes = cases.iter().map(Case::scope).collect::<Vec<_>>();
    let extrusions = cases
        .iter()
        .zip(&scopes)
        .map(|(case, scope)| {
            let mut made = extrusion(
                scope,
                ProfileRef::Planar(PlanarProfileRef::Native("group".to_owned())),
                case.travel(),
            );
            made.profile_places = case.place.map(|rows| {
                let place = || DesignOccurrencePlace {
                    keys: Vec::new(),
                    placement: rows.try_into().unwrap(),
                };
                DesignProfilePlaces {
                    group_record_index: 5,
                    own: place(),
                    source: place(),
                }
            });
            made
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
            scope_histories: &ScopeHistories::default(),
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

/// A block with a pocket from its top to the height 5 that is open at a side.
fn notched() -> Vec<Face> {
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
    after
}

#[test]
fn an_open_floor_shows_the_profile_of_an_absent_sketch() {
    let before = block(10, [0, 9], [0, 9], [0, 9]);
    let read = one(Case::new(Cut, -4.0, &[4]), &before, &notched()).unwrap();
    assert_eq!(
        corners(&read),
        (9.0, vec![vec![rectangle([2.0, 5.0], [0.0, 3.0])]])
    );
    assert!(matches!(read.source, Source::Floors { is_turned: false }));
    assert!(one(Case::new(Cut, -4.0, &[4, 4]), &before, &notched()).is_none());
}

/// A hole of the floor at a post of the body is a hole of the profile. The post
/// stands on the top of the block before the Cut, and on the floor after it.
#[test]
fn a_floor_around_a_post_of_the_body_has_a_hole() {
    let post = ([3, 4], [1, 2]);
    let mut before = block(10, [0, 9], [0, 9], [0, 9]);
    before[5].3.push(flat(post.0, post.1, 9));
    before.extend(walls(60, post.0, post.1, [9, 12], true));
    before.push((64, 2, true, vec![flat(post.0, post.1, 12)]));
    let mut after = notched();
    after.last_mut().unwrap().3.push(flat(post.0, post.1, 5));
    after.extend(walls(60, post.0, post.1, [5, 12], true));
    after.push((64, 2, true, vec![flat(post.0, post.1, 12)]));
    let read = one(Case::new(Cut, -4.0, &[7, 4]), &before, &after).unwrap();
    let loops = vec![
        rectangle([2.0, 5.0], [0.0, 3.0]),
        rectangle([3.0, 4.0], [1.0, 2.0]),
    ];
    assert_eq!(corners(&read), (9.0, vec![loops]));
    assert!(one(Case::new(Cut, -4.0, &[7]), &before, &after).is_none());
}

/// The block with a pocket whose floor lies at `height` in the slot `floor`.
fn floored(floor: i64, height: i32) -> Vec<Face> {
    let mut faces = pocketed(height);
    faces.last_mut().unwrap().0 = floor;
    faces
}

#[test]
fn a_face_that_a_step_moves_as_a_whole_shows_the_profile() {
    let (low, high) = (floored(50, 5), floored(51, 7));
    let region = || vec![vec![rectangle([2.0, 5.0], [2.0, 5.0])]];
    for (operation, length, is_turned, before, after, plane) in [
        (Join, 2.0, false, &low, &high, 5.0),
        (Join, -2.0, true, &low, &high, 7.0),
        (Cut, 2.0, true, &high, &low, 5.0),
    ] {
        let case = |operation, length, loops: &[u64]| Case {
            is_turned,
            ..Case::new(operation, length, loops)
        };
        let read = one(case(operation, length, &[4]), before, after).unwrap();
        assert_eq!(corners(&read), (plane, region()), "{operation:?} {length}");
        let Source::Moved {
            is_turned: held,
            target: None,
        } = read.source
        else {
            panic!("a moved face: {operation:?} {length}")
        };
        assert_eq!(held, is_turned);
        assert_eq!(
            read.loss().code,
            F3dLossCode::FeatureExtrudeProfileCapAssumed.kind()
        );
        for refused in [
            case(operation, length * 2.0, &[4]),
            case(operation, length, &[4, 4]),
            case(NewBody, length, &[4]),
        ] {
            assert!(one(refused, before, after).is_none());
        }
        assert!(one(case(operation, length, &[4]), after, before)
            .is_none_or(|read| !matches!(read.source, Source::Moved { .. })));
    }
}

#[test]
fn an_extrude_to_a_target_starts_at_the_face_that_it_moves() {
    let (low, high) = (floored(50, 5), floored(51, 7));
    let target = || TravelEnd::Faces {
        group: "target".to_owned(),
        offset: None,
    };
    for (operation, reversed, before, after, plane) in [
        (Join, false, &low, &high, 5.0),
        (Cut, true, &high, &low, 7.0),
    ] {
        let case = |reversed, start| Case {
            operation,
            start,
            ..Case::through(target(), reversed, &[4])
        };
        let read = one(case(reversed, TravelStart::ProfilePlane), before, after).unwrap();
        assert!((read.profile.origin.z - plane).abs() < 1e-9);
        let end = if reversed { -2.0 } else { 2.0 };
        assert!((read.moved_end().unwrap().get() - end).abs() < 1e-9);
        let read = one(case(reversed, TravelStart::Offset(1.0)), before, after).unwrap();
        assert!((read.profile.origin.z - (plane - 1.0)).abs() < 1e-9);
        assert!((read.moved_end().unwrap().get() - (end + 1.0)).abs() < 1e-9);
        assert!(one(case(!reversed, TravelStart::ProfilePlane), before, after).is_none());
    }
}

/// A target can lean by less than the linear tolerance over the face.
#[test]
fn a_moved_face_can_end_at_a_target_that_leans_a_little() {
    let low = floored(50, 5);
    let target = TravelEnd::Faces {
        group: "target".to_owned(),
        offset: None,
    };
    for (axis, is_read) in [(2, true), (LEANING, true), (TIPPED, false)] {
        let mut high = floored(51, 7);
        high.last_mut().unwrap().1 = axis;
        let case = Case {
            operation: Join,
            ..Case::through(target.clone(), false, &[4])
        };
        let read = one(case, &low, &high);
        assert_eq!(read.is_some(), is_read, "{axis}");
        if let Some(read) = read {
            let region = rectangle([2.0, 5.0], [2.0, 5.0]);
            assert_eq!(corners(&read), (5.0, vec![vec![region]]));
        }
    }
}

/// Another change of the step, or another outline, is no moved face.
#[test]
fn a_face_with_another_outline_or_another_change_shows_no_profile() {
    let join = || Case::new(Join, 2.0, &[4]);
    let low = floored(50, 5);
    assert!(one(join(), &low, &floored(51, 7)).is_some());

    let mut narrow = floored(51, 7);
    narrow.last_mut().unwrap().3 = vec![flat([2, 4], [2, 5], 7)];
    assert!(one(join(), &low, &narrow).is_none());

    let mut more = floored(51, 7);
    more.extend(block(70, [20, 22], [0, 3], [6, 9]));
    assert!(one(join(), &low, &more).is_none());
}

/// A Cut of one lost face.
fn cached_cut(length: f64) -> Case {
    Case {
        groups: Vec::new(),
        cached_faces: Some(1),
        ..Case::new(Cut, length, &[])
    }
}

#[test]
fn an_open_floor_shows_the_profile_of_a_lost_face() {
    let before = block(10, [0, 9], [0, 9], [0, 9]);
    for (length, plane) in [(-4.0, 9.0), (-6.0, 11.0)] {
        let read = one(cached_cut(length), &before, &notched()).unwrap();
        assert_eq!(
            corners(&read),
            (plane, vec![vec![rectangle([2.0, 5.0], [0.0, 3.0])]])
        );
        let message = read.loss().message;
        assert!(message.contains("can reach farther"), "{message}");
        assert!(!message.contains("turn the component"), "{message}");
    }
    assert!(one(cached_cut(-3.0), &before, &notched()).is_none());
    assert!(one(cached_cut(4.0), &before, &notched()).is_none());
}

#[test]
fn an_open_floor_needs_every_change_of_the_step() {
    let before = block(10, [0, 9], [0, 9], [0, 9]);
    let mut with_post = before.clone();
    with_post.extend(block(70, [20, 22], [0, 3], [6, 8]));
    assert!(one(cached_cut(-4.0), &with_post, &notched()).is_none());

    let mut level = notched();
    level.extend(block(70, [20, 22], [0, 3], [6, 8]));
    assert!(one(cached_cut(-4.0), &with_post, &level).is_some());
}

#[test]
fn the_side_of_a_pocket_is_no_floor() {
    let before = block(10, [0, 9], [0, 9], [0, 9]);
    let mut after = before.clone();
    let mouth = vec![[2, 0, 3], [5, 0, 3], [5, 0, 6], [2, 0, 6]];
    let mut front = before[0].clone();
    front.0 = 20;
    front.3.push(mouth);
    after[0] = front;
    after.extend(walls(40, [2, 5], [0, 3], [3, 6], false).into_iter().skip(1));
    after.push((50, 2, true, vec![flat([2, 5], [0, 3], 3)]));
    after.push((51, 2, false, vec![flat([2, 5], [0, 3], 6)]));
    assert!(one(cached_cut(-3.0), &before, &after).is_none());
}

#[test]
fn a_floor_does_not_replace_a_stored_place_that_turns_the_normal() {
    let before = block(10, [0, 9], [0, 9], [0, 9]);
    let tipped = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let spun = [
        [0.0, -1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for (rows, holds) in [(tipped, false), (spun, true)] {
        let case = Case {
            place: Some(rows),
            ..cached_cut(-4.0)
        };
        assert_eq!(one(case, &before, &notched()).is_some(), holds);
    }
}

#[test]
fn the_floor_of_a_cut_gives_the_normal_of_a_turned_component() {
    let turned = |case: Case| Case {
        is_turned: true,
        ..case
    };
    let before = block(10, [0, 9], [0, 9], [0, 9]);
    for (after, region) in [
        (notched(), rectangle([2.0, 5.0], [0.0, 3.0])),
        (pocketed(5), rectangle([2.0, 5.0], [2.0, 5.0])),
    ] {
        let read = one(turned(cached_cut(-4.0)), &before, &after).unwrap();
        assert_eq!(corners(&read), (9.0, vec![vec![region]]));
        assert!(read.loss().message.contains("turn the component"));
        let stored = one(turned(Case::new(Cut, -4.0, &[4])), &before, &after).unwrap();
        assert_eq!(stored.profile, read.profile);
        assert!(matches!(stored.source, Source::Floors { is_turned: true }));
        assert_ne!(stored.loss().message, read.loss().message);
    }
    let body = block(10, [1, 5], [2, 4], [3, 9]);
    let made = Case {
        cached_faces: Some(1),
        ..turned(Case::new(NewBody, 6.0, &[]))
    };
    assert!(one(made, &[], &body).is_none());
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

/// A block with a square hole through it that is wider above the height `level`.
fn stepped(level: i32) -> Vec<Face> {
    let mut faces = block(10, [0, 9], [0, 9], [0, 9]);
    faces[4].3.push(flat([2, 5], [2, 5], 0));
    faces[5].3.push(flat([1, 7], [1, 7], 9));
    faces.extend(walls(60, [2, 5], [2, 5], [0, level], false));
    faces.extend(walls(70, [1, 7], [1, 7], [level, 9], false));
    let floor = vec![flat([1, 7], [1, 7], level), flat([2, 5], [2, 5], level)];
    faces.push((80 + i64::from(level), 2, true, floor));
    faces
}

#[test]
fn a_cut_that_starts_in_the_body_shows_its_profile_at_its_start() {
    let before = block(10, [0, 9], [0, 9], [0, 9]);
    for length in [4.0, 6.0] {
        for case in [Case::new(Cut, length, &[4]), cached_cut(length)] {
            let read = one(case, &before, &pocketed(5)).unwrap();
            assert_eq!(
                corners(&read),
                (5.0, vec![vec![rectangle([2.0, 5.0], [2.0, 5.0])]])
            );
            assert!(matches!(read.source, Source::EndFaces { met: false }));
        }
    }

    let mut bored = block(10, [0, 9], [0, 9], [0, 9]);
    bored[4].3.push(flat([2, 5], [2, 5], 0));
    bored[5].3.push(flat([2, 5], [2, 5], 9));
    bored.extend(walls(60, [2, 5], [2, 5], [0, 9], false));
    let read = one(cached_cut(8.0), &bored, &stepped(6)).unwrap();
    assert_eq!(
        corners(&read),
        (6.0, vec![vec![rectangle([1.0, 7.0], [1.0, 7.0])]])
    );
}

#[test]
fn the_start_of_a_cut_shows_no_profile_without_every_change_of_the_step() {
    let body = block(10, [0, 9], [0, 9], [0, 9]);
    for case in [Case::new(Cut, 3.0, &[4]), cached_cut(3.0)] {
        assert!(one(case, &body, &pocketed(5)).is_none());
    }

    // The second lost face lies below another body, which its Cut passes.
    let whole = block(90, [20, 29], [0, 9], [6, 9]);
    let mut holed = whole.clone();
    holed[4].3.push(flat([22, 25], [2, 5], 6));
    holed[5].3.push(flat([22, 25], [2, 5], 9));
    holed.extend(walls(100, [22, 25], [2, 5], [6, 9], false));
    let read = |other: &[Face]| {
        let two = Case {
            cached_faces: Some(2),
            ..cached_cut(4.0)
        };
        let before = [body.clone(), whole.clone()].concat();
        let after = [pocketed(5), other.to_vec()].concat();
        one(two, &before, &after).is_some()
    };
    assert!(read(&whole));
    assert!(!read(&holed));
}

/// A Join of one lost face.
fn cached_join(length: f64) -> Case {
    Case {
        groups: Vec::new(),
        cached_faces: Some(1),
        ..Case::new(Join, length, &[])
    }
}

#[test]
fn a_join_to_a_wall_of_the_body_shows_the_profile_of_a_lost_face() {
    let (before, after) = (stepped(3), stepped(6));
    for (length, plane) in [(3.0, 3.0), (5.0, 1.0)] {
        let read = one(cached_join(length), &before, &after).unwrap();
        assert_eq!(
            corners(&read),
            (
                plane,
                vec![vec![
                    rectangle([1.0, 7.0], [1.0, 7.0]),
                    rectangle([2.0, 5.0], [2.0, 5.0]),
                ]]
            )
        );
        assert!(matches!(read.source, Source::BoundedEnd));
        assert!(read.loss().message.contains("farther into the body"));
    }
    assert!(one(cached_join(2.0), &before, &after).is_none());
    for (case, plane) in [
        (cached_join(-3.0), 6.0),
        (Case::new(Join, 3.0, &[4, 4]), 3.0),
    ] {
        let read = one(case, &before, &after).unwrap();
        assert!((read.profile.origin.z - plane).abs() < 1e-9);
        assert!(matches!(read.source, Source::Moved { .. }));
    }
    let turned = Case {
        is_turned: true,
        ..cached_join(3.0)
    };
    assert!(one(turned, &before, &after).is_none());
}

#[test]
fn a_join_to_a_wall_needs_every_change_and_leaves_nothing_inside() {
    let apart = block(90, [20, 22], [0, 3], [4, 5]);
    let inside = block(90, [5, 6], [5, 6], [4, 5]);
    let with = |mut faces: Vec<Face>, more: &[Face]| {
        faces.extend_from_slice(more);
        faces
    };
    let read = |before: &[Face], after: &[Face]| one(cached_join(5.0), before, after).is_some();
    assert!(read(&with(stepped(3), &apart), &with(stepped(6), &apart)));
    assert!(!read(&with(stepped(3), &apart), &stepped(6)));
    assert!(!read(&stepped(3), &with(stepped(6), &apart)));
    assert!(!read(
        &with(stepped(3), &inside),
        &with(stepped(6), &inside)
    ));
}

/// A block with square holes from its top to its bottom.
fn pierced(holes: &[([i32; 2], [i32; 2])]) -> Vec<Face> {
    let mut faces = block(10, [0, 9], [0, 9], [0, 9]);
    for (&(x, y), slot) in holes.iter().zip((40..).step_by(10)) {
        faces[4].3.push(flat(x, y, 0));
        faces[5].3.push(flat(x, y, 9));
        faces.extend(walls(slot, x, y, [0, 9], false));
    }
    faces
}

#[test]
fn the_holes_of_a_cut_through_the_body_show_its_profile() {
    let before = block(10, [0, 9], [0, 9], [0, 9]);
    let holes = [([2, 5], [2, 5]), ([6, 8], [1, 3])];
    let target = TravelEnd::Faces {
        group: "target".to_owned(),
        offset: None,
    };
    for end in [TravelEnd::ThroughAll, target] {
        for (reversed, plane) in [(true, 9.0), (false, 0.0)] {
            let case = Case::through(end.clone(), reversed, &[4]);
            let read = one(case, &before, &pierced(&holes[..1])).unwrap();
            assert_eq!(
                corners(&read),
                (plane, vec![vec![rectangle([2.0, 5.0], [2.0, 5.0])]])
            );
            assert!(matches!(read.source, Source::Mouths));
            assert!(read.loss().message.contains("the face that it enters"));
        }
    }
    let through = |groups| Case {
        groups,
        ..Case::through(TravelEnd::ThroughAll, true, &[4])
    };
    let two = [rings(&[4]), rings(&[4])].concat();
    let read = one(through(two.clone()), &before, &pierced(&holes)).unwrap();
    assert_eq!(corners(&read).1.len(), 2);
    assert!(one(through(two), &before, &pierced(&holes[..1])).is_none());
    assert!(one(through(rings(&[4])), &before, &pierced(&holes)).is_none());
    assert!(one(through(rings(&[5])), &before, &pierced(&holes[..1])).is_none());
}

#[test]
fn lost_faces_with_cached_geometry_take_the_profile_that_the_result_shows() {
    let cached = |case: Case, faces: usize| Case {
        groups: Vec::new(),
        cached_faces: Some(faces),
        ..case
    };
    let body = block(10, [1, 5], [2, 4], [3, 9]);
    let read = one(cached(Case::new(NewBody, 6.0, &[]), 1), &[], &body).unwrap();
    assert_eq!(
        corners(&read),
        (3.0, vec![vec![rectangle([1.0, 5.0], [2.0, 4.0])]])
    );
    assert!(read
        .loss()
        .message
        .contains("lost the faces of its profile"));
    assert!(one(cached(Case::new(NewBody, 5.0, &[]), 1), &[], &body).is_none());

    let before = block(10, [0, 9], [0, 9], [0, 9]);
    assert!(one(cached(Case::new(Cut, -4.0, &[]), 1), &before, &pocketed(5)).is_some());
    let after = pierced(&[([2, 5], [2, 5]), ([6, 8], [1, 3])]);
    let through = |faces| {
        let case = cached(Case::through(TravelEnd::ThroughAll, true, &[]), faces);
        one(case, &before, &after).map(|read| corners(&read).1.len())
    };
    assert_eq!(through(3), Some(2));
    assert_eq!(through(2), Some(2));
    assert_eq!(through(1), None);
}

#[test]
fn a_cut_through_the_body_needs_whole_holes_and_no_floor() {
    let before = block(10, [0, 9], [0, 9], [0, 9]);
    let through = || Case::through(TravelEnd::ThroughAll, true, &[4]);
    let mut floored = block(10, [0, 9], [0, 9], [0, 9]);
    floored[5].3.push(flat([2, 5], [2, 5], 9));
    floored.extend(walls(40, [2, 5], [2, 5], [4, 9], false));
    floored.push((50, 2, true, vec![flat([2, 5], [2, 5], 4)]));
    assert!(one(through(), &before, &floored).is_none());
    let after = pierced(&[([2, 5], [2, 5])]);
    let join = Case {
        operation: Join,
        ..through()
    };
    assert!(one(join, &before, &after).is_none());
    let offset = Case {
        start: TravelStart::Offset(1.0),
        ..through()
    };
    assert!(one(offset, &before, &after).is_none());
}

#[test]
fn a_distance_that_leaves_the_body_shows_the_profile_of_its_cut() {
    let before = block(10, [0, 9], [0, 9], [0, 9]);
    let after = pierced(&[([2, 5], [2, 5])]);
    for (length, plane) in [(-9.0, 9.0), (-12.0, 9.0), (12.0, 0.0)] {
        let read = one(Case::new(Cut, length, &[4]), &before, &after).unwrap();
        assert_eq!(
            corners(&read),
            (plane, vec![vec![rectangle([2.0, 5.0], [2.0, 5.0])]])
        );
        assert!(matches!(read.source, Source::Mouths));
    }
    assert!(one(Case::new(Cut, -8.0, &[4]), &before, &after).is_none());
}

#[test]
fn a_cut_that_would_meet_more_of_the_body_shows_no_profile() {
    let hole = [([2, 5], [2, 5])];
    let read = |more: &[Face], length| {
        let before = [block(10, [0, 9], [0, 9], [0, 9]), more.to_vec()].concat();
        let after = [pierced(&hole), more.to_vec()].concat();
        one(Case::new(Cut, length, &[4]), &before, &after)
    };
    let behind = block(90, [0, 9], [0, 9], [-6, -4]);
    assert!(read(&behind, -13.0).is_some());
    assert!(read(&behind, -14.0).is_none());
    let beside = block(90, [6, 9], [6, 9], [-6, -4]);
    assert!(read(&beside, -14.0).is_some());
}

#[test]
fn a_flat_face_without_bounds_counts_where_it_lies_before_the_far_end() {
    let read = |z: [i32; 2]| {
        let more = block(UNBOUNDED, [0, 9], [0, 9], z);
        let before = [block(10, [0, 9], [0, 9], [0, 9]), more.clone()].concat();
        let after = [pierced(&[([2, 5], [2, 5])]), more].concat();
        one(Case::new(Cut, -14.0, &[4]), &before, &after)
    };
    assert!(read([12, 14]).is_some());
    assert!(read([-6, -4]).is_none());
}

#[test]
fn the_first_region_of_a_group_is_the_outline_of_its_parts() {
    let before = block(10, [0, 9], [0, 9], [0, 9]);
    let after = pierced(&[([2, 5], [2, 5])]);
    let parts = |first: &[u64]| {
        let mut case = Case::new(Cut, -12.0, first);
        let part = |loops: &[u64]| rings(loops).remove(0).region;
        case.groups[0].further = vec![part(&[4]), part(&[4, 4])];
        case
    };
    assert!(one(parts(&[4]), &before, &after).is_some());
    assert!(one(parts(&[4, 4]), &before, &after).is_none());
}

#[test]
fn an_offset_start_moves_the_profile_plane() {
    let start = |case| Case {
        start: TravelStart::Offset(2.0),
        ..case
    };
    let before = block(10, [0, 9], [0, 9], [0, 9]);
    let read = one(start(Case::new(Cut, -4.0, &[4])), &before, &pocketed(5)).unwrap();
    assert_eq!(
        corners(&read),
        (7.0, vec![vec![rectangle([2.0, 5.0], [2.0, 5.0])]])
    );
    let body = block(10, [1, 5], [2, 4], [3, 9]);
    let read = one(start(Case::new(NewBody, 6.0, &[4])), &[], &body).unwrap();
    assert_eq!(
        corners(&read),
        (1.0, vec![vec![rectangle([1.0, 5.0], [2.0, 4.0])]])
    );
}

/// Four leaning walls from the square `foot` to the square `head`, and the end
/// face there.
fn tapered(slot: i64, foot: [i32; 2], head: [i32; 2], [start, end]: [i32; 2]) -> Vec<Face> {
    let (from, to) = (flat(foot, foot, start), flat(head, head, end));
    let mut faces = (0..4_usize)
        .zip(slot..)
        .map(|(at, slot)| {
            let next = (at + 1) % 4;
            let wall = vec![from[at], from[next], to[next], to[at]];
            (slot, 1 - at % 2, true, vec![wall])
        })
        .collect::<Vec<_>>();
    faces.push((slot + 4, 2, true, vec![to]));
    faces
}

#[test]
fn drafted_walls_show_the_profile_where_they_meet_the_body() {
    let drafted = |operation, length, loops: &[u64]| Case {
        operation,
        ..Case::through(
            TravelEnd::Distance {
                length,
                drafted: true,
            },
            operation == Cut,
            loops,
        )
    };
    let before = block(10, [0, 9], [0, 9], [0, 5]);
    let mut after = before.clone();
    after[5].3.push(flat([2, 6], [2, 6], 5));
    let mut cut = after.clone();
    after.extend(tapered(40, [2, 6], [3, 5], [5, 7]));
    cut.extend(tapered(40, [2, 6], [3, 5], [5, 1]));
    let mut loose = after.clone();
    loose.push(tapered(60, [7, 8], [7, 8], [5, 7]).remove(0));
    assert!(one(drafted(Join, 2.0, &[4]), &before, &loose).is_none());
    for (operation, length, after) in [(Join, 2.0, &after), (Cut, 4.0, &cut)] {
        let read = one(drafted(operation, length, &[4]), &before, after).unwrap();
        assert_eq!(
            corners(&read),
            (5.0, vec![vec![rectangle([2.0, 6.0], [2.0, 6.0])]])
        );
        assert!(matches!(read.source, Source::Feet));
        assert!(read.loss().message.contains("drafted walls"));
        let offset = Case {
            start: TravelStart::Offset(1.0),
            ..drafted(operation, length, &[4])
        };
        let read = one(offset, &before, after).unwrap();
        assert!((read.profile.origin.z - 4.0).abs() < 1e-9);
        assert!(one(drafted(operation, length + 1.0, &[4]), &before, after).is_none());
        assert!(one(drafted(operation, length, &[5]), &before, after).is_none());
        let undrafted = Case {
            operation,
            ..Case::through(distance(length), operation == Cut, &[4])
        };
        assert!(
            !one(undrafted, &before, after).is_some_and(|read| matches!(read.source, Source::Feet))
        );
    }
}

#[test]
fn a_cut_through_the_body_with_a_tipped_floor_shows_no_profile() {
    let before = block(10, [0, 9], [0, 9], [0, 9]);
    let mut after = before.clone();
    after[5].3.push(flat([2, 5], [2, 5], 9));
    after.extend([(40, 2, true), (41, 5, false)].map(|(slot, y, forward)| {
        let low = y + 1;
        let wall = vec![[2, y, low], [5, y, low], [5, y, 9], [2, y, 9]];
        (slot, 1, forward, vec![wall])
    }));
    after.extend([(42, 2, true), (43, 5, false)].map(|(slot, x, forward)| {
        let wall = vec![[x, 2, 3], [x, 5, 6], [x, 5, 9], [x, 2, 9]];
        (slot, 0, forward, vec![wall])
    }));
    let floor = vec![[2, 2, 3], [5, 2, 3], [5, 5, 6], [2, 5, 6]];
    after.push((50, TIPPED, true, vec![floor]));
    let through = Case::through(TravelEnd::ThroughAll, true, &[4]);
    assert!(one(through, &before, &after).is_none());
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
    let mut parts = Case::new(Join, 3.0, &[4]);
    parts.groups[0].further = vec![rings(&[4]).remove(0).region];
    assert!(one(parts, &posts(), &after).is_none());
    let cached = Case {
        cached_faces: Some(1),
        ..Case::new(Join, 3.0, &[])
    };
    assert!(one(cached, &posts(), &after).is_none());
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

/// One step moves the floor of the pocket, and the next one, of another
/// Extrude, changes nothing.
#[test]
fn a_step_without_a_change_takes_the_profile_of_the_same_pieces() {
    let target = || TravelEnd::Faces {
        group: "target".to_owned(),
        offset: None,
    };
    let (low, high) = (floored(50, 5), floored(51, 7));
    let still = || {
        let mut case = Case {
            record: 11,
            states: [3, 2],
            is_turned: true,
            ..Case::through(target(), true, &[4])
        };
        case.groups[0].region[0].entries.rotate_left(1);
        case.groups[0].region[0].entries.swap(0, 1);
        case
    };
    let taker = |is_turned| Case {
        is_turned,
        ..Case::new(Join, 2.0, &[4])
    };
    let states: [&[Face]; 3] = [&low, &high, &high];
    let read = read_states(&[taker(true), still()], &states);
    let [own, shared] = &read[..] else {
        panic!("two profiles")
    };
    assert_eq!(own.profile, shared.profile);
    assert!(matches!(
        &shared.source,
        Source::SamePieces { twin, is_turned: true } if *twin == own.feature
    ));
    assert!(shared.moved_end().is_none());

    let mut other = still();
    other.groups[0].region[0].entries[0].entry_fields = [0, 1, 2];
    assert_eq!(read_states(&[taker(true), other], &states).len(), 1);
    assert_eq!(read_states(&[taker(false), still()], &states).len(), 1);
    let blind = Case {
        through: None,
        length: -2.0,
        ..still()
    };
    assert_eq!(read_states(&[taker(true), blind], &states).len(), 1);

    let to_target = Case {
        is_turned: true,
        operation: Join,
        ..Case::through(target(), false, &[4])
    };
    assert_eq!(read_states(&[to_target, still()], &states).len(), 1);

    let mut more = floored(51, 7);
    more.extend(block(70, [20, 22], [0, 3], [6, 9]));
    let states: [&[Face]; 3] = [&low, &high, &more];
    assert_eq!(read_states(&[taker(true), still()], &states).len(), 1);
}

#[test]
fn a_profile_settles_the_loss_of_its_own_feature() {
    let body = block(10, [1, 5], [2, 4], [3, 9]);
    let read = one(Case::new(NewBody, 6.0, &[4]), &[], &body).unwrap();
    let absent = |feature: &str| {
        F3dLossCode::FeatureExtrudeProfileSketchAbsent
            .note(format!("Feature {feature}: the profile stays native."))
            .about(feature)
    };
    assert!(read.settles(&absent(read.feature.as_str())));
    assert!(!read.settles(&absent(&format!("{}1", read.feature))));
    let native = |feature: &str| {
        F3dLossCode::FeatureProfileRegionUnresolved
            .note(format!(
                "Feature {feature} keeps its profile as a native pick: no Sketch."
            ))
            .about(feature)
    };
    assert!(read.settles(&native(read.feature.as_str())));
    assert!(!read.settles(&native(&format!("{}1", read.feature))));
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
