// SPDX-License-Identifier: Apache-2.0
//! Semantic writer tests.

use crate::test_support::container::sldprt_with_body;
use crate::test_support::decode_bytes;
use crate::test_support::design::assert_native;
use crate::test_support::design::feature;
use crate::test_support::design::owned_parameter;
use crate::test_support::design::parameter;
use crate::test_support::history::sldprt_with_keywords;
use crate::test_support::history::with_history;
use crate::test_support::native::sldprt_native;
use crate::test_support::parasolid::triangle_body;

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
    let source = sldprt_with_keywords(br#"<Keywords><Feature Name="Equations" Type="EquationDriven" id="7"><Dimension Name="Base" EquationId="D1@Equations">2mm</Dimension><Dimension Name="Wall Thickness">4mm</Dimension><Dimension Name="Datum &quot;A&quot;">1mm</Dimension><Dimension Name="Driven" EquationId="D2@Equations">&quot;Wall Thickness&quot; + &quot;Datum &quot;&quot;A&quot;&quot;&quot; + D1@Equations + &quot;Wall Thickness&quot;</Dimension></Feature></Keywords>"#);
    let decoded = decode_bytes(crate::test_support::container::native_envelope_fixture(
        &source,
    ));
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
    let source = sldprt_with_keywords(br#"<Keywords><Feature Name="Sketch1" Type="Sketch" id="6"/><Feature Name="Equations" Type="EquationDriven" id="7"><Dimension Name="Result">Input + 1</Dimension><Dimension Name="Input">2</Dimension></Feature></Keywords>"#);
    let decoded = decode_bytes(crate::test_support::container::native_envelope_fixture(
        &source,
    ));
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
    let source = with_history(
        sldprt_with_body(&triangle_body()),
        keywords.as_bytes(),
        &[("Fillet_c", "Round", 10), ("Chamfer_c", "Bevel", 11)],
    );
    let decoded = decode_bytes(source);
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
