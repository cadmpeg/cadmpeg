// SPDX-License-Identifier: Apache-2.0
//! The face-extend option of an extrusion that ends at a face.

use cadmpeg_ir::design::selection::{Propagation, RuleTerm, SelectionRule};

use super::*;

const ONE_SIDED: DesignExtrudeExtent = DesignExtrudeExtent::OneSidedToFace;

/// An extrusion of `form` with the face-extend option `word`, whose end group
/// selects the face operand 121.
fn to_face(form: DesignExtrudeExtent, word: u32) -> Document {
    with_word(over_face(to(form), UP, false), word).groups([end(1, 120, 121)])
}

fn with_word(mut document: Document, word: u32) -> Document {
    let extrude = document.records.design_parameter_scopes[0]
        .extrude_mut()
        .unwrap();
    let Some(common) = extrude
        .extrude_prologue
        .as_mut()
        .and_then(crate::test_support::extrusion::shifted_mut)
    else {
        panic!("the prologue is reference aware")
    };
    common.direction_face_extend_values[1] = word;
    document
}

/// The target of the end, its `extend`, the kept option and the messages of
/// the assumption.
fn read(
    document: &Document,
) -> (
    SetSelection,
    Option<Dimension<bool>>,
    Option<NativeOption>,
    Vec<String>,
) {
    let stated = document.stated();
    let Limit::ToGeometry { target, extend, .. } = limits(&stated).1 else {
        panic!("expected a target")
    };
    let messages = stated
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureExtrudeFaceExtendAssumed.kind())
        .map(|loss| loss.message.clone())
        .collect();
    let option = extrude(&stated)
        .native_options
        .get(&cadmpeg_ir::codec_name!("f3d:extent_word"))
        .cloned();
    (target.clone(), extend.clone(), option, messages)
}

/// `document` states no choice, and keeps `word` as an option.
#[track_caller]
fn keeps(document: &Document, word: i64) {
    let (target, extend, option, messages) = read(document);
    let chained = matches!(&target.picks, Picks::Rule { terms, .. }
        if terms.iter().any(|term| term.propagation.is_some()));
    assert!(!chained);
    assert_eq!(extend, None);
    assert_eq!(
        option,
        Some(NativeOption::Integer(Dimension::Literal(word)))
    );
    assert!(messages.is_empty(), "{messages:?}");
}

#[test]
fn option_one_extends_the_selected_face() {
    let (target, extend, option, messages) = read(&to_face(ONE_SIDED, 1));
    assert_eq!(names(&target), vec![121]);
    assert_eq!(extend, Some(Dimension::Literal(true)));
    assert_eq!(option, None);
    let [message] = messages.as_slice() else {
        panic!("expected one message: {messages:?}")
    };
    assert!(message.contains("option 1") && message.contains("alone"));
}

#[test]
fn option_two_takes_the_faces_that_adjoin_the_selected_face() {
    let (target, extend, option, messages) = read(&to_face(ONE_SIDED, 2));
    let Picks::Rule {
        terms,
        excluded,
        resolved: None,
    } = &target.picks
    else {
        panic!("expected a rule without a stored result")
    };
    let [RuleTerm {
        rule: SelectionRule::Explicit,
        seeds,
        propagation:
            Some(Propagation::Connected {
                continuity: None,
                angle: None,
                gap: None,
            }),
    }] = terms.as_slice()
    else {
        panic!("expected one connected term")
    };
    assert!(excluded.is_empty());
    let (selected, ..) = read(&to_face(ONE_SIDED, 1));
    assert_eq!(seeds.as_slice(), picks(&selected));
    assert_eq!((extend, option), (None, None));
    let [message] = messages.as_slice() else {
        panic!("expected one message: {messages:?}")
    };
    assert!(message.contains("option 2") && message.contains("adjoin"));
}

#[test]
fn the_read_choice_is_marked_as_inferred() {
    for (word, field) in [
        (1, "value.span.end.value.extend"),
        (2, "value.span.end.value.target.picks"),
        (0, ""),
    ] {
        let marked = to_face(ONE_SIDED, word)
            .stated()
            .marks
            .into_iter()
            .filter(|mark| mark.exactness == Exactness::Inferred)
            .map(|mark| mark.field)
            .collect::<Vec<_>>();
        assert_eq!(
            marked.iter().any(|mark| mark == field),
            word != 0,
            "{marked:?}"
        );
    }
}

#[test]
fn the_offset_of_the_target_stays_beside_the_option() {
    for word in [1, 2] {
        let stated = length(to_face(ONE_SIDED, word), "Side1Offset", 3.0).stated();
        let Limit::ToGeometry { offset, .. } = limits(&stated).1 else {
            panic!("expected a target")
        };
        assert_eq!(offset, &Some(LimitOffset::Distance(parameter(0))));
        assert!(stated.noted(F3dLossCode::FeatureExtrudeFaceExtendAssumed));
    }
}

#[test]
fn another_option_is_kept() {
    for word in [0, 3] {
        keeps(&to_face(ONE_SIDED, word), i64::from(word));
    }
}

#[test]
fn the_option_of_an_extrusion_with_two_sides_is_kept() {
    for form in [
        DesignExtrudeExtent::TwoSidedTargetToDistanceOptionZero,
        DesignExtrudeExtent::TwoSidedToFaces,
    ] {
        for word in [1, 2] {
            let mut document = with_word(over_face(to(form), UP, false), word);
            document
                .records
                .design_face_operands
                .push(face_operand(131, 7));
            let groups = if form == DesignExtrudeExtent::TwoSidedToFaces {
                vec![end(1, 120, 121), end(2, 130, 131)]
            } else {
                vec![end(1, 120, 121)]
            };
            keeps(
                &length(document.groups(groups), "AgainstDistance", 2.0),
                i64::from(word),
            );
        }
    }
}

#[test]
fn the_option_of_a_target_that_is_no_face_is_kept() {
    for word in [1, 2] {
        let mut document = to_face(ONE_SIDED, word);
        document.records.design_face_operands.clear();
        keeps(&document, i64::from(word));
    }
}

#[test]
fn the_option_of_a_target_group_with_two_faces_is_kept() {
    for word in [1, 2] {
        let mut document = with_word(over_face(to(ONE_SIDED), UP, false), word);
        document
            .records
            .design_face_operands
            .push(face_operand(122, 7));
        let mut both = group(1, 120, &[121, 122], DesignOperandRole::FACES);
        both.operand_role = end(1, 120, 121).operand_role;
        keeps(&document.groups([both]), i64::from(word));
    }
}

#[test]
fn the_option_of_a_target_group_that_selects_a_face_set_is_kept() {
    for word in [1, 2] {
        let mut target = end(1, 120, 121);
        target.selected = Some(DesignGroupSelection {
            entity: DesignGroupEntity::Face,
            state_id: 4,
            member_slots: vec![None],
            slots: vec![7],
            inferred: false,
            member_evidence: Vec::new(),
        });
        let document = with_word(over_face(to(ONE_SIDED), UP, false), word);
        keeps(&document.groups([target]), i64::from(word));
    }
}
