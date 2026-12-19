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

/// Every feature that stays native either states its step's class as the
/// option `inventor:step_effect` or reports `feature.step-effect-unclassified`.
#[test]
fn every_native_feature_states_a_class_or_reports_the_loss() {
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
    effects.insert(native_ref(keys[1]), StepEffect::Unclassified);
    // keys[2] has no entry: the feature has no history state row.

    let mut losses = Vec::new();
    project(&ctx, &mut ir, &effects, &mut losses).expect("step effects");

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

    for key in [keys[1], keys[2]] {
        let id = feature_id(key);
        assert!(
            losses.iter().any(|note| {
                note.code.local_code() == "feature.step-effect-unclassified"
                    && note.message.contains(&id.to_string())
            }),
            "feature {key} is not charged"
        );
    }
    assert!(
        !losses
            .iter()
            .any(|note| note.message.contains(&feature_id(keys[0]).to_string())),
        "the classified feature is charged"
    );

    for feature in &ir.design.features {
        let native = match &feature.definition.operation {
            FeatureOperation::Native { native_options, .. }
            | FeatureOperation::Unresolved { native_options, .. } => {
                native_options.contains_key(&option_key)
            }
            _ => continue,
        };
        let charged = losses
            .iter()
            .any(|note| note.message.contains(&feature.id.to_string()));
        assert!(
            native || charged,
            "feature {} is neither stated nor charged",
            feature.id
        );
    }
}
