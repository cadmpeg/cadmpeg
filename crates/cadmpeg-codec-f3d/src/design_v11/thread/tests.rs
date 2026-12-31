// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::scope_histories::ScopeHistories;
use crate::design_v11::body::tests::{
    face_at, face_operand, group, picks, referring, scope, scope_at, state, Document, Stated,
    STREAM,
};
use crate::design_v11::records::Records;
use crate::design_v11::StateTailsIndex;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignScopePayload};
use cadmpeg_ir::Exactness;

const FACES: DesignOperandRole = DesignOperandRole::ROLE_0X10;

pub(super) fn construction() -> DesignThreadConstruction {
    json::from_value(cadmpeg_core::json!({
        "form": "standard_extended", "class": "6g", "designation_offset": 100,
        "designation": "M10x1.5", "nominal_size_text": "10", "nominal_size": 10.0,
        "profile": "ISO Metric profile", "major_diameter": 1.0,
        "minor_diameter": 0.8, "pitch_diameter": 0.9, "pitch": 0.15,
        "modeled": true, "angle": 60.0, "face_group_record_indices": [100],
        "full_length": true, "extended": {"external": true, "right_handed": false}
    }))
    .unwrap()
}

fn document(stored: &DesignThreadConstruction) -> Document {
    Document::new([referring(
        scope(DesignScopePayload::Thread(Some(stored.clone()))),
        &[20, 30, 100, 101],
    )])
    .groups([group(2, 100, &[101], FACES)])
}

fn stated_thread(stated: &Stated) -> &Thread {
    let FeatureOperation::Thread(thread) = &stated.operation else {
        panic!("expected a thread")
    };
    thread
}

#[test]
fn a_thread_of_a_stored_length_states_the_end_that_it_is_measured_from() {
    let end = |stated: &Stated| {
        stated_thread(stated)
            .native_options
            .get(&cadmpeg_ir::codec_name!("f3d:thread_end"))
            .cloned()
    };
    let text = |end| {
        let end = NonBlankString::new(end).unwrap();
        Some(NativeOption::Text(Dimension::Literal(end)))
    };
    let mut stored = construction();
    for (stored_end, name) in [
        (DesignThreadEnd::High, "high"),
        (DesignThreadEnd::Low, "low"),
    ] {
        stored.extended.as_mut().unwrap().end = Some(stored_end);
        stored.full_length = Some(true);
        assert_eq!(end(&document(&stored).stated()), None);
        stored.full_length = Some(false);
        let stated = document(&stored).owners([(20, 0.0), (30, 1.2)]).stated();
        assert!(stated.complete() && !stated.noted(F3dLossCode::ThreadEndAssumed));
        assert_eq!(end(&stated), text(name));
    }
    stored.extended = None;
    for (form, name) in [
        (DesignThreadForm::Standard, "high"),
        (DesignThreadForm::StandardOwnersLeading, "low"),
        (DesignThreadForm::StandardOwnersTrailing, "low"),
        (DesignThreadForm::CompactOwnersLeading, "high"),
        (DesignThreadForm::CompactOwnersTrailing, "low"),
    ] {
        stored.form = form;
        let stated = document(&stored).owners([(20, 0.0), (30, 1.2)]).stated();
        assert!(stated.complete() && stated.noted(F3dLossCode::ThreadEndAssumed));
        assert_eq!(end(&stated), text(name));
    }
}

#[test]
fn a_counted_thread_states_each_of_its_faces() {
    let mut stored = construction();
    stored.extended = None;
    stored.full_length = None;
    stored.face_group_record_indices = vec![100, 110];
    let pairs = [100, 101, 110, 111];
    let groups = || [group(0, 100, &[101], FACES), group(2, 110, &[111], FACES)];
    for form in [
        DesignThreadForm::StandardLegacy,
        DesignThreadForm::StandardCompact,
    ] {
        stored.form = form;
        let document = |references: &[u32]| {
            Document::new([referring(
                scope(DesignScopePayload::Thread(Some(stored.clone()))),
                references,
            )])
            .groups(groups())
        };
        let faces = |stated: &Stated| picks(&stated_thread(stated).face).len();
        let stated = document(&pairs).stated();
        assert_eq!(faces(&stated), 2);
        assert_eq!(stated_thread(&stated).spec.length, Some(ThreadLength::Full));
        let stated = document(&[100, 101, 110, 111, 20, 30])
            .owners([(20, 0.0), (30, 1.2)])
            .stated();
        assert_eq!(faces(&stated), 2);
        assert!(matches!(
            stated_thread(&stated).spec.length,
            Some(ThreadLength::Blind(_))
        ));
    }
}

#[test]
fn a_thread_that_names_a_hole_is_the_thread_of_the_hole() {
    let mut stored = construction();
    stored.form =
        DesignThreadForm::CompactExtended(cadmpeg_f3d_native::records::identity::Located {
            value: std::num::NonZeroU32::new(10).unwrap(),
            offset: 0,
        });
    let thread = |record| scope_at(DesignScopePayload::Thread(Some(stored.clone())), record);
    let document = |threads: &[u32]| {
        Document::new(
            std::iter::once(scope(DesignFeatureKind::Hole))
                .chain(threads.iter().copied().map(thread))
                .collect::<Vec<_>>(),
        )
    };
    let stated = document(&[40]).stated();
    let FeatureOperation::Hole(hole) = &stated.operation else {
        panic!("expected a hole")
    };
    let spec = hole.thread.as_ref().unwrap();
    assert_eq!(spec.length, Some(ThreadLength::Full));
    let HoleShape::Bore(bore) = &hole.shape else {
        panic!("expected a bore")
    };
    assert_eq!(bore.diameter, spec.minor_diameter);
    assert!(stated
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::HoleThreadMinorDiameterAssumed.kind()));
    assert!(hole
        .native_options
        .contains_key(&cadmpeg_ir::codec_name!("f3d:external")));

    let stated = document(&[40, 50]).stated();
    let FeatureOperation::Hole(hole) = &stated.operation else {
        panic!("expected a hole")
    };
    assert!(hole.thread.is_none() && stated.marked);

    let mut losses = Vec::new();
    unowned(&[], &[thread(40)], &mut losses);
    assert!(matches!(losses.as_slice(), [loss]
        if loss.code == F3dLossCode::ThreadHoleNative.kind()));
}

#[test]
fn a_hole_reports_a_thread_without_a_length() {
    let mut stored = construction();
    stored.form =
        DesignThreadForm::CompactExtended(cadmpeg_f3d_native::records::identity::Located {
            value: std::num::NonZeroU32::new(10).unwrap(),
            offset: 0,
        });
    stored.full_length = None;
    let stated = Document::new([
        scope(DesignFeatureKind::Hole),
        scope_at(DesignScopePayload::Thread(Some(stored)), 40),
    ])
    .stated();
    assert!(stated.lost("the length of the thread"));
    let FeatureOperation::Hole(hole) = &stated.operation else {
        panic!("expected a hole")
    };
    assert_eq!(hole.thread.as_ref().unwrap().length, None);
}

fn timeline_entry(
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    suppressed: bool,
) -> crate::design::features::Feature<'_> {
    crate::design::features::Feature {
        scope,
        id: crate::record_ids::neutral_feature_id(scope),
        ordinal: u64::from(scope.record_index),
        name: "Hole".into(),
        suppressed,
        sketch: None,
    }
}

#[test]
fn a_thread_that_its_hole_states_is_no_scope_without_a_feature() {
    let mut stored = construction();
    stored.form =
        DesignThreadForm::CompactExtended(cadmpeg_f3d_native::records::identity::Located {
            value: std::num::NonZeroU32::new(10).unwrap(),
            offset: 0,
        });
    let idle_hole = scope(DesignFeatureKind::Hole);
    let idle_thread = scope_at(DesignScopePayload::Thread(Some(stored)), 40);
    let [hole, thread] =
        [(&idle_hole, 1, 2), (&idle_thread, 2, 3)].map(|(scope, previous, state)| {
            let mut scope = scope.clone();
            scope
                .try_edit(|draft| {
                    draft.history_state_id = Some(state);
                    draft.previous_history_state_id = Some(previous);
                    draft.layout_fixture_tail();
                })
                .unwrap();
            scope.output_bodies = vec![cadmpeg_ir::ids::BodyId::mint("f3d:test:body#1").unwrap()];
            scope
        });
    let stated = Document::new([hole.clone(), thread.clone()]).stated();
    let FeatureOperation::Hole(with_thread) = &stated.operation else {
        panic!("expected a hole")
    };
    let mut without_thread = with_thread.clone();
    without_thread.thread = None;
    let unprojected = |operation: &FeatureOperation,
                       scopes: &[&DesignParameterScope],
                       suppressed: [bool; 2],
                       histories: [Option<&ScopeHistories>; 2]| {
        let [hole, thread] = [scopes[0], scopes[1]];
        let records = crate::design_v11::records::Records {
            design_parameter_scopes: scopes.iter().map(|scope| (*scope).clone()).collect(),
            ..Default::default()
        };
        let entries = [
            timeline_entry(hole, suppressed[0]),
            timeline_entry(thread, suppressed[1]),
        ];
        let mut design = cadmpeg_ir::document::Design::default();
        design.features.push(Feature {
            native_ref: cadmpeg_ir::native::native_record_id(hole.id.clone()),
            ..Feature::new(
                entries[0].id.clone(),
                cadmpeg_ir::design::feature::FeatureDefinition::new(operation.clone()),
            )
        });
        let mut losses = Vec::new();
        crate::design_v11::gaps::report(
            &records,
            &entries,
            &design,
            &BTreeSet::new(),
            histories,
            &mut losses,
        );
        losses
            .into_iter()
            .filter(|loss| loss.code == F3dLossCode::FeatureScopeUnprojected.kind())
            .map(|loss| loss.message)
            .collect::<Vec<_>>()
    };
    let with_thread = FeatureOperation::Hole(with_thread.clone());
    let without_thread = FeatureOperation::Hole(without_thread);
    let pair = [&hole, &thread];
    let idle = [&idle_hole, &idle_thread];
    assert!(unprojected(&with_thread, &pair, [false; 2], [None; 2]).is_empty());
    assert!(unprojected(&with_thread, &idle, [true; 2], [None; 2]).is_empty());
    let bound = |thread_history: &str| {
        crate::test_support::history::settled_histories([
            (hole.id.clone(), "history a".to_owned()),
            (thread.id.clone(), thread_history.to_owned()),
        ])
    };
    let [same, other, none] = [
        bound("history a"),
        bound("history b"),
        ScopeHistories::default(),
    ];
    for histories in [[Some(&same), None], [Some(&none), Some(&same)]] {
        assert!(unprojected(&with_thread, &pair, [false; 2], histories).is_empty());
    }
    for histories in [[Some(&other), None], [Some(&none), None]] {
        assert_eq!(
            unprojected(&with_thread, &pair, [false; 2], histories).len(),
            1
        );
    }
    let mut other_stream = thread.clone();
    other_stream.id = "f3d:Other/BulkStream.dat:design-parameter-scope#40".into();
    let mut other_result = thread.clone();
    other_result.output_bodies = vec![cadmpeg_ir::ids::BodyId::mint("f3d:test:body#2").unwrap()];
    let unread = scope_at(DesignScopePayload::Thread(None), 50);
    let mut earlier = thread.clone();
    earlier
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(1);
            draft.layout_fixture_tail();
        })
        .unwrap();
    earlier.output_bodies.clone_from(&thread.output_bodies);
    let [hole_without_bodies, thread_without_bodies] = [&hole, &thread].map(|scope| {
        let mut scope = scope.clone();
        scope.output_bodies.clear();
        scope
    });
    let mut second = thread.clone();
    second.id = second.id.replace("#40", "#41");
    second.record_index = 41;
    for (name, operation, scopes, suppressed, of_hole) in [
        ("no thread", &without_thread, &pair[..], [false; 2], false),
        (
            "suppressed thread",
            &with_thread,
            &pair,
            [false, true],
            true,
        ),
        ("suppressed hole", &with_thread, &pair, [true, false], true),
        ("pair without states", &with_thread, &idle, [false; 2], true),
        (
            "suppressed pair with states",
            &with_thread,
            &pair,
            [true; 2],
            true,
        ),
        (
            "other stream",
            &with_thread,
            &[&hole, &other_stream],
            [false; 2],
            false,
        ),
        (
            "other result",
            &with_thread,
            &[&hole, &other_result],
            [false; 2],
            true,
        ),
        (
            "other preceding state",
            &with_thread,
            &[&hole, &earlier],
            [false; 2],
            true,
        ),
        (
            "no result bodies",
            &with_thread,
            &[&hole_without_bodies, &thread_without_bodies],
            [false; 2],
            true,
        ),
        (
            "two threads",
            &with_thread,
            &[&hole, &thread, &second],
            [false; 2],
            true,
        ),
        (
            "unread thread",
            &with_thread,
            &[&hole, &thread, &unread],
            [false; 2],
            true,
        ),
    ] {
        let messages = unprojected(operation, scopes, suppressed, [None; 2]);
        assert_eq!(messages.len(), 1, "{name}");
        assert!(messages[0].starts_with("1 "), "{name}: {}", messages[0]);
        assert_eq!(
            messages[0].contains("or their stream has a Thread scope that is not read"),
            of_hole,
            "{name}"
        );
    }
}

#[test]
fn inch_table_physical_scalars_and_tpi_use_design_centimetres() {
    const EPS_MM: f64 = 1e-9;
    let construction: DesignThreadConstruction = json::from_value(cadmpeg_core::json!({
        "form": "standard", "class": "2A", "designation_offset": 0,
        "designation": "1/2-28 UNEF", "nominal_size_text": "0.5", "nominal_size": 0.5,
        "profile": "ANSI Unified Screw Threads", "major_diameter": 1.27,
        "minor_diameter": 1.1, "pitch_diameter": 1.2, "pitch": 2.54 / 28.0,
        "modeled": false, "angle": 60.0, "face_group_record_indices": [10]
    }))
    .unwrap();
    let projected = spec(&construction, None, None);
    for (actual, expected) in [
        (projected.major_diameter, 12.7),
        (projected.minor_diameter, 11.0),
        (projected.pitch_diameter, 12.0),
        (projected.pitch, 25.4 / 28.0),
    ] {
        let Some(Dimension::Literal(actual)) = actual else {
            panic!("physical length")
        };
        assert!((actual.get() - expected).abs() < EPS_MM);
    }
}

/// A hole that commits state 2 and the thread that names it and commits state
/// 3, each with one current body.
pub(in crate::design_v11) fn tapped() -> [DesignParameterScope; 2] {
    let mut stored = construction();
    stored.form =
        DesignThreadForm::CompactExtended(cadmpeg_f3d_native::records::identity::Located {
            value: std::num::NonZeroU32::new(10).unwrap(),
            offset: 0,
        });
    let mut hole = scope(DesignFeatureKind::Hole);
    let mut thread = scope_at(DesignScopePayload::Thread(Some(stored)), 40);
    for (scope, previous, state) in [(&mut hole, 1, 2), (&mut thread, 2, 3)] {
        scope
            .try_edit(|draft| {
                draft.history_state_id = Some(state);
                draft.previous_history_state_id = Some(previous);
                draft.layout_fixture_tail();
            })
            .unwrap();
        scope.output_bodies = vec![cadmpeg_ir::ids::BodyId::mint("f3d:test:body#1").unwrap()];
    }
    [hole, thread]
}

#[test]
fn a_hole_owns_the_adjacent_result_of_its_one_thread() {
    let [hole, mut thread] = tapped();
    let state_in = |scopes: &[DesignParameterScope], histories: [&'static str; 2], items| {
        let stream = native_stream(&hole.id).unwrap();
        let records = Records {
            design_parameter_scopes: scopes.to_vec(),
            design_feature_timelines: vec![crate::design_v11::tests::timeline(stream, 0, items)],
            ..Default::default()
        };
        let tails =
            StateTailsIndex::new(&records).tails(|id| Some(histories[usize::from(id != hole.id)]));
        tails[&(native_stream(&hole.id).unwrap(), 10)].state
    };
    let state = |scopes: &[DesignParameterScope], histories| state_in(scopes, histories, &[10]);
    let pair = [hole.clone(), thread.clone()];
    assert_eq!(state(&pair, ["one", "one"]), Some(3));
    assert_eq!(state_in(&pair, ["one", "one"], &[10, 40]), Some(2));
    assert_eq!(state(&pair, ["one", "other"]), Some(2));
    let threads = [hole.clone(), thread.clone(), thread.clone()];
    assert_eq!(state(&threads, ["one", "one"]), Some(2));
    thread.output_bodies.clear();
    assert_eq!(state(&[hole.clone(), thread], ["one", "one"]), Some(2));
}

#[test]
fn a_hole_owns_the_consumed_result_of_its_thread() {
    let [mut hole, mut thread] = tapped();
    for scope in [&mut hole, &mut thread] {
        scope.unbound_outputs = std::mem::take(&mut scope.output_bodies);
    }
    assert!(continues(&hole, &thread));
    for inferred in [[true, false], [false, true]] {
        let (mut hole, mut thread) = (hole.clone(), thread.clone());
        [hole.history_inferred, thread.history_inferred] = inferred;
        assert!(!continues(&hole, &thread), "{inferred:?}");
        for scope in [&mut hole, &mut thread] {
            scope.output_bodies = std::mem::take(&mut scope.unbound_outputs);
        }
        assert!(continues(&hole, &thread), "{inferred:?}");
    }
    let [current_hole, current_thread] = tapped();
    assert!(!continues(&hole, &current_thread));
    assert!(!continues(&current_hole, &thread));
    let mut other = thread.clone();
    other.unbound_outputs = vec![cadmpeg_ir::ids::BodyId::mint("f3d:test:body#2").unwrap()];
    assert!(!continues(&hole, &other));
    hole.unbound_outputs.clear();
    thread.unbound_outputs.clear();
    assert!(!continues(&hole, &thread));
}

mod assumed_state;

#[test]
fn the_thread_of_a_hole_charges_an_unread_length() {
    let mut stored = construction();
    stored.form =
        DesignThreadForm::CompactExtended(cadmpeg_f3d_native::records::identity::Located {
            value: std::num::NonZeroU32::new(10).unwrap(),
            offset: 0,
        });
    stored.full_length = None;
    // A second face reference that no group of the thread holds keeps the
    // length open.
    let open = |stored: &DesignThreadConstruction| {
        let thread = referring(
            scope_at(DesignScopePayload::Thread(Some(stored.clone())), 40),
            &[100, 101],
        );
        Document::new([scope(DesignFeatureKind::Hole), thread]).stated()
    };
    let stated = open(&stored);
    assert!(stated.lost("the length of the thread"));
    let FeatureOperation::Hole(hole) = &stated.operation else {
        panic!("expected a hole")
    };
    assert_eq!(hole.thread.as_ref().unwrap().length, None);

    stored.full_length = Some(true);
    let stated = open(&stored);
    assert!(!stated.lost("the length of the thread"));
    let FeatureOperation::Hole(hole) = &stated.operation else {
        panic!("expected a hole")
    };
    assert_eq!(
        hole.thread.as_ref().unwrap().length,
        Some(ThreadLength::Full)
    );
}

#[test]
fn a_hole_keeps_the_end_that_its_thread_of_a_set_length_is_measured_from() {
    let located = cadmpeg_f3d_native::records::identity::Located {
        value: std::num::NonZeroU32::new(10).unwrap(),
        offset: 0,
    };
    let owner = || {
        cadmpeg_f3d_native::records::parameters::DesignParameterOwner::try_from(
            cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire {
                id: format!("{STREAM}:design-parameter-owner#41"),
                byte_offset: 120,
                frame_length: 104,
                class_tag: "292".to_owned().try_into().unwrap(),
                record_index: 41,
                scope_record_index: 40,
                local_ordinal: 1,
                evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(0.4).unwrap(),
                evaluated_value_offset: 160,
                parameter_record_index: 40,
                owned_ordinal: 0,
                variant: Some(0),
                companion_record_index: 42,
            },
        )
        .unwrap()
    };
    let unread = "the end that the thread is measured from";
    for (form, stored_end, expected, assumed) in [
        (
            DesignThreadForm::CompactExtended(located),
            Some(DesignThreadEnd::Low),
            Some("low"),
            true,
        ),
        (
            DesignThreadForm::CompactExtended(located),
            None,
            None,
            false,
        ),
        (
            DesignThreadForm::Compact(Some(located)),
            None,
            Some("low"),
            true,
        ),
    ] {
        let mut stored = construction();
        stored.form = form;
        stored.full_length = None;
        if matches!(form, DesignThreadForm::Compact(_)) {
            stored.extended = None;
        } else {
            stored.extended.as_mut().unwrap().end = stored_end;
        }
        let thread = referring(
            scope_at(DesignScopePayload::Thread(Some(stored)), 40),
            &[41],
        );
        let mut document = Document::new([scope(DesignFeatureKind::Hole), thread]);
        document.records.design_parameter_owners.push(owner());
        let stated = document.stated();
        let FeatureOperation::Hole(hole) = &stated.operation else {
            panic!("expected a hole")
        };
        assert!(matches!(
            hole.thread.as_ref().unwrap().length,
            Some(ThreadLength::Blind(_))
        ));
        assert_eq!(
            hole.native_options
                .get(&cadmpeg_ir::codec_name!("f3d:thread_end")),
            expected
                .map(|end| {
                    NativeOption::Text(Dimension::Literal(NonBlankString::new(end).unwrap()))
                })
                .as_ref()
        );
        assert_eq!(stated.lost(unread), expected.is_none());
        assert_eq!(stated.noted(F3dLossCode::ThreadEndAssumed), assumed);
    }
}

#[test]
fn scalar_fallback_reports_loss_for_thread() {
    let mut stored = construction();
    stored.full_length = Some(false);
    let missing = document(&stored).owners([(20, 0.0), (30, 1.2)]).stated();
    assert!(
        missing.noted(F3dLossCode::FeatureCachedParameterAssumed),
        "expected FeatureCachedParameterAssumed for thread, got: {:?}",
        missing.losses
    );

    let mut untyped = document(&stored).owners([(20, 0.0), (30, 1.2)]);
    let native_ref = "f3d:Design/BulkStream.dat:parameter#30".to_owned();
    let parameter_id =
        cadmpeg_ir::design::ids::ParameterId::mint("f3d:model:parameter#30").unwrap();
    untyped
        .parameters
        .push(cadmpeg_ir::design::parameter::DesignParameter {
            owner: Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
                untyped.id(),
            )),
            native_ref: cadmpeg_ir::native::native_record_id(native_ref.clone()),
            ..cadmpeg_ir::design::parameter::DesignParameter::new(
                parameter_id,
                cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:component#test").unwrap(),
                cadmpeg_ir::design::parameter::ParameterDefinition::Unset,
            )
        });
    untyped.places.insert(
        native_ref,
        crate::design_v11::parameters::OwnerPlace {
            list: (STREAM.to_owned(), 10),
            owner_index: 30,
            ordinal: 0,
            evaluated: cadmpeg_ir::scalar::FiniteReal::new(1.2).unwrap(),
        },
    );
    let untyped = untyped.stated();
    assert!(
        untyped.noted(F3dLossCode::FeatureParameterUnitAssumed),
        "expected FeatureParameterUnitAssumed for thread, got: {:?}",
        untyped.losses
    );
}

#[test]
fn scalar_disagreeing_with_parameter_value_is_not_silently_bound() {
    let mut stored = construction();
    stored.full_length = Some(false);
    let mut doc = document(&stored).owners([(20, 0.0), (30, 1.2)]);
    let native_ref = "f3d:Design/BulkStream.dat:parameter#30".to_owned();
    let parameter_id =
        cadmpeg_ir::design::ids::ParameterId::mint("f3d:model:parameter#30").unwrap();
    let mut parameter = cadmpeg_ir::design::parameter::DesignParameter::new(
        parameter_id,
        cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:component#test").unwrap(),
        cadmpeg_ir::design::parameter::ParameterDefinition::Unset,
    );
    parameter.owner = Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
        doc.id(),
    ));
    parameter.native_ref = cadmpeg_ir::native::native_record_id(native_ref.clone());
    parameter.kind = Some(cadmpeg_ir::design::units::ValueKind::Quantity(
        cadmpeg_ir::design::units::Quantity::LENGTH,
    ));
    parameter.value = Some(cadmpeg_ir::design::parameter::ParameterValue::Number(
        cadmpeg_ir::scalar::FiniteReal::new(7.0).unwrap(),
    ));
    doc.parameters.push(parameter);
    doc.places.insert(
        native_ref,
        crate::design_v11::parameters::OwnerPlace {
            list: (STREAM.to_owned(), 10),
            owner_index: 30,
            ordinal: 0,
            evaluated: cadmpeg_ir::scalar::FiniteReal::new(1.2).unwrap(),
        },
    );
    let stated = doc.stated();
    let FeatureOperation::Thread(thread) = &stated.operation else {
        panic!("expected thread")
    };
    assert_eq!(
        thread.spec.length,
        Some(ThreadLength::Blind(Dimension::Literal(
            PositiveLength::new(12.0).unwrap()
        ))),
        "expected literal 12.0 mm when parameter disagrees with stored 1.2 cm owner, got {:?}",
        thread.spec.length
    );
    assert!(
        !stated.losses.is_empty(),
        "expected a loss when scalar owner disagrees with parameter value"
    );
}

/// A body with one face on a helical surface of the pitch and the radius of [`construction`].
fn add_helical_body(
    ir: &mut cadmpeg_ir::CadIr,
    key: &str,
    hand: Hand,
    x: f64,
) -> cadmpeg_ir::ids::BodyId {
    use cadmpeg_ir::geometry::helix::{
        HelixFrame, HelixLineProfile, HelixPathConstruction, HelixSurfaceConstruction,
        HelixSurfaceProfile,
    };
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::{ProceduralSurface, Surface, SurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Body, BodyKind, Face, FaceLoops, Region, Sense, Shell};
    use cadmpeg_test_support::ids::mint;

    let id = |arena: &str| format!("f3d:test:{arena}#{key}");
    let rise = match hand {
        Hand::Right => 1.5,
        Hand::Left => -1.5,
    };
    let path = HelixPathConstruction::try_new(
        [0.0, 1.0],
        HelixFrame {
            center: Point3::new(x, 0.0, 0.0),
            major: Vector3::new(4.2, 0.0, 0.0),
            minor: Vector3::new(0.0, 4.2, 0.0),
            pitch: Vector3::new(0.0, 0.0, rise),
            axis: Vector3::new(0.0, 0.0, 1.0),
        },
        0.0,
    )
    .unwrap();
    let profile = HelixLineProfile::try_new(Vector3::new(1.0, 0.0, 0.0)).unwrap();
    let helix = HelixSurfaceConstruction::try_new(
        [0.0, 1.0],
        [0.0, 1.0],
        path,
        HelixSurfaceProfile::Line(profile),
    )
    .unwrap();
    let construction = mint::<cadmpeg_ir::ids::ProceduralSurfaceId>(&id("procedural-surface"));
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Helix {
            construction: Box::new(helix),
        },
        None,
    ));
    let (body, region) = (
        mint::<cadmpeg_ir::ids::BodyId>(&id("body")),
        mint(&id("region")),
    );
    let (shell, surface) = (
        mint::<cadmpeg_ir::ids::ShellId>(&id("shell")),
        mint(&id("surface")),
    );
    let geometry = &mut ir.geometry;
    geometry.surfaces.push(Surface::new(
        cadmpeg_ir::ids::SurfaceId::clone(&surface),
        SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
    ));
    geometry.faces.push(Face::new(
        mint(&id("face")),
        shell.clone(),
        surface,
        Sense::Forward,
        FaceLoops::unspecified(Vec::new()),
    ));
    geometry.shells.push(Shell::new(
        shell.clone(),
        cadmpeg_ir::ids::RegionId::clone(&region),
    ));
    geometry
        .regions
        .push(Region::new(region, body.clone(), vec![shell]));
    geometry
        .bodies
        .push(Body::new(body.clone(), BodyKind::Solid));
    body
}

fn unstated_hand() -> DesignThreadConstruction {
    let mut stored = construction();
    stored.extended.as_mut().unwrap().right_handed = None;
    stored
}

#[test]
fn a_hand_read_from_the_helical_faces_is_inferred() {
    let inferred = |stated: &Stated, field: &str| {
        stated
            .marks
            .iter()
            .any(|mark| mark.exactness == Exactness::Inferred && mark.field.ends_with(field))
    };
    let mut alone = document(&unstated_hand());
    add_helical_body(&mut alone.ir, "only", Hand::Left, 0.0);
    let stated = alone.stated();
    assert_eq!(stated_thread(&stated).spec.hand, Some(Hand::Left));
    assert!(inferred(&stated, "value.spec.hand"), "{:?}", stated.marks);

    let mut stored = unstated_hand();
    stored.form =
        DesignThreadForm::CompactExtended(cadmpeg_f3d_native::records::identity::Located {
            value: std::num::NonZeroU32::new(10).unwrap(),
            offset: 0,
        });
    let mut tapped = Document::new([
        scope(DesignFeatureKind::Hole),
        scope_at(DesignScopePayload::Thread(Some(stored)), 40),
    ]);
    add_helical_body(&mut tapped.ir, "only", Hand::Left, 0.0);
    let stated = tapped.stated();
    let FeatureOperation::Hole(hole) = &stated.operation else {
        panic!("expected a hole")
    };
    assert_eq!(hole.thread.as_ref().unwrap().hand, Some(Hand::Left));
    assert!(inferred(&stated, "value.thread.hand"), "{:?}", stated.marks);

    let told = document(&construction()).stated();
    assert!(!inferred(&told, "hand"));
}

#[test]
fn a_thread_takes_its_hand_from_the_faces_of_its_own_bodies() {
    let mut document = document(&unstated_hand());
    let own = add_helical_body(&mut document.ir, "own", Hand::Left, 0.0);
    add_helical_body(&mut document.ir, "other", Hand::Right, 0.0);
    document.records.design_parameter_scopes[0].output_bodies = vec![own];
    assert_eq!(
        stated_thread(&document.stated()).spec.hand,
        Some(Hand::Left)
    );
}

#[test]
fn a_thread_takes_its_hand_from_the_helices_about_the_axis_of_its_face() {
    use cadmpeg_ir::geometry::{analytic::CylinderSurface, InlineSurface};
    use cadmpeg_ir::math::{Point3, Vector3};

    let mut document = document(&unstated_hand());
    add_helical_body(&mut document.ir, "own", Hand::Left, 0.0);
    add_helical_body(&mut document.ir, "other", Hand::Right, 100.0);
    let cylinder = CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 7.0),
        Vector3::new(0.0, 0.0, -1.0),
        Vector3::new(1.0, 0.0, 0.0),
        5.0,
    )
    .unwrap();
    let mut face = face_at(7, 0.0);
    face.witness.surface = Some(InlineSurface::Cylinder(cylinder));
    let scope = &mut document.records.design_parameter_scopes[0];
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(4);
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope.input_states = vec![state(4, vec![face])];
    document.records.design_face_operands = vec![face_operand(101, 7)];
    assert_eq!(
        stated_thread(&document.stated()).spec.hand,
        Some(Hand::Left)
    );
}

/// A face whose axis resolves and about which no helix turns leaves the hand
/// unstated, whatever turns elsewhere.
#[test]
fn a_thread_without_a_helix_about_the_axis_of_its_face_states_no_hand() {
    use cadmpeg_ir::geometry::{analytic::CylinderSurface, InlineSurface};
    use cadmpeg_ir::math::{Point3, Vector3};

    let mut document = document(&unstated_hand());
    add_helical_body(&mut document.ir, "other", Hand::Right, 100.0);
    let cylinder = CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 7.0),
        Vector3::new(0.0, 0.0, -1.0),
        Vector3::new(1.0, 0.0, 0.0),
        5.0,
    )
    .unwrap();
    let mut face = face_at(7, 0.0);
    face.witness.surface = Some(InlineSurface::Cylinder(cylinder));
    let scope = &mut document.records.design_parameter_scopes[0];
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(4);
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope.input_states = vec![state(4, vec![face])];
    document.records.design_face_operands = vec![face_operand(101, 7)];
    assert_eq!(stated_thread(&document.stated()).spec.hand, None);
}
