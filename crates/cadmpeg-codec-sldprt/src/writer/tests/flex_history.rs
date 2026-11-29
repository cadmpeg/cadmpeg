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
fn semantic_writer_round_trips_flex_operations() {
    use cadmpeg_ir::features::direct_edit::FlexMode;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::scalar::Angle;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Flex Name="Bend" Type="Flex" id="44" Mode="Bending" Axis="0,1,0"><Dimension Name="Angle">30deg</Dimension></Flex></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    {
        let mut ir_edit = decoded.ir_mut();
        let updated_ir_edit_evaluation = &mut ir_edit.model.features[0].evaluation;
        let mut updated_ir_edit_definition = updated_ir_edit_evaluation.definition().clone();
        let FeatureDefinition::Operation(FeatureOperation::Flex { axis, mode }) =
            &mut updated_ir_edit_definition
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
        *mode = FlexMode::Twisting {
            angle: Angle::new(0.75).unwrap(),
        };
        updated_ir_edit_evaluation.set_definition(updated_ir_edit_definition);
    }

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    assert_eq!(
        sldprt_native(regenerated.ir()).feature_histories[0].features[0].xml_tag,
        "Flex"
    );
    assert!(matches!(
        regenerated.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Flex {
            axis,
            mode: FlexMode::Twisting { angle },
        }) if axis.map(cadmpeg_ir::features::geometry::FeatureDirection3::get) == Some(cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0))
            && (angle.get() - 0.75).abs() < 1.0e-12
    ));
}

#[test]
fn semantic_writer_round_trips_all_flex_modes() {
    use cadmpeg_ir::features::direct_edit::FlexMode;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::scalar::{Angle, Length};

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
    let mut decoded = EditableDecodeResult::from(decoded);
    for feature in &mut decoded.ir_mut().model.features {
        feature.evaluation.edit(|definition, _| {
            if let FeatureDefinition::Operation(FeatureOperation::Flex { mode, .. }) = definition {
                *mode = match feature.name.as_deref().unwrap() {
                    "Bend" => FlexMode::Bending {
                        angle: Angle::new(0.1).unwrap(),
                    },
                    "Twist" => FlexMode::Twisting {
                        angle: Angle::new(0.2).unwrap(),
                    },
                    "Taper" => FlexMode::Tapering {
                        factor: cadmpeg_ir::scalar::PositiveReal::new(2.0).unwrap(),
                    },
                    "Stretch" => FlexMode::Stretching {
                        distance: Length::new(12.0).unwrap(),
                    },
                    name => panic!("unexpected flex {name}"),
                };
            } else {
                panic!("untyped flex feature");
            }
        });
    }

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let modes = regenerated
        .ir()
        .model
        .features
        .iter()
        .map(|feature| feature.evaluation.definition())
        .collect::<Vec<_>>();
    assert!(matches!(
        modes[0],
        FeatureDefinition::Operation(
            FeatureOperation::Flex { mode: FlexMode::Bending { angle }, .. }
        )
            if (angle.get() - 0.1).abs() < 1.0e-12
    ));
    assert!(matches!(
        modes[1],
        FeatureDefinition::Operation(
            FeatureOperation::Flex { mode: FlexMode::Twisting { angle }, .. }
        )
            if (angle.get() - 0.2).abs() < 1.0e-12
    ));
    assert!(matches!(
        modes[2],
        FeatureDefinition::Operation(
            FeatureOperation::Flex { mode: FlexMode::Tapering { factor }, .. }
        )
            if (factor.get() - 2.0).abs() < EPS_SCALAR_ROUND_TRIP
    ));
    assert!(matches!(
        modes[3],
        FeatureDefinition::Operation(
            FeatureOperation::Flex { mode: FlexMode::Stretching { distance }, .. }
        )
            if (distance.get() - 12.0).abs() < 1.0e-12
    ));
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

    for index in 0..4 {
        let mut detached = decoded.ir().clone();
        detached.model.features[index].native_ref = None;
        let error = crate::test_support::plan_fixture_write_with_native_envelope_declined(
            &detached,
            decoded.source_fidelity(),
        );
        assert!(error.contains("unresolved flex construction"));
    }

    for (index, feature) in decoded.ir_mut().model.features.iter_mut().enumerate() {
        feature.name = Some(format!("Renamed flex {}", index + 1));
    }
    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features;
    assert_eq!(native[0].properties["Axis"], "0,0,0");
    assert_eq!(native[1].parameters["Angle"], "NaNrad");
    assert_eq!(native[2].parameters["Factor"], "0");
    assert_eq!(native[3].parameters["Distance"], "infmm");
}

#[test]
fn semantic_writer_preserves_native_feature_leaf_text() {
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
    let mut decoded = EditableDecodeResult::from(decoded);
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
    {
        let mut ir_edit = decoded.ir_mut();
        let neutral_macro = ir_edit
            .model
            .features
            .iter_mut()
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
        let mut source_content = neutral_macro.source_content.to_vec();
        let FeatureSourceContent::Text(prefix) = &mut source_content[0] else {
            unreachable!()
        };
        *prefix = "lead & more".into();
        neutral_macro.source_content = source_content.try_into().unwrap();
        let neutral_definition = ir_edit
            .model
            .features
            .iter_mut()
            .find(|feature| feature.source_tag.as_deref() == Some("Definition"))
            .unwrap();
        assert_eq!(neutral_definition.source_text.as_deref(), Some("a & b < c"));
        neutral_definition.source_tag = Some("FormulaPayload".into());
        neutral_definition.source_text = Some("x > 1 & y < 2".into());
    }

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let native = sldprt_native(regenerated.ir());
    let definition = native.feature_histories[0]
        .features
        .iter()
        .find(|feature| feature.xml_tag == "FormulaPayload")
        .unwrap();
    assert_eq!(definition.text.as_deref(), Some("x > 1 & y < 2"));
    assert_eq!(definition.properties["Language"], "expr");
    assert!(definition.tree_parent.is_some());
    let neutral_definition = regenerated
        .ir()
        .model
        .features
        .iter()
        .find(|feature| feature.source_tag.as_deref() == Some("FormulaPayload"))
        .unwrap();
    assert_eq!(
        neutral_definition.source_text.as_deref(),
        Some("x > 1 & y < 2")
    );
    let macro_feature = native.feature_histories[0]
        .features
        .iter()
        .find(|feature| feature.xml_tag == "MacroFeature")
        .unwrap();
    assert_eq!(
        macro_feature.content,
        [
            FeatureContent::Text("lead & more".into()),
            FeatureContent::Dimension("A".into()),
            FeatureContent::Feature(definition.id.clone()),
            FeatureContent::Text("suffix".into()),
            FeatureContent::Dimension("B".into()),
        ]
    );
}

#[test]
fn semantic_writer_removes_deleted_history_records() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Keep" SourceIndex="0"/><Configuration Name="Delete" SourceIndex="1"/><Feature Name="Keep" Type="Custom" id="80"/><Feature Name="Delete" Type="Custom" id="81"/></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    decoded
        .ir_mut()
        .model
        .features
        .retain(|feature| feature.name.as_deref() == Some("Keep"));
    decoded
        .ir_mut()
        .model
        .configurations
        .retain(|configuration| configuration.name.as_deref() == Some("Keep"));

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    assert_eq!(regenerated.ir().model.features.len(), 1);
    assert_eq!(
        regenerated.ir().model.features[0].name.as_deref(),
        Some("Keep")
    );
    assert_eq!(regenerated.ir().model.configurations.len(), 1);
    assert_eq!(
        regenerated.ir().model.configurations[0].name.as_deref(),
        Some("Keep")
    );
}

#[test]
fn semantic_writer_reorders_nested_history_records() {
    use crate::records::FeatureContent;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Folder Name="Parent" Type="Folder" id="90">prefix<Item Name="A" Type="Custom" id="91"/>middle<Item Name="B" Type="Custom" id="92"/></Folder></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    for feature in &mut decoded.ir_mut().model.features {
        match feature.name.as_deref() {
            Some("A") => feature.ordinal = 2,
            Some("B") => feature.ordinal = 1,
            _ => {}
        }
    }

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let native = sldprt_native(regenerated.ir());
    let history = &native.feature_histories[0];
    let parent = history
        .features
        .iter()
        .find(|feature| feature.name == "Parent")
        .unwrap();
    let child_names = parent
        .content
        .iter()
        .filter_map(|item| match item {
            FeatureContent::Feature(id) => history
                .features
                .iter()
                .find(|feature| &feature.id == id)
                .map(|feature| feature.name.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(child_names, ["B", "A"]);
    assert!(matches!(
        parent.content[0],
        FeatureContent::Text(ref text) if text == "prefix"
    ));
    assert!(matches!(
        parent.content[2],
        FeatureContent::Text(ref text) if text == "middle"
    ));
}
