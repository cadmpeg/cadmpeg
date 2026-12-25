// SPDX-License-Identifier: Apache-2.0

use super::{component_features, model_reference};
use crate::test_support::{legacy_assembly, legacy_persistence};

#[test]
fn a_model_reference_names_a_model_or_an_instance_of_its_family() {
    assert_eq!(model_reference("BRACKET"), ("BRACKET", "BRACKET", None));
    assert_eq!(
        model_reference("LONG<BRACKET>"),
        ("BRACKET", "BRACKET", Some("LONG"))
    );
    assert_eq!(
        model_reference("SHORT<LONG<BRACKET>>"),
        ("SHORT", "LONG<BRACKET>", None)
    );
    for reference in ["<BRACKET>", "LONG<>", "LONG<BRACKET"] {
        assert_eq!(model_reference(reference), (reference, reference, None));
    }
}

#[test]
fn a_solid_root_holds_the_features_where_no_feature_root_exists() {
    let text = legacy_assembly::body(&[legacy_assembly::Component::BRACKET]);
    for (root, found) in [("Solid", true), ("Sld_Other", false)] {
        let text = text.replace("@Sld_Features ", &format!("@{root} "));
        let features = component_features(&legacy_persistence(text.as_bytes()));
        assert_eq!(
            features.map(|features| features.members.len()),
            found.then_some(1)
        );
    }
}
