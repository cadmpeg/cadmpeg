// SPDX-License-Identifier: Apache-2.0
//! Admitted native element-map nodes and persistent-name bindings.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One persisted element map owned by an exact-shape property.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ElementMapRecord {
    /// Stable map identity.
    pub(crate) id: String,
    /// Owning shape property identity.
    pub(crate) property: String,
    /// Version discriminator carried by the shape value.
    pub(crate) version: String,
    /// Document string-table index used by mapped names.
    pub(crate) hasher_index: Option<usize>,
    /// Referenced side entry, or `None` for inline data.
    pub(crate) source_entry: Option<String>,
    /// Native map identity.
    pub(crate) map_id: u64,
    /// Optional XML element-map count retained as metadata; it does not frame
    /// or have to equal the native map stream.
    pub(crate) declared_count: Option<usize>,
    /// Ordered postfix dictionary.
    pub(crate) postfixes: Vec<String>,
    /// Ordered child-map records; the last record is the owning shape map.
    pub(crate) maps: ElementMapNodes,
}

/// A nonempty sequence whose last node is the owning shape map.
///
/// The one-based node index belongs to the serialized sequence, so it is
/// checked while that sequence is admitted and derived again when it is
/// written. An admitted node cannot carry an index that disagrees with its
/// position.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "Vec<ElementMapNodeWire>")]
pub(crate) struct ElementMapNodes(Vec<ElementMapNode>);

impl TryFrom<Vec<ElementMapNode>> for ElementMapNodes {
    type Error = String;

    fn try_from(nodes: Vec<ElementMapNode>) -> Result<Self, Self::Error> {
        if nodes.is_empty() {
            return Err("maps must contain a root node".to_owned());
        }
        for (position, node) in nodes.iter().enumerate() {
            let node_index = position + 1;
            for group in &node.groups {
                for (child_index, descriptor) in group.children.iter().enumerate() {
                    let location = || {
                        format!(
                            "element-map node {node_index} group {} child {child_index}",
                            group.indexed_name
                        )
                    };
                    let mut fields = descriptor.split_ascii_whitespace();
                    let words: [Option<&str>; 7] = std::array::from_fn(|_| fields.next());
                    let [Some(index), Some(offset), Some(count), Some(tag), Some(map), Some(_), Some(string_ids)] =
                        words
                    else {
                        return Err(format!(
                            "{} descriptor must contain seven fields",
                            location()
                        ));
                    };
                    if fields.next().is_some() {
                        return Err(format!(
                            "{} descriptor must contain seven fields",
                            location()
                        ));
                    }
                    let mut string_ids = string_ids.split('.');
                    if string_ids.next() != Some("0")
                        || string_ids.any(|id| id.parse::<i64>().is_err())
                    {
                        return Err(format!(
                            "{} has an invalid child string-id list",
                            location()
                        ));
                    }
                    for (name, word) in [
                        ("index", index),
                        ("offset", offset),
                        ("count", count),
                        ("tag", tag),
                        ("mapIndex", map),
                    ] {
                        let value = word
                            .parse::<i64>()
                            .map_err(|_| format!("{} has an invalid {name}", location()))?;
                        if name != "tag" && i32::try_from(value).is_err() {
                            return Err(format!(
                                "{} {name} exceeds signed 32-bit range",
                                location()
                            ));
                        }
                        if matches!(name, "index" | "offset") && value < 0 {
                            return Err(format!("{} has a negative {name}", location()));
                        }
                        if name == "mapIndex"
                            && usize::try_from(value).map_or(true, |index| index >= node_index)
                        {
                            return Err(format!(
                                "{} mapIndex {value} does not name a prior map",
                                location()
                            ));
                        }
                    }
                }
            }
        }
        Ok(Self(nodes))
    }
}

impl TryFrom<Vec<ElementMapNodeWire>> for ElementMapNodes {
    type Error = String;

    fn try_from(wire_nodes: Vec<ElementMapNodeWire>) -> Result<Self, Self::Error> {
        let mut nodes = Vec::new();
        for (position, wire) in wire_nodes.into_iter().enumerate() {
            // Every position is below the vector's representable length.
            let expected_index = position + 1;
            if wire.index != expected_index {
                return Err(format!(
                    "maps[{position}].index must equal {expected_index}, got {}",
                    wire.index
                ));
            }
            nodes.push(ElementMapNode {
                map_id: wire.map_id,
                groups: wire.groups,
            });
        }
        Self::try_from(nodes)
    }
}

impl Serialize for ElementMapNodes {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeSeq;

        let mut sequence = serializer.serialize_seq(Some(self.0.len()))?;
        for (position, node) in self.0.iter().enumerate() {
            sequence.serialize_element(&ElementMapNodeWireRef {
                index: position + 1,
                map_id: node.map_id,
                groups: &node.groups,
            })?;
        }
        sequence.end()
    }
}

impl From<ElementMapNodes> for Vec<ElementMapNode> {
    fn from(nodes: ElementMapNodes) -> Self {
        nodes.0
    }
}

impl ElementMapNodes {
    /// Construct one root from legacy name groups, which have no child maps.
    pub(crate) fn from_root_names(
        map_id: u64,
        groups: BTreeMap<String, Vec<Vec<ElementMappedName>>>,
    ) -> Self {
        let mut root_groups = Vec::new();
        for (indexed_name, names) in groups {
            root_groups.push(ElementMapGroup {
                indexed_name,
                children: Vec::new(),
                names,
            });
        }
        Self(vec![ElementMapNode {
            map_id,
            groups: root_groups,
        }])
    }

    /// Returns the owning shape map.
    pub(crate) fn root(&self) -> &ElementMapNode {
        &self.0[self.0.len() - 1]
    }

    /// Add a topology binding without exposing child-map descriptors for mutation.
    pub(crate) fn bind_root_topology(&mut self, indexed_name: &str, source_index: usize, id: &str) {
        let index = self.0.len() - 1;
        for group in &mut self.0[index].groups {
            if group.indexed_name != indexed_name {
                continue;
            }
            let Some(names) = group.names.get_mut(source_index) else {
                continue;
            };
            for name in names {
                if !name.topology_ids.iter().any(|existing| existing == id) {
                    name.topology_ids.push(id.to_owned());
                }
            }
        }
    }

    /// Resolve the mapped native name for 1-based `(indexed_name, source_index)`
    /// from the root map, walking child-map descriptors where present.
    pub(crate) fn resolve_name(&self, indexed_name: &str, source_index: usize) -> Option<String> {
        let root = self.0.len().checked_sub(1)?;
        self.resolve_in_node(root, indexed_name, source_index, 0)
    }

    fn resolve_in_node(
        &self,
        node_index: usize,
        indexed_name: &str,
        source_index: usize,
        depth: usize,
    ) -> Option<String> {
        if depth > self.0.len() || source_index == 0 {
            return None;
        }
        let group = self
            .0
            .get(node_index)?
            .groups
            .iter()
            .find(|group| group.indexed_name == indexed_name)?;
        if let Some(name) = group
            .names
            .get(source_index)
            .and_then(|entries| entries.first())
            .map(|entry| entry.resolved.as_deref().unwrap_or(entry.encoded.as_str()))
            .filter(|name| !name.is_empty())
        {
            return Some(name.to_owned());
        }
        for descriptor in &group.children {
            let mut fields = descriptor.split_ascii_whitespace();
            let [Some(index), Some(offset), Some(count), Some(_tag), Some(map_index), Some(postfix), Some(_string_ids)] =
                std::array::from_fn(|_| fields.next())
            else {
                continue;
            };
            let (Ok(index), Ok(offset), Ok(count), Ok(map_index)) = (
                index.parse::<usize>(),
                offset.parse::<usize>(),
                count.parse::<usize>(),
                map_index.parse::<usize>(),
            ) else {
                continue;
            };
            let Some(end) = offset.checked_add(count) else {
                continue;
            };
            if count == 0 || source_index <= offset || source_index > end {
                continue;
            }
            let Some(child_index) = source_index
                .checked_sub(offset)
                .and_then(|value| value.checked_sub(1))
                .and_then(|value| value.checked_add(index))
            else {
                continue;
            };
            let suffix = if postfix == "0" { "" } else { postfix };
            if map_index == 0 {
                return Some(format!("{indexed_name}{child_index}{suffix}"));
            }
            let base = self.resolve_in_node(map_index - 1, indexed_name, child_index, depth + 1)?;
            return Some(format!("{base}{suffix}"));
        }
        None
    }

    /// Returns nodes in serialized order.
    pub(crate) fn iter(&self) -> std::slice::Iter<'_, ElementMapNode> {
        self.0.iter()
    }
}

impl std::ops::Index<usize> for ElementMapNodes {
    type Output = ElementMapNode;
    fn index(&self, index: usize) -> &Self::Output {
        &self.0[index]
    }
}

/// One map node, including recursively referenced child maps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ElementMapNode {
    /// Native node identity.
    pub(crate) map_id: u64,
    /// Ordered indexed-element groups.
    pub(crate) groups: Vec<ElementMapGroup>,
}

#[derive(Deserialize)]
struct ElementMapNodeWire {
    index: usize,
    map_id: u64,
    groups: Vec<ElementMapGroup>,
}

#[derive(Serialize)]
struct ElementMapNodeWireRef<'a> {
    index: usize,
    map_id: u64,
    groups: &'a [ElementMapGroup],
}

/// Persistent-name chains for one native topology kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ElementMapGroup {
    /// Native indexed-name prefix such as `Face`, `Edge`, or `Vertex`.
    pub(crate) indexed_name: String,
    /// Child-map descriptors retained exactly.
    pub(crate) children: Vec<String>,
    /// One entry per transient indexed element, in index order.
    pub(crate) names: Vec<Vec<ElementMappedName>>,
}

/// One persistent mapped-name encoding and its neutral topology bindings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ElementMappedName {
    /// Exact encoded mapped name.
    pub(crate) encoded: String,
    /// Decoded base and postfix when all dictionary references are valid.
    pub(crate) resolved: Option<String>,
    /// Referenced persistent string identities.
    pub(crate) string_ids: Vec<i64>,
    /// Neutral topology ids for every placed occurrence of this element.
    pub(crate) topology_ids: Vec<String>,
}

#[cfg(test)]
mod tests;
