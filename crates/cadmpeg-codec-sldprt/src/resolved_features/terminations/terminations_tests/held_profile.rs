//! An extrusion whose block holds its profile sketch ahead of its end spec.

use super::terminations_past_a_child;

#[test]
fn extrusion_termination_passes_the_held_profile_where_no_end_spec_precedes_it() {
    let histories = terminations_past_a_child("profile", "moProfileFeature_c");

    assert_eq!(
        histories[0].features[0].properties.get("EndCondition"),
        Some(&"ThroughAll".to_string())
    );
}
