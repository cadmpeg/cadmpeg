// SPDX-License-Identifier: Apache-2.0
//! `()`-returning wrappers over internal parsers for the `cadmpeg-fuzz` targets.
//!
//! Each wrapper feeds arbitrary bytes to one internal parser and discards the
//! result. The contract is that no input may panic.

#![doc(hidden)]

/// Exercise `V5_CFV2` container stream-directory parsing.
pub fn container_directory(data: &[u8]) {
    let outer = crate::container::parse_outer_stream_directory(data);
    let _probe = crate::container::nested_store::select(data, outer.as_ref());
}

/// Exercise `b5 03` object-stream graph parsing.
pub fn b5_parse(data: &[u8]) {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::desktop();
    let Ok((ctx, _)) = cadmpeg_core::decode::DecodeContext::from_root_bytes(data, &arena, &policy)
    else {
        return;
    };
    let _probe =
        crate::families::b5::graph::parse(&ctx, data, &mut crate::nurbs::LaneRefusals::new());
}

/// Exercise `e5 0d 03` topology parsing and orientation solving.
pub fn e5_topology(data: &[u8]) {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::desktop();
    let Ok((_ctx, _)) = cadmpeg_core::decode::DecodeContext::from_root_bytes(data, &arena, &policy)
    else {
        return;
    };
    let _probe = crate::families::e5::graph::parse_topology(data);
}

/// Exercise standard-family vertex-record scanning.
pub fn geometry_vertices(data: &[u8]) {
    let _probe = crate::wire::records::scan_vertex_records(data).count();
}

/// Exercise standard-family surface-prefix extraction.
pub fn geometry_surface_prefixes(data: &[u8]) {
    let _probe = crate::families::standard::records::surface_prefixes(data);
}

/// Exercise A5 freeform surface extraction.
pub fn geometry_a5_surfaces(data: &[u8]) {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::desktop();
    let Ok((ctx, _)) = cadmpeg_core::decode::DecodeContext::from_root_bytes(data, &arena, &policy)
    else {
        return;
    };
    let _probe = crate::families::a5a8::records::a5_surfaces(
        &ctx,
        data,
        &mut crate::nurbs::LaneRefusals::new(),
    );
}

/// Exercise A8 NURBS surface extraction.
pub fn geometry_a8_surfaces(data: &[u8]) {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::desktop();
    let Ok((ctx, _)) = cadmpeg_core::decode::DecodeContext::from_root_bytes(data, &arena, &policy)
    else {
        return;
    };
    let _probe = crate::families::a5a8::records::a8_surfaces(
        &ctx,
        data,
        &mut crate::nurbs::LaneRefusals::new(),
    );
}

/// Exercise the face boundaries of a standard or FBB-only spine, with every edge
/// row on the first face.
pub fn standard_topology(data: &[u8]) {
    use crate::families::standard::decode::stored_boundaries::StoredBoundaries;
    use crate::families::standard::fbb;
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::desktop();
    let Ok((ctx, _)) = cadmpeg_core::decode::DecodeContext::from_root_bytes(data, &arena, &policy)
    else {
        return;
    };
    let Some(edges) = fbb::standard_edge_count(&ctx, data)
        .ok()
        .flatten()
        .or_else(|| fbb::fbb_only_edge_count(data))
    else {
        return;
    };
    let tables = crate::visualization_table::VisualizationTables::read(data);
    let owners = (0..edges).map(|_| [0, 0]).collect::<Vec<_>>();
    let _probe = StoredBoundaries::read(&ctx, &tables, data, &owners, &[]);
}

/// Exercise `7C0B` value-block parsing.
pub fn value_blocks(data: &[u8]) {
    let _probe = crate::value_block::parse(data);
}

/// Exercise `7C08` object-graph parsing.
pub fn object_graph(data: &[u8]) {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::desktop();
    let Ok((_ctx, _)) = cadmpeg_core::decode::DecodeContext::from_root_bytes(data, &arena, &policy)
    else {
        return;
    };
    let _probe = crate::object_graph::parse(data);
    let segments = crate::container::finjpl_segments(&crate::container::BodyExtent::whole(data));
    let _probe = crate::object_graph::surface_aliases(data, &segments);
}

/// Exercise `7C02` string-catalog parsing.
pub fn catalog(data: &[u8]) {
    let _probe = crate::catalog::parse(data, &[]);
}

/// Exercise zero-entity record inventory parsing.
pub fn zero_entity(data: &[u8]) {
    let _probe = crate::families::zero_entity::records::zero_entity_record_inventory(data);
}

/// Exercise naming-report parsing.
pub fn naming_report(data: &[u8]) {
    let segments = crate::container::finjpl_segments(&crate::container::BodyExtent::whole(data));
    let _probe = crate::naming_report::read(data, &segments);
}

/// Exercise legacy object runs, their design records, and the restatement of
/// the records.
pub fn legacy_run(data: &[u8]) {
    use crate::legacy_entity::{restatement::DesignSource, RunStreams};
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::desktop();
    let Ok((ctx, _)) = cadmpeg_core::decode::DecodeContext::from_root_bytes(data, &arena, &policy)
    else {
        return;
    };
    let Ok(streams) = RunStreams::of_charged(&ctx, data) else {
        return;
    };
    let runs = streams.runs();
    for run in &runs {
        let _probe = run.at_file_offsets();
    }
    let _probe = DesignSource::new(&ctx, data, &runs, None).map(|source| source.bytes().len());
}

/// Exercise visualization-point tables and compact face meshes.
pub fn display_tables(data: &[u8]) {
    let _probe = crate::visualization_table::VisualizationTables::read(data);
    let _probe = crate::compact_mesh::stored_positions(data);
}
