// SPDX-License-Identifier: Apache-2.0
//! Release-aware `Global/ElemTable` validation covering 28-byte (2008–2023)
//! and 40-byte (2024+) layouts.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_core::decode::View;

use crate::elem_table::ElemTable;

/// Result of verifying structural invariants on a decoded `Global/ElemTable`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ElemTableDiagnostics {
    pub(crate) stride: usize,
    pub(crate) record_count: usize,
    pub(crate) strictly_ascending: bool,
    pub(crate) owner_count: usize,
    pub(crate) dangling_owner_count: usize,
    pub(crate) self_owned_count: usize,
    pub(crate) owner_cycle_count: usize,
    pub(crate) graveyard_count: usize,
    pub(crate) id_source_ptr_token: Option<u32>,
    pub(crate) shared_id_source: bool,
    pub(crate) tail_bytes: usize,
}

/// Checks ascending ids (using schema-resolved leaf offsets from `table`),
/// O(N) owner-tree acyclicity, and pre-2015 shared `IdentifierSource` pointer
/// token conventions.
pub(crate) fn validate_elem_table(
    table: &ElemTable,
    inflated_bytes: &[u8],
) -> ElemTableDiagnostics {
    let mut diag = ElemTableDiagnostics {
        stride: table.stride,
        record_count: table.entries.len(),
        strictly_ascending: true,
        graveyard_count: table.graveyard_count,
        ..ElemTableDiagnostics::default()
    };

    if table.stride > 0 && inflated_bytes.len() >= 6 && matches!(table.id_leaf_size, 4 | 8) {
        let count = usize::try_from(View::u32_le_at(inflated_bytes, 2).unwrap_or(0)).unwrap_or(0);
        let id_off = table.id_leaf_offset;
        let mut prev: Option<u64> = None;
        for k in 0..count {
            let Some(off) = k
                .checked_mul(table.stride)
                .and_then(|n| n.checked_add(6))
                .and_then(|n| n.checked_add(id_off))
            else {
                diag.strictly_ascending = false;
                break;
            };
            let id = if table.id_leaf_size == 8 {
                View::u64_le_at(inflated_bytes, off)
            } else {
                View::u32_le_at(inflated_bytes, off).map(u64::from)
            };
            let Some(id) = id else {
                diag.strictly_ascending = false;
                break;
            };
            if prev.is_some_and(|p| id <= p) {
                diag.strictly_ascending = false;
                break;
            }
            prev = Some(id);
        }
        if let Some(rows_end) = count
            .checked_mul(table.stride)
            .and_then(|n| n.checked_add(6))
        {
            if rows_end <= inflated_bytes.len() {
                let tail = &inflated_bytes[rows_end..];
                diag.tail_bytes = tail.len();
                // Tail starts with `u32` graveyard count; when 0, bytes 4..8
                // hold the `IdentifierSource` pointer token (`!= u32::MAX` on <=2014).
                if View::u32_le_at(tail, 0) == Some(0) {
                    if let Some(ptr) = View::u32_le_at(tail, 4) {
                        diag.id_source_ptr_token = Some(ptr);
                        diag.shared_id_source = ptr != 0 && ptr != u32::MAX;
                    }
                }
            }
        }
    }

    // Iterative three-color DFS: strictly O(N) with no recursion or depth cap.
    // 0/absent = unvisited, 1 = visiting (on current path), 2 = verified acyclic, 3 = reaches cycle.
    let mut state: HashMap<u64, u8> = HashMap::with_capacity(table.entries.len());
    let mut path: Vec<u64> = Vec::new();
    for (&id, entry) in &table.entries {
        let Some(owner) = entry.owning_element_id else {
            state.insert(id, 2);
            continue;
        };
        diag.owner_count = diag.owner_count.checked_add(1).unwrap_or(diag.owner_count);
        if owner == id {
            diag.self_owned_count = diag
                .self_owned_count
                .checked_add(1)
                .unwrap_or(diag.self_owned_count);
            state.insert(id, 3);
            continue;
        }
        if !table.entries.contains_key(&owner) {
            diag.dangling_owner_count = diag
                .dangling_owner_count
                .checked_add(1)
                .unwrap_or(diag.dangling_owner_count);
            state.insert(id, 2);
            continue;
        }
        if let Some(&s) = state.get(&id) {
            if s == 3 {
                diag.owner_cycle_count = diag
                    .owner_cycle_count
                    .checked_add(1)
                    .unwrap_or(diag.owner_cycle_count);
            }
            continue;
        }
        path.clear();
        let mut cur = id;
        let outcome = loop {
            match state.get(&cur).copied() {
                Some(2) => break 2_u8,
                Some(1 | 3) => break 3_u8,
                _ => {}
            }
            state.insert(cur, 1);
            path.push(cur);
            match table.entries.get(&cur).and_then(|e| e.owning_element_id) {
                Some(next) if table.entries.contains_key(&next) => cur = next,
                _ => break 2_u8,
            }
        };
        for node in path.drain(..) {
            state.insert(node, outcome);
        }
        if outcome == 3 {
            diag.owner_cycle_count = diag
                .owner_cycle_count
                .checked_add(1)
                .unwrap_or(diag.owner_cycle_count);
        }
    }

    diag
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::elem_table::ElemIdentity;

    fn ident(id: u64, owner: Option<u64>) -> ElemIdentity {
        ElemIdentity {
            element_id: id,
            original_id_suffix: id,
            creation_episode: 0,
            stored_revision: 0,
            user_revision: 0,
            owning_element_id: owner,
            partition_id: 0,
            unique_id: String::new(),
        }
    }

    #[test]
    fn validates_owner_tree_and_shared_id_source() {
        let mut entries = BTreeMap::new();
        entries.insert(1, ident(1, None));
        entries.insert(2, ident(2, Some(1)));
        entries.insert(3, ident(3, Some(999))); // dangling
        entries.insert(4, ident(4, Some(4))); // self-owned
        entries.insert(5, ident(5, Some(6))); // cycle
        entries.insert(6, ident(6, Some(5))); // cycle
        let table = ElemTable {
            stride: 28,
            id_leaf_offset: 0,
            id_leaf_size: 4,
            entries,
            graveyard_count: 0,
        };
        let mut raw = vec![0_u8; 6 + 6 * 28 + 19];
        raw[2..6].copy_from_slice(&6_u32.to_le_bytes());
        for (i, id) in [1_u32, 2, 3, 4, 5, 6].into_iter().enumerate() {
            raw[6 + i * 28..6 + i * 28 + 4].copy_from_slice(&id.to_le_bytes());
        }
        let tail_at = 6 + 6 * 28;
        raw[tail_at + 4..tail_at + 8].copy_from_slice(&2_u32.to_le_bytes());

        let diag = validate_elem_table(&table, &raw);
        assert!(diag.strictly_ascending);
        assert_eq!(diag.dangling_owner_count, 1);
        assert_eq!(diag.self_owned_count, 1);
        assert_eq!(diag.owner_cycle_count, 2);
        assert!(diag.shared_id_source);
        assert_eq!(diag.id_source_ptr_token, Some(2));
    }

    #[test]
    fn handles_deep_linear_owner_chain_and_deep_cycle_without_false_positives() {
        let mut linear = BTreeMap::new();
        linear.insert(1, ident(1, None));
        for id in 2_u64..=5_000 {
            linear.insert(id, ident(id, Some(id - 1)));
        }
        let t_lin = ElemTable {
            stride: 40,
            id_leaf_offset: 20,
            id_leaf_size: 8,
            entries: linear,
            graveyard_count: 0,
        };
        let d_lin = validate_elem_table(&t_lin, &[]);
        assert_eq!(d_lin.owner_cycle_count, 0);
        assert_eq!(d_lin.self_owned_count, 0);

        let mut cyc = BTreeMap::new();
        for id in 1_u64..5_000 {
            cyc.insert(id, ident(id, Some(id + 1)));
        }
        cyc.insert(5_000, ident(5_000, Some(1)));
        let t_cyc = ElemTable {
            stride: 40,
            id_leaf_offset: 20,
            id_leaf_size: 8,
            entries: cyc,
            graveyard_count: 0,
        };
        let d_cyc = validate_elem_table(&t_cyc, &[]);
        assert_eq!(d_cyc.owner_cycle_count, 5_000);
    }

    #[test]
    fn checks_64bit_id_order_using_schema_leaf_offset() {
        let mut entries = BTreeMap::new();
        entries.insert(10, ident(10, None));
        entries.insert(20, ident(20, None));
        let table = ElemTable {
            stride: 40,
            id_leaf_offset: 12,
            id_leaf_size: 8,
            entries,
            graveyard_count: 0,
        };
        let mut raw = vec![0_u8; 6 + 80];
        raw[2..6].copy_from_slice(&2_u32.to_le_bytes());
        raw[6 + 12..6 + 20].copy_from_slice(&10_u64.to_le_bytes());
        raw[6 + 40 + 12..6 + 40 + 20].copy_from_slice(&20_u64.to_le_bytes());
        assert!(validate_elem_table(&table, &raw).strictly_ascending);

        raw[6 + 40 + 12..6 + 40 + 20].copy_from_slice(&5_u64.to_le_bytes());
        assert!(!validate_elem_table(&table, &raw).strictly_ascending);
    }
}
