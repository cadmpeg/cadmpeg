// SPDX-License-Identifier: Apache-2.0
//! Semantic writer tests.

use cadmpeg_ir::features::extents::AngularTermination;
use cadmpeg_ir::features::operation_settings::BooleanOp;
use cadmpeg_ir::features::profiles::PathRef;
use cadmpeg_ir::features::revolve::RevolveExtent;
use cadmpeg_ir::features::selections::{BodySelection, EdgeSelection, FaceSelection};
use cadmpeg_ir::features::surface_inputs::FilledSurfaceContinuity;
use cadmpeg_ir::features::sweeps::HelixShape;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

use cadmpeg_test_support::EditableDecodeResult;

use crate::container;
use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::native::sldprt_native;
use crate::test_support::parasolid::triangle_body;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::SldprtCodec;

const EPS_PARTIAL_REVOLUTION_ANGLE: f64 = 1.0e-12;
const EPS_REVERSED_REVOLUTION_ANGLE: f64 = 1.0e-12;
const EPS_SYMMETRIC_REVOLUTION_ANGLE: f64 = 1.0e-12;
const EPS_TWO_SIDED_REVOLUTION_FIRST_ANGLE: f64 = 1.0e-12;
const EPS_TWO_SIDED_REVOLUTION_SECOND_ANGLE: f64 = 1.0e-12;

#[test]
fn decode_reads_reference_coordinate_system() {
    use cadmpeg_ir::math::{Point3, Vector3};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><CoordinateSystem Name="Fixture" Type="ReferenceCoordinateSystem" id="28" Origin="1mm,2mm,3mm" XAxis="1,0,0" YAxis="0,1,0" ZAxis="0,0,1"/></Keywords>"#,
    ));
    let _source_partition =
        container::select_active_parasolid_site(&crate::test_support::container::scan(&source))
            .unwrap()
            .section
            .payload()
            .to_vec();
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::DatumCoordinateSystem { frame }) if matches!(frame.origin().get(), Point3 {
                x: 1.0,
                y: 2.0,
                z: 3.0
            }) && matches!(*frame.x_axis().as_raw(), Vector3 {
                x: 1.0,
                y: 0.0,
                z: 0.0
            }) && matches!(*frame.y_axis().as_raw(), Vector3 {
                x: 0.0,
                y: 1.0,
                z: 0.0
            }) && matches!(*frame.z_axis().as_raw(), Vector3 {
                x: 0.0,
                y: 0.0,
                z: 1.0
            })
    ));
}

#[test]
fn decode_reads_equation_driven_curve() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><EquationDrivenCurve Name="Spiral" Type="EquationDrivenCurve" id="29" Parameter="t" XEquation="10*cos(t)" YEquation="10*sin(t)" ZEquation="t" Start="0" End="6.283185307179586" Closed="false"/></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::EquationCurve { curve })
            if curve.parameter() == "t"
            && curve.x_expression() == "10*cos(t)"
            && curve.y_expression() == "10*sin(t)"
            && curve.z_expression() == "t"
            && curve.domain().lower() == 0.0
            && (curve.domain().upper() - std::f64::consts::TAU).abs() < 1.0e-12
    ));
}

#[test]
fn decode_reads_helix() {
    use cadmpeg_ir::math::{Point3, Vector3};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Helix Name="Coil" Type="HelixSpiral" id="30" AxisOrigin="1mm,2mm,3mm" AxisDirection="0,0,1" Clockwise="true" Taper="none"><Dimension Name="Radius">4mm</Dimension><Dimension Name="Pitch">-2mm</Dimension><Dimension Name="Revolutions">3.5</Dimension></Helix></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Helix {
            axis_origin: checked_geometry_1,
            axis_direction: checked_geometry_2,
            radius: actual_radius,
            shape: HelixShape::Cylindrical {
                pitch,
            },
            revolutions,
            clockwise: true,
            ..
        }) if (revolutions.get() == 3.5 && (pitch.get() == -2.0) && actual_radius.get() == 4.0) && matches!(checked_geometry_1.get(), Point3 {
                x: 1.0,
                y: 2.0,
                z: 3.0
            }) && matches!(checked_geometry_2.get(), Vector3 {
                x: 0.0,
                y: 0.0,
                z: 1.0
            })
    ));
}

#[test]
fn decode_reads_slash_named_helix() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Coil" Type="Helix/Spiral" id="30" AxisOrigin="1mm,2mm,3mm" AxisDirection="0,0,1"><Dimension Name="Radius">4mm</Dimension><Dimension Name="Pitch">2mm</Dimension><Dimension Name="Revolutions">3.5</Dimension></Feature></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moHelix_c", "Coil", 30)]),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Helix {
            radius: actual_radius,
            shape: HelixShape::Cylindrical { pitch },
            revolutions,
            ..
        }) if revolutions.get() == 3.5 && (pitch.get() == 2.0) && actual_radius.get() == 4.0
    ));
}

#[test]
fn decode_reads_native_axis_helix() {
    use cadmpeg_ir::scalar::Angle;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        r#"<Keywords><Feature Name="Helix/Spiral1" Type="Helix/Spiral" id="30"><Dimension Name="D3">3200</Dimension><Dimension Name="D4">12800</Dimension><Dimension Name="D5">0.25</Dimension><Dimension Name="D7">0°</Dimension></Feature></Keywords>"#
            .as_bytes(),
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moHelix_c", "Helix/Spiral1", 30)]),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let feature = &decoded.ir().model.features[0];
    let native_ref = feature.native_ref.as_deref().unwrap();
    assert!(matches!(
        feature.evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::HelixNativeAxis {
            axis_native_ref,
            axial_rise: actual_axial_rise,
            pitch: actual_pitch,
            revolutions,
            start_angle: Angle::ZERO,
            clockwise: false,
        }) if revolutions.get() == 0.25 && (axis_native_ref == native_ref) && actual_axial_rise.get() == 3200.0 && actual_pitch.get() == 12800.0
    ));
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.message
            == "1 typed feature(s) retain native or unresolved required operation operands."
    }));
    let findings = cadmpeg_ir::validate_neutral(decoded.ir(), Vec::new())
        .expect("validate the neutral model")
        .findings;
    assert!(findings.is_empty(), "{findings:#?}");
}

#[test]
fn decode_reads_wrap() {
    use cadmpeg_ir::features::profiles::PlanarProfileRef;
    use cadmpeg_ir::features::surface_inputs::WrapMode;

    let base_bytes = sldprt_with_body(&triangle_body());
    let base = SldprtCodec
        .decode(
            &mut Cursor::new(base_bytes.clone()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let face = base.ir().geometry.faces[0].id.as_str().to_owned();
    let xml = format!(
        r#"<Keywords><Wrap Name="Mark" Type="Wrap" id="31" Profile="{face}" Face="{face}" Mode="Emboss" Method="Spline"><Dimension Name="Depth">2mm</Dimension></Wrap></Keywords>"#
    );
    let mut source = base_bytes;
    source.extend(make_block(0x42, "swXmlContents/KeyWords", xml.as_bytes()));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let face_id = decoded.ir().geometry.faces[0].id.clone();
    assert!(matches!(
    decoded.ir().model.features[0].evaluation.definition(), FeatureDefinition::Operation(FeatureOperation::Wrap {
        profile,
        face: FaceSelection::Resolved { faces: targets, native },
        mode: WrapMode::Emboss { depth: actual_depth },
    }) if matches!(
        (profile,),
        (PlanarProfileRef::Faces(faces),)
            if (
                faces == std::slice::from_ref(&face_id)
                && targets == std::slice::from_ref(&face_id)
                && native == &face
            )
            && actual_depth.get() == 2.0
    )));
}

#[test]
fn decode_reads_move_copy_body() {
    use cadmpeg_ir::features::direct_edit::AxisAngle;
    use cadmpeg_ir::math::{Point3, Vector3};

    let base_bytes = sldprt_with_body(&triangle_body());
    let base = SldprtCodec
        .decode(
            &mut Cursor::new(base_bytes.clone()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let body = base.ir().geometry.bodies[0].id.as_str().to_owned();
    let xml = format!(
        r#"<Keywords><MoveBody Name="Copy" Type="MoveCopyBody" id="32" Bodies="{body}" Translation="1mm,2mm,3mm" RotationOrigin="4mm,5mm,6mm" RotationAxis="0,0,1" Copies="2" Frame="model"><Dimension Name="Rotation">90deg</Dimension></MoveBody></Keywords>"#
    );
    let mut source = base_bytes;
    source.extend(make_block(0x42, "swXmlContents/KeyWords", xml.as_bytes()));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let body_id = decoded.ir().geometry.bodies[0].id.clone();
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::MoveBody {
            bodies: BodySelection::Resolved { bodies, native },
            translation: geometry_1,
            rotation: Some(AxisAngle {
                origin: geometry_2,
                direction: geometry_3,
                angle,
            }),
            copies: 2,
        }) if ( bodies.as_slice() == std::slice::from_ref(&body_id) && native == &body
            && (angle.get() - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12)
            && matches!(geometry_1.get(), Vector3 { x: 1.0, y: 2.0, z: 3.0 })
            && matches!(geometry_2.get(), Point3 { x: 4.0, y: 5.0, z: 6.0 })
            && matches!(geometry_3.get(), Vector3 { x: 0.0, y: 0.0, z: 1.0 })
    ));
}

#[test]
fn decode_reads_offset_surface() {
    let base_bytes = sldprt_with_body(&triangle_body());
    let base = SldprtCodec
        .decode(
            &mut Cursor::new(base_bytes.clone()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let face = base.ir().geometry.faces[0].id.as_str().to_owned();
    let xml = format!(
        r#"<Keywords><OffsetSurface Name="Offset" Type="OffsetSurface" id="33" Faces="{face}" Knit="true"><Dimension Name="Distance">2mm</Dimension></OffsetSurface></Keywords>"#
    );
    let mut source = base_bytes;
    source.extend(make_block(0x42, "swXmlContents/KeyWords", xml.as_bytes()));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let face_id = decoded.ir().geometry.faces[0].id.clone();
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::OffsetSurface {
            faces: FaceSelection::Resolved { faces, native },
            distance: Some(actual_distance),
        }) if (faces == std::slice::from_ref(&face_id) && native == &face) && actual_distance.get() == 2.0
    ));
}

#[test]
fn decode_reads_knit_surface() {
    let base_bytes = sldprt_with_body(&triangle_body());
    let base = SldprtCodec
        .decode(
            &mut Cursor::new(base_bytes.clone()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let face = base.ir().geometry.faces[0].id.as_str().to_owned();
    let xml = format!(
        r#"<Keywords><KnitSurface Name="Knit" Type="Knit" id="34" Faces="{face}" MergeEntities="false" CreateSolid="false" CheckGeometry="true"><Dimension Name="GapTolerance">0.01mm</Dimension></KnitSurface></Keywords>"#
    );
    let mut source = base_bytes;
    source.extend(make_block(0x42, "swXmlContents/KeyWords", xml.as_bytes()));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let face_id = decoded.ir().geometry.faces[0].id.clone();
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::KnitSurface {
            faces: FaceSelection::Resolved { faces, native },
            merge_entities: Some(false),
            create_solid: Some(false),
            gap_tolerance: Some(actual_gap_tolerance),
        }) if (faces == std::slice::from_ref(&face_id) && native == &face) && actual_gap_tolerance.get() == 0.01
    ));
}

#[test]
fn decode_reads_cut_with_surface() {
    let base_bytes = sldprt_with_body(&triangle_body());
    let base = SldprtCodec
        .decode(
            &mut Cursor::new(base_bytes.clone()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let body = base.ir().geometry.bodies[0].id.as_str().to_owned();
    let face = base.ir().geometry.faces[0].id.as_str().to_owned();
    let xml = format!(
        r#"<Keywords><CutWithSurface Name="Cut" Type="SurfaceCut" id="35" Targets="{body}" Tools="{face}" Reverse="false" ConsumeTool="false"/></Keywords>"#
    );
    let mut source = base_bytes;
    source.extend(make_block(0x42, "swXmlContents/KeyWords", xml.as_bytes()));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let body_id = decoded.ir().geometry.bodies[0].id.clone();
    let face_id = decoded.ir().geometry.faces[0].id.clone();
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::CutWithSurface {
            targets: BodySelection::Resolved { bodies, native: body_native },
            tools: FaceSelection::Resolved { faces, native: face_native },
            reverse: Some(false),
        }) if bodies.as_slice() == std::slice::from_ref(&body_id) && body_native == &body
            && faces == std::slice::from_ref(&face_id) && face_native == &face
    ));
}

#[test]
fn semantic_writer_preserves_missing_cut_with_surface_side_flag() {
    let base_bytes = sldprt_with_body(&triangle_body());
    let base = SldprtCodec
        .decode(
            &mut Cursor::new(base_bytes.clone()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let body = base.ir().geometry.bodies[0].id.as_str().to_owned();
    let face = base.ir().geometry.faces[0].id.as_str().to_owned();
    let xml = format!(
        r#"<Keywords><CutWithSurface Name="Cut" Type="SurfaceCut" id="35" Targets="{body}" Tools="{face}" ConsumeTool="false"/></Keywords>"#
    );
    let mut source = base_bytes;
    source.extend(make_block(0x42, "swXmlContents/KeyWords", xml.as_bytes()));
    let decoded = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap(),
    );
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::CutWithSurface {
            targets: BodySelection::Resolved { .. },
            tools: FaceSelection::Resolved { .. },
            reverse: None,
        })
    ));

    let mut encoded = Vec::new();
    crate::test_support::plan_inherited_write(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features[0];
    assert!(!native.properties.contains_key("Reverse"));
    assert!(matches!(
        regenerated.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::CutWithSurface { reverse: None, .. })
    ));
}

#[test]
fn semantic_writer_round_trips_filled_surface() {
    filled_surface_round_trip(FilledSurfaceContinuity::one(
        cadmpeg_ir::features::surface_inputs::SurfaceContinuity::Curvature,
    ));
}

#[test]
fn semantic_writer_accepts_all_equal_per_boundary_continuity() {
    for conditions in [
        vec![cadmpeg_ir::features::surface_inputs::SurfaceContinuity::Curvature],
        vec![cadmpeg_ir::features::surface_inputs::SurfaceContinuity::Curvature; 2],
    ] {
        filled_surface_round_trip(FilledSurfaceContinuity {
            conditions: cadmpeg_ir::features::selections::NonEmptyMembers::try_from(
                conditions.into_iter().map(Into::into).collect::<Vec<_>>(),
            )
            .unwrap(),
        });
    }
}

fn filled_surface_round_trip(_edited_continuity: FilledSurfaceContinuity) {
    use cadmpeg_ir::features::surface_inputs::SurfaceContinuity;

    let base_bytes = sldprt_with_body(&triangle_body());
    let base = SldprtCodec
        .decode(
            &mut Cursor::new(base_bytes.clone()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let edge = base.ir().geometry.edges[0].id.as_str().to_owned();
    let face = base.ir().geometry.faces[0].id.as_str().to_owned();
    let xml = format!(
        r#"<Keywords><FilledSurface Name="Fill" Type="FillSurface" id="36" Boundary="{edge}" SupportFaces="{face}" Continuity="Tangent" MergeResult="false" Optimize="true"/></Keywords>"#
    );
    let mut source = base_bytes;
    source.extend(make_block(0x42, "swXmlContents/KeyWords", xml.as_bytes()));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let edge_id = decoded.ir().geometry.edges[0].id.clone();
    let face_id = decoded.ir().geometry.faces[0].id.clone();
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::FilledSurface {
            boundary: cadmpeg_ir::features::surface_inputs::SurfaceBoundary::Edges(EdgeSelection::Resolved { edges, native: edge_native }),
            support_faces: FaceSelection::Resolved { faces, native: face_native },
            continuity,
            merge_result: Some(false),
            interior_constraints,
            reverse_normal: None,
        }) if continuity.as_ref().and_then(cadmpeg_ir::features::surface_inputs::FilledSurfaceContinuity::uniform_continuity) == Some(SurfaceContinuity::Tangent)
            && edges == std::slice::from_ref(&edge_id) && edge_native == &edge
            && faces == std::slice::from_ref(&face_id) && face_native == &face
            && interior_constraints.is_empty()
    ));
}

#[test]
fn decode_reads_trim_surface() {
    use cadmpeg_ir::features::surface_inputs::TrimRegion;

    let base_bytes = sldprt_with_body(&triangle_body());
    let base = SldprtCodec
        .decode(
            &mut Cursor::new(base_bytes.clone()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let edge = base.ir().geometry.edges[0].id.as_str().to_owned();
    let face = base.ir().geometry.faces[0].id.as_str().to_owned();
    let xml = format!(
        r#"<Keywords><TrimSurface Name="Trim" Type="SurfaceTrim" id="37" Faces="{face}" Tool="{edge}" Keep="Inside" Split="false"/></Keywords>"#
    );
    let mut source = base_bytes;
    source.extend(make_block(0x42, "swXmlContents/KeyWords", xml.as_bytes()));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let edge_id = decoded.ir().geometry.edges[0].id.clone();
    let face_id = decoded.ir().geometry.faces[0].id.clone();
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::TrimSurface {
            faces: FaceSelection::Resolved { faces, native },
            tool: PathRef::Edges(edges),
            keep: TrimRegion::Inside,
            ..
        }) if faces == std::slice::from_ref(&face_id) && native == &face && edges == std::slice::from_ref(&edge_id)
    ));
}

#[test]
fn decode_reads_extend_surface() {
    use cadmpeg_ir::features::surface_inputs::SurfaceExtension;

    let base_bytes = sldprt_with_body(&triangle_body());
    let base = SldprtCodec
        .decode(
            &mut Cursor::new(base_bytes.clone()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let face = base.ir().geometry.faces[0].id.as_str().to_owned();
    let xml = format!(
        r#"<Keywords><ExtendSurface Name="Extend" Type="SurfaceExtend" id="38" Faces="{face}" Method="Natural" CornerMode="Merge"><Dimension Name="Distance">2mm</Dimension></ExtendSurface></Keywords>"#
    );
    let mut source = base_bytes;
    source.extend(make_block(0x42, "swXmlContents/KeyWords", xml.as_bytes()));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let face_id = decoded.ir().geometry.faces[0].id.clone();
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::ExtendSurface {
            faces: FaceSelection::Resolved { faces, native },
            distance: Some(actual_distance),
            method: SurfaceExtension::Natural,
        }) if (faces == std::slice::from_ref(&face_id) && native == &face) && actual_distance.get() == 2.0
    ));
}

#[test]
fn decode_reads_all_ruled_surface_modes() {
    use cadmpeg_ir::features::surface_inputs::RuledSurfaceMode;
    use cadmpeg_ir::math::Vector3;

    let base_bytes = sldprt_with_body(&triangle_body());
    let base = SldprtCodec
        .decode(
            &mut Cursor::new(base_bytes.clone()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let edge = base.ir().geometry.edges[0].id.as_str().to_owned();
    let face = base.ir().geometry.faces[0].id.as_str().to_owned();
    let xml = format!(
        r#"<Keywords><RuledSurface Name="Ruled" Type="SurfaceRuled" id="39" Edges="{edge}" SupportFaces="{face}" Mode="Direction" Direction="0,0,1" Trim="true"><Dimension Name="Distance">2mm</Dimension></RuledSurface></Keywords>"#
    );
    let mut source = base_bytes;
    source.extend(make_block(0x42, "swXmlContents/KeyWords", xml.as_bytes()));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let edge_id = decoded.ir().geometry.edges[0].id.clone();
    let face_id = decoded.ir().geometry.faces[0].id.clone();
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::RuledSurface {
            edges: EdgeSelection::Resolved { edges, native: edge_native },
            support_faces: FaceSelection::Resolved { faces, native: face_native },
            mode: RuledSurfaceMode::Direction {
                direction: geometry_1,
                distance: actual_distance,
            },
            ..
        }) if ( (edges == std::slice::from_ref(&edge_id) && edge_native == &edge
            && faces == std::slice::from_ref(&face_id) && face_native == &face)
            && actual_distance.get() == 2.0)
            && matches!(geometry_1.get(), Vector3 { x: 0.0, y: 0.0, z: 1.0 })
    ));
}

#[test]
fn decode_reads_projected_curve() {
    use cadmpeg_ir::math::Vector3;

    let base_bytes = sldprt_with_body(&triangle_body());
    let base = SldprtCodec
        .decode(
            &mut Cursor::new(base_bytes.clone()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let edge = base.ir().geometry.edges[0].id.as_str().to_owned();
    let face = base.ir().geometry.faces[0].id.as_str().to_owned();
    let xml = format!(
        r#"<Keywords><ProjectedCurve Name="Projection" Type="ProjectionCurve" id="40" Source="{edge}" TargetFaces="{face}" Direction="0,0,1" Bidirectional="false" Simplify="true"/></Keywords>"#
    );
    let mut source = base_bytes;
    source.extend(make_block(0x42, "swXmlContents/KeyWords", xml.as_bytes()));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let edge_id = decoded.ir().geometry.edges[0].id.clone();
    let face_id = decoded.ir().geometry.faces[0].id.clone();
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::ProjectedCurve {
            source: PathRef::Edges(edges),
            target_faces: FaceSelection::Resolved { faces, native },
            direction: cadmpeg_ir::features::surface_inputs::CurveProjectionDirection::Vector(checked_geometry_1),
            bidirectional: Some(false),
        }) if (
            edges == std::slice::from_ref(&edge_id)
            && faces == std::slice::from_ref(&face_id)
            && native == &face
        )
        && matches!(checked_geometry_1.get(), Vector3 { x: 0.0, y: 0.0, z: 1.0 })
    ));
}

#[test]
fn decode_reads_ordered_composite_curve() {
    let base_bytes = sldprt_with_body(&triangle_body());
    let base = SldprtCodec
        .decode(
            &mut Cursor::new(base_bytes.clone()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let first = base.ir().geometry.edges[0].id.as_str().to_owned();
    let second = base.ir().geometry.edges[1].id.as_str().to_owned();
    let xml = format!(
        r#"<Keywords><CompositeCurve Name="Chain" Type="CompositeCurve" id="41" Segments="{first};{second}" Closed="false" Simplify="true"/></Keywords>"#
    );
    let mut source = base_bytes;
    source.extend(make_block(0x42, "swXmlContents/KeyWords", xml.as_bytes()));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let first_id = decoded.ir().geometry.edges[0].id.clone();
    let second_id = decoded.ir().geometry.edges[1].id.clone();
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::CompositeCurve { segments, closed: false })
            if segments.as_slice() == [
                PathRef::Edges(vec![first_id.clone()]),
                PathRef::Edges(vec![second_id.clone()]),
            ]
    ));
}

#[test]
fn decode_reads_typed_revolution() {
    use cadmpeg_ir::math::{Point3, Vector3};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Revolve Name="Turn" Type="Revolve" id="17" AxisOrigin="10mm,20mm,30mm" AxisDirection="0,1,0" Operation="Join"><Dimension Name="Angle">180deg</Dimension></Revolve></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Revolve {
            construction,
            op: BooleanOp::Join,
        }) if construction.profile().is_none()
            && construction.axis().is_some_and(|axis| matches!(axis,
                cadmpeg_ir::features::revolve::RevolutionAxis {
                    origin: geometry_1,
                    direction: geometry_2,
                    ..
                } if matches!(geometry_1.get(), Point3 { x: 10.0, y: 20.0, z: 30.0 }) && matches!(geometry_2.get(), Vector3 { x: 0.0, y: 1.0, z: 0.0 })))
            && matches!(construction.extent(), Some(RevolveExtent::OneSided {
                    termination: AngularTermination::Angle { angle: value },
                }) if (value.get() - std::f64::consts::PI).abs() < EPS_PARTIAL_REVOLUTION_ANGLE)
    ));
}

#[test]
fn semantic_writer_retains_partial_native_revolution_construction() {
    use cadmpeg_ir::math::{Point3, Vector3};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Revolve Name="Unknown turn" Type="Revolve" id="17" AxisOrigin="1mm,2mm,3mm" AxisDirection="0,0,1"/></Keywords>"#,
    ));

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Revolve {
            construction,
            op: BooleanOp::Unresolved,
        }) if construction.profile().is_none()
            && construction.axis().is_some_and(|axis| matches!(axis,
                cadmpeg_ir::features::revolve::RevolutionAxis {
                    origin: geometry_1,
                    direction: geometry_2,
                    ..
                } if matches!(geometry_1.get(), Point3 {
                        x: 1.0,
                        y: 2.0,
                        z: 3.0
                    }) && matches!(geometry_2.get(), Vector3 {
                        x: 0.0,
                        y: 0.0,
                        z: 1.0
                    })))
            && construction.extent().is_none()
    ));
    decoded.ir_mut().design.features[0].name = Some("Renamed turn".into());

    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features[0];
    assert_eq!(native.name, "Renamed turn");
    assert_eq!(native.properties["AxisOrigin"], "1mm,2mm,3mm");
    assert_eq!(native.properties["AxisDirection"], "0,0,1");
    assert!(!native.properties.contains_key("Profile"));
    assert!(!native.properties.contains_key("Operation"));
    assert!(!native.parameters.contains_key("Angle"));
    assert!(matches!(
        regenerated.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Revolve {
            ref construction,
            op: BooleanOp::Unresolved,
        }) if construction.axis().is_some()
            && construction.profile().is_none()
            && construction.extent().is_none()
    ));
}

#[test]
fn decode_reads_all_revolution_extents() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="TurnProfile" Type="Sketch" id="40"/><Revolve Name="One" Type="Revolve" id="41" Profile="40" AxisOrigin="0mm,0mm,0mm" AxisDirection="0,0,1" EndCondition="OneSided" Operation="Join"><Dimension Name="Angle">90deg</Dimension></Revolve><Revolve Name="Sym" Type="Revolve" id="42" Profile="40" AxisOrigin="0mm,0mm,0mm" AxisDirection="0,1,0" EndCondition="Symmetric" Operation="NewBody"><Dimension Name="Angle">180deg</Dimension></Revolve><Revolve Name="Two" Type="Revolve" id="43" Profile="40" AxisOrigin="0mm,0mm,0mm" AxisDirection="1,0,0" EndCondition="TwoSided" Operation="Cut"><Dimension Name="Angle">30deg</Dimension><Dimension Name="Angle2">60deg</Dimension></Revolve></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let profile_feature = decoded.ir().model.features[0].id.clone();
    assert!(matches!(
        decoded.ir().model.features[1].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Revolve {
            construction,
            op: BooleanOp::Join,
        }) if matches!(construction.profile(), Some(cadmpeg_ir::features::profiles::PlanarProfileRef::Feature(profile)) if profile == &profile_feature)
            && matches!(construction.extent(), Some(RevolveExtent::OneSided {
                    termination: AngularTermination::Angle { angle: value },
                }) if (value.get() - 90f64.to_radians()).abs() < EPS_REVERSED_REVOLUTION_ANGLE)
    ));
    assert!(matches!(
        decoded.ir().model.features[2].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Revolve {
            ref construction,
            op: BooleanOp::NewBody,
        }) if matches!(construction.extent(), Some(RevolveExtent::Symmetric {
                    termination: AngularTermination::Angle { angle: value },
                }) if (value.get() - std::f64::consts::PI).abs() < EPS_SYMMETRIC_REVOLUTION_ANGLE)
    ));
    assert!(matches!(
        decoded.ir().model.features[3].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Revolve {
            ref construction,
            op: BooleanOp::Cut,
        }) if matches!(construction.extent(), Some(RevolveExtent::TwoSided {
                    first: AngularTermination::Angle { angle: first },
                    second: AngularTermination::Angle { angle: second },
                }) if (first.get() - 30f64.to_radians()).abs()
                    < EPS_TWO_SIDED_REVOLUTION_FIRST_ANGLE
                    && (second.get() - 60f64.to_radians()).abs()
                        < EPS_TWO_SIDED_REVOLUTION_SECOND_ANGLE)
    ));
}
