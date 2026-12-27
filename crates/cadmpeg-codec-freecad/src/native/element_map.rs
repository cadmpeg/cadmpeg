// SPDX-License-Identifier: Apache-2.0
//! Admitted native element-map nodes and persistent-name bindings.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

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

    pub(crate) fn root(&self) -> &ElementMapNode {
        &self.0[self.0.len() - 1]
    }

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

    pub(crate) fn iter(&self) -> std::slice::Iter<'_, ElementMapNode> {
        self.0.iter()
    }
}

/// The persistent names of one element map, indexed by node and kind.
pub(crate) struct NameResolver<'a> {
    root: usize,
    groups: HashMap<(usize, &'a str), GroupIndex<'a>>,
}

struct GroupIndex<'a> {
    names: &'a [Vec<ElementMappedName>],
    /// By start. The stored order decides between children that overlap.
    children: Vec<ChildRange<'a>>,
}

struct ChildRange<'a> {
    order: usize,
    offset: usize,
    end: usize,
    /// The largest `end` up to here.
    reach: usize,
    index: usize,
    map: Option<usize>,
    postfix: &'a str,
}

impl<'a> ChildRange<'a> {
    fn read(order: usize, descriptor: &'a str) -> Option<Self> {
        let mut fields = descriptor.split_ascii_whitespace();
        let mut number = || fields.next()?.parse::<usize>().ok();
        let (index, offset, count) = (number()?, number()?, number()?);
        let _tag = fields.next()?;
        let map = fields.next()?.parse::<usize>().ok()?;
        let postfix = fields.next()?;
        let end = offset.checked_add(count)?;
        index.checked_add(count)?;
        (count > 0).then_some(Self {
            order,
            offset,
            end,
            reach: end,
            index,
            map: map.checked_sub(1),
            postfix: if postfix == "0" { "" } else { postfix },
        })
    }
}

impl GroupIndex<'_> {
    fn child(&self, source_index: usize) -> Option<&ChildRange<'_>> {
        let after = self
            .children
            .partition_point(|child| child.offset < source_index);
        self.children[..after]
            .iter()
            .rev()
            .take_while(|child| child.reach >= source_index)
            .filter(|child| child.end >= source_index)
            .min_by_key(|child| child.order)
    }
}

impl<'a> NameResolver<'a> {
    pub(crate) fn new(nodes: &'a ElementMapNodes) -> Self {
        let mut groups = HashMap::new();
        for (node, group) in nodes
            .iter()
            .enumerate()
            .flat_map(|(index, node)| node.groups.iter().map(move |group| (index, group)))
        {
            groups
                .entry((node, group.indexed_name.as_str()))
                .or_insert_with(|| {
                    let mut children = group
                        .children
                        .iter()
                        .enumerate()
                        .filter_map(|(order, descriptor)| ChildRange::read(order, descriptor))
                        .collect::<Vec<_>>();
                    children.sort_by_key(|child| child.offset);
                    let mut reach = 0;
                    for child in &mut children {
                        reach = reach.max(child.end);
                        child.reach = reach;
                    }
                    GroupIndex {
                        names: &group.names,
                        children,
                    }
                });
        }
        Self {
            root: nodes.0.len() - 1,
            groups,
        }
    }

    pub(crate) fn resolve(&self, indexed_name: &str, source_index: usize) -> Option<String> {
        let mut node = self.root;
        let mut element = source_index;
        let mut postfixes = Vec::new();
        let mut name = loop {
            if element == 0 {
                return None;
            }
            let group = self.groups.get(&(node, indexed_name))?;
            let own = group
                .names
                .get(element)
                .and_then(|entries| entries.first())
                .map(|entry| entry.resolved.as_deref().unwrap_or(&entry.encoded))
                .filter(|name| !name.is_empty());
            if let Some(own) = own {
                break own.to_owned();
            }
            let child = group.child(element)?;
            element = element - child.offset - 1 + child.index;
            postfixes.push(child.postfix);
            let Some(map) = child.map else {
                break format!("{indexed_name}{element}");
            };
            node = map;
        };
        name.extend(postfixes.into_iter().rev());
        Some(name)
    }
}

impl std::ops::Index<usize> for ElementMapNodes {
    type Output = ElementMapNode;
    fn index(&self, index: usize) -> &Self::Output {
        &self.0[index]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ElementMapNode {
    pub(crate) map_id: u64,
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
