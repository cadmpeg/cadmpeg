// SPDX-License-Identifier: Apache-2.0
//! A fit and a datum state only the text the source gives.

use cadmpeg_ir::design::parameter::FitZone;
use cadmpeg_ir::pmi::PmiDefinition;

use crate::test_support::exchange::decode_inline;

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
