// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::NativeOption;

use super::*;
use crate::feature::history::WorkGeometryHolder;
use crate::feature::node::{Node, NodeKind, Nodes};

fn node(key: &str, ordinal: u64) -> Node {
    Node {
        id: FeatureId::mint(format!("inventor:design:feature#{key}")).expect("feature id"),
        record: format!("inventor:pmdc:feature#{key}"),
        ordinal,
        name: None,
        suppressed: Some(false),
        placed: true,
        below_end: false,
        flat_pattern: false,
        holder: WorkGeometryHolder::User,
        inputs: Vec::new(),
        shown: None,
        kind: NodeKind::Feature("Extrude".to_owned()),
    }
}

fn feature_id(key: &str) -> FeatureId {
    FeatureId::mint(format!("inventor:design:feature#{key}")).expect("feature id")
}

/// A feature that stays native states its step's class as the option
/// `inventor:step_effect` exactly when the reader classified the step; a
/// feature whose step is not classified carries no option.
#[test]
fn native_features_state_the_class_of_a_classified_step() {
    let keys = [
        "aaaaaaaaaaaaaaaaaaaaaaaa-0",
        "bbbbbbbbbbbbbbbbbbbbbbbb-1",
        "cccccccccccccccccccccccc-2",
    ];
    let nodes: Vec<Node> = keys
        .iter()
        .enumerate()
        .map(|(ordinal, key)| node(key, u64::try_from(ordinal).expect("few nodes")))
        .collect();
    let reads = crate::design_v11::Reads {
        nodes: Nodes {
            nodes: &nodes,
            operations: &crate::feature::operation::NO_OPERATIONS,
        },
        ..crate::design_v11::Reads::EMPTY
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let mut ir = crate::test_support::root_part_ir();
    let mut losses = Vec::new();
    crate::design_v11::project_history(&ctx, &mut ir, reads, false, &mut losses).expect("history");

    let native_ref = |key: &str| {
        let id = feature_id(key);
        ir.design
            .features
            .iter()
            .find(|feature| feature.id == id)
            .and_then(|feature| feature.native_ref.as_ref())
            .expect("native ref")
            .as_str()
            .to_owned()
    };
    let mut effects = BTreeMap::new();
    effects.insert(native_ref(keys[0]), StepEffect::ChangesSolid);
    // keys[1] and keys[2] have no entry: the reader did not classify their
    // steps.

    project(&ctx, &mut ir, &effects).expect("step effects");

    let option_key = cadmpeg_ir::codec_name!("inventor:step_effect");
    let stated = |key: &str| {
        let id = feature_id(key);
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| feature.id == id)
            .expect("feature");
        match &feature.definition.operation {
            FeatureOperation::Native { native_options, .. }
            | FeatureOperation::Unresolved { native_options, .. } => {
                native_options.get(&option_key).cloned()
            }
            other => panic!("unexpected operation {other:?}"),
        }
    };
    let text = NonBlankString::new("changes-solid").expect("class name");
    assert_eq!(
        stated(keys[0]),
        Some(NativeOption::Text(Dimension::Literal(text)))
    );
    assert_eq!(stated(keys[1]), None);
    assert_eq!(stated(keys[2]), None);

    for feature in &ir.design.features {
        let native = match &feature.definition.operation {
            FeatureOperation::Native { native_options, .. }
            | FeatureOperation::Unresolved { native_options, .. } => {
                native_options.contains_key(&option_key)
            }
            _ => continue,
        };
        let classified = feature
            .native_ref
            .as_ref()
            .is_some_and(|native| effects.contains_key(native.as_str()));
        assert_eq!(
            native, classified,
            "feature {} states the option exactly when its step is classified",
            feature.id
        );
    }
}
