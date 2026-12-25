// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::body::tests::{group, names, referring, scope, scope_at, Document, Stated};
use crate::design_v11::records::Records;
use crate::design_v11::StateTailsIndex;
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayload};
use crate::records::feature::thread::DesignThreadForm;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;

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
fn a_thread_states_its_face_size_hand_and_diameters() {
    let stored = construction();
    let stated = document(&stored).stated();
    assert!(stated.complete());
    let thread = stated_thread(&stated);
    assert_eq!(names(&thread.face), [101]);
    let standard = thread.spec.standard.as_ref().unwrap();
    assert_eq!(standard.standard.as_str(), "ISO Metric profile");
    assert_eq!(
        standard.size,
        Some(Dimension::Literal(stored.designation.clone()))
    );
    assert_eq!(
        standard.class.as_ref().map(NonBlankString::as_str),
        Some("6g")
    );
    assert_eq!(thread.spec.hand, Some(Hand::Left));
    for (actual, millimetres) in [
        (&thread.spec.major_diameter, 10.0),
        (&thread.spec.minor_diameter, 8.0),
        (&thread.spec.pitch_diameter, 9.0),
        (&thread.spec.pitch, 1.5),
    ] {
        assert_eq!(
            *actual,
            PositiveLength::new(millimetres).map(Dimension::Literal)
        );
    }
    assert_eq!(thread.spec.modeled, Some(Dimension::Literal(true)));
    assert_eq!(thread.spec.length, Some(ThreadLength::Full));
    assert_eq!(
        thread.native_options[&cadmpeg_ir::codec_name!("f3d:external")],
        NativeOption::Bool(Dimension::Literal(true))
    );
    let mut unread = construction();
    unread.face_group_record_indices.clear();
    assert!(document(&unread).stated().lost("the threaded face"));
}

#[test]
fn the_length_of_a_thread_is_its_second_scalar_or_its_whole_faces() {
    let mut stored = construction();
    stored.full_length = None;
    stored.extended = None;
    stored.form = DesignThreadForm::CompactOwnersLeading;
    let stated = document(&stored).owners([(20, 0.0), (30, 1.2)]).stated();
    assert!(stated.complete());
    let spec = &stated_thread(&stated).spec;
    assert_eq!(spec.hand, None);
    assert_eq!(
        spec.length,
        PositiveLength::new(12.0).map(|length| ThreadLength::Blind(Dimension::Literal(length)))
    );
    assert!(document(&stored).stated().lost("the length"));

    let whole = Document::new([referring(
        scope(DesignScopePayload::Thread(Some(stored))),
        &[100, 101],
    )])
    .groups([group(0, 100, &[101], FACES)])
    .stated();
    assert!(whole.complete());
    assert_eq!(stated_thread(&whole).spec.length, Some(ThreadLength::Full));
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
fn a_thread_class_without_an_extended_table_comes_from_its_prefix_class() {
    let mut stored = construction();
    stored.extended = None;
    for (form, class) in [
        (DesignThreadForm::Standard, "6g"),
        (DesignThreadForm::StandardLegacy, "2A"),
        (DesignThreadForm::StandardCompact, "6g"),
        (DesignThreadForm::StandardOwnersLeading, "6g"),
        (DesignThreadForm::Compact(None), "1B"),
        (DesignThreadForm::CompactOwnersLeading, "6H"),
        (DesignThreadForm::CompactOwnersTrailing, "3B"),
    ] {
        stored.form = form;
        stored.class = NonBlankString::new(class).unwrap();
        let stated = document(&stored).stated();
        let standard = stated_thread(&stated).spec.standard.as_ref().unwrap();
        assert_eq!(
            standard.class.as_ref().map(NonBlankString::as_str),
            Some(class)
        );
    }
}

#[test]
fn a_thread_that_names_a_hole_is_the_thread_of_the_hole() {
    let mut stored = construction();
    stored.form = DesignThreadForm::CompactExtended(crate::records::identity::Located {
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
    let projected = spec(&construction, None);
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

#[test]
fn metric_pitch_stays_in_millimetres() {
    let mut construction = construction();
    construction.designation = NonBlankString::new("M6x1").unwrap();
    construction.pitch = cadmpeg_ir::scalar::PositiveReal::new(0.1).unwrap();
    assert_eq!(
        spec(&construction, None).pitch,
        PositiveLength::new(1.0).map(Dimension::Literal)
    );
}

#[test]
fn a_thread_notes_its_unread_detail_and_its_start() {
    let mut stored = construction();
    let notes = |stated: &Stated| {
        let code = F3dLossCode::ThreadDetailNative.kind();
        stated
            .losses
            .iter()
            .filter(|loss| loss.code == code)
            .map(|loss| loss.message.clone())
            .collect::<Vec<_>>()
    };
    let stated = document(&stored).stated();
    assert!(notes(&stated).is_empty());
    assert!(stated.native("f3d:external"));
    assert!(stated.native("f3d:flank_angle"));
    stored.extended = None;
    let stated = document(&stored).stated();
    let [note] = &notes(&stated)[..] else {
        panic!("one note of the detail")
    };
    assert!(note.contains("its side or its hand"));
    assert!(stated.native("f3d:flank_angle") && !stated.native("f3d:external"));

    let mut hole_thread = construction();
    hole_thread.form = DesignThreadForm::CompactExtended(crate::records::identity::Located {
        value: std::num::NonZeroU32::new(10).unwrap(),
        offset: 0,
    });
    let hole = Document::new([
        scope(DesignFeatureKind::Hole),
        scope_at(DesignScopePayload::Thread(Some(hole_thread)), 40),
    ]);
    assert!(hole.stated().native("f3d:flank_angle"));

    let mut offset_thread = construction();
    offset_thread.full_length = None;
    offset_thread.extended = None;
    offset_thread.form = DesignThreadForm::StandardOwnersLeading;
    let offset_stated = document(&offset_thread)
        .owners([(20, 22.5), (30, 1.0)])
        .stated();
    assert!(offset_stated.lost("the start of the thread"));
}

#[test]
fn a_hole_owns_the_adjacent_result_of_its_one_thread() {
    let mut stored = construction();
    stored.form = DesignThreadForm::CompactExtended(crate::records::identity::Located {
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
    let state = |scopes: &[DesignParameterScope], histories: [&'static str; 2]| {
        let records = Records {
            design_parameter_scopes: scopes.to_vec(),
            ..Default::default()
        };
        let tails =
            StateTailsIndex::new(&records).tails(|id| Some(histories[usize::from(id != hole.id)]));
        tails[&(native_stream(&hole.id).unwrap(), 10)].state
    };
    let pair = [hole.clone(), thread.clone()];
    assert_eq!(state(&pair, ["one", "one"]), Some(3));
    assert_eq!(state(&pair, ["one", "other"]), Some(2));
    let threads = [hole.clone(), thread.clone(), thread.clone()];
    assert_eq!(state(&threads, ["one", "one"]), Some(2));
    thread.output_bodies.clear();
    assert_eq!(state(&[hole.clone(), thread], ["one", "one"]), Some(2));
}

#[test]
fn the_thread_of_a_hole_charges_an_unread_length() {
    let mut stored = construction();
    stored.form = DesignThreadForm::CompactExtended(crate::records::identity::Located {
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
