// SPDX-License-Identifier: Apache-2.0
//! Semantic writer tests.

use cadmpeg_test_support::EditableDecodeResult;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::native::sldprt_native;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

fn assert_native_properties(ir: &cadmpeg_ir::CadIr, name: &str, expected: &[(&str, &str)]) {
    let native = sldprt_native(ir);
    let record = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .find(|feature| feature.name == name)
        .unwrap();
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap();
    assert_eq!(
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(record.id.as_str())
    );
    for &(key, value) in expected {
        assert_eq!(record.properties.get(key).map(String::as_str), Some(value));
    }
}

fn assert_native_dimensions(ir: &cadmpeg_ir::CadIr, name: &str, expected: &[(&str, &str)]) {
    let native = sldprt_native(ir);
    let record = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .find(|feature| feature.name == name)
        .unwrap();
    for &(key, value) in expected {
        assert_eq!(record.parameters.get(key).map(String::as_str), Some(value));
    }
}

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

fn assert_parameter(ir: &cadmpeg_ir::CadIr, id: &cadmpeg_ir::features::ParameterId, expected: f64) {
    use cadmpeg_ir::design::parameter::ParameterValue;
    let parameter = ir
        .design
        .parameters
        .iter()
        .find(|parameter| &parameter.id == id)
        .unwrap();
    assert!(
        matches!(parameter.value, Some(ParameterValue::Number(value)) if (value.get() - expected).abs() < 1e-12)
    );
}

fn assert_principal_plane(
    ir: &cadmpeg_ir::CadIr,
    name: &str,
    expected: cadmpeg_ir::design::selection::PrincipalEntity,
) {
    use cadmpeg_ir::design::{
        construction::InputReference,
        feature::FeatureOperation,
        ops::datum::DatumElement,
        selection::{PickTarget, Picks},
    };
    let FeatureOperation::Datum(datum) = operation(ir, name) else {
        panic!("{name}: datum")
    };
    let DatumElement::Plane(plane) = &datum.element else {
        panic!("{name}: plane")
    };
    assert!(
        matches!(plane.inputs.as_slice(), [input] if matches!(&input.reference, Some(InputReference::Picks(selection)) if matches!(&selection.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::Principal { entity, .. } if *entity == expected)))))
    );
}

fn asserted_thickness(ir: &cadmpeg_ir::CadIr, name: &str) {
    use cadmpeg_ir::design::{
        dimension::Dimension, feature::FeatureOperation, options::Thickness,
        parameter::ParameterValue,
    };
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap();
    let thickness = match &feature.definition.operation {
        FeatureOperation::Shell(shell) => &shell.thickness,
        FeatureOperation::Thicken(thicken) => &thicken.thickness,
        other => panic!("unexpected operation: {other:?}"),
    };
    let Some(Thickness::OneSide {
        value: Some(Dimension::Parameter(id)),
        ..
    }) = thickness
    else {
        panic!("thickness: {thickness:?}")
    };
    let parameter = ir
        .design
        .parameters
        .iter()
        .find(|parameter| &parameter.id == id)
        .unwrap();
    assert!(
        matches!(parameter.value, Some(ParameterValue::Number(value)) if (value.get() - 2.032).abs() < 1e-12)
    );
}

#[test]
fn decode_reads_typed_shell() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords><Shell Name="Thin" Type="Shell" id="14" RemovedFaces="face:4" Outward="false"><Dimension Name="Thickness">0.08in</Dimension></Shell></Keywords>"#));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    asserted_thickness(decoded.ir(), "Thin");
    let native = sldprt_native(decoded.ir());
    let feature = &native.feature_histories[0].features[0];
    let design = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Thin"))
        .unwrap();
    assert_eq!(
        design
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(feature.id.as_str())
    );
    assert_eq!(feature.properties["RemovedFaces"], "face:4");
    assert_eq!(feature.properties["Outward"], "false");
    assert_eq!(feature.parameters["Thickness"], "0.08in");
}

#[test]
fn decode_reads_typed_thicken() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords><Thicken Name="Wall" Type="Thicken" id="15" Faces="face:4" BothSides="false" Reverse="true"><Dimension Name="Thickness">0.08in</Dimension></Thicken></Keywords>"#));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    asserted_thickness(decoded.ir(), "Wall");
    let native = sldprt_native(decoded.ir());
    let feature = &native.feature_histories[0].features[0];
    let design = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Wall"))
        .unwrap();
    assert_eq!(
        design
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(feature.id.as_str())
    );
    assert_eq!(feature.properties["Faces"], "face:4");
    assert_eq!(feature.properties["BothSides"], "false");
    assert_eq!(feature.properties["Reverse"], "true");
    assert_eq!(feature.parameters["Thickness"], "0.08in");
}

#[test]
fn decode_reads_positional_thicken_dimension() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::options::Thickness;
    use cadmpeg_ir::design::selection::Picks;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Wall" Type="Thicken" id="15"><Dimension Name="D1">6</Dimension></Feature></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moThicken_c", "Wall", 15)]),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let ir = decoded.ir();
    let parameter = ir
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "D1")
        })
        .expect("thickness parameter");
    let FeatureOperation::Thicken(thicken) = &ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Wall"))
        .expect("thicken feature")
        .definition
        .operation
    else {
        panic!("thicken")
    };
    assert_eq!(thicken.faces.picks, Picks::Unread);
    assert!(matches!(&thicken.thickness, Some(Thickness::OneSide {
        value: Some(Dimension::Parameter(id)), side: None,
    }) if id == &parameter.id));
    assert_eq!(parameter.value, None);
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let source = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .find(|feature| feature.name == "Wall")
        .unwrap();
    assert_eq!(source.parameters.get("D1").map(String::as_str), Some("6"));
}

#[test]
fn decode_reads_typed_scale() {
    use cadmpeg_ir::design::{feature::FeatureOperation, ops::body::TransformStep};
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Scale Name="Point" Type="Scale" id="16" Bodies="body:1" Center="1mm,2mm,3mm"><Dimension Name="Factor">2</Dimension></Scale>
            <Scale Name="Centroid" Type="Scale" id="17" Bodies="body:1" CenterType="Centroid"><Dimension Name="Factor">1.1</Dimension></Scale>
            <Scale Name="Origin" Type="Scale" id="18" Bodies="body:1" CenterType="Origin"><Dimension Name="Factor">1.2</Dimension></Scale>
            <Scale Name="Reference" Type="Scale" id="19" Bodies="body:1" CenterType="CoordinateSystem" CenterRef="csys:4"><Dimension Name="Factor">1.3</Dimension></Scale>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    for (name, properties, factor) in [
        (
            "Point",
            &[("Bodies", "body:1"), ("Center", "1mm,2mm,3mm")][..],
            "2",
        ),
        (
            "Centroid",
            &[("Bodies", "body:1"), ("CenterType", "Centroid")][..],
            "1.1",
        ),
        (
            "Origin",
            &[("Bodies", "body:1"), ("CenterType", "Origin")][..],
            "1.2",
        ),
        (
            "Reference",
            &[
                ("Bodies", "body:1"),
                ("CenterType", "CoordinateSystem"),
                ("CenterRef", "csys:4"),
            ][..],
            "1.3",
        ),
    ] {
        let FeatureOperation::TransformBodies(transform) = operation(decoded.ir(), name) else {
            panic!("scale")
        };
        assert!(matches!(
            transform.transformation.steps.as_slice(),
            [TransformStep::Scale { .. }]
        ));
        assert_native_properties(decoded.ir(), name, properties);
        assert_native_dimensions(decoded.ir(), name, &[("Factor", factor)]);
    }
}

#[test]
fn semantic_writer_retains_partial_native_scale_construction() {
    use cadmpeg_ir::design::{feature::FeatureOperation, ops::body::TransformStep};
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Scale Name="Unknown center" Type="Scale" id="71" Bodies="body:1" CenterType="Point" Center="invalid"><Dimension Name="Factor">2</Dimension><Dimension Name="ScaleX">3</Dimension></Scale>
            <Scale Name="Partial axes" Type="Scale" id="72" CenterType="Centroid"><Dimension Name="Factor">0</Dimension><Dimension Name="ScaleX">1.5</Dimension><Dimension Name="ScaleY">NaN</Dimension><Dimension Name="ScaleZ">2.5</Dimension></Scale>
        </Keywords>"#,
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
    for name in ["Unknown center", "Partial axes"] {
        let FeatureOperation::TransformBodies(transform) = operation(decoded.ir(), name) else {
            panic!("scale")
        };
        assert!(matches!(
            transform.transformation.steps.as_slice(),
            [TransformStep::Scale {
                center: None,
                factors: None
            }]
        ));
    }
    assert_native_properties(
        decoded.ir(),
        "Unknown center",
        &[
            ("Bodies", "body:1"),
            ("CenterType", "Point"),
            ("Center", "invalid"),
        ],
    );
    assert_native_properties(decoded.ir(), "Partial axes", &[("CenterType", "Centroid")]);

    for (index, feature) in decoded.ir_mut().design.features.iter_mut().enumerate() {
        feature.name = Some(format!("Renamed scale {}", index + 1));
    }
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features;
    assert_eq!(native[0].properties["Center"], "invalid");
    assert_eq!(native[0].parameters["Factor"], "2");
    assert_eq!(native[0].parameters["ScaleX"], "3");
    assert_eq!(native[1].parameters["Factor"], "0");
    assert_eq!(native[1].parameters["ScaleY"], "NaN");
    assert_eq!(native[1].parameters["ScaleX"], "1.5");
    assert_eq!(native[1].parameters["ScaleZ"], "2.5");
}

#[test]
fn decode_reads_extrusion_with_unresolved_blind_extent() {
    use cadmpeg_ir::design::{
        feature::FeatureOperation,
        ops::shared::{Limit, Span},
    };
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Boss-Extrude1" Type="BossExtrude" id="9" EndCondition="Blind"><Dimension Name="Depth">0mm</Dimension></Extrusion></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let FeatureOperation::Extrude(extrude) = operation(decoded.ir(), "Boss-Extrude1") else {
        panic!("extrude")
    };
    assert!(
        matches!(&extrude.span, Some(Span::Between { end, .. }) if matches!(&**end, Limit::Unread))
    );
    assert_native_properties(decoded.ir(), "Boss-Extrude1", &[("EndCondition", "Blind")]);
    assert_native_dimensions(decoded.ir(), "Boss-Extrude1", &[("Depth", "0mm")]);
}

#[test]
fn semantic_writer_round_trips_extrusion_with_unrecognized_end_condition() {
    use cadmpeg_ir::design::{
        feature::FeatureOperation,
        ops::shared::{Limit, Span},
    };
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Boss-Extrude1" Type="BossExtrude" id="9" EndCondition="Unrecognized" Direction="0,0,1" Face="face:1" Vertex="vertex:2"><Dimension Name="Depth">4mm</Dimension><Dimension Name="Depth2">6mm</Dimension><Dimension Name="Draft">3deg</Dimension></Extrusion></Keywords>"#,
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
    let FeatureOperation::Extrude(extrude) = operation(decoded.ir(), "Boss-Extrude1") else {
        panic!("extrude")
    };
    assert!(
        matches!(&extrude.span, Some(Span::Between { end, .. }) if matches!(&**end, Limit::Unread))
    );
    assert_native_properties(
        decoded.ir(),
        "Boss-Extrude1",
        &[("EndCondition", "Unrecognized")],
    );

    assert_eq!(
        sldprt_native(decoded.ir()).feature_histories[0].features[0].parameters["Draft"],
        "3deg"
    );
    decoded.ir_mut().design.features[0].name = Some("Renamed extrusion".into());

    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let feature = &sldprt_native(regenerated.ir()).feature_histories[0].features[0];
    assert_eq!(feature.name, "Renamed extrusion");
    assert_eq!(feature.properties["EndCondition"], "Unrecognized");
    assert_eq!(feature.properties["Direction"], "0,0,1");
    assert_eq!(feature.properties["Face"], "face:1");
    assert_eq!(feature.properties["Vertex"], "vertex:2");
    assert_eq!(feature.parameters["Depth"], "4mm");
    assert_eq!(feature.parameters["Depth2"], "6mm");
    // A rename keeps the stored text of every parameter.
    assert_eq!(feature.parameters["Draft"], "3deg");
}

#[test]
fn decode_reads_typed_draft() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Draft Name="Taper" Type="Draft" id="18" Faces="face:1,face:2" NeutralPlane="face:3" Direction="0,0,1" Outward="false"><Dimension Name="Angle">3deg</Dimension></Draft></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let FeatureOperation::Draft(draft) = operation(decoded.ir(), "Taper") else {
        panic!("draft")
    };
    let [set] = draft.sets.as_slice() else {
        panic!("draft sets")
    };
    assert!(set.angle.is_none());
    assert_native_dimensions(decoded.ir(), "Taper", &[("Angle", "3deg")]);
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::SldprtLossCode::DesignOperandUnread.kind()
            && loss.message.contains("the outward direction of a draft")
    }));
    assert_native_properties(
        decoded.ir(),
        "Taper",
        &[
            ("Faces", "face:1,face:2"),
            ("NeutralPlane", "face:3"),
            ("Direction", "0,0,1"),
            ("Outward", "false"),
        ],
    );
}

#[test]
fn decode_reads_draft_without_angle_or_outward() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Draft Name="Taper" Type="Draft" id="18" Faces="face:1,face:2" NeutralPlane="face:3" Direction="0,0,1"/></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let FeatureOperation::Draft(draft) = operation(decoded.ir(), "Taper") else {
        panic!("draft")
    };
    assert!(draft.sets.iter().all(|set| set.angle.is_none()));
    assert_native_properties(
        decoded.ir(),
        "Taper",
        &[
            ("Faces", "face:1,face:2"),
            ("NeutralPlane", "face:3"),
            ("Direction", "0,0,1"),
        ],
    );
    let native = sldprt_native(decoded.ir());
    assert!(!native.feature_histories[0].features[0]
        .properties
        .contains_key("Outward"));
}

#[test]
fn decode_reads_absent_feature_selections() {
    use cadmpeg_ir::design::{feature::FeatureOperation, selection::Picks};
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Chamfer Name="Bevel" Type="Chamfer" id="31"><Dimension Name="Distance">2mm</Dimension></Chamfer>
            <Shell Name="Thin" Type="Shell" id="32" Outward="false"><Dimension Name="Thickness">1mm</Dimension></Shell>
            <Draft Name="Taper" Type="Draft" id="33" Direction="0,0,1" Outward="false"><Dimension Name="Angle">3deg</Dimension></Draft>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let FeatureOperation::Chamfer(chamfer) = operation(decoded.ir(), "Bevel") else {
        panic!("chamfer")
    };
    assert!(matches!(chamfer.sets.as_slice(), [set] if matches!(set.edges.picks, Picks::Unread)));
    let FeatureOperation::Shell(shell) = operation(decoded.ir(), "Thin") else {
        panic!("shell")
    };
    assert!(matches!(shell.removed.picks, Picks::Unread));
    let FeatureOperation::Draft(draft) = operation(decoded.ir(), "Taper") else {
        panic!("draft")
    };
    assert!(
        matches!(draft.sets.as_slice(), [set] if matches!(&set.faces, Some(faces) if matches!(faces.picks, Picks::Unread)))
    );
    assert!(draft.neutral.is_none());
}

#[test]
fn decode_reads_typed_combine() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Combine Name="Union" Type="Combine" id="19" Target="body:1" Tools="body:2,body:3" Operation="Join"/></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(matches!(
        operation(decoded.ir(), "Union"),
        FeatureOperation::Combine(_)
    ));
    assert_native_properties(
        decoded.ir(),
        "Union",
        &[
            ("Target", "body:1"),
            ("Tools", "body:2,body:3"),
            ("Operation", "Join"),
        ],
    );
}

#[test]
fn decode_reads_delete_and_keep_body() {
    use cadmpeg_ir::design::{feature::FeatureOperation, ops::body::Retention};
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <DeleteBody Name="Discard" Type="DeleteBody" id="20" Bodies="body:2,body:3"/>
            <KeepBody Name="Isolate" Type="KeepBody" id="21" Bodies="body:1"/>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    for (name, bodies, retention) in [
        ("Discard", "body:2,body:3", Retention::DeleteSelected),
        ("Isolate", "body:1", Retention::KeepSelected),
    ] {
        let FeatureOperation::DeleteBodies(delete) = operation(decoded.ir(), name) else {
            panic!("delete bodies")
        };
        assert_eq!(delete.retain, Some(retention));
        assert_native_properties(decoded.ir(), name, &[("Bodies", bodies)]);
    }
}

#[test]
fn decode_resolves_sparse_body_delete_keep_operation() {
    use cadmpeg_ir::design::{feature::FeatureOperation, selection::Picks};
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Body-Delete/Keep 1" Type="Body-Delete/Keep " id="20"/></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let FeatureOperation::DeleteBodies(delete) = operation(decoded.ir(), "Body-Delete/Keep 1")
    else {
        panic!("delete bodies")
    };
    assert!(matches!(delete.bodies.picks, Picks::Unread));
    assert_eq!(delete.retain, None);
}

#[test]
fn decode_reads_typed_delete_face() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><DeleteFace Name="Remove Boss" Type="DeleteFace" id="20" Faces="face:4,face:5" Heal="true"/></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(matches!(
        operation(decoded.ir(), "Remove Boss"),
        FeatureOperation::DeleteFaces(_)
    ));
    assert_native_properties(
        decoded.ir(),
        "Remove Boss",
        &[("Faces", "face:4,face:5"), ("Heal", "true")],
    );
}

#[test]
fn decode_reads_typed_replace_face() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><ReplaceFace Name="Patch" Type="ReplaceFace" id="21" Faces="face:4,face:5" ReplacementFaces="face:8"/></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(matches!(
        operation(decoded.ir(), "Patch"),
        FeatureOperation::ReplaceFaces(_)
    ));
    assert_native_properties(
        decoded.ir(),
        "Patch",
        &[("Faces", "face:4,face:5"), ("ReplacementFaces", "face:8")],
    );
}

#[test]
fn decode_reads_all_move_face_forms() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><MoveFace Name="Offset" Type="MoveFace" id="21" Faces="face:1" Mode="Offset"><Dimension Name="Distance">2mm</Dimension></MoveFace><MoveFace Name="Translate" Type="MoveFace" id="22" Faces="face:2" Mode="Translate" Direction="1,0,0"><Dimension Name="Distance">3mm</Dimension></MoveFace><MoveFace Name="Rotate" Type="MoveFace" id="23" Faces="face:3" Mode="Rotate" AxisOrigin="1mm,2mm,3mm" AxisDirection="0,0,1"><Dimension Name="Angle">15deg</Dimension></MoveFace></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    for (name, properties, dimension) in [
        (
            "Offset",
            &[("Faces", "face:1"), ("Mode", "Offset")][..],
            ("Distance", "2mm"),
        ),
        (
            "Translate",
            &[
                ("Faces", "face:2"),
                ("Mode", "Translate"),
                ("Direction", "1,0,0"),
            ][..],
            ("Distance", "3mm"),
        ),
        (
            "Rotate",
            &[
                ("Faces", "face:3"),
                ("Mode", "Rotate"),
                ("AxisOrigin", "1mm,2mm,3mm"),
                ("AxisDirection", "0,0,1"),
            ][..],
            ("Angle", "15deg"),
        ),
    ] {
        assert!(matches!(
            operation(decoded.ir(), name),
            FeatureOperation::MoveFaces(_)
        ));
        assert_native_properties(decoded.ir(), name, properties);
        assert_native_dimensions(decoded.ir(), name, &[dimension]);
    }
}

#[test]
fn decode_reads_typed_dome() {
    use cadmpeg_ir::design::{dimension::Dimension, feature::FeatureOperation};
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Dome Name="Crown" Type="Dome" id="24" Faces="face:9" Elliptical="false" Reverse="false"><Dimension Name="Height">0.25in</Dimension></Dome></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let FeatureOperation::Dome(dome) = operation(decoded.ir(), "Crown") else {
        panic!("dome")
    };
    let Some(Dimension::Parameter(height)) = &dome.height else {
        panic!("height")
    };
    assert_parameter(decoded.ir(), height, 6.35);
    assert_native_properties(
        decoded.ir(),
        "Crown",
        &[
            ("Faces", "face:9"),
            ("Elliptical", "false"),
            ("Reverse", "false"),
        ],
    );
}

#[test]
fn semantic_writer_retains_partial_native_dome_construction() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Dome Name="Partial dome" Type="Dome" id="25" Faces="face:12" Elliptical="true" Reverse="invalid"><Dimension Name="Height">NaNmm</Dimension></Dome></Keywords>"#,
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
    let FeatureOperation::Dome(dome) = operation(decoded.ir(), "Partial dome") else {
        panic!("dome")
    };
    assert!(dome.height.is_none());
    assert_native_properties(
        decoded.ir(),
        "Partial dome",
        &[
            ("Faces", "face:12"),
            ("Elliptical", "true"),
            ("Reverse", "invalid"),
        ],
    );

    decoded.ir_mut().design.features[0].name = Some("Renamed dome".into());
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features[0];
    assert_eq!(native.parameters["Height"], "NaNmm");
    assert_eq!(native.properties["Reverse"], "invalid");
    assert_eq!(native.properties["Elliptical"], "true");
}

#[test]
fn semantic_writer_round_trips_principal_reference_planes() {
    use cadmpeg_ir::design::{
        construction::InputReference, ops::datum::DatumElement, selection::Picks,
    };
    use cadmpeg_ir::design::{feature::FeatureOperation, selection::PrincipalEntity};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Vorne" Type="Ebene" id="2"/><Feature Name="Oben" Type="Ebene" id="3"/><Feature Name="Rechts" Type="Ebene" id="4"/><Feature Name="Plane2" Type="Plane" id="39"/><Feature Name="Reserved-shaped custom record" Type="Ebene" id="2" NativeRole="custom"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[
            ("moRefPlane_c", "Vorne", 2),
            ("moRefPlane_c", "Oben", 3),
            ("moRefPlane_c", "Rechts", 4),
        ]),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    for (name, plane) in [
        ("Vorne", PrincipalEntity::XyPlane),
        ("Oben", PrincipalEntity::XzPlane),
        ("Rechts", PrincipalEntity::YzPlane),
    ] {
        assert_principal_plane(decoded.ir(), name, plane);
    }
    assert!(matches!(
        operation(decoded.ir(), "Plane2"),
        FeatureOperation::Datum(_)
    ));
    let FeatureOperation::Datum(custom) = operation(decoded.ir(), "Reserved-shaped custom record")
    else {
        panic!("custom datum")
    };
    assert!(
        matches!(&custom.element, DatumElement::Plane(plane) if matches!(plane.inputs.as_slice(), [input] if matches!(&input.reference, Some(InputReference::Picks(selection)) if matches!(selection.picks, Picks::Unread))))
    );
    assert_native_properties(
        decoded.ir(),
        "Reserved-shaped custom record",
        &[("NativeRole", "custom")],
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
    for (name, plane) in [
        ("Vorne", PrincipalEntity::XyPlane),
        ("Oben", PrincipalEntity::XzPlane),
        ("Rechts", PrincipalEntity::YzPlane),
    ] {
        assert_principal_plane(regenerated.ir(), name, plane);
    }
    assert_eq!(
        sldprt_native(regenerated.ir()).feature_histories[0].features[0].kind,
        "Ebene"
    );
}

#[test]
fn semantic_writer_round_trips_legacy_principal_plane_triplet() {
    use cadmpeg_ir::design::selection::PrincipalEntity;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="A" Type="LocalizedPlane" id="2"/><Feature Name="B" Type="LocalizedPlane" id="3"/><Feature Name="C" Type="LocalizedPlane" id="4"/></Keywords>"#,
    ));
    let decoded = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap(),
    );
    for (name, plane) in [
        ("A", PrincipalEntity::XyPlane),
        ("B", PrincipalEntity::XzPlane),
        ("C", PrincipalEntity::YzPlane),
    ] {
        assert_principal_plane(decoded.ir(), name, plane);
    }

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
    for (name, plane) in [
        ("A", PrincipalEntity::XyPlane),
        ("B", PrincipalEntity::XzPlane),
        ("C", PrincipalEntity::YzPlane),
    ] {
        assert_principal_plane(regenerated.ir(), name, plane);
    }
}

#[test]
fn semantic_writer_round_trips_sparse_localized_offset_plane() {
    use cadmpeg_ir::design::{
        construction::ScalarDimension, dimension::Dimension, feature::FeatureOperation,
        ops::datum::DatumElement,
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Plano2" Type="Plano" id="549"><Dimension Name="D1">3</Dimension></Feature></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moRefPlane_c", "Plano2", 549)]),
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &source,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let FeatureOperation::Datum(datum) = operation(decoded.ir(), "Plano2") else {
        panic!("datum")
    };
    let DatumElement::Plane(plane) = &datum.element else {
        panic!("plane")
    };
    assert!(plane.inputs.iter().any(|input| matches!(&input.value, Some(ScalarDimension::Length(Dimension::Literal(value))) if value.get() == 3.0)), "plane: {plane:?}");
    assert_native_dimensions(decoded.ir(), "Plano2", &[("D1", "3")]);

    crate::test_support::set_dimension(
        &mut decoded.ir_mut(),
        "D1",
        -4.5,
        cadmpeg_ir::design::units::UnitSymbol::Mm,
    );
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features[0];
    assert_eq!(native.kind, "Plano");
    assert_eq!(native.parameters["D1"], "-4.5mm");
    assert!(!native.properties.contains_key("Reference"));
    assert!(!native.properties.contains_key("Plane"));
    let FeatureOperation::Datum(datum) = operation(regenerated.ir(), "Plano2") else {
        panic!("datum")
    };
    let DatumElement::Plane(plane) = &datum.element else {
        panic!("plane")
    };
    assert!(
        plane.inputs.iter().any(|input| match &input.value {
            Some(ScalarDimension::Length(Dimension::Literal(value))) => value.get() == -4.5,
            Some(ScalarDimension::Length(Dimension::Parameter(id))) => {
                assert_parameter(regenerated.ir(), id, -4.5);
                true
            }
            _ => false,
        }),
        "plane: {plane:?}"
    );
}
