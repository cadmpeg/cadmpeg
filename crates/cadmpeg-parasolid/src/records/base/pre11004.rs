// SPDX-License-Identifier: Apache-2.0
//! Field lists of pre-11004 direct transmit schemas (`1012`, `3000`, `4035`,
//! `4039`, `5054`, `5059`, `7007`, `9003`, `9008`, and `10004`), each derived
//! from base 11004 by removing or reordering the fields that differ in each
//! schema.

use super::super::{BaseVersion, BorrowedField, DataType};
use super::v30100::{pointer, scalar};

/// Field list of schema `1012` for `kind`.
pub(super) fn fields_1012(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    Some(match kind {
        12 => &BODY_1012,
        13 => &SHELL_1012,
        14 => &FACE_1012,
        16 => &EDGE_1012,
        17 => &FIN_1012,
        18 => &VERTEX_1012,
        31 => &CIRCLE_1012,
        38 => &INTERSECTION_1012,
        40 => &CHART_PRE,
        50 => &PLANE_1012,
        51 => &CYLINDER_1012,
        52 => &CONE_1012,
        53 => &SPHERE_1012,
        54 => &TORUS_1012,
        70 => &LIST_9003,
        80 => &ATTRIB_DEF_1012,
        _ => return super::fields(BaseVersion::V11004, kind),
    })
}

/// Field list of schema `3000` for `kind`.
pub(super) fn fields_3000(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    Some(match kind {
        12 => &BODY_1012,
        13 => &SHELL_1012,
        14 => &FACE_1012,
        16 => &EDGE_1012,
        17 => &FIN_1012,
        18 => &VERTEX_1012,
        40 => &CHART_PRE,
        70 => &LIST_9003,
        80 => &ATTRIB_DEF_3000,
        _ => return super::fields(BaseVersion::V11004, kind),
    })
}

/// Field list of schemas `4035` and `4039` for `kind`.
pub(super) fn fields_4039(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    Some(match kind {
        12 => &BODY_4039,
        17 => &FIN_4039,
        30 => &LINE_4039,
        31 => &CIRCLE_4039,
        32 => &ELLIPSE_4039,
        35 => &BCURVE_4039,
        38 => &INTERSECTION_4039,
        48 => &CPCURVE_4039,
        _ => return fields_3000(kind),
    })
}

/// Field list of schemas `5054` and `5059` for `kind`.
pub(super) fn fields_5059(kind: u16) -> Option<&'static [BorrowedField<'static>]> {
    Some(match kind {
        12 => &BODY_5059,
        13 => &SHELL_5059,
        14 => &FACE_5059,
        16 => &EDGE_5059,
        17 => &FIN_4039,
        18 => &VERTEX_5059,
        40 => &CHART_PRE,
        70 => &LIST_9003,
        80 => &ATTRIB_DEF_3000,
        _ => return super::fields(BaseVersion::V11004, kind),
    })
}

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

/// Whether `kind` uses a field list that differs from base 11004 (or is a
/// legacy surface node rewritten into `B_SURFACE`) under `1012`.
pub(super) const fn assumes_1012(kind: u16) -> bool {
    matches!(
        kind,
        12 | 13 | 14 | 16 | 17 | 18 | 31 | 38 | 40 | 50 | 51 | 52 | 53 | 54 | 61 | 69 | 70 | 80
    )
}

/// Whether `kind` uses a field list that differs from base 11004 (or is a
/// legacy surface node rewritten into `B_SURFACE`) under `3000`.
pub(super) const fn assumes_3000(kind: u16) -> bool {
    matches!(kind, 12 | 13 | 14 | 16 | 17 | 18 | 40 | 61 | 69 | 70 | 80)
}

/// Whether `kind` uses a field list that differs from base 11004 (or is a
/// legacy surface node rewritten into `B_SURFACE`) under `4035` or `4039`.
pub(super) const fn assumes_4039(kind: u16) -> bool {
    matches!(
        kind,
        12 | 13 | 14 | 16 | 17 | 18 | 30 | 31 | 32 | 35 | 38 | 40 | 48 | 61 | 69 | 70 | 80
    )
}

/// Whether `kind` uses a field list that differs from base 11004 (or is a
/// legacy surface node rewritten into `B_SURFACE`) under `5054` or `5059`.
pub(super) const fn assumes_5059(kind: u16) -> bool {
    matches!(kind, 12 | 13 | 14 | 16 | 17 | 18 | 40 | 61 | 69 | 70 | 80)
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

/// The schema-1012 and schema-3000 `BODY` field list (15 fields).
const BODY_1012: [BorrowedField<'static>; 15] = [
    scalar("highest_node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("attribute_chains", 70),
    pointer("surface", 1006),
    pointer("curve", 1008),
    pointer("point", 29),
    scalar("res_size", DataType::Real),
    scalar("res_linear", DataType::Real),
    pointer("key", 102),
    scalar("state", DataType::Byte),
    pointer("ref_instance", 11),
    pointer("next", 12),
    pointer("previous", 12),
    scalar("body_type", DataType::Byte),
    pointer("shell", 13),
];

/// The schema-4035 and schema-4039 `BODY` field list (18 fields).
const BODY_4039: [BorrowedField<'static>; 18] = [
    scalar("highest_node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("attribute_chains", 70),
    pointer("surface", 1006),
    pointer("curve", 1008),
    pointer("point", 29),
    scalar("res_size", DataType::Real),
    scalar("res_linear", DataType::Real),
    pointer("key", 102),
    scalar("state", DataType::Byte),
    pointer("ref_instance", 11),
    pointer("next", 12),
    pointer("previous", 12),
    scalar("body_type", DataType::Byte),
    pointer("shell", 13),
    scalar("tolerance", DataType::Real),
    pointer("boundary_surface", 1006),
    pointer("boundary_curve", 1008),
];

/// The schema-5054 and schema-5059 `BODY` field list (18 fields, with integer
/// `state` and `body_type` verified from neutral-binary framing).
const BODY_5059: [BorrowedField<'static>; 18] = [
    scalar("highest_node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("attribute_chains", 70),
    pointer("surface", 1006),
    pointer("curve", 1008),
    pointer("point", 29),
    scalar("res_size", DataType::Real),
    scalar("res_linear", DataType::Real),
    pointer("key", 102),
    scalar("state", DataType::Integer),
    pointer("ref_instance", 11),
    pointer("next", 12),
    pointer("previous", 12),
    scalar("body_type", DataType::Integer),
    pointer("shell", 13),
    pointer("boundary_surface", 1006),
    pointer("boundary_curve", 1008),
    pointer("boundary_point", 29),
];

/// The schema-1012/3000/4035/4039 `SHELL` field list (10 fields).
const SHELL_1012: [BorrowedField<'static>; 10] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("body", 12),
    pointer("next", 13),
    pointer("face", 14),
    pointer("edge", 16),
    pointer("vertex", 18),
    pointer("surface", 1006),
    pointer("curve", 1008),
    pointer("point", 29),
];

/// The schema-5054/5059 `SHELL` field list (7 fields).
const SHELL_5059: [BorrowedField<'static>; 7] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("body", 12),
    pointer("next", 13),
    pointer("face", 14),
    pointer("edge", 16),
    pointer("vertex", 18),
];

/// The schema-1012/3000/4035/4039 `FACE` field list (8 fields).
const FACE_1012: [BorrowedField<'static>; 8] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("next", 14),
    pointer("previous", 14),
    pointer("loop", 15),
    pointer("shell", 13),
    pointer("surface", 1006),
    scalar("sense", DataType::Char),
];

/// The schema-5054/5059 `FACE` field list (11 fields).
const FACE_5059: [BorrowedField<'static>; 11] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("next", 14),
    pointer("previous", 14),
    pointer("loop", 15),
    pointer("shell", 13),
    pointer("surface", 1006),
    scalar("sense", DataType::Char),
    scalar("tolerance", DataType::Real),
    pointer("next_on_surface", 14),
    pointer("previous_on_surface", 14),
];

/// The schema-1012/3000/4035/4039 `EDGE` field list (6 fields).
const EDGE_1012: [BorrowedField<'static>; 6] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("halfedge", 17),
    pointer("previous", 16),
    pointer("next", 16),
    pointer("curve", 1008),
];

/// The schema-5054/5059 `EDGE` field list (9 fields).
const EDGE_5059: [BorrowedField<'static>; 9] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("halfedge", 17),
    pointer("previous", 16),
    pointer("next", 16),
    pointer("curve", 1008),
    scalar("tolerance", DataType::Real),
    pointer("next_on_curve", 16),
    pointer("previous_on_curve", 16),
];

/// The schema-1012/3000 `FIN` field list (6 pointers).
const FIN_1012: [BorrowedField<'static>; 6] = [
    pointer("loop", 15),
    pointer("forward", 17),
    pointer("backward", 17),
    pointer("vertex", 18),
    pointer("other", 17),
    pointer("edge", 16),
];

/// The schema-4035/4039/5054/5059 `FIN` field list (7 pointers).
const FIN_4039: [BorrowedField<'static>; 7] = [
    pointer("loop", 15),
    pointer("forward", 17),
    pointer("backward", 17),
    pointer("vertex", 18),
    pointer("other", 17),
    pointer("edge", 16),
    pointer("curve", 1008),
];

/// The schema-1012/3000/4035/4039 `VERTEX` field list (6 fields).
const VERTEX_1012: [BorrowedField<'static>; 6] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("halfedge", 17),
    pointer("previous", 18),
    pointer("next", 18),
    pointer("point", 29),
];

/// The schema-5054/5059 `VERTEX` field list (7 fields).
const VERTEX_5059: [BorrowedField<'static>; 7] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("halfedge", 17),
    pointer("previous", 18),
    pointer("next", 18),
    pointer("point", 29),
    scalar("tolerance", DataType::Real),
];

const CIRCLE_1012: [BorrowedField<'static>; 10] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("owner", 1010),
    pointer("next", 1008),
    pointer("previous", 1008),
    pointer("geometric_owner", 141),
    scalar("sense", DataType::Char),
    scalar("centre", DataType::Vector),
    scalar("normal", DataType::Vector),
    scalar("radius", DataType::Real),
];

const INTERSECTION_1012: [BorrowedField<'static>; 10] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("owner", 1010),
    pointer("next", 1008),
    pointer("previous", 1008),
    pointer("geometric_owner", 141),
    scalar("sense", DataType::Char),
    BorrowedField::new("surface", DataType::Pointer, 1006, 2, true),
    pointer("start", 41),
    pointer("end", 41),
];

const LINE_4039: [BorrowedField<'static>; 10] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("owner", 1010),
    pointer("next", 1008),
    pointer("previous", 1008),
    pointer("geometric_owner", 141),
    scalar("sense", DataType::Char),
    scalar("tolerance", DataType::Real),
    scalar("pvec", DataType::Vector),
    scalar("direction", DataType::Vector),
];

const CIRCLE_4039: [BorrowedField<'static>; 12] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("owner", 1010),
    pointer("next", 1008),
    pointer("previous", 1008),
    pointer("geometric_owner", 141),
    scalar("sense", DataType::Char),
    scalar("tolerance", DataType::Real),
    scalar("centre", DataType::Vector),
    scalar("normal", DataType::Vector),
    scalar("x_axis", DataType::Vector),
    scalar("radius", DataType::Real),
];

const ELLIPSE_4039: [BorrowedField<'static>; 13] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("owner", 1010),
    pointer("next", 1008),
    pointer("previous", 1008),
    pointer("geometric_owner", 141),
    scalar("sense", DataType::Char),
    scalar("tolerance", DataType::Real),
    scalar("centre", DataType::Vector),
    scalar("normal", DataType::Vector),
    scalar("x_axis", DataType::Vector),
    scalar("major_radius", DataType::Real),
    scalar("minor_radius", DataType::Real),
];

const BCURVE_4039: [BorrowedField<'static>; 10] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("owner", 1010),
    pointer("next", 1008),
    pointer("previous", 1008),
    pointer("geometric_owner", 141),
    scalar("sense", DataType::Char),
    scalar("tolerance", DataType::Real),
    scalar("seg", DataType::Integer),
    pointer("cpc", 48),
];

const INTERSECTION_4039: [BorrowedField<'static>; 12] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("owner", 1010),
    pointer("next", 1008),
    pointer("previous", 1008),
    pointer("geometric_owner", 141),
    scalar("sense", DataType::Char),
    scalar("tolerance", DataType::Real),
    BorrowedField::new("surface", DataType::Pointer, 1006, 2, true),
    pointer("chart", 40),
    pointer("start", 41),
    pointer("end", 41),
];

const CPCURVE_4039: [BorrowedField<'static>; 10] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("owner", 1010),
    pointer("next", 1008),
    pointer("previous", 1008),
    pointer("geometric_owner", 141),
    scalar("sense", DataType::Char),
    scalar("tolerance", DataType::Real),
    pointer("bezier", 103),
    pointer("bspline", 43),
];

/// The pre-7007 `CHART` (type 40) field list (6 fields, without `base_scale`).
const CHART_PRE: [BorrowedField<'static>; 6] = [
    scalar("base_parameter", DataType::Real),
    scalar("chart_count", DataType::Integer),
    scalar("chordal_error", DataType::Real),
    scalar("angular_error", DataType::Real),
    BorrowedField::new("parameter_error", DataType::Real, 0, 2, true),
    BorrowedField::new("hvec", DataType::Hvec, 0, 1, true),
];

const PLANE_1012: [BorrowedField<'static>; 9] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("owner", 1007),
    pointer("next", 1006),
    pointer("previous", 1006),
    pointer("geometric_owner", 141),
    scalar("sense", DataType::Char),
    scalar("pvec", DataType::Vector),
    scalar("normal", DataType::Vector),
];

const CYLINDER_1012: [BorrowedField<'static>; 10] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("owner", 1007),
    pointer("next", 1006),
    pointer("previous", 1006),
    pointer("geometric_owner", 141),
    scalar("sense", DataType::Char),
    scalar("pvec", DataType::Vector),
    scalar("axis", DataType::Vector),
    scalar("radius", DataType::Real),
];

const CONE_1012: [BorrowedField<'static>; 12] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("owner", 1007),
    pointer("next", 1006),
    pointer("previous", 1006),
    pointer("geometric_owner", 141),
    scalar("sense", DataType::Char),
    scalar("pvec", DataType::Vector),
    scalar("axis", DataType::Vector),
    scalar("radius", DataType::Real),
    scalar("sin_half_angle", DataType::Real),
    scalar("cos_half_angle", DataType::Real),
];

const SPHERE_1012: [BorrowedField<'static>; 9] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("owner", 1007),
    pointer("next", 1006),
    pointer("previous", 1006),
    pointer("geometric_owner", 141),
    scalar("sense", DataType::Char),
    scalar("centre", DataType::Vector),
    scalar("radius", DataType::Real),
];

const TORUS_1012: [BorrowedField<'static>; 11] = [
    scalar("node_id", DataType::Integer),
    pointer("attributes_features", 1019),
    pointer("owner", 1007),
    pointer("next", 1006),
    pointer("previous", 1006),
    pointer("geometric_owner", 141),
    scalar("sense", DataType::Char),
    scalar("centre", DataType::Vector),
    scalar("axis", DataType::Vector),
    scalar("major_radius", DataType::Real),
    scalar("minor_radius", DataType::Real),
];

const ATTRIB_DEF_1012: [BorrowedField<'static>; 5] = [
    scalar("node_id", DataType::Integer),
    scalar("type_id", DataType::Integer),
    BorrowedField::new("actions", DataType::Byte, 0, 8, true),
    BorrowedField::new("legal_owners", DataType::Logical, 0, 12, true),
    BorrowedField::new("fields", DataType::Byte, 0, 1, true),
];

const ATTRIB_DEF_3000: [BorrowedField<'static>; 6] = [
    pointer("next", 80),
    scalar("type_id", DataType::Integer),
    pointer("identifier", 79),
    BorrowedField::new("actions", DataType::Byte, 0, 8, true),
    BorrowedField::new("legal_owners", DataType::Logical, 0, 12, true),
    BorrowedField::new("fields", DataType::Byte, 0, 1, true),
];
