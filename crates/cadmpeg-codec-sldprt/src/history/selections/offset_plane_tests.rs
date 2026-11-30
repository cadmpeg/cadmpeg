// SPDX-License-Identifier: Apache-2.0
//! Offset reference planes: the plane each is offset from, and its v10 copy.

use crate::history::bind::order_features_for_regeneration;
use crate::history::project::project_features;
use crate::history::selections::resolve_offset_plane_face_selection;
use crate::history::selections::resolve_planar_face_selection;
use crate::history::selections::FaceSelectionContext;
use crate::history::selections::SurfaceSelectionFaceBindings;
use crate::records::Feature;
use crate::resolved_features::datums::{
    Datums, Offset, OffsetReference, Plane, PlaneFace, PlaneFaceIdentity, PlaneFrame,
};
use crate::test_support::datums::{frame, history, placed, plane_record};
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

/// A plane whose object stores the frame `stored`.
fn storing(stored: PlaneFrame) -> Plane {
    Plane {
        frame: Some(stored),
        ..Plane::default()
    }
}

/// The datums of the planes `records` that store `planes`.
fn read<const N: usize>(records: Vec<Feature>, planes: [(&str, Plane); N]) -> Datums {
    placed(&[history(records)], planes)
}

fn offset_from(plane: &str, distance: f64) -> Offset {
    Offset {
        distance: Length::new(distance).unwrap(),
        reference: Some(OffsetReference::Plane(plane.into())),
    }
}

const ORIGIN: [f64; 3] = [0.0; 3];
const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];
const BACK: [f64; 3] = [0.0, 0.0, -1.0];

#[test]
fn offset_plane_frame_resolves_one_preceding_parallel_plane() {
    let datums = read(
        vec![
            plane_record("reference", 30, 0, None),
            plane_record("offset", 31, 1, Some("6mm")),
        ],
        [
            ("reference", storing(frame(ORIGIN, X, BACK))),
            ("offset", storing(frame([6.0, 0.0, 0.0], X, Z))),
        ],
    );
    assert_eq!(datums.offsets["offset"], offset_from("reference", 6.0));
}

/// A plane at 6 mm whose object names a plane that the part does not hold and
/// stores the frame of that plane beside its own.
fn offset_with_support() -> Plane {
    Plane {
        source: Some("missing".into()),
        support: Some(frame(ORIGIN, X, BACK)),
        ..storing(frame([6.0, 0.0, 0.0], X, BACK))
    }
}

#[test]
fn unresolved_face_frame_resolves_one_preceding_parallel_plane() {
    let datums = read(
        vec![
            plane_record("reference", 30, 0, None),
            plane_record("offset", 31, 1, Some("6mm")),
        ],
        [
            ("reference", storing(frame(ORIGIN, X, BACK))),
            ("offset", offset_with_support()),
        ],
    );
    assert_eq!(datums.offsets["offset"], offset_from("reference", 6.0));
}

#[test]
fn unresolved_face_frame_resolves_a_later_principal_plane_from_support_geometry() {
    for source in [None, Some("missing".to_owned())] {
        let datums = read(
            vec![
                plane_record("offset", 31, 0, Some("6mm")),
                plane_record("right", 4, 1, None),
            ],
            [(
                "offset",
                Plane {
                    source,
                    ..offset_with_support()
                },
            )],
        );
        assert_eq!(datums.offsets["offset"], offset_from("right", 6.0));
    }
}

#[test]
fn unresolved_face_frame_collapses_a_zero_offset_plane_alias() {
    let datums = read(
        vec![
            plane_record("base", 30, 0, None),
            plane_record("alias", 31, 1, Some("0mm")),
            plane_record("offset", 32, 2, Some("6mm")),
        ],
        [
            ("base", storing(frame(ORIGIN, X, BACK))),
            (
                "alias",
                Plane {
                    source: Some("base".into()),
                    ..storing(frame(ORIGIN, X, BACK))
                },
            ),
            ("offset", offset_with_support()),
        ],
    );
    assert_eq!(datums.offsets["alias"], offset_from("base", 0.0));
    assert_eq!(datums.offsets["offset"], offset_from("base", 6.0));
}

#[test]
fn explicit_later_constructed_plane_survives_without_result_offset_frame() {
    let datums = read(
        vec![
            plane_record("offset", 30, 0, Some("6mm")),
            plane_record("reference", 31, 1, None),
        ],
        [
            (
                "offset",
                Plane {
                    source: Some("reference".into()),
                    ..storing(frame(ORIGIN, X, BACK))
                },
            ),
            ("reference", storing(frame(ORIGIN, X, BACK))),
        ],
    );
    assert_eq!(datums.offsets["offset"], offset_from("reference", 6.0));
}

#[test]
fn unresolved_face_frame_does_not_resolve_ambiguous_parallel_planes() {
    let reference = storing(frame(ORIGIN, X, BACK));
    let datums = read(
        vec![
            plane_record("reference", 30, 0, None),
            plane_record("duplicate", 31, 1, None),
            plane_record("offset", 32, 2, Some("6mm")),
        ],
        [
            ("reference", reference.clone()),
            ("duplicate", reference),
            ("offset", offset_with_support()),
        ],
    );
    assert_eq!(
        datums.offsets["offset"],
        Offset {
            distance: Length::new(6.0).unwrap(),
            reference: Some(OffsetReference::Support(frame(ORIGIN, X, BACK))),
        }
    );
}

#[test]
fn coincident_plane_frame_does_not_infer_an_offset_reference() {
    let datums = read(
        vec![
            plane_record("reference", 30, 0, None),
            plane_record("offset", 31, 1, Some("0mm")),
        ],
        [
            ("reference", storing(frame(ORIGIN, X, BACK))),
            ("offset", storing(frame(ORIGIN, X, BACK))),
        ],
    );
    assert_eq!(
        datums.offsets["offset"],
        Offset {
            distance: Length::ZERO,
            reference: None,
        }
    );
}

#[test]
fn offset_plane_frame_does_not_bind_a_later_builtin_principal_plane() {
    let datums = read(
        vec![
            plane_record("offset", 31, 0, Some("6mm")),
            plane_record("right", 4, 1, None),
        ],
        [("offset", storing(frame([6.0, 0.0, 0.0], X, Z)))],
    );
    assert_eq!(
        datums.offsets["offset"],
        Offset {
            distance: Length::new(6.0).unwrap(),
            reference: None,
        }
    );
}

#[test]
fn explicit_offset_plane_reference_cannot_bind_itself() {
    let datums = read(
        vec![plane_record("offset", 35, 0, Some("0mm"))],
        [(
            "offset",
            Plane {
                source: Some("offset".into()),
                ..storing(frame(ORIGIN, Z, X))
            },
        )],
    );
    assert_eq!(
        datums.offsets["offset"],
        Offset {
            distance: Length::ZERO,
            reference: None,
        }
    );
}

#[test]
fn incompatible_later_principal_falls_back_to_the_serialized_face_frame() {
    let support = frame([0.0, 5.0, 0.0], Y, X);
    let datums = read(
        vec![
            plane_record("offset", 35, 0, Some("0mm")),
            plane_record("right", 4, 1, None),
        ],
        [(
            "offset",
            Plane {
                source: Some("right".into()),
                support: Some(support),
                ..storing(support)
            },
        )],
    );
    assert_eq!(
        datums.offsets["offset"],
        Offset {
            distance: Length::ZERO,
            reference: Some(OffsetReference::Support(support)),
        }
    );
}

/// The datums of a plane at 5 mm from the Front plane, whose object stores
/// `plane`.
fn front_and_offset(plane: Plane) -> Datums {
    read(
        vec![
            plane_record("front", 2, 0, None),
            plane_record("offset", 7, 1, Some("5mm")),
        ],
        [(
            "offset",
            Plane {
                source: Some("front".into()),
                ..plane
            },
        )],
    )
}

/// A plane parallel to the Front plane whose frame lies at `z` from it.
fn at(z: f64) -> Plane {
    storing(frame([0.0, 0.0, z], Z, X))
}

fn distance(datums: &Datums) -> f64 {
    datums.offsets["offset"].distance.get()
}

/// `D1` is a magnitude: a stored frame at `-D1` from the source plane places
/// the offset plane on the negative side of the source normal.
#[test]
fn offset_plane_takes_the_side_its_stored_frame_states() {
    for expected in [-5.0, 5.0] {
        let datums = front_and_offset(at(expected));
        assert_eq!(distance(&datums), expected);
        let report = &datums.offset_sides;
        assert!(report.unstated.is_empty() && report.contradicted.is_empty());
    }
}

/// A stored frame in the source plane states no side: the distance stays and
/// the plane is reported.
#[test]
fn offset_plane_whose_frame_states_no_side_keeps_its_distance_and_is_reported() {
    let datums = front_and_offset(at(0.0));
    assert_eq!(distance(&datums), 5.0);
    assert_eq!(datums.offset_sides.unstated.count(), 1);
    assert!(datums.offset_sides.contradicted.is_empty());
}

/// A stored frame parallel to the source plane at another distance than `D1`
/// is not the placed plane: the distance stays and the disagreement is named.
#[test]
fn offset_plane_whose_frame_lies_at_another_distance_is_reported_as_contradicted() {
    let datums = front_and_offset(at(8.0));
    assert_eq!(distance(&datums), 5.0);
    let report = &datums.offset_sides;
    assert!(report.unstated.is_empty());
    assert_eq!(report.contradicted.count(), 1);
    assert!(report
        .contradicted
        .to_string()
        .contains("distance other than D1"));
}

/// An offset plane whose source is a resolved plane frame (no source feature)
/// takes its side from its stored frame against that frame, and a stored
/// frame whose normal is not parallel to it is named as a disagreement.
#[test]
fn resolved_plane_offset_takes_the_side_its_stored_frame_states() {
    let resolved = |origin, normal| {
        let support = frame([0.0, 0.0, 10.0], Z, X);
        let datums = read(
            vec![plane_record("offset", 7, 0, Some("5mm"))],
            [(
                "offset",
                Plane {
                    support: Some(support),
                    ..storing(frame(origin, normal, X))
                },
            )],
        );
        assert_eq!(
            datums.offsets["offset"].reference,
            Some(OffsetReference::Support(support))
        );
        datums
    };
    let datums = resolved([0.0, 0.0, 5.0], Z);
    assert_eq!(distance(&datums), -5.0);
    let report = &datums.offset_sides;
    assert!(report.unstated.is_empty() && report.contradicted.is_empty());

    let datums = resolved([0.0, 0.0, 10.0], Z);
    assert_eq!(distance(&datums), 5.0);
    assert_eq!(datums.offset_sides.unstated.count(), 1);

    let datums = resolved([0.0, 0.0, 5.0], Y);
    assert_eq!(distance(&datums), 5.0);
    let report = &datums.offset_sides;
    assert!(report.unstated.is_empty());
    assert!(report
        .contradicted
        .to_string()
        .contains("normal not parallel to the source plane"));
}

/// A plane parallel to the Front plane whose frame lies at `z` from it and
/// whose plane-data object stores the point `point` with the Front normal.
fn with_plane_point(z: f64, point: Point3) -> Plane {
    Plane {
        head: Some((point, Vector3::new(0.0, 0.0, 1.0))),
        ..at(z)
    }
}

/// Where the stored frame is the source plane's, the point of the plane-data
/// object states the side, on either side of the source normal.
#[test]
fn offset_plane_takes_the_side_its_plane_data_point_states() {
    for (point, expected) in [
        (Point3::new(2.0, 1.0, -5.0), -5.0),
        (Point3::new(0.0, 0.0, 5.0), 5.0),
    ] {
        let datums = front_and_offset(with_plane_point(0.0, point));
        assert_eq!(distance(&datums), expected);
        let report = &datums.offset_sides;
        assert!(report.unstated.is_empty() && report.contradicted.is_empty());
    }
}

/// A stored frame that states one side outranks a plane-data point on the
/// other: the frame's side stays and the disagreement is named.
#[test]
fn offset_plane_keeps_its_frame_side_against_a_plane_data_point_and_names_it() {
    let datums = front_and_offset(with_plane_point(5.0, Point3::new(0.0, 0.0, -5.0)));
    assert_eq!(distance(&datums), 5.0);
    let report = &datums.offset_sides;
    assert!(report.unstated.is_empty());
    assert_eq!(report.contradicted.count(), 1);
    assert!(report
        .contradicted
        .to_string()
        .contains("plane-data point on the other side of the stored frame"));
}

/// A plane-data point at another distance than `D1` states no side: the sign
/// of `D1` stays and the disagreement is named.
#[test]
fn offset_plane_data_point_at_another_distance_is_named_and_states_no_side() {
    let datums = front_and_offset(with_plane_point(0.0, Point3::new(0.0, 0.0, -7.0)));
    assert_eq!(distance(&datums), 5.0);
    let report = &datums.offset_sides;
    assert!(report.unstated.is_empty());
    assert!(report
        .contradicted
        .to_string()
        .contains("plane-data point parallel at a distance other than D1"));
}

/// A plane whose distance is the `D1` display is reported.
#[test]
fn offset_plane_with_a_displayed_distance_is_reported() {
    let datums = front_and_offset(Plane {
        d1: Length::new(5.0),
        displayed: true,
        ..at(5.0)
    });
    assert_eq!(datums.offset_sides.displayed.count(), 1);
    assert_eq!(distance(&datums), 5.0);
}
