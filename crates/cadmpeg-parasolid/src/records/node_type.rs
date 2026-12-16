// SPDX-License-Identifier: Apache-2.0
//! Node types of the topology, point, B-spline, and procedural surface, curve, and attribute nodes.

/// The type of the node-sequence terminator.
pub(crate) const TERMINATOR: u16 = 1;
/// An assembly of placed parts, `ASSEMBLY`.
pub(crate) const ASSEMBLY: u16 = 10;
/// One placement of a part in an assembly, `INSTANCE`.
pub(crate) const INSTANCE: u16 = 11;
/// A body, `BODY`.
pub const BODY: u16 = 12;
/// A shell, `SHELL`.
pub(crate) const SHELL: u16 = 13;
/// A face, `FACE`.
pub const FACE: u16 = 14;
/// A loop of fins, `LOOP`.
pub(crate) const LOOP: u16 = 15;
/// An edge, `EDGE`.
pub const EDGE: u16 = 16;
/// A fin, one use of an edge by a loop, `FIN`.
pub const FIN: u16 = 17;
/// A vertex, `VERTEX`.
pub(crate) const VERTEX: u16 = 18;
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
/// An end point of an intersection curve, `LIMIT`.
pub(crate) const LIMIT: u16 = 41;
/// The control-point values of a B-spline, `BSPLINE_VERTICES`.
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
/// An attribute-definition key string, `ATT_DEF_ID`.
pub const ATT_DEF_ID: u16 = 79;
/// An attribute definition, `ATTRIB_DEF`.
pub const ATTRIB_DEF: u16 = 80;
/// An attribute instance, `ATTRIBUTE`.
pub const ATTRIBUTE: u16 = 81;
/// Integer attribute values, `INT_VALUES`.
pub(crate) const INT_VALUES: u16 = 82;
/// Real attribute values, `REAL_VALUES`.
pub const REAL_VALUES: u16 = 83;
/// Character attribute values, `CHAR_VALUES`.
pub const CHAR_VALUES: u16 = 84;
/// Point attribute values, `POINT_VALUES`.
pub(crate) const POINT_VALUES: u16 = 85;
/// Vector attribute values, `VECTOR_VALUES`.
pub(crate) const VECTOR_VALUES: u16 = 86;
/// Axis attribute values, `AXIS_VALUES`.
pub(crate) const AXIS_VALUES: u16 = 87;
/// Tag attribute values, `TAG_VALUES`.
pub(crate) const TAG_VALUES: u16 = 88;
/// Direction attribute values, `DIRECTION_VALUES`.
pub(crate) const DIRECTION_VALUES: u16 = 89;
/// A group of entities, `GROUP`.
pub const GROUP: u16 = 90;
/// Unicode attribute values, `UNICODE_VALUES`.
pub(crate) const UNICODE_VALUES: u16 = 98;
/// The field names of an attribute definition, `FIELD_NAMES`.
pub(crate) const FIELD_NAMES: u16 = 99;
/// A placement of an assembly instance, `TRANSFORM`.
pub(crate) const TRANSFORM: u16 = 100;
/// The membership of one entity in a group, `MEMBER_OF_GROUP`.
pub(crate) const MEMBER_OF_GROUP: u16 = 91;
/// A B-spline surface, `B_SURFACE`.
pub const B_SURFACE: u16 = 124;
/// B-surface data, `SURFACE_DATA`.
pub(crate) const SURFACE_DATA: u16 = 125;
/// The NURBS definition of a B-spline surface, `NURBS_SURF`.
pub(crate) const NURBS_SURF: u16 = 126;
/// Knot multiplicities, `KNOT_MULT`.
pub(crate) const KNOT_MULT: u16 = 127;
/// Distinct knot values, `KNOT_SET`.
pub(crate) const KNOT_SET: u16 = 128;
/// A bounded use of a basis curve, `TRIMMED_CURVE`.
pub const TRIMMED_CURVE: u16 = 133;
/// A B-spline curve, `B_CURVE`.
pub const B_CURVE: u16 = 134;
/// B-curve data, `CURVE_DATA`.
pub(crate) const CURVE_DATA: u16 = 135;
/// The NURBS definition of a B-spline curve, `NURBS_CURVE`.
pub(crate) const NURBS_CURVE: u16 = 136;
/// A curve given by a parameter-space B-curve on a surface, `SP_CURVE`.
pub const SP_CURVE: u16 = 137;
/// The support-UV data of an intersection curve, `INTERSECTION_DATA`.
pub(crate) const INTERSECTION_DATA: u16 = 204;

/// The node name of the base schema for one primary node type.
///
/// The names of the mesh carrier nodes 189 to 193 and 201 and of the declared
/// type 204 come from the schema that declares them.
#[must_use]
pub fn name(kind: u16) -> Option<&'static str> {
    Some(match kind {
        10 => "ASSEMBLY",
        11 => "INSTANCE",
        12 => "BODY",
        13 => "SHELL",
        14 => "FACE",
        15 => "LOOP",
        16 => "EDGE",
        17 => "FIN",
        18 => "VERTEX",
        19 => "REGION",
        29 => "POINT",
        30 => "LINE",
        31 => "CIRCLE",
        32 => "ELLIPSE",
        38 => "INTERSECTION",
        40 => "CHART",
        41 => "LIMIT",
        45 => "BSPLINE_VERTICES",
        50 => "PLANE",
        51 => "CYLINDER",
        52 => "CONE",
        53 => "SPHERE",
        54 => "TORUS",
        56 => "BLENDED_EDGE",
        59 => "BLEND_BOUND",
        60 => "OFFSET_SURF",
        67 => "SWEPT_SURF",
        68 => "SPUN_SURF",
        70 => "LIST",
        74 => "POINTER_LIS_BLOCK",
        79 => "ATT_DEF_ID",
        80 => "ATTRIB_DEF",
        81 => "ATTRIBUTE",
        82 => "INT_VALUES",
        83 => "REAL_VALUES",
        84 => "CHAR_VALUES",
        85 => "POINT_VALUES",
        86 => "VECTOR_VALUES",
        87 => "AXIS_VALUES",
        88 => "TAG_VALUES",
        89 => "DIRECTION_VALUES",
        90 => "GROUP",
        91 => "MEMBER_OF_GROUP",
        98 => "UNICODE_VALUES",
        99 => "FIELD_NAMES",
        100 => "TRANSFORM",
        101 => "WORLD",
        102 => "KEY",
        120 => "PE_SURF",
        121 => "INT_PE_DATA",
        122 => "EXT_PE_DATA",
        124 => "B_SURFACE",
        125 => "SURFACE_DATA",
        126 => "NURBS_SURF",
        127 => "KNOT_MULT",
        128 => "KNOT_SET",
        130 => "PE_CURVE",
        133 => "TRIMMED_CURVE",
        134 => "B_CURVE",
        135 => "CURVE_DATA",
        136 => "NURBS_CURVE",
        137 => "SP_CURVE",
        141 => "GEOMETRIC_OWNER",
        163 => "HELIX_CU_FORM",
        184 => "HELIX_SU_FORM",
        189 => "PSM_MESH",
        190 => "INTEGER_TOOTH",
        191 => "INTEGER_COMB",
        192 => "VECTOR_TOOTH",
        193 => "VECTOR_COMB",
        201 => "MESH",
        204 => "INTERSECTION_DATA",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::name;

    #[test]
    fn table_names_cover_the_census_families() {
        assert_eq!(name(10), Some("ASSEMBLY"));
        assert_eq!(name(79), Some("ATT_DEF_ID"));
        assert_eq!(name(91), Some("MEMBER_OF_GROUP"));
        assert_eq!(name(102), Some("KEY"));
        assert_eq!(name(201), Some("MESH"));
        assert_eq!(name(204), Some("INTERSECTION_DATA"));
        assert_eq!(name(999), None);
    }
}
