// SPDX-License-Identifier: Apache-2.0
//! Semantic writer tests.

use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::native::sldprt_native;
use crate::test_support::parasolid::triangle_body;
const EPS_SCALAR_ROUND_TRIP: f64 = 1.0e-12;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::SldprtCodec;

#[test]
fn decode_reads_flex_operations() {
    use cadmpeg_ir::features::direct_edit::FlexMode;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Flex Name="Bend" Type="Flex" id="44" Mode="Bending" Axis="0,1,0"><Dimension Name="Angle">30deg</Dimension></Flex></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let FeatureDefinition::Operation(FeatureOperation::Flex { axis, mode }) =
        decoded.ir().model.features[0].evaluation.definition()
    else {
        panic!("typed flex feature");
    };
    assert_eq!(
        axis.map(cadmpeg_ir::features::geometry::FeatureDirection3::get),
        Some(cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0))
    );
    assert!(matches!(
        mode,
        FlexMode::Bending { angle }
            if (angle.get() - std::f64::consts::FRAC_PI_6).abs() < 1.0e-12
    ));
}

#[test]
fn decode_reads_all_flex_modes() {
    use cadmpeg_ir::features::direct_edit::FlexMode;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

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
    for feature in &decoded.ir().model.features {
        let FeatureDefinition::Operation(FeatureOperation::Flex { axis, mode }) =
            feature.evaluation.definition()
        else {
            panic!("untyped flex feature");
        };
        let (expected_axis, expected, read) = match (feature.name.as_deref().unwrap(), mode) {
            ("Bend", FlexMode::Bending { angle }) => {
                ([1.0, 0.0, 0.0], 10.0_f64.to_radians(), angle.get())
            }
            ("Twist", FlexMode::Twisting { angle }) => {
                ([0.0, 1.0, 0.0], 20.0_f64.to_radians(), angle.get())
            }
            ("Taper", FlexMode::Tapering { factor }) => ([0.0, 0.0, 1.0], 1.5, factor.get()),
            ("Stretch", FlexMode::Stretching { distance }) => {
                ([1.0, 1.0, 0.0], 8.0, distance.get())
            }
            other => panic!("unexpected flex {other:?}"),
        };
        assert!(
            (read - expected).abs() < EPS_SCALAR_ROUND_TRIP,
            "{feature:?}"
        );
        let axis = axis.expect("a stated axis").get();
        for (read, expected) in [axis.x, axis.y, axis.z].into_iter().zip(expected_axis) {
            assert!(
                (read - expected).abs() < EPS_SCALAR_ROUND_TRIP,
                "{feature:?}"
            );
        }
    }
}

#[test]
fn semantic_writer_retains_partial_native_flex_construction() {
    use cadmpeg_ir::features::direct_edit::{FlexForm, FlexMode};
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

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
    assert_eq!(decoded.ir().model.features.len(), 4);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Flex {
            axis: None,
            mode: FlexMode::Bending { .. },
        })
    ));
    for (index, form) in [FlexForm::Twisting, FlexForm::Tapering, FlexForm::Stretching]
        .into_iter()
        .enumerate()
    {
        assert!(matches!(
            decoded.ir().model.features[index + 1].evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::Flex {
                axis: Some(_),
                mode: FlexMode::Unresolved { form: Some(actual) },
            }) if *actual == form
        ));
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
    use cadmpeg_ir::features::FeatureSourceContent;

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
    let neutral_macro = decoded
        .ir()
        .model
        .features
        .iter()
        .find(|feature| feature.source_tag.as_deref() == Some("MacroFeature"))
        .unwrap();
    assert!(matches!(
        &*neutral_macro.source_content,
        [
            FeatureSourceContent::Text(prefix),
            FeatureSourceContent::Parameter(_),
            FeatureSourceContent::Feature(_),
            FeatureSourceContent::Text(suffix),
            FeatureSourceContent::Parameter(_),
        ] if prefix == "prefix" && suffix == "suffix"
    ));
    let neutral_definition = decoded
        .ir()
        .model
        .features
        .iter()
        .find(|feature| feature.source_tag.as_deref() == Some("Definition"))
        .unwrap();
    assert_eq!(neutral_definition.source_text.as_deref(), Some("a & b < c"));
}
