// SPDX-License-Identifier: Apache-2.0
//! Semantic writer tests.

use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::native::sldprt_native;
use crate::test_support::parasolid::triangle_body;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::SldprtCodec;

const EPS_ANGLE: f64 = 1.0e-12;

#[test]
fn decode_reads_flex_operations() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::body::FlexKind;
    use cadmpeg_ir::design::parameter::{ParameterOwner, ParameterValue};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Flex Name="Bend" Type="Flex" id="44" Mode="Bending" Axis="0,1,0"><Dimension Name="Angle">30deg</Dimension></Flex></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let feature = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Bend"))
        .unwrap();
    let FeatureOperation::Flex(flex) = &feature.definition.operation else {
        panic!("flex")
    };
    assert!(matches!(flex.kind, FlexKind::Native(_)));
    let native = sldprt_native(decoded.ir());
    let record = native.feature_histories[0]
        .features
        .iter()
        .find(|record| {
            feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(record.id.as_str())
        })
        .unwrap();
    assert_eq!(record.properties["Mode"], "Bending");
    assert_eq!(record.properties["Axis"], "0,1,0");
    let parameter = decoded
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter.owner == Some(ParameterOwner::Feature(feature.id.clone()))
                && parameter
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == "Angle")
        })
        .unwrap();
    assert!(
        matches!(parameter.value, Some(ParameterValue::Number(value)) if (value.get() - std::f64::consts::FRAC_PI_6).abs() < EPS_ANGLE)
    );
}

#[test]
fn decode_reads_all_flex_modes() {
    use cadmpeg_ir::design::feature::FeatureOperation;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Flex Name="Bend" Type="Flex" id="1" Mode="Bending" Axis="1,0,0"><Dimension Name="Angle">10deg</Dimension></Flex>
            <Flex Name="Twist" Type="Flex" id="2" Mode="Twisting" Axis="0,1,0"><Dimension Name="Angle">20deg</Dimension></Flex>
            <Flex Name="Taper" Type="Flex" id="3" Mode="Tapering" Axis="0,0,1"><Dimension Name="Factor">1.5</Dimension></Flex>
            <Flex Name="Stretch" Type="Flex" id="4" Mode="Stretching" Axis="1,1,0"><Dimension Name="Distance">8mm</Dimension></Flex>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let native = sldprt_native(decoded.ir());
    for (name, mode, axis, dimension, text) in [
        ("Bend", "Bending", "1,0,0", "Angle", "10deg"),
        ("Twist", "Twisting", "0,1,0", "Angle", "20deg"),
        ("Taper", "Tapering", "0,0,1", "Factor", "1.5"),
        ("Stretch", "Stretching", "1,1,0", "Distance", "8mm"),
    ] {
        let feature = decoded
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap();
        assert!(matches!(
            feature.definition.operation,
            FeatureOperation::Flex(_)
        ));
        let record = native.feature_histories[0]
            .features
            .iter()
            .find(|record| {
                feature
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some(record.id.as_str())
            })
            .unwrap();
        assert_eq!(record.properties["Mode"], mode);
        assert_eq!(record.properties["Axis"], axis);
        assert_eq!(record.parameters[dimension], text);
    }
}

#[test]
fn semantic_writer_retains_partial_native_flex_construction() {
    use cadmpeg_ir::design::feature::FeatureOperation;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Flex Name="Axis" Type="Flex" id="1" Mode="Bending" Axis="0,0,0"><Dimension Name="Angle">10deg</Dimension></Flex>
            <Flex Name="Angle" Type="Flex" id="2" Mode="Twisting" Axis="0,1,0"><Dimension Name="Angle">NaNrad</Dimension></Flex>
            <Flex Name="Taper" Type="Flex" id="3" Mode="Tapering" Axis="0,0,1"><Dimension Name="Factor">0</Dimension></Flex>
            <Flex Name="Stretch" Type="Flex" id="4" Mode="Stretching" Axis="1,0,0"><Dimension Name="Distance">infmm</Dimension></Flex>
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
    assert_eq!(decoded.ir().design.features.len(), 4);
    for feature in &decoded.ir().design.features {
        assert!(matches!(
            feature.definition.operation,
            FeatureOperation::Flex(_)
        ));
        assert!(feature.native_ref.is_some());
    }

    for (index, feature) in decoded.ir_mut().design.features.iter_mut().enumerate() {
        feature.name = Some(format!("Renamed flex {}", index + 1));
    }
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features;
    assert_eq!(native[0].properties["Axis"], "0,0,0");
    assert_eq!(native[1].parameters["Angle"], "NaNrad");
    assert_eq!(native[2].parameters["Factor"], "0");
    assert_eq!(native[3].parameters["Distance"], "infmm");
}

#[test]
fn decode_reads_native_feature_leaf_text() {
    use crate::records::FeatureContent;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><MacroFeature Name="Custom" Type="Macro" id="70">prefix<Dimension Name="A">1</Dimension><Definition Name="Payload" Type="Definition" Language="expr">a &amp; b &lt; c</Definition>suffix<Dimension Name="B">2</Dimension></MacroFeature></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let native = sldprt_native(decoded.ir());
    let definition = native.feature_histories[0]
        .features
        .iter()
        .find(|feature| feature.xml_tag == "Definition")
        .unwrap();
    assert_eq!(definition.text.as_deref(), Some("a & b < c"));
    assert_eq!(definition.properties["Language"], "expr");
    assert!(definition.tree_parent.is_some());
    let macro_feature = native.feature_histories[0]
        .features
        .iter()
        .find(|feature| feature.xml_tag == "MacroFeature")
        .unwrap();
    assert_eq!(
        macro_feature.content,
        [
            FeatureContent::Text("prefix".into()),
            FeatureContent::Dimension("A".into()),
            FeatureContent::Feature(definition.id.clone()),
            FeatureContent::Text("suffix".into()),
            FeatureContent::Dimension("B".into()),
        ]
    );
    assert!(decoded.ir().design.features.iter().any(|feature| feature
        .native_ref
        .as_ref()
        .map(cadmpeg_ir::ids::Identity::as_str)
        == Some(macro_feature.id.as_str())));
}
