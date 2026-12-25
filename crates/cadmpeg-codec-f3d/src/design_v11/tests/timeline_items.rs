// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn a_native_or_unresolved_operation_states_the_parameters_that_its_feature_owns() {
    use cadmpeg_ir::design::options::NativeOption;

    for kind in [DesignFeatureKind::MotionLink, DesignFeatureKind::Extrude] {
        let source = scope(STREAM, kind, 10);
        let id = crate::record_ids::neutral_feature_id(&source);
        let (mut documents, _) = documents(
            std::slice::from_ref(&source),
            &[timeline(STREAM, 0, &[10])],
            &[],
        );
        let mut features = documents.remove("").unwrap().features;
        let named = |key: &str| Parameter {
            name: "depth".to_owned(),
            ..parameter(key, Some(id.as_str()), "10 mm", "mm", 1.0)
        };
        let feature_ids = features.iter().map(|feature| feature.id.as_str()).collect();
        let mut projected = super::super::parameters::project(
            &[named("depth"), named("other")],
            &HashMap::new(),
            &BTreeMap::from([(String::new(), crate::tree::file_root_id())]),
            &BTreeSet::new(),
            &feature_ids,
            &mut Vec::new(),
        );
        // Two parameters of one name share one option key.
        let name = projected[0].name.clone();
        projected[1].name = name;
        let mut losses = Vec::new();
        super::super::native_values::project(&mut features, &projected, &mut losses);
        let (FeatureOperation::Native { native_options, .. }
        | FeatureOperation::Unresolved { native_options, .. }) = &features[0].definition.operation
        else {
            panic!("native")
        };
        assert_eq!(
            native_options["f3d:depth"],
            NativeOption::Length(Dimension::Parameter(projected[0].id.clone()))
        );
        assert_eq!(native_options.len(), 1);
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}")
        };
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::FeatureNativeValueOmitted.kind()
        );
        assert!(loss.message.contains(projected[1].id.as_str()));
    }
}

#[test]
fn a_component_pattern_states_its_parameters_where_its_layout_is_not_read() {
    use cadmpeg_ir::design::construction::Construction;
    use cadmpeg_ir::design::ops::assembly::ComponentPattern;
    use cadmpeg_ir::design::ops::shared::{CircularLayout, PatternLayout, PatternRun, Spacing};
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::selection::{Anchor, OrderedSelection};

    let circle = |count: Option<u32>| {
        let count = count.map(Dimension::Literal);
        PatternLayout::Circular(CircularLayout {
            axis: Construction::new(Vec::new(), None),
            angular: PatternRun::new(Spacing::Span { count, span: None }, None),
            radial: None,
            orientation: None,
        })
    };
    let rectangular = PatternLayout::Native(cadmpeg_core::nonblank_literal!("f3d:rectangular"));
    for (kind, layout, stated) in [
        (DesignFeatureKind::CPattern, circle(None), true),
        (DesignFeatureKind::CPattern, circle(Some(3)), false),
        (DesignFeatureKind::RPattern, rectangular, true),
    ] {
        let source = scope(STREAM, kind, 10);
        let id = crate::record_ids::neutral_feature_id(&source);
        let (mut documents, _) = documents(
            std::slice::from_ref(&source),
            &[timeline(STREAM, 0, &[10])],
            &[],
        );
        let mut features = documents.remove("").unwrap().features;
        features[0].definition.operation =
            FeatureOperation::ComponentPattern(Box::new(ComponentPattern {
                seeds: OrderedSelection::named(Anchor::Current, Vec::new()).unwrap(),
                layout,
                instances: Vec::new(),
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            }));
        let owned = Parameter {
            name: "depth".to_owned(),
            ..parameter("depth", Some(id.as_str()), "10 mm", "mm", 1.0)
        };
        let parameters = super::super::parameters::project(
            &[owned],
            &HashMap::new(),
            &BTreeMap::from([(String::new(), crate::tree::file_root_id())]),
            &BTreeSet::new(),
            &BTreeSet::from([id.as_str()]),
            &mut Vec::new(),
        );
        let mut losses = Vec::new();
        super::super::native_values::project(&mut features, &parameters, &mut losses);
        let FeatureOperation::ComponentPattern(pattern) = &features[0].definition.operation else {
            panic!("component pattern")
        };
        let held = NativeOption::Length(Dimension::Parameter(parameters[0].id.clone()));
        assert_eq!(
            pattern.native_options.get("f3d:depth"),
            stated.then_some(&held)
        );
        assert!(losses.is_empty(), "{losses:?}");
    }
}

#[test]
fn each_item_of_a_listing_timeline_is_one_feature_in_item_order() {
    let mut extrude = scope(STREAM, DesignFeatureKind::Extrude, 20);
    extrude.tail_flags = Some(tail_flags([true, false], false, false));
    let mut link = scope(STREAM, DesignFeatureKind::MotionLink, 10);
    link.display_name = Some("Link".to_owned());
    let scopes = [extrude, link];
    let timelines = [timeline(STREAM, 1, &[]), timeline(STREAM, 0, &[10, 20, 30])];
    let types = [record_type(GROUND, vec![30])];
    let (documents, losses) = documents(&scopes, &timelines, &types);
    assert_eq!(documents.keys().collect::<Vec<_>>(), [""]);
    let projected = &documents[""];
    let [container] = projected.containers.as_slice() else {
        panic!("one container")
    };
    let Container::Ordered {
        kind,
        folders,
        rollback,
        ..
    } = container
    else {
        panic!("ordered container")
    };
    assert_eq!(*kind, OrderedKind::Timeline);
    assert!(folders.is_empty());
    assert_eq!(*rollback, Some(Rollback::End));
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::HistoryRollbackUnread.kind()
    );
    assert_eq!(loss.severity, cadmpeg_ir::report::Severity::Warning);
    assert!(
        loss.message.contains(container.id().as_str()),
        "{}",
        loss.message
    );
    let ids = projected
        .features
        .iter()
        .map(|feature| Member::Feature(feature.id.clone()))
        .collect::<Vec<_>>();
    assert_eq!(members(container), ids.as_slice());
    let [link, extrude, ground] = projected.features.as_slice() else {
        panic!("three features")
    };
    assert_eq!(link.id, crate::record_ids::neutral_feature_id(&scopes[1]));
    assert_eq!(link.name.as_deref(), Some("Link"));
    assert_eq!(link.suppressed, Some(Dimension::Literal(false)));
    assert!(matches!(
        &link.definition.operation,
        FeatureOperation::Native { kind, .. }
            if kind.as_str() == format!("f3d:{}", DesignFeatureKind::MotionLink.as_str())
    ));
    assert_eq!(extrude.suppressed, Some(Dimension::Literal(true)));
    assert_eq!(
        extrude.definition.operation,
        FeatureOperation::unresolved(OperationFamily::Extrude)
    );
    assert_eq!(
        extrude
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(scopes[0].id.as_str())
    );
    assert!(matches!(
        &ground.definition.operation,
        FeatureOperation::Native {
            kind,
            marker: Some(cadmpeg_ir::design::feature::TimelineMarker::Grounding),
            ..
        } if kind.as_str() == "f3d:Ground"
    ));
    assert_eq!(ground.suppressed, None);
    assert_eq!(
        ground
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(timelines[1].id().as_str())
    );
}

#[test]
fn a_stream_whose_timelines_list_no_item_states_no_container() {
    let (documents, losses) = documents(&[], &[timeline(STREAM, 0, &[])], &[]);
    assert!(documents.is_empty());
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn an_item_of_an_unregistered_type_is_a_native_timeline_item() {
    let (documents, _) = documents(&[], &[timeline(STREAM, 0, &[7])], &[]);
    let [feature] = documents[""].features.as_slice() else {
        panic!("one feature")
    };
    assert!(matches!(
        &feature.definition.operation,
        FeatureOperation::Native { kind, .. } if kind.as_str() == "f3d:timeline-item"
    ));
}

#[test]
fn a_remove_of_an_occurrence_is_a_native_item_that_a_loss_names() {
    const REMOVE: &str = "D3DC9613-9714-4DBE-99C4-0A76DB3327F1";
    let types = [record_type(REMOVE, vec![7]), record_type(GROUND, vec![8])];
    let (documents, losses) = documents(&[], &[timeline(STREAM, 0, &[7, 8])], &types);
    let [remove, ground] = documents[""].features.as_slice() else {
        panic!("two features")
    };
    assert!(matches!(
        &remove.definition.operation,
        FeatureOperation::Native { kind, marker: None, .. }
            if kind.as_str() == format!("f3d:{REMOVE}")
    ));
    let omitted = losses
        .iter()
        .filter(|loss| loss.code == crate::loss::F3dLossCode::FeatureNativeValueOmitted.kind())
        .collect::<Vec<_>>();
    let [loss] = omitted.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert!(loss.message.contains(remove.id.as_str()));
    assert!(!loss.message.contains(ground.id.as_str()));
}

/// Tail flags with state bytes 0 and 1 `suppression`, the no-result flag
/// `no_result` and the rolled-back flag `rolled_back`.
#[test]
fn the_rollback_marker_stands_before_the_first_of_the_trailing_rolled_back_items() {
    let (rollback, members, losses) = rollback_of(
        &[10, 20, 30, 40],
        &[(10, false), (20, false), (30, true), (40, true)],
    );
    assert_eq!(rollback, Rollback::Before(members[2].clone()));
    assert!(losses.is_empty(), "{losses:?}");
    let (rollback, members, losses) = rollback_of(&[10, 20], &[(10, true), (20, true)]);
    assert_eq!(rollback, Rollback::Before(members[0].clone()));
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn an_unread_item_before_the_rolled_back_items_charges_the_marker_bound_loss() {
    let (rollback, members, losses) = rollback_of(&[10, 20, 30], &[(10, false), (30, true)]);
    assert_eq!(rollback, Rollback::Before(members[2].clone()));
    assert_eq!(
        losses,
        [crate::loss::F3dLossCode::HistoryRollbackBoundUnread.kind()]
    );
}

#[test]
fn an_unread_item_after_the_first_rolled_back_item_stands_after_the_marker() {
    let (rollback, members, losses) = rollback_of(&[10, 20], &[(10, true)]);
    assert_eq!(rollback, Rollback::Before(members[0].clone()));
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn an_unread_item_before_a_read_built_item_stands_before_the_marker() {
    let (rollback, _, losses) = rollback_of(&[10, 20, 30], &[(10, false), (30, false)]);
    assert_eq!(rollback, Rollback::End);
    assert!(losses.is_empty(), "{losses:?}");
    let (rollback, members, losses) =
        rollback_of(&[10, 20, 30, 40], &[(10, false), (30, false), (40, true)]);
    assert_eq!(rollback, Rollback::Before(members[3].clone()));
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn an_unread_item_after_the_last_read_built_item_leaves_the_marker_open() {
    let (rollback, _, losses) = rollback_of(&[10, 20], &[(10, false)]);
    assert_eq!(rollback, Rollback::End);
    assert_eq!(
        losses,
        [crate::loss::F3dLossCode::HistoryRollbackUnread.kind()]
    );
}

#[test]
fn a_timeline_whose_items_are_all_read_and_built_ends_after_its_last_item() {
    let (rollback, _, losses) = rollback_of(&[10, 20], &[(10, false), (20, false)]);
    assert_eq!(rollback, Rollback::End);
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn a_built_item_after_a_rolled_back_item_leaves_the_marker_unread() {
    let (rollback, _, losses) = rollback_of(&[10, 20], &[(10, true), (20, false)]);
    assert_eq!(rollback, Rollback::End);
    assert_eq!(
        losses,
        [crate::loss::F3dLossCode::HistoryRollbackUnread.kind()]
    );
}

/// An item whose stream states no order takes no feature of its scope. It is
/// suppressed where state byte 0 or 1 of its scope tail is set. With the
/// no-result flag and neither byte set, it is active with no current result
/// and charges a loss.
#[test]
fn an_item_without_an_order_takes_its_suppression_from_its_scope_tail_state_bytes() {
    // Two timelines of one stream that list items state no shared order.
    let timelines = [timeline(STREAM, 0, &[7]), timeline(STREAM, 1, &[8])];
    for (suppression, no_result, suppressed, assumed) in [
        ([true, false], true, true, false),
        ([false, true], true, true, false),
        ([false, false], true, false, true),
        ([false, false], false, false, false),
    ] {
        let mut flagged = scope(STREAM, DesignFeatureKind::Extrude, 7);
        flagged.tail_flags = Some(tail_flags(suppression, no_result, false));
        let (documents, losses) = documents(&[flagged], &timelines, &[]);
        let [flagged, unflagged] = documents[""].features.as_slice() else {
            panic!("two features")
        };
        let case = format!("{suppression:?} {no_result}");
        assert_eq!(
            flagged.suppressed,
            Some(Dimension::Literal(suppressed)),
            "{case}"
        );
        assert_eq!(unflagged.suppressed, None, "{case}");
        assert_eq!(
            losses.iter().any(|loss| {
                loss.code == crate::loss::F3dLossCode::FeatureNoResultActiveAssumed.kind()
            }),
            assumed,
            "{case}"
        );
    }
}

/// A `Sketch` or a `Form` that names no history state is active where its tail
/// stores the no-result flag alone. With state byte 2 set, the state stays
/// assumed.
#[test]
fn a_stateless_sketch_or_form_with_the_no_result_flag_is_active_without_a_loss() {
    use crate::loss::F3dLossCode;
    let timelines = [timeline(STREAM, 0, &[7]), timeline(STREAM, 1, &[8])];
    for kind in [DesignFeatureKind::Sketch, DesignFeatureKind::Form] {
        for unevaluated in [false, true] {
            let mut flagged = scope(STREAM, kind.clone(), 7);
            let mut flags = tail_flags([false; 2], true, false);
            flags.unevaluated = unevaluated;
            flagged.tail_flags = Some(flags);
            let (documents, losses) = documents(&[flagged], &timelines, &[]);
            assert_eq!(
                documents[""].features[0].suppressed,
                Some(Dimension::Literal(false)),
                "{kind:?}"
            );
            let assumed = |code: F3dLossCode| losses.iter().any(|loss| loss.code == code.kind());
            assert!(
                !assumed(F3dLossCode::FeatureNoResultActiveAssumed),
                "{kind:?}"
            );
            assert_eq!(
                assumed(F3dLossCode::FeatureUnevaluatedStateAssumed),
                unevaluated,
                "{kind:?}"
            );
        }
    }
}

/// A rolled-back item that holds no state is active with either no-result
/// flag (f3d.md §3.1, "In every form, the state bytes"), and charges no
/// assumption.
#[test]
fn a_rolled_back_item_with_either_no_result_flag_is_active_without_a_loss() {
    for no_result in [false, true] {
        let mut rolled = scope(STREAM, DesignFeatureKind::Extrude, 8);
        rolled.tail_flags = Some(tail_flags([false; 2], no_result, true));
        let timelines = [timeline(STREAM, 0, &[7]), timeline(STREAM, 1, &[8])];
        let (documents, losses) = documents(&[rolled], &timelines, &[]);
        let [_, rolled] = documents[""].features.as_slice() else {
            panic!("two features")
        };
        assert_eq!(
            rolled.suppressed,
            Some(Dimension::Literal(false)),
            "no-result {no_result}"
        );
        assert!(
            losses.iter().all(|loss| {
                loss.code != crate::loss::F3dLossCode::FeatureNoResultActiveAssumed.kind()
            }),
            "no-result {no_result}: {losses:#?}"
        );
    }
}

/// A Thread item whose scope stores the companion tail takes its suppression
/// from the companion suppression flag, with and without an authored order.
#[test]
fn an_item_takes_its_suppression_from_its_thread_companion_flag() {
    for ordered in [false, true] {
        for suppressed in [false, true] {
            let mut thread = scope(STREAM, DesignFeatureKind::Thread, 7);
            thread.companion_suppressed = Some(Located {
                value: suppressed,
                offset: thread.feature_ordinal_offset() + 62,
            });
            let timelines = if ordered {
                vec![timeline(STREAM, 0, &[7, 8])]
            } else {
                vec![timeline(STREAM, 0, &[7]), timeline(STREAM, 1, &[8])]
            };
            let (documents, _) = documents(&[thread], &timelines, &[]);
            let [thread, other] = documents[""].features.as_slice() else {
                panic!("two features")
            };
            assert_eq!(
                thread.suppressed,
                Some(Dimension::Literal(suppressed)),
                "suppressed {suppressed}, ordered {ordered}"
            );
            assert_eq!(other.suppressed, None);
        }
    }
}

/// The thread companion of a Hole takes a position after the Hole. An item
/// after it that forms no scope takes neither the companion nor the scope
/// that stands one position before it.
#[test]
fn an_item_after_a_hole_with_a_thread_companion_takes_no_feature_of_another_record() {
    use crate::records::feature::thread::{
        DesignThreadAngle, DesignThreadConstruction, DesignThreadDiameters, DesignThreadForm,
        DesignThreadNominalSize,
    };

    let hole = scope(STREAM, DesignFeatureKind::Hole, 10);
    let mut thread = scope(STREAM, DesignFeatureKind::Thread, 12);
    let crate::records::feature::scope::DesignScopePayloadMut::Thread(slot) = thread.payload_mut()
    else {
        panic!("thread payload")
    };
    *slot = Some(DesignThreadConstruction {
        angle: DesignThreadAngle::SIXTY,
        form: DesignThreadForm::Compact(Some(Located {
            value: std::num::NonZeroU32::new(10).unwrap(),
            offset: 0,
        })),
        class: cadmpeg_core::text::NonBlankString::new("6H").unwrap(),
        designation_offset: 0,
        designation: cadmpeg_core::text::NonBlankString::new("M3x0.5").unwrap(),
        nominal_size: DesignThreadNominalSize::try_from("3.0".to_owned()).unwrap(),
        profile: cadmpeg_core::text::NonBlankString::new("ISO Metric profile").unwrap(),
        pitch: cadmpeg_ir::scalar::PositiveReal::new(0.05).unwrap(),
        face_group_record_indices: vec![15],
        diameters: DesignThreadDiameters::new(0.3086, 0.2529, 0.2743).unwrap(),
        modeled: true,
        full_length: None,
        extended: None,
    });
    let sketch = scope(STREAM, DesignFeatureKind::Sketch, 20);
    let scopes = [hole, thread, sketch];
    let (documents, _) = documents(&scopes, &[timeline(STREAM, 0, &[10, 30, 20, 40])], &[]);
    let native_refs = documents[""]
        .features
        .iter()
        .map(|feature| feature.native_ref.as_ref().unwrap().as_str())
        .collect::<Vec<_>>();
    let timeline = timeline(STREAM, 0, &[]);
    assert_eq!(
        native_refs,
        [
            scopes[0].id.as_str(),
            timeline.id(),
            scopes[2].id.as_str(),
            timeline.id(),
        ]
    );
}
