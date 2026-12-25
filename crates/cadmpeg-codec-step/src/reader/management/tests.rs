// SPDX-License-Identifier: Apache-2.0
//! Management data of a part.

use std::collections::BTreeMap;

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::CadIr;

use crate::test_support::exchange::decode_inline;
use crate::test_support::validated_part::{part, PartBody};
use crate::test_support::{assert_valid, retains_record_number};

const CUBE: PartBody = PartBody::Solid {
    min: [0.0; 3],
    max: [10.0; 3],
};

/// A person `#50` of an organization `#51`, joined by `#52`.
const PERSON: &str = "#50=PERSON('p1','Doe','Jane',('Q','R'),$,('PhD'));\n\
     #51=ORGANIZATION('o1','Works','a works');\n\
     #52=PERSON_AND_ORGANIZATION(#50,#51);\n";

/// A date and time `#63`, one hour behind coordinated universal time.
const DATE: &str = "#60=CALENDAR_DATE(1999,28,2);\n\
     #61=COORDINATED_UNIVERSAL_TIME_OFFSET(1,$,.BEHIND.);\n\
     #62=LOCAL_TIME(9,5,7.5,#61);\n\
     #63=DATE_AND_TIME(#60,#62);\n";

/// The part `#3` with the definition `#6` of the formation `#4`, and `extra`.
fn decode(extra: &str) -> CadIr {
    decode_with(extra, |records| records)
}

fn decode_with(extra: &str, edit: impl Fn(String) -> String) -> CadIr {
    let records = edit(part(&[CUBE]).records);
    let ir = decode_inline(&format!("{records}{extra}")).ir().clone();
    assert_valid(&ir);
    ir
}

/// The values of each management attribute by its name, with `None` for an
/// omitted value. Every one is an attribute of the one product definition.
fn stated(ir: &CadIr) -> BTreeMap<String, Vec<Option<String>>> {
    ir.model
        .attributes
        .iter()
        .filter(|attribute| {
            attribute
                .id
                .as_str()
                .starts_with("step:data:management_attribute#")
        })
        .map(|attribute| {
            let definition =
                AttributeTarget::ProductDefinition(ir.model.product_definitions[0].id.clone());
            assert_eq!(attribute.target, definition.into());
            let values = attribute.values.iter().map(|value| {
                value.as_ref().map(|value| match value {
                    AttributeValue::String(text) => text.clone(),
                    other => panic!("a text value, not {other:?}"),
                })
            });
            (attribute.name.clone(), values.collect())
        })
        .collect()
}

fn texts(values: &[&str]) -> Vec<Option<String>> {
    values
        .iter()
        .map(|value| Some((*value).to_owned()))
        .collect()
}

fn retained(ir: &CadIr, numbers: impl IntoIterator<Item = u64>) -> Vec<u64> {
    numbers
        .into_iter()
        .filter(|&number| retains_record_number(ir, number))
        .collect()
}

#[test]
fn a_category_and_its_parent_are_attributes_of_the_product() {
    let ir = decode(
        "#40=PRODUCT_RELATED_PRODUCT_CATEGORY('detail',$,(#3));\n\
         #41=PRODUCT_CATEGORY('part','');\n\
         #42=PRODUCT_CATEGORY_RELATIONSHIP('kind','of',#41,#40);\n",
    );
    let stated = stated(&ir);
    assert_eq!(
        stated["product_category"],
        [Some("detail".to_owned()), None]
    );
    assert_eq!(
        stated["product_category_relationship"],
        texts(&["part", "", "kind", "of"])
    );
    assert_eq!(retained(&ir, 40..=42), Vec::<u64>::new());
}

#[test]
fn a_restricted_context_states_its_discipline_or_life_cycle_stage() {
    let ir = decode_with("", |records| {
        records
            .replace("#2=PRODUCT_CONTEXT(", "#2=MECHANICAL_CONTEXT(")
            .replace("#5=PRODUCT_DEFINITION_CONTEXT(", "#5=DESIGN_CONTEXT(")
    });
    let stated = stated(&ir);
    assert_eq!(stated["mechanical_context"], texts(&["", "mechanical"]));
    assert_eq!(
        stated["design_context"],
        texts(&["part definition", "design"])
    );
    assert_eq!(retained(&ir, [2, 5]), Vec::<u64>::new());
}

/// The configuration-control records of AP203 and the applied assignments of
/// the later protocols state the same.
#[test]
fn an_approval_states_its_status_date_and_person() {
    for assignment in ["CC_DESIGN_APPROVAL", "APPLIED_APPROVAL_ASSIGNMENT"] {
        let ir = decode(&format!(
            "{PERSON}{DATE}\
             #70=APPROVAL_STATUS('approved');\n\
             #71=APPROVAL(#70,'released');\n\
             #72={assignment}(#71,(#4,#6));\n\
             #73=APPROVAL_DATE_TIME(#63,#71);\n\
             #74=APPROVAL_ROLE('checker');\n\
             #75=APPROVAL_PERSON_ORGANIZATION(#52,#71,#74);\n"
        ));
        let stated = stated(&ir);
        assert_eq!(stated["approval"], texts(&["approved", "released"]));
        assert_eq!(
            stated["approval_date_time"],
            texts(&["1999-02-28T09:05:07.5-01:00"])
        );
        assert_eq!(
            stated["approval_person_organization"],
            texts(&["checker", "p1", "Doe", "Jane", "o1", "Works", "a works"])
        );
        assert_eq!(
            stated["approval_person_organization.middle_names"],
            texts(&["Q", "R"])
        );
        assert_eq!(
            stated["approval_person_organization.suffix_titles"],
            texts(&["PhD"])
        );
        assert!(!stated.contains_key("approval_person_organization.prefix_titles"));
        assert_eq!(retained(&ir, 50..=75), Vec::<u64>::new());
    }
}

#[test]
fn an_assignment_to_a_security_classification_names_the_classification() {
    let ir = decode(&format!(
        "{PERSON}{DATE}\
         #70=SECURITY_CLASSIFICATION_LEVEL('unclassified');\n\
         #71=SECURITY_CLASSIFICATION('s','trade',#70);\n\
         #72=CC_DESIGN_SECURITY_CLASSIFICATION(#71,(#4));\n\
         #73=DATE_TIME_ROLE('classification_date');\n\
         #74=CC_DESIGN_DATE_AND_TIME_ASSIGNMENT(#63,#73,(#71));\n\
         #75=PERSON_AND_ORGANIZATION_ROLE('classification_officer');\n\
         #76=CC_DESIGN_PERSON_AND_ORGANIZATION_ASSIGNMENT(#52,#75,(#71));\n\
         #77=PERSON_AND_ORGANIZATION_ROLE('design_owner');\n\
         #78=CC_DESIGN_PERSON_AND_ORGANIZATION_ASSIGNMENT(#52,#77,(#3));\n"
    ));
    let stated = stated(&ir);
    assert_eq!(
        stated["security_classification"],
        texts(&["unclassified", "s", "trade"])
    );
    assert_eq!(
        stated["security_classification.date_and_time_assignment"],
        texts(&["classification_date", "1999-02-28T09:05:07.5-01:00"])
    );
    assert_eq!(
        stated["security_classification.person_and_organization_assignment"][0],
        Some("classification_officer".to_owned())
    );
    assert_eq!(
        stated["person_and_organization_assignment"][0],
        Some("design_owner".to_owned())
    );
    assert_eq!(retained(&ir, 50..=78), Vec::<u64>::new());
}

/// The dates that `CC_DESIGN_DATE_AND_TIME_ASSIGNMENT` records with `date` and
/// `time` give, or `None` where the assignment is retained.
fn date(date: &str, time: &str, zone: &str) -> Option<String> {
    let ir = decode(&format!(
        "#60=CALENDAR_DATE({date});\n\
         #61=COORDINATED_UNIVERSAL_TIME_OFFSET({zone});\n\
         #62=LOCAL_TIME({time},#61);\n\
         #63=DATE_AND_TIME(#60,#62);\n\
         #64=DATE_TIME_ROLE('creation_date');\n\
         #65=CC_DESIGN_DATE_AND_TIME_ASSIGNMENT(#63,#64,(#6));\n"
    ));
    let found = stated(&ir)
        .remove("date_and_time_assignment")
        .and_then(|mut values| values.pop().flatten());
    let expected: &[u64] = if found.is_some() { &[] } else { &[65] };
    assert_eq!(retained(&ir, [65]), expected);
    found
}

#[test]
fn a_date_reads_in_the_order_year_day_month() {
    for (calendar, time, zone, expected) in [
        (
            "2000,29,2",
            "0,0,0.",
            "0,0,.EXACT.",
            "2000-02-29T00:00:00+00:00",
        ),
        (
            "1998,3,12",
            "23,59,$",
            "5,30,.AHEAD.",
            "1998-12-03T23:59+05:30",
        ),
        ("1998,3,12", "7,$,$", "8,0,.BEHIND.", "1998-12-03T07-08:00"),
    ] {
        assert_eq!(date(calendar, time, zone).as_deref(), Some(expected));
    }
}

#[test]
fn a_date_that_no_calendar_has_is_retained() {
    for (calendar, time, zone) in [
        // Month and day exchanged.
        ("1998,12,13", "0,0,0.", "0,0,.EXACT."),
        ("1900,29,2", "0,0,0.", "0,0,.EXACT."),
        ("1998,0,1", "0,0,0.", "0,0,.EXACT."),
        ("1998,1,1", "24,0,0.", "0,0,.EXACT."),
        ("1998,1,1", "0,60,0.", "0,0,.EXACT."),
        ("1998,1,1", "0,$,5.", "0,0,.EXACT."),
        ("1998,1,1", "0,0,0.", "5,0,.EXACT."),
        ("1998,1,1", "0,0,0.", "5,0,.ASIDE."),
    ] {
        assert_eq!(date(calendar, time, zone), None, "{calendar} {time} {zone}");
    }
}

/// An item that is no product keeps the whole assignment as source.
#[test]
fn an_assignment_to_another_item_is_retained() {
    let ir = decode(&format!(
        "{PERSON}\
         #70=APPROVAL_STATUS('approved');\n\
         #71=APPROVAL(#70,'');\n\
         #72=CC_DESIGN_APPROVAL(#71,(#6,#1));\n\
         #75=PERSON_AND_ORGANIZATION_ROLE('creator');\n\
         #76=CC_DESIGN_PERSON_AND_ORGANIZATION_ASSIGNMENT(#52,#75,(#1));\n"
    ));
    assert_eq!(stated(&ir), BTreeMap::new());
    assert_eq!(retained(&ir, 50..=76), [50, 51, 52, 70, 71, 72, 75, 76]);
}

#[test]
fn a_blank_styled_representation_of_read_items_states_nothing_more() {
    let styled = |name: &str, items: &str| {
        let part = part(&[CUBE]);
        let ir = decode(&format!(
            "#40=COLOUR_RGB('',1.,0.,0.);\n\
             #41=FILL_AREA_STYLE_COLOUR('',#40);\n\
             #42=FILL_AREA_STYLE('',(#41));\n\
             #43=SURFACE_STYLE_FILL_AREA(#42);\n\
             #44=SURFACE_SIDE_STYLE('',(#43));\n\
             #45=SURFACE_STYLE_USAGE(.BOTH.,#44);\n\
             #46=PRESENTATION_STYLE_ASSIGNMENT((#45));\n\
             #47=STYLED_ITEM('',(#46),#{item});\n\
             #48=MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('{name}',({items}),#{context});\n",
            item = part.items[0],
            context = part.context,
        ));
        retained(&ir, [48])
    };
    assert_eq!(styled("", "#47"), Vec::<u64>::new());
    assert_eq!(styled("exploded", "#47"), [48]);
    assert_eq!(styled("", ""), [48]);
}
