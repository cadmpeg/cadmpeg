// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::selection::{PickTarget, Picks};

use super::{noted, objects, part_with_history, timeline_feature, typed_timeline_with_read};
use crate::loss::SldprtLossCode;

#[test]
fn a_long_section_loft_with_a_short_profile_guide_states_both_assumed_forms() {
    for guide in [
        crate::resolved_features::lofts::tests::ShortGuide::Tail,
        crate::resolved_features::lofts::tests::ShortGuide::Source,
    ] {
        loft_parsed(guide, |loft, feature, typed| {
            assert_eq!(named_sketch_sections(loft), 2);
            assert!(matches!(
                &loft.guides[0].path.picks,
                Picks::Named(picks)
                    if matches!(picks.as_slice(), [pick] if matches!(pick.target, PickTarget::Sketch(_)))
            ));
            let form = noted(
                &typed.operations,
                SldprtLossCode::FeatureComponentSourceFormAssumed,
            )
            .expect("the short guide form is named");
            assert_eq!(
                form.message,
                format!(
                    "{feature} reads a section or a guide through a component source record at child prefix +41, a section tail or a guide tail of eight zero bytes, the component-reference tail, or the header-word source placement.",
                    feature = feature.id
                )
            );
            let profile = noted(
                &typed.operations,
                SldprtLossCode::FeatureLoftGuideProfileAssumed,
            )
            .expect("the profile guide is named");
            assert_eq!(
                profile.message,
                format!(
                    "{feature} names a loft guide from a component profile source.",
                    feature = feature.id
                )
            );
        });
    }
}

fn named_sketch_sections(loft: &cadmpeg_ir::design::ops::swept::Loft) -> usize {
    loft.sections
        .iter()
        .filter(|section| {
            matches!(&section.form,
                cadmpeg_ir::design::ops::swept::SectionForm::Profile(profile)
                    if matches!(&profile.picks, Picks::Named(picks)
                        if matches!(picks.as_slice(), [pick] if matches!(pick.target, PickTarget::Sketch(_)))))
        })
        .count()
}

/// A loft whose lanes store long sections and one short profile guide of
/// `guide`, read by the operand parser.
fn loft_parsed(
    guide: crate::resolved_features::lofts::tests::ShortGuide,
    check: impl FnOnce(
        &cadmpeg_ir::design::ops::swept::Loft,
        &cadmpeg_ir::design::feature::Feature,
        &super::super::typed::Typed<'_>,
    ),
) {
    let ir = part_with_history(
        br#"<Keywords Name="Block">
        <Feature Name="Front" id="2"/><Feature Name="Top" id="3"/><Feature Name="Right" id="4"/>
        <Sketch Name="Origin" Type="OriginProfileFeature" id="106"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="8">
            <Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension>
            <Dimension Name="D3">&lt;MOD-DIAM&gt;10</Dimension>
        </Sketch>
        <Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="D1">10</Dimension></Extrusion>
        <Feature Name="Loft1" id="9"/>
        </Keywords>"#,
        &[
            ("moRefPlane_c", "Front", 2),
            ("moRefPlane_c", "Top", 3),
            ("moRefPlane_c", "Right", 4),
            ("moOriginProfileFeature_c", "Origin", 106),
            ("moProfileFeature_c", "Sketch1", 8),
            ("moExtrusion_c", "Boss", 7),
            ("moBlend_c", "Loft1", 9),
        ],
    );
    let (ir, read) = super::state_zero::read_fixture_for(ir);
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let record = |name: &str| {
        native
            .feature_histories
            .iter()
            .flat_map(|history| &history.features)
            .find(|record| record.name == name)
            .unwrap()
    };
    let sketch = record("Sketch1").source_value().expect("sketch source");
    let loft_record = record("Loft1");
    let operands = crate::resolved_features::lofts::tests::operands_long_sections_short_guide(
        &native.feature_histories,
        loft_record,
        sketch,
        guide,
    );
    assert!(operands.short_form);
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.lofts.insert(loft_record.id.clone(), operands);
    let (timeline, _, typed) = typed_timeline_with_read(&ir, &native, None, objects, &read);
    let feature = timeline_feature(&timeline, "Loft1");
    let Operation::Loft(loft) = &feature.definition.operation else {
        panic!("loft")
    };
    check(loft, feature, &typed);
}
