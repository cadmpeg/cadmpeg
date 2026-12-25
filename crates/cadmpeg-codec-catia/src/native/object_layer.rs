// SPDX-License-Identifier: Apache-2.0
//! The object graphs of a file, with the entity records and the catalog of
//! each (`catia.md` §7.3).

use std::collections::HashMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;

use super::entity_record::CatiaEntityRecord;
use super::projection::native_object_graph;
use super::{
    charge_class_text, feature_tree, CatiaCatalog, CatiaObjectGraph, CatiaOuterContainerBinding,
};
use crate::{catalog, entity_table, object_graph, value_block};

pub(crate) struct ObjectLayer {
    pub(crate) catalogs: Vec<CatiaCatalog>,
    pub(crate) object_graphs: Vec<CatiaObjectGraph>,
    pub(crate) entity_records: Vec<CatiaEntityRecord>,
    pub(super) value_blocks: Vec<value_block::ValueBlock>,
    /// Catalog candidates that the scan did not read.
    pub(super) bounded_catalogs: usize,
    /// Object-graph candidates that the scan did not read.
    pub(super) bounded_graphs: usize,
    /// Object heads whose form is assumed.
    pub(super) assumed_heads: usize,
}

/// The container structure around one object graph.
#[derive(Default)]
pub(super) struct GraphPlace {
    pub(super) finjpl_segment: Option<String>,
    pub(super) outer_container: Option<CatiaOuterContainerBinding>,
    /// Catalog offset of the legacy run that the graph restates.
    pub(super) legacy_run: Option<u64>,
}

impl ObjectLayer {
    /// The layer without the container structure around its graphs.
    #[cfg(test)]
    pub(crate) fn unplaced(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Self, CodecError> {
        Self::read(ctx, bytes, |_, _| GraphPlace::default())
    }

    /// The layer of `design`, recording which legacy run each restated graph
    /// comes from.
    pub(crate) fn for_design(
        ctx: &DecodeContext<'_>,
        design: &crate::legacy_entity::restatement::DesignSource<'_>,
    ) -> Result<Self, CodecError> {
        Self::read(ctx, design.bytes(), |offset, _| GraphPlace {
            legacy_run: design.run_of(offset),
            ..GraphPlace::default()
        })
    }

    /// `place` gives the container structure around the graph at an offset with
    /// a length.
    pub(super) fn read(
        ctx: &DecodeContext<'_>,
        bytes: &[u8],
        place: impl Fn(u64, u64) -> GraphPlace,
    ) -> Result<Self, CodecError> {
        let catalog::CatalogScan {
            mut catalogs,
            bounded_candidates,
        } = catalog::parse(bytes);
        let entity_runs = entity_table::parse_runs(ctx, bytes)?
            .into_iter()
            .filter_map(|run| {
                let end = run.last()?.pos.checked_add(run.last()?.total_len())?;
                (bytes.get(end) == Some(&0xde)).then_some((end + 1, run))
            })
            .collect::<HashMap<_, _>>();
        let roots = entity_runs
            .iter()
            .map(|(root, run)| (*root, run.len()))
            .collect::<HashMap<_, _>>();
        let mut value_blocks = value_block::parse(bytes);
        let object_graph::Scan {
            mut graphs,
            bounded_candidates: bounded_graphs,
            assumed_heads,
        } = object_graph::scan_with_inventory(bytes, &roots, &catalogs, &value_blocks);
        object_graph::filter_nested_inventory(&mut graphs, &mut value_blocks, &mut catalogs);
        let mut layer = Self {
            catalogs: catalogs
                .into_iter()
                .map(CatiaCatalog::from_source)
                .collect(),
            object_graphs: Vec::new(),
            entity_records: Vec::new(),
            value_blocks,
            bounded_catalogs: bounded_candidates,
            bounded_graphs,
            assumed_heads,
        };
        layer.pair(ctx, graphs, entity_runs, place)?;
        Ok(layer)
    }

    /// Give each graph its entity records, its catalog, and the classes that
    /// the definition prefixes name.
    fn pair(
        &mut self,
        ctx: &DecodeContext<'_>,
        graphs: Vec<object_graph::ObjectGraph>,
        mut entity_runs: HashMap<usize, Vec<entity_table::EntityRecord>>,
        place: impl Fn(u64, u64) -> GraphPlace,
    ) -> Result<(), CodecError> {
        let mut catalogs = HashMap::new();
        for catalog in &self.catalogs {
            catalogs.entry(catalog.byte_offset).or_insert(catalog);
        }
        for graph in graphs {
            let entities = entity_runs
                .remove(&graph.pos)
                .filter(|run| run.len() == graph.records.len())
                .unwrap_or_default();
            let GraphPlace {
                finjpl_segment,
                outer_container,
                legacy_run,
            } = place(u64_from_index(graph.pos), u64_from_index(graph.total_len));
            let (mut graph, mut entities) =
                native_object_graph(graph, entities, finjpl_segment, outer_container);
            graph.legacy_run = legacy_run;
            let catalog = graph
                .catalog_byte_offset
                .and_then(|offset| catalogs.get(&offset).copied());
            graph.catalog = catalog.map(|catalog| catalog.id.clone());
            for entity in &mut entities {
                entity.compact_class =
                    feature_tree::compact_class(ctx, entity.definition_prefix(), catalog)?;
                let class = usize::try_from(entity.ordinal)
                    .ok()
                    .and_then(|ordinal| graph.records.get_mut(ordinal))
                    .and_then(|record| record.class.as_mut());
                let (Some(class), Some(compact)) = (class, &entity.compact_class) else {
                    continue;
                };
                charge_class_text(ctx, &compact.entry, &compact.name)?;
                class.entry = Some(compact.entry.clone());
                class.name = Some(compact.name.clone());
            }
            self.entity_records.append(&mut entities);
            self.object_graphs.push(graph);
        }
        Ok(())
    }
}
