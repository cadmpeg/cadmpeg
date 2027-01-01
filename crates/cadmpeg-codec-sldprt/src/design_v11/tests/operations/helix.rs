// SPDX-License-Identifier: Apache-2.0

use crate::test_support::carchive::walk_of;
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ids::{ParameterId, SketchEntityId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::surface::CurveDefinition;
use cadmpeg_ir::design::ops::swept::{Helix, HelixLaw, HelixShape};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_test_support::ids::mint;

use super::super::dressup::unread;
use super::super::{objects, part_with_history, timeline_feature};
use super::bare;

#[test]
fn a_helix_names_the_circle_of_its_input_sketch() {
    let ir = part_with_history(
        br#"<Keywords Name="Block">
        <Feature Name="Front" id="2"/><Feature Name="Top" id="3"/><Feature Name="Right" id="4"/>
        <Sketch Name="Origin" Type="OriginProfileFeature" id="106"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="8">
            <Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension>
            <Dimension Name="D3">&lt;MOD-DIAM&gt;10</Dimension>
        </Sketch>
        <Feature Name="Coil" id="9"><Dimension Name="D3">20mm</Dimension><Dimension Name="D4">2mm</Dimension><Dimension Name="D5">10</Dimension><Dimension Name="D7">90deg</Dimension></Feature>
        <Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="D1">10</Dimension></Extrusion>
    </Keywords>"#,
        &[
            ("moRefPlane_c", "Front", 2),
            ("moRefPlane_c", "Top", 3),
            ("moRefPlane_c", "Right", 4),
            ("moOriginProfileFeature_c", "Origin", 106),
            ("moProfileFeature_c", "Sketch1", 8),
            ("moHelix_c", "Coil", 9),
            ("moExtrusion_c", "Boss", 7),
        ],
    );
    let (ir, read) = super::super::state_zero::read_fixture_for(ir);
    let mut native = crate::test_support::native::sldprt_native(&ir);
    let hole = mint::<SketchEntityId>("sldprt:model:sketch-entity#test:hole");
    let mut two_circles = read.clone();
    let second = two_circles
        .sketch_entities
        .iter()
        .find(|entity| entity.id() == &hole)
        .unwrap()
        .clone();
    two_circles
        .sketch_entities
        .push(crate::design_read::sketches::SketchEntity::new(
            mint::<SketchEntityId>("sldprt:model:sketch-entity#test:second"),
            second.sketch.clone(),
            second.geometry.clone(),
        ));

    let picked = |native: &crate::native::SldprtNative, read: &crate::design_read::DesignRead| {
        let objects = objects(&native.feature_histories, &native.feature_input_lanes);
        let (timeline, _, typed) =
            super::super::typed_timeline_with_read(&ir, native, None, objects, read);
        let feature = timeline_feature(&timeline, "Coil");
        let Operation::Curve(curve) = &feature.definition.operation else {
            panic!("curve")
        };
        let CurveDefinition::Helix(helix) = &curve.definition else {
            panic!("helix")
        };
        assert!(helix.placement.resolved.is_none());
        let [input] = helix.placement.inputs.as_slice() else {
            panic!("one input")
        };
        let Some(InputReference::Picks(selection)) = &input.reference else {
            panic!("picks")
        };
        let targets = match &selection.picks {
            Picks::Named(picks) => picks
                .as_slice()
                .iter()
                .map(|pick| pick.target.clone())
                .collect(),
            Picks::Unread => Vec::new(),
            other @ Picks::Rule { .. } => panic!("{other:?}"),
        };
        assert!(unread(feature, &typed).contains("the frame of a helix"));
        targets
    };

    assert_eq!(picked(&native, &read), Vec::new());
    native.feature_histories[0]
        .features
        .iter_mut()
        .find(|record| record.name == "Coil")
        .unwrap()
        .properties
        .insert(cadmpeg_core::nonblank_literal!("Profile"), "8".into());
    assert_eq!(picked(&native, &read), vec![PickTarget::SketchEntity(hole)]);
    let [PickTarget::Sketch(_)] = picked(&native, &two_circles).as_slice() else {
        panic!("sketch")
    };
}

fn law(
    dimensions: &[(&str, &str)],
    check: impl FnOnce(&HelixLaw, Vec<&str>, &dyn Fn(&str) -> ParameterId),
) {
    bare("moHelix_c", dimensions, |operation, id| {
        let Operation::Curve(curve) = operation else {
            panic!("curve")
        };
        let CurveDefinition::Helix(Helix {
            shape: HelixShape::Helix { law: Some(law), .. },
            ..
        }) = &curve.definition
        else {
            panic!("helix")
        };
        let kept = curve.native_options.keys().map(CodecName::as_str).collect();
        check(law, kept, id);
    });
}

#[test]
fn a_renamed_dimension_that_is_the_height_over_the_turns_is_the_pitch() {
    let named = |pitch| [("D3", "20mm"), ("Lead", pitch), ("D5", "10"), ("D7", "90°")];
    law(&named("2mm"), |law, kept, id| {
        let expected = HelixLaw::PitchTurns {
            pitch: Some(Dimension::Parameter(id("Lead"))),
            turns: Some(Dimension::Parameter(id("D5"))),
        };
        assert_eq!(*law, expected);
        assert_eq!(kept, ["sldprt:D3"]);
    });
    law(&named("3mm"), |law, kept, _| {
        assert!(matches!(law, HelixLaw::HeightTurns { .. }));
        assert!(kept.is_empty());
    });
}

#[test]
fn a_height_that_the_pitch_and_the_turns_state_is_kept_as_an_option() {
    let sizes = |height| [("D3", height), ("D4", "2mm"), ("D5", "10")];
    law(&sizes("20mm"), |_, kept, _| assert_eq!(kept, ["sldprt:D3"]));
    law(&sizes("21mm"), |_, kept, _| assert!(kept.is_empty()));
}

/// A bare number without a stored value has no kind of its own. As the turns of a
/// helix it is a number without a unit.
#[test]
fn the_turns_of_a_helix_take_the_number_that_their_dimension_shows() {
    use cadmpeg_ir::design::parameter::ParameterValue;
    let sizes = [("D4", "2mm"), ("D5", "8.25"), ("D7", "90°")];
    law(&sizes, |law, _, id| {
        let expected = HelixLaw::PitchTurns {
            pitch: Some(Dimension::Parameter(id("D4"))),
            turns: Some(Dimension::Parameter(id("D5"))),
        };
        assert_eq!(*law, expected);
    });
    let keywords = br#"<Keywords Name="Part"><Feature Name="Coil" id="9"><Dimension Name="D4">2mm</Dimension><Dimension Name="D5">8.25</Dimension><Dimension Name="D7">90&#176;</Dimension></Feature></Keywords>"#;
    let ir = part_with_history(keywords, &[("moHelix_c", "Coil", 9)]);
    let mut parameters = ir.design.parameters.iter();
    let turns = parameters.find(|parameter| {
        parameter
            .name
            .as_ref()
            .is_some_and(|name| name.as_str() == "D5")
    });
    let value = turns.expect("the turns").value.as_ref();
    assert!(matches!(value, Some(ParameterValue::Number(turns)) if turns.get() == 8.25));
}

/// A helix without a fitted curve advances and turns as its words state, about
/// the axis of its circle. Its start angle turns from the x axis of the sketch.
#[test]
fn the_words_of_a_helix_give_its_frame_where_no_curve_fits() {
    use crate::carchive::reader::HelixWords;
    use crate::loss::SldprtLossCode;
    use crate::resolved_features::profiles::ExactProfiles;
    use crate::resolved_features::scalars::FeatureObjects;
    use cadmpeg_ir::design::options::Hand;
    use cadmpeg_ir::math::Vector3;

    let ir = part_with_history(
        br#"<Keywords Name="Block">
        <Sketch Name="Sketch1" Type="ProfileFeature" id="8">
            <Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension>
            <Dimension Name="D3">&lt;MOD-DIAM&gt;10</Dimension>
        </Sketch>
        <Feature Name="Coil" id="9" Profile="8"><Dimension Name="D3">20mm</Dimension><Dimension Name="D4">2mm</Dimension><Dimension Name="D5">10</Dimension><Dimension Name="D7">90deg</Dimension></Feature>
        <Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="D1">10</Dimension></Extrusion>
    </Keywords>"#,
        &[
            ("moProfileFeature_c", "Sketch1", 8),
            ("moExtrusion_c", "Boss", 7),
            ("moHelix_c", "Coil", 9),
        ],
    );
    let (ir, read) = super::super::state_zero::read_fixture_for(ir);
    let mut native = crate::test_support::native::sldprt_native(&ir);
    let bent = [0.0, 1.0, 4.0, 9.0, 16.0, 25.0, 36.0].map(|height| [height, 0.0, height * height]);
    let bent = crate::test_support::parasolid::construction_curve::stream(&bent);
    let curve = crate::parasolid::control_vertices::construction_curve(&bent);
    assert!(curve.unwrap().is_some());
    for (stores_a_curve, along_normal, clockwise, hand) in [
        (false, true, true, Hand::Left),
        (false, true, false, Hand::Right),
        (false, false, true, Hand::Right),
        (false, false, false, Hand::Left),
        (true, true, true, Hand::Left),
    ] {
        if stores_a_curve {
            let lane = &mut native.feature_input_lanes[0];
            let mut payload = lane.native_payload.to_vec();
            payload.extend(&bent);
            lane.native_payload = payload.into();
        }
        let lane = &native.feature_input_lanes[0];
        let histories = &native.feature_histories;
        let mut records = histories.iter().flat_map(|history| &history.features);
        let coil = records.find(|record| record.name == "Coil").unwrap();
        let object = FeatureObjects::new(histories, lane).span(coil).unwrap();
        assert_eq!(lane.native_payload[object].ends_with(&bent), stores_a_curve);
        let words = HelixWords {
            feature: 9,
            along_normal,
            clockwise,
            pitch_m: 0.002,
        };
        let mut exact = ExactProfiles::default();
        walk_of(&mut exact, &lane.id).helices = vec![words];
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, typed) =
            super::super::typed_timeline_with_read(&ir, &native, None, objects, &read);
        let feature = timeline_feature(&timeline, "Coil");
        let Operation::Curve(curve) = &feature.definition.operation else {
            panic!("curve")
        };
        let CurveDefinition::Helix(helix) = &curve.definition else {
            panic!("helix")
        };
        assert_eq!(helix.hand, Some(Dimension::Literal(hand)));
        let frame = helix.placement.resolved.as_ref().unwrap();
        // The normal of the sketch is y, and its y axis is -z.
        let sense = if along_normal { 1.0 } else { -1.0 };
        assert_eq!(Vector3::from(frame.z_axis), Vector3::new(0.0, sense, 0.0));
        assert!((Vector3::from(frame.y_axis).z + 1.0).abs() < 1.0e-12);
        let assumed = SldprtLossCode::DesignHelixFrameAssumed.kind();
        let named = typed.operations.iter().find(|note| note.code == assumed);
        assert_eq!(named.unwrap().entity.as_deref(), Some(feature.id.as_str()));
        let mut notes = typed.operations.iter();
        assert!(!notes.any(|note| note.message.contains("the frame of a helix")));
    }
}
