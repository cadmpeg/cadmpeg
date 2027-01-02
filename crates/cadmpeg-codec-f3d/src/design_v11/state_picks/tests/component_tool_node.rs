// SPDX-License-Identifier: Apache-2.0
//! `Combine` tools that take the body of another component from a body browser
//! node or from all links of their recipe.

use crate::design::scope_histories::ScopeHistories;
use std::collections::BTreeSet;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::Exactness;

use super::tail_bodies::{held_topology, scope_feature, CREATOR};
use super::{base_ir, body_recipe, resolve, Inputs};
use crate::design_v11::body::tests::{picks, scope_at, SCOPE};
use crate::design_v11::records::Records;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::topology::body_recipe::DesignComponentBody;

const TARGET: &str = "f3d:brep/a.smbh/brep:entity#1";
const TOOL: &str = "f3d:brep/b.smbh/brep:entity#5";

fn combine() -> FeatureOperation {
    let operand = |record: u32| {
        cadmpeg_core::json!({
            "at": {"kind": "input"},
            "picks": {"kind": "named", "value": [{
                "target": {"kind": "native", "value": {}},
                "native": {"codec": "f3d", "value": {"kind": "integers", "value": [record]}}
            }]}
        })
    };
    json::from_value(cadmpeg_core::json!({
        "kind": "combine",
        "value": {
            "target": operand(101),
            "tools": operand(102),
            "op": {"kind": "cut"},
            "tools_after": "kept",
            "native_options": {},
            "source_settings": {}
        }
    }))
    .unwrap()
}

/// The body of the tool, its exactness, and whether the assumption is charged.
fn tool(named: [bool; 2], held: &[&str]) -> (Option<Vec<EntityRef>>, Option<Exactness>, bool) {
    tool_of(named, held, combine())
}

fn tool_of(
    [named_by_node, named_by_chain]: [bool; 2],
    held: &[&str],
    operation: FeatureOperation,
) -> (Option<Vec<EntityRef>>, Option<Exactness>, bool) {
    let creator = scope_at(DesignFeatureKind::Extrude, CREATOR);
    let consumer = scope_at(DesignFeatureKind::Combine, SCOPE);
    let features = vec![
        scope_feature(
            &creator,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        ),
        scope_feature(&consumer, operation),
    ];
    let after = features[0].id.clone();
    let (mut ir, scope_definition) = base_ir(features, Some((&after, held_topology(held))));
    let mut operand = body_recipe(102, 1, None);
    operand.component_body = Some(DesignComponentBody {
        brep_source: "b.smbh".into(),
        slot: 5,
        named_by_node,
        named_by_chain,
    });
    let mut records = Records::default();
    records.design_parameter_scopes.extend([creator, consumer]);
    records.design_body_recipe_operands.push(operand);
    let (mut marks, mut losses) = (Vec::new(), Vec::new());
    resolve(
        &mut ir,
        &records,
        &scope_definition,
        &Inputs {
            scope_histories: &ScopeHistories::default(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut marks,
        &mut losses,
    )
    .unwrap();
    let FeatureOperation::Combine(combine) =
        &ir.design.features.last().unwrap().definition.operation
    else {
        panic!("expected Combine");
    };
    let exactness = marks
        .iter()
        .find(|mark| mark.field.ends_with(".resolved"))
        .map(|mark| mark.exactness);
    let charged = losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureBodyDesignLinkAssumed.kind());
    (
        picks(&combine.tools)[0].resolved.clone(),
        exactness,
        charged,
    )
}

#[test]
fn a_tool_named_by_its_node_or_its_links_is_charged_where_the_input_state_holds_the_body() {
    let body = Some(vec![EntityRef::Body(BodyId::mint(TOOL).unwrap())]);
    for named in [[true, false], [false, true]] {
        assert_eq!(
            tool(named, &[TARGET, TOOL]),
            (body.clone(), Some(Exactness::Inferred), true)
        );
        assert_eq!(tool(named, &[TARGET]), (None, None, false));
    }
    assert_eq!(
        tool([false, false], &[TARGET, TOOL]),
        (body, Some(Exactness::Derived), false)
    );
}

/// The context of a tool names the component that holds its body.
#[test]
fn a_tool_with_a_context_keeps_its_body() {
    use cadmpeg_ir::design::selection::{Members, OccurrencePath, PickContext, Picks};

    let FeatureOperation::Combine(mut operation) = combine() else {
        panic!("expected Combine");
    };
    let mut pick = picks(&operation.tools)[0].clone();
    pick.context = Some(PickContext::Occurrence(OccurrencePath(Vec::new())));
    operation.tools.picks = Picks::Named(Members::new(vec![pick]).unwrap());
    let body = Some(vec![EntityRef::Body(BodyId::mint(TOOL).unwrap())]);
    assert_eq!(
        tool_of(
            [false, true],
            &[TARGET, TOOL],
            FeatureOperation::Combine(operation)
        ),
        (body, Some(Exactness::Inferred), true)
    );
}
