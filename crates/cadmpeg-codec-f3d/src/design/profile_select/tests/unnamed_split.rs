// SPDX-License-Identifier: Apache-2.0
//! Two selected regions, each split by a curve that the selection omits.

use crate::design::scope_histories::ScopeHistories;
use crate::design::scope_members::Operands;

use crate::design::extrude_travel::TravelSides;
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::{
    bind_extrude_profile_selections, EntitySelectionPathResolution, ExtrudeBindInputs,
    ExtrudeProfileResolution, SketchCurveSelectionResolution,
};
use crate::design::profiles::{PlanarProfileRef, ProfileRef, SketchProfileRegion};
use crate::design::sketches::SketchEntity;
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::{distance, extrusion, travel};
use crate::test_support::region_selection::{fixture_with_pieces, line};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_ir::report::loss::LossNote;

const RECTANGLE_CURVES: usize = 5;

fn bind(chord_marker: u8) -> (ProfileRef, Vec<LossNote>, Vec<SketchEntity>) {
    let mut geometry = Vec::new();
    let mut members = Vec::new();
    for (rectangle, left) in [0.0, 6.0].into_iter().enumerate() {
        let corners = [
            (left, 0.0),
            (left + 4.0, 0.0),
            (left + 4.0, 2.0),
            (left, 2.0),
        ];
        for side in 0..4 {
            geometry.push(line(corners[side], corners[(side + 1) % 4]));
            let primary = u32::try_from(rectangle * RECTANGLE_CURVES + side + 1).unwrap();
            members.push((primary, false, [1, 1]));
        }
        geometry.push(line((left + 2.0, 0.0), (left + 2.0, 2.0)));
    }
    let (sketch, mut entities, mut curves, scope) = fixture_with_pieces(geometry, &[], &members);
    for (index, (entity, curve)) in entities.iter_mut().zip(&mut curves).enumerate() {
        let chord = index % RECTANGLE_CURVES == RECTANGLE_CURVES - 1;
        curve.tail_marker = Some(if chord { chord_marker } else { 0 });
        *entity = entity.clone().with_native_ref(Some(curve.id.clone()));
    }
    let mut draft = scope.into_draft();
    let DesignScopePayload::Extrude(Some(extrude)) = &mut draft.payload else {
        panic!("extrude scope")
    };
    let regions = &mut extrude
        .extrude_profile
        .as_mut()
        .and_then(|operand| operand.region_selection.as_mut())
        .expect("region selection")
        .regions;
    let mut second = regions[0].clone();
    second.members = regions[0].members.split_off(4);
    second.region_ordinal = 1;
    regions.push(second);
    let scope = DesignParameterScope::try_new(draft).unwrap();
    let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
    let travel = travel(
        DesignExtrudeOperation::NewBody,
        TravelSides::One(distance(3.0)),
    );
    let mut extrusion = extrusion(&scope, profile, travel);
    let work = ProfileGeometryWork::new();
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_extrude_profile_selections(
            std::slice::from_mut(&mut extrusion),
            &ExtrudeBindInputs {
                groups: &[],
                members: &[],
                sketches: std::slice::from_ref(&sketch),
                curve_resolution: &SketchCurveSelectionResolution {
                    groups: &crate::design::scope_members::ScopeGroups::of(&[]),
                    paths: EntitySelectionPathResolution {
                        operands: Operands::held(&[]),
                        profile_curves: &[],
                        placements: &[],
                        curve_identities: &curves,
                        sketches: std::slice::from_ref(&sketch),
                        sketch_entities: &entities,
                        spatial_sketches: &[],
                        spatial_sketch_entities: &[],
                    },
                },
                resolution: ExtrudeProfileResolution {
                    entities: &entities,
                    spatial_sketches: &[],
                    spatial_entities: &[],
                    histories: &[],
                    scope_histories: &ScopeHistories::default(),
                    linear_tolerance: 1.0e-7,
                    angular_tolerance: 1.0e-9,
                    profile_work: &work,
                    ctx,
                },
            },
            &cadmpeg_f3d_native::history_records::state_index::StateRowsStore::default(),
        )
    })
    .unwrap();
    let profile = extrusion.profile;
    (profile, losses, entities)
}

#[test]
fn two_named_rings_omit_the_unnamed_chords_with_one_loss() {
    let (profile, losses, entities) = bind(1);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = profile else {
        panic!("named rectangles")
    };
    assert_eq!(regions.len(), 2);
    for first in [0, RECTANGLE_CURVES] {
        assert!(regions.iter().any(|region| {
            let SketchProfileRegion::Trimmed {
                outer_boundary,
                hole_boundaries,
            } = region
            else {
                return false;
            };
            hole_boundaries.is_empty()
                && outer_boundary.len() == 4
                && (first..first + 4).all(|side| {
                    outer_boundary
                        .iter()
                        .any(|use_| &use_.entity == entities[side].id())
                })
        }));
    }
    let [loss] = losses.as_slice() else {
        panic!("expected one loss, got {losses:?}")
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureProfileUnnamedSplitIgnored.kind()
    );
    let stream =
        cadmpeg_f3d_native::ids::native_stream("f3d:Design/BulkStream.dat:scope#10").unwrap();
    let feature = cadmpeg_f3d_native::ids::neutral_feature_id_parts(stream, "Extrude", 1, 10);
    assert!(loss.message.contains(feature.as_str()), "{}", loss.message);
}

#[test]
fn a_chord_without_the_unnamed_marker_is_not_omitted() {
    let (profile, losses, _) = bind(0);
    assert!(matches!(
        profile,
        ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
    ));
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::FeatureProfileUnnamedSplitIgnored.kind()));
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureProfileRegionUnresolved.kind()));
}
