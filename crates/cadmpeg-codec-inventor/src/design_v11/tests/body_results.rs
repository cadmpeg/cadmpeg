// SPDX-License-Identifier: Apache-2.0
//! A part with two extrusions and one current body, and the results that list
//! its wrappers.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::options::{Boolean, BooleanOp, SolidOutput, Targets};
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::Body;
use cadmpeg_ir::CadIr;

use crate::feature::node::Nodes;
use crate::feature::result::FeatureResult;
use crate::test_support::{design_node, root_part_ir};

pub(in crate::design_v11) fn extrude(boolean: Boolean) -> FeatureOperation {
    FeatureOperation::Extrude(Box::new(Extrude {
        profile: Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        },
        loops: None,
        direction: None,
        origin: None,
        span: None,
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: None,
            boolean: Some(boolean),
        },
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    }))
}

pub(in crate::design_v11) fn join() -> Boolean {
    Boolean::Apply {
        op: BooleanOp::Join,
        targets: Some(Targets::unread(Anchor::Input)),
    }
}

pub(in crate::design_v11) fn result(feature: &str, wrapper: &str) -> FeatureResult {
    FeatureResult {
        output_of: FeatureId::mint(format!("inventor:design:feature#{feature}")).expect("id"),
        bodies: vec![NonBlankString::new(wrapper.to_owned()).expect("wrapper")],
        edges: Vec::new(),
        native_ref: format!("inventor:pmdc:property#{feature}"),
    }
}

/// A part whose features `first` and `second` hold the operations given, and
/// whose current state holds one body.
pub(in crate::design_v11) fn part(first: Boolean, second: Boolean) -> (CadIr, BodyId) {
    let mut ir = root_part_ir();
    let body: Body = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "id": "inventor:brep:entity#7", "kind": "solid"
    }))
    .expect("body");
    let id = body.id.clone();
    ir.geometry.bodies.push(body);
    ir.model.product_definitions[0].bodies = vec![id.clone()];
    let nodes = [design_node("first", 0), design_node("second", 1)];
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let reads = crate::design_v11::Reads {
        nodes: Nodes {
            nodes: &nodes,
            operations: &crate::feature::operation::NO_OPERATIONS,
        },
        ..crate::design_v11::Reads::EMPTY
    };
    crate::design_v11::project_history(&ctx, &mut ir, reads, false, &mut Vec::new())
        .expect("history");
    for (feature, boolean) in ir.design.features.iter_mut().zip([first, second]) {
        feature.definition.operation = extrude(boolean);
    }
    (ir, id)
}
