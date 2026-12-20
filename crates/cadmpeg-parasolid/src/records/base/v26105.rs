// SPDX-License-Identifier: Apache-2.0
//! Schema-26105 field lists: the base-13006 lists with the 26105 edits, and
//! the assumed list of the part-list type 176.

use super::super::{BorrowedField, DataType};
use super::v30100::{pointer, scalar, variable};

/// The schema-26105 field list of `kind`.
pub(super) fn fields(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    Some(match kind {
        12 => &BODY,
        19 => &super::v30100::REGION,
        70 => &super::v30100::LIST,
        74 => &super::v30100::POINTER_LIS_BLOCK,
        101 => &WORLD,
        PART_LIST => &PART_LIST_FIELDS,
        _ => return super::fields(super::BaseVersion::V13006, kind),
    })
}

/// Whether the list of `kind` is the assumed list of the part-list type.
pub(super) const fn assumes(kind: u16) -> bool {
    kind == PART_LIST
}

/// The greatest node type of the schema-26105 field lists.
pub(super) const MAXIMUM: u16 = 196;

/// The node type that lists the transmitted parts of a direct schema-26105
/// stream.
const PART_LIST: u16 = 176;

const PART_LIST_FIELDS: [BorrowedField<'static>; 5] = [
    scalar("n_entries", DataType::Integer),
    scalar("index_map_offset", DataType::Integer),
    pointer("next_block", PART_LIST),
    pointer("reference", 1001),
    variable("entries", DataType::Pointer, 1001),
];

const BODY: [BorrowedField<'static>; 30] = [
    scalar("highest_node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("attribute_chains", 70),
    pointer("surface", 1006),
    pointer("curve", 1008),
    pointer("point", 29),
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
    pointer("region", 19),
    pointer("edge", 16),
    pointer("vertex", 18),
    pointer("boundary_mesh", 1006),
    scalar("index_map_offset", DataType::Integer),
    pointer("index_map", 82),
    pointer("node_id_index_map", 82),
    pointer("schema_embedding_map", 82),
    pointer("child", 12),
    scalar("lowest_node_id", DataType::Integer),
];

const WORLD: [BorrowedField<'static>; 16] = [
    pointer("assembly", 10),
    pointer("attribute", 81),
    pointer("body", 12),
    pointer("transform", 100),
    pointer("surface", 1006),
    pointer("curve", 1008),
    pointer("point", 29),
    scalar("alive", DataType::Logical),
    pointer("attrib_def", 80),
    pointer("attdef_list", 74),
    scalar("highest_id", DataType::Integer),
    scalar("current_id", DataType::Integer),
    pointer("mesh", 1006),
    scalar("index_map_offset", DataType::Integer),
    pointer("index_map", 82),
    pointer("schema_embedding_map", 82),
];
