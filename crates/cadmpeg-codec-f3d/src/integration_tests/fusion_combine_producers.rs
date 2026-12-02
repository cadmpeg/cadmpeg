// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a Join Combine whose target a later Fillet
//! updates, and of the same Combine without the Fillet.

use std::io::Cursor;

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::{MemberOrder, Picks, Selection};
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};

use crate::records::feature::combine::DesignCombineBodyNode;
use crate::F3dCodec;

fn decoded(bytes: &[u8]) -> DecodeResult {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation =
        cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    assert!(!result.report().losses.iter().any(|loss| {
        loss.code == crate::loss::F3dLossCode::FeatureCombineBodyProducerUnresolved.kind()
    }));
    result
}

fn selected_record<O: MemberOrder>(selection: &Selection<O>) -> i64 {
    let Picks::Named(picks) = &selection.picks else {
        panic!("a named selection");
    };
    let [pick] = picks.as_slice() else {
        panic!("one body pick");
    };
    let NativeNameValue::Integers(records) = &pick.native.as_ref().expect("native name").value
    else {
        panic!("an integer name");
    };
    let [record] = records.as_slice() else {
        panic!("one body record");
    };
    *record
}

/// Check the target and tool selectors and the scopes that created them.
fn producers(result: &DecodeResult) -> (crate::native::F3dNative, DesignCombineBodyNode) {
    let ir = result.ir();
    let native = crate::test_support::native_fixture::f3d_native(ir);
    let mut scopes = native
        .design_parameter_scopes
        .iter()
        .filter(|scope| scope.combine_operation().is_some());
    let scope = scopes.next().expect("one Combine scope");
    assert!(scopes.next().is_none());
    let combine = scope.combine_operation().unwrap();
    let target = combine.target_body_node.expect("target body node");
    let [tool] = combine.tools.iter().collect::<Vec<_>>()[..] else {
        panic!("one tool");
    };
    let tool = tool.body_node.expect("tool body node");
    let mut features = ir.design.features.iter().filter(|feature| {
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            == Some(scope.id.as_str())
    });
    let feature = features.next().expect("the Combine feature");
    assert!(features.next().is_none());
    let FeatureOperation::Combine(operation) = &feature.definition.operation else {
        panic!("a Combine operation");
    };
    assert_eq!(
        selected_record(operation.target.as_ref().expect("target")),
        i64::from(combine.target_record_index)
    );
    assert_eq!(
        selected_record(&operation.tools),
        i64::from(combine.tools.first.record_index)
    );
    for (node, name) in [(target, "Extrude1"), (tool, "Extrude2")] {
        let producer = native
            .design_parameter_scopes
            .iter()
            .find(|candidate| {
                candidate.record_index == node.creating_scope_record_index
                    && crate::ids::native_stream(&candidate.id)
                        == crate::ids::native_stream(&scope.id)
            })
            .expect("producer scope");
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| feature.id == crate::ids::neutral_feature_id(producer))
            .expect("producer feature");
        assert_eq!(feature.name.as_deref(), Some(name));
    }
    (native, target)
}

#[test]
fn a_join_target_that_a_later_fillet_updates_is_generated_by_its_extrude() {
    let result = decoded(include_bytes!(
        "../../../../corpus/f3d/combine_join_then_fillet.f3d"
    ));
    let _ = producers(&result);
}

#[test]
fn a_join_target_that_no_later_feature_updates_selects_its_model_body() {
    let result = decoded(include_bytes!(
        "../../../../corpus/f3d/combine_join_control.f3d"
    ));
    let (native, target) = producers(&result);
    let [body] = result.ir().geometry.bodies.as_slice() else {
        panic!("one body");
    };
    let mut bindings = native
        .design_body_bindings
        .iter()
        .filter(|binding| binding.entity_suffix == u64::from(target.body_entity_suffix));
    let binding = bindings.next().expect("target body binding");
    assert!(bindings.next().is_none());
    assert_eq!(binding.body.as_ref(), Some(&body.id));
}
