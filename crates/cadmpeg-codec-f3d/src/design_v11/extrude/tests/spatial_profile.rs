// SPDX-License-Identifier: Apache-2.0
//! The profile and the direction of an extrusion of a spatial sketch.

use super::*;
use cadmpeg_ir::design::ids::SpatialSketchEntityId;
use cadmpeg_ir::design::ops::sketch::{SpatialCurve, SpatialSketch};

use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};

fn over_spatial_sketch(reversed: bool) -> (Document, SpatialSketchEntityId) {
    let distance = if reversed { -8.0 } else { 8.0 };
    let document = length(over_face(DISTANCE, UP, false), "AlongDistance", distance);
    with_spatial_point(document, 1.0)
}

fn with_spatial_point(mut document: Document, height: f64) -> (Document, SpatialSketchEntityId) {
    let sketch =
        crate::record_ids::neutral_spatial_sketch_id(&document.records.design_sketch_placements[0]);
    let edge = SpatialSketchEntityId::mint("f3d:model:spatial-sketch-entity#edge").unwrap();
    document.sketches.spatial = vec![SpatialSketch {
        id: sketch.clone(),
        owner: document.id(),
        name: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
    }];
    document.sketches.spatial_entities = vec![SketchEntity {
        id: edge.clone(),
        sketch,
        definition: EntityDefinition::Free(SpatialCurve::Point(
            FinitePoint3::new(Point3::new(0.0, 0.0, height)).unwrap(),
        )),
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
    }];
    (document, edge)
}

#[test]
fn the_curves_of_a_spatial_sketch_travel_along_the_normal_of_its_plane() {
    for (reversed, sign) in [(false, 1.0), (true, -1.0)] {
        let (mut document, edge) = over_spatial_sketch(reversed);
        document.records.design_parameter_scopes[0].swept_selection = Some(DesignSweptSelection {
            profile: Some(DesignSelectedProfile::SpatialEntities(vec![edge.clone()])),
            ..DesignSweptSelection::default()
        });
        let stated = document.stated();
        let extrude = extrude(&stated);
        let Picks::Named(picks) = &extrude.profile.picks else {
            panic!("named picks")
        };
        let [pick] = picks.as_slice() else {
            panic!("one curve")
        };
        assert_eq!(pick.target, PickTarget::SpatialSketchEntity(edge));
        let Some(ExtrudeDirection::Along {
            direction,
            lengths_along_normal: None,
        }) = &extrude.direction
        else {
            panic!("a fixed direction: {:?}", extrude.direction)
        };
        assert!(direction.inputs.is_empty());
        let resolved = direction.resolved.unwrap();
        assert_eq!(resolved.as_raw().z.to_bits(), f64::to_bits(sign));
    }
}

#[test]
fn a_target_lies_on_its_side_of_the_curves_of_a_spatial_sketch() {
    let form = to(DesignExtrudeExtent::OneSidedToFace);
    for (height, sign) in [(3.0, 1.0), (12.0, -1.0)] {
        let target = over_face_at(8.0, form, UP, false).groups([end(1, 120, 121)]);
        let (mut document, edge) = with_spatial_point(target, height);
        document.records.design_parameter_scopes[0].swept_selection = Some(DesignSweptSelection {
            profile: Some(DesignSelectedProfile::SpatialEntities(vec![edge])),
            ..DesignSweptSelection::default()
        });
        let stated = document.stated();
        let Some(ExtrudeDirection::Along { direction, .. }) = &extrude(&stated).direction else {
            panic!("a fixed direction: {:?}", extrude(&stated).direction)
        };
        let resolved = direction.resolved.unwrap();
        assert_eq!(
            resolved.as_raw().z.to_bits(),
            f64::to_bits(sign),
            "{height}"
        );
        assert!(!stated.noted(F3dLossCode::FeatureExtrudeTargetDirectionAssumed));
    }
}

#[test]
fn an_unresolved_profile_is_a_native_pick_within_its_spatial_sketch() {
    let (document, _) = over_spatial_sketch(true);
    let within = NativeOwner::SpatialSketch(document.sketches.spatial[0].id.clone());
    let stated = document.stated();
    assert_eq!(names(&extrude(&stated).profile), [101]);
    let Picks::Named(picks) = &extrude(&stated).profile.picks else {
        panic!("named picks")
    };
    assert_eq!(
        picks.as_slice()[0].target,
        PickTarget::Native {
            within: Some(within)
        }
    );
    assert_eq!(reversed(&stated), Some(true));
}

#[test]
fn the_unresolved_profile_of_an_emboss_names_no_spatial_sketch() {
    let (extruded, _) = over_spatial_sketch(true);
    let operand = extruded.records.design_parameter_scopes[0]
        .extrude_profile()
        .cloned();
    let mut scope = crate::design_v11::body::tests::scope(DesignFeatureKind::Emboss);
    crate::test_support::read_emboss_construction(&mut scope, [1, 0]);
    let DesignScopePayloadMut::Emboss(Some(construction)) = scope.payload_mut() else {
        panic!("an emboss construction")
    };
    construction.sketch_profile = operand;
    let mut document = Document::new([scope]).groups([
        group(0, 41, &[101], DesignOperandRole::PROFILE),
        group(2, 48, &[51], DesignOperandRole::ROLE_0X10),
    ]);
    document.records.design_sketch_placements = extruded.records.design_sketch_placements;
    document.sketches = extruded.sketches;
    let stated = document.stated();
    let FeatureOperation::Emboss(emboss) = &stated.operation else {
        panic!("expected an emboss")
    };
    assert_eq!(names(&emboss.profile), [101]);
    let Picks::Named(picks) = &emboss.profile.picks else {
        panic!("named picks")
    };
    assert_eq!(
        picks.as_slice()[0].target,
        PickTarget::Native { within: None }
    );
}

#[test]
fn a_piece_of_a_spatial_curve_is_a_pick_with_its_interval() {
    use cadmpeg_f3d_native::records::feature::swept_selection::DesignSpatialProfilePiece;
    use cadmpeg_ir::design::selection::PickDomain;
    use cadmpeg_ir::scalar::FiniteReal;
    let (mut document, edge) = over_spatial_sketch(false);
    let [start, end] = [2.0, 8.0].map(|value| FiniteReal::new(value).unwrap());
    document.records.design_parameter_scopes[0].swept_selection = Some(DesignSweptSelection {
        profile: Some(DesignSelectedProfile::SpatialPieces(vec![
            DesignSpatialProfilePiece {
                entity: edge.clone(),
                interval: Some([start, end]),
            },
        ])),
        ..DesignSweptSelection::default()
    });
    let stated = document.stated();
    let Picks::Named(picks) = &extrude(&stated).profile.picks else {
        panic!("named picks")
    };
    let [pick] = picks.as_slice() else {
        panic!("one curve")
    };
    assert_eq!(pick.target, PickTarget::SpatialSketchEntity(edge));
    assert_eq!(pick.domain, Some(PickDomain::EdgeInterval { start, end }));
}
