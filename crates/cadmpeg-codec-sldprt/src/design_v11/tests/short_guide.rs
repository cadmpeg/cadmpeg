// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::selection::{PickTarget, Picks};

use super::noted;
use super::operations::loft_from;
use super::operations::sketch_sections;
use crate::loss::SldprtLossCode;

#[test]
fn a_long_section_loft_with_a_short_profile_guide_states_both_assumed_forms() {
    for guide in [
        crate::resolved_features::lofts::tests::ShortGuide::Tail,
        crate::resolved_features::lofts::tests::ShortGuide::Source,
    ] {
        loft_parsed(guide, |loft, feature, typed| {
            assert_eq!(sketch_sections(loft), 2);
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
    loft_from(
        |native| {
            let record = |name: &str| {
                native
                    .feature_histories
                    .iter()
                    .flat_map(|history| &history.features)
                    .find(|record| record.name == name)
                    .unwrap()
            };
            let sketch = record("Sketch1").source_value().expect("sketch source");
            let operands =
                crate::resolved_features::lofts::tests::operands_long_sections_short_guide(
                    &native.feature_histories,
                    record("Loft1"),
                    sketch,
                    guide,
                );
            assert!(operands.short_form);
            operands
        },
        check,
    );
}
