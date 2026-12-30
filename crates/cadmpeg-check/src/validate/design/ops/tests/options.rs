// SPDX-License-Identifier: Apache-2.0
//! The two maps of native options of an operation.

use super::*;
use cadmpeg_ir::design::feature::StoredOrigin;

#[test]
fn the_rules_on_an_operations_options_hold_on_a_stored_feature() {
    let key = cadmpeg_ir::codec_name!("fcstd:Fuse");
    let options = |option| BTreeMap::from([(key.clone(), option)]);
    let stored = |native_options, source_settings| {
        with(FeatureOperation::Stored {
            bodies: None,
            tessellations: Vec::new(),
            origin: StoredOrigin::Imported {},
            native_options,
            source_settings,
        })
    };
    let stated = || options(NativeOption::Bool(Dimension::Literal(true)));
    assert_finding(
        &stored(stated(), stated()),
        "design.key-both-native-options-source-settings",
    );
    let bound = || {
        options(NativeOption::List(vec![NativeOption::Bool(
            Dimension::Parameter(id("parameter", "absent")),
        )]))
    };
    let unbound = "design.dimension-binds-no-parameter-design";
    assert_finding(&stored(bound(), BTreeMap::new()), unbound);
    assert_finding(&stored(BTreeMap::new(), bound()), unbound);
    for ir in [
        stored(stated(), BTreeMap::new()),
        stored(BTreeMap::new(), stated()),
    ] {
        assert!(!design_findings(&ir).iter().any(|finding| {
            finding.rule.as_str() == "design.key-both-native-options-source-settings"
                || finding.rule.as_str() == unbound
        }));
    }
}
