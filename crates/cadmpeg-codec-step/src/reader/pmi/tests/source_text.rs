// SPDX-License-Identifier: Apache-2.0
//! A fit and a datum state only the text the source gives.

use cadmpeg_ir::design::parameter::FitZone;
use cadmpeg_ir::pmi::PmiDefinition;

use crate::loss::StepLossCode;
use crate::test_support::exchange::decode_inline;

fn invalid_strings(records: &str) -> usize {
    let result = decode_inline(records);
    let losses = result.report().losses.iter();
    losses
        .filter(|loss| loss.code == StepLossCode::MetadataStringInvalid.kind())
        .count()
}

#[test]
fn fit_requires_a_letter_and_grade_and_splits_combined_text() {
    assert!(super::super::step_fit("H", None, "", "").is_none());
    assert!(super::super::step_fit("", Some(FitZone::Hole), "7", "").is_none());
    let fit = super::super::step_fit("h7", None, "", "").expect("combined designation");
    assert_eq!(fit.form_variance, "H");
    assert_eq!(fit.grade, "7");
    assert_eq!(fit.zone, FitZone::Shaft);
}

#[test]
fn absent_datum_identifiers_and_target_form_are_not_invented() {
    let result = decode_inline(
        "#5=PRODUCT_DEFINITION_SHAPE('PMI shape','',#99);\n\
#6=DATUM('datum',$,#5,.F.,$);\n\
#7=DATUM_TARGET('target','',#5,.F.,'');\n\
#99=UNRESOLVED_PRODUCT();",
    );
    assert!(result.ir().model.pmi.iter().any(|annotation| matches!(
        &annotation.definition,
        PmiDefinition::Datum {
            identification: None
        }
    )));
    assert!(result.ir().model.pmi.iter().any(|annotation| matches!(
        &annotation.definition,
        PmiDefinition::DatumTarget {
            form: None,
            identification: None,
            ..
        }
    )));
}

#[test]
fn each_unreadable_string_of_a_record_is_one_loss() {
    for (name, description, losses) in [
        (r"\X\GG", "valid", 1),
        (r"\X\GG", r"\X\GG", 2),
        (r"\X\GG", r"later \X\GG", 2),
    ] {
        let records = format!(
            "#5=PRODUCT_DEFINITION_SHAPE('PMI shape','',#99);\n\
#6=SHAPE_ASPECT('from','',#5,.T.);\n\
#7=SHAPE_ASPECT('to','',#5,.T.);\n\
#10=DIMENSIONAL_LOCATION('{name}','{description}',#6,#7);\n\
#99=UNRESOLVED_PRODUCT();"
        );
        assert_eq!(invalid_strings(&records), losses, "{name} {description}");
    }
}

#[test]
fn an_unreadable_string_that_two_dimensions_read_is_one_loss() {
    let losses = invalid_strings(
        r"#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#2=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('model','3D'));
#5=PRODUCT_DEFINITION_SHAPE('PMI shape','',#99);
#6=SHAPE_ASPECT('hole','',#5,.T.);
#10=DIMENSIONAL_SIZE(#6,'diameter');
#11=DIMENSIONAL_SIZE(#6,'radius');
#12=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(5.),#1) QUALIFIED_REPRESENTATION_ITEM((#13)) REPRESENTATION_ITEM('nominal value'));
#13=TYPE_QUALIFIER('\X\GG');
#20=SHAPE_DIMENSION_REPRESENTATION('',(#12),#2);
#21=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#10,#20);
#22=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#11,#20);
#99=UNRESOLVED_PRODUCT();",
    );
    assert_eq!(losses, 1);
}
