// SPDX-License-Identifier: Apache-2.0
//! What a modeled thread ends at, and whether it cuts its profile or adds it.

use crate::test_support::carchive::walk_of;
use cadmpeg_ir::design::names::TopoName;
use cadmpeg_ir::design::ops::dressup::ThreadLength;
use cadmpeg_ir::design::options::NativeOption;

use super::*;
use crate::carchive::reader::{WalkedThread, WalkedThreadEnd, WalkedThreadMethod};

#[test]
fn a_modeled_thread_ends_at_the_edge_that_its_reference_names() {
    let ir = part_with_history(
        br#"<Keywords Name="Part">
            <Sketch Name="Sketch1" Type="ProfileFeature" id="8"/>
            <Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="D1">10</Dimension></Extrusion>
            <Feature Name="Thread1" id="9"/>
        </Keywords>"#,
        &[
            ("moProfileFeature_c", "Sketch1", 8),
            ("moExtrusion_c", "Boss", 7),
            ("moSweepThread_c", "Thread1", 9),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let edge = |producer: u32| {
        Some(vec![
            vec![81, producer, 3, 0, 1, 0, 0],
            vec![83, producer, 3, 0, 2, u32::MAX, 0],
        ])
    };
    for (lists, known) in [(edge(7), true), (edge(999), false), (None, false)] {
        let thread = WalkedThread {
            name: "Thread1".to_owned(),
            size: "M4x0.7".to_owned(),
            profile: "Metric Die.sldlfp".to_owned(),
            pitch: Some(0.0007),
            axis: [0.0, 0.0, 0.0, 0.0, 0.0, 1.0],
            start: None,
            end: WalkedThreadEnd::Edge(lists),
            method: None,
            face: None,
        };
        let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
        walk_of(&mut exact, &native.feature_input_lanes[0].id).threads = vec![thread];
        let mut objects = super::objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, typed) = super::typed_timeline_with(&ir, &native, None, objects);
        let feature = timeline_feature(&timeline, "Thread1");
        let Operation::Thread(thread) = &feature.definition.operation else {
            panic!("a thread")
        };
        let named = matches!(&thread.spec.length, Some(ThreadLength::ToElement { element, offset: None })
            if matches!(&element.picks, Picks::Named(picks)
                if matches!(picks.as_slice()[0].target, PickTarget::Entity(TopoName::Bounded { .. }))));
        assert_eq!(named, known);
        assert!(matches!(
            thread.spec.pitch,
            Some(Dimension::Literal(value)) if (value.get() - 0.7).abs() < 1e-12
        ));
        let note = noted(&typed.operations, SldprtLossCode::DesignOperandUnread).unwrap();
        assert_eq!(
            note.message.contains("the length of a modeled thread"),
            !known
        );
    }
}

#[test]
fn a_modeled_thread_states_a_known_method_as_a_native_option() {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Thread1" id="9"/></Keywords>"#,
        &[("moSweepThread_c", "Thread1", 9)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    for (method, text) in [
        (Some(WalkedThreadMethod::Cut), Some("cut")),
        (Some(WalkedThreadMethod::Add), Some("add")),
        (None, None),
    ] {
        let thread = WalkedThread {
            name: "Thread1".to_owned(),
            size: "M4x0.7".to_owned(),
            profile: "Metric Die.sldlfp".to_owned(),
            pitch: Some(0.0007),
            axis: [0.0, 0.0, 0.0, 0.0, 0.0, 1.0],
            start: None,
            end: WalkedThreadEnd::Stated,
            method,
            face: None,
        };
        let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
        walk_of(&mut exact, &native.feature_input_lanes[0].id).threads = vec![thread];
        let mut objects = super::objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, typed) = super::typed_timeline_with(&ir, &native, None, objects);
        let feature = timeline_feature(&timeline, "Thread1");
        let Operation::Thread(thread) = &feature.definition.operation else {
            panic!("a thread")
        };
        let name = cadmpeg_ir::codec_name!("sldprt:thread_method");
        assert_eq!(
            thread.native_options.get(&name),
            text.map(NativeOption::text).as_ref()
        );
        let note = noted(&typed.operations, SldprtLossCode::DesignOperandUnread).unwrap();
        assert_eq!(
            note.message.contains("the method of a modeled thread"),
            method.is_none()
        );
    }
}
