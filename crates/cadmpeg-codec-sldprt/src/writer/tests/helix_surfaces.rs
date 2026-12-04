// SPDX-License-Identifier: Apache-2.0
//! Semantic writer tests.

use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::native::sldprt_native;
use crate::test_support::parasolid::triangle_body;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::SldprtCodec;

const EPS_ANGLE: f64 = 1.0e-12;

fn operation<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    name: &str,
) -> &'a cadmpeg_ir::design::feature::FeatureOperation {
    &ir.design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap()
        .definition
        .operation
}

fn curve<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    name: &str,
) -> &'a cadmpeg_ir::design::ops::surface::CurveDefinition {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap();
    let FeatureOperation::Curve(curve) = &feature.definition.operation else {
        panic!("{name}: curve")
    };
    &curve.definition
}

fn assert_native_feature(
    ir: &cadmpeg_ir::CadIr,
    name: &str,
    properties: &[(&str, &str)],
    dimensions: &[(&str, &str)],
) {
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap();
    let native = sldprt_native(ir);
    let record = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .find(|record| record.name == name)
        .unwrap();
    assert_eq!(
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(record.id.as_str())
    );
    for &(key, value) in properties {
        assert_eq!(record.properties.get(key).map(String::as_str), Some(value));
    }
    for &(key, value) in dimensions {
        assert_eq!(record.parameters.get(key).map(String::as_str), Some(value));
    }
}

#[test]
fn decode_reads_equation_driven_curve() {
    use cadmpeg_ir::design::ops::surface::CurveDefinition;
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><EquationDrivenCurve Name="Spiral" Type="EquationDrivenCurve" id="29" Parameter="t" XEquation="10*cos(t)" YEquation="10*sin(t)" ZEquation="t" Start="0" End="6.283185307179586" Closed="false"/></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(
        matches!(curve(decoded.ir(), "Spiral"), CurveDefinition::Native(kind) if kind.as_str() == "sldprt:equation-curve")
    );
    assert_native_feature(
        decoded.ir(),
        "Spiral",
        &[
            ("Parameter", "t"),
            ("XEquation", "10*cos(t)"),
            ("YEquation", "10*sin(t)"),
            ("ZEquation", "t"),
            ("Start", "0"),
            ("End", "6.283185307179586"),
            ("Closed", "false"),
        ],
        &[],
    );
}

#[test]
fn decode_reads_helix() {
    use cadmpeg_ir::design::ops::surface::CurveDefinition;
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Helix Name="Coil" Type="HelixSpiral" id="30" AxisOrigin="1mm,2mm,3mm" AxisDirection="0,0,1" Clockwise="true" Taper="none"><Dimension Name="Radius">4mm</Dimension><Dimension Name="Pitch">-2mm</Dimension><Dimension Name="Revolutions">3.5</Dimension></Helix></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(matches!(
        curve(decoded.ir(), "Coil"),
        CurveDefinition::Helix(_)
    ));
    assert_native_feature(
        decoded.ir(),
        "Coil",
        &[
            ("AxisOrigin", "1mm,2mm,3mm"),
            ("AxisDirection", "0,0,1"),
            ("Clockwise", "true"),
            ("Taper", "none"),
        ],
        &[("Radius", "4mm"), ("Pitch", "-2mm"), ("Revolutions", "3.5")],
    );
}

#[test]
fn decode_reads_slash_named_helix() {
    use cadmpeg_ir::design::ops::surface::CurveDefinition;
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
    assert!(matches!(
        curve(decoded.ir(), "Coil"),
        CurveDefinition::Helix(_)
    ));
    assert_native_feature(
        decoded.ir(),
        "Coil",
        &[("AxisOrigin", "1mm,2mm,3mm"), ("AxisDirection", "0,0,1")],
        &[("Radius", "4mm"), ("Pitch", "2mm"), ("Revolutions", "3.5")],
    );
}

#[test]
fn decode_reads_native_axis_helix() {
    use cadmpeg_ir::design::{
        dimension::Dimension,
        ops::{
            surface::CurveDefinition,
            swept::{HelixLaw, HelixShape},
        },
    };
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
    let CurveDefinition::Helix(helix) = curve(decoded.ir(), "Helix/Spiral1") else {
        panic!("helix")
    };
    assert!(matches!(
        &helix.shape,
        HelixShape::Helix {
            law: Some(HelixLaw::PitchTurns {
                pitch: Some(Dimension::Parameter(_)),
                turns: Some(Dimension::Parameter(_))
            }),
            ..
        }
    ));
    assert_native_feature(
        decoded.ir(),
        "Helix/Spiral1",
        &[],
        &[
            ("D3", "3200"),
            ("D4", "12800"),
            ("D5", "0.25"),
            ("D7", "0°"),
        ],
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::SldprtLossCode::DesignOperandUnread.kind()));
    let findings = cadmpeg_ir::validate_neutral(decoded.ir(), Vec::new())
        .unwrap()
        .findings;
    assert!(findings.is_empty(), "{findings:#?}");
}

#[test]
fn decode_reads_wrap() {
    use cadmpeg_ir::design::feature::FeatureOperation;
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
    assert!(matches!(
        operation(decoded.ir(), "Mark"),
        FeatureOperation::Emboss(_)
    ));
    assert_native_feature(
        decoded.ir(),
        "Mark",
        &[
            ("Profile", &face),
            ("Face", &face),
            ("Mode", "Emboss"),
            ("Method", "Spline"),
        ],
        &[("Depth", "2mm")],
    );
}

#[test]
fn decode_reads_move_copy_body() {
    use cadmpeg_ir::design::feature::FeatureOperation;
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
    assert!(matches!(
        operation(decoded.ir(), "Copy"),
        FeatureOperation::TransformBodies(_)
    ));
    assert_native_feature(
        decoded.ir(),
        "Copy",
        &[
            ("Bodies", &body),
            ("Translation", "1mm,2mm,3mm"),
            ("RotationOrigin", "4mm,5mm,6mm"),
            ("RotationAxis", "0,0,1"),
            ("Copies", "2"),
            ("Frame", "model"),
        ],
        &[("Rotation", "90deg")],
    );
}

#[test]
fn decode_reads_offset_surface() {
    use cadmpeg_ir::design::{
        dimension::Dimension, feature::FeatureOperation, parameter::ParameterValue,
    };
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
    let FeatureOperation::Offset(offset) = operation(decoded.ir(), "Offset") else {
        panic!("offset")
    };
    let [set] = offset.sets.as_slice() else {
        panic!("offset set")
    };
    let Some(Dimension::Parameter(id)) = &set.distance else {
        panic!("offset distance")
    };
    let parameter = decoded
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| &parameter.id == id)
        .unwrap();
    assert!(matches!(parameter.value, Some(ParameterValue::Number(value)) if value.get() == 2.0));
    assert_native_feature(
        decoded.ir(),
        "Offset",
        &[("Faces", &face), ("Knit", "true")],
        &[("Distance", "2mm")],
    );
}

#[test]
fn decode_reads_knit_surface() {
    use cadmpeg_ir::design::feature::FeatureOperation;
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
    assert!(matches!(
        operation(decoded.ir(), "Knit"),
        FeatureOperation::Knit(_)
    ));
    assert_native_feature(
        decoded.ir(),
        "Knit",
        &[
            ("Faces", &face),
            ("MergeEntities", "false"),
            ("CreateSolid", "false"),
            ("CheckGeometry", "true"),
        ],
        &[("GapTolerance", "0.01mm")],
    );
}

#[test]
fn decode_reads_cut_with_surface() {
    use cadmpeg_ir::design::feature::FeatureOperation;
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
    assert!(matches!(
        operation(decoded.ir(), "Cut"),
        FeatureOperation::Split(_)
    ));
    assert_native_feature(
        decoded.ir(),
        "Cut",
        &[
            ("Targets", &body),
            ("Tools", &face),
            ("Reverse", "false"),
            ("ConsumeTool", "false"),
        ],
        &[],
    );
}

#[test]
fn semantic_writer_preserves_missing_cut_with_surface_side_flag() {
    use cadmpeg_ir::design::feature::FeatureOperation;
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
        operation(decoded.ir(), "Cut"),
        FeatureOperation::Split(_)
    ));
    assert_native_feature(
        decoded.ir(),
        "Cut",
        &[
            ("Targets", &body),
            ("Tools", &face),
            ("ConsumeTool", "false"),
        ],
        &[],
    );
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
        operation(regenerated.ir(), "Cut"),
        FeatureOperation::Split(_)
    ));
}

#[test]
fn semantic_writer_preserves_filled_surface_source_on_rename() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let base_bytes = sldprt_with_body(&triangle_body());
    let base = SldprtCodec
        .decode(
            &mut Cursor::new(base_bytes.clone()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let edge = base.ir().geometry.edges[0].id.as_str().to_owned();
    let face = base.ir().geometry.faces[0].id.as_str().to_owned();
    let mut source = base_bytes;
    source.extend(make_block(0x42, "swXmlContents/KeyWords", format!(r#"<Keywords><FilledSurface Name="Fill" Type="FillSurface" id="36" Boundary="{edge}" SupportFaces="{face}" Continuity="Tangent" MergeResult="false" Optimize="true"/></Keywords>"#).as_bytes()));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &source,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    assert!(matches!(
        operation(decoded.ir(), "Fill"),
        FeatureOperation::Patch(_)
    ));
    assert_native_feature(
        decoded.ir(),
        "Fill",
        &[
            ("Boundary", &edge),
            ("SupportFaces", &face),
            ("Continuity", "Tangent"),
            ("MergeResult", "false"),
            ("Optimize", "true"),
        ],
        &[],
    );
    decoded
        .ir_mut()
        .design
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Fill"))
        .unwrap()
        .name = Some("Renamed fill".into());
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    assert!(matches!(
        operation(regenerated.ir(), "Renamed fill"),
        FeatureOperation::Patch(_)
    ));
    assert_native_feature(
        regenerated.ir(),
        "Renamed fill",
        &[
            ("Boundary", &edge),
            ("SupportFaces", &face),
            ("Continuity", "Tangent"),
            ("MergeResult", "false"),
            ("Optimize", "true"),
        ],
        &[],
    );
}

#[test]
fn decode_reads_trim_surface() {
    use cadmpeg_ir::design::feature::FeatureOperation;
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
    assert!(matches!(
        operation(decoded.ir(), "Trim"),
        FeatureOperation::Split(_)
    ));
    assert_native_feature(
        decoded.ir(),
        "Trim",
        &[
            ("Faces", &face),
            ("Tool", &edge),
            ("Keep", "Inside"),
            ("Split", "false"),
        ],
        &[],
    );
}

#[test]
fn decode_reads_extend_surface() {
    use cadmpeg_ir::design::feature::FeatureOperation;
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
    assert!(matches!(
        operation(decoded.ir(), "Extend"),
        FeatureOperation::Extend(_)
    ));
    assert_native_feature(
        decoded.ir(),
        "Extend",
        &[
            ("Faces", &face),
            ("Method", "Natural"),
            ("CornerMode", "Merge"),
        ],
        &[("Distance", "2mm")],
    );
}

#[test]
fn decode_reads_all_ruled_surface_modes() {
    use cadmpeg_ir::design::feature::FeatureOperation;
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
    assert!(matches!(
        operation(decoded.ir(), "Ruled"),
        FeatureOperation::ImplicitSweep(_)
    ));
    assert_native_feature(
        decoded.ir(),
        "Ruled",
        &[
            ("Edges", &edge),
            ("SupportFaces", &face),
            ("Mode", "Direction"),
            ("Direction", "0,0,1"),
            ("Trim", "true"),
        ],
        &[("Distance", "2mm")],
    );
}

#[test]
fn decode_reads_projected_curve() {
    use cadmpeg_ir::design::ops::surface::CurveDefinition;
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
    assert!(matches!(
        curve(decoded.ir(), "Projection"),
        CurveDefinition::Projection { .. }
    ));
    assert_native_feature(
        decoded.ir(),
        "Projection",
        &[
            ("Source", &edge),
            ("TargetFaces", &face),
            ("Direction", "0,0,1"),
            ("Bidirectional", "false"),
            ("Simplify", "true"),
        ],
        &[],
    );
}

#[test]
fn decode_reads_ordered_composite_curve() {
    use cadmpeg_ir::design::ops::surface::CurveDefinition;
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
    assert!(
        matches!(curve(decoded.ir(), "Chain"), CurveDefinition::Native(kind) if kind.as_str() == "sldprt:composite-curve")
    );
    assert_native_feature(
        decoded.ir(),
        "Chain",
        &[
            ("Segments", &format!("{first};{second}")),
            ("Closed", "false"),
            ("Simplify", "true"),
        ],
        &[],
    );
}

#[test]
fn decode_reads_typed_revolution() {
    use cadmpeg_ir::design::{
        feature::FeatureOperation, options::Boolean, parameter::ParameterValue,
    };
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Revolve Name="Turn" Type="Revolve" id="17" AxisOrigin="10mm,20mm,30mm" AxisDirection="0,1,0" Operation="Join"><Dimension Name="Angle">180deg</Dimension></Revolve></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let FeatureOperation::Revolve(revolve) = operation(decoded.ir(), "Turn") else {
        panic!("revolve")
    };
    assert_eq!(revolve.output.boolean, Some(Boolean::NewBody));
    let angle = decoded
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "Angle")
        })
        .unwrap();
    assert!(
        matches!(angle.value, Some(ParameterValue::Number(value)) if (value.get() - std::f64::consts::PI).abs() < EPS_ANGLE)
    );
    assert_native_feature(
        decoded.ir(),
        "Turn",
        &[
            ("AxisOrigin", "10mm,20mm,30mm"),
            ("AxisDirection", "0,1,0"),
            ("Operation", "Join"),
        ],
        &[("Angle", "180deg")],
    );
}

#[test]
fn semantic_writer_retains_partial_native_revolution_construction() {
    use cadmpeg_ir::design::{
        feature::FeatureOperation,
        ops::shared::{Limit, Span},
        selection::Picks,
    };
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
    let FeatureOperation::Revolve(revolve) = operation(decoded.ir(), "Unknown turn") else {
        panic!("revolve")
    };
    assert!(matches!(revolve.profile.picks, Picks::Unread));
    assert!(
        matches!(&revolve.span, Some(Span::Between { end, .. }) if matches!(&**end, Limit::Unread))
    );
    assert_eq!(revolve.output.boolean, None);
    assert_native_feature(
        decoded.ir(),
        "Unknown turn",
        &[("AxisOrigin", "1mm,2mm,3mm"), ("AxisDirection", "0,0,1")],
        &[],
    );
    decoded.ir_mut().design.features[0].name = Some("Renamed turn".into());

    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features[0];
    assert_eq!(native.name, "Renamed turn");
    assert_eq!(native.properties["AxisOrigin"], "1mm,2mm,3mm");
    assert_eq!(native.properties["AxisDirection"], "0,0,1");
    assert!(!native.properties.contains_key("Profile"));
    assert!(!native.properties.contains_key("Operation"));
    assert!(!native.parameters.contains_key("Angle"));
    let FeatureOperation::Revolve(revolve) = operation(regenerated.ir(), "Renamed turn") else {
        panic!("revolve")
    };
    assert!(matches!(revolve.profile.picks, Picks::Unread));
    assert_eq!(revolve.output.boolean, None);
}

#[test]
fn decode_reads_all_revolution_extents() {
    use cadmpeg_ir::design::{
        feature::FeatureOperation,
        options::{Boolean, BooleanOp},
        selection::{NativeOwner, PickTarget, Picks},
    };
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="TurnProfile" Type="Sketch" id="40"/><Revolve Name="One" Type="Revolve" id="41" Profile="40" AxisOrigin="0mm,0mm,0mm" AxisDirection="0,0,1" EndCondition="OneSided" Operation="Join"><Dimension Name="Angle">90deg</Dimension></Revolve><Revolve Name="Sym" Type="Revolve" id="42" Profile="40" AxisOrigin="0mm,0mm,0mm" AxisDirection="0,1,0" EndCondition="Symmetric" Operation="NewBody"><Dimension Name="Angle">180deg</Dimension></Revolve><Revolve Name="Two" Type="Revolve" id="43" Profile="40" AxisOrigin="0mm,0mm,0mm" AxisDirection="1,0,0" EndCondition="TwoSided" Operation="Cut"><Dimension Name="Angle">30deg</Dimension><Dimension Name="Angle2">60deg</Dimension></Revolve></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let profile = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("TurnProfile"))
        .unwrap();
    for (name, condition, source_op, axis, dimensions) in [
        (
            "One",
            "OneSided",
            "Join",
            "0,0,1",
            &[("Angle", "90deg")][..],
        ),
        (
            "Sym",
            "Symmetric",
            "NewBody",
            "0,1,0",
            &[("Angle", "180deg")][..],
        ),
        (
            "Two",
            "TwoSided",
            "Cut",
            "1,0,0",
            &[("Angle", "30deg"), ("Angle2", "60deg")][..],
        ),
    ] {
        let FeatureOperation::Revolve(revolve) = operation(ir, name) else {
            panic!("revolve")
        };
        assert!(
            matches!(&revolve.profile.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if match &pick.target {
                PickTarget::Sketch(id) => matches!(&profile.definition.operation, FeatureOperation::Sketch(sketch) if sketch == id),
                PickTarget::Native { within: Some(NativeOwner::Feature(id)) } => id == &profile.id,
                _ => false,
            }))
        );
        if source_op == "Cut" {
            assert!(matches!(
                &revolve.output.boolean,
                Some(Boolean::Apply {
                    op: BooleanOp::Cut,
                    ..
                })
            ));
        }
        if source_op == "NewBody" {
            assert_eq!(revolve.output.boolean, Some(Boolean::NewBody));
        }
        assert_native_feature(
            ir,
            name,
            &[
                ("Profile", "40"),
                ("AxisOrigin", "0mm,0mm,0mm"),
                ("AxisDirection", axis),
                ("EndCondition", condition),
                ("Operation", source_op),
            ],
            dimensions,
        );
    }
}
