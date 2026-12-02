// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a Join Combine whose tools are the bodies of a
//! three-element rectangular body pattern.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::design_facts::{feature, operation, pick_records, rows, wire};
use crate::F3dCodec;

/// The design operation of `Combine1` and the decode loss codes of a corpus
/// file.
fn combine_operands(bytes: &[u8]) -> (serde_json::Value, Vec<String>, Vec<String>) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    let scope = native
        .design_parameter_scopes
        .iter()
        .find(|scope| scope.combine_operation().is_some())
        .expect("Combine scope");
    let stored = scope.combine_operation().unwrap();
    let codes = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect();
    let ir = wire(result.ir());
    let combine = operation(feature(&ir, "Combine1"), "combine").clone();
    assert_eq!(
        pick_records(&combine["target"]),
        [vec![u64::from(stored.target_record_index)]]
    );
    assert_eq!(
        pick_records(&combine["tools"]),
        stored
            .tools
            .iter()
            .map(|tool| vec![u64::from(tool.record_index)])
            .collect::<Vec<_>>()
    );
    let target = stored.target_body_node.expect("target body node");
    assert!(native.design_body_bindings.iter().any(|binding| {
        binding.entity_suffix == u64::from(target.body_entity_suffix)
            && crate::ids::native_stream(binding.id()) == crate::ids::native_stream(&scope.id)
            && binding.body.as_ref().is_some_and(|id| {
                result
                    .ir()
                    .geometry
                    .bodies
                    .iter()
                    .any(|body| body.id == *id)
            })
    }));
    let mut bodies = std::collections::BTreeSet::new();
    let mut generators = Vec::new();
    for tool in stored.tools.iter() {
        let node = tool.body_node.expect("tool body node");
        if !bodies.insert(node.body_entity_suffix) {
            continue;
        }
        let producer = native
            .design_parameter_scopes
            .iter()
            .find(|candidate| {
                candidate.record_index == node.creating_scope_record_index
                    && crate::ids::native_stream(&candidate.id)
                        == crate::ids::native_stream(&scope.id)
            })
            .expect("tool producer");
        let id = crate::ids::neutral_feature_id(producer);
        let name = rows(&ir["design"]["features"])
            .iter()
            .find(|row| row["id"] == id.as_str())
            .expect("producer feature")["name"]
            .as_str()
            .expect("producer name")
            .to_owned();
        generators.push(name);
    }
    (combine, codes, generators)
}

#[test]
fn each_pattern_copy_is_one_tool_of_the_combine() {
    let (combine, codes, generators) = combine_operands(include_bytes!(
        "../../../../corpus/f3d/combine_pattern_copies.f3d"
    ));
    assert_eq!(combine["op"]["kind"], "join", "{combine}");
    assert_eq!(pick_records(&combine["target"]).len(), 1, "{combine}");
    assert_eq!(pick_records(&combine["tools"]).len(), 2, "{combine}");
    assert_eq!(generators, ["R-Pattern1", "R-Pattern1"]);
    assert!(
        !codes
            .iter()
            .any(|code| code == "feature.combine-tool-body-unbound"
                || code == "feature.combine-operand-body-unbound"),
        "{codes:?}"
    );
}

#[test]
fn a_repeated_seed_tool_is_a_tool_record_of_its_own() {
    // Fusion takes the tools Seed, Copy1, Copy2 and Seed.
    let (combine, codes, generators) = combine_operands(include_bytes!(
        "../../../../corpus/f3d/combine_pattern_seed_repeated.f3d"
    ));
    assert_eq!(combine["op"]["kind"], "join", "{combine}");
    assert_eq!(pick_records(&combine["target"]).len(), 1, "{combine}");
    assert_eq!(pick_records(&combine["tools"]).len(), 4, "{combine}");
    assert_eq!(generators, ["Extrude2", "R-Pattern1", "R-Pattern1"]);
    assert!(
        !codes
            .iter()
            .any(|code| code == "feature.combine-tool-body-unbound"
                || code == "feature.combine-operand-body-unbound"
                || code == "feature.combine-operand-list-refused"),
        "{codes:?}"
    );
}
