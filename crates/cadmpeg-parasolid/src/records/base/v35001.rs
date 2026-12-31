// SPDX-License-Identifier: Apache-2.0
//! Schema-35001 field lists: the schema-30100 lists with the lattice pointers
//! on `BODY`, the extra pointer before `type` on `REGION`, and 16
//! `legal_owners` flags on `ATTRIB_DEF`.

use super::super::{BorrowedField, DataType};
use super::v30100::{pointer, scalar};

pub(super) fn fields(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    Some(match kind {
        12 => &BODY,
        19 => &REGION,
        80 => &ATTRIB_DEF,
        _ => return super::v30100::fields(kind),
    })
}

pub(super) const fn assumes(kind: u16) -> bool {
    matches!(kind, 12 | 19 | 80)
}

pub(super) const MAXIMUM: u16 = super::v30100::MAXIMUM;

const BODY: [BorrowedField<'static>; 36] = [
    scalar("highest_node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("attribute_chains", 70),
    pointer("lattice", 1006),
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
    pointer("boundary_lattice", 1006),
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

const REGION: [BorrowedField<'static>; 9] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("body", 12),
    pointer("next", 19),
    pointer("previous", 19),
    pointer("shell", 13),
    pointer("reserved", 0),
    scalar("type", DataType::Char),
    pointer("owner", 12),
];

const ATTRIB_DEF: [BorrowedField<'static>; 7] = [
    pointer("next", 80),
    pointer("identifier", 79),
    scalar("type_id", DataType::Integer),
    BorrowedField::new("actions", DataType::Byte, 0, 8, true),
    pointer("field_names", 99),
    BorrowedField::new("legal_owners", DataType::Logical, 0, 16, true),
    BorrowedField::new("fields", DataType::Byte, 0, 1, true),
];
