// SPDX-License-Identifier: Apache-2.0
use super::*;

fn body_pattern(version: u8, second: bool) -> PmDcPatternFeature {
    let original = pattern(version, second);
    let mut source = (*original).clone();
    source.participants = reference_list(&[]);
    source.property_slots[6] = reference(99);
    source.property_slots[9] = reference(0);
    source.property_slots[10] = reference(86);
    Located::new(source, original.identity.type_id.clone(), segment(), 20)
}

fn mode_property(properties: &mut Vec<PmDcFeatureProperty>) {
    properties.push(test_property(
        98,
        PmDcFeaturePropertyKind::Boolean {
            name: String::new(),
            name_value: 0,
            value: true,
        },
    ));
}

#[test]
fn rectangular_body_pattern_uses_one_local_seed_and_the_same_body_result() {
    for version in [19, 25, 28, 29, 30, 31] {
        for second in [false, true] {
            let feature = project_fixture(&body_pattern(version, second), |_, _, properties| {
                mode_property(properties);
            })
            .expect("fixed-spacing body pattern");
            let Operation::Pattern { seeds, .. } = feature else {
                panic!("pattern")
            };
            let [Seed::Bodies(body)] = seeds.as_slice() else {
                panic!("body seed")
            };
            let BodyDecision::Local { names, native } = &body.decision else {
                panic!("local selection")
            };
            assert_eq!(
                names,
                &[test_property(
                    95,
                    PmDcFeaturePropertyKind::SurfaceBody { body: reference(0) }
                )
                .id()]
            );
            assert_eq!(
                native,
                &test_property(
                    85,
                    PmDcFeaturePropertyKind::SurfaceBody { body: reference(0) }
                )
                .id()
            );
        }
    }
}

#[test]
fn rectangular_body_seed_missing_join_stays_local_with_one_body_selection_loss() {
    let feature = project_fixture(&body_pattern(19, false), |_, _, properties| {
        mode_property(properties);
    })
    .expect("body pattern");
    let operations = std::collections::BTreeMap::from([("pattern".to_owned(), feature)]);
    let losses =
        super::super::super::body_selection::native_losses(&[], &operations, &HashMap::new());
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code.local_code(), "feature.body-selection-native");
}
