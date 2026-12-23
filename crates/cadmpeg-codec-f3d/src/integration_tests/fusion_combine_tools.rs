// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a Join Combine with one, two and three tool bodies.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::test_support::design_facts::{
    bodies_after, feature, operation, pick_records, picks, rows, wire,
};

/// The one body that each pick of `selection` resolves to.
fn resolved_bodies(selection: &Value) -> Vec<String> {
    picks(selection)
        .iter()
        .map(|pick| {
            let [entity] = rows(&pick["resolved"]) else {
                panic!("one resolved entity: {pick}");
            };
            assert_eq!(entity["kind"], "body", "{pick}");
            entity["value"].as_str().expect("body").to_owned()
        })
        .collect()
}

/// The body that each New Body Extrude adds to the state before it, in
/// timeline order.
fn new_bodies(ir: &Value) -> Vec<String> {
    let [timeline] = rows(&ir["design"]["containers"]) else {
        panic!("one timeline");
    };
    let mut held = BTreeSet::new();
    let mut added = Vec::new();
    for member in rows(&timeline["value"]["members"]) {
        let Some(extrude) = rows(&ir["design"]["features"])
            .iter()
            .find(|feature| feature["id"] == member["value"])
            .filter(|feature| {
                let operation = &feature["definition"]["operation"];
                operation["kind"] == "extrude"
                    && operation["value"]["output"]["boolean"]["kind"] == "new_body"
            })
        else {
            continue;
        };
        let after = bodies_after(ir, extrude);
        let [body] = after.difference(&held).collect::<Vec<_>>()[..] else {
            panic!("one new body: {extrude}");
        };
        added.push(body.clone());
        held = after;
    }
    added
}

#[test]
fn a_join_combine_selects_its_target_and_tools_in_the_state_before_it() {
    // Fusion joins one target box with N tool boxes; the result is one body.
    let files: [(&[u8], usize); 3] = [
        (
            include_bytes!("../../../../corpus/f3d/combine_tools_n1.f3d"),
            1,
        ),
        (
            include_bytes!("../../../../corpus/f3d/combine_tools_n2.f3d"),
            2,
        ),
        (
            include_bytes!("../../../../corpus/f3d/combine_tools_n3.f3d"),
            3,
        ),
    ];
    for (bytes, tools) in files {
        let result = crate::test_support::native_fixture::decode_full(bytes);
        let ir = result.ir();
        let native = crate::test_support::native_fixture::f3d_native(ir);
        let mut scopes = native
            .design_parameter_scopes
            .iter()
            .filter(|scope| scope.combine_operation().is_some());
        let scope = scopes.next().expect("one Combine scope");
        assert!(scopes.next().is_none());
        let stored = scope.combine_operation().unwrap();
        let target = stored.target_body_node.expect("target body node");
        let wire = wire(ir);
        let combine = operation(feature(&wire, "Combine1"), "combine");
        assert_eq!(combine["op"]["kind"], "join", "{combine}");
        assert_eq!(combine["tools_after"], "consumed", "{combine}");
        assert_eq!(
            pick_records(&combine["target"]),
            [vec![u64::from(stored.target_record_index)]]
        );
        let tool_records = stored
            .tools
            .iter()
            .map(|tool| vec![u64::from(tool.record_index)])
            .collect::<Vec<_>>();
        assert_eq!(tool_records.len(), tools);
        assert_eq!(pick_records(&combine["tools"]), tool_records);

        let [body] = ir.geometry.bodies.as_slice() else {
            panic!("one result body");
        };
        let mut bindings = native.design_body_bindings.iter().filter(|binding| {
            binding.entity_suffix == u64::from(target.body_entity_suffix)
                && crate::ids::native_stream(binding.id()) == crate::ids::native_stream(&scope.id)
        });
        let binding = bindings.next().expect("target body binding");
        assert!(bindings.next().is_none());
        assert_eq!(binding.body.as_ref(), Some(&body.id));

        let mut producers = BTreeSet::new();
        for tool in stored.tools.iter() {
            let node = tool.body_node.expect("tool body node");
            let producer = native
                .design_parameter_scopes
                .iter()
                .find(|candidate| {
                    candidate.record_index == node.creating_scope_record_index
                        && crate::ids::native_stream(&candidate.id)
                            == crate::ids::native_stream(&scope.id)
                })
                .expect("tool producer");
            let id = crate::record_ids::neutral_feature_id(producer);
            assert!(ir.design.features.iter().any(|feature| feature.id == id));
            assert!(producers.insert(id));
        }
        assert_eq!(producers.len(), tools);
    }
}

#[test]
fn each_operand_of_a_join_combine_resolves_to_the_body_that_its_extrude_made() {
    // Fusion builds the target first and each tool after it. The Combine joins
    // the tools to the target.
    let files: [(&[u8], usize, bool); 5] = [
        (
            include_bytes!("../../../../corpus/f3d/combine_tools_n1.f3d"),
            1,
            false,
        ),
        (
            include_bytes!("../../../../corpus/f3d/combine_tools_n2.f3d"),
            2,
            false,
        ),
        (
            include_bytes!("../../../../corpus/f3d/combine_tools_n3.f3d"),
            3,
            false,
        ),
        (
            include_bytes!("../../../../corpus/f3d/combine_join_control.f3d"),
            1,
            false,
        ),
        (
            include_bytes!("../../../../corpus/f3d/combine_keep_tools.f3d"),
            1,
            true,
        ),
    ];
    for (bytes, tools, kept) in files {
        let result = crate::test_support::native_fixture::decode_full(bytes);
        // The browser node of each operand names the body of its design link.
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "feature.body-design-link-assumed"));
        let ir = wire(result.ir());
        let combine = feature(&ir, "Combine1");
        let stated = operation(combine, "combine");
        let made = new_bodies(&ir);
        assert_eq!(made.len(), tools + 1);
        assert_eq!(resolved_bodies(&stated["target"]), made[..1]);
        let mut selected = resolved_bodies(&stated["tools"]);
        selected.sort_unstable();
        let mut expected = made[1..].to_vec();
        expected.sort_unstable();
        assert_eq!(selected, expected);
        let result = if kept { &made[..] } else { &made[..1] };
        assert_eq!(bodies_after(&ir, combine), result.iter().cloned().collect());
    }
}

#[test]
fn the_participants_of_a_join_extrude_resolve_to_the_bodies_that_it_merges() {
    // Fusion joins a boss to the plate and the block, which become one body.
    let bytes = include_bytes!("../../../../corpus/f3d/join_absorbs_new_body.f3d");
    let ir = wire(crate::test_support::native_fixture::decode_full(bytes).ir());
    let extrude = operation(feature(&ir, "Extrude3"), "extrude");
    let targets = &extrude["output"]["boolean"]["targets"];
    assert_eq!(
        resolved_bodies(targets)
            .into_iter()
            .collect::<BTreeSet<_>>(),
        new_bodies(&ir).into_iter().collect()
    );
}
