// SPDX-License-Identifier: Apache-2.0
//! `HistoryTreeNodes` tree loader, encoding dispatch, DFS ordering, and
//! suppression set parsing.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use serde_json::Value;

use crate::loss::Shapr3dLossCode;
use crate::msgpack;
use crate::sqlite::{ScanOutcome, SqliteDb, SqliteValue};

use super::json_nodes;
use super::mp_nodes;
use super::value::TypedValue;

/// Encoding of `HistoryTreeNodes.Properties` payloads within one workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HistoryEncoding {
    Json,
    MessagePack,
}

/// One decoded row of `HistoryTreeNodes`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum HistoryNode {
    /// Type 0: root container listing top-level steps and variable definitions.
    Root { children: Vec<i64> },
    /// Type 1: nested node list (for example sketch constraint expressions).
    List { children: Vec<i64> },
    /// Type 2: modeling step or expression operation.
    Step {
        version: Option<i64>,
        secondary_version: Option<i64>,
        step_name: String,
        op_name: String,
        params: Vec<i64>,
    },
    /// Type 3: literal parameter value.
    Literal(TypedValue),
    /// Type 4: variable definition `[name, kind, value_node_id]`.
    VarDef {
        name: String,
        kind: i64,
        value_node: i64,
    },
    /// Type 5: variable reference `[name]`.
    VarRef { name: String },
    /// Type 6: expression wrapper `[kind, target_node_id]`.
    ExprWrap { kind: i64, target_node: i64 },
    /// Type 7: history folder/group node (when present).
    Group {
        name: Option<String>,
        children: Vec<i64>,
    },
    /// Node that failed decoding without aborting the rest of the tree.
    Damaged { reason: String },
}

/// One modeling step extracted in DFS display order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StepNode {
    pub(crate) id: i64,
    pub(crate) version: Option<i64>,
    pub(crate) secondary_version: Option<i64>,
    pub(crate) step_name: String,
    pub(crate) op_name: String,
    pub(crate) params: Vec<i64>,
    pub(crate) suppressed: bool,
}

impl StepNode {
    /// A loss of this step; `what` completes the sentence that names it.
    pub(crate) fn note(&self, code: Shapr3dLossCode, what: impl std::fmt::Display) -> LossNote {
        code.note(format!("{} step `{}` {what}", self.op_name, self.id))
    }

    /// The loss of `count` references that name nothing in the model.
    pub(crate) fn unresolved(&self, count: usize, what: &str) -> Option<LossNote> {
        (count > 0).then(|| {
            self.note(
                Shapr3dLossCode::HistoryReferenceUnresolved,
                format!("keeps {count} unresolved {what}(s)"),
            )
        })
    }
}

/// Reads the child identifiers of a node; `None` marks an entry that is no integer.
pub(super) fn node_ids(ids: impl Iterator<Item = Option<i64>>) -> Result<Vec<i64>, String> {
    ids.collect::<Option<_>>()
        .ok_or_else(|| "node identifier array contains non-integer entry".to_owned())
}

/// One variable definition extracted from a root type-4 node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VarDefNode {
    pub(crate) id: i64,
    pub(crate) position: Option<u32>,
    pub(crate) name: String,
    pub(crate) kind: i64,
    pub(crate) value_node: i64,
}

/// Complete decoded `HistoryTreeNodes` graph for one workspace.
#[derive(Debug, Clone)]
pub(crate) struct HistoryTree {
    pub(crate) encoding: Option<HistoryEncoding>,
    pub(crate) root_id: Option<i64>,
    pub(crate) nodes: BTreeMap<i64, HistoryNode>,
    pub(crate) steps: Vec<StepNode>,
    /// Every step node in display order with its operation name, also a
    /// damaged one: the call records of a step follow this order.
    pub(crate) ranked: Vec<(i64, Option<String>)>,
    /// Step nodes that do not decode, with the operation name that still reads.
    pub(crate) damaged_steps: BTreeMap<i64, Option<String>>,
    pub(crate) var_defs: Vec<VarDefNode>,
    pub(crate) suppressed_ids: BTreeSet<i64>,
    pub(crate) suppression_unread: bool,
    pub(crate) damaged_nodes: Vec<(i64, String)>,
    pub(crate) scan_capped: bool,
}

impl HistoryTree {
    /// Load `HistoryTreeNodes` and `Settings.HistorySuppressedNodes`.
    /// Returns `Ok(None)` when the workspace has no `HistoryTreeNodes` table.
    pub(crate) fn load(
        db: &SqliteDb<'_>,
        settings: &BTreeMap<String, String>,
    ) -> Result<Option<Self>, CodecError> {
        if !db.has_table("HistoryTreeNodes") {
            return Ok(None);
        }
        let (suppressed_ids, suppression_unread) =
            parse_suppressed_nodes(settings.get("HistorySuppressedNodes"));
        let mut nodes: BTreeMap<i64, HistoryNode> = BTreeMap::new();
        let mut damaged_nodes: Vec<(i64, String)> = Vec::new();
        let mut damaged_steps = BTreeMap::new();
        let mut root_id: Option<i64> = None;
        let mut encoding: Option<HistoryEncoding> = None;

        let outcome = db.scan_table("HistoryTreeNodes", |row| {
            let SqliteValue::Int(node_id) = row.get("HistoryTreeNodeID") else {
                damaged_nodes.push((-1, "row missing integer HistoryTreeNodeID".to_owned()));
                return Ok(());
            };
            let SqliteValue::Int(node_type) = row.get("HistoryTreeNodeType") else {
                let reason = "row missing integer HistoryTreeNodeType".to_owned();
                damaged_nodes.push((node_id, reason.clone()));
                nodes.insert(node_id, HistoryNode::Damaged { reason });
                return Ok(());
            };
            let prop_val = row.get("Properties");
            let prop_bytes = match &prop_val {
                SqliteValue::Blob(bytes) => Some(bytes.as_ref()),
                SqliteValue::Text(text) => Some(text.as_bytes()),
                _ => None,
            };
            let Some(bytes) = prop_bytes else {
                let reason = "row missing Properties payload".to_owned();
                damaged_nodes.push((node_id, reason.clone()));
                nodes.insert(node_id, HistoryNode::Damaged { reason });
                return Ok(());
            };
            let first_non_ws = bytes.iter().copied().find(|b| !b.is_ascii_whitespace());
            let row_enc = if first_non_ws == Some(b'{') {
                HistoryEncoding::Json
            } else {
                HistoryEncoding::MessagePack
            };
            encoding.get_or_insert(row_enc);
            let parsed = match row_enc {
                HistoryEncoding::Json => json_nodes::decode_node(node_type, bytes),
                HistoryEncoding::MessagePack => mp_nodes::decode_node(node_type, bytes),
            };
            match parsed {
                Ok(node) => {
                    if node_type == 0 && root_id.is_none() {
                        root_id = Some(node_id);
                    }
                    nodes.insert(node_id, node);
                }
                Err(reason) => {
                    if node_type == 2 {
                        damaged_steps.insert(node_id, damaged_step_op(bytes));
                    }
                    damaged_nodes.push((node_id, reason.clone()));
                    nodes.insert(node_id, HistoryNode::Damaged { reason });
                }
            }
            Ok(())
        })?;

        let mut tree = Self {
            encoding,
            root_id,
            nodes,
            steps: Vec::new(),
            ranked: Vec::new(),
            damaged_steps,
            var_defs: Vec::new(),
            suppressed_ids,
            suppression_unread,
            damaged_nodes,
            scan_capped: outcome == ScanOutcome::Capped,
        };
        tree.collect_ordered_entries();
        Ok(Some(tree))
    }

    /// Look up any node by identifier.
    pub(crate) fn node(&self, node_id: i64) -> Option<&HistoryNode> {
        self.nodes.get(&node_id)
    }

    /// Look up a literal value node by identifier.
    pub(crate) fn literal(&self, node_id: i64) -> Option<&TypedValue> {
        match self.nodes.get(&node_id)? {
            HistoryNode::Literal(value) => Some(value),
            _ => None,
        }
    }

    /// Walk from the root node in DFS pre-order so steps follow display order
    /// rather than `HistoryTreeNodeID` order. Uses an explicit stack and a
    /// visited set so cycles or corrupted edges cannot loop or overflow.
    fn collect_ordered_entries(&mut self) {
        let Some(root_id) = self.root_id else {
            return;
        };
        let mut stack: Vec<i64> = vec![root_id];
        let mut visited: BTreeSet<i64> = BTreeSet::new();

        while let Some(node_id) = stack.pop() {
            if !visited.insert(node_id) {
                continue;
            }
            let Some(node) = self.nodes.get(&node_id) else {
                continue;
            };
            match node {
                HistoryNode::Root { children } | HistoryNode::Group { children, .. } => {
                    let mut pushed = BTreeSet::new();
                    for &child in children.iter().rev() {
                        if !visited.contains(&child) && pushed.insert(child) {
                            stack.push(child);
                        }
                    }
                }
                HistoryNode::Step {
                    version,
                    secondary_version,
                    step_name,
                    op_name,
                    params,
                } => {
                    self.ranked.push((node_id, Some(op_name.clone())));
                    self.steps.push(StepNode {
                        id: node_id,
                        version: *version,
                        secondary_version: *secondary_version,
                        step_name: step_name.clone(),
                        op_name: op_name.clone(),
                        params: params.clone(),
                        suppressed: self.suppressed_ids.contains(&node_id),
                    });
                }
                HistoryNode::VarDef {
                    name,
                    kind,
                    value_node,
                } => {
                    let position = u32::try_from(self.var_defs.len()).ok();
                    self.var_defs.push(VarDefNode {
                        id: node_id,
                        position,
                        name: name.clone(),
                        kind: *kind,
                        value_node: *value_node,
                    });
                }
                HistoryNode::Damaged { .. } => {
                    if let Some(op_name) = self.damaged_steps.get(&node_id) {
                        self.ranked.push((node_id, op_name.clone()));
                    }
                }
                HistoryNode::List { .. }
                | HistoryNode::Literal(_)
                | HistoryNode::VarRef { .. }
                | HistoryNode::ExprWrap { .. } => {}
            }
        }
    }
}

/// The operation name of a step node that does not decode in full.
fn damaged_step_op(bytes: &[u8]) -> Option<String> {
    if let Ok(value) = cadmpeg_core::serde_erase::json::from_slice::<Value>(bytes) {
        return json_nodes::step_op_name(value.as_object()?).map(str::to_owned);
    }
    let value = msgpack::decode(bytes).ok()?;
    mp_nodes::step_op_name(value.as_array()?).map(str::to_owned)
}

/// Parse `Settings.HistorySuppressedNodes` (`{"nodes":[id, ...]}`). The flag
/// is true when some part of a non-empty stored value does not read.
pub(crate) fn parse_suppressed_nodes(raw: Option<&String>) -> (BTreeSet<i64>, bool) {
    let mut out = BTreeSet::new();
    // An empty value stores no list.
    let Some(text) = raw.filter(|text| !text.is_empty()) else {
        return (out, false);
    };
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return (out, true);
    };
    let Some(nodes) = value.get("nodes").and_then(Value::as_array) else {
        return (out, true);
    };
    let mut unread = false;
    for item in nodes {
        match item.as_i64() {
            Some(id) => {
                out.insert(id);
            }
            None => unread = true,
        }
    }
    (out, unread)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_suppressed_nodes_json_and_ignores_malformed_values() {
        let valid = r#"{"nodes":[10,42,7]}"#.to_owned();
        assert_eq!(
            parse_suppressed_nodes(Some(&valid)).0,
            BTreeSet::from([7, 10, 42])
        );
        let empty = r#"{"nodes":[]}"#.to_owned();
        assert!(parse_suppressed_nodes(Some(&empty)).0.is_empty());
        let bad = "{not json".to_owned();
        assert!(parse_suppressed_nodes(Some(&bad)).0.is_empty());
        assert!(parse_suppressed_nodes(None).0.is_empty());
    }

    #[test]
    fn json_encoding_detection_skips_leading_whitespace() {
        let db_bytes = crate::test_support::sqlite_db_with_tables(&[crate::test_support::TableData {
            name: "HistoryTreeNodes",
            sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![crate::test_support::Field::Int(1), crate::test_support::Field::Int(0), crate::test_support::Field::Text("  \n\t{\"children\":[2]}")]),
                (2, vec![crate::test_support::Field::Int(2), crate::test_support::Field::Int(2), crate::test_support::Field::Text(" {\"version\":1,\"stepName\":\"S\",\"functionName\":\"Delete\",\"parameters\":[]}")]),
            ],
        }]);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &db_bytes,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .unwrap();
        let db = crate::sqlite::SqliteDb::open(root, &ctx).unwrap();
        let tree = HistoryTree::load(&db, &BTreeMap::new()).unwrap().unwrap();
        assert_eq!(tree.encoding, Some(HistoryEncoding::Json));
        assert!(tree.damaged_nodes.is_empty());
        assert_eq!(tree.steps.len(), 1);
        assert_eq!(tree.steps[0].id, 2);
        ctx.finish_session().unwrap();
    }

    #[test]
    fn collect_ordered_entries_deduplicates_duplicate_and_cyclic_children() {
        let mut nodes = BTreeMap::new();
        nodes.insert(
            1,
            HistoryNode::Root {
                children: vec![2, 2, 2, 3, 2, 1],
            },
        );
        nodes.insert(
            2,
            HistoryNode::Step {
                version: Some(1),
                secondary_version: None,
                step_name: "A".to_owned(),
                op_name: "Delete".to_owned(),
                params: Vec::new(),
            },
        );
        nodes.insert(
            3,
            HistoryNode::Group {
                name: Some("G".to_owned()),
                children: vec![2, 4, 4, 3, 1],
            },
        );
        nodes.insert(
            4,
            HistoryNode::Step {
                version: Some(1),
                secondary_version: None,
                step_name: "B".to_owned(),
                op_name: "Delete".to_owned(),
                params: Vec::new(),
            },
        );
        let mut tree = HistoryTree {
            encoding: Some(HistoryEncoding::MessagePack),
            root_id: Some(1),
            nodes,
            steps: Vec::new(),
            ranked: Vec::new(),
            damaged_steps: BTreeMap::new(),
            var_defs: Vec::new(),
            suppressed_ids: BTreeSet::new(),
            suppression_unread: false,
            damaged_nodes: Vec::new(),
            scan_capped: false,
        };
        tree.collect_ordered_entries();
        let ids: Vec<i64> = tree.steps.iter().map(|s| s.id).collect();
        assert_eq!(ids, vec![2, 4]);
    }

    #[test]
    fn damaged_step_op_follows_mp_step_header_layout() {
        // [1, "StepName", 42, "NotOp"]: a non-string sits between stepName and the next string.
        let bytes = [
            0x94, 0x01, 0xa8, b'S', b't', b'e', b'p', b'N', b'a', b'm', b'e', 42, 0xa5, b'N', b'o',
            b't', b'O', b'p',
        ];
        assert_eq!(damaged_step_op(&bytes), None);
        // [1, "StepName", "Delete", 42]: op_name sits immediately after stepName.
        let good = [
            0x94, 0x01, 0xa8, b'S', b't', b'e', b'p', b'N', b'a', b'm', b'e', 0xa6, b'D', b'e',
            b'l', b'e', b't', b'e', 42,
        ];
        assert_eq!(damaged_step_op(&good).as_deref(), Some("Delete"));
    }
}
