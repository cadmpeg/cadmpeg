// SPDX-License-Identifier: Apache-2.0
//! The two maps of native options of an operation.

use super::*;
use crate::design::feature::StoredOrigin;

#[test]
fn a_native_key_is_in_one_map() {
    let option = NativeOption::Bool(Dimension::Literal(true));
    let key = crate::codec_name!("sldprt:flag");
    assert_finding(
        &extruding(|e| {
            e.native_options.insert(key.clone(), option.clone());
            e.source_settings.insert(key.clone(), option.clone());
        }),
        "in both native_options and source_settings",
    );
}

/// The rules on an operation's two maps hold on the maps of a stored
/// feature: no key is in both, and a value binds a parameter of the design.
#[test]
fn the_rules_on_an_operations_options_hold_on_a_stored_feature() {
    let key = crate::codec_name!("fcstd:Fuse");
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
        "in both native_options and source_settings",
    );
    let bound = || {
        options(NativeOption::List(vec![NativeOption::Bool(
            Dimension::Parameter(id("parameter", "absent")),
        )]))
    };
    let unbound = "which is no parameter of the design";
    assert_finding(&stored(bound(), BTreeMap::new()), unbound);
    assert_finding(&stored(BTreeMap::new(), bound()), unbound);
    for ir in [
        stored(stated(), BTreeMap::new()),
        stored(BTreeMap::new(), stated()),
    ] {
        assert!(!design_findings(&ir).iter().any(|finding| {
            finding.message.contains("native_options") || finding.message.contains(unbound)
        }));
    }
}
