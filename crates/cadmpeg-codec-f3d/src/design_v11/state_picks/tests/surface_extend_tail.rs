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

/// The stored selection of a group with one edge of the tail alone does not
/// change the edges and the assumptions of the other members.
#[test]
fn a_tail_edge_leaves_the_assumption_of_a_side_neighbor_to_its_member() {
    use super::super::{EntityKind, ExpectedKind, OperandSlots};
    use crate::records::identity::Located;

    let source = decoded_with_the_tail_alone(DesignFeatureKind::SurfaceExtend);
    let mut tail = source.operand;
    tail.recipe_state_id = Some(1);
    assert!(crate::design::edge_resolve::bind_two_clause_edge(
        &mut tail, 31
    ));
    let stream = crate::ids::native_stream(&tail.id).unwrap().to_owned();
    let scope = tail.scope_record_index;
    let member = |record: u32| {
        let mut stored = json::to_value(super::fillet_evidence::side_neighbor_operand()).unwrap();
        stored["id"] = format!("{stream}:design-edge-operand#{record}").into();
        stored["scope_record_index"] = scope.into();
        stored["record_index"] = record.into();
        stored["recipe_record_index"] = (record + 3).into();
        stored["next_record_index"] = (record + 4).into();
        let mut operand: crate::records::topology::edge_identity::DesignEdgeOperand =
            json::from_value(stored).unwrap();
        operand.recipe_state_id = Some(1);
        operand
    };
    let mut proven = member(601);
    proven.resolved_edge_slot = Some(11);
    let assumed = member(701);
    let mut both = member(801);
    both.resolved_edge_slot = Some(12);
    both.two_clause_edge_slot.0 = Some(12);
    both.recipe_state_id = Some(2);
    let mut group = source.group;
    let listed = [601, 701, tail.record_index(), 801]
        .into_iter()
        .zip([1026, 1037, 1048, 1059])
        .map(|(value, offset)| Located { value, offset })
        .collect();
    group.try_set_members(listed).unwrap();
    let expected = [
        (601, 11, false),
        (701, 10, true),
        (tail.record_index(), 31, true),
        (801, 12, true),
    ];
    let mut groups = [group];
    let operands = vec![proven, assumed, tail, both];
    bind(
        &mut groups,
        &BindInputs {
            scopes: std::slice::from_ref(&source.scope),
            histories: &[],
            scope_histories: &HashMap::new(),
            selected: &HashMap::new(),
            operands: &operands,
            identities: &[],
            equal_radius_blend_groups: &std::collections::HashSet::new(),
        },
        &mut Vec::new(),
    );
    assert_eq!(
        groups[0].selected.as_ref().unwrap().member_slots,
        [None, None, Some(31), None]
    );
    let mut records = Records::default();
    records.design_construction_operand_groups.extend(groups);
    records.design_edge_operands = operands;
    let mut losses = Vec::new();
    let slots = OperandSlots::new(&records, &HashMap::new(), &mut losses);
    for (record, edge, inferred) in expected {
        assert!(
            matches!(
                slots.resolve((stream.as_str(), scope, record), ExpectedKind::Edge),
                Some((EntityKind::Edge, found, assumed)) if found == [edge] && assumed == inferred
            ),
            "{record}"
        );
    }
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        F3dLossCode::HistoricalEdgeSelectionSideNeighborAssumed.kind()
    );
    assert!(losses[0].message.contains("design-edge-operand#701 "));
}
