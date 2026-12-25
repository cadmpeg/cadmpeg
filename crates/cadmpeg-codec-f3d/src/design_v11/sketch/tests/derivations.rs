// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::ops::sketch::{Derivation, DerivationMode, EntityDefinition, EntityForm};
use cadmpeg_ir::design::selection::{PickTarget, Picks};

use super::super::Incidence;
use super::*;
use crate::records::sketch_geometry::SketchDerivation;

/// A derivation record of flag `projected` and kind word `kind` that made
/// the records `results`.
fn derivation(projected: bool, kind: u32, results: &[u32]) -> SketchDerivation {
    SketchDerivation {
        id: format!("{STREAM}:sketch-derivation#100"),
        record_index: 100,
        byte_offset: 100,
        version: 4,
        projected,
        kind,
        sketch_reference: 20,
        source_reference: 101,
        results: results.iter().copied().map(Some).collect(),
        resolved_source: None,
        resolved_sketch_source: None,
        sibling_candidates: Vec::new(),
        sibling_occurrence_records: Vec::new(),
        assumed_source: None,
    }
}

/// The model's sketch with the line, the circle, and the point `p0` stored
/// as the curve records 10 and 11 and the point record 1, restated with the
/// derivations `derivations`.
fn derived(derivations: &[SketchDerivation]) -> (super::super::Sketches, Vec<LossNote>) {
    let mut model = model();
    for (entity, record) in model
        .entities
        .iter_mut()
        .zip(["point#1", "point#2", "curve#10", "curve#11"])
    {
        *entity = recorded(entity.clone(), record);
    }
    let records = [("point", 1), ("point", 2), ("curve", 10), ("curve", 11)]
        .map(|(kind, index)| (format!("{STREAM}:sketch-{kind}#{index}"), index));
    let mut incidence = Incidence::default();
    let mut losses = Vec::new();
    incidence.derive(
        derivations,
        records.iter().map(|(id, index)| (id.as_str(), *index)),
        &mut losses,
    );
    let (out, restated_losses) = restated(&model, &incidence);
    losses.extend(restated_losses);
    (out, losses)
}

fn derivation_of<'a>(out: &'a super::super::Sketches, key: &str) -> Option<&'a Derivation> {
    let entity = out
        .entities
        .iter()
        .find(|candidate| candidate.id.as_str() == entity(key))
        .unwrap();
    match &entity.definition {
        EntityDefinition::Defined { form, solved } => {
            assert!(solved.is_some(), "a derived entity keeps its solved curve");
            match &**form {
                EntityForm::Derived(derivation) => Some(derivation),
                _ => None,
            }
        }
        EntityDefinition::Free(_) => None,
    }
}

#[test]
fn the_results_of_a_projection_are_numbered_pieces_of_one_native_source() {
    let (out, losses) = derived(&[derivation(true, 1, &[11, 10])]);
    let circle = derivation_of(&out, "circle").expect("the circle is derived");
    let line = derivation_of(&out, "line").expect("the line is derived");
    assert_eq!(circle.mode, DerivationMode::Project);
    assert_eq!((circle.piece, line.piece), (Some(0), Some(1)));
    assert_eq!(circle.source, line.source);
    assert_eq!(circle.link, None);
    assert_eq!(circle.source.at, Anchor::Input);
    let Picks::Named(picks) = &circle.source.picks else {
        panic!("a named source: {:?}", circle.source);
    };
    let [pick] = picks.as_slice() else {
        panic!("one pick: {picks:?}");
    };
    assert_eq!(pick.target, PickTarget::Native { within: None });
    assert_eq!(
        pick.native.as_ref().map(|name| &name.value),
        Some(&NativeNameValue::Integers(vec![101]))
    );
    assert!(derivation_of(&out, "p0").is_none());
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchDerivationSourceNative,
        &format!("2 derived entities of sketch {SKETCH}")
    ));
    assert!(!losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::DesignSketchDerivationModeNative.kind()));
}

#[test]
fn the_flag_and_kind_word_state_the_mode_of_a_single_result() {
    for (projected, kind, mode) in [
        (false, 1, DerivationMode::Include),
        (false, 2, DerivationMode::Include),
        (true, 3, DerivationMode::Project),
        (true, 2, DerivationMode::Intersect),
    ] {
        let (out, losses) = derived(&[derivation(projected, kind, &[1])]);
        let point = derivation_of(&out, "p0").expect("the point is derived");
        assert_eq!(point.mode, mode, "flag {projected} kind {kind}");
        assert_eq!(point.piece, None);
        assert!(!losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::DesignSketchDerivationModeNative.kind()));
    }
}

#[test]
fn a_whole_body_projection_states_its_native_kind() {
    let (out, losses) = derived(&[derivation(true, 4, &[10])]);
    let line = derivation_of(&out, "line").expect("the line is derived");
    assert_eq!(
        line.mode,
        DerivationMode::Native(cadmpeg_core::nonblank_literal!("f3d:project_body"))
    );
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchDerivationModeNative,
        &entity("line")
    ));
}

#[test]
fn a_result_that_names_no_decoded_record_is_charged_and_the_others_derive() {
    let (out, losses) = derived(&[derivation(true, 3, &[10, 12])]);
    assert_eq!(
        derivation_of(&out, "line").map(|line| line.piece),
        Some(Some(0))
    );
    assert!(derivation_of(&out, "circle").is_none());
    assert!(names(
        &losses,
        F3dLossCode::SketchDerivationUndecoded,
        "first record 100 result 12"
    ));
}

#[test]
fn an_entry_that_names_no_result_takes_no_piece() {
    let mut record = derivation(true, 1, &[11]);
    record.results = vec![None, Some(11), None, Some(10)];
    let (out, losses) = derived(&[record]);
    let circle = derivation_of(&out, "circle").expect("the circle is derived");
    let line = derivation_of(&out, "line").expect("the line is derived");
    assert_eq!((circle.piece, line.piece), (Some(0), Some(1)));
    assert!(!losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::SketchDerivationUndecoded.kind()));
}

#[test]
fn a_resolved_source_names_its_member_record_instead_of_the_group_record() {
    let mut record = derivation(true, 1, &[10]);
    record.resolved_source = Some(
        crate::records::sketch_geometry::SketchDerivationResolvedSource {
            member_record_index: 104,
            state_id: 15,
            brep_source: Some("f3d:brep/body.smbh".to_owned()),
            entity_kind: crate::records::sketch_geometry::SketchDerivationEntityKind::Face,
            slot: 6514,
            history_assumed: false,
            every_name: false,
        },
    );
    let (out, _losses) = derived(&[record]);
    let line = derivation_of(&out, "line").expect("the line is derived");
    let Picks::Named(picks) = &line.source.picks else {
        panic!("expected named source");
    };
    assert_eq!(
        picks.as_slice()[0].native.as_ref().map(|name| &name.value),
        Some(&NativeNameValue::Integers(vec![104]))
    );
}

#[test]
fn sibling_candidates_name_their_member_record_instead_of_the_group_record() {
    let mut record = derivation(true, 1, &[10]);
    record.sibling_candidates = vec![
        crate::records::sketch_geometry::SketchDerivationResolvedSource {
            member_record_index: 104,
            state_id: 3,
            brep_source: Some("f3d:brep/live.smbh".to_owned()),
            entity_kind: crate::records::sketch_geometry::SketchDerivationEntityKind::Face,
            slot: 448,
            history_assumed: false,
            every_name: false,
        },
        crate::records::sketch_geometry::SketchDerivationResolvedSource {
            member_record_index: 104,
            state_id: 110,
            brep_source: Some("f3d:brep/dead.smbh".to_owned()),
            entity_kind: crate::records::sketch_geometry::SketchDerivationEntityKind::Face,
            slot: 1062,
            history_assumed: false,
            every_name: false,
        },
    ];
    let (out, _losses) = derived(&[record]);
    let line = derivation_of(&out, "line").expect("the line is derived");
    let Picks::Named(picks) = &line.source.picks else {
        panic!("expected named source");
    };
    assert_eq!(
        picks.as_slice()[0].native.as_ref().map(|name| &name.value),
        Some(&NativeNameValue::Integers(vec![104]))
    );
}

#[test]
fn restate_derivation_sources_withdraws_or_updates_losses_from_resolution_state() {
    let (out, mut losses) = derived(&[derivation(true, 1, &[11, 10])]);
    let mut design = cadmpeg_ir::document::Design {
        sketch_entities: out.entities.clone(),
        ..Default::default()
    };

    // Still unresolved: loss remains unchanged.
    super::super::restate_derivation_sources(&design, &mut losses);
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchDerivationSourceNative,
        &format!("2 derived entities of sketch {SKETCH}")
    ));

    // Resolve one of two derived entities: loss updates to 1 remaining.
    let face = cadmpeg_ir::design::refs::EntityRef::Face(
        cadmpeg_ir::ids::FaceId::mint("f3d:brep:entity#6514").unwrap(),
    );
    let mut resolved_count = 0;
    for candidate in &mut design.sketch_entities {
        if candidate.id.as_str() == entity("line") {
            if let EntityDefinition::Defined { form, .. } = &mut candidate.definition {
                if let EntityForm::Derived(dv) = form.as_mut() {
                    if let Picks::Named(members) = &mut dv.source.picks {
                        let mut picks = members.as_slice().to_vec();
                        picks[0].resolved = Some(vec![face.clone()]);
                        *members = cadmpeg_ir::design::selection::Members::new(picks).unwrap();
                        resolved_count += 1;
                    }
                }
            }
        }
    }
    assert_eq!(resolved_count, 1);
    super::super::restate_derivation_sources(&design, &mut losses);
    assert!(names(
        &losses,
        F3dLossCode::DesignSketchDerivationSourceNative,
        &format!("1 derived entities of sketch {SKETCH}")
    ));

    // Resolve the second derived entity: loss is withdrawn completely.
    for candidate in &mut design.sketch_entities {
        if candidate.id.as_str() == entity("circle") {
            if let EntityDefinition::Defined { form, .. } = &mut candidate.definition {
                if let EntityForm::Derived(dv) = form.as_mut() {
                    if let Picks::Named(members) = &mut dv.source.picks {
                        let mut picks = members.as_slice().to_vec();
                        picks[0].resolved = Some(vec![face.clone()]);
                        *members = cadmpeg_ir::design::selection::Members::new(picks).unwrap();
                    }
                }
            }
        }
    }
    super::super::restate_derivation_sources(&design, &mut losses);
    assert!(!losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::DesignSketchDerivationSourceNative.kind()));
}

#[test]
fn a_second_derivation_of_one_entity_with_other_content_is_charged() {
    let mut second = derivation(false, 0, &[10]);
    second.id = format!("{STREAM}:sketch-derivation#200");
    second.record_index = 200;
    let (out, losses) = derived(&[derivation(true, 1, &[10]), second.clone()]);
    let line = derivation_of(&out, "line").expect("the line is derived");
    assert_eq!(line.mode, DerivationMode::Project);
    assert!(names(
        &losses,
        F3dLossCode::SketchDerivationConflict,
        "first record 200"
    ));

    let (_, losses) = derived(&[second.clone(), second]);
    assert!(!losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::SketchDerivationConflict.kind()));
}
