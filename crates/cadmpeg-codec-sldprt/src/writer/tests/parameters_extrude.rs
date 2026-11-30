// SPDX-License-Identifier: Apache-2.0
//! Semantic writer tests.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::native::sldprt_native;
use crate::test_support::parasolid::entity51;
use crate::test_support::parasolid::owned_triangle;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

#[test]
fn decode_reads_parameter_dependencies() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Equations" Type="EquationDriven" id="7"><Dimension Name="Base" EquationId="D1@Equations">2mm</Dimension><Dimension Name="Wall Thickness">4mm</Dimension><Dimension Name="Datum &quot;A&quot;">1mm</Dimension><Dimension Name="Driven" EquationId="D2@Equations">&quot;Wall Thickness&quot; + &quot;Datum &quot;&quot;A&quot;&quot;&quot; + D1@Equations + &quot;Wall Thickness&quot;</Dimension></Feature></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &source,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert_eq!(decoded.ir().model.parameters.len(), 4);
    assert_eq!(
        decoded.ir().model.parameters[3].dependencies.as_slice(),
        vec![
            decoded.ir().model.parameters[1].id.clone(),
            decoded.ir().model.parameters[2].id.clone(),
            decoded.ir().model.parameters[0].id.clone(),
        ]
    );
}

/// The decoder orders a parameter after the parameters it depends on; the
/// stored dimension order of an unedited parameter order is written as
/// stored.
#[test]
fn semantic_writer_keeps_the_stored_order_of_a_forward_parameter_dependency() {
    use crate::records::FeatureContent;
    use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
    use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken};
    use cadmpeg_ir::features::parameters::ParameterValue;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Sketch1" Type="Sketch" id="6"/><Feature Name="Equations" Type="EquationDriven" id="7"><Dimension Name="Result">Input + 1</Dimension><Dimension Name="Input">2</Dimension></Feature></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &source,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let mut parameter_order = decoded
        .ir()
        .model
        .parameters
        .iter()
        .map(|parameter| (parameter.ordinal, parameter.name.as_str()))
        .collect::<Vec<_>>();
    parameter_order.sort_unstable();
    assert_eq!(parameter_order, vec![(0, "Input"), (1, "Result")]);

    let input = decoded
        .ir()
        .model
        .parameters
        .iter()
        .find(|parameter| parameter.name == "Input")
        .unwrap()
        .id
        .clone();
    let result = decoded
        .ir()
        .model
        .parameters
        .iter()
        .find(|parameter| parameter.name == "Result")
        .unwrap()
        .id
        .clone();
    decoded
        .ir_mut()
        .edit(&cadmpeg_ir::report::strictness::Strictness::default())
        .unwrap()
        .set_parameter_expression(
            &result,
            Expression::Source {
                dialect: ExpressionDialect::SolidWorks,
                tokens: vec![
                    ExpressionToken::Reference(ParameterRef {
                        through: None,
                        target: RefTarget::Parameter(input),
                    }),
                    ExpressionToken::Text(" + 2".into()),
                ],
                unplaced: Vec::new(),
            },
        )
        .unwrap();
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let feature = &sldprt_native(regenerated.ir()).feature_histories[0].features[1];
    assert_eq!(
        feature
            .content
            .iter()
            .filter_map(|content| match content {
                FeatureContent::Dimension(name) => Some(name.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        vec!["Result", "Input"]
    );
    let result = regenerated
        .ir()
        .model
        .parameters
        .iter()
        .find(|parameter| parameter.name == "Result")
        .unwrap();
    assert_eq!(result.expression, "Input + 2");
    assert_eq!(result.value, Some(ParameterValue::Integer(4)));
    assert_eq!(result.dependencies.len(), 1);
}

#[test]
fn decode_reads_owner_qualified_parameters() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Sketch1" Type="Sketch" id="10"><Dimension Name="D1">2mm</Dimension></Feature><Feature Name="Sketch2" Type="Sketch" id="11"><Dimension Name="D1">3mm</Dimension></Feature><Feature Name="Equations" Type="EquationDriven" id="12"><Dimension Name="Result">D1@Sketch1 * 2</Dimension></Feature></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let sketch1 = decoded
        .ir()
        .model
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Sketch1"))
        .unwrap();
    let sketch1_parameter = decoded
        .ir()
        .model
        .parameters
        .iter()
        .find(|parameter| parameter.owner.as_ref() == Some(&sketch1.id) && parameter.name == "D1")
        .unwrap()
        .id
        .clone();
    {
        let mut ir_edit = decoded.ir_mut();
        let result = ir_edit
            .model
            .parameters
            .iter_mut()
            .find(|parameter| parameter.name == "Result")
            .unwrap();
        assert_eq!(
            result.dependencies.as_slice(),
            vec![sketch1_parameter.clone()]
        );
    }
}

#[test]
fn semantic_writer_rewrites_parameter_owners_when_features_are_renamed() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Sketch1" Type="Sketch" id="10"><Dimension Name="Width" EquationId="D1@Sketch1">2mm</Dimension></Feature><Feature Name="Equations" Type="EquationDriven" id="11"><Dimension Name="Result">D1@Sketch1 * 2</Dimension></Feature></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    decoded
        .ir_mut()
        .design
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Sketch1"))
        .unwrap()
        .name = Some("Profile".into());
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    assert!(regenerated
        .ir()
        .model
        .features
        .iter()
        .any(|feature| feature.name.as_deref() == Some("Profile")));
    let width = regenerated
        .ir()
        .model
        .parameters
        .iter()
        .find(|parameter| parameter.name == "Width")
        .unwrap();
    assert_eq!(width.properties["EquationId"], "D1@Profile");
    let result = regenerated
        .ir()
        .model
        .parameters
        .iter()
        .find(|parameter| parameter.name == "Result")
        .unwrap();
    assert_eq!(result.expression, "D1@Profile * 2");
    assert_eq!(result.dependencies.as_slice(), vec![width.id.clone()]);
}

#[test]
fn semantic_writer_preserves_empty_dimensions() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="Depth">12mm</Dimension><Dimension Name="External" Driven="true"/></Extrusion></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &source,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let empty = decoded
        .ir()
        .model
        .parameters
        .iter()
        .find(|parameter| parameter.name == "External")
        .unwrap();
    assert_eq!(empty.expression, "");
    assert_eq!(empty.value, None);
    crate::test_support::set_dimension(
        &mut decoded.ir_mut(),
        "Depth",
        20.0,
        cadmpeg_ir::design::units::UnitSymbol::Mm,
    );
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let feature = &sldprt_native(regenerated.ir()).feature_histories[0].features[0];
    assert_eq!(feature.parameters["External"], "");
    assert_eq!(feature.dimension_properties["External"]["Driven"], "true");
}

#[test]
fn semantic_writer_preserves_keywords_attributes() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords Name="Bracket" Schema="34000" Revision="12"><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="Depth">12mm</Dimension></Extrusion></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &source,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    crate::test_support::set_dimension(
        &mut decoded.ir_mut(),
        "Depth",
        20.0,
        cadmpeg_ir::design::units::UnitSymbol::Mm,
    );
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let history = &sldprt_native(regenerated.ir()).feature_histories[0];
    assert_eq!(history.part_name.as_deref(), Some("Bracket"));
    assert_eq!(history.properties["Schema"], "34000");
    assert_eq!(history.properties["Revision"], "12");
}

#[test]
fn semantic_writer_preserves_keywords_child_order() {
    use crate::records::HistoryContent;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="First" Type="Custom" id="1"/>between<Configuration Name="Default" SourceIndex="0"/><Extrusion Name="Boss" Type="BossExtrude" id="2"><Dimension Name="Depth">12mm</Dimension></Extrusion></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &source,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    crate::test_support::set_dimension(
        &mut decoded.ir_mut(),
        "Depth",
        20.0,
        cadmpeg_ir::design::units::UnitSymbol::Mm,
    );
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let history = &sldprt_native(regenerated.ir()).feature_histories[0];
    assert!(matches!(
        history.content.as_slice(),
        [
            HistoryContent::Feature(_),
            HistoryContent::Text(text),
            HistoryContent::Configuration(_),
            HistoryContent::Feature(_),
        ] if text == "between"
    ));
}

#[test]
fn edited_history_write_keeps_the_application_element() {
    use crate::records::HistoryContent;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Application Name="Simulation"><Keyword Name="Analysis type">Static</Keyword><Keyword Name="Mesh type">Solid Mesh</Keyword></Application><Configuration Name="Default" SourceIndex="0"/><Extrusion Name="Boss" Type="BossExtrude" id="2"><Dimension Name="Depth">12mm</Dimension></Extrusion></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &source,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let application = sldprt_native(decoded.ir()).feature_histories[0].content[0].clone();
    assert!(
        matches!(&application, HistoryContent::Element(element) if element.tag == "Application")
    );
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    crate::test_support::set_dimension(
        &mut decoded.ir_mut(),
        "Depth",
        20.0,
        cadmpeg_ir::design::units::UnitSymbol::Mm,
    );
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let history = &sldprt_native(regenerated.ir()).feature_histories[0];
    assert_eq!(history.features[0].parameters["Depth"], "20mm");
    assert!(matches!(
        history.content.as_slice(),
        [
            element,
            HistoryContent::Configuration(_),
            HistoryContent::Feature(_),
        ] if *element == application
    ));
}

#[test]
fn decode_reads_sparse_positional_extrusions() {
    use cadmpeg_ir::features::extents::{ExtrudeExtent, ExtrudeSide, LinearTermination};
    use cadmpeg_ir::features::operation_settings::BooleanOp;
    use cadmpeg_ir::features::parameters::ParameterValue;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::scalar::Length;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Extrusion Name="Boss-Extrude7" id="9"><Dimension Name="D1">200</Dimension></Extrusion>
            <Extrusion Name="Cortar-Extruir2" id="10"><Dimension Name="D1">3</Dimension></Extrusion>
            <Extrusion Name="Custom operation" id="11"><Dimension Name="D1">4</Dimension></Extrusion>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let first_definition = decoded.ir().model.features[0].evaluation.definition();
    assert!(
        matches!(
            first_definition,
            FeatureDefinition::Operation(FeatureOperation::Extrude {
                extent: ExtrudeExtent::OneSided {
                    side: ExtrudeSide {
                        termination: LinearTermination::Blind {
                            length: actual_length
                        },
                        ..
                    }
                },
                op: BooleanOp::Unresolved,
                ..
            }) if actual_length.get() == 200.0
        ),
        "{first_definition:?}"
    );
    assert!(matches!(
        decoded.ir().model.features[1].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Extrude {
            extent: ExtrudeExtent::OneSided {
                side: ExtrudeSide {
                    termination: LinearTermination::Blind {
                        length: actual_length
                    },
                    ..
                }
            },
            op: BooleanOp::Unresolved,
            ..
        }) if actual_length.get() == 3.0
    ));
    assert!(matches!(
        decoded.ir().model.features[2].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Extrude {
            extent: ExtrudeExtent::OneSided {
                side: ExtrudeSide {
                    termination: LinearTermination::Blind {
                        length: actual_length
                    },
                    ..
                }
            },
            op: BooleanOp::Unresolved,
            ..
        }) if actual_length.get() == 4.0
    ));
    assert_eq!(
        decoded.ir().model.parameters[0].value,
        Some(ParameterValue::Length(Length::new(200.0).unwrap()))
    );
    assert_eq!(
        decoded.ir().model.parameters[1].value,
        Some(ParameterValue::Length(Length::new(3.0).unwrap()))
    );
    assert_eq!(
        decoded.ir().model.parameters[2].value,
        Some(ParameterValue::Length(Length::new(4.0).unwrap()))
    );
}

#[test]
fn decode_reads_feature_output_scope() {
    let mut body = Vec::new();
    body.extend(entity51(2, 500, 0x0017, &[700, 0, 0, 0, 0, 0]));
    body.extend(entity51(2, 501, 0x0017, &[701, 0, 0, 0, 0, 0]));
    body.extend(owned_triangle(0, 700, 0.0));
    body.extend(owned_triangle(200, 701, 10.0));
    let base = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(base.ir().geometry.bodies.len(), 2);
    let scope = base.ir().geometry.bodies[0].id.as_str().to_owned();
    let mut source = sldprt_with_body(&body);
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        format!(
            r#"<Keywords><Feature Name="Scoped" Type="Custom" id="1" Scope="{scope}"/></Keywords>"#
        )
        .as_bytes(),
    ));
    let _source_partition = crate::test_support::container::scan(&source)
        .blocks
        .iter()
        .find(|block| block.section.name() == Some("Contents/Config-0-Partition"))
        .unwrap()
        .payload
        .clone();
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert_eq!(
        *decoded.ir().model.features[0].evaluation.outputs(),
        vec![decoded.ir().geometry.bodies[0].id.clone()]
    );
    let _output = decoded.ir().geometry.bodies[1].id.clone();
}

#[test]
fn decode_reads_all_extrusion_forms() {
    use cadmpeg_ir::features::extents::{ExtrudeExtent, ExtrudeSide, LinearTermination};
    use cadmpeg_ir::features::operation_settings::BooleanOp;
    use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::math::Vector3;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="Profile" Type="Sketch" id="30"/><Extrusion Name="Blind" Type="BossExtrude" id="31" Profile="30" EndCondition="Blind" Operation="Join"><Dimension Name="Depth">2mm</Dimension></Extrusion><Extrusion Name="Symmetric" Type="BossExtrude" id="32" Profile="30" EndCondition="Symmetric" Direction="0,0,1" Operation="NewBody"><Dimension Name="Depth">4mm</Dimension><Dimension Name="Draft">5deg</Dimension></Extrusion><Extrusion Name="Two" Type="CutExtrude" id="33" Profile="30" EndCondition="TwoSided" Operation="Cut"><Dimension Name="Depth">3mm</Dimension><Dimension Name="Depth2">7mm</Dimension></Extrusion><Extrusion Name="Through" Type="CutExtrude" id="34" Profile="30" EndCondition="ThroughAll" Direction="0,1,0" Operation="Cut"/></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let profile_feature = decoded.ir().model.features[0].id.clone();
    assert!(matches!(
        decoded.ir().model.features[1].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Extrude {
            profile: ProfileRef::Planar(PlanarProfileRef::Feature(profile)),
            direction: cadmpeg_ir::features::extents::ExtrudeDirection::ProfileNormal {},
            start: cadmpeg_ir::features::extents::ExtrudeStart::ProfilePlane {},
            extent: ExtrudeExtent::OneSided {
                side: ExtrudeSide {
                    termination: LinearTermination::Blind { length: actual_length },
                    draft: None,
                    ..
                }
            },
            op: BooleanOp::Join,
            ..
        }) if (profile == &profile_feature) && actual_length.get() == 2.0
    ));
    assert!(matches!(
        decoded.ir().model.features[2].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Extrude {
            direction: cadmpeg_ir::features::extents::ExtrudeDirection::Explicit {
                vector: geometry_1,
                source: None,
            },
            extent: ExtrudeExtent::Symmetric {
                side: ExtrudeSide {
                    termination: LinearTermination::Blind { length: actual_length },
                    draft: Some(value),
                    ..
                }
            },
            op: BooleanOp::NewBody,
            ..
        }) if ( ((value.get() - 5f64.to_radians()).abs() < 1.0e-12) && actual_length.get() == 4.0)
        && matches!(geometry_1.get(), Vector3 { x: 0.0, y: 0.0, z: 1.0 })
    ));
    assert!(matches!(
        decoded.ir().model.features[3].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Extrude {
            extent: ExtrudeExtent::TwoSided {
                first: ExtrudeSide {
                    termination: LinearTermination::Blind {
                        length: actual_length
                    },
                    ..
                },
                second: ExtrudeSide {
                    termination: LinearTermination::Blind {
                        length: actual_length_2
                    },
                    ..
                },
            },
            op: BooleanOp::Cut,
            ..
        }) if actual_length.get() == 3.0 && actual_length_2.get() == 7.0
    ));
    assert!(matches!(
       decoded.ir().model.features[4].evaluation.definition(),
       FeatureDefinition::Operation(FeatureOperation::Extrude {
           direction: cadmpeg_ir::features::extents::ExtrudeDirection::Explicit {
               vector: geometry_1,
               source: None,
           },
           extent: ExtrudeExtent::OneSided {
               side: ExtrudeSide {
                   termination: LinearTermination::ThroughAll {},
                   ..
               }
           },
           ..
       })
    if matches!(geometry_1.get(), Vector3 {
                   x: 0.0,
                   y: 1.0,
                   z: 0.0,
               })));
}

#[test]
fn decode_reads_extrusion_to_face() {
    use cadmpeg_ir::features::extents::{ExtrudeExtent, ExtrudeSide, LinearTermination};
    use cadmpeg_ir::features::selections::FaceSelection;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="Profile" Type="Sketch" id="30"/><Extrusion Name="UpTo" Type="BossExtrude" id="31" Profile="30" EndCondition="ToFace" Face="face:12" Operation="Join"/></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let FeatureDefinition::Operation(FeatureOperation::Extrude { extent, .. }) =
        decoded.ir().model.features[1].evaluation.definition()
    else {
        panic!("typed extrusion");
    };
    assert_eq!(
        extent,
        &ExtrudeExtent::OneSided {
            side: ExtrudeSide {
                termination: LinearTermination::ToFace {
                    face: FaceSelection::Native("face:12".into()),
                    offset: None,
                },
                draft: None,
            }
        }
    );
}

#[test]
fn semantic_writer_retains_unresolved_native_edge_treatments() {
    use cadmpeg_ir::features::{
        edge_treatments::{ChamferSpec, RadiusSpec},
        FeatureDefinition, FeatureOperation,
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Round" Type="Custom" id="10" Edges="edge:1"><Dimension Name="Radius">NaNmm</Dimension></Feature><Feature Name="Bevel" Type="Custom" id="11" Edges="edge:2"><Dimension Name="Distance">NaNmm</Dimension></Feature></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[
            ("Fillet_c", "Round", 10),
            ("Chamfer_c", "Bevel", 11),
        ]),
    ));

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Fillet {
            groups,
        }) if matches!(groups.as_slice(), [cadmpeg_ir::features::edge_treatments::FilletGroup {
            radius: RadiusSpec::Unresolved { form: Some(cadmpeg_ir::features::edge_treatments::RadiusForm::Constant) },
            ..
        }])
    ));
    assert!(matches!(
        decoded.ir().model.features[1].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Chamfer {
            groups,
            ..
        }) if matches!(groups.as_slice(), [cadmpeg_ir::features::edge_treatments::ChamferGroup {
            spec: ChamferSpec::Unresolved { form: Some(cadmpeg_ir::features::edge_treatments::ChamferForm::Distance) },
            ..
        }])
    ));

    decoded.ir_mut().design.features[0].name = Some("Renamed round".into());
    decoded.ir_mut().design.features[1].name = Some("Renamed bevel".into());
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features;
    assert_eq!(native[0].parameters["Radius"], "NaNmm");
    assert_eq!(native[1].parameters["Distance"], "NaNmm");
    assert_eq!(native[0].properties["Edges"], "edge:1");
    assert_eq!(native[1].properties["Edges"], "edge:2");
}

#[test]
fn decode_reads_typed_fillet_radius() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Fillet Name="Round" Type="Fillet" id="10" Edges="edge:1,edge:2"><Dimension Name="Radius">2mm</Dimension></Fillet></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        cadmpeg_ir::features::FeatureDefinition::Operation(cadmpeg_ir::features::FeatureOperation::Fillet {
            groups,
        }) if matches!(groups.as_slice(), [cadmpeg_ir::features::edge_treatments::FilletGroup {
            edges: cadmpeg_ir::features::selections::EdgeSelection::Native(selection),
            radius: cadmpeg_ir::features::edge_treatments::RadiusSpec::Constant {
                radius: actual_radius,
            },
            ..
        }] if (selection == "edge:1,edge:2") && actual_radius.get() == 2.0)
    ));
}

#[test]
fn decode_reads_positional_fillet_and_localized_chamfer_dimensions() {
    use cadmpeg_ir::features::edge_treatments::{ChamferSpec, RadiusSpec};
    use cadmpeg_ir::features::parameters::ParameterValue;
    use cadmpeg_ir::features::selections::EdgeSelection;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::scalar::Length;

    let keywords = format!(
        r#"<Keywords>
            <Feature Name="Round" Type="Fillet" id="10"><Dimension Name="D1">R1</Dimension></Feature>
            <Feature Name="Bevel" Type="Chafl{acute}n" id="11"><Dimension Name="D1">0.3</Dimension><Dimension Name="D2">45.00{degree}</Dimension></Feature>
        </Keywords>"#,
        acute = '\u{00e1}',
        degree = '\u{00b0}',
    );
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        keywords.as_bytes(),
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[
            ("Fillet_c", "Round", 10),
            ("Chamfer_c", "Bevel", 11),
        ]),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Fillet {
            groups,
        }) if matches!(groups.as_slice(), [cadmpeg_ir::features::edge_treatments::FilletGroup {
            edges: EdgeSelection::Unresolved,
            radius: RadiusSpec::Constant {
                radius: actual_radius
            }, ..
        }] if actual_radius.get() == 1.0)
    ));
    assert!(matches!(
        decoded.ir().model.features[1].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Chamfer {
            groups,
            ..
        }) if matches!(groups.as_slice(), [cadmpeg_ir::features::edge_treatments::ChamferGroup {
            edges: EdgeSelection::Unresolved,
            spec: ChamferSpec::DistanceAngle {
                distance: actual_distance,
                angle,
            },
        }] if ((angle.get() - std::f64::consts::FRAC_PI_4).abs() < 1.0e-12) && actual_distance.get() == 0.3)
    ));
    assert_eq!(
        decoded.ir().model.parameters[1].value,
        Some(ParameterValue::Length(Length::new(0.3).unwrap()))
    );
}

#[test]
fn decode_reads_variable_radius_fillet() {
    use cadmpeg_ir::features::edge_treatments::{RadiusSpec, VariableRadius};
    use cadmpeg_ir::features::selections::EdgeSelection;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::scalar::Length;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Fillet Name="Blend" Type="Fillet" id="61"><Dimension Name="Position0">0</Dimension><Dimension Name="Radius0">2mm</Dimension><Dimension Name="Position1">0.5</Dimension><Dimension Name="Radius1">4mm</Dimension><Dimension Name="Position2">1</Dimension><Dimension Name="Radius2">3mm</Dimension></Fillet></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Fillet {
            groups,
        }) if matches!(groups.as_slice(), [cadmpeg_ir::features::edge_treatments::FilletGroup {
            edges: EdgeSelection::Unresolved,
            radius: RadiusSpec::Variable { points }, ..
        }] if points.as_slice().iter().map(VariableRadius::to_raw).collect::<Vec<_>>() == [
            VariableRadius { parameter: 0.0, radius: Length::new(2.0).unwrap() },
            VariableRadius { parameter: 0.5, radius: Length::new(4.0).unwrap() },
            VariableRadius { parameter: 1.0, radius: Length::new(3.0).unwrap() },
        ])
    ));
}

#[test]
fn decode_reads_all_typed_chamfer_forms() {
    use cadmpeg_ir::features::edge_treatments::ChamferSpec;
    use cadmpeg_ir::features::selections::EdgeSelection;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Chamfer Name="Equal" Type="Chamfer" id="11" Edges="edge:1"><Dimension Name="Distance">2mm</Dimension></Chamfer>
            <Chamfer Name="Unequal" Type="Chamfer" id="12" Edges="edge:2"><Dimension Name="Distance1">3mm</Dimension><Dimension Name="Distance2">0.25in</Dimension></Chamfer>
            <Chamfer Name="Angled" Type="Chamfer" id="13" Edges="edge:3"><Dimension Name="Distance">4mm</Dimension><Dimension Name="Angle">45deg</Dimension></Chamfer>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Chamfer {
            groups,
            ..
        }) if matches!(groups.as_slice(), [cadmpeg_ir::features::edge_treatments::ChamferGroup {
            edges: EdgeSelection::Native(edges),
            spec: ChamferSpec::Distance {
                distance: actual_distance,
            },
            ..
        }] if (edges == "edge:1") && actual_distance.get() == 2.0)
    ));
    assert!(matches!(
        decoded.ir().model.features[1].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Chamfer {
            groups,
            ..
        }) if matches!(groups.as_slice(), [cadmpeg_ir::features::edge_treatments::ChamferGroup {
            spec: ChamferSpec::TwoDistances {
                first: actual_first,
                second: actual_second,
            },
            ..
        }] if actual_first.get() == 3.0 && actual_second.get() == 6.35)
    ));
    assert!(matches!(
        decoded.ir().model.features[2].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Chamfer {
            groups,
            ..
        }) if matches!(groups.as_slice(), [cadmpeg_ir::features::edge_treatments::ChamferGroup {
            spec: ChamferSpec::DistanceAngle {
                distance: actual_distance,
                angle,
            },
            ..
        }] if ((angle.get() - std::f64::consts::FRAC_PI_4).abs() < 1.0e-12) && actual_distance.get() == 4.0)
    ));

    let _replacements = [
        ChamferSpec::Distance {
            distance: cadmpeg_ir::scalar::PositiveLength::new(2.5).unwrap(),
        },
        ChamferSpec::TwoDistances {
            first: cadmpeg_ir::scalar::PositiveLength::new(3.5).unwrap(),
            second: cadmpeg_ir::scalar::PositiveLength::new(7.0).unwrap(),
        },
        ChamferSpec::DistanceAngle {
            distance: cadmpeg_ir::scalar::PositiveLength::new(4.5).unwrap(),
            angle: cadmpeg_ir::scalar::InteriorAngle::new(std::f64::consts::FRAC_PI_6).unwrap(),
        },
    ];
}

#[test]
fn semantic_writer_retains_partial_native_wall_operations() {
    use cadmpeg_ir::features::selections::FaceSelection;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Shell Name="Unknown shell" Type="Shell" id="14" RemovedFaces="face:1"><Dimension Name="Thickness">NaNmm</Dimension></Shell><Thicken Name="Unknown thicken" Type="Thicken" id="15" Faces="face:2" BothSides="invalid"><Dimension Name="Thickness">NaNmm</Dimension></Thicken></Keywords>"#,
    ));

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Shell {
            removed_faces: FaceSelection::Native(faces),
            thickness: None,
            outward: None,
            ..
        }) if faces == "face:1"
    ));
    assert!(matches!(
        decoded.ir().model.features[1].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Thicken {
            faces: FaceSelection::Native(faces),
            thickness: None,
            side: None, .. }) if faces == "face:2"
    ));

    decoded.ir_mut().design.features[0].name = Some("Renamed shell".into());
    decoded.ir_mut().design.features[1].name = Some("Renamed thicken".into());
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features;
    assert_eq!(native[0].parameters["Thickness"], "NaNmm");
    assert!(!native[0].properties.contains_key("Outward"));
    assert_eq!(native[1].parameters["Thickness"], "NaNmm");
    assert_eq!(native[1].properties["BothSides"], "invalid");
}
