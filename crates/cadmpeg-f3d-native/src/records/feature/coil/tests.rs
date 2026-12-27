// SPDX-License-Identifier: Apache-2.0
//! Absence spellings of the flattened coil-record readers.

#[test]
fn a_flattened_coil_reader_names_the_null_key_it_refuses() {
    use cadmpeg_test_support::refusal::refusal;

    #[derive(serde::Deserialize)]
    struct Secondary {
        #[serde(
            flatten,
            deserialize_with = "super::deserialize_coil_secondary_identity"
        )]
        #[allow(dead_code)]
        value: Option<crate::records::identity::DesignSecondaryIdentity<u64>>,
    }
    #[derive(serde::Deserialize)]
    struct Design {
        #[serde(flatten, deserialize_with = "super::deserialize_coil_recipe_design")]
        #[allow(dead_code)]
        value: Option<crate::records::recipes::ConstructionRecipeDesign<String>>,
    }

    let refusals = [
        (
            "secondary_identity",
            refusal::<Secondary>("secondary_identity"),
        ),
        (
            "curve_secondary_identity",
            refusal::<Secondary>("curve_secondary_identity"),
        ),
        ("design_id", refusal::<Design>("design_id")),
        ("design_selector", refusal::<Design>("design_selector")),
    ];
    for (key, message) in refusals {
        assert!(
            message.starts_with(&format!("{key}: ")),
            "the refusal of a null {key} states {message}"
        );
        assert!(
            message.contains("it does not state null"),
            "the refusal of a null {key} states {message}"
        );
    }
}
