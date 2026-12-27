// SPDX-License-Identifier: Apache-2.0
//! Field lists of pre-11004 direct transmit schemas (`10004`, `9008`, `9003`,
//! and `7007`), each derived from base 11004 by removing the fields added in
//! later schemas.

use super::super::{BaseVersion, BorrowedField, DataType};
use super::v30100::{pointer, scalar};

/// Field list of schema `10004`, `9008`, `9003`, or `7007` for `kind`.
pub(super) fn fields_10004(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    Some(match kind {
        17 => &FIN,
        80 => &ATTRIB_DEF,
        _ => return super::fields(BaseVersion::V11004, kind),
    })
}

pub(super) fn fields_9008(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    Some(match kind {
        12 => &BODY_9008,
        _ => return fields_10004(kind),
    })
}

pub(super) fn fields_9003(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    Some(match kind {
        70 => &LIST_9003,
        _ => return fields_9008(kind),
    })
}

pub(super) fn fields_7007(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    Some(match kind {
        12 => &BODY_7007,
        _ => return fields_9003(kind),
    })
}

/// Whether `kind` uses a field list that differs from base 11004 under `10004`.
pub(super) const fn assumes_10004(kind: u16) -> bool {
    matches!(kind, 17 | 80)
}

/// Whether `kind` uses a field list that differs from base 11004 under `9008`.
pub(super) const fn assumes_9008(kind: u16) -> bool {
    matches!(kind, 12 | 17 | 80)
}

/// Whether `kind` uses a field list that differs from base 11004 under `9003` or `7007`.
pub(super) const fn assumes_9003_or_7007(kind: u16) -> bool {
    matches!(kind, 12 | 17 | 70 | 80)
}

/// The pre-11004 `FIN` field list (9 fields, without `attributes_features`).
pub(super) const FIN: [BorrowedField<'static>; 9] = [
    pointer("loop", 15),
    pointer("forward", 17),
    pointer("backward", 17),
    pointer("vertex", 18),
    pointer("other", 17),
    pointer("edge", 16),
    pointer("curve", 1008),
    pointer("next_at_vx", 17),
    scalar("sense", DataType::Char),
];

/// The pre-11004 `ATTRIB_DEF` field list (13 legal-owner flags).
pub(super) const ATTRIB_DEF: [BorrowedField<'static>; 6] = [
    pointer("next", 80),
    pointer("identifier", 79),
    scalar("type_id", DataType::Integer),
    BorrowedField::new("actions", DataType::Byte, 0, 8, true),
    BorrowedField::new("legal_owners", DataType::Logical, 0, 13, true),
    BorrowedField::new("fields", DataType::Byte, 0, 1, true),
];

/// The schema-9008 and schema-9003 `BODY` field list (22 fields, without
/// `nom_geom_state`).
pub(super) const BODY_9008: [BorrowedField<'static>; 22] = [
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
    pointer("owner", 101),
    scalar("body_type", DataType::Byte),
    pointer("shell", 13),
    pointer("boundary_surface", 1006),
    pointer("boundary_curve", 1008),
    pointer("boundary_point", 29),
    pointer("region", 19),
    pointer("edge", 16),
    pointer("vertex", 18),
];

/// The schema-7007 `BODY` field list (21 fields, without `owner` and
/// `nom_geom_state`).
pub(super) const BODY_7007: [BorrowedField<'static>; 21] = [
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
    scalar("body_type", DataType::Byte),
    pointer("shell", 13),
    pointer("boundary_surface", 1006),
    pointer("boundary_curve", 1008),
    pointer("boundary_point", 29),
    pointer("region", 19),
    pointer("edge", 16),
    pointer("vertex", 18),
];

/// The schema-9003 and schema-7007 `LIST` field list (11 fields, without
/// `notransmit`).
pub(super) const LIST_9003: [BorrowedField<'static>; 11] = [
    scalar("node_id", DataType::Integer),
    pointer("owner", 1013),
    pointer("next", 70),
    pointer("previous", 70),
    scalar("list_type", DataType::Integer),
    scalar("list_length", DataType::Integer),
    scalar("block_length", DataType::Integer),
    scalar("size_of_entry", DataType::Integer),
    pointer("list_block", 1012),
    pointer("finger_block", 1012),
    scalar("finger_index", DataType::Integer),
];
