// SPDX-License-Identifier: Apache-2.0

use crate::design::scope_histories::ScopeHistories;
use crate::design::scope_members::Operands;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::{interval, InPlaneSketch, Pick};
use crate::design::extrusions::Extrusion;
use crate::design::profile_select::tests::selection_fixtures::loop_selection;
use crate::design::profile_select::{
    bind_extrude_profile_selections, EntitySelectionPathResolution, ExtrudeBindInputs,
    ExtrudeProfileResolution, ProfileGeometryWork, SketchCurveSelectionResolution,
};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::sketch_curves::SketchCurveIndex;
use crate::design::sketches::{SpatialSketch, SpatialSketchEntity, SpatialSketchGeometry};
use crate::design::test_support::{located_members, operand_group_draft};
use crate::loss::F3dLossCode;
use crate::test_support::region_selection::sketch_placement;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::ids::{native_stream, neutral_sketch_curve_id};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
};
use cadmpeg_f3d_native::records::sketch_geometry::{SketchCurveGeometry, SketchCurveIdentity};
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignProfileCurveEntry, DesignProfileCurveLoop, DesignProfileCurveSelection,
};
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

const TOLERANCE: f64 = 1.0e-6;
const EPS_PARAMETER: f64 = 1.0e-9;
/// The height at which the test design places the Sketch plane.
const HEIGHT: f64 = 7.0;

/// The curve, whether the ring runs it backward, and piece `k` of `n`.
type Member = (u32, bool, [u32; 2]);

const BOTTOM: u32 = 1;
const RIGHT: u32 = 2;
const TOP: u32 = 3;
const LEFT: u32 = 4;
const POST: u32 = 5;
const RAISED: u32 = 6;
const DISC: u32 = 7;
const BALL: u32 = 8;
const INNER: u32 = 9;
const OUTER: u32 = 10;
const ACROSS: u32 = 11;

const LEFT_CELL: [Member; 4] = [
    (BOTTOM, false, [1, 2]),
    (POST, false, [2, 3]),
    (TOP, false, [2, 2]),
    (LEFT, false, [1, 1]),
];
const RIGHT_CELL: [Member; 4] = [
    (BOTTOM, false, [2, 2]),
    (RIGHT, false, [1, 1]),
    (TOP, false, [1, 2]),
    (POST, true, [2, 3]),
];

fn finite(x: f64, y: f64, z: f64) -> FinitePoint3 {
    FinitePoint3::new(Point3::new(x, y, z)).unwrap()
}

fn unit(x: f64, y: f64, z: f64) -> UnitVector3 {
    UnitVector3::normalized(Vector3::new(x, y, z)).unwrap()
}

fn line(start: [f64; 3], end: [f64; 3]) -> SketchCurveGeometry {
    SketchCurveGeometry::Line {
        start: finite(start[0], start[1], start[2]),
        end: finite(end[0], end[1], end[2]),
        direction: unit(end[0] - start[0], end[1] - start[1], end[2] - start[2]),
        normal: unit(0.0, 0.0, 1.0),
    }
}

fn arc(center: [f64; 2], radius: f64, up: f64, [start, end]: [f64; 2]) -> SketchCurveGeometry {
    SketchCurveGeometry::Arc {
        center: finite(center[0], center[1], 0.0),
        normal: unit(0.0, 0.0, up),
        reference_direction: unit(1.0, 0.0, 0.0),
        radius: PositiveLength::new(radius).unwrap(),
        start_angle: Angle::new(start).unwrap(),
        end_angle: Angle::new(end).unwrap(),
    }
}

/// A 10 by 6 rectangle that a post divides at `u = 4`, a line that leaves the
/// Sketch plane, and a disc in the right cell. Away from them, a line crosses
/// the band between two concentric circles, and a ball in the band misses both
/// circles by less than the tolerance.
fn curves() -> Vec<(u32, SketchCurveGeometry)> {
    vec![
        (BOTTOM, line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0])),
        (RIGHT, line([10.0, 0.0, 0.0], [10.0, 6.0, 0.0])),
        (TOP, line([10.0, 6.0, 0.0], [0.0, 6.0, 0.0])),
        (LEFT, line([0.0, 6.0, 0.0], [0.0, 0.0, 0.0])),
        (POST, line([4.0, -2.0, 0.0], [4.0, 8.0, 0.0])),
        (RAISED, line([1.0, 1.0, 0.0], [2.0, 2.0, 3.0])),
        (DISC, arc([7.0, 3.0], 1.0, 1.0, [0.0, TAU])),
        (BALL, arc([40.0, 0.0], 3.0 - 1.0e-7, 1.0, [0.0, TAU])),
        (INNER, arc([40.0, -20.0], 17.0, 1.0, [0.0, TAU])),
        (OUTER, arc([40.0, -20.0], 23.0, 1.0, [0.0, TAU])),
        (ACROSS, line([45.0, -10.0, 0.0], [45.0, 10.0, 0.0])),
    ]
}

fn placed(geometry: &SketchCurveGeometry) -> SpatialSketchGeometry {
    let lift = |point: FinitePoint3| {
        let point = point.get();
        Point3::new(point.x, point.y, point.z + HEIGHT)
    };
    match geometry {
        SketchCurveGeometry::Line { start, end, .. } => {
            SpatialSketchGeometry::line(lift(*start), lift(*end)).unwrap()
        }
        SketchCurveGeometry::Arc {
            center,
            normal,
            reference_direction,
            radius,
            ..
        } => SpatialSketchGeometry::circle(
            lift(*center),
            *normal.as_raw(),
            *reference_direction.as_raw(),
            Length::new(radius.get()).unwrap(),
        )
        .unwrap(),
        _ => panic!("a line or a circle"),
    }
}

fn identity(primary: u32, geometry: SketchCurveGeometry) -> SketchCurveIdentity {
    SketchCurveIdentity {
        id: format!("f3d:Design/BulkStream.dat:curve#{primary}"),
        record_index: primary,
        owner_reference: Some(42),
        geometry_group: None,
        class_tag: "300".to_owned().try_into().unwrap(),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(u64::from(primary)).unwrap(),
        secondary_id: 0,
        geometry: Some(geometry),
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    }
}

/// An operand with one selected region for each entry of `regions`. The first
/// ring of a region is its outer loop.
fn operand(regions: &[&[&[Member]]]) -> DesignSketchProfileOperand {
    let mut loops = Vec::new();
    for (ordinal, rings) in regions.iter().enumerate() {
        for (place, ring) in rings.iter().enumerate() {
            let members: Vec<_> = ring
                .iter()
                .map(|(primary, reversed, [piece, count])| {
                    json!({
                        "kind": 3, "kind_offset": 0, "curve_primary_id": primary,
                        "curve_primary_id_offset": 4,
                        "incidence_words": [0, 0, 0, u32::from(*reversed), piece, count, 0, 0],
                        "incidence_words_offset": 8,
                    })
                })
                .collect();
            loops.push(json!({
                "member_count_offset": 340, "members": members,
                "region_ordinal": ordinal, "hole": place > 0,
            }));
        }
    }
    json::from_value(json!({
        "scope_reference_ordinal": 0, "record_index": 100, "byte_offset": 10,
        "class_tag": "301", "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
        "asset_id_offset": 20, "entity_id": "0_42", "entity_suffix": 42,
        "entity_reference_offset": 100, "paired_class_tag": "259", "paired_byte_offset": 200,
        "region_selection": {
            "record_index": 103, "byte_offset": 300, "class_tag": "302",
            "region_count_offset": 336, "regions": loops,
            "companion_class_tag": "260", "companion_byte_offset": 700,
        }
    }))
    .unwrap()
}

/// Runs `run` on an Extrude with the region selection `regions` over the Sketch
/// of [`curves`], and returns its result with the profile that the Extrude has
/// then.
fn with_extrude<T>(
    regions: &[&[&[Member]]],
    run: impl FnOnce(&mut Extrusion<'_>, &ExtrudeBindInputs<'_>) -> T,
) -> (ProfileRef, bool, T) {
    with_extrude_of(&curves(), regions, run)
}

/// [`with_extrude`] over a Sketch of `curves`.
fn with_extrude_of<T>(
    curves: &[(u32, SketchCurveGeometry)],
    regions: &[&[&[Member]]],
    run: impl FnOnce(&mut Extrusion<'_>, &ExtrudeBindInputs<'_>) -> T,
) -> (ProfileRef, bool, T) {
    let sketch = crate::record_ids::neutral_sketch_id(&sketch_placement());
    let profile = PlanarProfileRef::Sketch(sketch);
    with_pick((curves, Some(operand(regions))), (profile, &[], &[]), run)
}

/// Runs `run` on an Extrude over a Sketch of `curves`, which picks the curves of
/// the regions by a profile group.
fn with_group<T>(
    curves: &[(u32, SketchCurveGeometry)],
    regions: &[&[&[Member]]],
    run: impl FnOnce(&mut Extrusion<'_>, &ExtrudeBindInputs<'_>) -> T,
) -> (ProfileRef, bool, T) {
    let selections = regions
        .iter()
        .zip(0_u32..)
        .map(|(rings, ordinal)| curve_selection(ordinal, rings))
        .collect::<Vec<_>>();
    let members = selections
        .iter()
        .map(|selection| selection.record_index)
        .collect::<Vec<_>>();
    let group = DesignConstructionOperandGroup::try_from(operand_group_draft(
        "f3d:Design/BulkStream.dat:group#9".into(),
        10,
        9,
        located_members(&members, 0),
        DesignConstructionOperandRole::ExtrudeProfile,
    ))
    .unwrap();
    let profile = PlanarProfileRef::Native(group.id.clone());
    with_pick((curves, None), (profile, &[group], &selections), run)
}

fn curve_selection(ordinal: u32, rings: &[&[Member]]) -> DesignProfileCurveSelection {
    let mut selection = loop_selection(30 + ordinal, ordinal, &[1], true);
    selection.id = format!("f3d:Design/BulkStream.dat:profile#{}", 30 + ordinal);
    selection.scope_record_index = 10;
    let entry = &selection.groups[0].region[0].entries[0];
    let mut offset = entry.primary_id_offset;
    let loops = rings
        .iter()
        .enumerate()
        .map(|(place, ring)| {
            let entries = ring
                .iter()
                .map(|(primary, reversed, [piece, count])| {
                    let entry = DesignProfileCurveEntry {
                        primary_id: u64::from(*primary),
                        primary_id_offset: offset,
                        secondary_id: 0,
                        entry_fields: [u32::from(*reversed), *piece, *count],
                        assumed_kind: None,
                    };
                    offset += 40;
                    entry
                })
                .collect();
            offset += 5;
            DesignProfileCurveLoop {
                outer: place == 0,
                entries,
            }
        })
        .collect();
    selection.groups[0].region = loops;
    selection.identity_end_offset = selection.lists_end().unwrap();
    selection
}

type GroupPick<'a> = (
    PlanarProfileRef,
    &'a [DesignConstructionOperandGroup],
    &'a [DesignProfileCurveSelection],
);

fn with_pick<T>(
    (curves, operand): (
        &[(u32, SketchCurveGeometry)],
        Option<DesignSketchProfileOperand>,
    ),
    (profile, groups, selections): GroupPick<'_>,
    run: impl FnOnce(&mut Extrusion<'_>, &ExtrudeBindInputs<'_>) -> T,
) -> (ProfileRef, bool, T) {
    let placements = [sketch_placement()];
    let id = crate::record_ids::neutral_spatial_sketch_id(&placements[0]);
    let entities: Vec<_> = curves
        .iter()
        .map(|(primary, geometry)| {
            SpatialSketchEntity::new(
                neutral_sketch_curve_id(&id, u64::from(*primary), 0),
                id.clone(),
                placed(geometry),
            )
        })
        .collect();
    let identities: Vec<_> = curves
        .iter()
        .map(|(primary, geometry)| identity(*primary, geometry.clone()))
        .collect();
    let spatial_sketches = [SpatialSketch {
        id,
        name: None,
        visible: None,
        profiles: Vec::new(),
        native_ref: None,
    }];
    let scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#10",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_profile: operand,
            ..DesignExtrudeScope::default()
        })),
        10,
    )
    .unwrap();
    let mut extrusion =
        crate::test_support::extrusion::new_body(&scope, ProfileRef::Planar(profile));
    let work = ProfileGeometryWork::new();
    let result = crate::test_support::with_decode_context(|ctx| {
        run(
            &mut extrusion,
            &ExtrudeBindInputs {
                groups: &[],
                members: &[],
                sketches: &[],
                curve_resolution: &SketchCurveSelectionResolution {
                    groups: &crate::design::scope_members::ScopeGroups::of(groups),
                    paths: EntitySelectionPathResolution {
                        operands: Operands::held(&[]),
                        profile_curves: selections,
                        placements: &placements,
                        curve_identities: &identities,
                        sketches: &[],
                        sketch_entities: &[],
                        spatial_sketches: &spatial_sketches,
                        spatial_sketch_entities: &entities,
                    },
                },
                resolution: ExtrudeProfileResolution {
                    entities: &[],
                    spatial_sketches: &spatial_sketches,
                    spatial_entities: &entities,
                    histories: &[],
                    scope_histories: &ScopeHistories::default(),
                    linear_tolerance: TOLERANCE,
                    angular_tolerance: 1.0e-9,
                    profile_work: &work,
                    ctx,
                },
            },
        )
    });
    (extrusion.profile, extrusion.inferred, result)
}

fn bound(regions: &[&[&[Member]]]) -> (ProfileRef, bool, Vec<LossNote>) {
    with_extrude(regions, |extrusion, inputs| {
        bind_extrude_profile_selections(
            std::slice::from_mut(extrusion),
            inputs,
            &cadmpeg_f3d_native::history_records::state_index::StateRowsStore::default(),
        )
        .unwrap()
    })
}

fn names_in_plane_curves(ring: &[Member]) -> bool {
    let (.., held) = with_extrude(&[&[ring]], |extrusion, inputs| {
        let paths = inputs.curve_resolution.paths;
        let sketch = crate::record_ids::neutral_spatial_sketch_id(&paths.placements[0]);
        let index = SketchCurveIndex::with_owners(paths.curve_identities);
        let pick = Pick::of_operand(
            native_stream(&extrusion.scope.id).unwrap(),
            extrusion.scope.extrude_profile().unwrap(),
            &sketch,
            inputs.curve_resolution,
        )
        .unwrap();
        InPlaneSketch::read(&pick, 0.0, inputs, &index)
            .unwrap()
            .unwrap()
            .holds_every_curve(&pick, &index)
    });
    held
}

/// Asserts that `profile` states exactly the curves `expected`, each whole or
/// with the ends of its piece.
#[track_caller]
fn assert_pieces(profile: &ProfileRef, expected: &[(u32, Option<[f64; 2]>)]) {
    let ProfileRef::SpatialSketchPieces { sketch, pieces } = profile else {
        panic!("pieces of curves: {profile:?}")
    };
    assert_eq!(pieces.len(), expected.len(), "{pieces:?}");
    for (primary, interval) in expected {
        let entity = neutral_sketch_curve_id(sketch, u64::from(*primary), 0);
        let piece = pieces
            .iter()
            .find(|piece| piece.entity == entity)
            .unwrap_or_else(|| panic!("no piece of curve {primary}: {pieces:?}"));
        match (piece.interval, interval) {
            (None, None) => {}
            (Some(found), Some(wanted)) => {
                for (found, wanted) in found.iter().zip(wanted) {
                    assert!(
                        (found.get() - wanted).abs() <= EPS_PARAMETER,
                        "curve {primary}: {found:?} against {wanted}"
                    );
                }
            }
            (found, wanted) => panic!("curve {primary}: {found:?} against {wanted:?}"),
        }
    }
}

#[test]
fn a_ring_of_pieces_states_the_pieces_around_its_region() {
    let (profile, inferred, losses) = bound(&[&[&LEFT_CELL]]);
    assert_pieces(
        &profile,
        &[
            (BOTTOM, Some([0.0, 4.0])),
            (POST, Some([2.0, 8.0])),
            (TOP, Some([6.0, 10.0])),
            (LEFT, None),
        ],
    );
    assert!(inferred, "the reading ignores the curve off the plane");
    let codes: Vec<_> = losses.iter().map(|loss| loss.code.clone()).collect();
    assert_eq!(
        codes,
        [F3dLossCode::FeatureSpatialProfileTransitionAssumed.kind()]
    );
}

/// The curves of the Sketch, each lifted by the height that `height` gives for
/// it.
fn lifted(height: impl Fn(u32) -> f64) -> Vec<(u32, SketchCurveGeometry)> {
    let mut curves = curves();
    for (primary, geometry) in &mut curves {
        let lift = |point: &mut FinitePoint3| {
            let held = point.get();
            *point = finite(held.x, held.y, held.z + height(*primary));
        };
        match geometry {
            SketchCurveGeometry::Line { start, end, .. } => {
                lift(start);
                lift(end);
            }
            SketchCurveGeometry::Arc { center, .. } => lift(center),
            _ => panic!("a line or a circle"),
        }
    }
    curves
}

#[test]
fn curves_in_a_plane_along_the_sketch_plane_bound_the_regions_there() {
    let bound_over = |curves: &[(u32, SketchCurveGeometry)]| {
        with_extrude_of(curves, &[&[&LEFT_CELL]], |extrusion, inputs| {
            bind_extrude_profile_selections(
                std::slice::from_mut(extrusion),
                inputs,
                &cadmpeg_f3d_native::history_records::state_index::StateRowsStore::default(),
            )
            .unwrap()
        })
    };
    let (flat, _, _) = bound(&[&[&LEFT_CELL]]);
    assert!(matches!(flat, ProfileRef::SpatialSketchPieces { .. }));
    let (raised, inferred, losses) = bound_over(&lifted(|_| -25.0));
    assert_eq!(raised, flat);
    assert!(inferred);
    let codes: Vec<_> = losses.iter().map(|loss| loss.code.clone()).collect();
    assert_eq!(
        codes,
        [F3dLossCode::FeatureSpatialProfileTransitionAssumed.kind()]
    );
    let (unlike, _, _) = bound_over(&lifted(|primary| if primary == POST { 3.0 } else { 5.0 }));
    assert!(matches!(unlike, ProfileRef::SpatialSketchSelection { .. }));
}

#[test]
fn circles_that_touch_divide_one_another() {
    let beside_ball = [
        (INNER, true, [2, 2]),
        (ACROSS, false, [2, 3]),
        (OUTER, false, [2, 2]),
        (BALL, true, [1, 2]),
    ];
    let (profile, _, _) = bound(&[&[&beside_ball]]);
    assert_pieces(
        &profile,
        &[
            (INNER, Some([(5.0_f64 / 17.0).acos(), FRAC_PI_2])),
            (
                ACROSS,
                Some([264.0_f64.sqrt() - 10.0, 504.0_f64.sqrt() - 10.0]),
            ),
            (OUTER, Some([(5.0_f64 / 23.0).acos(), FRAC_PI_2])),
            (BALL, Some([1.5 * PI, 2.5 * PI])),
        ],
    );
}

#[test]
fn a_curve_between_two_selected_regions_bounds_nothing() {
    let disc: [Member; 1] = [(DISC, true, [1, 1])];
    let (profile, _, _) = bound(&[&[&LEFT_CELL], &[&RIGHT_CELL, &disc]]);
    assert_pieces(
        &profile,
        &[
            (BOTTOM, None),
            (RIGHT, None),
            (TOP, None),
            (LEFT, None),
            (DISC, None),
        ],
    );
}

#[test]
fn a_ring_that_names_a_curve_off_the_plane_leaves_the_pick_native() {
    let mut ring = LEFT_CELL;
    ring[1] = (RAISED, false, [1, 1]);
    assert!(names_in_plane_curves(&LEFT_CELL));
    assert!(!names_in_plane_curves(&ring));
    let (profile, inferred, losses) = bound(&[&[&ring]]);
    assert!(matches!(profile, ProfileRef::SpatialSketchSelection { .. }));
    assert!(!inferred, "the pick stays native");
    let codes: Vec<_> = losses.iter().map(|loss| loss.code.clone()).collect();
    assert_eq!(codes, [F3dLossCode::FeatureProfileRegionUnresolved.kind()]);
}

#[test]
fn a_curve_that_the_sketch_lost_lies_on_no_other_plane() {
    const LOST: u32 = 90;
    let mut ring = LEFT_CELL;
    ring[3] = (LOST, false, [1, 1]);
    assert!(names_in_plane_curves(&ring));
    assert!(!names_in_plane_curves(&[(LOST, false, [1, 1])]));
}

#[test]
fn a_profile_group_states_pieces_of_in_plane_curves() {
    let (profile, inferred, losses) =
        with_group(&curves(), &[&[&LEFT_CELL]], |extrusion, inputs| {
            bind_extrude_profile_selections(
                std::slice::from_mut(extrusion),
                inputs,
                &cadmpeg_f3d_native::history_records::state_index::StateRowsStore::default(),
            )
            .unwrap()
        });
    assert_pieces(
        &profile,
        &[
            (BOTTOM, Some([0.0, 4.0])),
            (POST, Some([2.0, 8.0])),
            (TOP, Some([6.0, 10.0])),
            (LEFT, None),
        ],
    );
    assert!(inferred);
    let has = |code: F3dLossCode| losses.iter().any(|loss| loss.code == code.kind());
    assert!(has(F3dLossCode::FeatureSpatialProfileTransitionAssumed));
    assert!(!has(F3dLossCode::FeatureProfileRegionUnresolved));
}

#[test]
fn a_profile_group_states_the_hole_of_its_region() {
    let mut undivided = curves();
    undivided.retain(|(primary, _)| *primary != POST);
    let outer = [BOTTOM, RIGHT, TOP, LEFT].map(|curve| (curve, false, [1, 1]));
    let disc = [(DISC, true, [1, 1])];
    let (profile, ..) = with_group(&undivided, &[&[&outer, &disc]], |extrusion, inputs| {
        bind_extrude_profile_selections(
            std::slice::from_mut(extrusion),
            inputs,
            &cadmpeg_f3d_native::history_records::state_index::StateRowsStore::default(),
        )
        .unwrap()
    });
    assert_pieces(
        &profile,
        &[BOTTOM, RIGHT, TOP, LEFT, DISC].map(|curve| (curve, None)),
    );
}

#[test]
fn a_profile_group_with_a_curve_off_the_plane_stays_native() {
    let mut ring = LEFT_CELL;
    ring[1] = (RAISED, false, [1, 1]);
    let (profile, inferred, losses) = with_group(&curves(), &[&[&ring]], |extrusion, inputs| {
        bind_extrude_profile_selections(
            std::slice::from_mut(extrusion),
            inputs,
            &cadmpeg_f3d_native::history_records::state_index::StateRowsStore::default(),
        )
        .unwrap()
    });
    assert!(matches!(
        profile,
        ProfileRef::Planar(PlanarProfileRef::Native(_))
    ));
    assert!(!inferred);
    let codes: Vec<_> = losses.iter().map(|loss| loss.code.clone()).collect();
    assert_eq!(codes, [F3dLossCode::FeatureProfileRegionUnresolved.kind()]);
}

#[test]
fn a_piece_of_an_arc_takes_the_stored_angles_of_the_arc() {
    let (right, top, left) = (
        Point2::new(2.0, 0.0),
        Point2::new(0.0, 2.0),
        Point2::new(-2.0, 0.0),
    );
    for (up, stored, ends, expected) in [
        (1.0, [0.0, TAU], [right, top], [0.0, FRAC_PI_2]),
        (1.0, [0.0, TAU], [left, right], [PI, TAU]),
        (1.0, [FRAC_PI_2, TAU], [top, left], [FRAC_PI_2, PI]),
        // About a normal against the Sketch normal the angles run clockwise.
        (-1.0, [0.0, TAU], [right, top], [1.5 * PI, TAU]),
    ] {
        let curve = arc([0.0, 0.0], 2.0, up, stored);
        let found = interval(&curve, ends).unwrap();
        for (found, wanted) in found.iter().zip(expected) {
            assert!(
                (found.get() - wanted).abs() <= EPS_PARAMETER,
                "{found:?} against {wanted}"
            );
        }
    }
}
