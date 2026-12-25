// SPDX-License-Identifier: Apache-2.0
//! The edge that the input state tags with the record index of an operand.

use crate::history::edge_operand_history::bind_edge_operand_history_candidates;
use crate::test_support::history::{edge_operand, history, history_scope, linked_state};
use cadmpeg_f3d_native::history_records::{AsmHistoricalPickTags, AsmHistoricalTopology};
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;
use std::collections::HashMap;

/// The edge slot of the operand with record index 20 of a `Fillet` that deletes
/// the edges 17 and 18, where the input state holds `tags`.
fn select(tags: &[(AsmHistoricalEntityKind, i64, &[u32])]) -> Option<i64> {
    let stream = "f3d:Design/BulkStream.dat";
    let mut operand = edge_operand(stream, 20);
    let scope = history_scope(
        &format!("{stream}:design-parameter-scope#10"),
        DesignFeatureKind::Fillet,
        10,
        Some(2),
        Some(1),
    );
    let mut previous = linked_state(1, None);
    previous.1 = Some(AsmHistoricalTopology {
        edges: vec![17, 18, 99].into(),
        pick_tags: tags
            .iter()
            .map(|&(entity_kind, entity_ref, picks)| AsmHistoricalPickTags {
                entity_ref,
                entity_kind,
                picks: picks.to_vec(),
            })
            .collect(),
        ..AsmHistoricalTopology::default()
    });
    let mut current = linked_state(2, Some(1));
    current.1 = Some(AsmHistoricalTopology {
        edges: vec![99].into(),
        ..AsmHistoricalTopology::default()
    });
    let history = history("history".into(), 0, None, false, vec![current, previous]);
    bind_edge_operand_history_candidates(
        std::slice::from_mut(&mut operand),
        std::slice::from_ref(&scope),
        &[],
        crate::history::binding_histories::BindingHistories::Shared(std::slice::from_ref(&history)),
        &HashMap::from([(scope.id.clone(), history.id.clone())]),
    )
    .unwrap();
    assert_eq!(operand.recipe_state_id, Some(1));
    let bound = operand.resolved_edge_slot.into_iter().collect::<Vec<_>>();
    assert_eq!(operand.clause_edge_slots, bound);
    operand.resolved_edge_slot
}

#[test]
fn an_operand_takes_the_one_input_edge_tagged_with_its_record() {
    use AsmHistoricalEntityKind::{Edge, Face};

    assert_eq!(select(&[]), None);
    assert_eq!(select(&[(Edge, 17, &[9]), (Edge, 18, &[9, 20])]), Some(18));
    assert_eq!(select(&[(Edge, 17, &[20]), (Edge, 18, &[20])]), None);
    assert_eq!(select(&[(Face, 18, &[20])]), None);
}
