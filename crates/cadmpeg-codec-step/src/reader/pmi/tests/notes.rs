// SPDX-License-Identifier: Apache-2.0
//! Notes that a property states as text.

use super::annotation;
use crate::loss::StepLossCode;
use crate::test_support::exchange::decode_inline;
use crate::test_support::validated_part::{part, PartBody};
use crate::test_support::{assert_valid, retains_record_number};
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::pmi::{PmiDefinition, PmiTarget};

const ASPECT: &str = "#910=SHAPE_ASPECT('','',#7,.T.);\n";

/// The part of `validated_part` with an assembly usage of it, and `records`.
/// `CONTEXT`, `SHAPE_OF_PART` and `BODY` stand for records of the part.
fn decode(records: &str) -> DecodeResult {
    let part = part(&[PartBody::Solid {
        min: [0.0; 3],
        max: [10.0; 3],
    }]);
    let records = records
        .replace("CONTEXT", &format!("#{}", part.context))
        .replace("SHAPE_OF_PART", &format!("#{}", part.representation))
        .replace("BODY", &format!("#{}", part.items[0]));
    let result = decode_inline(&format!(
        "{}#50=PRODUCT('A','Assembly','',(#2));
#51=PRODUCT_DEFINITION_FORMATION('','',#50);
#52=PRODUCT_DEFINITION('design','',#51,#5);
#53=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','First copy','',#52,#6,$);
#54=PRODUCT_DEFINITION_SHAPE('','',#53);
{records}",
        part.records
    ));
    assert_valid(result.ir());
    result
}

/// A `semantic text` property #920 of the record `owner` with the items `items`.
fn note(owner: &str, items: &[&str]) -> String {
    let ids = (0..items.len()).map(|index| format!("#{}", 930 + index));
    let ids = ids.collect::<Vec<_>>();
    let rows = ids
        .iter()
        .zip(items)
        .map(|(id, item)| format!("{id}={item};\n"));
    format!(
        "#920=PROPERTY_DEFINITION('semantic text','',{owner});
#921=PROPERTY_DEFINITION_REPRESENTATION(#920,#922);
#922=REPRESENTATION('',({}),CONTEXT);
#923=GENERAL_PROPERTY('','semantic text',$);
#924=GENERAL_PROPERTY_ASSOCIATION('',$,#923,#920);
{}",
        ids.join(","),
        rows.collect::<String>()
    )
}

fn text(result: &DecodeResult, id: u64) -> &str {
    match &annotation(result, id).definition {
        PmiDefinition::Note { text } => text,
        other => panic!("{other:?}"),
    }
}

fn target(result: &DecodeResult, id: u64) -> &PmiTarget {
    match &annotation(result, id).targets[..] {
        [target] => &target.entity,
        other => panic!("{other:?}"),
    }
}

fn notes(result: &DecodeResult) -> usize {
    let annotations = result.ir().model.pmi.iter();
    annotations
        .filter(|annotation| matches!(annotation.definition, PmiDefinition::Note { .. }))
        .count()
}

fn losses(result: &DecodeResult, code: StepLossCode) -> Vec<&str> {
    let losses = result.report().losses.iter();
    losses
        .filter(|loss| loss.code == code.kind())
        .map(|loss| loss.message.as_str())
        .collect()
}

#[test]
fn a_note_of_an_aspect_is_on_the_item_of_its_usage() {
    let result = decode(&format!(
        "{ASPECT}#911=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#910,SHAPE_OF_PART,BODY);\n{}",
        note(
            "#910",
            &["DESCRIPTIVE_REPRESENTATION_ITEM('Text.4','4X R0.15 #{diameter}\\X2\\F055\\X0\\')"]
        )
    ));
    assert_eq!(text(&result, 920), "4X R0.15 #{diameter}\u{f055}");
    assert_eq!(annotation(&result, 920).name.as_deref(), Some("Text.4"));
    assert!(matches!(target(&result, 920), PmiTarget::Body { .. }));
    for code in [
        StepLossCode::PmiAspectUnresolved,
        StepLossCode::PmiNoteUnread,
        StepLossCode::PmiNoteLineOrderAssumed,
        StepLossCode::UserAttributeUnread,
    ] {
        assert_eq!(losses(&result, code), [""; 0]);
    }
    for id in [920, 921, 922, 923, 924, 930] {
        assert!(!retains_record_number(result.ir(), id), "#{id}");
    }
    assert!(result.ir().model.attributes.is_empty());
}

#[test]
fn a_note_of_a_shape_is_on_its_part_or_occurrence() {
    let item = ["DESCRIPTIVE_REPRESENTATION_ITEM('','DEBURR')"];
    let result = decode(&note("#7", &item));
    assert_eq!(annotation(&result, 920).name, None);
    let PmiTarget::Product { product } = target(&result, 920) else {
        panic!("{:?}", target(&result, 920));
    };
    assert_eq!(product.as_str(), "step:product:product#3");
    let result = decode(&note("#54", &item));
    let PmiTarget::Occurrence { occurrence } = target(&result, 920) else {
        panic!("{:?}", target(&result, 920));
    };
    assert_eq!(occurrence.as_str(), "step:product:occurrence#53");
}

#[test]
fn the_lines_of_a_note_keep_the_order_of_the_file() {
    let line = |text: &str| format!("DESCRIPTIVE_REPRESENTATION_ITEM('Text.1','{text}')");
    let lines = [line("NOTES:"), line(""), line("  B"), line("A\\X\\0AC")];
    let result = decode(&note("#7", &lines.each_ref().map(String::as_str)));
    assert_eq!(text(&result, 920), "NOTES:\n\n  B\nA\nC");
    let assumed = losses(&result, StepLossCode::PmiNoteLineOrderAssumed);
    assert_eq!(assumed.len(), 1);
    assert!(assumed[0].contains("#920"), "{assumed:?}");
}

#[test]
fn items_with_different_names_stay_opaque() {
    let result = decode(&note(
        "#7",
        &[
            "DESCRIPTIVE_REPRESENTATION_ITEM('one','A')",
            "DESCRIPTIVE_REPRESENTATION_ITEM('two','B')",
        ],
    ));
    assert_eq!(text(&result, 920), "A\nB");
    assert_eq!(annotation(&result, 920).name, None);
    assert!(retains_record_number(result.ir(), 930));
    assert!(retains_record_number(result.ir(), 931));
}

#[test]
fn the_parts_of_a_dimension_are_no_note() {
    let part = |text: &str| {
        format!("DESCRIPTIVE_REPRESENTATION_ITEM('Oriented Linear Dimension.12','{text}')")
    };
    let parts = [part(".30"), part(".02"), part("\\X2\\00B1\\X0\\")];
    let result = decode(&note("#7", &parts.each_ref().map(String::as_str)));
    assert_eq!(notes(&result), 0);
    let unread = losses(&result, StepLossCode::PmiDimensionTextUnread);
    assert_eq!(unread.len(), 1);
    assert!(
        unread[0].contains("Oriented Linear Dimension.12"),
        "{unread:?}"
    );
    for id in [920, 921, 922, 923, 924, 930, 931, 932] {
        assert!(retains_record_number(result.ir(), id), "#{id}");
    }
}

#[test]
fn a_note_of_an_owner_that_is_not_read_has_an_unresolved_target() {
    let item = ["DESCRIPTIVE_REPRESENTATION_ITEM('','A')"];
    for (records, owner) in [(ASPECT, "#910"), ("", "#3")] {
        let result = decode(&format!("{records}{}", note(owner, &item)));
        assert_eq!(text(&result, 920), "A");
        assert_eq!(target(&result, 920).unresolved_text(), Some(owner));
        let unresolved = losses(&result, StepLossCode::PmiAspectUnresolved);
        assert_eq!(unresolved.len(), 1, "{unresolved:?}");
        assert!(unresolved[0].contains(owner), "{unresolved:?}");
    }
    let result = decode(&note("$", &item));
    assert!(annotation(&result, 920).targets.is_empty());
    assert_eq!(losses(&result, StepLossCode::PmiAspectUnresolved).len(), 1);
}

#[test]
fn an_unnamed_property_is_a_note_only_on_a_note_aspect() {
    for (description, count) in [("NOTE", 1), ("", 0)] {
        let result = decode(&format!(
            "#910=SHAPE_ASPECT('','{description}',#7,.T.);
#911=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#910,SHAPE_OF_PART,BODY);
#920=PROPERTY_DEFINITION('',$,#910);
#921=PROPERTY_DEFINITION_REPRESENTATION(#920,#922);
#922=REPRESENTATION('',(#930),CONTEXT);
#923=GENERAL_PROPERTY('','',$);
#924=GENERAL_PROPERTY_ASSOCIATION('',$,#923,#920);
#930=DESCRIPTIVE_REPRESENTATION_ITEM('','B');"
        ));
        assert_eq!(notes(&result), count, "{description}");
        for id in [920, 921, 922, 923, 924, 930] {
            assert_eq!(retains_record_number(result.ir(), id), count == 0, "#{id}");
        }
        if count == 1 {
            assert_eq!(text(&result, 920), "B");
            assert!(matches!(target(&result, 920), PmiTarget::Body { .. }));
        }
    }
}

#[test]
fn a_note_without_a_text_that_reads_is_charged() {
    let text = "DESCRIPTIVE_REPRESENTATION_ITEM('','A')";
    let two = format!(
        "{}#940=PROPERTY_DEFINITION_REPRESENTATION(#920,#941);
#941=REPRESENTATION('',(#930),CONTEXT);\n",
        note("#7", &[text])
    );
    for (records, why) in [
        (note("#7", &[]), "states no text"),
        (
            note("#7", &["DESCRIPTIVE_REPRESENTATION_ITEM('','')"]),
            "states no text",
        ),
        (
            note("#7", &[text, "DESCRIPTIVE_REPRESENTATION_ITEM('',$)"]),
            "item #931 states no text",
        ),
        (
            note("#7", &[text, "INTEGER_REPRESENTATION_ITEM('',3)"]),
            "is no text",
        ),
        (two, "no single property definition representation"),
        (
            "#920=PROPERTY_DEFINITION('semantic text','',#7);\n".to_owned(),
            "no single property definition representation",
        ),
    ] {
        let result = decode(&records);
        assert_eq!(notes(&result), 0, "{records}");
        let unread = losses(&result, StepLossCode::PmiNoteUnread);
        assert_eq!(unread.len(), 1, "{records}");
        assert!(unread[0].contains("#920"), "{unread:?}");
        assert!(unread[0].contains(why), "{unread:?}");
        assert!(retains_record_number(result.ir(), 920));
    }
}

#[test]
fn a_presentation_depicts_the_note_that_an_association_links() {
    let result = decode(&format!(
        "{}#950=POLYLINE('',(#951,#952));
#951=CARTESIAN_POINT('',(1.,0.,0.));
#952=CARTESIAN_POINT('',(2.,0.,0.));
#953=GEOMETRIC_CURVE_SET('note',(#950));
#954=ANNOTATION_CURVE_OCCURRENCE('Text.4',(#955),#953);
#955=PRESENTATION_STYLE_ASSIGNMENT((NULL_STYLE(.NULL.)));
#956=DRAUGHTING_CALLOUT('Text.4',(#954));
#957=DRAUGHTING_MODEL('',(#956),CONTEXT);
#958=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#920,#957,#956);",
        note("#7", &["DESCRIPTIVE_REPRESENTATION_ITEM('Text.4','A')"])
    ));
    let PmiDefinition::Presentation(presentation) = &annotation(&result, 956).definition else {
        panic!("a presentation");
    };
    assert_eq!(
        presentation.semantics,
        [annotation(&result, 920).id.clone()]
    );
    assert_eq!(annotation(&result, 956).unstated, None);
    assert!(!retains_record_number(result.ir(), 958));
}
