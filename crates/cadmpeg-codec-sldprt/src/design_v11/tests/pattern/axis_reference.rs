// SPDX-License-Identifier: Apache-2.0
//! What the axis reference of a circular pattern names.

use super::*;

/// An axis reference that the walk resolves to a datum picks the datum. A
/// datum that the document does not hold leaves the native reference.
#[test]
fn a_circular_axis_picks_the_datum_that_its_reference_names() {
    // Feature 8 is the datum plane where `plane_source` holds, else a sketch.
    for (source, plane_source, known) in [(8, true, true), (8, false, false), (999, true, false)] {
        let stored = Stored {
            plane_source,
            axis: Some([0.01, 0.0, 0.005, 0.0, 0.0, 0.0, 1.0]),
            axis_reference: Some(88),
            axis_entity: Some(WalkedEntity::Datum(source)),
            ..Stored::default()
        };
        let dimensions = [("D1", "6"), ("D3", "360°")];
        pattern("moCirPattern_c", &dimensions, stored, |pattern, _, _| {
            let PatternLayout::Circular(layout) = &pattern.layout else {
                panic!("the layout is circular");
            };
            let [input] = &layout.axis.inputs[..] else {
                panic!("the axis has one input");
            };
            let Some(InputReference::Picks(selection)) = &input.reference else {
                panic!("the axis picks its reference");
            };
            let Picks::Named(picks) = &selection.picks else {
                panic!("the pick is named");
            };
            let datum = matches!(picks.as_slice()[0].target, PickTarget::Datum { .. });
            assert_eq!(datum, known);
            assert_eq!(picks.as_slice()[0].native.is_none(), known);
        });
    }
}

/// An axis reference on a line of a sketch picks that line. A line that the
/// sketch does not have leaves the native reference.
#[test]
fn a_circular_axis_picks_the_sketch_line_that_its_reference_holds() {
    let ir = part_with_history(
        br#"<Keywords Name="Part">
            <Sketch Name="Sketch1" Type="ProfileFeature" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch>
            <Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="D1">10</Dimension></Extrusion>
            <Feature Name="Pattern1" id="30"><Dimension Name="D1">6</Dimension><Dimension Name="D3">360deg</Dimension></Feature>
        </Keywords>"#,
        &[
            ("moProfileFeature_c", "Sketch1", 8),
            ("moExtrusion_c", "Boss", 7),
            ("moCirPattern_c", "Pattern1", 30),
        ],
    );
    let (ir, read) = super::super::state_zero::read_fixture_for(ir);
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    for (length, known) in [(0.05, true), (0.04, false)] {
        let line = [length, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        let list = SeedList {
            at: 40,
            pattern: Some("Pattern1".into()),
            seeds: Vec::new(),
            parameters: Vec::new(),
            axis: Some((line, 0)),
            body_sources: None,
            body_carrier: None,
            axis_line: true,
            axis_reference: Some(88),
            directions: [None, None],
            axis_entity: None,
            mirror_plane: None,
            reverse: None,
            other_sources: false,
        };
        let walked = WalkedPatterns::from([(lane.id.clone(), vec![list])]);
        let exact = sketch_lines::exact(lane, &[line]);
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.patterns = &walked;
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, _) =
            super::super::typed_timeline_with_read(&ir, &native, None, objects, &read);
        let feature = timeline_feature(&timeline, "Pattern1");
        let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
            panic!("expected pattern")
        };
        let PatternLayout::Circular(layout) = &pattern.layout else {
            panic!("the layout is circular");
        };
        let (_, line, _) = built_line(&layout.axis);
        let named = line.inputs.iter().any(|input| {
            matches!(&input.reference, Some(InputReference::Picks(selection))
                if matches!(&selection.picks, Picks::Named(picks)
                    if matches!(picks.as_slice()[0].target, PickTarget::SketchEntity(_))))
        });
        assert_eq!(named, known);
    }
}
