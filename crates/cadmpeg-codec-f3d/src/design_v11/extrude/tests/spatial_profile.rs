// SPDX-License-Identifier: Apache-2.0
//! The profile and the direction of an extrusion of a spatial sketch.

use super::*;
use cadmpeg_ir::design::ids::SpatialSketchEntityId;
use cadmpeg_ir::design::ops::sketch::{SpatialCurve, SpatialSketch};

/// An extrusion whose profile operand names a spatial sketch with the entity
/// `edge`, and the id of that entity.
fn over_spatial_sketch(reversed: bool) -> (Document, SpatialSketchEntityId) {
    let form = Form {
        reversed,
        ..DISTANCE
    };
    let mut document = length(over_face(form, UP, false), "AlongDistance", 8.0);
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
            FinitePoint3::new(Point3::new(0.0, 0.0, 1.0)).unwrap(),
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
