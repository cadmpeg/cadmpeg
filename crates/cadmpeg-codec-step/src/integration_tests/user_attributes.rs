// SPDX-License-Identifier: Apache-2.0
//! User-defined attributes of each kind of owner, and those of the NIST MBE
//! PMI STEP specimens in `corpus/nist-pmi/step`.

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::units::Quantity;

use super::nist_pmi_conformance::decode_specimen;
use crate::loss::StepLossCode;
use crate::test_support::exchange::decode_inline;
use crate::test_support::validated_part::{part, Part, PartBody};

const SPECIMENS: [&str; 8] = [
    "nist_ctc_01_asme1_ap242-e1.stp",
    "nist_ctc_02_asme1_ap242-e2.stp",
    "nist_ctc_03_asme1_ap242-e2.stp",
    "nist_ctc_04_asme1_ap242-e1.stp",
    "nist_ctc_05_asme1_ap242-e1.stp",
    "nist_ftc_06_asme1_ap242-e2.stp",
    "nist_ftc_07_asme1_ap242-e2.stp",
    "nist_ftc_10_asme1_ap242-e2.stp",
];

fn text_attributes(result: &DecodeResult) -> Vec<(String, String)> {
    result
        .ir()
        .model
        .attributes
        .iter()
        .filter(|attribute| {
            attribute
                .id
                .as_str()
                .starts_with("step:data:user_attribute#")
        })
        .filter(|attribute| {
            matches!(
                attribute.target.entity,
                AttributeTarget::ProductDefinition(_)
            )
        })
        .filter_map(|attribute| match attribute.values.as_slice() {
            [Some(AttributeValue::String(value))] => Some((attribute.name.clone(), value.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn each_specimen_states_as_many_part_attributes_as_the_decode_finds() {
    for name in SPECIMENS {
        let result = decode_specimen(name);
        let differing: Vec<&str> = result
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code == StepLossCode::UserAttributeCountDiffers.kind()
                    || loss.code == StepLossCode::UserAttributeCountUnread.kind()
            })
            .map(|loss| loss.message.as_str())
            .collect();
        assert!(differing.is_empty(), "{name}: {differing:?}");
    }
}

#[test]
fn ctc_01_states_who_modelled_it() {
    let attributes = text_attributes(decode_specimen("nist_ctc_01_asme1_ap242-e1.stp"));
    assert!(
        attributes.contains(&("Modeled By".to_owned(), "Engineer".to_owned())),
        "{attributes:?}"
    );
    assert!(
        attributes.contains(&("CAGE Code".to_owned(), "64JW1".to_owned())),
        "{attributes:?}"
    );
}

fn attributes_named<'a>(result: &'a DecodeResult, name: &str) -> Vec<&'a SourceAttribute> {
    result
        .ir()
        .model
        .attributes
        .iter()
        .filter(|attribute| attribute.name == name)
        .collect()
}

fn unread(result: &DecodeResult) -> Vec<&str> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::UserAttributeUnread.kind())
        .map(|loss| loss.message.as_str())
        .collect()
}

#[track_caller]
fn assert_quantity(attribute: &SourceAttribute, expected: f64, quantity: Quantity) {
    let [Some(AttributeValue::Quantity {
        value,
        quantity: read,
    })] = attribute.values[..]
    else {
        panic!("{attribute:?}");
    };
    assert_eq!(read, quantity, "{attribute:?}");
    assert!(
        (value.get() - expected).abs() <= expected.abs() * 1.0e-14,
        "{attribute:?}"
    );
}

const PART_DEFINITION: u64 = 6;
const USAGE: u64 = 53;
const USAGE_SHAPE: u64 = 54;
const ASPECT: u64 = 910;

fn cube() -> Part {
    let mut part = part(&[PartBody::Solid {
        min: [0.0; 3],
        max: [10.0; 3],
    }]);
    part.records.push_str(
        "#50=PRODUCT('A','Assembly','',(#2));\n\
         #51=PRODUCT_DEFINITION_FORMATION('','',#50);\n\
         #52=PRODUCT_DEFINITION('design','',#51,#5);\n\
         #53=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','First copy','',#52,#6,$);\n\
         #54=PRODUCT_DEFINITION_SHAPE('','',#53);\n",
    );
    part
}

fn records_of(part: &Part, entity: &str) -> Vec<u64> {
    let opening = format!("={entity}(");
    part.records
        .lines()
        .filter(|line| line.contains(&opening))
        .map(|line| {
            let (id, _) = line[1..].split_once('=').expect("a record");
            id.parse().expect("an instance number")
        })
        .collect()
}

/// A property `Width` of 3 mm on the record `owner`.
fn width(part: &Part, owner: u64) -> String {
    format!(
        "#920=PROPERTY_DEFINITION('Width',$,#{owner});\n\
         #921=GENERAL_PROPERTY('','Width',$);\n\
         #922=GENERAL_PROPERTY_ASSOCIATION('',$,#921,#920);\n\
         #923=PROPERTY_DEFINITION_REPRESENTATION(#920,#924);\n\
         #924=REPRESENTATION('',(#925),#{});\n\
         #925=MEASURE_REPRESENTATION_ITEM('',LENGTH_MEASURE(3.),#{});\n",
        part.context, part.length_unit
    )
}

/// A shape aspect of the part with one item usage for each of `items`.
fn aspect(part: &Part, items: &[u64]) -> String {
    let usages = (ASPECT + 1..).zip(items).map(|(id, item)| {
        format!(
            "#{id}=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#{ASPECT},#{},#{item});\n",
            part.representation
        )
    });
    std::iter::once(format!(
        "#{ASPECT}=SHAPE_ASPECT('','',#{},.T.);\n",
        part.shape
    ))
    .chain(usages)
    .collect()
}

fn owners(part: &Part, extra: &str) -> (Vec<AttributeTarget>, Vec<String>) {
    let result = decode_inline(&format!("{}{extra}", part.records));
    let attributes = attributes_named(&result, "Width");
    for attribute in &attributes {
        assert_quantity(attribute, 3.0, Quantity::LENGTH);
        assert_eq!(attribute.target.path, None);
    }
    crate::test_support::assert_valid(result.ir());
    (
        attributes
            .into_iter()
            .map(|attribute| attribute.target.entity.clone())
            .collect(),
        unread(&result).into_iter().map(str::to_owned).collect(),
    )
}

#[test]
fn an_attribute_of_a_part_targets_its_product_definition() {
    let part = cube();
    for owner in [PART_DEFINITION, part.shape] {
        let (targets, unread) = owners(&part, &width(&part, owner));
        assert!(unread.is_empty(), "{unread:?}");
        assert!(
            matches!(&targets[..], [AttributeTarget::ProductDefinition(_)]),
            "{targets:?}"
        );
    }
}

#[test]
fn an_attribute_of_an_assembly_usage_targets_its_occurrence() {
    let part = cube();
    for owner in [USAGE, USAGE_SHAPE] {
        let (targets, unread) = owners(&part, &width(&part, owner));
        assert!(unread.is_empty(), "{unread:?}");
        let [AttributeTarget::Occurrence(occurrence)] = &targets[..] else {
            panic!("{targets:?}");
        };
        assert_eq!(occurrence.as_str(), "step:product:occurrence#53");
    }
}

#[test]
fn an_attribute_of_an_aspect_targets_the_face_edge_or_body_of_its_usage() {
    let part = cube();
    let face = part_face(&part);
    let edge = records_of(&part, "EDGE_CURVE")[0];
    let body = part.items[0];
    for (item, expected) in [
        (face, format!("step:data:face#{face}")),
        (edge, format!("step:data:edge#{edge}")),
        (body, format!("step:data:body#{body}")),
    ] {
        let (targets, unread) = owners(
            &part,
            &format!("{}{}", aspect(&part, &[item]), width(&part, ASPECT)),
        );
        assert!(unread.is_empty(), "{unread:?}");
        let target = match &targets[..] {
            [AttributeTarget::Face(id)] if item == face => id.as_str(),
            [AttributeTarget::Edge(id)] if item == edge => id.as_str(),
            [AttributeTarget::Body(id)] if item == body => id.as_str(),
            other => panic!("#{item}: {other:?}"),
        };
        assert_eq!(target, expected);
    }
}

fn part_face(part: &Part) -> u64 {
    records_of(part, "ADVANCED_FACE")[0]
}

#[test]
fn an_attribute_of_an_aspect_of_two_faces_is_on_each() {
    let part = cube();
    let faces = records_of(&part, "ADVANCED_FACE");
    let (targets, unread) = owners(
        &part,
        &format!("{}{}", aspect(&part, &faces[..2]), width(&part, ASPECT)),
    );
    assert!(unread.is_empty(), "{unread:?}");
    let [AttributeTarget::Face(first), AttributeTarget::Face(second)] = &targets[..] else {
        panic!("{targets:?}");
    };
    assert_eq!(
        [first.as_str(), second.as_str()],
        [
            format!("step:data:face#{}", faces[0]),
            format!("step:data:face#{}", faces[1])
        ]
    );
}

#[test]
fn an_attribute_of_an_aspect_names_the_items_that_do_not_decode() {
    let part = cube();
    let face = part_face(&part);
    let named = |owner: &str| {
        format!("user-defined attribute 'Width' of property #920 is not read: {owner}")
    };
    let (targets, unread) = owners(
        &part,
        &format!("{}{}", aspect(&part, &[face, 5]), width(&part, ASPECT)),
    );
    assert!(
        matches!(&targets[..], [AttributeTarget::Face(_)]),
        "{targets:?}"
    );
    assert_eq!(
        unread,
        [named(
            "its owner SHAPE_ASPECT #910 has parts that are no decoded geometric item: \
             PRODUCT_DEFINITION_CONTEXT #5"
        )]
    );

    let (targets, unread) = owners(
        &part,
        &format!("{}{}", aspect(&part, &[]), width(&part, ASPECT)),
    );
    assert!(targets.is_empty(), "{targets:?}");
    assert_eq!(
        unread,
        [named(
            "its owner SHAPE_ASPECT #910 identifies no decoded geometric item"
        )]
    );
}

#[test]
fn an_attribute_of_a_geometric_set_is_on_its_members_when_each_decodes() {
    let part = cube();
    let line = records_of(&part, "LINE")[0];
    let set = |members: &str| {
        format!(
            "#930=GEOMETRIC_CURVE_SET('',({members}));\n{}{}",
            aspect(&part, &[930]),
            width(&part, ASPECT)
        )
    };
    let (targets, unread) = owners(&part, &set(&format!("#{line}")));
    assert!(unread.is_empty(), "{unread:?}");
    let [AttributeTarget::Curve(curve)] = &targets[..] else {
        panic!("{targets:?}");
    };
    assert_eq!(curve.as_str(), format!("step:data:curve#{line}"));

    let (targets, unread) = owners(&part, &set(&format!("#{line},#5")));
    assert!(targets.is_empty(), "{targets:?}");
    assert_eq!(
        unread,
        [
            "user-defined attribute 'Width' of property #920 is not read: its owner \
             SHAPE_ASPECT #910 has parts that are no decoded geometric item: \
             GEOMETRIC_CURVE_SET #930"
        ]
    );
}

#[test]
fn an_attribute_of_another_owner_names_it() {
    let part = cube();
    let (targets, unread) = owners(&part, &width(&part, 3));
    assert!(targets.is_empty(), "{targets:?}");
    assert_eq!(
        unread,
        [
            "user-defined attribute 'Width' of property #920 is not read: its owner PRODUCT #3 is \
             not a decoded part, occurrence, or shape aspect"
        ]
    );
}

#[test]
fn an_attribute_with_an_unknown_unit_names_the_unit() {
    let part = cube();
    let extra = width(&part, PART_DEFINITION).replace(
        &format!("LENGTH_MEASURE(3.),#{}", part.length_unit),
        "NUMERIC_MEASURE(3.),#930",
    );
    let (targets, unread) = owners(
        &part,
        &format!(
            "{extra}#930=(CONTEXT_DEPENDENT_UNIT('crates') NAMED_UNIT(#931));\n\
             #931=DIMENSIONAL_EXPONENTS(0.,0.,0.,0.,0.,0.,0.);\n"
        ),
    );
    assert!(targets.is_empty(), "{targets:?}");
    assert_eq!(
        unread,
        [
            "user-defined attribute 'Width' of property #920 is not read: its unit 'crates' (#930) \
             has no known canonical unit"
        ]
    );
}

#[test]
fn the_specimens_state_density_and_inertia_in_canonical_units() {
    for name in [
        "nist_ctc_04_asme1_ap242-e1.stp",
        "nist_ftc_07_asme1_ap242-e2.stp",
        "nist_ftc_10_asme1_ap242-e2.stp",
    ] {
        let result = decode_specimen(name);
        for (attribute, value, quantity) in [
            ("Density", 1.0e-6, Quantity::of(-3, 1, 0, 0)),
            ("Ixx", 1.0e9, Quantity::of(2, 1, 0, 0)),
            ("Iyy", 1.0e9, Quantity::of(2, 1, 0, 0)),
            ("Izz", 1.0e9, Quantity::of(2, 1, 0, 0)),
        ] {
            let stated = attributes_named(result, attribute);
            assert!(!stated.is_empty(), "{name}: {attribute}");
            for stated in stated {
                assert_quantity(stated, value, quantity);
            }
        }
        assert_eq!(unread(result), [""; 0], "{name}");
    }
}

#[test]
fn ctc_04_states_an_origin_and_the_angle_of_a_sketch_curve() {
    let result = decode_specimen("nist_ctc_04_asme1_ap242-e1.stp");
    let origins = attributes_named(result, "OriginX");
    assert!(!origins.is_empty());
    for origin in origins {
        assert_quantity(origin, 40.0, Quantity::LENGTH);
    }
    let [angle] = attributes_named(result, "Angle")[..] else {
        panic!("one angle");
    };
    assert_quantity(angle, std::f64::consts::FRAC_PI_2, Quantity::ANGLE);
    let AttributeTarget::Curve(curve) = &angle.target.entity else {
        panic!("{angle:?}");
    };
    assert_eq!(curve.as_str(), "step:data:curve#17409");
}

#[test]
fn ftc_06_names_the_hole_attributes_whose_faces_it_does_not_identify() {
    let result = decode_specimen("nist_ftc_06_asme1_ap242-e2.stp");
    let unread = unread(result);
    assert_eq!(unread.len(), 4, "{unread:?}");
    for name in ["DB", "T", "DFS", "TFS"] {
        assert!(attributes_named(result, name).is_empty(), "{name}");
        assert!(
            unread.iter().any(|message| message
                .starts_with(&format!("user-defined attribute '{name}' of property"))
                && message.contains("its owner SHAPE_ASPECT #2548")),
            "{name}: {unread:?}"
        );
    }
}
