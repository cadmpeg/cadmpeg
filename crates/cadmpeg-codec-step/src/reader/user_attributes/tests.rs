// SPDX-License-Identifier: Apache-2.0
//! Values, units, losses and counts of user-defined attributes.

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::CadIr;

use crate::loss::StepLossCode;
use crate::test_support::exchange::decode_inline;
use crate::test_support::validated_part::{part, Part, PartBody};

const CUBE: PartBody = PartBody::Solid {
    min: [0.0; 3],
    max: [10.0; 3],
};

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
fn a_second_view_of_a_product_holds_its_own_attribute() {
    let part = part(&[CUBE]);
    let (ir, losses) = decode(&format!(
        "#60=PRODUCT_DEFINITION('second','',#4,#5);
{}",
        attribute(
            &part,
            920,
            60,
            "Company",
            "Company",
            "DESCRIPTIVE_REPRESENTATION_ITEM('','NIST')"
        )
    ));
    assert!(losses.is_empty(), "{losses:?}");
    let [attribute] = attributes(&ir)[..] else {
        panic!("one attribute");
    };
    let AttributeTarget::ProductDefinition(target) = &attribute.target.entity else {
        panic!("a product definition target");
    };
    assert!(ir.model.product_definitions.len() >= 2);
    assert!(ir
        .model
        .product_definitions
        .iter()
        .any(|definition| &definition.id == target));
}

/// Unit records `#900` to `#919`, of which `#900` is the unit of a measure.
fn measured(part: &Part, units: &str, item: &str) -> String {
    format!(
        "{units}{}",
        attribute(part, 920, 6, "Measured", "Measured", item)
    )
}

const GRAM: &str = "(MASS_UNIT() NAMED_UNIT(*) SI_UNIT(.KILO.,.GRAM.))";
const METRE: &str = "(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.))";

#[test]
fn a_measure_reads_in_the_canonical_unit_of_its_unit() {
    let part = part(&[CUBE]);
    let stated = "MEASURE_REPRESENTATION_ITEM('',POSITIVE_RATIO_MEASURE(2.),#900)";
    let volume = "#901=DERIVED_UNIT_ELEMENT(#903,1.);\n#902=DERIVED_UNIT_ELEMENT(#904,-3.);\n";
    for (units, item, value, quantity) in [
        (
            format!("#900={METRE};\n"),
            stated,
            2000.0,
            Quantity::of(1, 0, 0, 0),
        ),
        (
            "#900=(CONVERSION_BASED_UNIT('INCH',#901) LENGTH_UNIT() NAMED_UNIT(#902));\n\
             #901=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#903);\n\
             #902=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);\n\
             #903=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n"
                .to_owned(),
            "(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() \
             MEASURE_WITH_UNIT(LENGTH_MEASURE(10.),#900) REPRESENTATION_ITEM(''))",
            254.0,
            Quantity::of(1, 0, 0, 0),
        ),
        (
            format!("#900=DERIVED_UNIT((#901,#902));\n{volume}#903={GRAM};\n#904={METRE};\n"),
            stated,
            2.0e-9,
            Quantity::of(-3, 1, 0, 0),
        ),
        (
            format!(
                "#900=DERIVED_UNIT((#901,#902));\n#901=DERIVED_UNIT_ELEMENT(#903,1.);\n\
                 #902=DERIVED_UNIT_ELEMENT(#904,2.);\n#904={METRE};\n\
                 #903=(CONVERSION_BASED_UNIT('ton',#905) MASS_UNIT() NAMED_UNIT(#906));\n\
                 #905=MASS_MEASURE_WITH_UNIT(MASS_MEASURE(1000.),#907);\n\
                 #906=DIMENSIONAL_EXPONENTS(0.,1.,0.,0.,0.,0.,0.);\n#907={GRAM};\n"
            ),
            stated,
            2.0e9,
            Quantity::of(2, 1, 0, 0),
        ),
        (
            "#900=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n".to_owned(),
            stated,
            2.0,
            Quantity::of(0, 0, 1, 0),
        ),
        (
            "#900=(NAMED_UNIT(*) SI_UNIT(.MILLI.,.SECOND.) TIME_UNIT());\n".to_owned(),
            stated,
            0.002,
            Quantity::of(0, 0, 0, 1),
        ),
        (
            "#900=(FREQUENCY_UNIT() NAMED_UNIT(*) SI_UNIT(.KILO.,.HERTZ.));\n".to_owned(),
            stated,
            2000.0,
            Quantity::of(0, 0, 0, -1),
        ),
        (
            "#900=(FORCE_UNIT() NAMED_UNIT(*) SI_UNIT($,.NEWTON.));\n".to_owned(),
            stated,
            2000.0,
            Quantity::of(1, 1, 0, -2),
        ),
        (
            "#900=(NAMED_UNIT(*) PRESSURE_UNIT() SI_UNIT(.MEGA.,.PASCAL.));\n".to_owned(),
            stated,
            2000.0,
            Quantity::of(-1, 1, 0, -2),
        ),
        (
            "#900=(ENERGY_UNIT() NAMED_UNIT(*) SI_UNIT($,.JOULE.));\n".to_owned(),
            stated,
            2.0e6,
            Quantity::of(2, 1, 0, -2),
        ),
        (
            "#900=(NAMED_UNIT(*) POWER_UNIT() SI_UNIT($,.WATT.));\n".to_owned(),
            stated,
            2.0e6,
            Quantity::of(2, 1, 0, -3),
        ),
        (
            String::new(),
            "VALUE_REPRESENTATION_ITEM('',POSITIVE_LENGTH_MEASURE(25.4))",
            25.4,
            Quantity::of(1, 0, 0, 0),
        ),
    ] {
        let (ir, losses) = decode(&measured(&part, &units, item));
        assert!(losses.is_empty(), "{units}: {losses:?}");
        let [attribute] = attributes(&ir)[..] else {
            panic!("{units}: one attribute");
        };
        let [Some(AttributeValue::Quantity {
            value: read,
            quantity: of,
        })] = attribute.values[..]
        else {
            panic!("{units}: {:?}", attribute.values);
        };
        assert_eq!(of, quantity, "{units}");
        assert!(
            (read.get() - value).abs() <= value * 1.0e-14,
            "{units}: {read:?}"
        );
    }
}

#[test]
fn a_measure_without_a_dimension_is_a_float() {
    let part = part(&[CUBE]);
    let item = "MEASURE_REPRESENTATION_ITEM('',RATIO_MEASURE(0.5),#900)";
    for units in [
        "#900=(NAMED_UNIT(#901) RATIO_UNIT());\n#901=DIMENSIONAL_EXPONENTS(0.,0.,0.,0.,0.,0.,0.);\n"
            .to_owned(),
        format!(
            "#900=DERIVED_UNIT((#901,#902));\n#901=DERIVED_UNIT_ELEMENT(#903,1.);\n\
             #902=DERIVED_UNIT_ELEMENT(#903,-1.);\n#903={METRE};\n"
        ),
    ] {
        let (ir, losses) = decode(&measured(&part, &units, item));
        assert!(losses.is_empty(), "{units}: {losses:?}");
        assert_eq!(
            attributes(&ir)[0].values,
            [AttributeValue::float(0.5)],
            "{units}"
        );
    }
}

#[test]
fn a_measure_with_an_unknown_unit_names_the_unit() {
    let part = part(&[CUBE]);
    let item = "MEASURE_REPRESENTATION_ITEM('',NUMERIC_MEASURE(3.),#900)";
    for (units, name) in [
        (
            "#900=(CONTEXT_DEPENDENT_UNIT('crates') NAMED_UNIT(#901));\n\
             #901=DIMENSIONAL_EXPONENTS(0.,0.,0.,0.,0.,0.,0.);\n"
                .to_owned(),
            "'crates' (#900)",
        ),
        (
            "#900=(NAMED_UNIT(*) SI_UNIT(.MILLI.,.AMPERE.) ELECTRIC_CURRENT_UNIT());\n".to_owned(),
            "MILLI AMPERE (#900)",
        ),
        (
            format!(
                "#900=DERIVED_UNIT((#901,#902));\n#901=DERIVED_UNIT_ELEMENT(#903,1.);\n\
                 #902=DERIVED_UNIT_ELEMENT(#904,-1.);\n#903={METRE};\n\
                 #904=(NAMED_UNIT(*) SI_UNIT($,.KELVIN.) THERMODYNAMIC_TEMPERATURE_UNIT());\n"
            ),
            "KELVIN (#904)",
        ),
        (
            format!(
                "#900=DERIVED_UNIT((#901));\n#901=DERIVED_UNIT_ELEMENT(#902,0.5);\n#902={METRE};\n"
            ),
            "DERIVED_UNIT #900",
        ),
        (
            "#900=(CONVERSION_BASED_UNIT('loop',#901) MASS_UNIT() NAMED_UNIT(#902));\n\
             #901=MASS_MEASURE_WITH_UNIT(MASS_MEASURE(2.),#900);\n\
             #902=DIMENSIONAL_EXPONENTS(0.,1.,0.,0.,0.,0.,0.);\n"
                .to_owned(),
            "'loop' (#900)",
        ),
    ] {
        let (ir, losses) = decode(&measured(&part, &units, item));
        assert_eq!(
            losses,
            [(
                "step/user-attribute.unread".to_owned(),
                format!(
                    "user-defined attribute 'Measured' of property #920 is not read: its unit \
                     {name} has no known canonical unit"
                )
            )],
            "{units}"
        );
        assert!(attributes(&ir).is_empty(), "{units}");
    }
}

#[test]
fn an_attribute_of_another_form_stays_unread() {
    let part = part(&[CUBE]);
    for (extra, name, reason) in [
        (
            attribute(
                &part,
                920,
                6,
                "Mass",
                "Mass",
                "VALUE_REPRESENTATION_ITEM('',MASS_MEASURE(25.4))",
            ),
            "Mass",
            "its measure has no unit, and its context assigns no single unit of that kind",
        ),
        (
            attribute(
                &part,
                920,
                6,
                "Length",
                "Length",
                "MEASURE_REPRESENTATION_ITEM('',LENGTH_MEASURE(3.),$)",
            ),
            "Length",
            "its measure states no number and unit",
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
fn a_property_whose_general_property_has_another_name_is_reported() {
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
    let two = format!(
        "{}{}",
        text(&part, 920, "Company", "NIST"),
        attribute(
            &part,
            930,
            6,
            "Mass",
            "Mass",
            "VALUE_REPRESENTATION_ITEM('',MASS_MEASURE(3.))"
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

#[test]
fn distinct_qualified_attributes_with_same_display_text_keep_separate_identities() {
    let part = part(&[CUBE]);
    let (ir, losses) = decode(&format!(
        "{}{}",
        text(&part, 920, "label", "primary"),
        text(&part, 940, "label", "secondary")
    ));
    assert!(losses.is_empty(), "{losses:?}");
    let attrs: Vec<_> = ir
        .model
        .attributes
        .iter()
        .filter(|a| a.name == "label")
        .collect();
    assert_eq!(attrs.len(), 2, "{attrs:?}");
    assert_ne!(attrs[0].id, attrs[1].id);
    assert_ne!(attrs[0].values, attrs[1].values);
}
