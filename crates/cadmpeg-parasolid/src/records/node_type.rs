// SPDX-License-Identifier: Apache-2.0
//! Node types of the topology, point, B-spline, and procedural surface, curve, and attribute nodes.

pub(crate) const TERMINATOR: u16 = 1;
pub(crate) const ASSEMBLY: u16 = 10;
/// An instance, `INSTANCE`.
pub const INSTANCE: u16 = 11;
/// A body, `BODY`.
pub const BODY: u16 = 12;
/// A shell, `SHELL`.
pub const SHELL: u16 = 13;
/// A face, `FACE`.
pub const FACE: u16 = 14;
/// A loop, `LOOP`.
pub const LOOP: u16 = 15;
/// An edge, `EDGE`.
pub const EDGE: u16 = 16;
/// A fin, one use of an edge by a loop, `FIN`.
pub const FIN: u16 = 17;
/// A vertex, `VERTEX`.
pub const VERTEX: u16 = 18;
/// A region, `REGION`.
pub const REGION: u16 = 19;
/// A point, `POINT`.
pub const POINT: u16 = 29;
/// A straight line, `LINE`.
pub const LINE: u16 = 30;
/// A circle, `CIRCLE`.
pub const CIRCLE: u16 = 31;
/// An ellipse, `ELLIPSE`.
pub const ELLIPSE: u16 = 32;
/// A curve of intersection of two surfaces, `INTERSECTION`.
pub const INTERSECTION: u16 = 38;
/// The solved point chart of an intersection curve, `CHART`.
pub const CHART: u16 = 40;
pub(crate) const LIMIT: u16 = 41;
pub(crate) const BSPLINE_VERTICES: u16 = 45;
/// A plane, `PLANE`.
pub const PLANE: u16 = 50;
/// A circular cylinder, `CYLINDER`.
pub const CYLINDER: u16 = 51;
/// A circular cone, `CONE`.
pub const CONE: u16 = 52;
/// A sphere, `SPHERE`.
pub const SPHERE: u16 = 53;
/// A torus, `TORUS`.
pub const TORUS: u16 = 54;
/// A rolling-ball blend surface, `BLEND_SURF`.
pub const BLEND_SURF: u16 = 56;
/// A blend boundary support, `BLEND_BOUND`.
pub const BLEND_BOUND: u16 = 59;
/// An offset surface, `OFFSET_SURF`.
pub const OFFSET_SURF: u16 = 60;
/// A swept surface, `SWEPT_SURF`.
pub const SWEPT_SURF: u16 = 67;
/// A spun surface, `SPUN_SURF`.
pub const SPUN_SURF: u16 = 68;
pub(crate) const LIST: u16 = 70;
pub(crate) const POINTER_LIS_BLOCK: u16 = 74;
/// An attribute-definition key string, `ATT_DEF_ID`.
pub const ATT_DEF_ID: u16 = 79;
/// An attribute definition, `ATTRIB_DEF`.
pub const ATTRIB_DEF: u16 = 80;
/// An attribute instance, `ATTRIBUTE`.
pub const ATTRIBUTE: u16 = 81;
/// Integer attribute values, `INT_VALUES`.
pub const INT_VALUES: u16 = 82;
/// Real attribute values, `REAL_VALUES`.
pub const REAL_VALUES: u16 = 83;
/// Character attribute values, `CHAR_VALUES`.
pub const CHAR_VALUES: u16 = 84;
pub(crate) const POINT_VALUES: u16 = 85;
pub(crate) const VECTOR_VALUES: u16 = 86;
pub(crate) const AXIS_VALUES: u16 = 87;
pub(crate) const TAG_VALUES: u16 = 88;
pub(crate) const DIRECTION_VALUES: u16 = 89;
/// A group of entities, `GROUP`.
pub const GROUP: u16 = 90;
pub(crate) const UNICODE_VALUES: u16 = 98;
pub(crate) const FIELD_NAMES: u16 = 99;
pub(crate) const TRANSFORM: u16 = 100;
pub(crate) const MEMBER_OF_GROUP: u16 = 91;
/// A procedural surface of a named form, `PE_SURF`.
pub const PE_SURF: u16 = 120;
/// A procedural curve of a named form, `PE_CURVE`.
pub const PE_CURVE: u16 = 130;
/// A B-spline surface, `B_SURFACE`.
pub const B_SURFACE: u16 = 124;
pub(crate) const SURFACE_DATA: u16 = 125;
pub(crate) const NURBS_SURF: u16 = 126;
pub(crate) const KNOT_MULT: u16 = 127;
pub(crate) const KNOT_SET: u16 = 128;
/// A bounded use of a basis curve, `TRIMMED_CURVE`.
pub const TRIMMED_CURVE: u16 = 133;
/// A B-spline curve, `B_CURVE`.
pub const B_CURVE: u16 = 134;
pub(crate) const CURVE_DATA: u16 = 135;
pub(crate) const NURBS_CURVE: u16 = 136;
/// A curve given by a parameter-space B-curve on a surface, `SP_CURVE`.
pub const SP_CURVE: u16 = 137;
pub(crate) const GEOMETRIC_OWNER: u16 = 141;
pub(crate) const POLYLINE_DATA: u16 = 185;
pub(crate) const PSM_MESH: u16 = 189;
pub(crate) const INTEGER_TOOTH: u16 = 190;
pub(crate) const INTEGER_COMB: u16 = 191;
pub(crate) const VECTOR_TOOTH: u16 = 192;
pub(crate) const VECTOR_COMB: u16 = 193;
pub(crate) const POLYLINE: u16 = 200;
pub(crate) const MESH: u16 = 201;
pub(crate) const INTERSECTION_DATA: u16 = 204;

/// The `type` of an INSTANCE that places its part without a change of sign.
pub(crate) const POSITIVE_INSTANCE: u8 = 1;

/// The node name of the base schema for one primary node type.
///
/// The names of the types above 184 come from the schema that declares them.
#[must_use]
pub fn name(kind: u16) -> Option<&'static str> {
    Some(match kind {
        ASSEMBLY => "ASSEMBLY",
        INSTANCE => "INSTANCE",
        BODY => "BODY",
        SHELL => "SHELL",
        FACE => "FACE",
        LOOP => "LOOP",
        EDGE => "EDGE",
        FIN => "FIN",
        VERTEX => "VERTEX",
        REGION => "REGION",
        POINT => "POINT",
        LINE => "LINE",
        CIRCLE => "CIRCLE",
        ELLIPSE => "ELLIPSE",
        INTERSECTION => "INTERSECTION",
        CHART => "CHART",
        LIMIT => "LIMIT",
        BSPLINE_VERTICES => "BSPLINE_VERTICES",
        PLANE => "PLANE",
        CYLINDER => "CYLINDER",
        CONE => "CONE",
        SPHERE => "SPHERE",
        TORUS => "TORUS",
        BLEND_SURF => "BLENDED_EDGE",
        BLEND_BOUND => "BLEND_BOUND",
        OFFSET_SURF => "OFFSET_SURF",
        SWEPT_SURF => "SWEPT_SURF",
        SPUN_SURF => "SPUN_SURF",
        LIST => "LIST",
        POINTER_LIS_BLOCK => "POINTER_LIS_BLOCK",
        ATT_DEF_ID => "ATT_DEF_ID",
        ATTRIB_DEF => "ATTRIB_DEF",
        ATTRIBUTE => "ATTRIBUTE",
        INT_VALUES => "INT_VALUES",
        REAL_VALUES => "REAL_VALUES",
        CHAR_VALUES => "CHAR_VALUES",
        POINT_VALUES => "POINT_VALUES",
        VECTOR_VALUES => "VECTOR_VALUES",
        AXIS_VALUES => "AXIS_VALUES",
        TAG_VALUES => "TAG_VALUES",
        DIRECTION_VALUES => "DIRECTION_VALUES",
        GROUP => "GROUP",
        MEMBER_OF_GROUP => "MEMBER_OF_GROUP",
        UNICODE_VALUES => "UNICODE_VALUES",
        FIELD_NAMES => "FIELD_NAMES",
        TRANSFORM => "TRANSFORM",
        101 => "WORLD",
        102 => "KEY",
        PE_SURF => "PE_SURF",
        121 => "INT_PE_DATA",
        122 => "EXT_PE_DATA",
        B_SURFACE => "B_SURFACE",
        SURFACE_DATA => "SURFACE_DATA",
        NURBS_SURF => "NURBS_SURF",
        KNOT_MULT => "KNOT_MULT",
        KNOT_SET => "KNOT_SET",
        PE_CURVE => "PE_CURVE",
        TRIMMED_CURVE => "TRIMMED_CURVE",
        B_CURVE => "B_CURVE",
        CURVE_DATA => "CURVE_DATA",
        NURBS_CURVE => "NURBS_CURVE",
        SP_CURVE => "SP_CURVE",
        GEOMETRIC_OWNER => "GEOMETRIC_OWNER",
        163 => "HELIX_CU_FORM",
        184 => "HELIX_SU_FORM",
        POLYLINE_DATA => "POLYLINE_DATA",
        PSM_MESH => "PSM_MESH",
        INTEGER_TOOTH => "INTEGER_TOOTH",
        INTEGER_COMB => "INTEGER_COMB",
        VECTOR_TOOTH => "VECTOR_TOOTH",
        VECTOR_COMB => "VECTOR_COMB",
        POLYLINE => "POLYLINE",
        MESH => "MESH",
        INTERSECTION_DATA => "INTERSECTION_DATA",
        _ => return None,
    })
}
