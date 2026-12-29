// SPDX-License-Identifier: Apache-2.0
//! Variable fillet midpoints and the flattened historical binding.

use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::refusal::{refusal, states_the_key};

#[test]
fn the_flattened_historical_binding_names_the_null_key_it_refuses() {
    #[derive(serde::Deserialize)]
    struct Probe {
        #[serde(flatten, deserialize_with = "super::deserialize_historical_binding")]
        binding: Option<super::HistoricalBinding>,
    }
    for key in ["historical_entity_kind", "historical_entity_ref"] {
        states_the_key(key, &refusal::<Probe>(key));
    }
    let absent: Probe = json::from_value(cadmpeg_core::json!({})).unwrap();
    assert!(absent.binding.is_none());
}
