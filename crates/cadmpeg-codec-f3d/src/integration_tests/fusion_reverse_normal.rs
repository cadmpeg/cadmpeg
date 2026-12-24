// SPDX-License-Identifier: Apache-2.0
//! Reverse Normal of surface Revolve bodies, and over surface bodies of one
//! component and of several components.

use cadmpeg_ir::DecodeResult;
use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{history_graph, operation, pick_records, rows, wire};

/// A decode whose neutral model and native records validate, and whose
/// Reverse Normal has a complete neutral definition.
fn decoded(bytes: &[u8]) -> DecodeResult {
    let result = crate::test_support::native_fixture::decode_full_valid(bytes);
    let native = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, result.ir()).expect("validate the native namespace")
    });
    assert!(
        !native
            .iter()
            .any(|finding| finding.severity == cadmpeg_ir::report::Severity::Error),
        "{native:#?}"
    );
    assert!(!result.report().losses.iter().any(|loss| {
        loss.code == F3dLossCode::FeatureDefinitionIncomplete.kind()
            && loss.message.contains("Reverse Normal")
    }));
    result
}

/// Checks that the one Reverse Normal selects the output bodies of the
/// Revolves, in Revolve order, and depends on every Revolve.
fn assert_reverse_selects_revolve_bodies(
    result: &DecodeResult,
    bytes: &[u8],
    revolve_count: usize,
) {
    let wire = wire(result.ir());
    let [stated] = reverse_normals(&wire)[..] else {
        panic!("one Reverse Normal");
    };
    assert_eq!(reversed_records(stated).len(), revolve_count);
    let mut revolves = rows(&wire["design"]["features"])
        .iter()
        .filter(|feature| feature["definition"]["operation"]["kind"] == "revolve")
        .collect::<Vec<_>>();
    revolves.sort_by_key(|feature| timeline_position(&wire, feature));
    assert_eq!(revolves.len(), revolve_count);
    let mut native = crate::test_support::native_fixture::f3d_native(result.ir());
    assert!(native
        .asm_histories
        .iter()
        .flat_map(crate::history_records::AsmHistory::states)
        .all(|state| state.transition.is_none()));
    native.asm_histories = crate::test_support::design_facts::source_histories(bytes);
    let graph = history_graph(&native);
    let scope_of = |feature: &Value| {
        native
            .design_parameter_scopes
            .iter()
            .find(|scope| Some(scope.id.as_str()) == feature["native_ref"].as_str())
            .expect("feature scope")
    };
    let reverse = scope_of(stated);
    let selected_slots = reversed_records(stated)
        .iter()
        .map(|records| {
            let [record] = records.as_slice() else {
                panic!("one body operand");
            };
            let operand = native
                .design_body_recipe_operands
                .iter()
                .find(|operand| {
                    operand.scope_record_index == reverse.record_index
                        && u64::from(operand.record_index()) == *record
                        && crate::ids::native_stream(&operand.id)
                            == crate::ids::native_stream(&reverse.id)
                })
                .expect("body operand");
            operand.resolved_body_slot.expect("resolved body slot")
        })
        .collect::<Vec<_>>();
    let inserted_slots = revolves
        .iter()
        .map(|revolve| {
            let scope = scope_of(revolve);
            let history = graph
                .history_id(scope)
                .and_then(|id| native.asm_histories.iter().find(|history| history.id == id))
                .expect("revolve history");
            let state = history
                .states()
                .iter()
                .find(|state| Some(state.state_id) == scope.history_state_id())
                .expect("revolve state");
            let [slot] = state
                .transition
                .as_ref()
                .expect("transition")
                .topology
                .bodies
                .inserted
                .as_slice()
            else {
                panic!("one inserted body");
            };
            *slot
        })
        .collect::<Vec<_>>();
    assert_eq!(selected_slots, inserted_slots);
    let produced = revolves
        .iter()
        .flat_map(|revolve| scope_of(revolve).output_bodies.iter().cloned())
        .collect::<Vec<_>>();
    assert_eq!(produced.len(), revolve_count);
    assert_eq!(reverse.output_bodies, produced);
    let dependencies = crate::history::body_producers::read(&native, &graph, reverse);
    for revolve in revolves {
        let scope = scope_of(revolve);
        assert!(dependencies.iter().any(|producer| producer.id == scope.id));
    }
}

#[test]
fn a_reverse_normal_of_one_revolved_body_selects_that_body() {
    // Fusion: Revolve1 of a closed rectangle as a surface body, then Reverse
    // Normal1 of Body1. One surface body of four faces.
    let bytes = include_bytes!("../../../../corpus/f3d/reverse_normal_revolve.f3d");
    let decoded = decoded(bytes);
    assert_reverse_selects_revolve_bodies(&decoded, bytes, 1);
}

#[test]
fn a_reverse_normal_of_two_revolved_bodies_selects_both_bodies() {
    // Fusion: Revolve1 and Revolve2 each make one surface body, then Reverse
    // Normal1 of Body1 and Body2. Two surface bodies of eight faces.
    let bytes = include_bytes!("../../../../corpus/f3d/reverse_normal_two_revolves.f3d");
    let decoded = decoded(bytes);
    assert_reverse_selects_revolve_bodies(&decoded, bytes, 2);
}

/// The IR of a corpus file as JSON, and whether the report charges
/// `history.body-recipe-history-inferred`, after checking that the neutral
/// model validates.
fn decoded_with_inferred_history(bytes: &[u8]) -> (Value, bool) {
    let result = crate::test_support::native_fixture::decode_full(bytes);
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let inferred = result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::HistoricalBodyRecipeHistoryInferred.kind());
    (
        cadmpeg_core::serde_erase::json::to_value(result.ir())
            .expect("serialize the decoded document"),
        inferred,
    )
}

/// The Reverse Normal features of the design, in timeline order.
fn reverse_normals(ir: &Value) -> Vec<&Value> {
    let features = rows(&ir["design"]["features"])
        .iter()
        .filter(|feature| feature["name"] == "Reverse Normal1")
        .collect::<Vec<_>>();
    let mut positions = features
        .iter()
        .map(|feature| timeline_position(ir, feature))
        .zip(features.iter().copied())
        .collect::<Vec<_>>();
    positions.sort_by_key(|(position, _)| *position);
    positions.into_iter().map(|(_, feature)| feature).collect()
}

/// The position of `feature` among the members of the one timeline.
fn timeline_position(ir: &Value, feature: &Value) -> usize {
    let [timeline] = rows(&ir["design"]["containers"]) else {
        panic!("one timeline");
    };
    rows(&timeline["value"]["members"])
        .iter()
        .position(|member| member["value"] == feature["id"])
        .expect("a timeline member")
}

/// The record of each body that a Reverse Normal feature reverses.
fn reversed_records(feature: &Value) -> Vec<Vec<u64>> {
    pick_records(&operation(feature, "reverse_bodies")["bodies"])
}

#[test]
fn a_reverse_normal_of_one_component_reverses_both_of_its_bodies() {
    let (ir, inferred) = decoded_with_inferred_history(include_bytes!(
        "../../../../corpus/f3d/reverse_normal_two_bodies.f3d"
    ));
    let operations = ir["native"]["f3d"]["design_parameter_scopes"]
        .as_array()
        .expect("scopes")
        .iter()
        .map(|scope| &scope["reverse_normal_operation"])
        .filter(|operation| !operation.is_null())
        .collect::<Vec<_>>();
    assert!(!inferred);
    assert_eq!(operations.len(), 1);
    assert!(operations[0]["link"].is_null(), "{}", operations[0]);
    let features = reverse_normals(&ir);
    assert_eq!(features.len(), 1);
    assert_eq!(reversed_records(features[0]).len(), 2);
}

#[test]
fn each_linked_scope_of_a_two_component_reverse_normal_reverses_its_own_body() {
    let (ir, inferred) = decoded_with_inferred_history(include_bytes!(
        "../../../../corpus/f3d/reverse_normal_two_components.f3d"
    ));
    // Both histories store the state pair of the two scopes. The body link of
    // each recipe names a body of the history of its candidate faces.
    assert!(!inferred);
    let linked = ir["native"]["f3d"]["design_parameter_scopes"]
        .as_array()
        .expect("scopes")
        .iter()
        .filter(|scope| scope["reverse_normal_operation"]["link"].is_object())
        .collect::<Vec<_>>();
    let links = linked
        .iter()
        .filter_map(|scope| scope["reverse_normal_operation"]["link"]["value"].as_str())
        .collect::<Vec<_>>();
    assert_eq!(links.len(), 2);
    assert_eq!(links[0], links[1]);
    for field in ["history_state_id", "previous_history_state_id"] {
        assert!(linked[0][field].is_i64(), "{field}");
        assert_eq!(linked[0][field], linked[1][field], "{field}");
    }
    assert_ne!(links[0], "00000000-0000-0000-0000-000000000000");
    let features = reverse_normals(&ir);
    assert_eq!(features.len(), 2);
    assert_eq!(
        timeline_position(&ir, features[1]),
        timeline_position(&ir, features[0]) + 1
    );
    assert_ne!(features[0]["component"], features[1]["component"]);
    let model_bodies = ir["geometry"]["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|body| body["id"].as_str())
        .collect::<std::collections::HashSet<_>>();
    let mut reversed = std::collections::HashSet::new();
    for feature in features {
        let records = reversed_records(feature);
        assert_eq!(records.len(), 1, "{feature}");
        let scope = linked
            .iter()
            .find(|scope| scope["id"] == feature["native_ref"])
            .expect("feature scope");
        let bodies = scope["output_bodies"].as_array().expect("output bodies");
        let [body] = bodies.as_slice() else {
            panic!("one reversed body")
        };
        let body = body.as_str().unwrap();
        assert!(model_bodies.contains(body), "{body}");
        assert!(reversed.insert(body), "{body}");
    }
}

#[test]
fn each_component_of_a_linked_reverse_normal_reverses_its_own_bodies() {
    // Two bodies in the first component and one in the second; three
    // components with one body each.
    for (bytes, counts) in [
        (
            &include_bytes!("../../../../corpus/f3d/reverse_normal_two_plus_one.f3d")[..],
            &[2, 1][..],
        ),
        (
            &include_bytes!("../../../../corpus/f3d/reverse_normal_three_components.f3d")[..],
            &[1, 1, 1],
        ),
    ] {
        let (ir, _) = decoded_with_inferred_history(bytes);
        let linked = ir["native"]["f3d"]["design_parameter_scopes"]
            .as_array()
            .expect("scopes")
            .iter()
            .filter(|scope| scope["reverse_normal_operation"]["link"].is_object())
            .collect::<Vec<_>>();
        assert_eq!(linked.len(), counts.len());
        for scope in &linked[1..] {
            assert_eq!(
                scope["reverse_normal_operation"]["link"]["value"],
                linked[0]["reverse_normal_operation"]["link"]["value"]
            );
        }
        let features = reverse_normals(&ir);
        assert_eq!(
            features
                .iter()
                .map(|feature| reversed_records(feature).len())
                .collect::<Vec<_>>(),
            counts
        );
        let components = features
            .iter()
            .map(|feature| feature["component"].as_str())
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(components.len(), counts.len());
        let first = timeline_position(&ir, features[0]);
        for (at, feature) in features.iter().enumerate() {
            assert_eq!(timeline_position(&ir, feature), first + at);
        }
    }
}

#[test]
fn the_body_links_of_a_two_plus_one_reverse_normal_prove_the_history_of_each_scope() {
    let (_, inferred) = decoded_with_inferred_history(include_bytes!(
        "../../../../corpus/f3d/reverse_normal_two_plus_one.f3d"
    ));
    assert!(!inferred);
}

#[test]
fn each_linked_scope_after_another_follower_charges_the_assumed_order() {
    for (bytes, count) in [
        (
            &include_bytes!("../../../../corpus/f3d/reverse_normal_two_plus_one.f3d")[..],
            0,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/reverse_normal_three_components.f3d")[..],
            2,
        ),
    ] {
        let result = crate::test_support::native_fixture::decode_full(bytes);
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code == F3dLossCode::FeatureReverseNormalLinkOrderAssumed.kind())
                .count(),
            count
        );
    }
}
