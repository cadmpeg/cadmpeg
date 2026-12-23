// SPDX-License-Identifier: Apache-2.0
//! The edge of a `SurfaceExtend` that only the two-clause recipe tail selects.

use crate::design::edge_resolve::group_edges::{bind, BindInputs};
use crate::test_support::two_clause_edge_recipe::decoded_with_the_tail_alone;
use cadmpeg_ir::design::ops::surface::Extend;
use cadmpeg_ir::design::options::NativeOptions;

use super::*;

/// Records stored and loaded again, as an archive reads those of a member.
fn reloaded<T: serde::Serialize + serde::de::DeserializeOwned>(record: &T) -> T {
    json::from_value(json::to_value(record).unwrap()).unwrap()
}

#[test]
fn a_reloaded_extension_keeps_the_edge_of_the_tail() {
    let source = decoded_with_the_tail_alone(DesignFeatureKind::SurfaceExtend);
    let mut operand = source.operand;
    operand.recipe_state_id = Some(1);
    assert!(crate::design::edge_resolve::bind_two_clause_edge(
        &mut operand,
        31
    ));
    let mut groups = [source.group];
    bind(
        &mut groups,
        &BindInputs {
            scopes: std::slice::from_ref(&source.scope),
            histories: &[],
            scope_histories: &HashMap::new(),
            selected: &HashMap::new(),
            operands: std::slice::from_ref(&operand),
            identities: &[],
            equal_radius_blend_groups: &std::collections::HashSet::new(),
        },
        &mut Vec::new(),
    );
    let edge = "f3d:brep/own.smbh/brep:entity#31";
    for stored_selection in [true, false] {
        let mut group = reloaded(&groups[0]);
        if !stored_selection {
            group.selected = None;
        }
        let mut topology = Topology::default();
        topology.edges.push(bare_edge(edge));
        let prior = feature(
            "f3d:model:feature#prior",
            None,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        );
        let extend = feature(
            "f3d:model:feature#extend",
            Some(&source.scope.id),
            FeatureOperation::Extend(Box::new(Extend {
                edges: json::from_value(cadmpeg_core::json!({
                    "at": {"kind": "input"},
                    "picks": {"kind": "named", "value": [{
                        "target": {"kind": "native", "value": {}},
                        "native": {"codec": "f3d", "value": {
                            "kind": "integers", "value": [operand.record_index()]
                        }}
                    }]}
                }))
                .unwrap(),
                limit: None,
                method: None,
                output: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })),
        );
        let prior_id = prior.id.clone();
        let (mut ir, definition) = base_ir(vec![prior, extend], Some((&prior_id, topology)));
        let mut records = Records::default();
        records.design_parameter_scopes.push(source.scope.clone());
        records.design_construction_operand_groups.push(group);
        records.design_edge_operands.push(reloaded(&operand));
        let scope_histories = HashMap::from([(
            source.scope.id.clone(),
            "f3d:asset/Breps.BlobParts/BREP.own.smbh:asm-history#1".to_owned(),
        )]);
        resolve(
            &mut ir,
            &records,
            &definition,
            &Inputs {
                scope_histories: &scope_histories,
                body_tails: &[],
                bound_move_faces: &BTreeSet::new(),
            },
            &mut Vec::new(),
            &mut Vec::new(),
        )
        .unwrap();
        let FeatureOperation::Extend(extend) = &ir.design.features[1].definition.operation else {
            panic!("expected an extension");
        };
        let Picks::Named(picks) = &extend.edges.picks else {
            panic!("expected named picks");
        };
        let resolved = stored_selection.then(|| vec![EntityRef::Edge(EdgeId::mint(edge).unwrap())]);
        assert_eq!(picks.as_slice()[0].resolved, resolved);
    }
}
