// SPDX-License-Identifier: Apache-2.0
//! Native-namespace tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

mod consolidated;
mod cylinder_headers;
mod design;
mod entity;
mod formula_relation;
mod four_reference_edges;
mod inventory;
mod load;
mod relation_expression;
mod wire_projection;

mod rolling_ball_continuations;

#[test]
fn a_member_feature_keeps_the_design_object_key() {
    let id = super::member_feature_id(12, 34).expect("design-object identity");
    assert_eq!(id.as_str(), "catia:outer:feature#0000000012-0000000034");
    let from_native =
        super::feature_id(&super::design_object_id(12, 34)).expect("same design-object identity");
    assert_eq!(from_native, id);
}

#[track_caller]
fn decode_and_load(
    bytes: Vec<u8>,
) -> (cadmpeg_ir::codec::DecodeResult, crate::native::CatiaNative) {
    let decoded = crate::test_support::decode_catpart(bytes);
    let native = crate::test_support::load_native(&decoded);
    (decoded, native)
}
