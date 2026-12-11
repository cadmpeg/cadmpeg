// SPDX-License-Identifier: Apache-2.0
//! Schema-30000 field lists: the base-13006 lists with the 30000 edits.

use super::super::{BorrowedField, DataType};
use super::v30100::{pointer, scalar};

/// The schema-30000 field list of `kind`.
pub(super) fn fields(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    Some(match kind {
        10 => &ASSEMBLY,
        12 => &BODY,
        101 => &WORLD,
        19 | 38 | 41 | 70 | 74 | 204 => return super::v30100::fields(kind),
        kind if assumes(kind) => return super::v30100::fields(kind),
        _ => return super::fields(super::BaseVersion::V13006, kind),
    })
}

/// Whether the list of `kind` is the assumed schema-30100 list of a mesh or
/// polyline type.
pub(super) const fn assumes(kind: u16) -> bool {
    matches!(kind, 185 | 189..=193 | 200 | 201)
}

/// The greatest node type of the schema-30000 field lists.
pub(super) const MAXIMUM: u16 = 205;

const ASSEMBLY: [BorrowedField<'static>; 19] = [
    scalar("highest_node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("attribute_chains", 70),
    pointer("list", 70),
    pointer("surface", 1006),
    pointer("curve", 1008),
    pointer("point", 29),
    pointer("mesh", 1006),
    pointer("polyline", 1008),
    pointer("key", 102),
    scalar("res_size", DataType::Real),
    scalar("res_linear", DataType::Real),
    pointer("ref_instance", 11),
    pointer("next", 10),
    pointer("previous", 10),
    scalar("state", DataType::Byte),
    pointer("owner", 101),
    scalar("type", DataType::Byte),
    pointer("sub_instance", 11),
];

const BODY: [BorrowedField<'static>; 33] = [
    scalar("highest_node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("attribute_chains", 70),
    pointer("surface", 1006),
    pointer("curve", 1008),
    pointer("point", 29),
    pointer("mesh", 1006),
    pointer("polyline", 1008),
    pointer("key", 102),
    scalar("res_size", DataType::Real),
    scalar("res_linear", DataType::Real),
    pointer("ref_instance", 11),
    pointer("next", 12),
    pointer("previous", 12),
    scalar("state", DataType::Byte),
    pointer("owner", 1040),
    scalar("body_type", DataType::Byte),
    scalar("nom_geom_state", DataType::Byte),
    pointer("shell", 13),
    pointer("boundary_surface", 1006),
    pointer("boundary_curve", 1008),
    pointer("boundary_point", 29),
    pointer("boundary_mesh", 1006),
    pointer("boundary_polyline", 1008),
    pointer("region", 19),
    pointer("edge", 16),
    pointer("vertex", 18),
    scalar("index_map_offset", DataType::Integer),
    pointer("index_map", 82),
    pointer("node_id_index_map", 82),
    pointer("schema_embedding_map", 82),
    pointer("child", 12),
    scalar("lowest_node_id", DataType::Integer),
];

const WORLD: [BorrowedField<'static>; 17] = [
    pointer("assembly", 10),
    pointer("attribute", 81),
    pointer("body", 12),
    pointer("transform", 100),
    pointer("surface", 1006),
    pointer("curve", 1008),
    pointer("point", 29),
    pointer("mesh", 1006),
    pointer("polyline", 1008),
    scalar("alive", DataType::Logical),
    pointer("attrib_def", 80),
    pointer("attdef_list", 74),
    scalar("highest_id", DataType::Integer),
    scalar("current_id", DataType::Integer),
    scalar("index_map_offset", DataType::Integer),
    pointer("index_map", 82),
    pointer("schema_embedding_map", 82),
];
