// SPDX-License-Identifier: Apache-2.0
//! Shared ISO 14739-1 PRC type identifiers and common entity contents.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

/// Maximum nesting of tree, representation-item, and annotation records.
// resource-cap: MAX_ENTITY_DEPTH = 1
pub(crate) const MAX_ENTITY_DEPTH: usize = 64;

/// 128-bit PRC identifier stored as four 32-bit words.
pub(crate) type Uuid128 = [u32; 4];

/// Transformation behavior bit: translation vector present.
pub(crate) const TRANS_TRANSLATE: u8 = 0x01;
/// Transformation behavior bit: orthogonal rotation basis present.
pub(crate) const TRANS_ROTATE: u8 = 0x02;
/// Transformation behavior bit: mirror reflection.
pub(crate) const TRANS_MIRROR: u8 = 0x04;
/// Transformation behavior bit: uniform scale scalar present.
pub(crate) const TRANS_SCALE: u8 = 0x08;
/// Transformation behavior bit: non-uniform scale vector present.
pub(crate) const TRANS_NON_UNIFORM_SCALE: u8 = 0x10;
/// Transformation behavior bit: general non-orthogonal basis present.
pub(crate) const TRANS_NON_ORTHO: u8 = 0x20;
/// Transformation behavior bit: homogeneous bottom row present.
pub(crate) const TRANS_HOMOGENEOUS: u8 = 0x40;

/// ISO 14739-1 entity type identifiers.
pub(crate) mod prc_type {
    pub(crate) const ROOT: u32 = 0;
    pub(crate) const ROOT_BASE: u32 = 1;
    pub(crate) const ROOT_BASE_WITH_GRAPHICS: u32 = 2;

    pub(crate) const CRV_BASE: u32 = 11;
    pub(crate) const CRV_BLEND02_BOUNDARY: u32 = 12;
    pub(crate) const CRV_NURBS: u32 = 13;
    pub(crate) const CRV_CIRCLE: u32 = 14;
    pub(crate) const CRV_COMPOSITE: u32 = 15;
    pub(crate) const CRV_ON_SURF: u32 = 16;
    pub(crate) const CRV_ELLIPSE: u32 = 17;
    pub(crate) const CRV_EQUATION: u32 = 18;
    pub(crate) const CRV_HELIX: u32 = 19;
    pub(crate) const CRV_HYPERBOLA: u32 = 20;
    pub(crate) const CRV_INTERSECTION: u32 = 21;
    pub(crate) const CRV_LINE: u32 = 22;
    pub(crate) const CRV_OFFSET: u32 = 23;
    pub(crate) const CRV_PARABOLA: u32 = 24;
    pub(crate) const CRV_POLY_LINE: u32 = 25;
    pub(crate) const CRV_TRANSFORM: u32 = 26;

    pub(crate) const SURF_BASE: u32 = 76;
    pub(crate) const SURF_BLEND01: u32 = 77;
    pub(crate) const SURF_BLEND02: u32 = 78;
    pub(crate) const SURF_BLEND03: u32 = 79;
    pub(crate) const SURF_NURBS: u32 = 80;
    pub(crate) const SURF_CONE: u32 = 81;
    pub(crate) const SURF_CYLINDER: u32 = 82;
    pub(crate) const SURF_CYLINDRICAL: u32 = 83;
    pub(crate) const SURF_OFFSET: u32 = 84;
    pub(crate) const SURF_PIPE: u32 = 85;
    pub(crate) const SURF_PLANE: u32 = 86;
    pub(crate) const SURF_RULED: u32 = 87;
    pub(crate) const SURF_SPHERE: u32 = 88;
    pub(crate) const SURF_REVOLUTION: u32 = 89;
    pub(crate) const SURF_EXTRUSION: u32 = 90;
    pub(crate) const SURF_FROM_CURVES: u32 = 91;
    pub(crate) const SURF_TORUS: u32 = 92;
    pub(crate) const SURF_TRANSFORM: u32 = 93;
    pub(crate) const SURF_BLEND04: u32 = 94;

    pub(crate) const TOPO_CONTEXT: u32 = 141;
    pub(crate) const TOPO_ITEM: u32 = 142;
    pub(crate) const TOPO_MULTIPLE_VERTEX: u32 = 143;
    pub(crate) const TOPO_UNIQUE_VERTEX: u32 = 144;
    pub(crate) const TOPO_WIRE_EDGE: u32 = 145;
    pub(crate) const TOPO_EDGE: u32 = 146;
    pub(crate) const TOPO_COEDGE: u32 = 147;
    pub(crate) const TOPO_LOOP: u32 = 148;
    pub(crate) const TOPO_FACE: u32 = 149;
    pub(crate) const TOPO_SHELL: u32 = 150;
    pub(crate) const TOPO_CONNEX: u32 = 151;
    pub(crate) const TOPO_BODY: u32 = 152;
    pub(crate) const TOPO_SINGLE_WIRE_BODY: u32 = 153;
    pub(crate) const TOPO_BREP_DATA: u32 = 154;
    pub(crate) const TOPO_SINGLE_WIRE_BODY_COMPRESS: u32 = 155;
    pub(crate) const TOPO_BREP_DATA_COMPRESS: u32 = 156;
    pub(crate) const TOPO_WIRE_BODY: u32 = 157;

    pub(crate) const TESS_BASE: u32 = 171;
    pub(crate) const TESS_3D: u32 = 172;
    pub(crate) const TESS_3D_COMPRESSED: u32 = 173;
    pub(crate) const TESS_FACE: u32 = 174;
    pub(crate) const TESS_3D_WIRE: u32 = 175;
    pub(crate) const TESS_MARKUP: u32 = 176;

    pub(crate) const MISC_ATTRIBUTE: u32 = 201;
    pub(crate) const MISC_CARTESIAN_TRANSFORMATION: u32 = 202;
    pub(crate) const MISC_ENTITY_REFERENCE: u32 = 203;
    pub(crate) const MISC_MARKUP_LINKED_ITEM: u32 = 204;
    pub(crate) const MISC_REFERENCE_ON_PRC_BASE: u32 = 205;
    pub(crate) const MISC_REFERENCE_ON_TOPOLOGY: u32 = 206;
    pub(crate) const MISC_GENERAL_TRANSFORMATION: u32 = 207;

    pub(crate) const RI_REPRESENTATIONAL_ITEM: u32 = 231;
    pub(crate) const RI_BREP_MODEL: u32 = 232;
    pub(crate) const RI_CURVE: u32 = 233;
    pub(crate) const RI_DIRECTION: u32 = 234;
    pub(crate) const RI_PLANE: u32 = 235;
    pub(crate) const RI_POINT_SET: u32 = 236;
    pub(crate) const RI_POLY_BREP_MODEL: u32 = 237;
    pub(crate) const RI_POLY_WIRE: u32 = 238;
    pub(crate) const RI_SET: u32 = 239;
    pub(crate) const RI_COORDINATE_SYSTEM: u32 = 240;

    pub(crate) const ASM_MODEL_FILE: u32 = 301;
    pub(crate) const ASM_FILE_STRUCTURE: u32 = 302;
    pub(crate) const ASM_FILE_STRUCTURE_GLOBALS: u32 = 303;
    pub(crate) const ASM_FILE_STRUCTURE_TREE: u32 = 304;
    pub(crate) const ASM_FILE_STRUCTURE_TESSELLATION: u32 = 305;
    pub(crate) const ASM_FILE_STRUCTURE_GEOMETRY: u32 = 306;
    pub(crate) const ASM_FILE_STRUCTURE_EXTRA_GEOMETRY: u32 = 307;
    pub(crate) const ASM_PRODUCT_OCCURRENCE: u32 = 310;
    pub(crate) const ASM_PART_DEFINITION: u32 = 311;
    pub(crate) const ASM_FILTER: u32 = 320;

    pub(crate) const MKP_VIEW: u32 = 501;
    pub(crate) const MKP_MARKUP: u32 = 502;
    pub(crate) const MKP_LEADER: u32 = 503;
    pub(crate) const MKP_ANNOTATION_ITEM: u32 = 504;
    pub(crate) const MKP_ANNOTATION_SET: u32 = 505;
    pub(crate) const MKP_ANNOTATION_REFERENCE: u32 = 506;

    pub(crate) const GRAPH_STYLE: u32 = 701;
    pub(crate) const GRAPH_MATERIAL: u32 = 702;
    pub(crate) const GRAPH_PICTURE: u32 = 703;
    pub(crate) const GRAPH_TEXTURE_APPLICATION: u32 = 711;
    pub(crate) const GRAPH_TEXTURE_DEFINITION: u32 = 712;
    pub(crate) const GRAPH_TEXTURE_TRANSFORMATION: u32 = 713;
    pub(crate) const GRAPH_LINE_PATTERN: u32 = 721;
    pub(crate) const GRAPH_FILL_PATTERN: u32 = 722;
    pub(crate) const GRAPH_DOTTING_PATTERN: u32 = 723;
    pub(crate) const GRAPH_HATCHING_PATTERN: u32 = 724;
    pub(crate) const GRAPH_SOLID_PATTERN: u32 = 725;
    pub(crate) const GRAPH_VPICTURE_PATTERN: u32 = 726;
    pub(crate) const GRAPH_AMBIENT_LIGHT: u32 = 731;
    pub(crate) const GRAPH_POINT_LIGHT: u32 = 732;
    pub(crate) const GRAPH_DIRECTIONAL_LIGHT: u32 = 733;
    pub(crate) const GRAPH_SPOT_LIGHT: u32 = 734;
    pub(crate) const GRAPH_SCENE_DISPLAY_PARAMETERS: u32 = 741;
    pub(crate) const GRAPH_CAMERA: u32 = 742;

    pub(crate) const MATH_FCT_1D: u32 = 901;
    pub(crate) const MATH_FCT_1D_POLYNOM: u32 = 902;
    pub(crate) const MATH_FCT_1D_TRIGONOMETRIC: u32 = 903;
    pub(crate) const MATH_FCT_1D_FRACTION: u32 = 904;
    pub(crate) const MATH_FCT_1D_ARCTAN_COS: u32 = 905;
    pub(crate) const MATH_FCT_1D_COMBINATION: u32 = 906;
    pub(crate) const MATH_FCT_3D: u32 = 910;
    pub(crate) const MATH_FCT_3D_LINEAR: u32 = 911;
    pub(crate) const MATH_FCT_3D_NON_LINEAR: u32 = 912;

    /// Returns the ISO 14739-1 entity type name for diagnostics.
    pub(crate) const fn name(tag: u32) -> &'static str {
        match tag {
            ROOT => "ROOT",
            ROOT_BASE => "ROOT_BASE",
            ROOT_BASE_WITH_GRAPHICS => "ROOT_BASE_WITH_GRAPHICS",
            CRV_BASE => "CRV_BASE",
            CRV_BLEND02_BOUNDARY => "CRV_BLEND02_BOUNDARY",
            CRV_NURBS => "CRV_NURBS",
            CRV_CIRCLE => "CRV_CIRCLE",
            CRV_COMPOSITE => "CRV_COMPOSITE",
            CRV_ON_SURF => "CRV_ON_SURF",
            CRV_ELLIPSE => "CRV_ELLIPSE",
            CRV_EQUATION => "CRV_EQUATION",
            CRV_HELIX => "CRV_HELIX",
            CRV_HYPERBOLA => "CRV_HYPERBOLA",
            CRV_INTERSECTION => "CRV_INTERSECTION",
            CRV_LINE => "CRV_LINE",
            CRV_OFFSET => "CRV_OFFSET",
            CRV_PARABOLA => "CRV_PARABOLA",
            CRV_POLY_LINE => "CRV_POLY_LINE",
            CRV_TRANSFORM => "CRV_TRANSFORM",
            SURF_BASE => "SURF_BASE",
            SURF_BLEND01 => "SURF_BLEND01",
            SURF_BLEND02 => "SURF_BLEND02",
            SURF_BLEND03 => "SURF_BLEND03",
            SURF_NURBS => "SURF_NURBS",
            SURF_CONE => "SURF_CONE",
            SURF_CYLINDER => "SURF_CYLINDER",
            SURF_CYLINDRICAL => "SURF_CYLINDRICAL",
            SURF_OFFSET => "SURF_OFFSET",
            SURF_PIPE => "SURF_PIPE",
            SURF_PLANE => "SURF_PLANE",
            SURF_RULED => "SURF_RULED",
            SURF_SPHERE => "SURF_SPHERE",
            SURF_REVOLUTION => "SURF_REVOLUTION",
            SURF_EXTRUSION => "SURF_EXTRUSION",
            SURF_FROM_CURVES => "SURF_FROM_CURVES",
            SURF_TORUS => "SURF_TORUS",
            SURF_TRANSFORM => "SURF_TRANSFORM",
            SURF_BLEND04 => "SURF_BLEND04",
            TOPO_CONTEXT => "TOPO_CONTEXT",
            TOPO_ITEM => "TOPO_ITEM",
            TOPO_MULTIPLE_VERTEX => "TOPO_MULTIPLE_VERTEX",
            TOPO_UNIQUE_VERTEX => "TOPO_UNIQUE_VERTEX",
            TOPO_WIRE_EDGE => "TOPO_WIRE_EDGE",
            TOPO_EDGE => "TOPO_EDGE",
            TOPO_COEDGE => "TOPO_COEDGE",
            TOPO_LOOP => "TOPO_LOOP",
            TOPO_FACE => "TOPO_FACE",
            TOPO_SHELL => "TOPO_SHELL",
            TOPO_CONNEX => "TOPO_CONNEX",
            TOPO_BODY => "TOPO_BODY",
            TOPO_SINGLE_WIRE_BODY => "TOPO_SINGLE_WIRE_BODY",
            TOPO_BREP_DATA => "TOPO_BREP_DATA",
            TOPO_SINGLE_WIRE_BODY_COMPRESS => "TOPO_SINGLE_WIRE_BODY_COMPRESS",
            TOPO_BREP_DATA_COMPRESS => "TOPO_BREP_DATA_COMPRESS",
            TOPO_WIRE_BODY => "TOPO_WIRE_BODY",
            TESS_BASE => "TESS_BASE",
            TESS_3D => "TESS_3D",
            TESS_3D_COMPRESSED => "TESS_3D_COMPRESSED",
            TESS_FACE => "TESS_FACE",
            TESS_3D_WIRE => "TESS_3D_WIRE",
            TESS_MARKUP => "TESS_MARKUP",
            MISC_ATTRIBUTE => "MISC_ATTRIBUTE",
            MISC_CARTESIAN_TRANSFORMATION => "MISC_CARTESIAN_TRANSFORMATION",
            MISC_ENTITY_REFERENCE => "MISC_ENTITY_REFERENCE",
            MISC_MARKUP_LINKED_ITEM => "MISC_MARKUP_LINKED_ITEM",
            MISC_REFERENCE_ON_PRC_BASE => "MISC_REFERENCE_ON_PRC_BASE",
            MISC_REFERENCE_ON_TOPOLOGY => "MISC_REFERENCE_ON_TOPOLOGY",
            MISC_GENERAL_TRANSFORMATION => "MISC_GENERAL_TRANSFORMATION",
            RI_REPRESENTATIONAL_ITEM => "RI_REPRESENTATIONAL_ITEM",
            RI_BREP_MODEL => "RI_BREP_MODEL",
            RI_CURVE => "RI_CURVE",
            RI_DIRECTION => "RI_DIRECTION",
            RI_PLANE => "RI_PLANE",
            RI_POINT_SET => "RI_POINT_SET",
            RI_POLY_BREP_MODEL => "RI_POLY_BREP_MODEL",
            RI_POLY_WIRE => "RI_POLY_WIRE",
            RI_SET => "RI_SET",
            RI_COORDINATE_SYSTEM => "RI_COORDINATE_SYSTEM",
            ASM_MODEL_FILE => "ASM_MODEL_FILE",
            ASM_FILE_STRUCTURE => "ASM_FILE_STRUCTURE",
            ASM_FILE_STRUCTURE_GLOBALS => "ASM_FILE_STRUCTURE_GLOBALS",
            ASM_FILE_STRUCTURE_TREE => "ASM_FILE_STRUCTURE_TREE",
            ASM_FILE_STRUCTURE_TESSELLATION => "ASM_FILE_STRUCTURE_TESSELLATION",
            ASM_FILE_STRUCTURE_GEOMETRY => "ASM_FILE_STRUCTURE_GEOMETRY",
            ASM_FILE_STRUCTURE_EXTRA_GEOMETRY => "ASM_FILE_STRUCTURE_EXTRA_GEOMETRY",
            ASM_PRODUCT_OCCURRENCE => "ASM_PRODUCT_OCCURRENCE",
            ASM_PART_DEFINITION => "ASM_PART_DEFINITION",
            ASM_FILTER => "ASM_FILTER",
            MKP_VIEW => "MKP_VIEW",
            MKP_MARKUP => "MKP_MARKUP",
            MKP_LEADER => "MKP_LEADER",
            MKP_ANNOTATION_ITEM => "MKP_ANNOTATION_ITEM",
            MKP_ANNOTATION_SET => "MKP_ANNOTATION_SET",
            MKP_ANNOTATION_REFERENCE => "MKP_ANNOTATION_REFERENCE",
            GRAPH_STYLE => "GRAPH_STYLE",
            GRAPH_MATERIAL => "GRAPH_MATERIAL",
            GRAPH_PICTURE => "GRAPH_PICTURE",
            GRAPH_TEXTURE_APPLICATION => "GRAPH_TEXTURE_APPLICATION",
            GRAPH_TEXTURE_DEFINITION => "GRAPH_TEXTURE_DEFINITION",
            GRAPH_TEXTURE_TRANSFORMATION => "GRAPH_TEXTURE_TRANSFORMATION",
            GRAPH_LINE_PATTERN => "GRAPH_LINE_PATTERN",
            GRAPH_FILL_PATTERN => "GRAPH_FILL_PATTERN",
            GRAPH_DOTTING_PATTERN => "GRAPH_DOTTING_PATTERN",
            GRAPH_HATCHING_PATTERN => "GRAPH_HATCHING_PATTERN",
            GRAPH_SOLID_PATTERN => "GRAPH_SOLID_PATTERN",
            GRAPH_VPICTURE_PATTERN => "GRAPH_VPICTURE_PATTERN",
            GRAPH_AMBIENT_LIGHT => "GRAPH_AMBIENT_LIGHT",
            GRAPH_POINT_LIGHT => "GRAPH_POINT_LIGHT",
            GRAPH_DIRECTIONAL_LIGHT => "GRAPH_DIRECTIONAL_LIGHT",
            GRAPH_SPOT_LIGHT => "GRAPH_SPOT_LIGHT",
            GRAPH_SCENE_DISPLAY_PARAMETERS => "GRAPH_SCENE_DISPLAY_PARAMETERS",
            GRAPH_CAMERA => "GRAPH_CAMERA",
            MATH_FCT_1D => "MATH_FCT_1D",
            MATH_FCT_1D_POLYNOM => "MATH_FCT_1D_POLYNOM",
            MATH_FCT_1D_TRIGONOMETRIC => "MATH_FCT_1D_TRIGONOMETRIC",
            MATH_FCT_1D_FRACTION => "MATH_FCT_1D_FRACTION",
            MATH_FCT_1D_ARCTAN_COS => "MATH_FCT_1D_ARCTAN_COS",
            MATH_FCT_1D_COMBINATION => "MATH_FCT_1D_COMBINATION",
            MATH_FCT_3D => "MATH_FCT_3D",
            MATH_FCT_3D_LINEAR => "MATH_FCT_3D_LINEAR",
            MATH_FCT_3D_NON_LINEAR => "MATH_FCT_3D_NON_LINEAR",
            _ => "UNKNOWN",
        }
    }
}

/// Title of an attribute block or key-value pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AttributeTitle {
    /// Numeric standard attribute identifier.
    Integer(u32),
    /// Arbitrary string title.
    Text(String),
}

/// Typed value inside one attribute key-value pair.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum AttributeValue {
    /// No value (`type == 0`).
    None,
    /// Signed 32-bit integer (`type == 1`).
    Int(i32),
    /// IEEE-754 double (`type == 2`).
    Double(f64),
    /// 32-bit timestamp (`type == 3`).
    Time32(i32),
    /// UTF-8 / legacy text string (`type == 4`).
    Text(String),
    /// 64-bit timestamp split into `(high, low)` (`type == 5`).
    Time64 { high: i32, low: u32 },
}

/// One key-value entry inside an [`AttributeEntry`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AttributePair {
    pub(crate) title: AttributeTitle,
    pub(crate) value: AttributeValue,
}

/// One `PRC_TYPE_MISC_Attribute` (`201`) record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AttributeEntry {
    pub(crate) title: AttributeTitle,
    pub(crate) pairs: Vec<AttributePair>,
}

/// `ContentPRCBase`: attributes plus resolved name (after same-as-previous).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ContentPrcBase {
    pub(crate) attributes: Vec<AttributeEntry>,
    pub(crate) name: String,
}

/// `ContentPRCRefBase`: base content plus non-persistent and persistent IDs.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ContentPrcRefBase {
    pub(crate) base: ContentPrcBase,
    pub(crate) nonpersistent_id: u32,
    pub(crate) unique_id_cad: u32,
    pub(crate) unique_id: u32,
}

/// `GraphicsContent`: biased layer/style indices and 16-bit behavior flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GraphicsContent {
    pub(crate) biased_layer_index: u32,
    pub(crate) biased_index_of_line_style: u32,
    pub(crate) behavior_bit_field: u16,
}

impl Default for GraphicsContent {
    fn default() -> Self {
        Self {
            biased_layer_index: 0,
            biased_index_of_line_style: 0,
            behavior_bit_field: 0x0001,
        }
    }
}

/// `PRC_TYPE_ROOT_PRCBaseWithGraphics` (`2`).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct PrcBaseWithGraphics {
    pub(crate) ref_base: ContentPrcRefBase,
    pub(crate) same_graphics: bool,
    pub(crate) graphics: GraphicsContent,
}

/// `RepresentationItemContent`.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct RepresentationItemContent {
    pub(crate) base: PrcBaseWithGraphics,
    pub(crate) biased_index_local_coordinate_system: u32,
    pub(crate) biased_index_tessellation: u32,
}

/// Reference to either the current file structure or an external UUID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileIdentifier {
    /// `None` when referencing the current file structure.
    pub(crate) file_structure_uuid: Option<Uuid128>,
}

/// `PRC_TYPE_MISC_ReferenceOnPRCBase` (`205`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReferenceOnPrcBase {
    pub(crate) target_type: u32,
    pub(crate) file_structure_uuid: Option<Uuid128>,
    pub(crate) unique_id: u32,
}

/// `AdditionalTargetData` inside a topology reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AdditionalTargetData {
    pub(crate) file_structure_uuid: Option<Uuid128>,
    pub(crate) topo_context_index: u32,
    pub(crate) body_index: u32,
    pub(crate) indices: Vec<u32>,
}

/// `PRC_TYPE_MISC_ReferenceOnTopology` (`206`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReferenceOnTopology {
    pub(crate) target_type: u32,
    pub(crate) target: Option<AdditionalTargetData>,
}

/// Tagged reference target (`205` or `206`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReferenceData {
    PrcBase(ReferenceOnPrcBase),
    Topology(ReferenceOnTopology),
}

/// `PRC_TYPE_MISC_EntityReference` (`203`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EntityReference {
    pub(crate) base: PrcBaseWithGraphics,
    pub(crate) biased_index_local_coordinate_system: u32,
    pub(crate) reference: Option<ReferenceData>,
    pub(crate) user_data_bits: u32,
}

/// `PRC_TYPE_MISC_MarkupLinkedItem` (`204`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MarkupLinkedItem {
    pub(crate) base: PrcBaseWithGraphics,
    pub(crate) biased_index_local_coordinate_system: u32,
    pub(crate) reference: Option<ReferenceData>,
    pub(crate) extended_reference: Option<ReferenceData>,
    /// A markup that lists the item is hidden or deleted with its target.
    pub(crate) markup_follows_target: bool,
    /// A leader that lists the item is hidden or deleted with its target.
    pub(crate) leader_follows_target: bool,
    pub(crate) user_data_bits: u32,
}

/// Axis-aligned 3D bounding box.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct BoundingBox {
    pub(crate) min: [f64; 3],
    pub(crate) max: [f64; 3],
}

/// 1D parameter interval.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Interval {
    pub(crate) min: f64,
    pub(crate) max: f64,
}

/// 2D parameter domain.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Domain {
    pub(crate) min: [f64; 2],
    pub(crate) max: [f64; 2],
}

/// 1D curve parameterization.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Parameterization {
    pub(crate) interval: Interval,
    pub(crate) coeff_a: f64,
    pub(crate) coeff_b: f64,
}

/// 2D surface parameterization.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct UvParameterization {
    pub(crate) swap_uv: bool,
    pub(crate) domain: Domain,
    pub(crate) u_coeff_a: f64,
    pub(crate) v_coeff_a: f64,
    pub(crate) u_coeff_b: f64,
    pub(crate) v_coeff_b: f64,
}

/// `Transformation3D` used by `CartesianTransformation` (`202`) and analytic
/// surfaces/curves.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Transform3d {
    pub(crate) behavior: u8,
    pub(crate) translation: Option<[f64; 3]>,
    pub(crate) non_ortho: Option<[[f64; 3]; 3]>,
    pub(crate) rotation: Option<[[f64; 3]; 2]>,
    pub(crate) non_uniform_scale: Option<[f64; 3]>,
    pub(crate) scale: Option<f64>,
    pub(crate) homogeneous: Option<[f64; 4]>,
}

/// `Transformation2D` used by texture transformations.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Transform2d {
    pub(crate) behavior: u8,
    pub(crate) translation: Option<[f64; 2]>,
    pub(crate) non_ortho: Option<[[f64; 2]; 2]>,
    pub(crate) rotation: Option<[[f64; 2]; 2]>,
    pub(crate) non_uniform_scale: Option<[f64; 2]>,
    pub(crate) scale: Option<f64>,
    pub(crate) homogeneous: Option<[f64; 4]>,
}

/// Tagged miscellaneous transformation (`202` or `207`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum MiscTransformation {
    /// `PRC_TYPE_MISC_CartesianTransformation` (`202`).
    Cartesian(Transform3d),
    /// `PRC_TYPE_MISC_GeneralTransformation` (`207`), column-major 4x4.
    General([f64; 16]),
}

/// `ContentSurface` header shared by plane and exact surface records.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ContentSurface {
    pub(crate) base: Option<ContentPrcBase>,
    pub(crate) cad_id: Option<u32>,
    pub(crate) extend_type: u32,
}

/// `PRC_TYPE_SURF_Plane` (`86`) used both in exact B-rep and in views/clipping.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct SurfacePlane {
    pub(crate) content: ContentSurface,
    pub(crate) transform: Transform3d,
    pub(crate) domain: Domain,
    pub(crate) u_coeff_a: f64,
    pub(crate) v_coeff_a: f64,
    pub(crate) u_coeff_b: f64,
    pub(crate) v_coeff_b: f64,
}
