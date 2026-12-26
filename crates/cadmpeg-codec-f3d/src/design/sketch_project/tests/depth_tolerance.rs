// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::face_resolve::sketch_curve_is_spatial;
use cadmpeg_f3d_native::records::sketch_geometry::{SketchNurbsGeometry, SketchNurbsPoles};
use cadmpeg_f3d_native::records::sketch_placement::{DesignSketchFrame, DesignSketchFrameForm};

fn curves(kind: &str, depth: f64) -> Vec<SketchCurveIdentity> {
    let point = |x, y| Point3::new(x, y, depth);
    let x = Vector3::new(1.0, 0.0, 0.0);
    let z = Vector3::new(0.0, 0.0, 1.0);
    let corners = [
        point(0.0, 0.0),
        point(4.0, 0.0),
        point(4.0, 4.0),
        point(0.0, 4.0),
    ];
    let square = || {
        (0..4).map(move |i| {
            let start = corners[i];
            let end = corners[(i + 1) % 4];
            SketchCurveGeometry::line(
                start,
                end,
                Vector3::new((end.x - start.x) / 4.0, (end.y - start.y) / 4.0, 0.0),
                z,
            )
            .unwrap()
        })
    };
    let geometry: Vec<SketchCurveGeometry> = match kind {
        "line" => square().collect(),
        "arc" => {
            vec![
                SketchCurveGeometry::arc(point(0.0, 0.0), z, x, 4.0, 0.0, std::f64::consts::TAU)
                    .unwrap(),
            ]
        }
        "ellipse" => {
            let ellipse = SketchCurveGeometry::ellipse(
                point(2.0, 2.0),
                [x, Vector3::new(0.0, 1.0, 0.0)],
                [1.0, 0.5],
                [0.0, std::f64::consts::TAU],
            )
            .unwrap();
            square().chain([ellipse]).collect()
        }
        "nurbs" => vec![SketchCurveGeometry::nurbs_from_parts(
            None,
            "304".to_owned().try_into().unwrap(),
            120,
            SketchNurbsGeometry::from_parts(
                1,
                EPS_POINT_PROJECTION,
                8,
                vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
                SketchNurbsPoles::from_wire(
                    vec![corners[0], corners[1], corners[2], corners[3], corners[0]],
                    vec![],
                )
                .unwrap(),
            )
            .unwrap(),
        )],
        _ => panic!("unknown synthetic curve kind"),
    };
    geometry
        .into_iter()
        .enumerate()
        .map(|(index, geometry)| {
            let record_index = u32::try_from(index).unwrap() + 101;
            SketchCurveIdentity {
                id: format!("f3d:Design/BulkStream.dat:curve#{record_index}"),
                record_index,
                owner_reference: Some(42),
                geometry_group: None,
                class_tag: "308".to_owned().try_into().unwrap(),
                byte_offset: 0,
                geometry_offset: 0,
                entity_genesis: None,
                primary_id: u64::from(record_index).try_into().unwrap(),
                secondary_id: 0,
                geometry: Some(geometry),
                planar_z_noise: None,
                tail_marker: None,
                construction: None,
                fixed: None,
            }
        })
        .collect()
}

fn placement() -> DesignSketchPlacement {
    DesignSketchPlacement {
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
        id: "f3d:Design/BulkStream.dat:placement#100".into(),
        scope_record_index: None,
        entity_id: "Sketch_42".to_owned().try_into().unwrap(),
        visibility: None,
        display_name: None,
        class_tag: "300".to_owned().try_into().unwrap(),
        record_index: 100,
        paired_class_tag: "259".to_owned().try_into().unwrap(),
    }
}

fn sketch_point(depth: f64) -> SketchPoint {
    SketchPoint::try_from(cadmpeg_f3d_native::records::sketch_geometry::SketchPointDraft {
        id: "f3d:Design/BulkStream.dat:point#14".into(),
        record_index: 14,
        owner_reference: Some(42),
        geometry_group: None,
        class_tag: "413".to_owned().try_into().unwrap(),
        byte_offset: 14,
        coordinate_offset: 0,
        companion: cadmpeg_f3d_native::records::sketch_geometry::SketchPointCompanion {
            incident_curves: Vec::new(),
        },
        record_form: cadmpeg_f3d_native::records::sketch_geometry::SketchPointRecordForm::version11(
            std::num::NonZeroU64::new(14).unwrap(),
            cadmpeg_f3d_native::records::sketch_geometry::SketchPointClosure::Selector4State0,
            None,
            depth,
        ),
        paired_reference: 15,
        coordinates: Point2::new(4.0, 4.0),
    })
    .unwrap()
}

#[test]
fn point_depth_uses_document_tolerance_and_projection_removes_it() {
    let placement = placement();
    let curves = curves("line", 0.0);
    let project = |depth| {
        crate::test_support::with_decode_context(|ctx| {
            project_sketch_design(
                ctx,
                &SketchProjectInputs::new(
                    std::slice::from_ref(&placement),
                    &[sketch_point(depth)],
                    &curves,
                    &[],
                    &[],
                ),
                EPS_POINT_PROJECTION,
            )
        })
        .unwrap()
    };
    let flat = project(0.0);
    assert_eq!(flat.0[0].profiles.len(), 1);
    assert_eq!(flat.1.len(), curves.len() + 1);
    for sign in [-1.0, 1.0] {
        assert_eq!(project(sign * 0.99 * EPS_POINT_PROJECTION), flat);
        let (sketches, entities) = project(sign * 1.01 * EPS_POINT_PROJECTION);
        assert!(sketches.is_empty());
        assert!(entities.is_empty());
    }
}

#[test]
fn curve_depth_uses_document_tolerance_and_projection_removes_it() {
    let placement = placement();
    for (kind, loops) in [("line", 1), ("arc", 1), ("ellipse", 2), ("nurbs", 1)] {
        let project = |curves: &[SketchCurveIdentity], tolerance| {
            crate::test_support::with_decode_context(|ctx| {
                project_sketch_design(
                    ctx,
                    &SketchProjectInputs::new(
                        std::slice::from_ref(&placement),
                        &[],
                        curves,
                        &[],
                        &[],
                    ),
                    tolerance,
                )
            })
            .unwrap()
        };
        let (flat_sketches, flat_entities) = project(&curves(kind, 0.0), EPS_POINT_PROJECTION);
        for sign in [-1.0, 1.0] {
            for factor in [0.99, 1.0, 1.01] {
                let noisy = curves(kind, sign * factor * EPS_POINT_PROJECTION);
                let spatial = factor > 1.0;
                assert!(noisy.iter().all(|curve| {
                    sketch_curve_is_spatial(curve, EPS_POINT_PROJECTION) == spatial
                }));
                let (sketches, entities) = project(&noisy, EPS_POINT_PROJECTION);
                if spatial {
                    assert!(sketches.is_empty());
                    assert!(entities.is_empty());
                } else {
                    assert_eq!(sketches.len(), 1);
                    assert_eq!(sketches[0].profiles.len(), loops, "{kind}");
                    assert_eq!(sketches[0], flat_sketches[0]);
                    assert_eq!(entities, flat_entities);
                }
                let (wider, _) = project(&noisy, 2.0 * EPS_POINT_PROJECTION);
                assert_eq!(wider.len(), 1);
            }
        }
        let mut mixed = curves("line", 0.0);
        mixed.extend(curves(kind, 2.0 * EPS_POINT_PROJECTION));
        assert!(project(&mixed, EPS_POINT_PROJECTION).0.is_empty());
    }
}
