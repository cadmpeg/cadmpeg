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

fn feature<'a>(ir: &'a cadmpeg_ir::CadIr, name: &str) -> &'a cadmpeg_ir::design::feature::Feature {
    ir.design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap()
}

fn owned_parameter<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    owner: &str,
    name: &str,
) -> &'a cadmpeg_ir::design::parameter::DesignParameter {
    use cadmpeg_ir::design::parameter::ParameterOwner;
    let id = &feature(ir, owner).id;
    ir.design
        .parameters
        .iter()
        .find(|parameter| {
            parameter.owner.as_ref() == Some(&ParameterOwner::Feature(id.clone()))
                && parameter
                    .name
                    .as_ref()
                    .is_some_and(|stored| stored.as_str() == name)
        })
        .unwrap()
}

fn assert_native(
    ir: &cadmpeg_ir::CadIr,
    name: &str,
    properties: &[(&str, &str)],
    dimensions: &[(&str, &str)],
) {
    let native = sldprt_native(ir);
    let record = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .find(|record| record.name == name)
        .unwrap();
    assert_eq!(
        feature(ir, name)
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

fn parameter<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    name: &str,
) -> &'a cadmpeg_ir::design::parameter::DesignParameter {
    ir.design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|stored| stored.as_str() == name)
        })
        .unwrap()
}

fn source_references(
    parameter: &cadmpeg_ir::design::parameter::DesignParameter,
) -> Vec<cadmpeg_ir::design::ids::ParameterId> {
    use cadmpeg_ir::design::{
        dimension::RefTarget,
        expr::{Expression, ExpressionToken},
        parameter::ParameterDefinition,
    };
    let ParameterDefinition::Expression(Expression::Source { tokens, .. }) = &parameter.definition
    else {
        panic!("source expression: {parameter:?}")
    };
    let mut references = Vec::new();
    for token in tokens {
        if let ExpressionToken::Reference(reference) = token {
            if let RefTarget::Parameter(id) = &reference.target {
                if !references.contains(id) {
                    references.push(id.clone());
                }
            }
        }
    }
    references
}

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
    let ir = decoded.ir();
    assert_eq!(ir.design.parameters.len(), 4);
    assert_eq!(
        source_references(parameter(ir, "Driven")),
        ["Wall Thickness", "Datum \"A\"", "Base"].map(|name| parameter(ir, name).id.clone())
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
    let input = parameter(decoded.ir(), "Input").id.clone();
    let result = parameter(decoded.ir(), "Result").id.clone();
    assert_eq!(
        source_references(parameter(decoded.ir(), "Result")),
        vec![input.clone()]
    );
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
    assert_eq!(feature.parameters["Result"], "Input + 2");
    assert_eq!(
        source_references(parameter(regenerated.ir(), "Result")),
        vec![parameter(regenerated.ir(), "Input").id.clone()]
    );
}

#[test]
fn decode_reads_owner_qualified_parameters() {
    use cadmpeg_ir::design::parameter::ParameterOwner;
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
    let ir = decoded.ir();
    let sketch = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Sketch1"))
        .unwrap();
    let width = ir
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter.owner == Some(ParameterOwner::Feature(sketch.id.clone()))
                && parameter
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == "D1")
        })
        .unwrap();
    assert_eq!(
        source_references(parameter(ir, "Result")),
        vec![width.id.clone()]
    );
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
        .design
        .features
        .iter()
        .any(|feature| feature.name.as_deref() == Some("Profile")));
    let native = sldprt_native(regenerated.ir());
    let width_record = native.feature_histories[0]
        .features
        .iter()
        .find(|feature| feature.name == "Profile")
        .unwrap();
    assert_eq!(
        width_record.dimension_properties["Width"]["EquationId"],
        "D1@Profile"
    );
    let equations = native.feature_histories[0]
        .features
        .iter()
        .find(|feature| feature.name == "Equations")
        .unwrap();
    assert_eq!(equations.parameters["Result"], "D1@Profile * 2");
    assert_eq!(
        source_references(parameter(regenerated.ir(), "Result")),
        vec![parameter(regenerated.ir(), "Width").id.clone()]
    );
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
    let empty = parameter(decoded.ir(), "External");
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
    use cadmpeg_ir::design::{
        dimension::Dimension,
        feature::FeatureOperation,
        ops::shared::{Limit, Span},
    };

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
    let ir = decoded.ir();
    for (name, source) in [
        ("Boss-Extrude7", "200"),
        ("Cortar-Extruir2", "3"),
        ("Custom operation", "4"),
    ] {
        let parameter = owned_parameter(ir, name, "D1");
        let FeatureOperation::Extrude(extrude) = &feature(ir, name).definition.operation else {
            panic!("extrude")
        };
        assert!(
            matches!(&extrude.span, Some(Span::Between { end, .. }) if matches!(&**end, Limit::Amount(Dimension::Parameter(id)) if id == &parameter.id))
        );
        assert_eq!(parameter.value, None);
        assert_eq!(extrude.output.boolean, None);
        assert_native(ir, name, &[], &[("D1", source)]);
    }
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
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_native(decoded.ir(), "Scoped", &[("Scope", &scope)], &[]);
    assert_eq!(decoded.ir().geometry.bodies.len(), 2);
}

#[test]
fn decode_reads_all_extrusion_forms() {
    use cadmpeg_ir::design::{
        dimension::Dimension,
        feature::FeatureOperation,
        ops::shared::{Limit, Span},
        options::{Boolean, BooleanOp},
        selection::{NativeOwner, PickTarget, Picks},
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="Profile" Type="Sketch" id="30"/><Extrusion Name="Blind" Type="BossExtrude" id="31" Profile="30" EndCondition="Blind" Operation="Join"><Dimension Name="Depth">2mm</Dimension></Extrusion><Extrusion Name="Symmetric" Type="BossExtrude" id="32" Profile="30" EndCondition="Symmetric" Direction="0,0,1" Operation="NewBody"><Dimension Name="Depth">4mm</Dimension><Dimension Name="Draft">5deg</Dimension></Extrusion><Extrusion Name="Two" Type="CutExtrude" id="33" Profile="30" EndCondition="TwoSided" Operation="Cut"><Dimension Name="Depth">3mm</Dimension><Dimension Name="Depth2">7mm</Dimension></Extrusion><Extrusion Name="Through" Type="CutExtrude" id="34" Profile="30" EndCondition="ThroughAll" Direction="0,1,0" Operation="Cut"/></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let profile = feature(ir, "Profile");
    for name in ["Blind", "Symmetric", "Two", "Through"] {
        let FeatureOperation::Extrude(extrude) = &feature(ir, name).definition.operation else {
            panic!("extrude")
        };
        assert!(
            matches!(&extrude.profile.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if match &pick.target {
                PickTarget::Sketch(id) => matches!(&profile.definition.operation, FeatureOperation::Sketch(sketch) if sketch == id),
                PickTarget::Native { within: Some(NativeOwner::Feature(id)) } => id == &profile.id,
                _ => false,
            }))
        );
    }
    let get = |name: &str| match &feature(ir, name).definition.operation {
        FeatureOperation::Extrude(extrude) => extrude,
        _ => panic!("extrude"),
    };
    let blind = get("Blind");
    assert!(
        matches!(&blind.span, Some(Span::Between { end, .. }) if matches!(&**end, Limit::Amount(Dimension::Parameter(id)) if id == &owned_parameter(ir, "Blind", "Depth").id))
    );
    assert_eq!(blind.output.boolean, Some(Boolean::NewBody));
    let symmetric = get("Symmetric");
    assert!(
        matches!(&symmetric.span, Some(Span::Symmetric { amount: Some(Dimension::Parameter(id)), .. }) if id == &owned_parameter(ir, "Symmetric", "Depth").id)
    );
    assert_eq!(symmetric.output.boolean, Some(Boolean::NewBody));
    assert_native(
        ir,
        "Symmetric",
        &[("Direction", "0,0,1")],
        &[("Draft", "5deg")],
    );
    let two = get("Two");
    assert!(
        matches!(&two.span, Some(Span::Between { start, end }) if matches!(&**start, Limit::Amount(Dimension::Parameter(id)) if id == &owned_parameter(ir, "Two", "Depth2").id) && matches!(&**end, Limit::Amount(Dimension::Parameter(id)) if id == &owned_parameter(ir, "Two", "Depth").id))
    );
    assert!(matches!(
        &two.output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Cut,
            ..
        })
    ));
    let through = get("Through");
    assert!(
        matches!(&through.span, Some(Span::Between { end, .. }) if matches!(&**end, Limit::ThroughAll))
    );
    assert_native(ir, "Through", &[("Direction", "0,1,0")], &[]);
}

#[test]
fn decode_reads_extrusion_to_face() {
    use cadmpeg_ir::design::{
        feature::FeatureOperation,
        names::NativeNameValue,
        ops::shared::{Limit, Span},
        selection::{PickTarget, Picks},
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="Profile" Type="Sketch" id="30"/><Extrusion Name="UpTo" Type="BossExtrude" id="31" Profile="30" EndCondition="ToFace" Face="face:12" Operation="Join"/></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let FeatureOperation::Extrude(extrude) = &feature(ir, "UpTo").definition.operation else {
        panic!("extrude")
    };
    assert!(
        matches!(&extrude.span, Some(Span::Between { end, .. }) if matches!(&**end, Limit::ToGeometry { target, .. } if matches!(&target.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if matches!(pick.target, PickTarget::Native { .. }) && matches!(&pick.native.as_ref().unwrap().value, NativeNameValue::Text(name) if name.as_str() == "face:12")))))
    );
    assert_native(
        ir,
        "UpTo",
        &[
            ("Profile", "30"),
            ("EndCondition", "ToFace"),
            ("Face", "face:12"),
            ("Operation", "Join"),
        ],
        &[],
    );
}

#[test]
fn semantic_writer_retains_unresolved_native_edge_treatments() {
    use cadmpeg_ir::design::{feature::FeatureOperation, ops::dressup::FilletSet};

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
    let FeatureOperation::Fillet(fillet) = &feature(decoded.ir(), "Round").definition.operation
    else {
        panic!("fillet")
    };
    assert!(
        matches!(fillet.sets.as_slice(), [FilletSet::Edges { section, .. }] if section.size.is_none())
    );
    let FeatureOperation::Chamfer(chamfer) = &feature(decoded.ir(), "Bevel").definition.operation
    else {
        panic!("chamfer")
    };
    assert!(matches!(chamfer.sets.as_slice(), [set] if set.size.is_none()));
    assert_native(
        decoded.ir(),
        "Round",
        &[("Edges", "edge:1")],
        &[("Radius", "NaNmm")],
    );
    assert_native(
        decoded.ir(),
        "Bevel",
        &[("Edges", "edge:2")],
        &[("Distance", "NaNmm")],
    );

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
    use cadmpeg_ir::design::{
        dimension::Dimension,
        feature::FeatureOperation,
        ops::dressup::{FilletSet, FilletSize},
        parameter::ParameterValue,
    };
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Fillet Name="Round" Type="Fillet" id="10" Edges="edge:1,edge:2"><Dimension Name="Radius">2mm</Dimension></Fillet></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let FeatureOperation::Fillet(fillet) = &feature(ir, "Round").definition.operation else {
        panic!("fillet")
    };
    let radius = owned_parameter(ir, "Round", "Radius");
    assert!(
        matches!(fillet.sets.as_slice(), [FilletSet::Edges { section, .. }] if matches!(&section.size, Some(FilletSize::Radius(Dimension::Parameter(id))) if id == &radius.id))
    );
    assert!(matches!(radius.value, Some(ParameterValue::Number(value)) if value.get() == 2.0));
    assert_native(
        ir,
        "Round",
        &[("Edges", "edge:1,edge:2")],
        &[("Radius", "2mm")],
    );
}

#[test]
fn decode_reads_positional_fillet_and_localized_chamfer_dimensions() {
    use cadmpeg_ir::design::{
        dimension::Dimension,
        feature::FeatureOperation,
        ops::dressup::{ChamferSize, FilletSet, FilletSize},
    };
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
    let ir = decoded.ir();
    let FeatureOperation::Fillet(fillet) = &feature(ir, "Round").definition.operation else {
        panic!("fillet")
    };
    let radius = owned_parameter(ir, "Round", "D1");
    assert!(
        matches!(fillet.sets.as_slice(), [FilletSet::Edges { section, .. }] if matches!(&section.size, Some(FilletSize::Radius(Dimension::Parameter(id))) if id == &radius.id))
    );
    let FeatureOperation::Chamfer(chamfer) = &feature(ir, "Bevel").definition.operation else {
        panic!("chamfer")
    };
    let distance = owned_parameter(ir, "Bevel", "D1");
    let angle = owned_parameter(ir, "Bevel", "D2");
    assert!(
        matches!(chamfer.sets.as_slice(), [set] if matches!(&set.size, Some(ChamferSize::DistanceAngle { distance: Some(Dimension::Parameter(d)), angle: Some(Dimension::Parameter(a)) }) if d == &distance.id && a == &angle.id))
    );
    assert_native(ir, "Round", &[], &[("D1", "R1")]);
    assert_native(ir, "Bevel", &[], &[("D1", "0.3"), ("D2", "45.00°")]);
}

#[test]
fn decode_reads_variable_radius_fillet() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Fillet Name="Blend" Type="Fillet" id="61"><Dimension Name="Position0">0</Dimension><Dimension Name="Radius0">2mm</Dimension><Dimension Name="Position1">0.5</Dimension><Dimension Name="Radius1">4mm</Dimension><Dimension Name="Position2">1</Dimension><Dimension Name="Radius2">3mm</Dimension></Fillet></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    assert!(matches!(
        &feature(ir, "Blend").definition.operation,
        FeatureOperation::Fillet(_)
    ));
    assert_native(
        ir,
        "Blend",
        &[],
        &[
            ("Position0", "0"),
            ("Radius0", "2mm"),
            ("Position1", "0.5"),
            ("Radius1", "4mm"),
            ("Position2", "1"),
            ("Radius2", "3mm"),
        ],
    );
}

#[test]
fn decode_reads_all_typed_chamfer_forms() {
    use cadmpeg_ir::design::{feature::FeatureOperation, ops::dressup::ChamferSize};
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
    let ir = decoded.ir();
    let size = |name: &str| match &feature(ir, name).definition.operation {
        FeatureOperation::Chamfer(chamfer) => &chamfer.sets[0].size,
        _ => panic!("chamfer"),
    };
    assert!(matches!(size("Equal"), Some(ChamferSize::Distance(_))));
    assert!(matches!(
        size("Unequal"),
        Some(ChamferSize::Distances { .. })
    ));
    assert!(matches!(
        size("Angled"),
        Some(ChamferSize::DistanceAngle { .. })
    ));
    assert_native(ir, "Equal", &[("Edges", "edge:1")], &[("Distance", "2mm")]);
    assert_native(
        ir,
        "Unequal",
        &[("Edges", "edge:2")],
        &[("Distance1", "3mm"), ("Distance2", "0.25in")],
    );
    assert_native(
        ir,
        "Angled",
        &[("Edges", "edge:3")],
        &[("Distance", "4mm"), ("Angle", "45deg")],
    );
}

#[test]
fn semantic_writer_retains_partial_native_wall_operations() {
    use cadmpeg_ir::design::{feature::FeatureOperation, options::Thickness};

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
    let FeatureOperation::Shell(shell) =
        &feature(decoded.ir(), "Unknown shell").definition.operation
    else {
        panic!("shell")
    };
    assert!(matches!(
        &shell.thickness,
        Some(Thickness::OneSide {
            value: None,
            side: None
        })
    ));
    let FeatureOperation::Thicken(thicken) = &feature(decoded.ir(), "Unknown thicken")
        .definition
        .operation
    else {
        panic!("thicken")
    };
    assert!(matches!(
        &thicken.thickness,
        Some(Thickness::OneSide {
            value: None,
            side: None
        })
    ));
    assert_native(
        decoded.ir(),
        "Unknown shell",
        &[("RemovedFaces", "face:1")],
        &[("Thickness", "NaNmm")],
    );
    assert_native(
        decoded.ir(),
        "Unknown thicken",
        &[("Faces", "face:2"), ("BothSides", "invalid")],
        &[("Thickness", "NaNmm")],
    );

    decoded.ir_mut().design.features[0].name = Some("Renamed shell".into());
    decoded.ir_mut().design.features[1].name = Some("Renamed thicken".into());
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features;
    assert_eq!(native[0].parameters["Thickness"], "NaNmm");
    assert!(!native[0].properties.contains_key("Outward"));
    assert_eq!(native[1].parameters["Thickness"], "NaNmm");
    assert_eq!(native[1].properties["BothSides"], "invalid");
}
