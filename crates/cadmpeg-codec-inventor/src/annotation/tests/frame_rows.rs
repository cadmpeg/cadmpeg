// SPDX-License-Identifier: Apache-2.0
//! Frames of several rows, common datums, and all-over tolerances.

use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::pmi::modifiers::DatumModifier;
use cadmpeg_ir::pmi::{GeometricToleranceKind, PmiAnnotation, PmiDefinition, PmiTarget};

use super::super::records::{EDGE_ITEM, FRAME_OWNER, FRAME_ROW, PARAMETER, SIZE_RELATION};
use super::super::Outcome;
use super::frames_and_leaders::extended_frame_row;
use super::{
    body_names, close, feature_fixture, feature_labels, feature_selections, frame_fixture,
    frame_owner_record, has_note, pmi, qref, refused, relation, run, run_on, FeatureRecord,
    Fixture, InventorLossCode, Label, Selections, ATTACHMENT_AT, COLLECTION_AT, DATUM_FEATURE_AT,
    FEATURE_AT, FRAME_OWNER_AT, INTENT_AT, ITEM_AT, RELATION_AT, ROW_AT, SECOND_DATUM_FEATURE_AT,
    ZERO_AT,
};

const SECOND_ROW_AT: u32 = 80;
const SECOND_MAGNITUDE_AT: u32 = 81;
const BODY: &str = "inventor:brep:body#1";
const SECOND_BODY: &str = "inventor:brep:body#2";
const SURFACE_PROFILE: u32 = 5;
const FLATNESS: u32 = 2;
const ALL_OVER: [u32; 3] = [0, 0, 32];

fn tolerances(annotations: &[PmiAnnotation]) -> Vec<(&str, GeometricToleranceKind, Option<&str>)> {
    annotations
        .iter()
        .filter_map(|annotation| match &annotation.definition {
            PmiDefinition::GeometricTolerance {
                tolerance,
                datum_system,
                ..
            } => Some((
                annotation.id.as_str(),
                tolerance.clone(),
                datum_system.as_ref().map(cadmpeg_ir::ids::PmiId::as_str),
            )),
            _ => None,
        })
        .collect()
}

fn two_row_fixture() -> Fixture {
    let mut fixture = frame_fixture(9, 0);
    let mut second = extended_frame_row(
        7,
        [0; 3],
        [ZERO_AT; 2],
        [qref(DATUM_FEATURE_AT), 0, 0],
        [0; 3],
        [0; 24],
    );
    second[10..14].copy_from_slice(&qref(SECOND_MAGNITUDE_AT).to_le_bytes());
    fixture
        .put(SECOND_ROW_AT, FRAME_ROW, second)
        .put(SECOND_MAGNITUDE_AT, PARAMETER, Vec::new())
        .put(
            FRAME_OWNER_AT,
            FRAME_OWNER,
            frame_owner_record(None, &[ROW_AT, SECOND_ROW_AT]),
        );
    fixture.parameters.insert(SECOND_MAGNITUDE_AT, 0.01);
    fixture
}

#[test]
fn each_row_of_a_frame_is_one_tolerance_with_its_own_datums() {
    let (annotations, outcome) = run(&two_row_fixture(), FRAME_OWNER_AT);
    let first = pmi(FRAME_OWNER_AT);
    let second = format!("{first}-{SECOND_ROW_AT}");
    assert_eq!(
        tolerances(&annotations),
        [
            (
                first.as_str(),
                GeometricToleranceKind::Position,
                Some(format!("{first}-datums").as_str())
            ),
            (
                second.as_str(),
                GeometricToleranceKind::Perpendicularity,
                Some(format!("{second}-datums").as_str())
            ),
        ]
    );
    let magnitudes: Vec<_> = annotations
        .iter()
        .filter_map(|annotation| match &annotation.definition {
            PmiDefinition::GeometricTolerance { magnitude, .. } => {
                Some(magnitude.as_ref()?.get().value.get())
            }
            _ => None,
        })
        .collect();
    assert!(close(magnitudes[0], 0.75) && close(magnitudes[1], 0.1));
    assert_eq!(outcome.frames, 2);
}

#[test]
fn the_rows_of_a_frame_share_one_unresolved_selection_item() {
    let mut fixture = two_row_fixture();
    fixture
        .put(INTENT_AT, super::INTENT, Vec::new())
        .put(ITEM_AT, EDGE_ITEM, Vec::new())
        .put(RELATION_AT, SIZE_RELATION, relation(INTENT_AT, &[ITEM_AT]))
        .put(
            FRAME_OWNER_AT,
            FRAME_OWNER,
            frame_owner_record(Some(INTENT_AT), &[ROW_AT, SECOND_ROW_AT]),
        );
    let (annotations, outcome) = run(&fixture, FRAME_OWNER_AT);
    assert_eq!(tolerances(&annotations).len(), 2);
    assert_eq!(outcome.unresolved_targets, 1);
}

#[test]
fn a_native_row_leaves_the_other_row_of_its_frame() {
    let mut fixture = two_row_fixture();
    fixture.put(
        ROW_AT,
        FRAME_ROW,
        extended_frame_row(9, [7, 0, 0], [ZERO_AT; 2], [0; 3], [0; 3], [0; 24]),
    );
    let (annotations, outcome) = run(&fixture, FRAME_OWNER_AT);
    let kinds: Vec<_> = tolerances(&annotations)
        .into_iter()
        .map(|(_, kind, _)| kind)
        .collect();
    assert_eq!(kinds, [GeometricToleranceKind::Perpendicularity]);
    assert_eq!((outcome.frames, outcome.frames_native), (1, 1));
}

#[test]
fn a_frame_owner_without_distinct_frame_rows_is_malformed() {
    let owner = pmi(FRAME_OWNER_AT);
    let mut trailing = frame_owner_record(None, &[ROW_AT]);
    trailing.push(0);
    for record in [
        frame_owner_record(None, &[]),
        frame_owner_record(None, &[ROW_AT, ROW_AT]),
        frame_owner_record(None, &[ROW_AT, ZERO_AT]),
        trailing,
    ] {
        let mut fixture = frame_fixture(9, 0);
        fixture.put(FRAME_OWNER_AT, FRAME_OWNER, record);
        let (annotations, outcome) = run(&fixture, FRAME_OWNER_AT);
        assert!(tolerances(&annotations).is_empty());
        assert_eq!(refused(&outcome), [(FRAME_OWNER_AT, Some(owner.as_str()))]);
    }
}

fn common_datum_row(second: [u32; 3], second_materials: [u32; 3]) -> Vec<u8> {
    let mut tail = [0; 24];
    for (slot, word) in tail
        .chunks_exact_mut(4)
        .zip(second.into_iter().chain(second_materials))
    {
        slot.copy_from_slice(&word.to_le_bytes());
    }
    extended_frame_row(
        9,
        [0; 3],
        [ZERO_AT; 2],
        [qref(DATUM_FEATURE_AT), 0, 0],
        [16, 0, 0],
        tail,
    )
}

fn run_row(row: Vec<u8>) -> (Vec<PmiAnnotation>, Outcome) {
    let mut fixture = frame_fixture(9, 0);
    fixture.put(ROW_AT, FRAME_ROW, row);
    run(&fixture, FRAME_OWNER_AT)
}

#[test]
fn both_datums_of_a_common_datum_have_the_precedence_of_their_compartment() {
    let (annotations, outcome) = run_row(common_datum_row(
        [qref(SECOND_DATUM_FEATURE_AT), 0, 0],
        [15, 0, 0],
    ));
    assert_eq!(outcome.frames_native, 0);
    let references = annotations
        .iter()
        .find_map(|annotation| match &annotation.definition {
            PmiDefinition::DatumSystem { references } => Some(references),
            _ => None,
        })
        .expect("datum system");
    let read: Vec<_> = references
        .iter()
        .map(|reference| (reference.precedence.get(), reference.modifiers.clone()))
        .collect();
    assert_eq!(
        read,
        [
            (1, vec![DatumModifier::MaximumMaterialRequirement]),
            (1, vec![DatumModifier::LeastMaterialRequirement]),
        ]
    );
    assert_ne!(references[0].datum, references[1].datum);
}

#[test]
fn a_second_datum_without_a_first_or_with_an_unknown_condition_stays_native() {
    for row in [
        common_datum_row([0, qref(SECOND_DATUM_FEATURE_AT), 0], [0; 3]),
        common_datum_row([0; 3], [16, 0, 0]),
        common_datum_row([qref(SECOND_DATUM_FEATURE_AT), 0, 0], [9, 0, 0]),
    ] {
        let (annotations, outcome) = run_row(row);
        assert!(tolerances(&annotations).is_empty());
        assert_eq!(outcome.frames_native, 1);
        assert!(has_note(&outcome, InventorLossCode::PmiFrameNative));
    }
}

fn all_over_row(characteristic: u32) -> Vec<u8> {
    extended_frame_row(
        characteristic,
        ALL_OVER,
        [ZERO_AT; 2],
        [qref(DATUM_FEATURE_AT), 0, 0],
        [0; 3],
        [0; 24],
    )
}

fn run_all_over(
    fixture: &Fixture,
    labels: &[Label],
    selections: &Selections,
    bodies: &[&str],
) -> (Vec<PmiAnnotation>, Outcome) {
    let bodies: Vec<_> = bodies
        .iter()
        .map(|body| BodyId::mint(*body).expect("body id"))
        .collect();
    let mut names = body_names();
    names.bodies = bodies.iter().collect();
    run_on(fixture, labels, selections, &names)
}

#[test]
fn an_all_over_profile_targets_every_body() {
    let mut fixture = frame_fixture(9, 0);
    fixture.put(ROW_AT, FRAME_ROW, all_over_row(SURFACE_PROFILE));
    let run = |bodies: &[&str]| {
        let (annotations, outcome) = run_all_over(
            &fixture,
            &feature_labels(&[]),
            &Selections::default(),
            bodies,
        );
        let targets: Vec<_> = annotations
            .into_iter()
            .find(|annotation| annotation.id.as_str() == pmi(FRAME_OWNER_AT))
            .expect("all-over tolerance")
            .targets
            .into_iter()
            .map(|target| target.entity)
            .collect();
        (targets, outcome)
    };
    let body = |id| PmiTarget::Body {
        body: BodyId::mint(id).expect("body id"),
    };
    let (targets, outcome) = run(&[BODY, SECOND_BODY]);
    assert_eq!(targets, [body(BODY), body(SECOND_BODY)]);
    assert!(!has_note(&outcome, InventorLossCode::PmiTargetUnresolved));
    let (targets, outcome) = run(&[]);
    assert!(targets.is_empty());
    assert!(has_note(&outcome, InventorLossCode::PmiTargetUnresolved));
}

#[test]
fn an_all_over_row_that_also_selects_faces_stays_native() {
    let mut with_intent = frame_fixture(9, 0);
    with_intent
        .put(ROW_AT, FRAME_ROW, all_over_row(SURFACE_PROFILE))
        .put(INTENT_AT, super::INTENT, Vec::new())
        .put(
            FRAME_OWNER_AT,
            FRAME_OWNER,
            frame_owner_record(Some(INTENT_AT), &[ROW_AT]),
        );
    let mut flatness = frame_fixture(9, 0);
    flatness.put(ROW_AT, FRAME_ROW, all_over_row(FLATNESS));
    let mut in_feature =
        feature_fixture(&FeatureRecord::new(&[ATTACHMENT_AT], Some(COLLECTION_AT)));
    in_feature.put(ROW_AT, FRAME_ROW, all_over_row(SURFACE_PROFILE));
    for (fixture, features) in [
        (with_intent, &[][..]),
        (flatness, &[][..]),
        (in_feature, &[FEATURE_AT][..]),
    ] {
        let (annotations, outcome) = run_all_over(
            &fixture,
            &feature_labels(features),
            &feature_selections(),
            &[BODY],
        );
        assert!(tolerances(&annotations).is_empty());
        assert_eq!((outcome.frames, outcome.frames_native), (0, 1));
    }
}
