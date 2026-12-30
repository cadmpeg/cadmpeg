// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::Cursor;
use std::rc::Rc;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{EvaluationId, FeatureId};
use cadmpeg_ir::design::names::{
    Generator, InstanceIndex, NameEntry, NameKind, NameTable, NativeName, NativeNameValue, TopoName,
};
use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, SetSelection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::{Codec, DecodeOptions};
use cadmpeg_test_support::ids::mint;

use super::{settle, Depended, Names};
use crate::loss::SldprtLossCode;
use crate::test_support::history::sldprt_with_keyword_classes;
use crate::SldprtCodec;

fn made(feature: &FeatureId, generator: Option<TopoName>) -> TopoName {
    TopoName::Generated {
        kind: NameKind::Face,
        feature: feature.clone(),
        role: None,
        generator: generator.map(|name| Generator::Entity(Box::new(name))),
        index: None,
    }
}

fn entry(name: Option<TopoName>) -> NameEntry {
    NameEntry {
        name,
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("sldprt"),
            value: NativeNameValue::Integers(vec![1, 2, 3]),
        }),
        ..NameEntry::new()
    }
}

fn blend(feature: &FeatureId) -> TopoName {
    TopoName::Blend {
        feature: feature.clone(),
        between: Vec::new(),
        index: Some(1),
    }
}

/// Every form of name that mentions `outside`, alone or in a name of `inside`.
fn mentions(inside: &FeatureId, outside: &FeatureId) -> Vec<TopoName> {
    let nested = || Box::new(made(outside, None));
    vec![
        made(outside, None),
        blend(outside),
        made(inside, Some(made(outside, None))),
        made(inside, Some(made(inside, Some(blend(outside))))),
        TopoName::Modified {
            feature: inside.clone(),
            from: nested(),
        },
        TopoName::Split {
            feature: Some(inside.clone()),
            from: nested(),
            piece: Some(1),
            side: None,
        },
        TopoName::Instance {
            feature: inside.clone(),
            instance: InstanceIndex(vec![1]),
            of: nested(),
        },
        TopoName::Merged {
            feature: None,
            from: BTreeSet::from([made(inside, None), made(outside, None)]),
        },
    ]
}

/// A part whose tree holds a wall, a sheet-metal row, a second wall and a flat
/// pattern.
fn sheet_part() -> CadIr {
    let source = sldprt_with_keyword_classes(
        br#"<Keywords><Extrusion Name="Wall" Type="BossExtrude" id="31"/><Feature Name="Row" Type="Sheet-Metal" id="32"/><Extrusion Name="Later" Type="BossExtrude" id="33"/><Feature Name="Flat" Type="FlatPattern" id="34"/></Keywords>"#,
        &[
            ("moExtrusion_c", "Wall", 31),
            ("moSheetMetal_c", "Row", 32),
            ("moExtrusion_c", "Later", 33),
            ("moFlatPattern_c", "Flat", 34),
        ],
    );
    let decoded = SldprtCodec.decode(&mut Cursor::new(source), &DecodeOptions::default());
    decoded.unwrap().ir().clone()
}

fn feature(ir: &CadIr, name: &str) -> FeatureId {
    let mut named = ir.design.features.iter();
    named
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("a feature {name}"))
        .id
        .clone()
}

fn face(ir: &CadIr) -> EntityRef {
    EntityRef::Face(ir.geometry.faces[0].id.clone())
}

fn settled(ir: &mut CadIr) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    settle(&ctx, &mut ir.design).unwrap()
}

/// The findings of the rule on the features that a name mentions.
fn names_out_of_order(ir: &CadIr) -> usize {
    let report = cadmpeg_check::validate::validate_neutral(ir).unwrap();
    let rule = "design.name-mentions-feature-named-state-does";
    let findings = report.findings.iter();
    findings
        .filter(|finding| finding.rule.as_str() == rule)
        .count()
}

fn state_after(
    ir: &CadIr,
    key: &str,
    after: &FeatureId,
    base: StateBase,
    names: BTreeMap<EntityRef, Option<NameEntry>>,
) -> Evaluation {
    Evaluation {
        content: Some(StateContent {
            base,
            delta: StateDelta {
                names,
                ..StateDelta::default()
            },
        }),
        ..Evaluation::new(
            mint::<EvaluationId>(&format!("sldprt:model:evaluation#{key}")),
            ir.design.scopes[0].definition.clone(),
            Evaluated::State(Position::After(Member::Feature(after.clone()))),
            EvaluationStatus::Current,
        )
    }
}

fn state_names(ir: &CadIr, index: usize) -> &BTreeMap<EntityRef, Option<NameEntry>> {
    &ir.design.evaluations[index]
        .content
        .as_ref()
        .unwrap()
        .delta
        .names
}

#[test]
fn a_state_before_the_sheet_metal_row_keeps_native_names_that_the_current_model_states() {
    let part = sheet_part();
    let (wall, row) = (feature(&part, "Wall"), feature(&part, "Row"));
    let face = face(&part);
    for name in mentions(&wall, &row) {
        for restated in [false, true] {
            let mut ir = part.clone();
            let named = entry(Some(name.clone()));
            ir.design.names = NameTable::from(BTreeMap::from([(face.clone(), named.clone())]));
            let current = StateBase::Current(ir.design.scopes[0].current[0].at.clone());
            let delta = if restated {
                BTreeMap::from([(face.clone(), Some(named.clone()))])
            } else {
                BTreeMap::new()
            };
            let state = state_after(&ir, "wall", &wall, current, delta);
            ir.design.evaluations.push(state);

            assert_eq!(names_out_of_order(&ir), usize::from(restated), "{name:?}");

            let losses = settled(&mut ir);

            assert_eq!(ir.design.names.entries()[&face], named, "{name:?}");
            assert_eq!(
                *state_names(&ir, 0),
                BTreeMap::from([(face.clone(), Some(entry(None)))]),
                "{name:?}"
            );
            assert_eq!(losses.len(), 1, "{losses:#?}");
            assert_eq!(losses[0].code, SldprtLossCode::DesignStateNameNative.kind());
            assert_eq!(names_out_of_order(&ir), 0);
        }
    }
}

#[test]
fn the_current_model_states_no_name_that_mentions_the_flat_pattern() {
    let part = sheet_part();
    let (wall, flat) = (feature(&part, "Wall"), feature(&part, "Flat"));
    let face = face(&part);
    for name in mentions(&wall, &flat) {
        let mut ir = part.clone();
        ir.design.names =
            NameTable::from(BTreeMap::from([(face.clone(), entry(Some(name.clone())))]));

        assert_eq!(names_out_of_order(&ir), 1, "{name:?}");

        let losses = settled(&mut ir);

        assert_eq!(ir.design.names.entries()[&face], entry(None), "{name:?}");
        assert_eq!(losses.len(), 1, "{losses:#?}");
        assert_eq!(names_out_of_order(&ir), 0);
    }
}

#[test]
fn names_of_features_that_their_states_hold_do_not_change() {
    let mut ir = sheet_part();
    let (wall, row) = (feature(&ir, "Wall"), feature(&ir, "Row"));
    let face = face(&ir);
    let named = entry(Some(made(&row, Some(made(&wall, None)))));
    ir.design.names = NameTable::from(BTreeMap::from([(face.clone(), named)]));
    let current = StateBase::Current(ir.design.scopes[0].current[0].at.clone());
    let own = BTreeMap::from([(face, Some(entry(Some(made(&wall, None)))))]);
    let row_state = state_after(&ir, "row", &row, current, BTreeMap::new());
    let base = StateBase::Evaluation(row_state.id.clone());
    let wall_state = state_after(&ir, "wall", &wall, base, own);
    ir.design.evaluations.extend([row_state, wall_state]);
    let before = ir.design.clone();

    assert_eq!(settled(&mut ir), Vec::new());

    assert_eq!(ir.design, before);
    assert_eq!(names_out_of_order(&ir), 0);
}

#[test]
fn the_flat_state_states_the_names_of_the_folded_features_that_its_fixed_face_reads() {
    let part = sheet_part();
    let (wall, flat) = (feature(&part, "Wall"), feature(&part, "Flat"));
    let face = face(&part);
    let folded = part
        .design
        .containers
        .iter()
        .find(|container| {
            container
                .members()
                .contains(&&Member::Feature(wall.clone()))
        })
        .unwrap()
        .id()
        .clone();
    let named = entry(Some(made(&wall, None)));
    for fixed in [false, true] {
        let mut ir = part.clone();
        if fixed {
            let mut features = ir.design.features.iter_mut();
            let feature = features.find(|feature| feature.id == flat).unwrap();
            let FeatureOperation::SheetMetal(sheet) = &mut feature.definition.operation else {
                panic!("a flat pattern");
            };
            let pick = Picked::new(PickTarget::Entity(made(&wall, None)));
            sheet.kind = SheetMetalKind::FlatPattern {
                fixed: Some(SetSelection {
                    at: Anchor::Pinned(Position::After(Member::Container(folded.clone()))),
                    picks: Picks::Named(Members::new(vec![pick]).unwrap()),
                    native: None,
                }),
            };
        }
        let delta = BTreeMap::from([(face.clone(), Some(named.clone()))]);
        let state = state_after(&ir, "flat", &flat, StateBase::Empty, delta.clone());
        ir.design.evaluations.push(state);

        let losses = settled(&mut ir);

        let native = BTreeMap::from([(face.clone(), Some(entry(None)))]);
        let expected = if fixed { delta } else { native };
        assert_eq!(*state_names(&ir, 0), expected);
        assert_eq!(losses.is_empty(), fixed, "{losses:#?}");
        assert_eq!(names_out_of_order(&ir), 0);
    }
}

#[test]
fn an_inherited_name_is_withheld_and_stated_again_as_the_states_admit_it() {
    let producer = mint::<FeatureId>("sldprt:model:feature#producer");
    let entity = EntityRef::Face(mint::<FaceId>("sldprt:brep:face#f"));
    let named = entry(Some(made(&producer, None)));
    let holds = |held: bool| -> Depended<'_> {
        Some(Rc::new(HashSet::from_iter(
            held.then_some(producer.as_str()),
        )))
    };
    let mut names = Names::default();
    let mut withheld = BTreeSet::new();
    let mut advance = |held, mut delta| {
        names.advance(holds(held), &mut delta, &mut withheld);
        delta
    };
    let native = BTreeMap::from([(entity.clone(), Some(entry(None)))]);
    let full = BTreeMap::from([(entity.clone(), Some(named))]);
    let removed = BTreeMap::from([(entity, None)]);

    assert_eq!(advance(false, full.clone()), native);
    assert_eq!(advance(true, BTreeMap::new()), full);
    assert_eq!(advance(true, BTreeMap::new()), BTreeMap::new());
    assert_eq!(advance(false, BTreeMap::new()), native);
    assert_eq!(advance(true, removed.clone()), removed);
    assert_eq!(withheld, BTreeSet::from([producer.clone()]));
}
