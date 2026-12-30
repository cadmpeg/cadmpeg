// SPDX-License-Identifier: Apache-2.0
//! Bounded projections of body-local reference closures.
use super::{CutOptions, Document};
use crate::document::Arenas;
use crate::report::check::Finding;
use cadmpeg_core::CodecError;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(crate) struct Graph<'a> {
    nodes: Vec<(&'static str, &'a str)>,
    ids: BTreeMap<&'a str, usize>,
    edges: Vec<Vec<usize>>,
}

#[derive(Clone, Copy)]
enum OwnerState {
    Unknown,
    None,
    Body(usize),
}

impl<'a> Graph<'a> {
    pub(crate) fn add(&mut self, arena: &'static str, id: &'a str) {
        self.nodes.push((arena, id));
    }

    pub(crate) fn index(&mut self) {
        for (index, (_, id)) in self.nodes.iter().enumerate() {
            self.ids.entry(id).or_insert(index);
        }
        self.edges.resize_with(self.nodes.len(), Vec::new);
    }

    pub(crate) fn references<T: crate::schema::ArenaRecord + serde::Serialize>(
        &mut self,
        home: &str,
        field: &str,
        entity: &T,
    ) -> Result<(), CodecError> {
        let value =
            crate::hash::finite_json::to_json_value(entity).map_err(CodecError::malformed)?;
        let Some(&index) = self.ids.get(entity.record_identity()) else {
            return Ok(());
        };
        let mut record_edge = |path: &str, target: usize| {
            let root = path.split('.').next().unwrap_or_default();
            if !matches!(
                root,
                "source_object" | "product_definition" | "source_properties" | "source_content"
            ) && !matches!(self.nodes[target].0, "occurrences" | "product_definitions")
            {
                self.edges[index].push(target);
            }
        };
        if let Some(schema) = crate::give_up::restate::Schema::cadir() {
            for (path, target) in schema.references(home, field, &value, &|id| {
                self.ids.get_key_value(id).map(|(&key, _)| key)
            }) {
                if let Some(&target) = self.ids.get(target.as_str()) {
                    record_edge(&path, target);
                }
            }
        } else {
            crate::reference_walk::visit_edges(
                &value,
                "",
                true,
                &|id| self.ids.get(id).copied().into_iter().collect(),
                &mut |path, target| {
                    record_edge(path, target);
                    true
                },
            );
        }
        Ok(())
    }

    pub(crate) fn child(&mut self, parent: &str, child: &str) {
        if let (Some(&parent), Some(&child)) = (self.ids.get(parent), self.ids.get(child)) {
            self.edges[parent].push(child);
        }
    }

    fn owner(&self, index: usize, cache: &mut [OwnerState]) -> Option<usize> {
        match cache[index] {
            OwnerState::Body(owner) => return Some(owner),
            OwnerState::None => return None,
            OwnerState::Unknown => {}
        }
        let result = match self.nodes[index].0 {
            "bodies" => Some(index),
            "regions" | "shells" | "faces" | "loops" | "coedges" => {
                let parent = match self.nodes[index].0 {
                    "regions" => "bodies",
                    "shells" => "regions",
                    "faces" => "shells",
                    "loops" => "faces",
                    _ => "loops",
                };
                self.edges[index]
                    .iter()
                    .find(|target| self.nodes[**target].0 == parent)
                    .and_then(|target| self.owner(*target, cache))
            }
            _ => None,
        };
        cache[index] = result.map_or(OwnerState::None, OwnerState::Body);
        result
    }

    fn closure(&self, finding: &Finding) -> BTreeSet<String> {
        let mut owners = vec![OwnerState::Unknown; self.nodes.len()];
        let roots: BTreeSet<usize> = finding
            .entity
            .iter()
            .chain(&finding.related)
            .filter_map(|id| self.ids.get(id.as_str()).copied())
            .collect();
        let bodies: BTreeSet<usize> = roots
            .iter()
            .filter_map(|index| self.owner(*index, &mut owners))
            .collect();
        let whole_body = roots.iter().any(|index| self.nodes[*index].0 == "bodies");
        let mut incoming = vec![Vec::new(); self.nodes.len()];
        for (index, targets) in self.edges.iter().enumerate() {
            if !bodies.is_empty()
                && self
                    .owner(index, &mut owners)
                    .is_some_and(|owner| !bodies.contains(&owner))
            {
                continue;
            }
            for target in targets {
                if matches!(
                    (self.nodes[index].0, self.nodes[*target].0),
                    ("coedges", "edges")
                        | ("loops", "coedges")
                        | ("faces", "loops")
                        | ("shells", "faces")
                        | ("regions", "shells")
                        | ("bodies", "regions")
                ) {
                    incoming[*target].push(index);
                }
            }
        }
        let mut pending: Vec<_> = roots.iter().copied().collect();
        let mut keep = roots;
        while let Some(index) = pending.pop() {
            let outgoing = self.edges[index].iter().filter(|&&target| {
                whole_body
                    || !matches!(
                        (self.nodes[index].0, self.nodes[target].0),
                        ("bodies", "regions") | ("regions", "shells")
                    )
            });
            for &target in outgoing.chain(&incoming[index]) {
                if keep.insert(target) {
                    pending.push(target);
                }
            }
        }
        keep.into_iter()
            .map(|index| self.nodes[index].1.to_owned())
            .collect()
    }
}

macro_rules! declare_graph {
    ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        impl<'a> Arenas<'a> {
            fn repro_graph(self) -> Graph<'a> {
                use crate::schema::ArenaRecord;
                let mut graph = Graph::default();
                $(for entity in self.$home.$field.iter() {
                    graph.add(crate::document::arena_label!($field, $home), entity.record_identity());
                })*
                graph.index();
                graph
            }

            fn repro_edges(self, graph: &mut Graph<'a>) -> Result<(), CodecError> {
                $(for entity in self.$home.$field.iter() {
                    graph.references(stringify!($home), stringify!($field), entity)?;
                })*
                for region in &self.geometry.regions {
                    graph.child(region.body.as_str(), region.id.as_str());
                }
                for face in &self.geometry.faces {
                    graph.child(face.shell.as_str(), face.id.as_str());
                }
                Ok(())
            }
        }
    };
}

crate::document::every_arena_registry!(declare_graph);

/// Select body-local rows before applying serialization limits.
pub fn select(
    document: &Document,
    finding: &Finding,
    options: &CutOptions,
) -> Result<Option<Document>, CodecError> {
    let mut graph = document.arenas().repro_graph();
    let has_neutral_root = finding
        .entity
        .iter()
        .chain(&finding.related)
        .any(|id| graph.ids.contains_key(id.as_str()));
    if has_neutral_root {
        document.arenas().repro_edges(&mut graph)?;
    }
    let mut ids = graph.closure(finding);
    if ids.len() > options.max_rows {
        return Ok(None);
    }
    let mut selected = Document::empty();
    selected.fragment = true;
    selected.source = document
        .source
        .as_ref()
        .map(crate::provenance::SourceMeta::repro_header);
    selected.tolerances = document.tolerances;
    selected.up_axis = document.up_axis;
    selected.geometry = document.geometry.repro_select(&ids);
    selected.model = document.model.repro_select(&ids);
    selected.design = document.design.repro_select(&ids);
    selected.process = document.process.repro_select(&ids);
    let mut streams: BTreeSet<String> = finding
        .entity
        .iter()
        .chain(&finding.related)
        .filter(|id| !graph.ids.contains_key(id.as_str()))
        .filter_map(|id| stream(id))
        .collect();
    let companions: Vec<String> = streams
        .iter()
        .filter_map(|scope| {
            scope
                .strip_suffix("/BulkStream.dat")
                .map(|prefix| format!("{prefix}/MetaStream.dat"))
        })
        .collect();
    streams.extend(companions);
    let mut native_bytes = 0usize;
    let mut row_count = selected.entity_count();
    for (codec, namespace) in &document.native.0 {
        for (arena, records) in namespace.arenas() {
            let mut rows = Vec::new();
            for record in records.iter().filter(|record| {
                let id = record.id();
                id.match_indices(':')
                    .nth(1)
                    .is_some_and(|(end, _)| streams.contains(&id[..end]))
            }) {
                if row_count >= options.max_rows {
                    return Ok(None);
                }
                let Some(bytes) = native_bytes
                    .checked_add(record.text_len())
                    .filter(|bytes| *bytes <= options.max_serialized_bytes)
                else {
                    return Ok(None);
                };
                native_bytes = bytes;
                row_count += 1;
                rows.push(record.clone());
            }
            if !rows.is_empty() {
                selected
                    .native
                    .namespace_any_mut(codec.clone())
                    .arenas_mut()
                    .insert(arena.clone(), rows);
            }
        }
    }
    if !selected.native.0.is_empty() {
        let mut referenced = BTreeSet::new();
        for namespace in selected.native.0.values() {
            for record in namespace.arenas().values().flatten() {
                let value = crate::hash::finite_json::to_json_value(record)
                    .map_err(CodecError::malformed)?;
                crate::reference_walk::visit_edges(
                    &value,
                    "",
                    true,
                    &|id| graph.ids.get(id).copied().into_iter().collect(),
                    &mut |_, index| {
                        referenced.insert(graph.nodes[index].1.to_owned());
                        true
                    },
                );
            }
        }
        if !referenced.is_empty() {
            if !has_neutral_root {
                document.arenas().repro_edges(&mut graph)?;
            }
            let mut expanded = finding.clone();
            expanded.related.extend(referenced);
            let before = ids.len();
            ids.extend(graph.closure(&expanded));
            if ids.len() > options.max_rows {
                return Ok(None);
            }
            if ids.len() != before {
                selected.geometry = document.geometry.repro_select(&ids);
                selected.model = document.model.repro_select(&ids);
                selected.design = document.design.repro_select(&ids);
                selected.process = document.process.repro_select(&ids);
            }
        }
    }
    drop(graph);
    let projection = match super::project(&selected, options) {
        Ok(projection) => String::from_utf8(projection).map_err(CodecError::malformed)?,
        Err(CodecError::Malformed(message) | CodecError::InvalidInput(message))
            if message.contains("fragment byte limit exceeded")
                || message.contains("fragment row limit exceeded") =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let mut value = crate::json_text::replay::value(&projection).map_err(CodecError::malformed)?;
    for home in crate::document::ArenaHome::ALL {
        let Some(arenas) = value[home.as_str()].as_object_mut() else {
            continue;
        };
        for (arena, rows) in arenas {
            if let Some(rows) = rows.as_array_mut() {
                for row in rows {
                    if let Some(object) = row.as_object_mut() {
                        object.remove("source_object");
                        object.remove("product_definition");
                        if let Some(children) = (arena == "regions")
                            .then(|| object.get_mut("shells"))
                            .flatten()
                            .and_then(Value::as_array_mut)
                        {
                            children.retain(|id| id.as_str().is_some_and(|id| ids.contains(id)));
                        }
                    }
                }
            }
        }
    }
    Document::from_projection(value)
        .map(Some)
        .map_err(CodecError::malformed)
}

fn stream(id: &str) -> Option<String> {
    let mut parts = id.splitn(3, ':');
    Some(format!("{}:{}", parts.next()?, parts.next()?))
}
