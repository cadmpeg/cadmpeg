// SPDX-License-Identifier: Apache-2.0
//! Counted partial-curve selections bind trimmed neutral Extrude regions.

use crate::design::sketches::{Sketch, SketchEntity, SketchFrame};
use std::collections::HashMap;

use crate::design::profiles::{PlanarProfileRef, ProfileRef, SketchProfileRegion};
use cadmpeg_ir::math::{Point3, Vector3};

use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::{
    bind_extrude_profile_selections, ExtrudeProfileResolution, SketchCurveSelectionResolution,
};
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::{distance, extrusion, travel};
use crate::test_support::history::{cut_history, plane_faces, plane_faces_from};
use crate::test_support::region_selection::{fixture_with_pieces, line};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::report::loss::LossNote;

const REGION_TOLERANCE: f64 = 1.0e-7;
const ANGULAR_TOLERANCE: f64 = 1.0e-9;

use cadmpeg_f3d_native::history_records::{AsmHistoricalRelation, AsmHistoricalTopology};
fn relation(
    rows: &cadmpeg_f3d_native::history_records::SharedVec<AsmHistoricalRelation>,
    owner: i64,
) -> Option<&[i64]> {
    Some(
        rows.iter()
            .find(|row| row.owner_ref == owner)?
            .member_refs
            .as_slice(),
    )
}
fn rotate_sides(after: &mut AsmHistoricalTopology, sides: &[(i64, bool, f64)]) {
    for (face, fixed_x, offset) in sides {
        let transform = |point: Point3| {
            if *fixed_x {
                Point3::new(*offset, point.x, point.y)
            } else {
                Point3::new(point.x, *offset, point.y)
            }
        };
        let transform_vector = |vector: Vector3| {
            if *fixed_x {
                Vector3::new(0.0, vector.x, vector.y)
            } else {
                Vector3::new(vector.x, 0.0, vector.y)
            }
        };
        let loops = relation(&after.face_loops, *face).unwrap();
        let coedges: Vec<_> = loops
            .iter()
            .flat_map(|loop_| relation(&after.loop_coedges, *loop_).unwrap())
            .copied()
            .collect();
        let edges: Vec<_> = after
            .coedge_topology
            .iter()
            .filter(|row| coedges.contains(&row.coedge))
            .map(|row| row.edge)
            .collect();
        let vertices: Vec<_> = after
            .edge_vertices
            .iter()
            .filter(|row| edges.contains(&row.edge))
            .flat_map(|row| [row.start_vertex, row.end_vertex])
            .collect();
        let points: Vec<_> = after
            .vertex_points
            .iter()
            .filter(|row| vertices.contains(&row.entity))
            .map(|row| row.carrier)
            .collect();
        for point in &mut after.point_positions {
            if points.contains(&point.point) {
                point.position = transform(point.position);
            }
        }
        let curves: Vec<_> = after
            .edge_curves
            .iter()
            .filter(|row| edges.contains(&row.entity))
            .filter_map(|row| row.carrier)
            .collect();
        for axis in &mut after.curve_axes {
            if curves.contains(&axis.curve) {
                axis.origin = transform(axis.origin);
                axis.direction = transform_vector(axis.direction);
            }
        }
        let surface = after
            .face_surfaces
            .iter()
            .find(|row| row.entity == *face)
            .unwrap()
            .carrier;
        let plane = after
            .surface_planes
            .iter_mut()
            .find(|row| row.surface == surface)
            .unwrap();
        plane.origin = transform(Point3::new(0.0, 0.0, 0.0));
        plane.normal = if *fixed_x {
            Vector3::new(1.0, 0.0, 0.0)
        } else {
            Vector3::new(0.0, 1.0, 0.0)
        };
    }
}
fn bind_cut(both: bool, surviving: u32) -> (ProfileRef, Vec<LossNote>, Vec<SketchEntity>) {
    bind_cut_selection(both, &[(99, false), (surviving, false)], false, true)
}

fn bind_cut_selection(
    both: bool,
    members: &[(u32, bool)],
    named_ring: bool,
    certificate: bool,
) -> (ProfileRef, Vec<LossNote>, Vec<SketchEntity>) {
    bind_edited_cut(
        both,
        members,
        (named_ring, certificate),
        distance(3.0),
        |_, _| {},
    )
}

/// Bind a Cut with the end `end`, after `edit` changed its Sketch.
fn bind_edited_cut(
    both: bool,
    members: &[(u32, bool)],
    (named_ring, certificate): (bool, bool),
    end: TravelEnd,
    edit: impl FnOnce(&mut Sketch, &mut [SketchEntity]),
) -> (ProfileRef, Vec<LossNote>, Vec<SketchEntity>) {
    let outline = [(0.0, 0.0), (4.0, 0.0), (4.0, 2.0), (0.0, 2.0)];
    let mut geometry = Vec::new();
    for k in 0..4 {
        geometry.push(line(outline[k], outline[(k + 1) % 4]));
    }
    geometry.push(line((2.0, 0.0), (2.0, 2.0)));
    let piece_words = if named_ring { [1, 1] } else { [3, 8] };
    let members: Vec<_> = members
        .iter()
        .map(|&(primary, reversed)| (primary, reversed, piece_words))
        .collect();
    let (mut sketch, mut entities, mut curves, scope) =
        fixture_with_pieces(geometry, &[&[0, 1, 2, 3]], &members);
    if named_ring {
        sketch.profiles.clear();
        for (index, (entity, curve)) in entities.iter_mut().zip(&mut curves).enumerate() {
            curve.tail_marker = Some(u8::from(index == 4));
            *entity = entity.clone().with_native_ref(Some(curve.id.clone()));
        }
    }
    sketch.frame = SketchFrame::new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    edit(&mut sketch, &mut entities);
    let mut draft = scope.into_draft();
    draft.frame_length = 124;
    draft.paired_byte_offset = 124;
    draft.history_state_id = certificate.then_some(2);
    draft.previous_history_state_id = certificate.then_some(1);
    let previous_offset =
        cadmpeg_f3d_native::records::feature::scope_layout::parameter_scope_previous_history_offset(
            "Extrude",
            usize::try_from(draft.paired_byte_offset - draft.feature_ordinal_offset).unwrap(),
            false,
        )
        .unwrap();
    draft.previous_history_state_id_offset = certificate
        .then_some(draft.feature_ordinal_offset + u64::try_from(previous_offset).unwrap());
    let scope = DesignParameterScope::try_new(draft).unwrap();
    let plate = vec![(-1.0, -1.0), (4.0, -1.0), (4.0, 3.0), (-1.0, 3.0)];
    let left = if both { 0.0 } else { 2.0 };
    let mut before = plane_faces_from(
        &[
            (1, 0.0, vec![plate.clone()]),
            (2, -2.0, vec![plate.clone()]),
        ],
        50_000,
    );
    let side_x = vec![(0.0, 0.0), (2.0, 0.0), (2.0, -2.0), (0.0, -2.0)];
    let side_y = vec![(left, 0.0), (4.0, 0.0), (4.0, -2.0), (left, -2.0)];
    let holed = vec![vec![
        (-1.0, -1.0),
        (4.0, -1.0),
        (4.0, 0.0),
        (left, 0.0),
        (left, 2.0),
        (4.0, 2.0),
        (4.0, 3.0),
        (-1.0, 3.0),
    ]];
    let mut after = plane_faces(&[
        (11, 0.0, holed.clone()),
        (12, -2.0, holed),
        (13, 0.0, vec![side_x]),
        (15, 0.0, vec![side_y.clone()]),
        (16, 0.0, vec![side_y]),
    ]);
    rotate_sides(
        &mut after,
        &[(13, true, left), (15, false, 0.0), (16, false, 2.0)],
    );
    if named_ring && certificate {
        for topology in [&mut before, &mut after] {
            for point in &mut topology.point_positions {
                point.position.x = 4.0 - point.position.x;
            }
            for axis in &mut topology.curve_axes {
                axis.origin.x = 4.0 - axis.origin.x;
                axis.direction.x = -axis.direction.x;
            }
            for plane in &mut topology.surface_planes {
                plane.origin.x = 4.0 - plane.origin.x;
                plane.normal.x = -plane.normal.x;
            }
        }
    }
    let history = cut_history(before, after);
    let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
    let mut travel = travel(DesignExtrudeOperation::Cut, TravelSides::One(end));
    travel.reversed = Some(true);
    let mut extrusion = extrusion(&scope, profile, travel);
    let work = ProfileGeometryWork::new();
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_extrude_profile_selections(
            std::slice::from_mut(&mut extrusion),
            &crate::design::profile_select::ExtrudeBindInputs {
                groups: &[],
                members: &[],
                sketches: std::slice::from_ref(&sketch),
                curve_resolution: &SketchCurveSelectionResolution {
                    groups: &[],
                    operands: &[],
                    profile_curves: &[],
                    placements: &[],
                    curve_identities: &curves,
                    sketches: std::slice::from_ref(&sketch),
                    sketch_entities: &entities,
                    spatial_sketches: &[],
                    spatial_sketch_entities: &[],
                },
                resolution: ExtrudeProfileResolution {
                    entities: &entities,
                    spatial_sketches: &[],
                    spatial_entities: &[],
                    histories: if certificate {
                        std::slice::from_ref(&history)
                    } else {
                        &[]
                    },
                    scope_histories: &HashMap::new(),
                    linear_tolerance: REGION_TOLERANCE,
                    angular_tolerance: ANGULAR_TOLERANCE,
                    profile_work: &work,
                    ctx,
                },
            },
        )
    })
    .unwrap();
    let certified = losses.iter().any(|loss| {
        loss.code == F3dLossCode::FeatureProfileRegionIdentitiesStale.kind()
            || loss.code == F3dLossCode::FeatureProfileTransitionRegionAssumed.kind()
    });
    assert_eq!(extrusion.inferred, certified);
    let profile = extrusion.profile;
    (profile, losses, entities)
}

#[test]
fn stale_region_identity_uses_the_certified_side_of_an_open_chain() {
    let (profile, losses, entities) = bind_cut(false, 2);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = profile else {
        panic!("certified region");
    };
    assert_eq!(regions.len(), 1);
    let SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    } = &regions[0]
    else {
        panic!("trimmed region");
    };
    assert!(hole_boundaries.is_empty());
    assert!(outer_boundary
        .iter()
        .any(|use_| &use_.entity == entities[1].id()));
    assert!(outer_boundary
        .iter()
        .any(|use_| &use_.entity == entities[4].id()));
    assert!(outer_boundary
        .iter()
        .all(|use_| &use_.entity != entities[3].id()));
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        F3dLossCode::FeatureProfileRegionIdentitiesStale.kind()
    );
    let stream =
        cadmpeg_f3d_native::ids::native_stream("f3d:Design/BulkStream.dat:scope#10").unwrap();
    let feature = cadmpeg_f3d_native::ids::neutral_feature_id_parts(stream, "Extrude", 1, 10);
    assert!(losses[0].message.contains(feature.as_str()));
}

fn assert_native(profile: ProfileRef, losses: &[LossNote]) {
    let ProfileRef::Planar(PlanarProfileRef::SketchSelection { selections, .. }) = profile else {
        panic!("native selection");
    };
    assert_eq!(
        selections.as_slice(),
        &["f3d:Design/BulkStream.dat:scope#10".to_string()]
    );
    let [loss] = losses else {
        panic!("expected one loss, got {losses:?}")
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureProfileRegionUnresolved.kind()
    );
    assert!(
        loss.message.contains("name the curve identities"),
        "{}",
        loss.message
    );
}

fn to_face() -> TravelEnd {
    TravelEnd::Faces {
        group: "f3d:Design/BulkStream.dat:group#40".into(),
        offset: Some(0.0),
    }
}

/// Bind the Cut of the part to the right of the divider, with the left side of
/// the rectangle as construction geometry where `construction` says so.
fn bind_beside_left_side(
    both: bool,
    members: &[(u32, bool)],
    end: TravelEnd,
    construction: bool,
) -> (ProfileRef, Vec<LossNote>, Vec<SketchEntity>) {
    bind_edited_cut(both, members, (false, true), end, |sketch, entities| {
        sketch.profiles.clear();
        entities[3].construction = construction;
    })
}

/// The divider was drawn after the pick, and the side that the ring names
/// became construction geometry.
#[test]
fn a_cut_shows_the_region_of_a_ring_that_names_a_construction_curve() {
    for end in [to_face(), distance(2.0)] {
        let (profile, losses, entities) =
            bind_beside_left_side(false, &[(4, false), (2, false)], end, true);
        let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = profile else {
            panic!("the removed region: {losses:?}");
        };
        let [SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        }] = regions.as_slice()
        else {
            panic!("one region: {regions:?}");
        };
        assert!(hole_boundaries.is_empty());
        for (index, bounds) in [(0, true), (1, true), (2, true), (3, false), (4, true)] {
            let held = outer_boundary
                .iter()
                .any(|use_| &use_.entity == entities[index].id());
            assert_eq!(held, bounds, "{index}");
        }
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}");
        };
        assert_eq!(
            loss.code,
            F3dLossCode::FeatureProfileTransitionRegionAssumed.kind()
        );
    }
}

#[test]
fn a_cut_keeps_the_native_selection_of_rings_that_its_regions_do_not_fit() {
    let left_and_right = [(4, false), (2, false)];
    for (both, members, construction) in [
        (false, &left_and_right[..], false),
        (false, &[(5, false), (2, false)][..], false),
        (false, &[(4, false)][..], true),
        (true, &left_and_right[..], true),
    ] {
        let (profile, losses, _) = bind_beside_left_side(both, members, to_face(), construction);
        assert!(
            matches!(
                profile,
                ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
            ),
            "{both} {members:?} {construction}: {profile:?}"
        );
        assert!(losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::FeatureProfileRegionUnresolved.kind()));
    }
}

#[test]
fn stale_region_count_keeps_the_native_selection_when_both_regions_are_cut() {
    let (profile, losses, _) = bind_cut(true, 2);
    assert_native(profile, &losses);
}

#[test]
fn stale_region_keeps_the_native_selection_when_an_owned_member_bounds_the_other_side() {
    let (profile, losses, _) = bind_cut(false, 4);
    assert_native(profile, &losses);
}

#[test]
fn counted_named_ring_uses_the_certified_atomic_region() {
    let (profile, losses, entities) = bind_cut_selection(
        false,
        &[(1, false), (5, false), (3, false), (4, false)],
        true,
        true,
    );
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = profile else {
        panic!("certified region");
    };
    assert_eq!(regions.len(), 1);
    let SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    } = &regions[0]
    else {
        panic!("trimmed region");
    };
    assert!(hole_boundaries.is_empty());
    assert_eq!(outer_boundary.len(), 4);
    for index in [0, 2, 3, 4] {
        assert!(outer_boundary
            .iter()
            .any(|use_| &use_.entity == entities[index].id()));
    }
    assert!(outer_boundary
        .iter()
        .all(|use_| &use_.entity != entities[1].id()));
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::FeatureProfileUnnamedSplitIgnored.kind()));
}

#[test]
fn counted_named_ring_without_certificate_selects_the_atomic_region_union() {
    let (profile, losses, entities) = bind_cut_selection(
        false,
        &[(1, false), (2, false), (3, false), (4, false)],
        true,
        false,
    );
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = profile else {
        panic!("named rectangle");
    };
    assert_eq!(regions.len(), 2);
    for expected in [[0, 2, 3, 4], [0, 1, 2, 4]] {
        assert_eq!(
            regions
                .iter()
                .filter(|region| {
                    let SketchProfileRegion::Trimmed {
                        outer_boundary,
                        hole_boundaries,
                    } = region
                    else {
                        return false;
                    };
                    hole_boundaries.is_empty()
                        && outer_boundary.len() == 4
                        && expected.iter().all(|&index| {
                            outer_boundary
                                .iter()
                                .any(|use_| &use_.entity == entities[index].id())
                        })
                })
                .count(),
            1
        );
    }
    assert!(losses.is_empty());
}
