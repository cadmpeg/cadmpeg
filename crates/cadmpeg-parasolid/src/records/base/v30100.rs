// SPDX-License-Identifier: Apache-2.0
//! Schema-30100 field lists: the base-13006 lists with the 30100 edits, and
//! the node types that schema 30100 adds to base 13006.

use super::super::{BorrowedField, DataType};

/// The schema-30100 field list of `kind`.
pub(super) fn fields(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    Some(match kind {
        10 => &ASSEMBLY,
        12 => &BODY,
        19 => &REGION,
        38 => &INTERSECTION,
        41 => &LIMIT,
        70 => &LIST,
        74 => &POINTER_LIS_BLOCK,
        101 => &WORLD,
        185 => &POLYLINE_DATA,
        189 => &PSM_MESH,
        190 => &INTEGER_TOOTH,
        191 => &INTEGER_COMB,
        192 => &VECTOR_TOOTH,
        193 => &VECTOR_COMB,
        200 => &POLYLINE,
        201 => &MESH,
        204 => &INTERSECTION_DATA,
        _ => return super::fields(super::BaseVersion::V13006, kind),
    })
}

/// The greatest node type of the schema-30100 field lists.
pub(super) const MAXIMUM: u16 = 204;

pub(super) const fn pointer(name: &'static str, class: u16) -> BorrowedField<'static> {
    BorrowedField::new(name, DataType::Pointer, class, 0, true)
}

pub(super) const fn scalar(name: &'static str, data_type: DataType) -> BorrowedField<'static> {
    BorrowedField::new(name, data_type, 0, 0, true)
}

pub(super) const fn variable(
    name: &'static str,
    data_type: DataType,
    class: u16,
) -> BorrowedField<'static> {
    BorrowedField::new(name, data_type, class, 1, true)
}

const ASSEMBLY: [BorrowedField<'static>; 20] = [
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
    pointer("mesh_offset_data", 206),
];

const BODY: [BorrowedField<'static>; 34] = [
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
    pointer("mesh_offset_data", 206),
];

pub(super) const REGION: [BorrowedField<'static>; 8] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("body", 12),
    pointer("next", 19),
    pointer("previous", 19),
    pointer("shell", 13),
    scalar("type", DataType::Char),
    pointer("owner", 12),
];

const INTERSECTION: [BorrowedField<'static>; 12] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("owner", 1010),
    pointer("next", 1008),
    pointer("previous", 1008),
    pointer("geometric_owner", 141),
    scalar("sense", DataType::Char),
    BorrowedField::new("surface", DataType::Pointer, 1006, 2, true),
    pointer("chart", 40),
    pointer("start", 41),
    pointer("end", 41),
    pointer("intersection_data", 204),
];

const LIMIT: [BorrowedField<'static>; 3] = [
    scalar("type", DataType::Char),
    scalar("term_use", DataType::Char),
    variable("hvec", DataType::Hvec, 0),
];

pub(super) const LIST: [BorrowedField<'static>; 11] = [
    scalar("node_id", DataType::Integer),
    scalar("list_type", DataType::Byte),
    scalar("notransmit", DataType::Logical),
    pointer("owner", 1013),
    pointer("next", 70),
    pointer("previous", 70),
    scalar("list_length", DataType::Integer),
    scalar("block_length", DataType::Integer),
    scalar("finger_index", DataType::Integer),
    pointer("finger_block", 1012),
    pointer("list_block", 1012),
];

pub(super) const POINTER_LIS_BLOCK: [BorrowedField<'static>; 4] = [
    scalar("n_entries", DataType::Integer),
    scalar("index_map_offset", DataType::Integer),
    pointer("next_block", 74),
    variable("entries", DataType::Pointer, 1001),
];

const WORLD: [BorrowedField<'static>; 18] = [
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
    pointer("mesh_offset_data", 206),
];

const POLYLINE_DATA: [BorrowedField<'static>; 4] = [
    scalar("n_pvecs", DataType::Integer),
    scalar("closed", DataType::Logical),
    scalar("base_parm", DataType::Real),
    pointer("pvec", 85),
];

const PSM_MESH: [BorrowedField<'static>; 8] = [
    scalar("precision", DataType::Byte),
    pointer("owner", 201),
    pointer("position_pool", 193),
    pointer("normal_pool", 193),
    pointer("position_indices", 191),
    scalar("normal_type", DataType::Byte),
    pointer("normal_indices", 191),
    variable("combs", DataType::Pointer, 1042),
];

const INTEGER_TOOTH: [BorrowedField<'static>; 1] = [variable("values", DataType::Integer, 0)];

const INTEGER_COMB: [BorrowedField<'static>; 6] = [
    scalar("encoding", DataType::Byte),
    scalar("n_integers", DataType::Integer),
    scalar("n_max_integers", DataType::Integer),
    scalar("n_bits_per_integer", DataType::Integer),
    scalar("shift", DataType::Integer),
    variable("teeth", DataType::Pointer, 190),
];

const VECTOR_TOOTH: [BorrowedField<'static>; 1] = [variable("values", DataType::Real, 0)];

const VECTOR_COMB: [BorrowedField<'static>; 5] = [
    scalar("encoding", DataType::Byte),
    scalar("n_vectors", DataType::Integer),
    scalar("n_max_vectors", DataType::Integer),
    scalar("shift", DataType::Integer),
    variable("teeth", DataType::Pointer, 192),
];

const POLYLINE: [BorrowedField<'static>; 8] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("owner", 1010),
    pointer("next", 1008),
    pointer("previous", 1008),
    pointer("geometric_owner", 141),
    scalar("sense", DataType::Char),
    pointer("data", 185),
];

const MESH: [BorrowedField<'static>; 13] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("owner", 1007),
    pointer("next", 1006),
    pointer("previous", 1006),
    pointer("geometric_owner", 141),
    scalar("sense", DataType::Char),
    scalar("mesh_box", DataType::Box),
    pointer("transform", 100),
    pointer("rcv_key", 1041),
    scalar("rcv_index", DataType::Integer),
    pointer("psm_imesh", 189),
    pointer("pff_imesh", 188),
];

const INTERSECTION_DATA: [BorrowedField<'static>; 2] = [
    scalar("uv_type", DataType::Byte),
    variable("values", DataType::Real, 0),
];
