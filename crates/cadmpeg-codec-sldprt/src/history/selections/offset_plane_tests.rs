// SPDX-License-Identifier: Apache-2.0
//! The v10 copies of offset reference planes, and the faces they are offset from.

use crate::history::bind::order_features_for_regeneration;
use crate::history::project::project_features;
use crate::history::selections::resolve_offset_plane_face_selection;
use crate::history::selections::resolve_planar_face_selection;
use crate::history::selections::FaceSelectionContext;
use crate::history::selections::SurfaceSelectionFaceBindings;
use crate::resolved_features::datums::{Plane, PlaneFace, PlaneFaceIdentity};
use crate::test_support::datums::{frame, history, placed, plane_record, storing};
use cadmpeg_ir::features::datums::DatumPlaneReference;
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::features::FeatureDefinition;
use cadmpeg_ir::features::FeatureOperation;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::topology::Face;
use std::collections::HashMap;

fn with_test_ctx<T>(run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T) -> T {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[0], &arena, &policy)
        .expect("test decode context");
    run(&ctx)
}

/// The v10 copy of an offset plane at 6 mm from the plane after it, which it
/// names: it is offset from that plane, depends on it, and regenerates after
/// it.
fn assert_regenerates_after_the_later_plane_it_names(source: u32, stored: Plane, named: Plane) {
    let histories = [history(vec![
        plane_record("offset", 35, 0, Some("6mm")),
        plane_record("named", source, 1, None),
    ])];
    let stored = Plane {
        source: Some("named".into()),
        ..stored
    };
    let datums = placed(&histories, [("offset", stored), ("named", named)]);
    let mut projected = project_features(&histories, &datums).unwrap();
    assert!(matches!(
        projected[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: Some(DatumPlaneReference::Feature { feature }),
            distance,
        }) if *feature == projected[1].id && distance.get() == 6.0
    ));
    assert_eq!(
        projected[0].dependencies.as_slice(),
        [projected[1].id.clone()]
    );
    assert!(
        with_test_ctx(|ctx| order_features_for_regeneration(ctx, &mut projected))
            .expect("test feature ordering")
    );
    assert_eq!(projected[1].ordinal, 0);
    assert_eq!(projected[0].ordinal, 1);
}

#[test]
fn explicit_offset_plane_reference_orders_a_later_serialized_principal_first() {
    assert_regenerates_after_the_later_plane_it_names(
        4,
        storing(frame([6.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0])),
        Plane::default(),
    );
}

#[test]
fn explicit_principal_reference_survives_a_coincident_result_frame() {
    assert_regenerates_after_the_later_plane_it_names(
        2,
        storing(frame([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])),
        Plane::default(),
    );
}

#[test]
fn explicit_offset_plane_reference_orders_a_later_derived_plane_first() {
    assert_regenerates_after_the_later_plane_it_names(
        40,
        storing(frame([6.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])),
        storing(frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])),
    );
}

#[test]
fn native_face_offset_reference_uses_identity_without_a_duplicate_frame() {
    for (identity, native) in [
        (
            PlaneFaceIdentity::Alias {
                identity: 0x4c41_ac95,
                owner: 31,
            },
            "sldprt:feature-input:legacy-face-alias#lane:120:1279372437:31",
        ),
        (
            PlaneFaceIdentity::Components(vec![630_506_365, 7]),
            "sldprt:feature-input:surface-component-ids#lane:120:630506365,7",
        ),
    ] {
        let histories = [history(vec![plane_record("offset", 35, 0, Some("40mm"))])];
        let plane = Plane {
            face: Some(PlaneFace {
                lane: "lane".into(),
                at: 120,
                identity,
            }),
            ..storing(frame([0.0, 0.0, 210.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]))
        };
        let datums = placed(&histories, [("offset", plane)]);
        let projected = project_features(&histories, &datums).unwrap();
        assert_eq!(
            projected[0].evaluation.definition(),
            &FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
                reference: Some(DatumPlaneReference::Face {
                    face: FaceSelection::Native(native.into()),
                }),
                distance: Length::new(40.0).unwrap(),
            })
        );
    }
}

#[test]
fn planar_face_reference_requires_one_coincident_face() {
    let surface = Surface {
        id: cadmpeg_ir::ids::SurfaceId::mint("test:model:entity#surface")
            .expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 12.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        source_object: None,
        native_ref: None,
    };
    let face = Face {
        id: cadmpeg_ir::ids::FaceId::mint("test:model:entity#face").expect("identity grammar"),
        shell: cadmpeg_ir::ids::ShellId::mint("test:model:entity#shell").expect("identity grammar"),
        surface: surface.id.clone(),
        sense: cadmpeg_ir::topology::Sense::Forward,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
        name: None,
        color: None,
        tolerance: None,
        native_ref: None,
    };
    let surfaces = HashMap::from([(&surface.id, &surface)]);
    let mut selection = FaceSelection::Unresolved;
    resolve_planar_face_selection(
        &mut selection,
        Point3::new(5.0, -3.0, 12.0),
        Vector3::new(0.0, 0.0, -1.0),
        std::slice::from_ref(&face),
        &surfaces,
    );
    assert_eq!(selection, FaceSelection::Faces(vec![face.id.clone()]));

    let mut native = FaceSelection::Native("component-path".into());
    resolve_planar_face_selection(
        &mut native,
        Point3::new(5.0, -3.0, 12.0),
        Vector3::new(0.0, 0.0, -1.0),
        std::slice::from_ref(&face),
        &surfaces,
    );
    assert_eq!(
        native,
        FaceSelection::Resolved {
            faces: vec![face.id.clone()],
            native: "component-path".into(),
        }
    );

    let mut duplicate = face.clone();
    duplicate.id =
        cadmpeg_ir::ids::FaceId::mint("test:model:entity#duplicate").expect("identity grammar");
    let mut ambiguous = FaceSelection::Unresolved;
    resolve_planar_face_selection(
        &mut ambiguous,
        Point3::new(0.0, 0.0, 12.0),
        Vector3::new(0.0, 0.0, 1.0),
        &[face.clone(), duplicate.clone()],
        &surfaces,
    );
    assert_eq!(ambiguous, FaceSelection::Unresolved);

    let mut split = FaceSelection::Native("historical-face".into());
    resolve_planar_face_selection(
        &mut split,
        Point3::new(0.0, 0.0, 12.0),
        Vector3::new(0.0, 0.0, 1.0),
        &[face.clone(), duplicate.clone()],
        &surfaces,
    );
    assert_eq!(
        split,
        FaceSelection::Resolved {
            faces: vec![face.id, duplicate.id],
            native: "historical-face".into(),
        }
    );
}

#[test]
fn offset_plane_face_reference_does_not_mirror_the_serialized_origin() {
    let surface = Surface {
        id: cadmpeg_ir::ids::SurfaceId::mint("test:model:entity#surface")
            .expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, -5.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        source_object: None,
        native_ref: None,
    };
    let face = Face {
        id: cadmpeg_ir::ids::FaceId::mint("test:model:entity#face").expect("identity grammar"),
        shell: cadmpeg_ir::ids::ShellId::mint("test:model:entity#shell").expect("identity grammar"),
        surface: surface.id.clone(),
        sense: cadmpeg_ir::topology::Sense::Forward,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
        name: None,
        color: None,
        tolerance: None,
        native_ref: None,
    };
    let surfaces = HashMap::from([(&surface.id, &surface)]);
    let mut selection = FaceSelection::Native("component-path".into());
    let origin = Point3::new(0.0, 0.0, 5.0);
    let face_ids = HashMap::new();
    let surface_selection_faces = SurfaceSelectionFaceBindings::new();
    let face_selection_context = FaceSelectionContext {
        ids: &face_ids,
        feature_ref: None,
        surface_selection_faces: &surface_selection_faces,
    };

    resolve_offset_plane_face_selection(
        &mut selection,
        origin,
        Vector3::new(0.0, 0.0, 1.0),
        &face_selection_context,
        std::slice::from_ref(&face),
        &surfaces,
    );

    assert_eq!(origin, Point3::new(0.0, 0.0, 5.0));
    assert_eq!(selection, FaceSelection::Native("component-path".into()));
}
