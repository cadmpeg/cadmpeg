// SPDX-License-Identifier: Apache-2.0
//! User-defined attributes of a part.

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::CadIr;

use crate::loss::StepLossCode;
use crate::test_support::exchange::decode_inline;
use crate::test_support::validated_part::{part, Part, PartBody};

const CUBE: PartBody = PartBody::Solid {
    min: [0.0; 3],
    max: [10.0; 3],
};

/// A user-defined attribute `name` of `definition` at `#first`, whose
/// representation holds `item`, with a general property named `general`.
fn attribute(
    part: &Part,
    first: u64,
    definition: u64,
    name: &str,
    general: &str,
    item: &str,
) -> String {
    format!(
        "#{first}=PROPERTY_DEFINITION('{name}',$,#{definition});\n\
         #{gp}=GENERAL_PROPERTY('','{general}',$);\n\
         #{gpa}=GENERAL_PROPERTY_ASSOCIATION('',$,#{gp},#{first});\n\
         #{pdr}=PROPERTY_DEFINITION_REPRESENTATION(#{first},#{rep});\n\
         #{rep}=REPRESENTATION('',(#{it}),#{context});\n\
         #{it}={item};\n",
        gp = first + 1,
        gpa = first + 2,
        pdr = first + 3,
        rep = first + 4,
        it = first + 5,
        context = part.context,
    )
}

/// An attribute validation property of `definition` at `#first` stating the
/// text, integer and real counts.
fn validation(part: &Part, first: u64, definition: u64, counts: [u32; 3]) -> String {
    let [text, integer, real] = counts;
    format!(
        "#{first}=PROPERTY_DEFINITION('attribute validation property','',#{definition});\n\
         #{pdr}=PROPERTY_DEFINITION_REPRESENTATION(#{first},#{rep});\n\
         #{rep}=REPRESENTATION('',(#{a},#{b},#{c}),#{context});\n\
         #{a}=INTEGER_REPRESENTATION_ITEM('text user attributes',{text}.);\n\
         #{b}=INTEGER_REPRESENTATION_ITEM('integer user attributes',{integer}.);\n\
         #{c}=INTEGER_REPRESENTATION_ITEM('real user attributes',{real}.);\n",
        pdr = first + 1,
        rep = first + 2,
        a = first + 3,
        b = first + 4,
        c = first + 5,
        context = part.context,
    )
}

fn decode(extra: &str) -> (CadIr, Vec<(String, String)>) {
    let part = part(&[CUBE]);
    let result = decode_inline(&format!("{}{extra}", part.records));
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code == StepLossCode::UserAttributeUnread.kind()
                || loss.code == StepLossCode::UserAttributeCountDiffers.kind()
        })
        .map(|loss| (loss.code.to_string(), loss.message.clone()))
        .collect();
    (result.ir().clone(), losses)
}

fn attributes(ir: &CadIr) -> Vec<&SourceAttribute> {
    ir.model
        .attributes
        .iter()
        .filter(|attribute| {
            attribute
                .id
                .as_str()
                .starts_with("step:data:user_attribute#")
        })
        .collect()
}

#[test]
fn a_part_attribute_reads_its_value_by_kind() {
    let part = part(&[CUBE]);
    for (item, expected) in [
        (
            "DESCRIPTIVE_REPRESENTATION_ITEM('','Engineer')",
            AttributeValue::String("Engineer".into()),
        ),
        (
            "INTEGER_REPRESENTATION_ITEM('',12)",
            AttributeValue::Integer(12),
        ),
        (
            "INTEGER_REPRESENTATION_ITEM('',12.)",
            AttributeValue::Integer(12),
        ),
        (
            "REAL_REPRESENTATION_ITEM('',0.281)",
            AttributeValue::Float(cadmpeg_ir::scalar::FiniteReal::new(0.281).unwrap()),
        ),
        (
            "VALUE_REPRESENTATION_ITEM('',COUNT_MEASURE(4.))",
            AttributeValue::Integer(4),
        ),
        (
            "VALUE_REPRESENTATION_ITEM('',DESCRIPTIVE_MEASURE('A'))",
            AttributeValue::String("A".into()),
        ),
        (
            "BOOLEAN_REPRESENTATION_ITEM('',.T.)",
            AttributeValue::Boolean(true),
        ),
        (
            "(DESCRIPTIVE_REPRESENTATION_ITEM('NIST') REPRESENTATION_ITEM('Company'))",
            AttributeValue::String("NIST".into()),
        ),
        (
            "(REPRESENTATION_ITEM('') VALUE_REPRESENTATION_ITEM(COUNT_MEASURE(3.)))",
            AttributeValue::Integer(3),
        ),
    ] {
        let (ir, losses) = decode(&attribute(&part, 920, 6, "Modeled By", "Modeled By", item));
        assert!(losses.is_empty(), "{item}: {losses:?}");
        let [attribute] = attributes(&ir)[..] else {
            panic!("{item}: one attribute");
        };
        assert_eq!(attribute.name, "Modeled By");
        assert_eq!(attribute.values, [Some(expected)], "{item}");
        let [definition] = ir.model.product_definitions.as_slice() else {
            panic!("one product definition");
        };
        assert_eq!(
            attribute.target.entity,
            AttributeTarget::ProductDefinition(definition.id.clone())
        );
    }
}

#[test]
fn an_attribute_of_the_part_shape_is_a_part_attribute() {
    let part = part(&[CUBE]);
    let (ir, losses) = decode(&attribute(
        &part,
        920,
        part.shape,
        "Company",
        "Company",
        "DESCRIPTIVE_REPRESENTATION_ITEM('','NIST')",
    ));
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(attributes(&ir).len(), 1);
}

#[test]
fn an_attribute_of_another_form_stays_unread() {
    let part = part(&[CUBE]);
    let unit = "#901=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n";
    for (extra, reason) in [
        (
            format!(
                "{unit}{}",
                attribute(
                    &part,
                    920,
                    6,
                    "Volume",
                    "Volume",
                    "MEASURE_REPRESENTATION_ITEM('',LENGTH_MEASURE(3.),#901)"
                )
            ),
            "its value is a measure with a unit, which an attribute value does not carry",
        ),
        (
            attribute(&part, 920, 6, "Flag", "Flag", "CARTESIAN_POINT('',(0.,0.,0.))"),
            "its item is of a kind that the decoder does not read",
        ),
        (
            attribute(
                &part,
                920,
                6,
                "Length",
                "Length",
                "VALUE_REPRESENTATION_ITEM('',LENGTH_MEASURE(25.4))"
            ),
            "its value is a measure with a unit, which an attribute value does not carry",
        ),
        (
            attribute(&part, 920, 6, "Code", "Code", "INTEGER_REPRESENTATION_ITEM('',1.5)"),
            "its integer item states no integer",
        ),
        (
            format!(
                "{}#930=REPRESENTATION('',(#931),#{});\n#931=DESCRIPTIVE_REPRESENTATION_ITEM('','B');\n\
                 #932=PROPERTY_DEFINITION_REPRESENTATION(#920,#930);\n",
                attribute(
                    &part,
                    920,
                    6,
                    "Code",
                    "Code",
                    "DESCRIPTIVE_REPRESENTATION_ITEM('','A')"
                ),
                part.context
            ),
            "it has no single property definition representation",
        ),
    ] {
        let (ir, losses) = decode(&extra);
        let name = extra
            .split("PROPERTY_DEFINITION('")
            .nth(1)
            .and_then(|rest| rest.split('\'').next())
            .unwrap();
        assert_eq!(
            losses,
            [(
                "step/user-attribute.unread".to_owned(),
                format!("user-defined attribute '{name}' of property #920 is not read: {reason}")
            )],
            "{extra}"
        );
        assert!(attributes(&ir).is_empty(), "{extra}");
    }
}

#[test]
fn a_property_without_its_general_property_is_no_user_attribute() {
    let part = part(&[CUBE]);
    for general in ["Other", ""] {
        let (ir, losses) = decode(&attribute(
            &part,
            920,
            6,
            "Company",
            general,
            "DESCRIPTIVE_REPRESENTATION_ITEM('','NIST')",
        ));
        assert!(losses.is_empty(), "{losses:?}");
        assert!(attributes(&ir).is_empty());
    }
}

#[test]
fn the_validation_counts_check_the_read_attributes() {
    let part = part(&[CUBE]);
    let two_text = format!(
        "{}{}",
        attribute(
            &part,
            920,
            6,
            "Company",
            "Company",
            "DESCRIPTIVE_REPRESENTATION_ITEM('','NIST')"
        ),
        attribute(
            &part,
            930,
            6,
            "CAGE Code",
            "CAGE Code",
            "DESCRIPTIVE_REPRESENTATION_ITEM('','64JW1')"
        ),
    );
    let (ir, losses) = decode(&format!(
        "{two_text}{}",
        validation(&part, 950, 6, [2, 0, 0])
    ));
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(attributes(&ir).len(), 2);

    let (_, losses) = decode(&format!(
        "{two_text}{}",
        validation(&part, 950, 6, [2, 0, 1])
    ));
    let [(code, message)] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(code, "step/user-attribute.count-differs");
    assert!(
        message.ends_with("states 1 real user attributes and the decode reads 0"),
        "{message}"
    );
}

#[test]
fn semantic_text_stays_with_pmi() {
    let part = part(&[CUBE]);
    let (ir, losses) = decode(&attribute(
        &part,
        920,
        6,
        "semantic text",
        "semantic text",
        "DESCRIPTIVE_REPRESENTATION_ITEM('','D')",
    ));
    assert!(losses.is_empty(), "{losses:?}");
    assert!(attributes(&ir).is_empty());
}

#[test]
fn two_associations_of_one_property_read_one_attribute() {
    let part = part(&[CUBE]);
    let (ir, losses) = decode(&format!(
        "{}#940=GENERAL_PROPERTY_ASSOCIATION('',$,#921,#920);
{}",
        attribute(
            &part,
            920,
            6,
            "Company",
            "Company",
            "DESCRIPTIVE_REPRESENTATION_ITEM('','NIST')"
        ),
        validation(&part, 950, 6, [1, 0, 0])
    ));
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(attributes(&ir).len(), 1);
}

#[test]
fn counts_without_attributes_are_compared() {
    let part = part(&[CUBE]);
    let (_, losses) = decode(&validation(&part, 950, 6, [3, 0, 0]));
    assert_eq!(
        losses
            .iter()
            .map(|(code, _)| code.as_str())
            .collect::<Vec<_>>(),
        ["step/user-attribute.count-differs"]
    );
    assert!(losses[0]
        .1
        .ends_with("states 3 text user attributes and the decode reads 0"));
}

#[test]
fn counts_stated_as_value_items_are_compared() {
    let part = part(&[CUBE]);
    let counts = format!(
        "#950=PROPERTY_DEFINITION('attribute validation property','',#6);
         #951=PROPERTY_DEFINITION_REPRESENTATION(#950,#952);
         #952=REPRESENTATION('',(#953,#954),#{});
         #953=VALUE_REPRESENTATION_ITEM('text user attributes',NUMERIC_MEASURE(1.));
         #954=VALUE_REPRESENTATION_ITEM('part user attributes',NUMERIC_MEASURE(1.));
",
        part.context
    );
    let one = attribute(
        &part,
        920,
        6,
        "Company",
        "Company",
        "DESCRIPTIVE_REPRESENTATION_ITEM('','NIST')",
    );
    let (_, losses) = decode(&format!("{one}{counts}"));
    assert!(losses.is_empty(), "{losses:?}");
    let (_, losses) = decode(&counts);
    assert_eq!(losses.len(), 2, "{losses:?}");
}

#[test]
fn different_counts_of_one_kind_are_not_compared() {
    let part = part(&[CUBE]);
    let (_, losses) = decode(&format!(
        "{}{}",
        validation(&part, 950, 6, [1, 0, 0]),
        validation(&part, 960, part.shape, [2, 0, 0])
    ));
    let messages = losses
        .iter()
        .map(|(_, message)| message.as_str())
        .collect::<Vec<_>>();
    assert!(
        messages.iter().any(|message| message.ends_with(
            "state different counts of text user attributes; the count is not compared"
        )),
        "{messages:?}"
    );
    assert!(
        !messages
            .iter()
            .any(|message| message.contains("text user attributes and the decode reads")),
        "{messages:?}"
    );
}
