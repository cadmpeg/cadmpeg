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

fn text(part: &Part, first: u64, name: &str, value: &str) -> String {
    attribute(
        part,
        first,
        6,
        name,
        name,
        &format!("DESCRIPTIVE_REPRESENTATION_ITEM('','{value}')"),
    )
}

/// An attribute validation property of `definition` at `#first` whose
/// `part user attributes` item is `count`.
fn part_count(part: &Part, first: u64, definition: u64, count: &str) -> String {
    format!(
        "#{first}=PROPERTY_DEFINITION('attribute validation property','',#{definition});\n\
         #{pdr}=PROPERTY_DEFINITION_REPRESENTATION(#{first},#{rep});\n\
         #{rep}=REPRESENTATION('',(#{a},#{b}),#{context});\n\
         #{a}=INTEGER_REPRESENTATION_ITEM('part user attributes',{count});\n\
         #{b}=INTEGER_REPRESENTATION_ITEM('text user attributes',99.);\n",
        pdr = first + 1,
        rep = first + 2,
        a = first + 3,
        b = first + 4,
        context = part.context,
    )
}

fn decode(extra: &str) -> (CadIr, Vec<(String, String)>) {
    let part = part(&[CUBE]);
    decode_records(&part.records, extra)
}

fn decode_records(records: &str, extra: &str) -> (CadIr, Vec<(String, String)>) {
    let result = decode_inline(&format!("{records}{extra}"));
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            [
                StepLossCode::UserAttributeUnread,
                StepLossCode::UserAttributeCountDiffers,
                StepLossCode::UserAttributeCountUnread,
            ]
            .iter()
            .any(|code| loss.code == code.kind())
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
    let real =
        |value: f64| AttributeValue::Float(cadmpeg_ir::scalar::FiniteReal::new(value).unwrap());
    for (item, expected) in [
        (
            "DESCRIPTIVE_REPRESENTATION_ITEM('','Engineer')",
            AttributeValue::String("Engineer".into()),
        ),
        ("INTEGER_REPRESENTATION_ITEM('',12)", AttributeValue::Integer(12)),
        ("INTEGER_REPRESENTATION_ITEM('',12.)", AttributeValue::Integer(12)),
        ("REAL_REPRESENTATION_ITEM('',0.281)", real(0.281)),
        ("BOOLEAN_REPRESENTATION_ITEM('',.T.)", AttributeValue::Boolean(true)),
        (
            "VALUE_REPRESENTATION_ITEM('',COUNT_MEASURE(4.))",
            AttributeValue::Integer(4),
        ),
        ("VALUE_REPRESENTATION_ITEM('',COUNT_MEASURE(2.5))", real(2.5)),
        ("VALUE_REPRESENTATION_ITEM('',NUMERIC_MEASURE(3.))", real(3.0)),
        (
            "VALUE_REPRESENTATION_ITEM('',DESCRIPTIVE_MEASURE('A'))",
            AttributeValue::String("A".into()),
        ),
        (
            "(DESCRIPTIVE_REPRESENTATION_ITEM('NIST') REPRESENTATION_ITEM('Company'))",
            AttributeValue::String("NIST".into()),
        ),
        (
            "(REPRESENTATION_ITEM('') VALUE_REPRESENTATION_ITEM(COUNT_MEASURE(3.)))",
            AttributeValue::Integer(3),
        ),
        (
            "(INTEGER_REPRESENTATION_ITEM() INT_LITERAL() LITERAL_NUMBER(12) REPRESENTATION_ITEM(''))",
            AttributeValue::Integer(12),
        ),
        (
            "(LITERAL_NUMBER(0.5) REAL_LITERAL() REAL_REPRESENTATION_ITEM() REPRESENTATION_ITEM(''))",
            real(0.5),
        ),
        (
            "(BOOLEAN_LITERAL(.F.) BOOLEAN_REPRESENTATION_ITEM() REPRESENTATION_ITEM(''))",
            AttributeValue::Boolean(false),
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
fn a_definition_without_a_shape_binds_through_its_product() {
    let mut part = part(&[CUBE]);
    let shape = "#7=PRODUCT_DEFINITION_SHAPE('','',#6);\n";
    let link = "#8=SHAPE_DEFINITION_REPRESENTATION(#7,";
    assert!(part.records.contains(shape) && part.records.contains(link));
    part.records = part
        .records
        .lines()
        .filter(|line| !line.starts_with("#7=") && !line.starts_with("#8="))
        .map(|line| format!("{line}\n"))
        .collect();
    let (ir, losses) = decode_records(&part.records, &text(&part, 920, "Company", "NIST"));
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(attributes(&ir).len(), 1);
}

#[test]
fn a_definition_of_a_product_with_two_views_is_reported() {
    let part = part(&[CUBE]);
    let (ir, losses) = decode(&format!(
        "#60=PRODUCT_DEFINITION('second','',#4,#5);\n{}",
        attribute(
            &part,
            920,
            60,
            "Company",
            "Company",
            "DESCRIPTIVE_REPRESENTATION_ITEM('','NIST')"
        )
    ));
    assert_eq!(
        losses,
        [(
            "step/user-attribute.unread".to_owned(),
            "user-defined attribute 'Company' of property #920 is not read: its product \
             definition does not resolve to one product definition"
                .to_owned()
        )]
    );
    assert!(attributes(&ir).is_empty());
}

#[test]
fn an_attribute_of_another_form_stays_unread() {
    let part = part(&[CUBE]);
    let unit = "#901=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n";
    for (extra, name, reason) in [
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
            "Volume",
            "its value is a measure with a unit, which an attribute value does not carry",
        ),
        (
            attribute(
                &part,
                920,
                6,
                "Length",
                "Length",
                "VALUE_REPRESENTATION_ITEM('',LENGTH_MEASURE(25.4))",
            ),
            "Length",
            "its value is a measure with a unit, which an attribute value does not carry",
        ),
        (
            attribute(&part, 920, 6, "Flag", "Flag", "CARTESIAN_POINT('',(0.,0.,0.))"),
            "Flag",
            "its item is of a kind that the decoder does not read",
        ),
        (
            attribute(&part, 920, 6, "Code", "Code", "INTEGER_REPRESENTATION_ITEM('',1.5)"),
            "Code",
            "its integer item states no integer",
        ),
        (
            attribute(
                &part,
                920,
                6,
                "Code",
                "Code",
                "DESCRIPTIVE_REPRESENTATION_ITEM('Engineer')",
            ),
            "Code",
            "its descriptive item states no text",
        ),
        (
            format!(
                "{}#930=REPRESENTATION('',(#931),#{});\n#931=DESCRIPTIVE_REPRESENTATION_ITEM('','B');\n\
                 #932=PROPERTY_DEFINITION_REPRESENTATION(#920,#930);\n",
                text(&part, 920, "Code", "A"),
                part.context
            ),
            "Code",
            "it has no single property definition representation",
        ),
        (
            format!(
                "#920=PROPERTY_DEFINITION('Code',$,#6);\n#921=GENERAL_PROPERTY('','Code',$);\n\
                 #922=GENERAL_PROPERTY_ASSOCIATION('',$,#921,#920);\n\
                 #923=PROPERTY_DEFINITION_REPRESENTATION(#920,#924);\n\
                 #924=REPRESENTATION('',(#925,#926),#{});\n\
                 #925=DESCRIPTIVE_REPRESENTATION_ITEM('','A');\n\
                 #926=DESCRIPTIVE_REPRESENTATION_ITEM('','B');\n",
                part.context
            ),
            "Code",
            "its representation has no single item",
        ),
        (
            format!(
                "{}#940=GENERAL_PROPERTY('','Other',$);\n\
                 #941=GENERAL_PROPERTY_ASSOCIATION('',$,#940,#920);\n",
                text(&part, 920, "Company", "NIST")
            ),
            "Company",
            "a general property associated with it has another name",
        ),
    ] {
        let (ir, losses) = decode(&extra);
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
fn a_property_without_a_general_property_of_its_name_is_no_user_attribute() {
    let part = part(&[CUBE]);
    for (name, general) in [("Company", "Other"), ("semantic text", "semantic text")] {
        let (ir, losses) = decode(&attribute(
            &part,
            920,
            6,
            name,
            general,
            "DESCRIPTIVE_REPRESENTATION_ITEM('','NIST')",
        ));
        let expected: &[(String, String)] = if general == "Other" {
            &[(
                "step/user-attribute.unread".to_owned(),
                "user-defined attribute 'Company' of property #920 is not read: a general \
                 property associated with it has another name"
                    .to_owned(),
            )]
        } else {
            &[]
        };
        assert_eq!(losses, expected, "{name}");
        assert!(attributes(&ir).is_empty());
    }
}

#[test]
fn two_associations_of_one_property_read_one_attribute() {
    let part = part(&[CUBE]);
    let (ir, losses) = decode(&format!(
        "{}#940=GENERAL_PROPERTY_ASSOCIATION('',$,#921,#920);\n{}",
        text(&part, 920, "Company", "NIST"),
        part_count(&part, 950, 6, "1.")
    ));
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(attributes(&ir).len(), 1);
}

#[test]
fn the_part_count_counts_read_and_reported_attributes() {
    let part = part(&[CUBE]);
    let unit = "#901=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n";
    let two = format!(
        "{unit}{}{}",
        text(&part, 920, "Company", "NIST"),
        attribute(
            &part,
            930,
            6,
            "Volume",
            "Volume",
            "MEASURE_REPRESENTATION_ITEM('',LENGTH_MEASURE(3.),#901)"
        ),
    );
    let (ir, losses) = decode(&format!("{two}{}", part_count(&part, 950, 6, "2.")));
    assert_eq!(
        losses
            .iter()
            .map(|(code, _)| code.as_str())
            .collect::<Vec<_>>(),
        ["step/user-attribute.unread"]
    );
    assert_eq!(attributes(&ir).len(), 1);

    let (_, losses) = decode(&format!("{two}{}", part_count(&part, 950, 6, "3.")));
    assert!(
        losses.contains(&(
            "step/user-attribute.count-differs".to_owned(),
            format!(
                "product definition {} states 3 part user attributes and the decode finds 2",
                ir.model.product_definitions[0].id
            )
        )),
        "{losses:?}"
    );
}

#[test]
fn a_part_count_without_attributes_is_compared() {
    let part = part(&[CUBE]);
    let (_, losses) = decode(&part_count(&part, 950, 6, "3."));
    assert_eq!(
        losses
            .iter()
            .map(|(code, _)| code.as_str())
            .collect::<Vec<_>>(),
        ["step/user-attribute.count-differs"]
    );
    assert!(losses[0]
        .1
        .ends_with("states 3 part user attributes and the decode finds 0"));
}

#[test]
fn a_part_count_stated_as_a_value_item_is_compared() {
    let part = part(&[CUBE]);
    let count = format!(
        "#950=PROPERTY_DEFINITION('attribute validation property','',#6);\n\
         #951=PROPERTY_DEFINITION_REPRESENTATION(#950,#952);\n\
         #952=REPRESENTATION('',(#953),#{});\n\
         #953=VALUE_REPRESENTATION_ITEM('part user attributes',NUMERIC_MEASURE(1.));\n",
        part.context
    );
    let (_, losses) = decode(&format!("{}{count}", text(&part, 920, "Company", "NIST")));
    assert!(losses.is_empty(), "{losses:?}");
    let (_, losses) = decode(&count);
    assert_eq!(losses.len(), 1, "{losses:?}");
}

#[test]
fn an_unreadable_or_conflicting_part_count_is_not_compared() {
    let part = part(&[CUBE]);
    let (_, losses) = decode(&part_count(&part, 950, 6, "1.5"));
    assert_eq!(
        losses
            .iter()
            .map(|(code, _)| code.as_str())
            .collect::<Vec<_>>(),
        ["step/user-attribute.count-unread"]
    );
    let (_, losses) = decode(&format!(
        "{}{}",
        part_count(&part, 950, 6, "1."),
        part_count(&part, 960, part.shape, "2.")
    ));
    assert_eq!(
        losses
            .iter()
            .map(|(code, _)| code.as_str())
            .collect::<Vec<_>>(),
        ["step/user-attribute.count-unread"]
    );
    assert!(
        losses[0]
            .1
            .ends_with("state different counts of part user attributes; the count is not compared"),
        "{losses:?}"
    );
}
