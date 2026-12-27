// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::body::tests::{group, referring, scope, scope_at, Document, Stated, STREAM};
use crate::design_v11::records::Records;
use crate::design_v11::StateTailsIndex;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignScopePayload};
use cadmpeg_f3d_native::records::feature::thread::{
    DesignThreadGroupSource, DesignThreadLayout, DesignThreadOwners,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

const FACES: DesignOperandRole = DesignOperandRole::ROLE_0X10;

const OWNERS: DesignThreadOwners = DesignThreadOwners {
    length_record_index: Some(30),
    offset_record_index: Some(20),
};

pub(super) fn construction() -> DesignThreadConstruction {
    json::from_value(cadmpeg_core::json!({
        "external": true, "class": "6g", "designation_offset": 100,
        "designation": "M10x1.5", "nominal_size_text": "10", "nominal_size": 10.0,
        "profile": "ISO Metric profile", "major_diameter": 1.0,
        "minor_diameter": 0.8, "pitch_diameter": 0.9, "pitch": 0.15,
        "modeled": true, "angle": 60.0, "full_length": true,
        "end": "high", "layout": "stated", "hand": "left", "face_group_source": "record", "face_group_record_indices": [100]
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
fn the_length_of_a_thread_is_its_second_scalar_or_its_whole_faces() {
    let mut stored = construction();
    stored.full_length = false;
    stored.owners = OWNERS;
    let stated = document(&stored).owners([(20, 0.0), (30, 1.2)]).stated();
    assert!(stated.complete());
    let spec = &stated_thread(&stated).spec;
    assert_eq!(
        spec.length,
        PositiveLength::new(12.0).map(|length| ThreadLength::Blind(Dimension::Literal(length)))
    );
    let older = document(&stored).owners([(30, 1.2), (20, 0.0)]).stated();
    assert!(older.complete());
    assert_eq!(stated_thread(&older).spec.length, spec.length);
    let offset = document(&stored).owners([(30, 1.2), (20, 0.5)]).stated();
    assert!(offset.lost("the start of the thread"));
    stored.owners.offset_record_index = None;
    let half = document(&stored).owners([(30, 1.2), (20, 0.5)]).stated();
    assert_eq!(stated_thread(&half).spec.length, spec.length);
    assert!(!half.lost("the start of the thread"));
    stored.owners = DesignThreadOwners {
        length_record_index: None,
        offset_record_index: Some(20),
    };
    let unnamed = document(&stored).owners([(30, 1.2), (20, 0.5)]).stated();
    assert_eq!(stated_thread(&unnamed).spec.length, None);
    assert!(unnamed.lost("the start of the thread"));
    stored.owners = OWNERS;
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
    stored.owners = DesignThreadOwners::default();
    let ownerless = groups_alone(&stored);
    assert!(ownerless.complete());
    assert!(ownerless.noted(F3dLossCode::ThreadFullLengthAssumed));
    assert!(inferred(&ownerless, "value.spec.length"));
    assert_eq!(
        stated_thread(&ownerless).spec.length,
        Some(ThreadLength::Full)
    );
    stored.owners = OWNERS;

    stored.full_length = true;
    let full = document(&stored).owners([(20, 0.0), (30, 1.2)]).stated();
    assert!(full.complete());
    assert_eq!(stated_thread(&full).spec.length, Some(ThreadLength::Full));
    stored.owners = DesignThreadOwners::default();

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
    stored.owners = OWNERS;
    for (stored_end, name) in [
        (DesignThreadEnd::High, "high"),
        (DesignThreadEnd::Low, "low"),
    ] {
        stored.end = stored_end;
        stored.full_length = true;
        assert_eq!(end(&document(&stored).stated()), None);
        stored.full_length = false;
        for assumed in [false, true] {
            stored.layout = if assumed {
                DesignThreadLayout::Assumed
            } else {
                DesignThreadLayout::Stated
            };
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
    stored.hole = Some(cadmpeg_f3d_native::records::identity::Located {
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
    stored.hole = Some(cadmpeg_f3d_native::records::identity::Located {
        value: std::num::NonZeroU32::new(10).unwrap(),
        offset: 0,
    });
    stored.full_length = false;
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
    stored.hole = Some(cadmpeg_f3d_native::records::identity::Located {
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
                       histories: [Option<&HashMap<String, String>>; 2]| {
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
        HashMap::from([
            (hole.id.clone(), "history a".to_owned()),
            (thread.id.clone(), thread_history.to_owned()),
        ])
    };
    let [same, other, none] = [bound("history a"), bound("history b"), HashMap::new()];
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
        "external": true, "class": "2A", "designation_offset": 0,
        "designation": "1/2-28 UNEF", "nominal_size_text": "0.5", "nominal_size": 0.5,
        "profile": "ANSI Unified Screw Threads", "major_diameter": 1.27,
        "minor_diameter": 1.1, "pitch_diameter": 1.2, "pitch": 2.54 / 28.0,
        "modeled": false, "angle": 60.0, "full_length": true,
        "end": "high", "layout": "stated", "hand": "right", "face_group_source": "record", "face_group_record_indices": [10]
    }))
    .unwrap();
    let projected = spec(&construction, Hand::Right, None);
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
    hole_thread.hole = Some(cadmpeg_f3d_native::records::identity::Located {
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
    offset_thread.owners = OWNERS;
    let offset_stated = document(&offset_thread)
        .owners([(20, 22.5), (30, 1.0)])
        .stated();
    assert!(offset_stated.lost("the start of the thread"));
}

/// A hole that commits state 2 and the thread that names it and commits state
/// 3, each with one current body.
pub(in crate::design_v11) fn tapped() -> [DesignParameterScope; 2] {
    let mut stored = construction();
    stored.hole = Some(cadmpeg_f3d_native::records::identity::Located {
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

#[test]
fn the_thread_of_a_hole_charges_an_unread_length() {
    let mut stored = construction();
    stored.hole = Some(cadmpeg_f3d_native::records::identity::Located {
        value: std::num::NonZeroU32::new(10).unwrap(),
        offset: 0,
    });
    stored.full_length = false;
    stored.owners = OWNERS;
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

    stored.full_length = true;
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
                evaluated_value: 0.4,
                evaluated_value_offset: 160,
                parameter_record_index: 40,
                owned_ordinal: 0,
                variant: Some(0),
                companion_record_index: 42,
            },
        )
        .unwrap()
    };
    for (end, layout, name) in [
        (DesignThreadEnd::High, DesignThreadLayout::Stated, "high"),
        (DesignThreadEnd::Low, DesignThreadLayout::Assumed, "low"),
    ] {
        let mut stored = construction();
        stored.hole = Some(located);
        stored.full_length = false;
        stored.end = end;
        stored.layout = layout;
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
            hole.native_options[&cadmpeg_ir::codec_name!("f3d:thread_end")],
            NativeOption::Text(Dimension::Literal(NonBlankString::new(name).unwrap()))
        );
        assert!(stated.noted(F3dLossCode::ThreadEndAssumed));
    }
}

/// A body with one face on a helical surface of the pitch and the radius of [`construction`].
fn add_helical_body(ir: &mut cadmpeg_ir::CadIr, key: &str, hand: Hand) -> cadmpeg_ir::ids::BodyId {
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
            center: Point3::new(0.0, 0.0, 0.0),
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

/// A record of an assumed layout that stores a right-handed flag.
fn assumed_layout() -> DesignThreadConstruction {
    let mut stored = construction();
    stored.layout = DesignThreadLayout::Assumed;
    stored.hand = Hand::Right;
    stored
}

fn inferred(stated: &Stated, field: &str) -> bool {
    stated
        .marks
        .iter()
        .any(|mark| mark.exactness == Exactness::Inferred && mark.field.ends_with(field))
}

#[test]
fn a_hand_read_from_the_helical_faces_is_inferred() {
    let mut alone = document(&assumed_layout());
    add_helical_body(&mut alone.ir, "only", Hand::Left);
    let stated = alone.stated();
    assert_eq!(stated_thread(&stated).spec.hand, Some(Hand::Left));
    assert!(inferred(&stated, "value.spec.hand"), "{:?}", stated.marks);

    let mut stored = assumed_layout();
    stored.hole = Some(cadmpeg_f3d_native::records::identity::Located {
        value: std::num::NonZeroU32::new(10).unwrap(),
        offset: 0,
    });
    let mut tapped = Document::new([
        scope(DesignFeatureKind::Hole),
        scope_at(DesignScopePayload::Thread(Some(stored)), 40),
    ]);
    add_helical_body(&mut tapped.ir, "only", Hand::Left);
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
    let mut document = document(&assumed_layout());
    let own = add_helical_body(&mut document.ir, "own", Hand::Left);
    add_helical_body(&mut document.ir, "other", Hand::Right);
    document.records.design_parameter_scopes[0].output_bodies = vec![own];
    assert_eq!(
        stated_thread(&document.stated()).spec.hand,
        Some(Hand::Left)
    );
}

#[test]
fn an_assumed_member_of_a_thread_with_a_hole_is_inferred() {
    let stated = |external: bool, modeled: bool| {
        let mut stored = construction();
        stored.external = external;
        stored.modeled = modeled;
        stored.hole = Some(cadmpeg_f3d_native::records::identity::Located {
            value: std::num::NonZeroU32::new(10).unwrap(),
            offset: 0,
        });
        let stated = Document::new([
            scope(DesignFeatureKind::Hole),
            scope_at(DesignScopePayload::Thread(Some(stored)), 40),
        ])
        .stated();
        ["value.thread.hand", "value.thread.length"].map(|field| inferred(&stated, field))
    };
    assert_eq!(stated(false, true), [true, false]);
    assert_eq!(stated(true, false), [false, true]);
    assert_eq!(stated(false, false), [false, false]);
}

#[test]
fn the_face_of_a_thread_whose_groups_come_from_the_reference_table_is_inferred() {
    let mut stored = construction();
    assert!(!inferred(&document(&stored).stated(), "value.face"));
    stored.face_group_source = DesignThreadGroupSource::ReferenceTable;
    assert!(inferred(&document(&stored).stated(), "value.face"));
    stored.face_group_record_indices.clear();
    let faceless = document(&stored).stated();
    assert!(faceless.lost("the threaded face") && !inferred(&faceless, "value.face"));
}
