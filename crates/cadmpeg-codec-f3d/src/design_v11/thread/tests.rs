// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::body::tests::{group, names, referring, scope, scope_at, Document, Stated};
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayload};
use crate::records::feature::thread::{DesignThreadEnd, DesignThreadOwners};
use crate::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::options::Hand;

const FACES: DesignOperandRole = DesignOperandRole::ROLE_0X10;

const OWNERS: DesignThreadOwners = DesignThreadOwners {
    length_record_index: 30,
    offset_record_index: 20,
};

pub(super) fn construction() -> DesignThreadConstruction {
    json::from_value(cadmpeg_core::json!({
        "external": true, "class": "6g", "designation_offset": 100,
        "designation": "M10x1.5", "nominal_size_text": "10", "nominal_size": 10.0,
        "profile": "ISO Metric profile", "major_diameter": 1.0,
        "minor_diameter": 0.8, "pitch_diameter": 0.9, "pitch": 0.15,
        "modeled": true, "angle": 60.0, "full_length": true,
        "end": "high", "layout_assumed": false, "hand": "left", "face_group_record_indices": [100]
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
    let mut right = construction();
    right.hand = Hand::Right;
    let right = document(&right).stated();
    assert_eq!(stated_thread(&right).spec.hand, Some(Hand::Right));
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
    stored.full_length = false;
    stored.owners = Some(OWNERS);
    let stated = document(&stored).owners([(20, 0.0), (30, 1.2)]).stated();
    assert!(stated.complete());
    let spec = &stated_thread(&stated).spec;
    assert_eq!(
        spec.length,
        PositiveLength::new(12.0).map(|length| ThreadLength::Blind(Dimension::Literal(length)))
    );
    let unowned = document(&stored).stated();
    assert!(unowned.lost("the length"));
    assert!(!unowned.noted(F3dLossCode::ThreadFullLengthAssumed));

    let groups_alone = |stored: &DesignThreadConstruction| {
        Document::new([referring(
            scope(DesignScopePayload::Thread(Some(stored.clone()))),
            &[100, 101],
        )])
        .groups([group(0, 100, &[101], FACES)])
        .stated()
    };
    let unlisted = groups_alone(&stored);
    assert!(unlisted.lost("the length"));
    assert!(!unlisted.noted(F3dLossCode::ThreadFullLengthAssumed));
    stored.owners = None;
    let ownerless = groups_alone(&stored);
    assert!(ownerless.complete());
    assert!(ownerless.noted(F3dLossCode::ThreadFullLengthAssumed));
    assert_eq!(
        stated_thread(&ownerless).spec.length,
        Some(ThreadLength::Full)
    );
    stored.owners = Some(OWNERS);

    stored.full_length = true;
    let full = document(&stored).owners([(20, 0.0), (30, 1.2)]).stated();
    assert!(full.complete());
    assert_eq!(stated_thread(&full).spec.length, Some(ThreadLength::Full));
    stored.owners = None;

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
    let mut stored = construction();
    stored.owners = Some(OWNERS);
    for (stored_end, name) in [
        (DesignThreadEnd::High, "high"),
        (DesignThreadEnd::Low, "low"),
    ] {
        stored.end = stored_end;
        stored.full_length = true;
        assert_eq!(end(&document(&stored).stated()), None);
        stored.full_length = false;
        for assumed in [false, true] {
            stored.layout_assumed = assumed;
            let stated = document(&stored).owners([(20, 0.0), (30, 1.2)]).stated();
            assert!(stated.complete());
            assert_eq!(stated.noted(F3dLossCode::ThreadEndAssumed), assumed);
            let text = NonBlankString::new(name).unwrap();
            assert_eq!(
                end(&stated),
                Some(NativeOption::Text(Dimension::Literal(text)))
            );
        }
    }
}

#[test]
fn a_thread_that_names_a_hole_is_the_thread_of_the_hole() {
    let mut stored = construction();
    stored.hole = Some(crate::records::identity::Located {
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
        "external": true, "class": "2A", "designation_offset": 0,
        "designation": "1/2-28 UNEF", "nominal_size_text": "0.5", "nominal_size": 0.5,
        "profile": "ANSI Unified Screw Threads", "major_diameter": 1.27,
        "minor_diameter": 1.1, "pitch_diameter": 1.2, "pitch": 2.54 / 28.0,
        "modeled": false, "angle": 60.0, "full_length": true,
        "end": "high", "layout_assumed": false, "hand": "right", "face_group_record_indices": [10]
    }))
    .unwrap();
    let projected = spec(&construction, None, Hand::Right);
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
        spec(&construction, None, Hand::Right).pitch,
        PositiveLength::new(1.0).map(Dimension::Literal)
    );
}

#[test]
fn a_thread_states_its_side_and_notes_its_start() {
    for external in [false, true] {
        let mut stored = construction();
        stored.external = external;
        let stated = document(&stored).stated();
        assert!(stated.complete());
        assert_eq!(
            stated_thread(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:external")],
            NativeOption::Bool(Dimension::Literal(external))
        );
        assert!(stated.native("f3d:flank_angle"));
    }

    let mut hole_thread = construction();
    hole_thread.hole = Some(crate::records::identity::Located {
        value: std::num::NonZeroU32::new(10).unwrap(),
        offset: 0,
    });
    let hole = Document::new([
        scope(DesignFeatureKind::Hole),
        scope_at(DesignScopePayload::Thread(Some(hole_thread)), 40),
    ]);
    assert!(hole.stated().native("f3d:flank_angle"));

    let mut offset_thread = construction();
    offset_thread.full_length = false;
    offset_thread.owners = Some(OWNERS);
    let offset_stated = document(&offset_thread)
        .owners([(20, 22.5), (30, 1.0)])
        .stated();
    assert!(offset_stated.lost("the start of the thread"));
}

#[test]
fn a_hole_owns_the_adjacent_result_of_its_one_thread() {
    let mut stored = construction();
    stored.hole = Some(crate::records::identity::Located {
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
    let scopes = [hole.clone(), thread.clone()];
    assert_eq!(result_scope(&hole, &scopes).unwrap().record_index, 40);
    let scopes = [hole.clone(), thread.clone(), thread.clone()];
    assert!(result_scope(&hole, &scopes).is_none());
    thread.output_bodies.clear();
    assert!(result_scope(&hole, &[hole.clone(), thread]).is_none());
}
