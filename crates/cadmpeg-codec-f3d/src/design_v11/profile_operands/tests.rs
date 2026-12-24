// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::selection::{NativeOwner, PickTarget};

use crate::design_v11::body::tests::{group, names, noted_with, picks, scope, Document, STREAM};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use crate::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
};
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;
use crate::test_support::read_emboss_construction;

/// What the selection record of the operand holds.
#[derive(Clone, Copy)]
enum Selected {
    Nothing,
    Unread,
    Text,
}

/// An Emboss whose profile operand 44 names Sketch `0_42` and holds `selected`,
/// where a text selection names the text record 900.
fn document(selected: Selected) -> (Document, SketchId) {
    let mut operand = cadmpeg_core::json!({
        "scope_reference_ordinal": 1,
        "record_index": 44,
        "byte_offset": 300,
        "class_tag": "308",
        "asset_id": "e72ed0d8-58b4-4b8e-800d-5eaeea9c0c4b",
        "asset_id_offset": 330,
        "entity_id": "0_42",
        "entity_suffix": 42,
        "entity_reference_offset": 420,
        "paired_class_tag": "259",
        "paired_byte_offset": 520
    });
    match selected {
        Selected::Nothing => {}
        Selected::Unread => operand["selection_unread"] = true.into(),
        Selected::Text => operand["text_record_index"] = 900.into(),
    }
    let operand: DesignSketchProfileOperand =
        cadmpeg_core::serde_erase::json::from_value(operand).unwrap();
    let mut scope = scope(DesignFeatureKind::Emboss);
    read_emboss_construction(&mut scope, [1, 0]);
    let DesignScopePayloadMut::Emboss(Some(construction)) = scope.payload_mut() else {
        panic!("a read emboss construction")
    };
    construction.sketch_profile = Some(operand);
    let mut document = Document::new([scope]).groups([
        group(0, 41, &[44], DesignOperandRole::PROFILE),
        group(2, 48, &[51], DesignOperandRole::ROLE_0X10),
    ]);
    document
        .records
        .design_sketch_placements
        .push(DesignSketchPlacement {
            frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
            id: format!("{STREAM}:placement#42"),
            scope_record_index: None,
            entity_id: "0_42".to_owned().try_into().unwrap(),
            visibility: None,
            class_tag: "256".to_owned().try_into().unwrap(),
            record_index: 42,
            paired_class_tag: "257".to_owned().try_into().unwrap(),
            display_name: None,
        });
    let sketch = crate::design_v11::extrude::tests::add_sketch(&mut document);
    (document, sketch)
}

/// The document of a text selection whose text record 900 belongs to `owner`.
fn text_document(owner: u32) -> (Document, SketchId) {
    let (mut document, sketch) = document(Selected::Text);
    let mut text = crate::test_support::sketch_text::neutral_text_record();
    text.id = format!("{STREAM}:sketch-text#900");
    text.record_index = 900;
    text.owner_reference = owner;
    document.records.sketch_texts.push(text);
    (document, sketch)
}

/// The one profile pick, after checking that it names the operand, and
/// whether the loss `code` with `reason` is charged.
fn stated(document: &Document, code: F3dLossCode, reason: &str) -> (PickTarget, bool) {
    let stated = document.stated();
    let FeatureOperation::Emboss(emboss) = &stated.operation else {
        panic!("expected an emboss")
    };
    assert_eq!(names(&emboss.profile), [44]);
    let [pick] = picks(&emboss.profile) else {
        panic!("expected one pick")
    };
    (pick.target.clone(), noted_with(&stated, code, reason))
}

#[test]
fn a_text_selection_picks_the_text_entity_of_its_sketch() {
    let (mut document, _) = text_document(42);
    let entity = &mut document.sketches.entities[0];
    entity.native_ref = cadmpeg_ir::native::native_record_id(format!("{STREAM}:sketch-text#900"));
    let id = entity.id.clone();
    assert_eq!(
        stated(&document, F3dLossCode::FeatureProfileRegionUnresolved, ""),
        (PickTarget::SketchEntity(id), false)
    );
}

#[test]
fn a_text_without_an_entity_leaves_a_native_pick_with_its_reason() {
    for (owner, reason) in [
        (42, "text record 900, whose stored orientation or style"),
        (43, "text record 900, which is no one read text"),
    ] {
        let (document, sketch) = text_document(owner);
        assert_eq!(
            stated(
                &document,
                F3dLossCode::FeatureProfileRegionUnresolved,
                reason
            ),
            (
                PickTarget::Native {
                    within: Some(NativeOwner::Sketch(sketch)),
                },
                true
            )
        );
    }
}

#[test]
fn an_unread_selection_record_charges_the_whole_sketch() {
    for (selected, charged) in [(Selected::Nothing, false), (Selected::Unread, true)] {
        let (document, sketch) = document(selected);
        assert_eq!(
            stated(
                &document,
                F3dLossCode::FeatureProfileWholeSketchAssumed,
                "record 44"
            ),
            (PickTarget::Sketch(sketch), charged)
        );
    }
}
