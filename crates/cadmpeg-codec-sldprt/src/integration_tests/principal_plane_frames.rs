// SPDX-License-Identifier: Apache-2.0

use crate::history::project::project_features;
use crate::records::FeatureInputLane;
use crate::resolved_features::curves::lane_sketch_plane_frames;
use crate::resolved_features::datums::{Plane, PlaneFace, PlaneFaceIdentity};
use crate::resolved_features::holes::coplanar_plane_frames;
use crate::test_support::datums::{frame, history, placed, plane_record};
use cadmpeg_ir::features::datums::DatumPlaneReference;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation, PrincipalPlane};
use cadmpeg_ir::math::{Point3, Vector3};

fn front_offset_pair(distance: f64) {
    let principal = plane_record("sldprt:history:feature#0:front", 2, 0, None);
    let d1 = format!("{distance}mm");
    let offset = plane_record("sldprt:history:feature#0:offset", 7, 1, Some(&d1));
    let histories = [history(vec![principal, offset])];
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: Vec::new().into(),
        classes: Vec::new(),
        names: Vec::new(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    for explicit_reference in [false, true] {
        let plane = Plane {
            frame: Some(frame(
                [0.0, 0.0, distance],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
            )),
            source: explicit_reference.then(|| histories[0].features[0].id.clone()),
            ..Plane::default()
        };
        let datums = placed(&histories, [("sldprt:history:feature#0:offset", plane)]);
        let features = project_features(&histories, &datums).expect("synthetic history");
        assert!(matches!(
            features[0].evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::DatumPrincipalPlane {
                plane: PrincipalPlane::Front,
            })
        ));
        assert!(matches!(
            features[1].evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
                reference: Some(DatumPlaneReference::Feature { feature }),
                distance: actual,
            }) if feature == &features[0].id && actual.get() == distance
        ));
        let frames = lane_sketch_plane_frames(
            &crate::test_support::design_read::nodes(&features),
            &histories,
            &lane,
        );
        let front = frames.get(&2).expect("Front sketch frame").as_tuple();
        let offset = frames.get(&7).expect("offset sketch frame").as_tuple();
        assert_eq!(front.0, Point3::new(0.0, 0.0, 0.0));
        assert_eq!(front.1, Vector3::new(0.0, 0.0, 1.0));
        assert_eq!(offset.1, Vector3::new(0.0, 0.0, 1.0));
        assert_eq!(offset.2, Vector3::new(1.0, 0.0, 0.0));
        assert_eq!(offset.0, Point3::new(0.0, 0.0, distance));
        assert_eq!(front.1.dot(offset.1), 1.0);
        let translated_front = (front.0.translated(front.1, distance), front.1, front.2);
        let opposite = (Point3::new(0.0, 0.0, -distance), front.1, front.2);
        assert!(coplanar_plane_frames(translated_front, offset));
        assert!(!coplanar_plane_frames(opposite, offset));
    }
}

#[test]
fn front_datum_offset_matches_translated_front_sketch_plane() {
    front_offset_pair(6.0);
}

#[test]
fn negative_front_datum_offset_matches_opposite_side() {
    front_offset_pair(-6.0);
}

#[test]
fn serialized_support_offset_preserves_model_frame_and_polarity() {
    for distance in [-6.0, 6.0] {
        let front = plane_record("sldprt:history:feature#0:front", 2, 0, None);
        let d1 = format!("{distance}mm");
        let offset = plane_record("sldprt:history:feature#0:offset", 7, 1, Some(&d1));
        let top = plane_record("sldprt:history:feature#0:top", 3, 2, None);
        let right = plane_record("sldprt:history:feature#0:right", 4, 3, None);
        let plane = Plane {
            frame: Some(frame(
                [0.0, distance, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0],
            )),
            support: Some(frame([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0])),
            source: Some(top.id.clone()),
            ..Plane::default()
        };
        let histories = [history(vec![front, offset, top, right])];
        let datums = placed(&histories, [("sldprt:history:feature#0:offset", plane)]);
        let features =
            project_features(&histories, &datums).expect("synthetic serialized support frame");
        // The stored source frame is the Top frame the reference names.
        assert!(matches!(
            features[1].evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
                reference: Some(DatumPlaneReference::Feature { feature }),
                distance: actual,
            }) if actual.get() == distance && feature == &features[2].id
        ));
        assert_eq!(
            features[1].dependencies.as_slice(),
            std::slice::from_ref(&features[2].id)
        );
        let lane = FeatureInputLane {
            id: "lane".into(),
            configuration: None,
            native_payload: Vec::new().into(),
            classes: Vec::new(),
            names: Vec::new(),
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        };
        let frames = lane_sketch_plane_frames(
            &crate::test_support::design_read::nodes(&features),
            &histories,
            &lane,
        );
        let result = frames
            .get(&7)
            .expect("resolved support offset frame")
            .as_tuple();
        let expected = (
            Point3::new(0.0, distance, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        assert_eq!(result, expected);
        assert!(coplanar_plane_frames(result, expected));
        let front = frames.get(&2).expect("Front frame").as_tuple();
        let front_offset = (front.0.translated(front.1, distance), front.1, front.2);
        assert!(!coplanar_plane_frames(result, front_offset));
        let mirrored = (Point3::new(0.0, -distance, 0.0), result.1, result.2);
        assert!(!coplanar_plane_frames(result, mirrored));
    }
}

/// The distance of an offset plane at `D1 = 6mm` after the three principal
/// planes, whose object stores `plane`, and the codes of the losses it states.
fn offset_plane_stating(plane: Plane) -> (f64, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let histories = [history(vec![
        plane_record("sldprt:history:feature#0:front", 2, 0, None),
        plane_record("sldprt:history:feature#0:top", 3, 1, None),
        plane_record("sldprt:history:feature#0:right", 4, 2, None),
        plane_record("sldprt:history:feature#0:offset", 7, 3, Some("6mm")),
    ])];
    let datums = placed(&histories, [("sldprt:history:feature#0:offset", plane)]);
    let features = project_features(&histories, &datums).expect("synthetic offset plane");
    let FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane { distance, .. }) =
        features[3].evaluation.definition()
    else {
        panic!("offset plane");
    };
    (
        distance.get(),
        datums
            .offset_sides
            .losses()
            .into_iter()
            .map(|loss| loss.code)
            .collect(),
    )
}

/// A plane that names the Front plane and stores a frame parallel to it at
/// `origin`.
fn offset_from_front(origin: [f64; 3]) -> Plane {
    Plane {
        frame: Some(frame(origin, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])),
        source: Some("sldprt:history:feature#0:front".into()),
        ..Plane::default()
    }
}

/// An offset plane whose only stored frame is its source plane's frame states
/// no side: the projection keeps its `D1` and reports the assumption.
#[test]
fn offset_plane_without_a_side_stating_frame_reports_its_side() {
    let (distance, codes) = offset_plane_stating(offset_from_front([0.0, 0.0, 0.0]));
    assert_eq!(distance, 6.0);
    let kind = crate::loss::SldprtLossCode::FeatureOffsetPlaneSideAssumed.kind();
    assert_eq!(
        codes.iter().filter(|code| **code == kind).count(),
        1,
        "{codes:?}"
    );
}

/// An offset plane from a legacy face alias whose face plane the decoder does
/// not read states no side, whatever side its plane-data point lies on: the
/// projection keeps its `D1` and reports the assumption.
#[test]
fn offset_plane_from_a_face_with_an_unread_plane_reports_its_side() {
    let (distance, codes) = offset_plane_stating(Plane {
        head: Some((Point3::new(0.0, 0.0, -6.0), Vector3::new(0.0, 0.0, 1.0))),
        face: Some(PlaneFace {
            lane: "lane".into(),
            at: 120,
            identity: PlaneFaceIdentity::Alias {
                identity: 0x4c41_ac95,
                owner: 31,
            },
        }),
        ..Plane::default()
    });
    assert_eq!(distance, 6.0);
    let kind = crate::loss::SldprtLossCode::FeatureOffsetPlaneSideAssumed.kind();
    assert_eq!(
        codes.iter().filter(|code| **code == kind).count(),
        1,
        "{codes:?}"
    );
}

/// An offset plane whose stored frame lies parallel to its source plane at
/// another distance than `D1` keeps its `D1`, and the projection names the
/// disagreement instead of a side assumption.
#[test]
fn offset_plane_whose_stored_frame_contradicts_it_reports_the_conflict() {
    let (distance, codes) = offset_plane_stating(offset_from_front([0.0, 0.0, 9.0]));
    assert_eq!(distance, 6.0);
    let conflict = crate::loss::SldprtLossCode::FeatureOffsetPlaneFrameConflict.kind();
    let side = crate::loss::SldprtLossCode::FeatureOffsetPlaneSideAssumed.kind();
    assert_eq!(
        codes.iter().filter(|code| **code == conflict).count(),
        1,
        "{codes:?}"
    );
    assert!(!codes.contains(&side), "{codes:?}");
}

/// A stored frame parallel to the source plane at `D1` states the side even
/// when its origin lies elsewhere in the offset plane: the plane is the same.
#[test]
fn offset_plane_frame_displaced_within_its_plane_states_the_side() {
    let (distance, codes) = offset_plane_stating(offset_from_front([3.0, -2.0, -6.0]));
    assert_eq!(distance, -6.0);
    for code in [
        crate::loss::SldprtLossCode::FeatureOffsetPlaneFrameConflict.kind(),
        crate::loss::SldprtLossCode::FeatureOffsetPlaneSideAssumed.kind(),
    ] {
        assert!(!codes.contains(&code), "{codes:?}");
    }
}

/// A plane whose distance is the `D1` display is named under
/// `feature.offset-plane-distance-displayed`.
#[test]
fn offset_plane_with_a_displayed_distance_names_it() {
    let (distance, codes) = offset_plane_stating(Plane {
        d1: cadmpeg_ir::scalar::Length::new(6.0),
        displayed: true,
        ..offset_from_front([0.0, 0.0, 6.0])
    });
    assert_eq!(distance, 6.0);
    let displayed = crate::loss::SldprtLossCode::FeatureOffsetPlaneDistanceDisplayed.kind();
    assert_eq!(
        codes.iter().filter(|code| **code == displayed).count(),
        1,
        "{codes:?}"
    );
}
