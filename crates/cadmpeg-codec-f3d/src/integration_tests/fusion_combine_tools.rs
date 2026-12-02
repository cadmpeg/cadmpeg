// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a Join Combine with one, two and three tool bodies.

use std::collections::BTreeSet;
use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::design_facts::{feature, operation, pick_records, wire};
use crate::F3dCodec;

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
        let result = F3dCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode the corpus file");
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
            let id = crate::ids::neutral_feature_id(producer);
            assert!(ir.design.features.iter().any(|feature| feature.id == id));
            assert!(producers.insert(id));
        }
        assert_eq!(producers.len(), tools);
        for code in [
            "feature.combine-body-producer-unresolved",
            "feature.combine-selection-native",
        ] {
            assert!(
                !result
                    .report()
                    .losses
                    .iter()
                    .any(|loss| loss.code.local_code() == code),
                "{code}: {:#?}",
                result.report().losses
            );
        }
    }
}
