// SPDX-License-Identifier: Apache-2.0
//! `SketchUp` 2021+ VFF header, embedded ZIP role mapping, `meta/meta.dat`,
//! `model.dat` TLV decoding into [`SkpModel`], and material/style XML readers.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::num::NonZeroU64;

use cadmpeg_container::{ArchiveSnapshot, MemberPath, ZipCompression};
use cadmpeg_core::bytes::{assemble_u16_le, assemble_u32_le};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{
    index_from_u32, u64_from_index, DecodeArena, DecodeContext, Rollback, View, WorkBudget,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::image_media_type;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::SkpLossCode;
use crate::model::{
    ArcParams, AttrDict, AttrEntry, AttrValue, Axes, Camera, ClassificationSchema, Curve,
    CurveKind, DefBehaviour, DefIdx, Definition, DefinitionKind, DiagnosticKind, DimConnection,
    DimStyle, Dimension, DimensionKind, DrawFlags, Edge, EdgeIdx, EdgeUse, EntityRef, Face, Font,
    FontIdx, GuideLine, GuidePoint, Instance, InstanceKind, Layer, LayerFolder, LayerFolderIdx,
    LayerIdx, LineStyle, LineStyleIdx, Loop, Material, MaterialIdx, ModelMetadata, OptionsProvider,
    PbrProperties, RenderingOptions, Rgba, SaveHistoryEntry, Scene, SceneIdx, SectionPlane,
    SectionPlaneIdx, ShadowInfo, SkpFamily, SkpModel, SkpTransform, Span, Style, StyleIdx, Text,
    TextStyle, Texture, UvMapping, UvMappingIdx, Vertex, VertexIdx,
};
use crate::thumbnail::{sniff_image_mime, MAX_THUMBNAIL_BYTES};

pub(crate) const VFF_MAGIC: [u8; 3] = *b"VFF";
const ZIP_LOCAL_HEADER_MAGIC: [u8; 4] = *b"PK\x03\x04";

pub(crate) const META_DAT_MEMBER: &str = "meta/meta.dat";
pub(crate) const MODEL_DAT_MEMBER: &str = "model.dat";
pub(crate) const DEFAULT_PREVIEW_THUMBNAIL: &str = "meta/preview_thumbnail.png";
pub(crate) const DEFAULT_MODEL_THUMBNAIL: &str = "meta/model_thumbnail.png";

// meta/meta.dat tags
const TAG_META_ROOT: u16 = 0x0064;
const TAG_META_GUID: u16 = 0x0066;
const TAG_META_MODEL_THUMBNAIL: u16 = 0x0067;
const TAG_META_PREVIEW_THUMBNAIL: u16 = 0x0068;
const TAG_META_NAME: u16 = 0x006A;
const TAG_META_DESCRIPTION: u16 = 0x006B;
const TAG_META_UNITS: u16 = 0x006D;
const TAG_META_SAVED_PATH: u16 = 0x006F;
const TAG_META_VFF_MAJOR: u16 = 0x0073;
const TAG_META_VFF_MINOR: u16 = 0x0074;
const TAG_META_VERSION: u16 = 0x0075;
const TAG_META_SCHEMA_MAJOR: u16 = 0x0076;
const TAG_META_SCHEMA_MINOR: u16 = 0x0077;
const TAG_META_SAVE_HISTORY: u16 = 0x0078;

const TAG_HISTORY_WRAPPER: u16 = 0x00C8;
const TAG_HISTORY_LIST: u16 = 0x00C9;
const TAG_HISTORY_ENTRY: u16 = 0x00CA;
const TAG_HISTORY_CLIENT: u16 = 0x00CB;
const TAG_HISTORY_TIMESTAMP: u16 = 0x00CC;
const TAG_HISTORY_TOKEN: u16 = 0x00CD;

const TAG_THUMBNAIL_RECORD: u16 = 0x2328;
const TAG_THUMBNAIL_PATH: u16 = 0x232A;

// model.dat document section tags
const TAG_MODEL_ROOT: u16 = 0x01F4;
const TAG_ENTITIES: u16 = 0x01F6;
const TAG_MATERIALS: u16 = 0x01F7;
const TAG_LAYERS: u16 = 0x01F8;
const TAG_DEFINITIONS: u16 = 0x01F9;
const TAG_CAMERA_MODEL: u16 = 0x01FA;
const TAG_RENDERING: u16 = 0x01FB;
const TAG_AXES: u16 = 0x01FC;
const TAG_FONTS: u16 = 0x01FD;
const TAG_TEXT_STYLE: u16 = 0x01FE;
const TAG_DIM_STYLE: u16 = 0x01FF;
const TAG_OPTIONS_MODEL: u16 = 0x0200;
const TAG_SHADOWS: u16 = 0x0204;
const TAG_CLASSIFICATIONS: u16 = 0x0205;
const TAG_STYLES: u16 = 0x0206;
const TAG_PAGES_MODEL: u16 = 0x0207;
const TAG_LINE_STYLES: u16 = 0x0208;
const TAG_MODEL_PROPS: u16 = 0x0209;
const TAG_CLASSIF_SCHEMA: u16 = 0x6784;
const TAG_CLASSIF_DIR: u16 = 0x6785;
const TAG_CLASSIF_NAME: u16 = 0x6786;
const TAG_CLASSIF_MEMBER: u16 = 0x6787;

// Entity base & drawing element tags
const TAG_ENTITY_BASE: u16 = 0x05DC;
const TAG_ENTITY_ATTRS: u16 = 0x05DD;
const TAG_ENTITY_ID: u16 = 0x05DE;
const TAG_DRAWING: u16 = 0x07D0;
const TAG_FRONT_MATERIAL: u16 = 0x07D1;
const TAG_LAYER_REF: u16 = 0x07D2;
const TAG_FLAGS: u16 = 0x07D3;

// Geometry & topology tags
const TAG_VERTEX: u16 = 0x09C4;
const TAG_VERTEX_POINT: u16 = 0x09C5;
const TAG_EDGE: u16 = 0x0BB8;
const TAG_EDGE_START: u16 = 0x0BB9;
const TAG_EDGE_END: u16 = 0x0BBA;
const TAG_EDGE_CURVE: u16 = 0x0BBB;
const TAG_FACE: u16 = 0x0DAC;
const TAG_FACE_PLANE: u16 = 0x0DAD;
const TAG_FACE_LOOPS: u16 = 0x0DAE;
const TAG_FACE_BACK_MATERIAL: u16 = 0x0DAF;
const TAG_EDGE_USE: u16 = 0x0FA0;
const TAG_EDGE_USE_ID: u16 = 0x0FA1;
const TAG_EDGE_USE_REVERSED: u16 = 0x0FA2;
const TAG_LOOP: u16 = 0x1194;
const TAG_LOOP_EDGES: u16 = 0x1195;

// Definition container list tags
const TAG_DEF_CONTAINER: u16 = 0x1388;
const TAG_VERTICES: u16 = 0x1389;
const TAG_EDGES: u16 = 0x138A;
const TAG_FACES: u16 = 0x138B;
const TAG_COMPONENTS: u16 = 0x138C;
const TAG_GROUPS: u16 = 0x138D;
const TAG_IMAGES: u16 = 0x1390;
const TAG_GUIDE_LINES: u16 = 0x1391;
const TAG_GUIDE_POINTS: u16 = 0x1392;
const TAG_SECTION_PLANES: u16 = 0x1393;
const TAG_ACTIVE_SECTION: u16 = 0x1394;
const TAG_CURVES: u16 = 0x1396;
const TAG_ARC_CURVES: u16 = 0x1397;
const TAG_TEXTS: u16 = 0x1398;
const TAG_DIMENSIONS: u16 = 0x1399;
const TAG_DIM_RADIALS: u16 = 0x139A;
const TAG_BOUNDS: u16 = 0x13A0;

// Definitions, instances, groups, images
const TAG_DEFINITION: u16 = 0x157C;
const TAG_DEF_GUID: u16 = 0x157D;
const TAG_DEF_NAME: u16 = 0x157E;
const TAG_DEF_DESCRIPTION: u16 = 0x157F;
const TAG_DEF_PATH: u16 = 0x1580;
const TAG_DEF_LOAD_TIME: u16 = 0x1581;
const TAG_DEF_INTERNAL: u16 = 0x1582;
const TAG_DEF_KIND: u16 = 0x1583;
const TAG_DEF_THUMBNAIL: u16 = 0x1585;
const TAG_DEF_SECTION: u16 = 0x1770;
const TAG_DEF_LIST: u16 = 0x1771;
const TAG_INSTANCE: u16 = 0x1964;
const TAG_INSTANCE_NAME: u16 = 0x1965;
const TAG_INSTANCE_TRANSFORM: u16 = 0x1966;
const TAG_INSTANCE_DEF_REF: u16 = 0x1967;
const TAG_INSTANCE_GUID: u16 = 0x1968;
const TAG_DEF_BEHAVIOUR: u16 = 0x1B58;
const TAG_BEHAVIOUR_SNAP_TO: u16 = 0x1B59;
const TAG_BEHAVIOUR_NO_SCALE: u16 = 0x1B5A;
const TAG_BEHAVIOUR_CUTS_OPENING: u16 = 0x1B5B;
const TAG_BEHAVIOUR_IS_2D: u16 = 0x1B5C;
const TAG_BEHAVIOUR_ALWAYS_FACE_CAM: u16 = 0x1B5D;
const TAG_BEHAVIOUR_SHADOWS_FACE_SUN: u16 = 0x1B5E;
const TAG_GROUP: u16 = 0x1D4C;
const TAG_IMAGE: u16 = 0x1F40;
const TAG_THUMB_WRAP_A: u16 = 0x251C;
const TAG_THUMB_WRAP_PATH: u16 = 0x251E;

// Materials
const TAG_MATERIAL_SECTION: u16 = 0x30D4;
const TAG_MATERIAL_LIST: u16 = 0x30D5;
const TAG_MATERIAL_ACTIVE: u16 = 0x30D6;
const TAG_MATERIAL: u16 = 0x32C8;
const TAG_MATERIAL_NAME: u16 = 0x32CC;

// Camera
const TAG_CAMERA: u16 = 0x34BC;
const TAG_CAMERA_EYE: u16 = 0x34BD;
const TAG_CAMERA_TARGET: u16 = 0x34BE;
const TAG_CAMERA_UP: u16 = 0x34BF;
const TAG_CAMERA_CLIP_NEAR: u16 = 0x34C0;
const TAG_CAMERA_CLIP_FAR: u16 = 0x34C1;
const TAG_CAMERA_PERSPECTIVE: u16 = 0x34C2;
const TAG_CAMERA_HEIGHT: u16 = 0x34C3;
const TAG_CAMERA_FOV: u16 = 0x34C4;
const TAG_CAMERA_ASPECT_RATIO: u16 = 0x34C5;
const TAG_CAMERA_FOV_IS_HEIGHT: u16 = 0x34C6;
const TAG_CAMERA_DESCRIPTION: u16 = 0x34C8;
const TAG_CAMERA_IMAGE_WIDTH: u16 = 0x34C9;
const TAG_CAMERA_IS_2D: u16 = 0x34CA;
const TAG_CAMERA_SCALE_2D: u16 = 0x34CB;
const TAG_CAMERA_CENTER_2D_X: u16 = 0x34CC;
const TAG_CAMERA_CENTER_2D_Y: u16 = 0x34CD;

// Attribute dictionaries
const TAG_ATTR_LIST: u16 = 0x36B1;
const TAG_ATTR_SET: u16 = 0x36B2;
const TAG_ATTR_DICT: u16 = 0x36B3;
const TAG_ATTR_NAME: u16 = 0x36B4;
const TAG_ATTR_ENTRIES: u16 = 0x36B5;
const TAG_ATTR_KEY: u16 = 0x36B6;
const TAG_FACE_UV: u16 = 0x2710;
const TAG_FACE_UV_FRONT: u16 = 0x2711;
const TAG_FACE_UV_BACK: u16 = 0x2712;
const TAG_FACE_UV_SIDE: u16 = 0x2713;
const TAG_FACE_UV_FLAGS: u16 = 0x2714;
const TAG_FACE_UV_MATRIX: u16 = 0x2715;
const TAG_FACE_UV_PROJ: u16 = 0x2716;
const TAG_FACE_UV_PINS: u16 = 0x2717;
const TAG_FACE_UV_PIN: u16 = 0x2718;
const TAG_FACE_UV_PIN_UV: u16 = 0x2719;
const TAG_FACE_UV_PIN_PT: u16 = 0x271A;
const TAG_ATTR_VALUE: u16 = 0x38A4;
const TAG_ATTR_VAL_INT: u16 = 0x38A7;
const TAG_ATTR_VAL_DOUBLE: u16 = 0x38A9;
const TAG_ATTR_VAL_BOOL: u16 = 0x38AA;
const TAG_ATTR_VAL_TIME: u16 = 0x38AC;
const TAG_ATTR_VAL_STRING: u16 = 0x38AD;
const TAG_ATTR_VAL_ARRAY: u16 = 0x38AE;
const TAG_ATTR_VAL_LENGTH: u16 = 0x38AF;
const TAG_ATTR_VAL_POINT3D: u16 = 0x38B4;
const TAG_ATTR_VAL_VECTOR3D: u16 = 0x38B5;

// Layers / folders / line styles
const TAG_LAYER_SECTION: u16 = 0x3A98;
const TAG_LAYER_LIST: u16 = 0x3A99;
const TAG_LAYER_ACTIVE: u16 = 0x3A9A;
const TAG_LAYER_FOLDERS: u16 = 0x3A9B;
const TAG_LAYER: u16 = 0x3C8C;
const TAG_LAYER_NAME: u16 = 0x3C8D;
const TAG_LAYER_HIDDEN: u16 = 0x3C8E;
const TAG_LAYER_MATERIAL: u16 = 0x3C8F;
const TAG_LAYER_LINESTYLE: u16 = 0x3C91;
const TAG_LAYER_FOLDER: u16 = 0x3E80;
const TAG_LAYER_FOLDER_NAME: u16 = 0x3E81;
const TAG_LAYER_FOLDER_VIS: u16 = 0x3E82;
const TAG_LAYER_FOLDER_SUBS: u16 = 0x3E83;
const TAG_LAYER_FOLDER_ITEMS: u16 = 0x3E84;
const TAG_LINESTYLE_MGR: u16 = 0x4074;
const TAG_LINESTYLE_LIST: u16 = 0x4075;
const TAG_LINESTYLE: u16 = 0x4076;
const TAG_LINESTYLE_NAME: u16 = 0x4077;
const TAG_LINESTYLE_PATTERN: u16 = 0x4078;
const TAG_LINESTYLE_LENGTH_SCALE: u16 = 0x4079;
const TAG_LINESTYLE_WIDTH_SCALE: u16 = 0x407A;
const TAG_LINESTYLE_TYPE: u16 = 0x407B;
const TAG_LINESTYLE_USER_FLAG: u16 = 0x407C;

// Guides, section planes, axes
const TAG_ANNOTATION_BASE: u16 = 0x4268;
const TAG_GUIDE_LINE: u16 = 0x4269;
const TAG_GUIDE_BODY: u16 = 0x426A;
const TAG_GUIDE_STIPPLE: u16 = 0x426B;
const TAG_GUIDE_POINT: u16 = 0x426C;
const TAG_GUIDE_POSITION: u16 = 0x426D;
const TAG_GUIDE_ANCHOR: u16 = 0x426E;
const TAG_GUIDE_DISPLAY_LINE: u16 = 0x426F;
const TAG_SECTION_PLANE: u16 = 0x445C;
const TAG_SECTION_PLANE_EQ: u16 = 0x445D;
const TAG_SECTION_NAME: u16 = 0x445E;
const TAG_SECTION_SYMBOL: u16 = 0x445F;
const TAG_AXES_CONTAINER: u16 = 0x4650;
const TAG_AXES_ORIGIN: u16 = 0x4651;
const TAG_AXES_X: u16 = 0x4652;
const TAG_AXES_Y: u16 = 0x4653;
const TAG_AXES_Z: u16 = 0x4654;

// Curves & arcs
const TAG_CURVE: u16 = 0x4A38;
const TAG_CURVE_COUNT: u16 = 0x4A39;
const TAG_CURVE_FIRST: u16 = 0x4A3B;
const TAG_CURVE_LAST: u16 = 0x4A3C;
const TAG_ARC_CURVE: u16 = 0x4C2C;
const TAG_ARC_FRAME: u16 = 0x4C2D;

// Fonts & connections
const TAG_FONT_MGR: u16 = 0x4E20;
const TAG_FONT_LIST: u16 = 0x4E21;
const TAG_FONT: u16 = 0x5014;
const TAG_FONT_NAME: u16 = 0x5015;
const TAG_FONT_ITALIC: u16 = 0x5016;
const TAG_FONT_BOLD: u16 = 0x5017;
const TAG_FONT_POINT_SIZE: u16 = 0x5018;
const TAG_FONT_USE_WORLD_SIZE: u16 = 0x5019;
const TAG_FONT_WORLD_SIZE: u16 = 0x501A;
const TAG_CONNECTION: u16 = 0x5208;
const TAG_CONNECTION_POINT: u16 = 0x520A;
const TAG_CONNECTION_REF_A: u16 = 0x520B;
const TAG_CONNECTION_REF: u16 = 0x53FC;
const TAG_CONNECTION_VERTEX: u16 = 0x53FD;
const TAG_CONNECTION_PATH: u16 = 0x53FE;

// Texts & dimensions
const TAG_TEXT: u16 = 0x55F0;
const TAG_TEXT_STRING: u16 = 0x55F1;
const TAG_TEXT_SCREEN_X: u16 = 0x55F2;
const TAG_TEXT_SCREEN_Y: u16 = 0x55F3;
const TAG_TEXT_ANCHOR: u16 = 0x55F4;
const TAG_TEXT_VECTOR: u16 = 0x55F5;
const TAG_TEXT_UP: u16 = 0x55F7;
const TAG_TEXT_FONT: u16 = 0x55F9;
const TAG_TEXT_ARROW: u16 = 0x55FA;
const TAG_TEXT_HAS_LEADER: u16 = 0x55FC;
const TAG_TEXT_LEADER_TYPE: u16 = 0x55FD;
const TAG_TEXT_STYLE_CONTAINER: u16 = 0x57E4;
const TAG_TEXT_STYLE_FONT: u16 = 0x57E5;
const TAG_TEXT_STYLE_ARROW: u16 = 0x57E7;
const TAG_TEXT_STYLE_ALIGN: u16 = 0x57E8;
const TAG_TEXT_STYLE_LEADER_TYPE: u16 = 0x57EA;
const TAG_TEXT_STYLE_DISPLAY_LEADER: u16 = 0x57EB;
const TAG_TEXT_STYLE_COLOR: u16 = 0x57EC;
const TAG_TEXT_STYLE_LEADER_COLOR: u16 = 0x57ED;
const TAG_DIM_HEAD: u16 = 0x59D8;
const TAG_DIM_HEAD_TEXT: u16 = 0x59D9;
const TAG_DIM_HEAD_FONT: u16 = 0x59DA;
const TAG_DIM_HEAD_ARROW: u16 = 0x59DC;
const TAG_DIMENSION: u16 = 0x5BCC;
const TAG_DIM_START: u16 = 0x5BCD;
const TAG_DIM_END: u16 = 0x5BCE;
const TAG_DIM_NORMAL: u16 = 0x5BCF;
const TAG_DIM_XAXIS: u16 = 0x5BD0;
const TAG_DIM_ALIGN_MODE: u16 = 0x5BD1;
const TAG_DIM_OFFSET: u16 = 0x5BD2;
const TAG_DIM_ARROW: u16 = 0x5BD4;
const TAG_DIM_RADIAL: u16 = 0x5DC0;
const TAG_DIM_RADIAL_TARGET: u16 = 0x5DC1;
const TAG_DIM_RADIAL_ANGLE: u16 = 0x5DC3;
const TAG_DIM_RADIAL_OFFSET: u16 = 0x5DC4;
const TAG_DIM_RADIAL_IS_DIAMETER: u16 = 0x5DC5;
const TAG_DIM_STYLE_CONTAINER: u16 = 0x5FB4;
const TAG_DIM_STYLE_FONT: u16 = 0x5FB5;
const TAG_DIM_STYLE_HAS_3D: u16 = 0x5FB6;
const TAG_DIM_STYLE_SHOW_UNITS: u16 = 0x5FB7;
const TAG_DIM_STYLE_EXT_OFFSET: u16 = 0x5FB8;
const TAG_DIM_STYLE_EXT_OVERSHOOT: u16 = 0x5FB9;
const TAG_DIM_STYLE_LINE_WEIGHT: u16 = 0x5FBA;
const TAG_DIM_STYLE_ARROW_TYPE: u16 = 0x5FBB;
const TAG_DIM_STYLE_ARROW_SIZE: u16 = 0x5FBC;
const TAG_DIM_STYLE_COLOR: u16 = 0x5FC4;
const TAG_DIM_STYLE_TEXT_COLOR: u16 = 0x5FC5;
const TAG_DIM_STYLE_ALIGN_MODE: u16 = 0x5FC6;

// Options, shadows, styles, pages, rendering options
const TAG_OPTIONS_MGR: u16 = 0x61A8;
const TAG_OPTIONS_PROVIDERS: u16 = 0x61A9;
const TAG_OPTIONS_PROVIDER: u16 = 0x61AA;
const TAG_OPTIONS_PROV_NAME: u16 = 0x61AB;
const TAG_OPTIONS_PROV_ENTRIES: u16 = 0x61AC;
const TAG_OPTIONS_KEY: u16 = 0x61AD;
const TAG_SHADOW_CONTAINER: u16 = 0x6590;
const TAG_SHADOW_TIME: u16 = 0x6591;
const TAG_SHADOW_DST: u16 = 0x6592;
const TAG_SHADOW_CITY: u16 = 0x6593;
const TAG_SHADOW_COUNTRY: u16 = 0x6594;
const TAG_SHADOW_LONGITUDE: u16 = 0x6595;
const TAG_SHADOW_LATITUDE: u16 = 0x6596;
const TAG_SHADOW_TZ_OFFSET: u16 = 0x6597;
const TAG_SHADOW_NORTH_VEC: u16 = 0x6598;
const TAG_SHADOW_DISPLAY: u16 = 0x6599;
const TAG_SHADOW_DISPLAY_NORTH: u16 = 0x659A;
const TAG_SHADOW_ON_ALL_FACES: u16 = 0x659B;
const TAG_SHADOW_ON_GROUND: u16 = 0x659C;
const TAG_SHADOW_EDGES_CAST: u16 = 0x659D;
const TAG_SHADOW_LIGHT: u16 = 0x659E;
const TAG_SHADOW_DARK: u16 = 0x659F;
const TAG_SHADOW_SUN_SHADING: u16 = 0x65A0;
const TAG_STYLE_MGR: u16 = 0x6978;
const TAG_STYLE_LIST: u16 = 0x6979;
const TAG_STYLE_SELECTED: u16 = 0x697A;
const TAG_STYLE_WORKING: u16 = 0x697B;
const TAG_STYLE: u16 = 0x6B6C;
const TAG_STYLE_GUID: u16 = 0x6B6D;
const TAG_STYLE_PATH: u16 = 0x6B6E;
const TAG_STYLE_NAME: u16 = 0x6B6F;
const TAG_STYLE_DESC: u16 = 0x6B70;
const TAG_PAGE_LIST: u16 = 0x6D60;
const TAG_PAGE_ITEMS: u16 = 0x6D61;
const TAG_PAGE_ACTIVE: u16 = 0x6D62;
const TAG_PAGE_BASE: u16 = 0x6F54;
const TAG_PAGE_BASE_NAME: u16 = 0x6F55;
const TAG_PAGE_BASE_DESC: u16 = 0x6F56;
const TAG_PAGE: u16 = 0x7148;
const TAG_PAGE_FLAGS: u16 = 0x7149;
const TAG_PAGE_CAMERA: u16 = 0x714A;
const TAG_PAGE_HIDDEN_ENTITIES: u16 = 0x714B;
const TAG_PAGE_STYLE: u16 = 0x714C;
const TAG_PAGE_RENDERING: u16 = 0x714D;
const TAG_PAGE_SHADOWS: u16 = 0x714E;
const TAG_PAGE_AXES: u16 = 0x714F;
const TAG_PAGE_HIDDEN_LAYERS: u16 = 0x7150;
const TAG_PAGE_ACTIVE_SECTIONS: u16 = 0x7151;
const TAG_PAGE_ANIMATION: u16 = 0x7152;
const TAG_PAGE_NAME_FALLBACK: u16 = 0x7153;
const TAG_PAGE_TRANSITION: u16 = 0x7154;
const TAG_PAGE_DELAY: u16 = 0x7155;
const TAG_RO_CONTAINER: u16 = 0x733C;
const TAG_RO_RENDER_MODE: u16 = 0x733D;
const TAG_RO_EDGE_DISPLAY_MODE: u16 = 0x7341;
const TAG_RO_DISPLAY_COLOR_BY_LAYER: u16 = 0x7347;
const TAG_RO_EDGE_COLOR_MODE: u16 = 0x7348;
const TAG_RO_BACKGROUND_COLOR: u16 = 0x7357;
const TAG_RO_FACE_FRONT_COLOR: u16 = 0x735C;
const TAG_RO_FACE_BACK_COLOR: u16 = 0x735D;
const TAG_RO_DISPLAY_FOG: u16 = 0x735F;
const TAG_RO_FOG_COLOR: u16 = 0x7360;
const TAG_RO_SKY_COLOR: u16 = 0x7365;
const TAG_RO_HORIZON_COLOR: u16 = 0x7366;
const TAG_RO_GROUND_COLOR: u16 = 0x7367;
const TAG_RO_DRAW_HIDDEN_GEOMETRY: u16 = 0x7380;
const TAG_RO_DRAW_HIDDEN_OBJECTS: u16 = 0x7381;

// resource-cap: MAX_VFF_HEADER_BYTES = 2
const MAX_VFF_HEADER_BYTES: u16 = 1024;
// resource-cap: MAX_METADATA_BYTES = 2
const MAX_METADATA_BYTES: u64 = 256 * 1024;
// resource-cap: MAX_META_TLV_NODES = 4
pub(crate) const MAX_META_TLV_NODES: usize = 4096;
// resource-cap: MAX_MODEL_SECTIONS = 4
pub(crate) const MAX_MODEL_SECTIONS: usize = 4096;
// resource-cap: MAX_MODEL_TLV_NODES = 4
pub(crate) const MAX_MODEL_TLV_NODES: usize = 16_000_000;
// resource-cap: MAX_UNKNOWN_TLV_RECORDS = 4
pub(crate) const MAX_UNKNOWN_TLV_RECORDS: usize = 4_096;
// resource-cap: MAX_UNMAPPED_TAG_KINDS = 4
const MAX_UNMAPPED_TAG_KINDS: usize = 256;
// resource-cap: MAX_VFF_TLV_DEPTH = 2
pub(crate) const MAX_VFF_TLV_DEPTH: usize = 64;
// resource-cap: MAX_XML_BYTES = 2
const MAX_XML_BYTES: u64 = 4 * 1024 * 1024;
// resource-cap: MAX_XML_MEMBERS = 4
pub(crate) const MAX_XML_MEMBERS: usize = 1024;
// resource-cap: MAX_XML_NODES = 4
pub(crate) const MAX_XML_NODES: usize = 65_536;
// resource-cap: MAX_TEXTURE_BYTES = 2
const MAX_TEXTURE_BYTES: u64 = 32 * 1024 * 1024;
// resource-cap: MAX_TEXTURE_MEMBERS = 4
pub(crate) const MAX_TEXTURE_MEMBERS: usize = 1024;
// resource-cap: MAX_ID_LIST_ITEMS = 4
pub(crate) const MAX_ID_LIST_ITEMS: usize = 65_536;
// resource-cap: MAX_ATTR_ARRAY_DEPTH = 2
const MAX_ATTR_ARRAY_DEPTH: usize = 16;

/// Empty `0x520C` connection reference wrapper (`0x53FC` -> empty `0x53FE`).
const EMPTY_CONN_REF: [u8; 12] = [
    0xFC, 0x53, 0x06, 0x00, 0x00, 0x00, 0xFE, 0x53, 0x00, 0x00, 0x00, 0x00,
];

/// Relative semi-axis mismatch above which an arc frame is treated as elliptical.
const ELLIPSE_RADIUS_REL_TOL: f64 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VffHeader {
    pub(crate) header_len: u16,
    pub(crate) vff_major: u16,
    pub(crate) vff_minor: u16,
    pub(crate) header_field: u32,
    pub(crate) zip_offset: usize,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct VffMetaSummary {
    pub(crate) app_version: Option<String>,
    pub(crate) schema_major: Option<u16>,
    pub(crate) schema_minor: Option<u16>,
    pub(crate) vff_major: Option<u16>,
    pub(crate) vff_minor: Option<u16>,
    pub(crate) model_guid: Option<[u8; 16]>,
    pub(crate) name: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) units_name: Option<String>,
    pub(crate) saved_path: Option<String>,
    pub(crate) model_thumbnail_path: Option<String>,
    pub(crate) preview_thumbnail_path: Option<String>,
    pub(crate) last_saved_by: Option<String>,
    pub(crate) last_saved_timestamp: Option<u32>,
    pub(crate) save_history: Vec<SaveHistoryEntry>,
    pub(crate) scan_capped: bool,
    pub(crate) unmapped_tags: BTreeMap<(&'static str, u16), u64>,
}

/// Decoded archive member payload held either borrowed from a stored slice or
/// owned after bounded decompression.
pub(crate) enum MemberBytes<'a> {
    Borrowed(View<'a>),
    Owned(Vec<u8>),
}

impl MemberBytes<'_> {
    pub(crate) fn as_slice(&self) -> &[u8] {
        match self {
            Self::Borrowed(view) => view.window(),
            Self::Owned(bytes) => bytes.as_slice(),
        }
    }

    fn view(&self) -> View<'_> {
        match self {
            Self::Borrowed(view) => *view,
            Self::Owned(bytes) => View::over_retained(bytes),
        }
    }
}

/// Preview thumbnail bytes returned with the media type detected from leading
/// image signature bytes.
pub(crate) struct PreviewImage<'a> {
    pub(crate) name: String,
    pub(crate) bytes: MemberBytes<'a>,
    pub(crate) mime: &'static str,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VffModelSummary {
    pub(crate) section_count: usize,
    pub(crate) scan_capped: bool,
}

pub(crate) fn starts_with_vff_prefix(after_preamble: View<'_>) -> bool {
    let bytes = after_preamble.unread();
    let check_len = bytes.len().min(VFF_MAGIC.len());
    bytes[..check_len] == VFF_MAGIC[..check_len]
}

pub(crate) fn is_vff_magic(after_preamble: View<'_>) -> bool {
    after_preamble.unread().starts_with(&VFF_MAGIC)
}

pub(crate) fn detect_prefix(after_preamble: View<'_>) -> Confidence {
    let mut cursor = after_preamble;
    if cursor.remaining() < VFF_MAGIC.len() {
        return if starts_with_vff_prefix(cursor) {
            Confidence::Medium
        } else {
            Confidence::No
        };
    }
    let Some(magic) = cursor.array::<3>() else {
        return Confidence::No;
    };
    if magic != VFF_MAGIC {
        return Confidence::No;
    }
    let Some(header_len) = cursor.u16_le() else {
        return Confidence::Medium;
    };
    if !(8..=MAX_VFF_HEADER_BYTES).contains(&header_len) {
        return Confidence::No;
    }
    let payload_len = usize::from(header_len);
    if cursor.remaining() < payload_len {
        return Confidence::Medium;
    }
    if cursor.skip(payload_len).is_none() {
        return Confidence::Medium;
    }
    let rest = cursor.unread();
    if rest.len() < ZIP_LOCAL_HEADER_MAGIC.len() {
        return if ZIP_LOCAL_HEADER_MAGIC.starts_with(rest) {
            Confidence::Medium
        } else {
            Confidence::No
        };
    }
    if rest.starts_with(&ZIP_LOCAL_HEADER_MAGIC) {
        Confidence::High
    } else {
        Confidence::No
    }
}

pub(crate) fn parse_header(after_preamble: View<'_>) -> Option<VffHeader> {
    let mut cursor = after_preamble;
    let magic = cursor.array::<3>()?;
    if magic != VFF_MAGIC {
        return None;
    }
    let header_len = cursor.u16_le()?;
    if !(8..=MAX_VFF_HEADER_BYTES).contains(&header_len) {
        return None;
    }
    let vff_major = cursor.u16_le()?;
    let vff_minor = cursor.u16_le()?;
    let header_field = cursor.u32_le()?;
    let extra = usize::from(header_len).checked_sub(8)?;
    cursor.skip(extra)?;
    Some(VffHeader {
        header_len,
        vff_major,
        vff_minor,
        header_field,
        zip_offset: cursor.position(),
    })
}

pub(crate) fn entry_role(name: &str) -> ContainerRole {
    match name {
        MODEL_DAT_MEMBER => ContainerRole::ModelData,
        META_DAT_MEMBER => ContainerRole::Metadata,
        DEFAULT_MODEL_THUMBNAIL | DEFAULT_PREVIEW_THUMBNAIL => ContainerRole::PreviewImage,
        _ if name.ends_with('/') => ContainerRole::Directory,
        _ if name.starts_with("thumbnails/") => ContainerRole::PreviewImage,
        _ if name.starts_with("materials/") => ContainerRole::MaterialTexture,
        _ if name.starts_with("styles/") || name.starts_with("watermarks/") => {
            ContainerRole::Auxiliary
        }
        _ => ContainerRole::Other,
    }
}

enum MemberOpenError {
    Rejected(String),
    OverBudget(String),
}

fn open_optional_member<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &ArchiveSnapshot<'a>,
    name: &str,
    max_bytes: u64,
    require_nonempty: bool,
    check_retained: bool,
) -> Result<MemberBytes<'a>, MemberOpenError> {
    let Some(entry) = snapshot.entry(name) else {
        return Err(MemberOpenError::Rejected(format!(
            "`{name}` is missing from archive"
        )));
    };
    if entry.encrypted
        || (require_nonempty && entry.uncompressed_size == 0)
        || entry.uncompressed_size > max_bytes
        || entry.uncompressed_size > ctx.per_expand_allowance()
        || !matches!(
            entry.compression,
            ZipCompression::Stored | ZipCompression::Deflate
        )
    {
        return Err(MemberOpenError::Rejected(format!(
            "`{name}` exceeds admission bounds or uses an unsupported method"
        )));
    }
    if entry.compression == ZipCompression::Deflate
        && entry.uncompressed_size > ctx.policy().limits.max_decompressed_bytes_total
    {
        return Err(MemberOpenError::Rejected(format!(
            "`{name}` exceeds total decompression budget"
        )));
    }
    if check_retained && entry.uncompressed_size > ctx.retained_bytes_available() {
        return Err(MemberOpenError::OverBudget(format!(
            "`{name}` exceeds remaining retained-byte allowance"
        )));
    }
    match entry.compression {
        ZipCompression::Stored => {
            snapshot
                .open(ctx, name)
                .map(MemberBytes::Borrowed)
                .map_err(|error| {
                    MemberOpenError::Rejected(format!("`{name}` could not be read: {error}"))
                })
        }
        ZipCompression::Deflate => {
            let local_arena = DecodeArena::new();
            match ctx.try_transaction(&local_arena, |task| snapshot.open_owned(task, name)) {
                Ok(bytes) => Ok(MemberBytes::Owned(bytes)),
                Err(Rollback::Unfit) => Err(MemberOpenError::Rejected(format!(
                    "`{name}` exceeds remaining decompression budget"
                ))),
                Err(Rollback::Failed(error)) => Err(MemberOpenError::Rejected(format!(
                    "`{name}` could not be expanded: {error}"
                ))),
            }
        }
        ZipCompression::Zstd | ZipCompression::Unsupported(_) => Err(MemberOpenError::Rejected(
            format!("`{name}` uses an unsupported compression method"),
        )),
    }
}

pub(crate) fn read_meta_dat(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<VffMetaSummary>, CodecError> {
    if snapshot.entry(META_DAT_MEMBER).is_none() {
        losses.push(
            SkpLossCode::MetadataUnreadable.note("VFF archive does not contain `meta/meta.dat`"),
        );
        return Ok(None);
    }
    let payload = match open_optional_member(
        ctx,
        snapshot,
        META_DAT_MEMBER,
        MAX_METADATA_BYTES,
        false,
        false,
    ) {
        Ok(bytes) => bytes,
        Err(MemberOpenError::Rejected(reason) | MemberOpenError::OverBudget(reason)) => {
            losses.push(SkpLossCode::MetadataUnreadable.note(reason));
            return Ok(None);
        }
    };
    match parse_meta_tlv(ctx, payload.view()) {
        Ok(summary) => {
            for ((scope, tag), count) in &summary.unmapped_tags {
                if *scope == "meta-tail" {
                    losses.push(SkpLossCode::RecordMalformed.note(
                        "`meta/meta.dat` has trailing bytes after root TLV record".to_owned(),
                    ));
                } else {
                    losses.push(SkpLossCode::RecordUnsupported.note(format!(
                        "{scope} tag 0x{tag:04x}: {count} record(s) skipped"
                    )));
                }
            }
            Ok(Some(summary))
        }
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(error) => {
            losses.push(SkpLossCode::MetadataUnreadable.note(format!(
                "`meta/meta.dat` TLV structure is unreadable: {error}"
            )));
            Ok(None)
        }
    }
}

pub(crate) fn read_preview_thumbnail<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &ArchiveSnapshot<'a>,
    meta: Option<&VffMetaSummary>,
    losses: &mut Vec<LossNote>,
) -> Option<PreviewImage<'a>> {
    let mut candidates: Vec<&str> = Vec::new();
    if let Some(meta) = meta {
        if let Some(path) = meta.preview_thumbnail_path.as_deref() {
            candidates.push(path);
        }
        if let Some(path) = meta.model_thumbnail_path.as_deref() {
            candidates.push(path);
        }
    }
    candidates.push(DEFAULT_PREVIEW_THUMBNAIL);
    candidates.push(DEFAULT_MODEL_THUMBNAIL);

    let chosen = candidates
        .into_iter()
        .find(|candidate| snapshot.entry(candidate).is_some());
    let name = chosen?;
    let bytes = match open_optional_member(ctx, snapshot, name, MAX_THUMBNAIL_BYTES, true, true) {
        Ok(bytes) => bytes,
        Err(MemberOpenError::OverBudget(reason)) => {
            losses.push(SkpLossCode::ThumbnailOverBudget.note(reason));
            return None;
        }
        Err(MemberOpenError::Rejected(reason)) => {
            losses.push(SkpLossCode::ThumbnailUnreadable.note(reason));
            return None;
        }
    };
    let Some(mime) = sniff_image_mime(bytes.as_slice()) else {
        losses.push(SkpLossCode::ThumbnailUnreadable.note(format!(
            "`{name}` does not open with a PNG, JPEG, BMP, or WebP signature"
        )));
        return None;
    };
    Some(PreviewImage {
        name: name.to_owned(),
        bytes,
        mime,
    })
}

/// Reads `model.dat`, `materials/*/material.xml`, and `styles/*/style.xml`
/// into a unified [`SkpModel`].
pub(crate) fn read_vff_model(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    version: &str,
    header: &VffHeader,
    meta: Option<&VffMetaSummary>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<(SkpModel, VffModelSummary)>, CodecError> {
    if snapshot.entry(MODEL_DAT_MEMBER).is_none() {
        losses.push(
            SkpLossCode::ModelStreamUnreadable.note("VFF archive does not contain `model.dat`"),
        );
        return Ok(None);
    }
    let payload = match open_optional_member(
        ctx,
        snapshot,
        MODEL_DAT_MEMBER,
        ctx.per_expand_allowance(),
        false,
        false,
    ) {
        Ok(bytes) => bytes,
        Err(MemberOpenError::Rejected(reason) | MemberOpenError::OverBudget(reason)) => {
            losses.push(SkpLossCode::ModelStreamUnreadable.note(reason));
            return Ok(None);
        }
    };

    let mut metadata = ModelMetadata::new(SkpFamily::Vff, version);
    metadata.vff_version = Some((header.vff_major, header.vff_minor));
    metadata.vff_header_field = Some(header.header_field);
    if let Some(meta) = meta {
        metadata.schema_version = match (meta.schema_major, meta.schema_minor) {
            (Some(maj), Some(min)) => Some((maj, min)),
            _ => None,
        };
        metadata.guid = meta.model_guid;
        metadata.name.clone_from(&meta.name);
        metadata.description.clone_from(&meta.description);
        metadata.saved_path.clone_from(&meta.saved_path);
        metadata.saved_timestamp = meta.last_saved_timestamp;
        metadata.save_history.clone_from(&meta.save_history);
        metadata.units_name.clone_from(&meta.units_name);
        metadata
            .model_thumbnail_path
            .clone_from(&meta.model_thumbnail_path);
        metadata
            .preview_thumbnail_path
            .clone_from(&meta.preview_thumbnail_path);
    }

    let mut state = VffBuilder::new(SkpModel::new(metadata));
    let section_budget = WorkBudget::new(MAX_MODEL_SECTIONS);
    let summary = match state.parse_model_dat(ctx, payload.view(), &section_budget) {
        Ok(summary) => summary,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(SkpLossCode::ModelStreamUnreadable.note(format!(
                "`model.dat` root TLV framing is unreadable: {error}"
            )));
            return Ok(None);
        }
    };

    state.resolve_all_refs();
    state.eliminate_definition_cycles();
    let mut xml_count = 0usize;
    let mut texture_count = 0usize;
    load_material_xmls(
        ctx,
        snapshot,
        &mut state.model,
        &mut xml_count,
        &mut texture_count,
    );
    load_style_xmls(
        ctx,
        snapshot,
        &mut state.model,
        state.working_style_name.as_deref(),
        &mut xml_count,
    );
    summarize_diagnostics(&state, losses);

    Ok(Some((state.model, summary)))
}

fn next_tlv<'a>(cursor: &mut View<'a>) -> Result<Option<(u16, View<'a>)>, CodecError> {
    if cursor.is_empty() {
        return Ok(None);
    }
    let tag = cursor
        .u16_le()
        .ok_or_else(|| CodecError::malformed("TLV header truncated before tag"))?;
    let len_u32 = cursor
        .u32_le()
        .ok_or_else(|| CodecError::malformed("TLV header truncated before length"))?;
    let len = index_from_u32(len_u32);
    let start = cursor.position();
    let end = start
        .checked_add(len)
        .ok_or_else(|| CodecError::malformed("TLV payload length overflows stream position"))?;
    if cursor.skip(len).is_none() {
        return Err(CodecError::malformed("TLV payload truncated before end"));
    }
    let payload = cursor
        .child(start, end)
        .ok_or_else(|| CodecError::malformed("TLV payload escapes enclosing window"))?;
    Ok(Some((tag, payload)))
}

/// Reads next TLV, recording a truncation diagnostic on `model` instead of
/// failing the enclosing container.
fn next_tlv_soft<'a>(
    cursor: &mut View<'a>,
    model: &mut SkpModel,
    context: &str,
) -> Option<(u16, View<'a>)> {
    match next_tlv(cursor) {
        Ok(item) => item,
        Err(error) => {
            model.push_diagnostic(
                DiagnosticKind::TruncatedRecord,
                format!("{context}: {error}"),
                None,
            );
            cursor.seek_to_end();
            None
        }
    }
}

fn read_var_le_u64(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    let mut val = 0_u64;
    for (idx, &byte) in bytes.iter().enumerate() {
        let shift = u32::try_from(idx.checked_mul(8)?).ok()?;
        val |= u64::from(byte) << shift;
    }
    Some(val)
}

fn is_all_zero(bytes: &[u8]) -> bool {
    bytes.iter().all(|&b| b == 0)
}

fn read_len_prefixed_id_list_charged(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    model: &mut SkpModel,
    context: &str,
) -> Vec<u64> {
    let mut count = 0usize;
    let mut pos = 0usize;
    let mut capped = false;
    while pos < bytes.len() {
        if count >= MAX_ID_LIST_ITEMS {
            capped = true;
            break;
        }
        let width = usize::from(bytes[pos]);
        pos += 1;
        if width == 0 || width > 8 {
            break;
        }
        let Some(end) = pos.checked_add(width) else {
            break;
        };
        if end > bytes.len() {
            break;
        }
        if let Some(next) = count.checked_add(1) {
            count = next;
        } else {
            capped = true;
            break;
        }
        pos = end;
    }
    if capped {
        model.push_diagnostic(
            DiagnosticKind::ScanCapped,
            format!("{context}: id list exceeded cap of {MAX_ID_LIST_ITEMS}"),
            None,
        );
    }
    if count == 0 {
        return Vec::new();
    }
    let Some(byte_cost) = u64_from_index(count).checked_mul(u64_from_index(size_of::<u64>()))
    else {
        model.push_diagnostic(
            DiagnosticKind::ResourceSkipped,
            format!("{context}: id list byte size overflowed"),
            None,
        );
        return Vec::new();
    };
    if ctx.admit_optional(byte_cost, 0, "skp id list").is_err() {
        model.push_diagnostic(
            DiagnosticKind::ResourceSkipped,
            format!("{context}: id list exceeds retained-byte allowance"),
            None,
        );
        return Vec::new();
    }
    let mut out = Vec::new();
    if out.try_reserve_exact(count).is_err() {
        model.push_diagnostic(
            DiagnosticKind::ResourceSkipped,
            format!("{context}: id list allocation failed"),
            None,
        );
        return Vec::new();
    }
    let mut pos = 0usize;
    while pos < bytes.len() && out.len() < count {
        let width = usize::from(bytes[pos]);
        pos += 1;
        if width == 0 || width > 8 {
            break;
        }
        let Some(end) = pos.checked_add(width) else {
            break;
        };
        if end > bytes.len() {
            break;
        }
        if let Some(id) = read_var_le_u64(&bytes[pos..end]) {
            out.push(id);
        }
        pos = end;
    }
    out
}

fn read_f64_array<const N: usize>(bytes: &[u8]) -> Option<[f64; N]> {
    let needed = N.checked_mul(8)?;
    if bytes.len() != needed {
        return None;
    }
    let mut out = [0.0_f64; N];
    let mut view = View::over_retained(bytes);
    for slot in &mut out {
        *slot = view.f64_le()?;
    }
    Some(out)
}

fn read_u32_exact(bytes: &[u8]) -> Option<u32> {
    bytes.try_into().ok().map(assemble_u32_le)
}

fn read_i32_exact(bytes: &[u8]) -> Option<i32> {
    read_u32_exact(bytes).map(u32::cast_signed)
}

fn read_u16_exact(bytes: &[u8]) -> Option<u16> {
    bytes.try_into().ok().map(assemble_u16_le)
}

fn read_utf8_admitted(ctx: &DecodeContext<'_>, bytes: &[u8], op: &'static str) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    if !text.is_empty()
        && ctx
            .admit_optional(u64_from_index(text.len()), 0, op)
            .is_err()
    {
        return None;
    }
    Some(text.to_owned())
}

fn read_utf8_charged(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    model: &mut SkpModel,
    op: &'static str,
) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    if !text.is_empty()
        && ctx
            .admit_optional(u64_from_index(text.len()), 0, op)
            .is_err()
    {
        model.push_diagnostic(
            DiagnosticKind::ResourceSkipped,
            format!("{op} exceeds retained-byte allowance"),
            None,
        );
        return None;
    }
    Some(text.to_owned())
}

fn read_guid_16(bytes: &[u8]) -> Option<[u8; 16]> {
    bytes.try_into().ok()
}

fn unpack_abgr_u32(word: u32) -> Rgba {
    let [r, g, b, a] = word.to_le_bytes();
    Rgba { r, g, b, a }
}

fn draw_flags_from_u8(raw: u8) -> DrawFlags {
    let mut flags = DrawFlags::from_bits(0);
    flags = flags.with(DrawFlags::HIDDEN, (raw & 0x01) != 0);
    flags = flags.with(DrawFlags::CASTS_SHADOWS, (raw & 0x02) != 0);
    flags = flags.with(DrawFlags::RECEIVES_SHADOWS, (raw & 0x04) != 0);
    flags = flags.with(DrawFlags::SMOOTH, (raw & 0x08) != 0);
    flags = flags.with(DrawFlags::SOFT, (raw & 0x10) != 0);
    flags
}

fn parse_meta_tlv(ctx: &DecodeContext<'_>, view: View<'_>) -> Result<VffMetaSummary, CodecError> {
    let mut cursor = view;
    let Some((root_tag, mut root_body)) = next_tlv(&mut cursor)? else {
        return Err(CodecError::malformed("meta.dat is empty"));
    };
    if root_tag != TAG_META_ROOT {
        return Err(CodecError::malformed(format_args!(
            "meta.dat root tag 0x{root_tag:04x} is not 0x{TAG_META_ROOT:04x}"
        )));
    }
    let _depth = ctx.enter_nested("skp meta.dat root")?;
    let budget = WorkBudget::new(MAX_META_TLV_NODES);
    let mut summary = VffMetaSummary::default();

    while let Some((tag, payload)) = next_tlv(&mut root_body)? {
        if !budget.charge() {
            summary.scan_capped = true;
            break;
        }
        let bytes = payload.window();
        match tag {
            TAG_META_VERSION => {
                if let Some(text) =
                    read_utf8_admitted(ctx, bytes, "skp meta version").filter(|t| !t.is_empty())
                {
                    summary.app_version = Some(text);
                }
            }
            TAG_META_SCHEMA_MAJOR => summary.schema_major = read_u16_exact(bytes),
            TAG_META_SCHEMA_MINOR => summary.schema_minor = read_u16_exact(bytes),
            TAG_META_VFF_MAJOR => summary.vff_major = read_u16_exact(bytes),
            TAG_META_VFF_MINOR => summary.vff_minor = read_u16_exact(bytes),
            TAG_META_GUID => summary.model_guid = read_guid_16(bytes),
            TAG_META_NAME => {
                if let Some(text) =
                    read_utf8_admitted(ctx, bytes, "skp meta name").filter(|t| !t.is_empty())
                {
                    summary.name = Some(text);
                }
            }
            TAG_META_DESCRIPTION => {
                if let Some(text) =
                    read_utf8_admitted(ctx, bytes, "skp meta description").filter(|t| !t.is_empty())
                {
                    summary.description = Some(text);
                }
            }
            TAG_META_UNITS => {
                if let Some(text) =
                    read_utf8_admitted(ctx, bytes, "skp meta units").filter(|t| !t.is_empty())
                {
                    summary.units_name = Some(text);
                }
            }
            TAG_META_SAVED_PATH => {
                if let Some(text) =
                    read_utf8_admitted(ctx, bytes, "skp meta saved path").filter(|t| !t.is_empty())
                {
                    summary.saved_path = Some(text);
                }
            }
            TAG_META_MODEL_THUMBNAIL => {
                summary.model_thumbnail_path =
                    parse_thumbnail_ref(ctx, payload, &budget, &mut summary.scan_capped)?;
            }
            TAG_META_PREVIEW_THUMBNAIL => {
                summary.preview_thumbnail_path =
                    parse_thumbnail_ref(ctx, payload, &budget, &mut summary.scan_capped)?;
            }
            TAG_META_SAVE_HISTORY => {
                parse_save_history(ctx, payload, &budget, &mut summary)?;
            }
            0x0069 | 0x006C | 0x0071 | 0x0072 | 0x0079 => {}
            0x006E => {
                if !bytes.is_empty() && summary.unmapped_tags.len() < MAX_UNMAPPED_TAG_KINDS {
                    *summary.unmapped_tags.entry(("meta", tag)).or_insert(0) += 1;
                }
            }
            other => {
                if summary.unmapped_tags.len() < MAX_UNMAPPED_TAG_KINDS
                    || summary.unmapped_tags.contains_key(&("meta", other))
                {
                    *summary.unmapped_tags.entry(("meta", other)).or_insert(0) += 1;
                }
            }
        }
    }
    if !cursor.is_empty() {
        *summary.unmapped_tags.entry(("meta-tail", 0)).or_insert(0) += 1;
    }
    Ok(summary)
}

fn parse_thumbnail_ref(
    ctx: &DecodeContext<'_>,
    mut payload: View<'_>,
    budget: &WorkBudget,
    scan_capped: &mut bool,
) -> Result<Option<String>, CodecError> {
    if payload.is_empty() {
        return Ok(None);
    }
    let _depth = ctx.enter_nested("skp meta thumbnail ref")?;
    while let Some((tag, mut record)) = next_tlv(&mut payload)? {
        if !budget.charge() {
            *scan_capped = true;
            return Ok(None);
        }
        if tag != TAG_THUMBNAIL_RECORD {
            continue;
        }
        let _inner = ctx.enter_nested("skp meta thumbnail record")?;
        while let Some((inner_tag, inner_payload)) = next_tlv(&mut record)? {
            if !budget.charge() {
                *scan_capped = true;
                return Ok(None);
            }
            if inner_tag == TAG_THUMBNAIL_PATH {
                if let Some(text) =
                    read_utf8_admitted(ctx, inner_payload.window(), "skp meta thumbnail path")
                        .filter(|t| !t.is_empty())
                {
                    return Ok(Some(text));
                }
            }
        }
    }
    Ok(None)
}

fn parse_save_history(
    ctx: &DecodeContext<'_>,
    mut payload: View<'_>,
    budget: &WorkBudget,
    summary: &mut VffMetaSummary,
) -> Result<(), CodecError> {
    if payload.is_empty() {
        return Ok(());
    }
    let _d1 = ctx.enter_nested("skp meta save history")?;
    while let Some((tag, mut wrapper)) = next_tlv(&mut payload)? {
        if !budget.charge() {
            summary.scan_capped = true;
            return Ok(());
        }
        if tag != TAG_HISTORY_WRAPPER {
            continue;
        }
        let _d2 = ctx.enter_nested("skp meta save history wrapper")?;
        while let Some((list_tag, mut list)) = next_tlv(&mut wrapper)? {
            if !budget.charge() {
                summary.scan_capped = true;
                return Ok(());
            }
            if list_tag != TAG_HISTORY_LIST {
                continue;
            }
            let _d3 = ctx.enter_nested("skp meta save history list")?;
            while let Some((entry_tag, mut entry)) = next_tlv(&mut list)? {
                if !budget.charge() {
                    summary.scan_capped = true;
                    return Ok(());
                }
                if entry_tag != TAG_HISTORY_ENTRY {
                    continue;
                }
                let _d4 = ctx.enter_nested("skp meta save history entry")?;
                let mut client = String::new();
                let mut timestamp: Option<u32> = None;
                let mut token: Option<[u8; 8]> = None;
                while let Some((field_tag, field_payload)) = next_tlv(&mut entry)? {
                    if !budget.charge() {
                        summary.scan_capped = true;
                        return Ok(());
                    }
                    let bytes = field_payload.window();
                    match field_tag {
                        TAG_HISTORY_CLIENT => {
                            if let Some(text) =
                                read_utf8_admitted(ctx, bytes, "skp save history client")
                            {
                                client = text;
                            }
                        }
                        TAG_HISTORY_TIMESTAMP => timestamp = read_u32_exact(bytes),
                        TAG_HISTORY_TOKEN => token = bytes.try_into().ok(),
                        _ => {}
                    }
                }
                if ctx
                    .admit_optional(
                        u64_from_index(size_of::<SaveHistoryEntry>()),
                        1,
                        "skp save history entry",
                    )
                    .is_err()
                {
                    summary.scan_capped = true;
                    return Ok(());
                }
                if !client.is_empty() {
                    summary.last_saved_by = Some(client.clone());
                }
                if let Some(ts) = timestamp {
                    summary.last_saved_timestamp = Some(ts);
                }
                summary.save_history.push(SaveHistoryEntry {
                    client,
                    timestamp,
                    token,
                });
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Deferred reference resolution records
// ---------------------------------------------------------------------------

struct PendingEdge {
    def: DefIdx,
    entity_id: u64,
    start_vid: Option<u64>,
    end_vid: Option<u64>,
    curve_id: Option<u64>,
    mat_id: Option<u64>,
    layer_id: Option<u64>,
    flags: DrawFlags,
    attr_dicts: Span,
}

struct PendingEdgeUse {
    edge_id: u64,
    reversed: bool,
}

struct PendingFace {
    def: DefIdx,
    entity_id: u64,
    plane: [f64; 4],
    loops: Vec<Vec<PendingEdgeUse>>,
    front_mat_id: Option<u64>,
    back_mat_id: Option<u64>,
    uv_mappings: [Option<UvMapping>; 2],
    layer_id: Option<u64>,
    flags: DrawFlags,
    attr_dicts: Span,
}

struct PendingCurve {
    def: DefIdx,
    entity_id: u64,
    kind: CurveKind,
    first_edge_id: Option<u64>,
    last_edge_id: Option<u64>,
    edge_count: u32,
    arc: Option<ArcParams>,
    attr_dicts: Span,
}

struct PendingInstance {
    owner: DefIdx,
    entity_id: u64,
    kind: InstanceKind,
    def_id: u64,
    transform: SkpTransform,
    name: Option<String>,
    guid: Option<[u8; 16]>,
    mat_id: Option<u64>,
    layer_id: Option<u64>,
    flags: DrawFlags,
    attr_dicts: Span,
}

struct PendingLayerRefs {
    layer: LayerIdx,
    line_style_id: Option<u64>,
    material_idx: Option<MaterialIdx>,
}

struct PendingSceneRefs {
    scene: SceneIdx,
    style_id: Option<u64>,
}

struct PendingTextRefs {
    def: DefIdx,
    idx: usize,
    font_id: Option<u64>,
    mat_id: Option<u64>,
    layer_id: Option<u64>,
}

struct PendingDimRefs {
    def: DefIdx,
    idx: usize,
    font_id: Option<u64>,
    mat_id: Option<u64>,
    layer_id: Option<u64>,
}

struct PendingGuideRefs {
    def: DefIdx,
    is_line: bool,
    idx: usize,
    layer_id: Option<u64>,
}

struct PendingSectionRefs {
    def: DefIdx,
    idx: usize,
    layer_id: Option<u64>,
}

struct VffBuilder {
    model: SkpModel,
    pending_edges: Vec<PendingEdge>,
    pending_faces: Vec<PendingFace>,
    pending_curves: Vec<PendingCurve>,
    pending_instances: Vec<PendingInstance>,
    pending_layers: Vec<PendingLayerRefs>,
    pending_layer_folders: Vec<(LayerFolderIdx, Vec<u64>)>,
    pending_scenes: Vec<PendingSceneRefs>,
    pending_texts: Vec<PendingTextRefs>,
    pending_dims: Vec<PendingDimRefs>,
    pending_guides: Vec<PendingGuideRefs>,
    pending_sections: Vec<PendingSectionRefs>,
    pending_active_layer: Option<u64>,
    pending_active_scene: Option<u64>,
    pending_selected_style: Option<u64>,
    working_style_name: Option<String>,
    pending_active_sections: Vec<(DefIdx, u64)>,
    pending_text_style_font: Option<u64>,
    pending_dim_style_font: Option<u64>,
    /// Per-definition local vertex maps for fast O(1) edge vertex resolution.
    def_vertices: Vec<HashMap<u64, VertexIdx>>,
    node_budget: WorkBudget,
    unknown_budget: WorkBudget,
    node_capped: bool,
    unknown_capped: bool,
    unmapped_tags: BTreeMap<(&'static str, u16), u64>,
    unmapped_ro_count: u64,
    unmapped_ro_tags: BTreeSet<u16>,
    polyline3d_skipped: u64,
}

struct DrawingHeader {
    entity_id: u64,
    mat_id: Option<u64>,
    layer_id: Option<u64>,
    flags: DrawFlags,
    attr_dicts: Span,
}

type ParsedAttrDict = (String, Vec<(String, AttrValue)>);

impl VffBuilder {
    fn new(model: SkpModel) -> Self {
        Self {
            model,
            pending_edges: Vec::new(),
            pending_faces: Vec::new(),
            pending_curves: Vec::new(),
            pending_instances: Vec::new(),
            pending_layers: Vec::new(),
            pending_layer_folders: Vec::new(),
            pending_scenes: Vec::new(),
            pending_texts: Vec::new(),
            pending_dims: Vec::new(),
            pending_guides: Vec::new(),
            pending_sections: Vec::new(),
            pending_active_layer: None,
            pending_active_scene: None,
            pending_selected_style: None,
            working_style_name: None,
            pending_active_sections: Vec::new(),
            pending_text_style_font: None,
            pending_dim_style_font: None,
            def_vertices: vec![HashMap::new()],
            node_budget: WorkBudget::new(MAX_MODEL_TLV_NODES),
            unknown_budget: WorkBudget::new(MAX_UNKNOWN_TLV_RECORDS),
            node_capped: false,
            unknown_capped: false,
            unmapped_tags: BTreeMap::new(),
            unmapped_ro_count: 0,
            unmapped_ro_tags: BTreeSet::new(),
            polyline3d_skipped: 0,
        }
    }

    fn next_tlv<'a>(&mut self, cursor: &mut View<'a>, context: &str) -> Option<(u16, View<'a>)> {
        if !self.node_budget.charge() {
            if !self.node_capped {
                self.node_capped = true;
                self.model.push_diagnostic(
                    DiagnosticKind::ScanCapped,
                    format!("{context}: model TLV node cap reached"),
                    None,
                );
            }
            cursor.seek_to_end();
            return None;
        }
        next_tlv_soft(cursor, &mut self.model, context)
    }

    fn note_unmapped(&mut self, scope: &'static str, tag: u16) -> bool {
        if !self.unknown_budget.charge() {
            if !self.unknown_capped {
                self.unknown_capped = true;
                self.model.push_diagnostic(
                    DiagnosticKind::ScanCapped,
                    format!("{scope}: unknown/unmapped TLV record cap reached"),
                    None,
                );
            }
            return false;
        }
        let key = (scope, tag);
        if self.unmapped_tags.len() < MAX_UNMAPPED_TAG_KINDS
            || self.unmapped_tags.contains_key(&key)
        {
            *self.unmapped_tags.entry(key).or_insert(0) += 1;
        }
        true
    }

    fn note_unmapped_ro(&mut self, tag: u16) -> bool {
        if !self.unknown_budget.charge() {
            if !self.unknown_capped {
                self.unknown_capped = true;
                self.model.push_diagnostic(
                    DiagnosticKind::ScanCapped,
                    "rendering-option: unknown TLV record cap reached",
                    None,
                );
            }
            return false;
        }
        if let Some(next) = self.unmapped_ro_count.checked_add(1) {
            self.unmapped_ro_count = next;
        }
        if self.unmapped_ro_tags.len() < MAX_UNMAPPED_TAG_KINDS {
            self.unmapped_ro_tags.insert(tag);
        }
        true
    }

    fn root_behaviour_has_nonzero(&mut self, mut payload: View<'_>) -> bool {
        while let Some((tag, mut inner)) = self.next_tlv(&mut payload, "root behaviour") {
            if tag != TAG_DEF_BEHAVIOUR {
                continue;
            }
            while let Some((_ft, fval)) = self.next_tlv(&mut inner, "root behaviour field") {
                if !is_all_zero(fval.window()) {
                    return true;
                }
            }
        }
        false
    }

    fn enter_tlv_depth(&mut self, depth: usize, op: &str) -> bool {
        if depth > MAX_VFF_TLV_DEPTH {
            self.model
                .push_diagnostic(DiagnosticKind::NestingExceeded, op.to_owned(), None);
            return false;
        }
        true
    }

    fn parse_model_dat(
        &mut self,
        ctx: &DecodeContext<'_>,
        view: View<'_>,
        budget: &WorkBudget,
    ) -> Result<VffModelSummary, CodecError> {
        let mut cursor = view;
        let Some((root_tag, mut root_body)) = next_tlv(&mut cursor)? else {
            return Err(CodecError::malformed("model.dat is empty"));
        };
        if root_tag != TAG_MODEL_ROOT {
            return Err(CodecError::malformed(format_args!(
                "model.dat root tag 0x{root_tag:04x} is not 0x{TAG_MODEL_ROOT:04x}"
            )));
        }
        if !cursor.is_empty() {
            self.model.push_diagnostic(
                DiagnosticKind::MalformedRecord,
                format!(
                    "model.dat has {} trailing byte(s) after root 0x{TAG_MODEL_ROOT:04x}",
                    cursor.remaining()
                ),
                None,
            );
        }
        let _root_depth = ctx.enter_nested("skp model.dat root")?;
        let mut section_count = 0usize;
        let mut scan_capped = false;

        while let Some((tag, payload)) = self.next_tlv(&mut root_body, "model.dat") {
            if !budget.charge() {
                scan_capped = true;
                self.model.push_diagnostic(
                    DiagnosticKind::ScanCapped,
                    "model.dat top-level section cap reached",
                    None,
                );
                break;
            }
            let Some(next) = section_count.checked_add(1) else {
                scan_capped = true;
                break;
            };
            section_count = next;
            match tag {
                TAG_ENTITIES => self.parse_entities_section(ctx, payload, 1)?,
                TAG_MATERIALS => self.parse_materials_section(ctx, payload, 1)?,
                TAG_LAYERS => self.parse_layers_section(ctx, payload, 1)?,
                TAG_DEFINITIONS => self.parse_definitions_section(ctx, payload, 1)?,
                TAG_CAMERA_MODEL => {
                    self.model.camera = self.parse_camera_wrapper(ctx, payload, 1)?;
                }
                TAG_RENDERING => {
                    self.model.rendering_options = self.parse_rendering_wrapper(ctx, payload, 1)?;
                }
                TAG_AXES => self.model.axes = self.parse_axes_wrapper(ctx, payload, 1)?,
                TAG_FONTS => self.parse_fonts_section(ctx, payload, 1)?,
                TAG_TEXT_STYLE => self.parse_text_style_wrapper(ctx, payload, 1)?,
                TAG_DIM_STYLE => self.parse_dim_style_wrapper(ctx, payload, 1)?,
                TAG_OPTIONS_MODEL => self.parse_options_section(ctx, payload, 1)?,
                TAG_SHADOWS => self.model.shadows = self.parse_shadows_wrapper(ctx, payload, 1)?,
                TAG_STYLES => self.parse_styles_section(ctx, payload, 1)?,
                TAG_PAGES_MODEL => self.parse_pages_section(ctx, payload, 1)?,
                TAG_LINE_STYLES => self.parse_line_styles_section(ctx, payload, 1)?,
                TAG_MODEL_PROPS => {
                    self.model.model_attr_dicts = self.parse_attr_list(ctx, payload, 1, None)?;
                }
                TAG_CLASSIFICATIONS => self.parse_classifications_section(ctx, payload, 1)?,
                0x0063 | 0x01F5 | 0x020A | 0x020F => {}
                0x0201 => {
                    if !payload.is_empty() && !self.note_unmapped("root", tag) {
                        break;
                    }
                }
                0x0203 => {
                    if payload.window().len() > 22 && !self.note_unmapped("root", tag) {
                        break;
                    }
                }
                0x020E => {
                    if self.root_behaviour_has_nonzero(payload) && !self.note_unmapped("root", tag)
                    {
                        break;
                    }
                }
                0x0210 | 0x0211 | 0x0213 => {
                    if payload.window().len() > 12 && !self.note_unmapped("root", tag) {
                        break;
                    }
                }
                0x0214 => {
                    if !is_all_zero(payload.window()) && !self.note_unmapped("root", tag) {
                        break;
                    }
                }
                0x0215 | 0x0218 => {
                    if payload.window().len() > 6 && !self.note_unmapped("root", tag) {
                        break;
                    }
                }
                other => {
                    if !self.note_unmapped("root", other) {
                        break;
                    }
                }
            }
        }
        Ok(VffModelSummary {
            section_count,
            scan_capped: scan_capped || self.node_capped || self.unknown_capped,
        })
    }

    fn parse_entity_base(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
        mut uv_out: Option<&mut [Option<UvMapping>; 2]>,
    ) -> Result<(u64, Span), CodecError> {
        if !self.enter_tlv_depth(depth, "entity base") {
            return Ok((0, Span::EMPTY));
        }
        let _d = ctx.enter_nested("skp entity base")?;
        let mut eid = 0_u64;
        let mut attrs = Span::EMPTY;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "entity base") {
            match tag {
                TAG_ENTITY_ID => {
                    if let Some(id) = read_var_le_u64(val.window()) {
                        eid = id;
                    }
                }
                TAG_ENTITY_ATTRS => {
                    attrs = self.parse_attr_list(ctx, val, depth + 1, uv_out.as_deref_mut())?;
                }
                _ => {}
            }
        }
        Ok((eid, attrs))
    }

    fn parse_drawing_header(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
        mut uv_out: Option<&mut [Option<UvMapping>; 2]>,
    ) -> Result<DrawingHeader, CodecError> {
        if !self.enter_tlv_depth(depth, "drawing header") {
            return Ok(DrawingHeader {
                entity_id: 0,
                mat_id: None,
                layer_id: None,
                flags: DrawFlags::default(),
                attr_dicts: Span::EMPTY,
            });
        }
        let _d = ctx.enter_nested("skp drawing header")?;
        let mut hdr = DrawingHeader {
            entity_id: 0,
            mat_id: None,
            layer_id: None,
            flags: DrawFlags::default(),
            attr_dicts: Span::EMPTY,
        };
        while let Some((tag, val)) = self.next_tlv(&mut payload, "drawing") {
            match tag {
                TAG_ENTITY_BASE => {
                    let (id, attrs) =
                        self.parse_entity_base(ctx, val, depth + 1, uv_out.as_deref_mut())?;
                    hdr.entity_id = id;
                    hdr.attr_dicts = attrs;
                }
                TAG_FRONT_MATERIAL => hdr.mat_id = read_var_le_u64(val.window()),
                TAG_LAYER_REF => hdr.layer_id = read_var_le_u64(val.window()),
                TAG_FLAGS => {
                    if let Some(&b) = val.window().first() {
                        hdr.flags = draw_flags_from_u8(b);
                    }
                }
                _ => {}
            }
        }
        Ok(hdr)
    }

    fn parse_attr_list(
        &mut self,
        ctx: &DecodeContext<'_>,
        payload: View<'_>,
        depth: usize,
        uv_out: Option<&mut [Option<UvMapping>; 2]>,
    ) -> Result<Span, CodecError> {
        let mut dicts = Vec::new();
        self.collect_attr_dicts(ctx, payload, depth, &mut dicts, uv_out)?;
        Ok(self.model.push_attr_dicts(dicts))
    }

    fn collect_attr_dicts(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
        out: &mut Vec<ParsedAttrDict>,
        mut uv_out: Option<&mut [Option<UvMapping>; 2]>,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "nested attr list") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp nested attr list")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "attr list") {
            if tag == TAG_ATTR_LIST {
                self.collect_attr_dicts(ctx, val, depth + 1, out, uv_out.as_deref_mut())?;
                continue;
            }
            if tag != TAG_ATTR_SET {
                continue;
            }
            while let Some((st, sval)) = self.next_tlv(&mut val, "attr set") {
                if st == TAG_ATTR_DICT {
                    if let Some(dict) = self.parse_attr_dict(ctx, sval, depth + 2)? {
                        out.push(dict);
                    }
                } else if st == TAG_FACE_UV {
                    if let Some(target) = uv_out.as_deref_mut() {
                        self.parse_face_uv_record(ctx, sval, depth + 2, target)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn parse_face_uv_record(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
        out: &mut [Option<UvMapping>; 2],
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "face uv") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp face uv")?;
        while let Some((side_tag, mut side_val)) = self.next_tlv(&mut payload, "face uv") {
            let side_idx = match side_tag {
                TAG_FACE_UV_FRONT => 0,
                TAG_FACE_UV_BACK => 1,
                _ => continue,
            };
            while let Some((wrap_tag, mut wrap_val)) = self.next_tlv(&mut side_val, "face uv side")
            {
                if wrap_tag != TAG_FACE_UV_SIDE {
                    continue;
                }
                let mut flags = 0_u32;
                let mut matrix = None;
                let mut plane_vec = None;
                let mut samples = Vec::new();
                while let Some((ft, fval)) = self.next_tlv(&mut wrap_val, "face uv field") {
                    match ft {
                        TAG_FACE_UV_FLAGS => {
                            if let Some(parsed) = read_u32_exact(fval.window()) {
                                flags = parsed;
                            }
                        }
                        TAG_FACE_UV_MATRIX => {
                            if let Some(m) = read_f64_array::<9>(fval.window()) {
                                matrix = Some([
                                    m[0], m[1], m[2], 0.0, m[3], m[4], m[5], 0.0, m[6], m[7], m[8],
                                    0.0, 0.0, 0.0, 0.0, 1.0,
                                ]);
                            }
                        }
                        TAG_FACE_UV_PROJ => {
                            plane_vec = read_f64_array::<3>(fval.window());
                        }
                        TAG_FACE_UV_PINS => {
                            let mut pins = fval;
                            while let Some((pt, mut pval)) = self.next_tlv(&mut pins, "face uv pin")
                            {
                                if pt != TAG_FACE_UV_PIN {
                                    continue;
                                }
                                let mut uv = None;
                                let mut xy = None;
                                while let Some((ct, cval)) =
                                    self.next_tlv(&mut pval, "face uv pin coord")
                                {
                                    match ct {
                                        TAG_FACE_UV_PIN_UV => {
                                            uv = read_f64_array::<2>(cval.window());
                                        }
                                        TAG_FACE_UV_PIN_PT => {
                                            xy = read_f64_array::<2>(cval.window());
                                        }
                                        _ => {}
                                    }
                                }
                                if let (Some([sx, sy]), Some([px, py])) = (uv, xy) {
                                    samples.push(([px, py, 0.0], [sx, sy, 1.0]));
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if (flags & 1) != 0 || plane_vec.is_some() || !samples.is_empty() {
                    let cost = u64_from_index(samples.len())
                        .checked_mul(u64_from_index(size_of::<([f64; 3], [f64; 3])>()))
                        .and_then(|bytes| {
                            u64_from_index(size_of::<UvMapping>()).checked_add(bytes)
                        });
                    let Some(cost) = cost else {
                        self.model.push_diagnostic(
                            DiagnosticKind::ResourceSkipped,
                            "face UV mapping byte size overflows",
                            None,
                        );
                        continue;
                    };
                    if ctx.admit_optional(cost, 1, "skp face uv mapping").is_ok() {
                        out[side_idx] = Some(UvMapping {
                            samples,
                            matrix,
                            plane_vec,
                            source_tag: Some(side_tag),
                        });
                    } else {
                        self.model.push_diagnostic(
                            DiagnosticKind::ResourceSkipped,
                            "face UV mapping exceeds decode budget",
                            None,
                        );
                    }
                }
            }
        }
        Ok(())
    }

    fn parse_classifications_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "classifications") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp classifications")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "classifications") {
            if tag != TAG_CLASSIF_SCHEMA {
                continue;
            }
            let mut name = String::new();
            let mut dir_path = None;
            let mut member_path = None;
            while let Some((ft, fval)) = self.next_tlv(&mut val, "classification schema") {
                let bytes = fval.window();
                match ft {
                    TAG_CLASSIF_NAME => {
                        if let Some(s) = read_utf8_charged(
                            ctx,
                            bytes,
                            &mut self.model,
                            "skp classification schema name",
                        ) {
                            name = s;
                        }
                    }
                    TAG_CLASSIF_DIR => {
                        dir_path = read_utf8_charged(
                            ctx,
                            bytes,
                            &mut self.model,
                            "skp classification schema dir path",
                        )
                        .filter(|s| !s.is_empty());
                    }
                    TAG_CLASSIF_MEMBER => {
                        member_path = read_utf8_charged(
                            ctx,
                            bytes,
                            &mut self.model,
                            "skp classification schema member path",
                        )
                        .filter(|s| !s.is_empty());
                    }
                    _ => {}
                }
            }
            if !name.is_empty()
                && ctx
                    .admit_optional(
                        u64_from_index(size_of::<ClassificationSchema>()),
                        1,
                        "skp classification schema",
                    )
                    .is_ok()
            {
                self.model
                    .classification_schemas
                    .push(ClassificationSchema {
                        name,
                        dir_path,
                        member_path,
                    });
            }
        }
        Ok(())
    }

    fn parse_attr_dict(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<Option<ParsedAttrDict>, CodecError> {
        if !self.enter_tlv_depth(depth, "attr dict") {
            return Ok(None);
        }
        let _d = ctx.enter_nested("skp attr dict")?;
        let mut name: Option<String> = None;
        let mut entries = Vec::new();
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "attr dict") {
            match tag {
                TAG_ATTR_NAME => {
                    name =
                        read_utf8_charged(ctx, val.window(), &mut self.model, "skp attr dict name");
                }
                TAG_ATTR_ENTRIES => {
                    let mut pending_key: Option<String> = None;
                    while let Some((et, eval)) = self.next_tlv(&mut val, "attr entries") {
                        match et {
                            TAG_ATTR_KEY => {
                                pending_key = read_utf8_charged(
                                    ctx,
                                    eval.window(),
                                    &mut self.model,
                                    "skp attr key",
                                );
                            }
                            TAG_ATTR_VALUE => {
                                if let Some(key) = pending_key.take() {
                                    let v = self.parse_attr_value(ctx, eval, depth + 2, 0)?;
                                    if ctx
                                        .admit_optional(
                                            u64_from_index(size_of::<AttrEntry>()),
                                            1,
                                            "skp attr entry",
                                        )
                                        .is_err()
                                    {
                                        self.model.push_diagnostic(
                                            DiagnosticKind::ResourceSkipped,
                                            "attribute entry exceeds decode budget",
                                            None,
                                        );
                                        break;
                                    }
                                    entries.push((key, v));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        let Some(n) = name else {
            return Ok(None);
        };
        if ctx
            .admit_optional(u64_from_index(size_of::<AttrDict>()), 1, "skp attr dict")
            .is_err()
        {
            self.model.push_diagnostic(
                DiagnosticKind::ResourceSkipped,
                "attribute dictionary exceeds decode budget",
                None,
            );
            return Ok(None);
        }
        Ok(Some((n, entries)))
    }

    fn parse_attr_value(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
        arr_depth: usize,
    ) -> Result<AttrValue, CodecError> {
        if payload.is_empty() {
            return Ok(AttrValue::Nil);
        }
        if arr_depth > MAX_ATTR_ARRAY_DEPTH {
            self.model.push_diagnostic(
                DiagnosticKind::NestingExceeded,
                "attribute array nesting limit exceeded",
                None,
            );
            return Ok(AttrValue::Nil);
        }
        if !self.enter_tlv_depth(depth, "attr value") {
            return Ok(AttrValue::Nil);
        }
        let _d = ctx.enter_nested("skp attr value")?;
        let Some((tag, mut val)) = self.next_tlv(&mut payload, "attr value") else {
            return Ok(AttrValue::Nil);
        };
        let bytes = val.window();
        Ok(match tag {
            TAG_ATTR_VAL_INT => read_i32_exact(bytes).map_or(AttrValue::Nil, AttrValue::Int32),
            TAG_ATTR_VAL_DOUBLE => {
                read_f64_array::<1>(bytes).map_or(AttrValue::Nil, |v| AttrValue::Float64(v[0]))
            }
            TAG_ATTR_VAL_LENGTH => {
                read_f64_array::<1>(bytes).map_or(AttrValue::Nil, |v| AttrValue::Length(v[0]))
            }
            TAG_ATTR_VAL_BOOL => bytes
                .first()
                .map_or(AttrValue::Nil, |&b| AttrValue::Bool(b != 0)),
            TAG_ATTR_VAL_TIME => read_u32_exact(bytes).map_or(AttrValue::Nil, AttrValue::Time),
            TAG_ATTR_VAL_STRING => {
                read_utf8_charged(ctx, bytes, &mut self.model, "skp attr string")
                    .map_or(AttrValue::Nil, AttrValue::String)
            }
            TAG_ATTR_VAL_POINT3D => {
                read_f64_array::<3>(bytes).map_or(AttrValue::Nil, AttrValue::Point3d)
            }
            TAG_ATTR_VAL_VECTOR3D => {
                read_f64_array::<3>(bytes).map_or(AttrValue::Nil, AttrValue::Vector3d)
            }
            TAG_ATTR_VAL_ARRAY => {
                let mut items = Vec::new();
                while let Some((it, ival)) = self.next_tlv(&mut val, "attr array") {
                    if it == TAG_ATTR_VALUE {
                        let item = self.parse_attr_value(ctx, ival, depth + 1, arr_depth + 1)?;
                        if ctx
                            .admit_optional(
                                u64_from_index(size_of::<AttrValue>()),
                                1,
                                "skp attr array item",
                            )
                            .is_err()
                        {
                            self.model.push_diagnostic(
                                DiagnosticKind::ResourceSkipped,
                                "attribute array item exceeds decode budget",
                                None,
                            );
                            break;
                        }
                        items.push(item);
                    }
                }
                AttrValue::Array(self.model.push_attr_array(items))
            }
            _ => AttrValue::Nil,
        })
    }

    fn parse_entities_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "root entities section") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp root entities")?;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "entities") {
            if tag == TAG_DEF_CONTAINER {
                self.parse_def_container(ctx, DefIdx::ROOT, val, depth + 1)?;
            }
        }
        Ok(())
    }

    fn parse_definitions_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "definitions section") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp definitions section")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "definitions") {
            if tag != TAG_DEF_SECTION {
                continue;
            }
            while let Some((lt, mut list)) = self.next_tlv(&mut val, "definition section") {
                if lt != TAG_DEF_LIST {
                    continue;
                }
                while let Some((dt, dval)) = self.next_tlv(&mut list, "definition list") {
                    if dt == TAG_DEFINITION {
                        self.parse_definition(ctx, dval, depth + 3)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn parse_definition(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "definition") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp definition")?;
        SkpModel::charge_batch(
            ctx,
            u64_from_index(size_of::<Definition>()),
            1,
            "skp definition",
        )?;
        let Some(def_idx) = DefIdx::from_usize(self.model.definitions.len()) else {
            self.model.push_diagnostic(
                DiagnosticKind::ResourceSkipped,
                "definition table exceeded u32 index limit",
                None,
            );
            return Ok(());
        };
        self.model
            .definitions
            .push(Definition::new(0, DefinitionKind::Component, ""));
        self.def_vertices.push(HashMap::new());

        let mut pending_container: Option<View<'_>> = None;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "definition") {
            let bytes = val.window();
            match tag {
                TAG_DEF_GUID => self.model.definitions[def_idx.index()].guid = read_guid_16(bytes),
                TAG_DEF_NAME => {
                    if let Some(s) = read_utf8_charged(ctx, bytes, &mut self.model, "skp def name")
                    {
                        self.model.definitions[def_idx.index()].name = s;
                    }
                }
                TAG_DEF_DESCRIPTION => {
                    if let Some(s) = read_utf8_charged(ctx, bytes, &mut self.model, "skp def desc")
                    {
                        self.model.definitions[def_idx.index()].description = s;
                    }
                }
                TAG_DEF_PATH => {
                    self.model.definitions[def_idx.index()].path =
                        read_utf8_charged(ctx, bytes, &mut self.model, "skp def path")
                            .filter(|s| !s.is_empty());
                }
                TAG_DEF_LOAD_TIME => {
                    self.model.definitions[def_idx.index()].load_time = read_u32_exact(bytes);
                }
                TAG_DEF_INTERNAL => {
                    self.model.definitions[def_idx.index()].internal =
                        bytes.first().is_some_and(|&b| b != 0);
                }
                TAG_DEF_KIND => {
                    if let Some(kind) = read_u32_exact(bytes) {
                        self.model.definitions[def_idx.index()].kind = match kind {
                            1 => DefinitionKind::Group,
                            2 => DefinitionKind::Image,
                            _ => DefinitionKind::Component,
                        };
                    }
                }
                TAG_DEF_BEHAVIOUR => {
                    self.model.definitions[def_idx.index()].behaviour =
                        self.parse_behaviour(ctx, val, depth + 1)?;
                }
                TAG_DEF_THUMBNAIL => {
                    self.model.definitions[def_idx.index()].thumbnail_path =
                        self.parse_def_thumbnail_path(ctx, val, depth + 1)?;
                }
                TAG_DEF_CONTAINER => pending_container = Some(val),
                0x1588 => {
                    if !self.note_unmapped("def", tag) {
                        break;
                    }
                }
                other => {
                    if !self.note_unmapped("def", other) {
                        break;
                    }
                }
            }
        }
        if let Some(container) = pending_container {
            self.parse_def_container(ctx, def_idx, container, depth + 1)?;
        }
        let eid = self.model.definitions[def_idx.index()].entity_id;
        self.model.index_entity(eid, EntityRef::Definition(def_idx));
        Ok(())
    }

    fn parse_behaviour(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<DefBehaviour, CodecError> {
        if !self.enter_tlv_depth(depth, "definition behaviour") {
            return Ok(DefBehaviour::default());
        }
        let _d = ctx.enter_nested("skp definition behaviour")?;
        let mut out = DefBehaviour::default();
        while let Some((tag, val)) = self.next_tlv(&mut payload, "behaviour") {
            let bytes = val.window();
            match tag {
                TAG_BEHAVIOUR_SNAP_TO => out.snap_to = read_u32_exact(bytes).unwrap_or(0),
                TAG_BEHAVIOUR_NO_SCALE => out.no_scale_mask = read_u32_exact(bytes).unwrap_or(0),
                TAG_BEHAVIOUR_CUTS_OPENING => {
                    out.set_cuts_opening(bytes.first().is_some_and(|&b| b != 0));
                }
                TAG_BEHAVIOUR_IS_2D => out.set_is_2d(bytes.first().is_some_and(|&b| b != 0)),
                TAG_BEHAVIOUR_ALWAYS_FACE_CAM => {
                    out.set_always_face_camera(bytes.first().is_some_and(|&b| b != 0));
                }
                TAG_BEHAVIOUR_SHADOWS_FACE_SUN => {
                    out.set_shadows_face_sun(bytes.first().is_some_and(|&b| b != 0));
                }
                _ => {}
            }
        }
        Ok(out)
    }

    fn parse_def_thumbnail_path(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<Option<String>, CodecError> {
        if !self.enter_tlv_depth(depth, "def thumbnail") {
            return Ok(None);
        }
        let _d = ctx.enter_nested("skp def thumbnail")?;
        while let Some((tag, mut wrap)) = self.next_tlv(&mut payload, "def thumbnail") {
            if tag != TAG_THUMB_WRAP_A {
                continue;
            }
            while let Some((wt, mut path_wrap)) = self.next_tlv(&mut wrap, "def thumbnail wrap") {
                if wt != TAG_THUMB_WRAP_PATH {
                    continue;
                }
                while let Some((rt, mut rec)) = self.next_tlv(&mut path_wrap, "def thumbnail ref") {
                    if rt != TAG_THUMBNAIL_RECORD {
                        continue;
                    }
                    while let Some((pt, pval)) = self.next_tlv(&mut rec, "def thumbnail path") {
                        if pt == TAG_THUMBNAIL_PATH {
                            return Ok(read_utf8_charged(
                                ctx,
                                pval.window(),
                                &mut self.model,
                                "skp def thumbnail path",
                            )
                            .filter(|s| !s.is_empty()));
                        }
                    }
                }
            }
        }
        Ok(None)
    }

    fn parse_def_container(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "definition container") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp definition container")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "def container") {
            match tag {
                TAG_DRAWING => {
                    let hdr = self.parse_drawing_header(ctx, val, depth + 1, None)?;
                    let def = &mut self.model.definitions[def_idx.index()];
                    if def_idx != DefIdx::ROOT && hdr.entity_id != 0 {
                        def.entity_id = hdr.entity_id;
                        def.persistent_id = NonZeroU64::new(hdr.entity_id);
                    }
                    def.attr_dicts = hdr.attr_dicts;
                }
                TAG_BOUNDS => {
                    if let Some(arr) = read_f64_array::<6>(val.window()) {
                        self.model.definitions[def_idx.index()].bounds =
                            Some([[arr[0], arr[1], arr[2]], [arr[3], arr[4], arr[5]]]);
                    }
                }
                TAG_ACTIVE_SECTION => {
                    if let Some(sec_id) = read_var_le_u64(val.window()) {
                        self.pending_active_sections.push((def_idx, sec_id));
                    }
                }
                TAG_VERTICES => {
                    while let Some((vt, vval)) = self.next_tlv(&mut val, "vertices") {
                        if vt == TAG_VERTEX {
                            self.parse_vertex(ctx, def_idx, vval, depth + 2)?;
                        }
                    }
                }
                TAG_EDGES => {
                    while let Some((et, eval)) = self.next_tlv(&mut val, "edges") {
                        if et == TAG_EDGE {
                            self.parse_edge(ctx, def_idx, eval, depth + 2)?;
                        }
                    }
                }
                TAG_FACES => {
                    while let Some((ft, fval)) = self.next_tlv(&mut val, "faces") {
                        if ft == TAG_FACE {
                            self.parse_face(ctx, def_idx, fval, depth + 2)?;
                        }
                    }
                }
                TAG_CURVES => {
                    while let Some((ct, cval)) = self.next_tlv(&mut val, "curves") {
                        if ct == TAG_CURVE {
                            self.parse_curve(ctx, def_idx, cval, CurveKind::Plain, depth + 2)?;
                        }
                    }
                }
                TAG_ARC_CURVES => {
                    while let Some((ct, cval)) = self.next_tlv(&mut val, "arc curves") {
                        if ct == TAG_ARC_CURVE {
                            self.parse_arc_curve(ctx, def_idx, cval, depth + 2)?;
                        }
                    }
                }
                TAG_COMPONENTS => {
                    while let Some((it, ival)) = self.next_tlv(&mut val, "components") {
                        if it == TAG_INSTANCE {
                            self.parse_instance(
                                ctx,
                                def_idx,
                                InstanceKind::Component,
                                ival,
                                depth + 2,
                            )?;
                        }
                    }
                }
                TAG_GROUPS => {
                    while let Some((gt, mut gval)) = self.next_tlv(&mut val, "groups") {
                        if gt == TAG_GROUP {
                            while let Some((it, ival)) = self.next_tlv(&mut gval, "group") {
                                if it == TAG_INSTANCE {
                                    self.parse_instance(
                                        ctx,
                                        def_idx,
                                        InstanceKind::Group,
                                        ival,
                                        depth + 3,
                                    )?;
                                }
                            }
                        }
                    }
                }
                TAG_IMAGES => {
                    while let Some((imt, mut imval)) = self.next_tlv(&mut val, "images") {
                        if imt == TAG_IMAGE {
                            while let Some((it, ival)) = self.next_tlv(&mut imval, "image") {
                                if it == TAG_INSTANCE {
                                    self.parse_instance(
                                        ctx,
                                        def_idx,
                                        InstanceKind::Image,
                                        ival,
                                        depth + 3,
                                    )?;
                                }
                            }
                        }
                    }
                }
                TAG_GUIDE_LINES => {
                    while let Some((gt, gval)) = self.next_tlv(&mut val, "guide lines") {
                        if gt == TAG_GUIDE_LINE {
                            self.parse_guide_line(ctx, def_idx, gval, depth + 2)?;
                        }
                    }
                }
                TAG_GUIDE_POINTS => {
                    while let Some((gt, gval)) = self.next_tlv(&mut val, "guide points") {
                        if gt == TAG_GUIDE_POINT {
                            self.parse_guide_point(ctx, def_idx, gval, depth + 2)?;
                        }
                    }
                }
                TAG_SECTION_PLANES => {
                    while let Some((st, sval)) = self.next_tlv(&mut val, "section planes") {
                        if st == TAG_SECTION_PLANE {
                            self.parse_section_plane(ctx, def_idx, sval, depth + 2)?;
                        }
                    }
                }
                TAG_TEXTS => {
                    while let Some((tt, tval)) = self.next_tlv(&mut val, "texts") {
                        if tt == TAG_TEXT {
                            self.parse_text(ctx, def_idx, tval, depth + 2)?;
                        }
                    }
                }
                TAG_DIMENSIONS => {
                    while let Some((dt, dval)) = self.next_tlv(&mut val, "dimensions") {
                        if dt == TAG_DIMENSION {
                            self.parse_dimension(ctx, def_idx, dval, depth + 2)?;
                        }
                    }
                }
                TAG_DIM_RADIALS => {
                    while let Some((dt, dval)) = self.next_tlv(&mut val, "radial dimensions") {
                        if dt == TAG_DIM_RADIAL {
                            self.parse_radial_dimension(ctx, def_idx, dval, depth + 2)?;
                        }
                    }
                }
                0x138E | 0x139E => {}
                0x139B => {
                    if val.window().len() > 12 && !self.note_unmapped("defc", tag) {
                        break;
                    }
                }
                0x139F => {
                    if !is_all_zero(val.window()) && !self.note_unmapped("defc", tag) {
                        break;
                    }
                }
                0x1395 => {
                    let mut count = 0_u64;
                    let mut poly_list = val;
                    while let Some((pt, _)) = self.next_tlv(&mut poly_list, "polylines") {
                        if pt == 0x4844 {
                            count = count.checked_add(1).ok_or_else(|| {
                                CodecError::malformed("skp polyline count overflow")
                            })?;
                        }
                    }
                    self.polyline3d_skipped = self
                        .polyline3d_skipped
                        .checked_add(count.max(1))
                        .ok_or_else(|| CodecError::malformed("skp polyline total overflow"))?;
                }
                0x139D | 0x13A4 => {
                    if !self.note_unmapped("defc", tag) {
                        break;
                    }
                }
                other => {
                    if !self.note_unmapped("defc", other) {
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    fn parse_vertex(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "vertex") {
            return Ok(());
        }
        let mut eid = 0_u64;
        let mut pos: Option<[f64; 3]> = None;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "vertex") {
            match tag {
                TAG_ENTITY_BASE => {
                    let (id, _) = self.parse_entity_base(ctx, val, depth + 1, None)?;
                    eid = id;
                }
                TAG_VERTEX_POINT => pos = read_f64_array::<3>(val.window()),
                _ => {}
            }
        }
        let Some(pos) = pos else {
            self.model.push_diagnostic(
                DiagnosticKind::MalformedRecord,
                "vertex missing position",
                (eid != 0).then_some(eid),
            );
            return Ok(());
        };
        SkpModel::charge_batch(ctx, u64_from_index(size_of::<Vertex>()), 1, "skp vertex")?;
        let def = &mut self.model.definitions[def_idx.index()];
        let Some(idx) = VertexIdx::from_usize(def.vertices.len()) else {
            self.model.push_diagnostic(
                DiagnosticKind::ResourceSkipped,
                "vertex table exceeded u32 index limit",
                (eid != 0).then_some(eid),
            );
            return Ok(());
        };
        def.vertices.push(Vertex {
            entity_id: eid,
            persistent_id: NonZeroU64::new(eid),
            pos,
        });
        if eid != 0 {
            self.def_vertices[def_idx.index()].insert(eid, idx);
            self.model
                .index_entity(eid, EntityRef::Vertex(def_idx, idx));
        }
        Ok(())
    }

    fn parse_edge(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "edge") {
            return Ok(());
        }
        let mut hdr = DrawingHeader {
            entity_id: 0,
            mat_id: None,
            layer_id: None,
            flags: DrawFlags::default(),
            attr_dicts: Span::EMPTY,
        };
        let mut start_vid: Option<u64> = None;
        let mut end_vid: Option<u64> = None;
        let mut curve_id: Option<u64> = None;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "edge") {
            match tag {
                TAG_DRAWING => hdr = self.parse_drawing_header(ctx, val, depth + 1, None)?,
                TAG_EDGE_START => start_vid = read_var_le_u64(val.window()),
                TAG_EDGE_END => end_vid = read_var_le_u64(val.window()),
                TAG_EDGE_CURVE => curve_id = read_var_le_u64(val.window()),
                _ => {}
            }
        }
        SkpModel::charge_batch(ctx, u64_from_index(size_of::<Edge>()), 1, "skp edge")?;
        self.pending_edges.push(PendingEdge {
            def: def_idx,
            entity_id: hdr.entity_id,
            start_vid,
            end_vid,
            curve_id,
            mat_id: hdr.mat_id,
            layer_id: hdr.layer_id,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        Ok(())
    }

    fn parse_face(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "face") {
            return Ok(());
        }
        SkpModel::charge_batch(ctx, u64_from_index(size_of::<Face>()), 1, "skp face")?;
        let mut hdr = DrawingHeader {
            entity_id: 0,
            mat_id: None,
            layer_id: None,
            flags: DrawFlags::default(),
            attr_dicts: Span::EMPTY,
        };
        let mut plane: Option<[f64; 4]> = None;
        let mut back_mat_id: Option<u64> = None;
        let mut uv_mappings: [Option<UvMapping>; 2] = [None, None];
        let mut loops: Vec<Vec<PendingEdgeUse>> = Vec::new();
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "face") {
            match tag {
                TAG_DRAWING => {
                    hdr = self.parse_drawing_header(ctx, val, depth + 1, Some(&mut uv_mappings))?;
                }
                TAG_FACE_PLANE => plane = read_f64_array::<4>(val.window()),
                TAG_FACE_BACK_MATERIAL => back_mat_id = read_var_le_u64(val.window()),
                TAG_FACE_LOOPS => {
                    while let Some((lt, mut lval)) = self.next_tlv(&mut val, "face loops") {
                        if lt != TAG_LOOP {
                            continue;
                        }
                        if ctx
                            .admit_optional(u64_from_index(size_of::<Loop>()), 1, "skp loop")
                            .is_err()
                        {
                            self.model.push_diagnostic(
                                DiagnosticKind::ResourceSkipped,
                                "face loop exceeds decode budget",
                                (hdr.entity_id != 0).then_some(hdr.entity_id),
                            );
                            break;
                        }
                        let mut uses = Vec::new();
                        while let Some((et, mut eval)) = self.next_tlv(&mut lval, "loop") {
                            if et != TAG_LOOP_EDGES {
                                continue;
                            }
                            while let Some((ut, mut uval)) = self.next_tlv(&mut eval, "loop edges")
                            {
                                if ut != TAG_EDGE_USE {
                                    continue;
                                }
                                let mut eid: Option<u64> = None;
                                let mut rev = false;
                                while let Some((ft, fval)) = self.next_tlv(&mut uval, "edge use") {
                                    match ft {
                                        TAG_EDGE_USE_ID => eid = read_var_le_u64(fval.window()),
                                        TAG_EDGE_USE_REVERSED => {
                                            rev = fval.window().first().is_some_and(|&b| b != 0);
                                        }
                                        _ => {}
                                    }
                                }
                                if let Some(edge_id) = eid {
                                    if ctx
                                        .admit_optional(
                                            u64_from_index(size_of::<EdgeUse>()),
                                            1,
                                            "skp edge use",
                                        )
                                        .is_err()
                                    {
                                        self.model.push_diagnostic(
                                            DiagnosticKind::ResourceSkipped,
                                            "face loop edge use exceeds decode budget",
                                            (hdr.entity_id != 0).then_some(hdr.entity_id),
                                        );
                                        break;
                                    }
                                    uses.push(PendingEdgeUse {
                                        edge_id,
                                        reversed: rev,
                                    });
                                }
                            }
                        }
                        loops.push(uses);
                    }
                }
                other => {
                    if !self.note_unmapped("face", other) {
                        break;
                    }
                }
            }
        }
        let Some(plane) = plane else {
            self.model.push_diagnostic(
                DiagnosticKind::MalformedRecord,
                "face missing plane equation",
                (hdr.entity_id != 0).then_some(hdr.entity_id),
            );
            return Ok(());
        };
        self.pending_faces.push(PendingFace {
            def: def_idx,
            entity_id: hdr.entity_id,
            plane,
            loops,
            front_mat_id: hdr.mat_id,
            back_mat_id,
            uv_mappings,
            layer_id: hdr.layer_id,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        Ok(())
    }

    fn parse_curve(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        kind: CurveKind,
        depth: usize,
    ) -> Result<Option<usize>, CodecError> {
        if !self.enter_tlv_depth(depth, "curve") {
            return Ok(None);
        }
        let mut eid = 0_u64;
        let mut attr_dicts = Span::EMPTY;
        let mut first_edge_id: Option<u64> = None;
        let mut last_edge_id: Option<u64> = None;
        let mut edge_count = 0_u32;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "curve") {
            match tag {
                TAG_ENTITY_BASE => {
                    let (id, attrs) = self.parse_entity_base(ctx, val, depth + 1, None)?;
                    eid = id;
                    attr_dicts = attrs;
                }
                TAG_CURVE_COUNT => edge_count = read_u32_exact(val.window()).unwrap_or(0),
                TAG_CURVE_FIRST => first_edge_id = read_var_le_u64(val.window()),
                TAG_CURVE_LAST => last_edge_id = read_var_le_u64(val.window()),
                0x4A3A => {
                    if !is_all_zero(val.window()) && !self.note_unmapped("curve", tag) {
                        break;
                    }
                }
                other => {
                    if !self.note_unmapped("curve", other) {
                        break;
                    }
                }
            }
        }
        SkpModel::charge_batch(ctx, u64_from_index(size_of::<Curve>()), 1, "skp curve")?;
        let idx = self.pending_curves.len();
        self.pending_curves.push(PendingCurve {
            def: def_idx,
            entity_id: eid,
            kind,
            first_edge_id,
            last_edge_id,
            edge_count,
            arc: None,
            attr_dicts,
        });
        Ok(Some(idx))
    }

    fn parse_arc_curve(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "arc curve") {
            return Ok(());
        }
        let mut curve_slot: Option<usize> = None;
        let mut arc: Option<ArcParams> = None;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "arc curve") {
            match tag {
                TAG_CURVE => {
                    curve_slot = self.parse_curve(ctx, def_idx, val, CurveKind::Arc, depth + 1)?;
                }
                TAG_ARC_FRAME => {
                    if let Some(v) = read_f64_array::<16>(val.window()) {
                        let x_vec = [v[7], v[8], v[9]];
                        let y_vec = [v[10], v[11], v[12]];
                        let rx = libm::sqrt(
                            x_vec[0] * x_vec[0] + x_vec[1] * x_vec[1] + x_vec[2] * x_vec[2],
                        );
                        let ry = libm::sqrt(
                            y_vec[0] * y_vec[0] + y_vec[1] * y_vec[1] + y_vec[2] * y_vec[2],
                        );
                        let x_axis = if rx.is_finite() && rx > 0.0 {
                            [x_vec[0] / rx, x_vec[1] / rx, x_vec[2] / rx]
                        } else {
                            x_vec
                        };
                        let y_axis = if ry.is_finite() && ry > 0.0 {
                            [y_vec[0] / ry, y_vec[1] / ry, y_vec[2] / ry]
                        } else {
                            y_vec
                        };
                        let minor_radius = ((rx - ry).abs()
                            > ELLIPSE_RADIUS_REL_TOL * rx.max(ry).max(1.0))
                        .then_some(ry);
                        arc = Some(ArcParams {
                            center: [v[0], v[1], v[2]],
                            normal: [v[3], v[4], v[5]],
                            x_axis,
                            y_axis,
                            radius: v[13],
                            minor_radius,
                            start_angle: v[14],
                            end_angle: v[15],
                            num_segments: 0,
                        });
                    }
                }
                _ => {}
            }
        }
        if let (Some(slot), Some(arc)) = (curve_slot, arc) {
            if let Some(pending) = self.pending_curves.get_mut(slot) {
                pending.arc = Some(arc);
            }
        }
        Ok(())
    }

    fn parse_instance(
        &mut self,
        ctx: &DecodeContext<'_>,
        owner: DefIdx,
        kind: InstanceKind,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "instance") {
            return Ok(());
        }
        let mut hdr = DrawingHeader {
            entity_id: 0,
            mat_id: None,
            layer_id: None,
            flags: DrawFlags::default(),
            attr_dicts: Span::EMPTY,
        };
        let mut name: Option<String> = None;
        let mut transform = SkpTransform::identity();
        let mut def_id: Option<u64> = None;
        let mut guid: Option<[u8; 16]> = None;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "instance") {
            let bytes = val.window();
            match tag {
                TAG_DRAWING => hdr = self.parse_drawing_header(ctx, val, depth + 1, None)?,
                TAG_INSTANCE_NAME => {
                    name = read_utf8_charged(ctx, bytes, &mut self.model, "skp instance name")
                        .filter(|s| !s.is_empty());
                }
                TAG_INSTANCE_TRANSFORM => {
                    if let Some(arr) = read_f64_array::<13>(bytes) {
                        transform = SkpTransform::from_skp_13(arr);
                    }
                }
                TAG_INSTANCE_DEF_REF => def_id = read_var_le_u64(bytes),
                TAG_INSTANCE_GUID => guid = read_guid_16(bytes),
                0x1969 => {
                    if !self.note_unmapped("inst", tag) {
                        break;
                    }
                }
                other => {
                    if !self.note_unmapped("inst", other) {
                        break;
                    }
                }
            }
        }
        let Some(def_id) = def_id else {
            self.model.push_diagnostic(
                DiagnosticKind::MalformedRecord,
                "instance missing definition reference",
                (hdr.entity_id != 0).then_some(hdr.entity_id),
            );
            return Ok(());
        };
        SkpModel::charge_batch(
            ctx,
            u64_from_index(size_of::<Instance>()),
            1,
            "skp instance",
        )?;
        self.pending_instances.push(PendingInstance {
            owner,
            entity_id: hdr.entity_id,
            kind,
            def_id,
            transform,
            name,
            guid,
            mat_id: hdr.mat_id,
            layer_id: hdr.layer_id,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        Ok(())
    }

    fn parse_guide_line(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "guide line") {
            return Ok(());
        }
        let mut hdr = DrawingHeader {
            entity_id: 0,
            mat_id: None,
            layer_id: None,
            flags: DrawFlags::default(),
            attr_dicts: Span::EMPTY,
        };
        let mut body: Option<[f64; 8]> = None;
        let mut stipple: Option<u32> = None;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "guide line") {
            match tag {
                TAG_ANNOTATION_BASE => {
                    while let Some((bt, bval)) = self.next_tlv(&mut val, "guide base") {
                        if bt == TAG_DRAWING {
                            hdr = self.parse_drawing_header(ctx, bval, depth + 2, None)?;
                        }
                    }
                }
                TAG_GUIDE_BODY => body = read_f64_array::<8>(val.window()),
                TAG_GUIDE_STIPPLE => stipple = read_u16_exact(val.window()).map(u32::from),
                _ => {}
            }
        }
        let Some(b) = body else {
            self.model.push_diagnostic(
                DiagnosticKind::MalformedRecord,
                "guide line missing body",
                (hdr.entity_id != 0).then_some(hdr.entity_id),
            );
            return Ok(());
        };
        SkpModel::charge_batch(
            ctx,
            u64_from_index(size_of::<GuideLine>()),
            1,
            "skp guide line",
        )?;
        let def = &mut self.model.definitions[def_idx.index()];
        let idx = def.guide_lines.len();
        def.guide_lines.push(GuideLine {
            entity_id: hdr.entity_id,
            persistent_id: NonZeroU64::new(hdr.entity_id),
            point: [b[0], b[1], b[2]],
            direction: [b[3], b[4], b[5]],
            start_param: b[6],
            end_param: b[7],
            stipple,
            layer: None,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        if let Some(gidx) = crate::model::GuideLineIdx::from_usize(idx) {
            self.model
                .index_entity(hdr.entity_id, EntityRef::GuideLine(def_idx, gidx));
        }
        self.pending_guides.push(PendingGuideRefs {
            def: def_idx,
            is_line: true,
            idx,
            layer_id: hdr.layer_id,
        });
        Ok(())
    }

    fn parse_guide_point(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "guide point") {
            return Ok(());
        }
        let mut hdr = DrawingHeader {
            entity_id: 0,
            mat_id: None,
            layer_id: None,
            flags: DrawFlags::default(),
            attr_dicts: Span::EMPTY,
        };
        let mut position: Option<[f64; 3]> = None;
        let mut from_position: Option<[f64; 3]> = None;
        let mut display_as_line = false;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "guide point") {
            match tag {
                TAG_ANNOTATION_BASE => {
                    while let Some((bt, bval)) = self.next_tlv(&mut val, "guide point base") {
                        if bt == TAG_DRAWING {
                            hdr = self.parse_drawing_header(ctx, bval, depth + 2, None)?;
                        }
                    }
                }
                TAG_GUIDE_POSITION => position = read_f64_array::<3>(val.window()),
                TAG_GUIDE_ANCHOR => from_position = read_f64_array::<3>(val.window()),
                TAG_GUIDE_DISPLAY_LINE => {
                    display_as_line = val.window().first().is_some_and(|&b| b != 0);
                }
                _ => {}
            }
        }
        let Some(position) = position else {
            self.model.push_diagnostic(
                DiagnosticKind::MalformedRecord,
                "guide point missing position",
                (hdr.entity_id != 0).then_some(hdr.entity_id),
            );
            return Ok(());
        };
        SkpModel::charge_batch(
            ctx,
            u64_from_index(size_of::<GuidePoint>()),
            1,
            "skp guide point",
        )?;
        let def = &mut self.model.definitions[def_idx.index()];
        let idx = def.guide_points.len();
        def.guide_points.push(GuidePoint {
            entity_id: hdr.entity_id,
            persistent_id: NonZeroU64::new(hdr.entity_id),
            position,
            from_position,
            display_as_line,
            layer: None,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        if let Some(gidx) = crate::model::GuidePointIdx::from_usize(idx) {
            self.model
                .index_entity(hdr.entity_id, EntityRef::GuidePoint(def_idx, gidx));
        }
        self.pending_guides.push(PendingGuideRefs {
            def: def_idx,
            is_line: false,
            idx,
            layer_id: hdr.layer_id,
        });
        Ok(())
    }

    fn parse_section_plane(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "section plane") {
            return Ok(());
        }
        let mut hdr = DrawingHeader {
            entity_id: 0,
            mat_id: None,
            layer_id: None,
            flags: DrawFlags::default(),
            attr_dicts: Span::EMPTY,
        };
        let mut plane: Option<[f64; 4]> = None;
        let mut name: Option<String> = None;
        let mut symbol: Option<String> = None;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "section plane") {
            match tag {
                TAG_DRAWING => hdr = self.parse_drawing_header(ctx, val, depth + 1, None)?,
                TAG_SECTION_PLANE_EQ => plane = read_f64_array::<4>(val.window()),
                TAG_SECTION_NAME => {
                    name =
                        read_utf8_charged(ctx, val.window(), &mut self.model, "skp section name")
                            .filter(|s| !s.is_empty());
                }
                TAG_SECTION_SYMBOL => {
                    symbol =
                        read_utf8_charged(ctx, val.window(), &mut self.model, "skp section symbol")
                            .filter(|s| !s.is_empty());
                }
                0x4460 => {
                    if !self.note_unmapped("sec", tag) {
                        break;
                    }
                }
                other => {
                    if !self.note_unmapped("sec", other) {
                        break;
                    }
                }
            }
        }
        let Some(plane) = plane else {
            self.model.push_diagnostic(
                DiagnosticKind::MalformedRecord,
                "section plane missing equation",
                (hdr.entity_id != 0).then_some(hdr.entity_id),
            );
            return Ok(());
        };
        SkpModel::charge_batch(
            ctx,
            u64_from_index(size_of::<SectionPlane>()),
            1,
            "skp section plane",
        )?;
        let def = &mut self.model.definitions[def_idx.index()];
        let idx = def.section_planes.len();
        def.section_planes.push(SectionPlane {
            entity_id: hdr.entity_id,
            persistent_id: NonZeroU64::new(hdr.entity_id),
            plane,
            name,
            symbol,
            active: false,
            layer: None,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        if let Some(sidx) = SectionPlaneIdx::from_usize(idx) {
            self.model
                .index_entity(hdr.entity_id, EntityRef::SectionPlane(def_idx, sidx));
        }
        self.pending_sections.push(PendingSectionRefs {
            def: def_idx,
            idx,
            layer_id: hdr.layer_id,
        });
        Ok(())
    }

    fn parse_connection(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<DimConnection, CodecError> {
        let mut out = DimConnection {
            point: [0.0; 3],
            target_entity_id: None,
            vertex_entity_id: None,
            instance_path: Vec::new(),
        };
        if !self.enter_tlv_depth(depth, "connection") {
            return Ok(out);
        }
        let _d = ctx.enter_nested("skp connection")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "connection") {
            if tag == TAG_CONNECTION {
                return self.parse_connection(ctx, val, depth + 1);
            }
            match tag {
                TAG_CONNECTION_POINT => {
                    if let Some(pt) = read_f64_array::<3>(val.window()) {
                        out.point = pt;
                    }
                }
                TAG_CONNECTION_REF_A => {
                    while let Some((rt, mut rval)) = self.next_tlv(&mut val, "connection ref a") {
                        if rt != TAG_CONNECTION_REF {
                            continue;
                        }
                        while let Some((ft, fval)) = self.next_tlv(&mut rval, "connection ref") {
                            match ft {
                                TAG_CONNECTION_VERTEX => {
                                    out.vertex_entity_id = read_var_le_u64(fval.window());
                                    out.target_entity_id = out.vertex_entity_id;
                                }
                                TAG_CONNECTION_PATH => {
                                    out.instance_path = read_len_prefixed_id_list_charged(
                                        ctx,
                                        fval.window(),
                                        &mut self.model,
                                        "connection path",
                                    );
                                }
                                _ => {}
                            }
                        }
                    }
                }
                0x520C if val.window() != EMPTY_CONN_REF && !self.note_unmapped("conn", tag) => {
                    break;
                }
                _ => {}
            }
        }
        Ok(out)
    }

    fn parse_text(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "text") {
            return Ok(());
        }
        let mut hdr = DrawingHeader {
            entity_id: 0,
            mat_id: None,
            layer_id: None,
            flags: DrawFlags::default(),
            attr_dicts: Span::EMPTY,
        };
        let mut text = String::new();
        let mut anchor = [0.0; 3];
        let mut attached_entity_id: Option<u64> = None;
        let mut vector = [0.0; 3];
        let mut up: Option<[f64; 3]> = None;
        let mut screen_x: Option<f64> = None;
        let mut screen_y: Option<f64> = None;
        let mut font_id: Option<u64> = None;
        let mut arrow_type: Option<u32> = None;
        let mut leader_type: Option<u32> = None;
        let mut has_leader = false;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "text") {
            let bytes = val.window();
            match tag {
                TAG_DRAWING => hdr = self.parse_drawing_header(ctx, val, depth + 1, None)?,
                TAG_TEXT_STRING => {
                    if let Some(s) =
                        read_utf8_charged(ctx, bytes, &mut self.model, "skp text string")
                    {
                        text = s;
                    }
                }
                TAG_TEXT_SCREEN_X => screen_x = read_f64_array::<1>(bytes).map(|a| a[0]),
                TAG_TEXT_SCREEN_Y => screen_y = read_f64_array::<1>(bytes).map(|a| a[0]),
                TAG_TEXT_ANCHOR => {
                    let conn = self.parse_connection(ctx, val, depth + 1)?;
                    anchor = conn.point;
                    attached_entity_id = conn.target_entity_id;
                }
                TAG_TEXT_VECTOR => {
                    if let Some(v) = read_f64_array::<3>(bytes) {
                        vector = v;
                    }
                }
                TAG_TEXT_UP => up = read_f64_array::<3>(bytes),
                TAG_TEXT_FONT => font_id = read_var_le_u64(bytes),
                TAG_TEXT_ARROW => arrow_type = read_u32_exact(bytes),
                TAG_TEXT_HAS_LEADER => has_leader = bytes.first().is_some_and(|&b| b != 0),
                TAG_TEXT_LEADER_TYPE => leader_type = read_u32_exact(bytes),
                0x55FF => {}
                0x55F6 | 0x55FB => {
                    if !self.note_unmapped("text", tag) {
                        break;
                    }
                }
                0x55F8 | 0x55FE => {
                    if !is_all_zero(bytes) && !self.note_unmapped("text", tag) {
                        break;
                    }
                }
                other => {
                    if !self.note_unmapped("text", other) {
                        break;
                    }
                }
            }
        }
        SkpModel::charge_batch(ctx, u64_from_index(size_of::<Text>()), 1, "skp text")?;
        let def = &mut self.model.definitions[def_idx.index()];
        let idx = def.texts.len();
        def.texts.push(Text {
            entity_id: hdr.entity_id,
            persistent_id: NonZeroU64::new(hdr.entity_id),
            body: text,
            anchor,
            vector,
            up,
            attached_entity_id,
            font: None,
            arrow_type,
            leader_type,
            has_leader,
            screen_position: match (screen_x, screen_y) {
                (Some(x), Some(y)) => Some([x, y]),
                _ => None,
            },
            material: None,
            layer: None,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        if let Some(tidx) = crate::model::TextIdx::from_usize(idx) {
            self.model
                .index_entity(hdr.entity_id, EntityRef::Text(def_idx, tidx));
        }
        self.pending_texts.push(PendingTextRefs {
            def: def_idx,
            idx,
            font_id,
            mat_id: hdr.mat_id,
            layer_id: hdr.layer_id,
        });
        Ok(())
    }

    fn parse_dimension(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "dimension") {
            return Ok(());
        }
        let mut hdr = DrawingHeader {
            entity_id: 0,
            mat_id: None,
            layer_id: None,
            flags: DrawFlags::default(),
            attr_dicts: Span::EMPTY,
        };
        let mut font_id: Option<u64> = None;
        let mut arrow_type: Option<u32> = None;
        let mut text: Option<String> = None;
        let mut start = DimConnection {
            point: [0.0; 3],
            target_entity_id: None,
            vertex_entity_id: None,
            instance_path: Vec::new(),
        };
        let mut end: Option<DimConnection> = None;
        let mut normal: Option<[f64; 3]> = None;
        let mut x_axis: Option<[f64; 3]> = None;
        let mut offset: Option<f64> = None;
        let mut align_mode: Option<u32> = None;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "dimension") {
            let bytes = val.window();
            match tag {
                TAG_DIM_HEAD => {
                    while let Some((ht, hval)) = self.next_tlv(&mut val, "dimension head") {
                        match ht {
                            TAG_DRAWING => {
                                hdr = self.parse_drawing_header(ctx, hval, depth + 2, None)?;
                            }
                            TAG_DIM_HEAD_TEXT => {
                                text = read_utf8_charged(
                                    ctx,
                                    hval.window(),
                                    &mut self.model,
                                    "skp dim text",
                                )
                                .filter(|s| !s.is_empty());
                            }
                            TAG_DIM_HEAD_FONT => font_id = read_var_le_u64(hval.window()),
                            TAG_DIM_HEAD_ARROW => arrow_type = read_u32_exact(hval.window()),
                            _ => {}
                        }
                    }
                }
                TAG_DIM_START => start = self.parse_connection(ctx, val, depth + 1)?,
                TAG_DIM_END => end = Some(self.parse_connection(ctx, val, depth + 1)?),
                TAG_DIM_NORMAL => normal = read_f64_array::<3>(bytes),
                TAG_DIM_XAXIS => x_axis = read_f64_array::<3>(bytes),
                TAG_DIM_OFFSET => offset = read_f64_array::<1>(bytes).map(|a| a[0]),
                TAG_DIM_ALIGN_MODE => align_mode = read_u32_exact(bytes),
                TAG_DIM_ARROW => {
                    if arrow_type.is_none() {
                        arrow_type = read_u32_exact(bytes);
                    }
                }
                0x5BD3 => {
                    if !is_all_zero(bytes) && !self.note_unmapped("dim", tag) {
                        break;
                    }
                }
                other => {
                    if !self.note_unmapped("dim", other) {
                        break;
                    }
                }
            }
        }
        SkpModel::charge_batch(
            ctx,
            u64_from_index(size_of::<Dimension>()),
            1,
            "skp dimension",
        )?;
        let def = &mut self.model.definitions[def_idx.index()];
        let idx = def.dimensions.len();
        def.dimensions.push(Dimension {
            entity_id: hdr.entity_id,
            persistent_id: NonZeroU64::new(hdr.entity_id),
            kind: DimensionKind::Linear,
            start,
            end,
            normal,
            x_axis,
            offset,
            radial_angle: None,
            text,
            arrow_type,
            align_mode,
            font: None,
            material: None,
            layer: None,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        if let Some(didx) = crate::model::DimIdx::from_usize(idx) {
            self.model
                .index_entity(hdr.entity_id, EntityRef::Dimension(def_idx, didx));
        }
        self.pending_dims.push(PendingDimRefs {
            def: def_idx,
            idx,
            font_id,
            mat_id: hdr.mat_id,
            layer_id: hdr.layer_id,
        });
        Ok(())
    }

    fn parse_radial_dimension(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "radial dimension") {
            return Ok(());
        }
        let mut hdr = DrawingHeader {
            entity_id: 0,
            mat_id: None,
            layer_id: None,
            flags: DrawFlags::default(),
            attr_dicts: Span::EMPTY,
        };
        let mut font_id: Option<u64> = None;
        let mut arrow_type: Option<u32> = None;
        let mut text: Option<String> = None;
        let mut target_entity_id: Option<u64> = None;
        let mut offset: Option<f64> = None;
        let mut radial_angle: Option<f64> = None;
        let mut is_diameter = false;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "radial dimension") {
            let bytes = val.window();
            match tag {
                TAG_DIM_HEAD => {
                    while let Some((ht, hval)) = self.next_tlv(&mut val, "radial dimension head") {
                        match ht {
                            TAG_DRAWING => {
                                hdr = self.parse_drawing_header(ctx, hval, depth + 2, None)?;
                            }
                            TAG_DIM_HEAD_TEXT => {
                                text = read_utf8_charged(
                                    ctx,
                                    hval.window(),
                                    &mut self.model,
                                    "skp dim text",
                                )
                                .filter(|s| !s.is_empty());
                            }
                            TAG_DIM_HEAD_FONT => font_id = read_var_le_u64(hval.window()),
                            TAG_DIM_HEAD_ARROW => arrow_type = read_u32_exact(hval.window()),
                            _ => {}
                        }
                    }
                }
                TAG_DIM_RADIAL_TARGET => target_entity_id = read_var_le_u64(bytes),
                TAG_DIM_RADIAL_ANGLE => radial_angle = read_f64_array::<1>(bytes).map(|a| a[0]),
                TAG_DIM_RADIAL_OFFSET => offset = read_f64_array::<1>(bytes).map(|a| a[0]),
                TAG_DIM_RADIAL_IS_DIAMETER => is_diameter = bytes.first().is_some_and(|&b| b != 0),
                other => {
                    if !self.note_unmapped("rdim", other) {
                        break;
                    }
                }
            }
        }
        SkpModel::charge_batch(
            ctx,
            u64_from_index(size_of::<Dimension>()),
            1,
            "skp radial dimension",
        )?;
        let def = &mut self.model.definitions[def_idx.index()];
        let idx = def.dimensions.len();
        def.dimensions.push(Dimension {
            entity_id: hdr.entity_id,
            persistent_id: NonZeroU64::new(hdr.entity_id),
            kind: if is_diameter {
                DimensionKind::Diameter
            } else {
                DimensionKind::Radial
            },
            start: DimConnection {
                point: [0.0; 3],
                target_entity_id,
                vertex_entity_id: None,
                instance_path: Vec::new(),
            },
            end: None,
            normal: None,
            x_axis: None,
            offset,
            radial_angle,
            text,
            arrow_type,
            align_mode: None,
            font: None,
            material: None,
            layer: None,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        if let Some(didx) = crate::model::DimIdx::from_usize(idx) {
            self.model
                .index_entity(hdr.entity_id, EntityRef::Dimension(def_idx, didx));
        }
        self.pending_dims.push(PendingDimRefs {
            def: def_idx,
            idx,
            font_id,
            mat_id: hdr.mat_id,
            layer_id: hdr.layer_id,
        });
        Ok(())
    }

    fn parse_materials_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "materials section") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp materials section")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "materials") {
            if tag != TAG_MATERIAL_SECTION {
                continue;
            }
            while let Some((lt, mut list)) = self.next_tlv(&mut val, "material section") {
                match lt {
                    TAG_MATERIAL_LIST => {
                        while let Some((mt, mval)) = self.next_tlv(&mut list, "material list") {
                            if mt == TAG_MATERIAL {
                                // discarded-value: parsed material is pushed directly into model.materials
                                let _ = self.parse_material(ctx, mval, depth + 3)?;
                            }
                        }
                    }
                    TAG_MATERIAL_ACTIVE => {
                        // Active material is transient editor UI state; skip its reference.
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn parse_material(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<Option<MaterialIdx>, CodecError> {
        if !self.enter_tlv_depth(depth, "material") {
            return Ok(None);
        }
        let mut eid = 0_u64;
        let mut attr_dicts = Span::EMPTY;
        let mut name = String::new();
        while let Some((tag, val)) = self.next_tlv(&mut payload, "material") {
            match tag {
                TAG_ENTITY_BASE => {
                    let (id, attrs) = self.parse_entity_base(ctx, val, depth + 1, None)?;
                    eid = id;
                    attr_dicts = attrs;
                }
                TAG_MATERIAL_NAME => {
                    if let Some(s) =
                        read_utf8_charged(ctx, val.window(), &mut self.model, "skp material name")
                    {
                        name = s;
                    }
                }
                0x32CB | 0x32CE | 0x32CA => {}
                0x32CD => {
                    if !is_all_zero(val.window()) && !self.note_unmapped("mat", tag) {
                        break;
                    }
                }
                0x32CF => {
                    if !self.note_unmapped("mat", tag) {
                        break;
                    }
                }
                other => {
                    if !self.note_unmapped("mat", other) {
                        break;
                    }
                }
            }
        }
        SkpModel::charge_batch(
            ctx,
            u64_from_index(size_of::<Material>()),
            1,
            "skp material",
        )?;
        let Some(idx) = MaterialIdx::from_usize(self.model.materials.len()) else {
            return Ok(None);
        };
        let member_dir = (!name.is_empty()).then(|| format!("materials/{name}"));
        self.model.materials.push(Material {
            entity_id: eid,
            persistent_id: NonZeroU64::new(eid),
            name,
            display_name: None,
            color: None,
            avg_color: None,
            kind: None,
            use_alpha: false,
            alpha: None,
            colorized: false,
            colorize_type: None,
            texture: None,
            member_dir,
            xml: None,
            pbr: None,
            attr_dicts,
        });
        if eid != 0 {
            self.model.index_entity(eid, EntityRef::Material(idx));
        }
        Ok(Some(idx))
    }

    fn parse_layers_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "layers section") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp layers section")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "layers") {
            if tag != TAG_LAYER_SECTION {
                continue;
            }
            while let Some((lt, mut lval)) = self.next_tlv(&mut val, "layer section") {
                match lt {
                    TAG_LAYER_LIST => {
                        while let Some((et, eval)) = self.next_tlv(&mut lval, "layer list") {
                            if et == TAG_LAYER {
                                self.parse_layer(ctx, eval, depth + 3)?;
                            }
                        }
                    }
                    TAG_LAYER_ACTIVE => self.pending_active_layer = read_var_le_u64(lval.window()),
                    TAG_LAYER_FOLDERS => {
                        while let Some((ft, fval)) = self.next_tlv(&mut lval, "layer folders") {
                            if ft == TAG_LAYER_FOLDER {
                                // discarded-value: parsed folder is pushed directly into model.layer_folders
                                let _ = self.parse_layer_folder(ctx, fval, None, depth + 3)?;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn parse_layer(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "layer") {
            return Ok(());
        }
        let mut eid = 0_u64;
        let mut attr_dicts = Span::EMPTY;
        let mut name = String::new();
        let mut hidden = false;
        let mut material_idx: Option<MaterialIdx> = None;
        let mut line_style_id: Option<u64> = None;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "layer") {
            match tag {
                TAG_ENTITY_BASE => {
                    let (id, attrs) = self.parse_entity_base(ctx, val, depth + 1, None)?;
                    eid = id;
                    attr_dicts = attrs;
                }
                TAG_LAYER_NAME => {
                    if let Some(s) =
                        read_utf8_charged(ctx, val.window(), &mut self.model, "skp layer name")
                    {
                        name = s;
                    }
                }
                TAG_LAYER_HIDDEN => hidden = val.window().first().is_some_and(|&b| b != 0),
                TAG_LAYER_MATERIAL => {
                    while let Some((mt, mval)) = self.next_tlv(&mut val, "layer material") {
                        if mt == TAG_MATERIAL {
                            material_idx = self.parse_material(ctx, mval, depth + 2)?;
                        }
                    }
                }
                TAG_LAYER_LINESTYLE => line_style_id = read_var_le_u64(val.window()),
                0x3C90 => {
                    if !is_all_zero(val.window()) && !self.note_unmapped("layer", tag) {
                        break;
                    }
                }
                other => {
                    if !self.note_unmapped("layer", other) {
                        break;
                    }
                }
            }
        }
        SkpModel::charge_batch(ctx, u64_from_index(size_of::<Layer>()), 1, "skp layer")?;
        let Some(idx) = LayerIdx::from_usize(self.model.layers.len()) else {
            return Ok(());
        };
        self.model.layers.push(Layer {
            entity_id: eid,
            persistent_id: NonZeroU64::new(eid),
            name,
            visible: !hidden,
            color: None,
            material: material_idx,
            line_style: None,
            folder: None,
            attr_dicts,
        });
        if eid != 0 {
            self.model.index_entity(eid, EntityRef::Layer(idx));
        }
        self.pending_layers.push(PendingLayerRefs {
            layer: idx,
            line_style_id,
            material_idx,
        });
        Ok(())
    }

    fn parse_layer_folder(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        parent: Option<LayerFolderIdx>,
        depth: usize,
    ) -> Result<Option<LayerFolderIdx>, CodecError> {
        if !self.enter_tlv_depth(depth, "layer folder") {
            return Ok(None);
        }
        let _d = ctx.enter_nested("skp layer folder")?;
        if ctx
            .admit_optional(
                u64_from_index(size_of::<LayerFolder>()),
                1,
                "skp layer folder",
            )
            .is_err()
        {
            self.model.push_diagnostic(
                DiagnosticKind::ResourceSkipped,
                "layer folder exceeds decode budget",
                None,
            );
            return Ok(None);
        }
        let Some(idx) = LayerFolderIdx::from_usize(self.model.layer_folders.len()) else {
            return Ok(None);
        };
        self.model.layer_folders.push(LayerFolder {
            entity_id: 0,
            persistent_id: None,
            name: String::new(),
            visible: true,
            parent,
            subfolders: Vec::new(),
            layers: Vec::new(),
        });
        let mut subfolders = Vec::new();
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "layer folder") {
            match tag {
                TAG_ENTITY_BASE => {
                    let (id, _) = self.parse_entity_base(ctx, val, depth + 1, None)?;
                    if id != 0 {
                        self.model.layer_folders[idx.index()].entity_id = id;
                        self.model.layer_folders[idx.index()].persistent_id = NonZeroU64::new(id);
                        self.model.index_entity(id, EntityRef::LayerFolder(idx));
                    }
                }
                TAG_LAYER_FOLDER_NAME => {
                    if let Some(s) =
                        read_utf8_charged(ctx, val.window(), &mut self.model, "skp folder name")
                    {
                        self.model.layer_folders[idx.index()].name = s;
                    }
                }
                TAG_LAYER_FOLDER_VIS => {
                    let hidden = val.window().first().is_some_and(|&b| b != 0);
                    self.model.layer_folders[idx.index()].visible = !hidden;
                }
                TAG_LAYER_FOLDER_SUBS => {
                    while let Some((st, sval)) = self.next_tlv(&mut val, "layer folder subs") {
                        if st == TAG_LAYER_FOLDER {
                            if let Some(sub) =
                                self.parse_layer_folder(ctx, sval, Some(idx), depth + 2)?
                            {
                                if ctx
                                    .admit_optional(
                                        u64_from_index(size_of::<LayerFolderIdx>()),
                                        0,
                                        "skp subfolder ref",
                                    )
                                    .is_ok()
                                {
                                    subfolders.push(sub);
                                }
                            }
                        }
                    }
                }
                TAG_LAYER_FOLDER_ITEMS => {
                    let ids = read_len_prefixed_id_list_charged(
                        ctx,
                        val.window(),
                        &mut self.model,
                        "layer folder items",
                    );
                    if !ids.is_empty() {
                        self.pending_layer_folders.push((idx, ids));
                    }
                }
                0x3E85 => {
                    if !is_all_zero(val.window()) && !self.note_unmapped("folder", tag) {
                        break;
                    }
                }
                other => {
                    if !self.note_unmapped("folder", other) {
                        break;
                    }
                }
            }
        }
        self.model.layer_folders[idx.index()].subfolders = subfolders;
        Ok(Some(idx))
    }

    fn parse_line_styles_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "line styles") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp line styles")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "line styles") {
            if tag != TAG_LINESTYLE_MGR {
                continue;
            }
            while let Some((lt, mut list)) = self.next_tlv(&mut val, "line style mgr") {
                if lt != TAG_LINESTYLE_LIST {
                    continue;
                }
                while let Some((st, mut sval)) = self.next_tlv(&mut list, "line style list") {
                    if st != TAG_LINESTYLE {
                        continue;
                    }
                    let mut eid = 0_u64;
                    let mut name = String::new();
                    let mut pattern = String::new();
                    let mut width_scale = None;
                    let mut length_scale = None;
                    let mut line_type = None;
                    let mut user_flag = false;
                    while let Some((ft, fval)) = self.next_tlv(&mut sval, "line style") {
                        let bytes = fval.window();
                        match ft {
                            TAG_ENTITY_BASE => {
                                eid = self.parse_entity_base(ctx, fval, depth + 4, None)?.0;
                            }
                            TAG_LINESTYLE_NAME => {
                                if let Some(s) = read_utf8_charged(
                                    ctx,
                                    bytes,
                                    &mut self.model,
                                    "skp line style name",
                                ) {
                                    name = s;
                                }
                            }
                            TAG_LINESTYLE_PATTERN => {
                                if let Some(s) = read_utf8_charged(
                                    ctx,
                                    bytes,
                                    &mut self.model,
                                    "skp line style pattern",
                                ) {
                                    pattern = s;
                                }
                            }
                            TAG_LINESTYLE_WIDTH_SCALE => {
                                width_scale = read_f64_array::<1>(bytes).map(|a| a[0]);
                            }
                            TAG_LINESTYLE_LENGTH_SCALE => {
                                length_scale = read_f64_array::<1>(bytes).map(|a| a[0]);
                            }
                            TAG_LINESTYLE_TYPE => line_type = read_u32_exact(bytes),
                            TAG_LINESTYLE_USER_FLAG => {
                                user_flag = bytes.first().is_some_and(|&b| b != 0);
                            }
                            _ => {}
                        }
                    }
                    if ctx
                        .admit_optional(u64_from_index(size_of::<LineStyle>()), 1, "skp line style")
                        .is_err()
                    {
                        self.model.push_diagnostic(
                            DiagnosticKind::ResourceSkipped,
                            "line style exceeds decode budget",
                            (eid != 0).then_some(eid),
                        );
                        continue;
                    }
                    if let Some(idx) = LineStyleIdx::from_usize(self.model.line_styles.len()) {
                        self.model.line_styles.push(LineStyle {
                            entity_id: eid,
                            persistent_id: NonZeroU64::new(eid),
                            name,
                            pattern,
                            width_scale,
                            length_scale,
                            line_type,
                            user_flag,
                        });
                        if eid != 0 {
                            self.model.index_entity(eid, EntityRef::LineStyle(idx));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn parse_fonts_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "fonts") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp fonts")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "fonts") {
            if tag != TAG_FONT_MGR {
                continue;
            }
            while let Some((lt, mut list)) = self.next_tlv(&mut val, "font mgr") {
                if lt != TAG_FONT_LIST {
                    continue;
                }
                while let Some((ft, mut fval)) = self.next_tlv(&mut list, "font list") {
                    if ft != TAG_FONT {
                        continue;
                    }
                    let mut eid = 0_u64;
                    let mut face_name = String::new();
                    let mut italic = false;
                    let mut bold = false;
                    let mut point_size = None;
                    let mut use_world_size = false;
                    let mut world_size = None;
                    while let Some((it, ival)) = self.next_tlv(&mut fval, "font") {
                        let bytes = ival.window();
                        match it {
                            TAG_ENTITY_BASE => {
                                eid = self.parse_entity_base(ctx, ival, depth + 4, None)?.0;
                            }
                            TAG_FONT_NAME => {
                                if let Some(s) =
                                    read_utf8_charged(ctx, bytes, &mut self.model, "skp font name")
                                {
                                    face_name = s;
                                }
                            }
                            TAG_FONT_ITALIC => italic = bytes.first().is_some_and(|&b| b != 0),
                            TAG_FONT_BOLD => bold = bytes.first().is_some_and(|&b| b != 0),
                            TAG_FONT_POINT_SIZE => point_size = read_u32_exact(bytes),
                            TAG_FONT_USE_WORLD_SIZE => {
                                use_world_size = bytes.first().is_some_and(|&b| b != 0);
                            }
                            TAG_FONT_WORLD_SIZE => {
                                world_size = read_f64_array::<1>(bytes).map(|a| a[0]);
                            }
                            _ => {}
                        }
                    }
                    if ctx
                        .admit_optional(u64_from_index(size_of::<Font>()), 1, "skp font")
                        .is_err()
                    {
                        self.model.push_diagnostic(
                            DiagnosticKind::ResourceSkipped,
                            "font exceeds decode budget",
                            (eid != 0).then_some(eid),
                        );
                        continue;
                    }
                    if let Some(idx) = FontIdx::from_usize(self.model.fonts.len()) {
                        self.model.fonts.push(Font {
                            entity_id: eid,
                            face_name,
                            italic,
                            bold,
                            point_size,
                            use_world_size,
                            world_size,
                        });
                        if eid != 0 {
                            self.model.index_entity(eid, EntityRef::Font(idx));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn parse_text_style_wrapper(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "text style") {
            return Ok(());
        }
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "text style") {
            if tag != TAG_TEXT_STYLE_CONTAINER {
                continue;
            }
            let _d = ctx.enter_nested("skp text style")?;
            let mut style = TextStyle::default();
            while let Some((ft, fval)) = self.next_tlv(&mut val, "text style fields") {
                let bytes = fval.window();
                match ft {
                    TAG_TEXT_STYLE_FONT => self.pending_text_style_font = read_var_le_u64(bytes),
                    TAG_TEXT_STYLE_ARROW => style.arrow_type = read_u32_exact(bytes),
                    TAG_TEXT_STYLE_ALIGN => style.align = read_u32_exact(bytes),
                    TAG_TEXT_STYLE_LEADER_TYPE => style.leader_type = read_u32_exact(bytes),
                    TAG_TEXT_STYLE_DISPLAY_LEADER => {
                        style.display_leader = bytes.first().map(|&b| b != 0);
                    }
                    TAG_TEXT_STYLE_COLOR => {
                        style.color = read_u32_exact(bytes).map(unpack_abgr_u32);
                    }
                    TAG_TEXT_STYLE_LEADER_COLOR => {
                        style.leader_color = read_u32_exact(bytes).map(unpack_abgr_u32);
                    }
                    _ => {}
                }
            }
            self.model.text_style = Some(style);
        }
        Ok(())
    }

    fn parse_dim_style_wrapper(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "dim style") {
            return Ok(());
        }
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "dim style") {
            if tag != TAG_DIM_STYLE_CONTAINER {
                continue;
            }
            let _d = ctx.enter_nested("skp dim style")?;
            let mut style = DimStyle::default();
            while let Some((ft, fval)) = self.next_tlv(&mut val, "dim style fields") {
                let bytes = fval.window();
                match ft {
                    TAG_DIM_STYLE_FONT => self.pending_dim_style_font = read_var_le_u64(bytes),
                    TAG_DIM_STYLE_HAS_3D => style.has_3d = bytes.first().map(|&b| b != 0),
                    TAG_DIM_STYLE_SHOW_UNITS => style.show_units = bytes.first().map(|&b| b != 0),
                    TAG_DIM_STYLE_EXT_OFFSET => {
                        style.ext_offset = read_u32_exact(bytes).map(f64::from);
                    }
                    TAG_DIM_STYLE_EXT_OVERSHOOT => {
                        style.ext_overshoot = read_u32_exact(bytes).map(f64::from);
                    }
                    TAG_DIM_STYLE_LINE_WEIGHT => style.line_weight = read_u32_exact(bytes),
                    TAG_DIM_STYLE_ARROW_TYPE => style.arrow_type = read_u32_exact(bytes),
                    TAG_DIM_STYLE_ARROW_SIZE => {
                        style.arrow_size = read_u32_exact(bytes).map(f64::from);
                    }
                    TAG_DIM_STYLE_COLOR => style.color = read_u32_exact(bytes).map(unpack_abgr_u32),
                    TAG_DIM_STYLE_TEXT_COLOR => {
                        style.text_color = read_u32_exact(bytes).map(unpack_abgr_u32);
                    }
                    TAG_DIM_STYLE_ALIGN_MODE => style.align_mode = read_u32_exact(bytes),
                    _ => {}
                }
            }
            self.model.dim_style = Some(style);
        }
        Ok(())
    }

    fn parse_options_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "options") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp options")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "options") {
            if tag != TAG_OPTIONS_MGR {
                continue;
            }
            while let Some((pt, mut provs)) = self.next_tlv(&mut val, "options mgr") {
                if pt != TAG_OPTIONS_PROVIDERS {
                    continue;
                }
                while let Some((ot, mut prov)) = self.next_tlv(&mut provs, "options providers") {
                    if ot != TAG_OPTIONS_PROVIDER {
                        continue;
                    }
                    let mut name = String::new();
                    let mut entries = BTreeMap::new();
                    while let Some((ft, mut fval)) = self.next_tlv(&mut prov, "options provider") {
                        match ft {
                            TAG_OPTIONS_PROV_NAME => {
                                if let Some(s) = read_utf8_charged(
                                    ctx,
                                    fval.window(),
                                    &mut self.model,
                                    "skp options provider name",
                                ) {
                                    name = s;
                                }
                            }
                            TAG_OPTIONS_PROV_ENTRIES => {
                                let mut pending_key: Option<String> = None;
                                while let Some((et, eval)) =
                                    self.next_tlv(&mut fval, "options entries")
                                {
                                    match et {
                                        TAG_OPTIONS_KEY => {
                                            pending_key = read_utf8_charged(
                                                ctx,
                                                eval.window(),
                                                &mut self.model,
                                                "skp options key",
                                            );
                                        }
                                        TAG_ATTR_VALUE => {
                                            if let Some(key) = pending_key.take() {
                                                let v =
                                                    self.parse_attr_value(ctx, eval, depth + 4, 0)?;
                                                if ctx
                                                    .admit_optional(
                                                        u64_from_index(size_of::<(
                                                            String,
                                                            AttrValue,
                                                        )>(
                                                        )),
                                                        1,
                                                        "skp options entry",
                                                    )
                                                    .is_err()
                                                {
                                                    self.model.push_diagnostic(
                                                        DiagnosticKind::ResourceSkipped,
                                                        "options entry exceeds decode budget",
                                                        None,
                                                    );
                                                    break;
                                                }
                                                entries.insert(key, v);
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    if !name.is_empty() {
                        if ctx
                            .admit_optional(
                                u64_from_index(size_of::<OptionsProvider>()),
                                1,
                                "skp options provider",
                            )
                            .is_err()
                        {
                            self.model.push_diagnostic(
                                DiagnosticKind::ResourceSkipped,
                                "options provider exceeds decode budget",
                                None,
                            );
                            continue;
                        }
                        self.model.options.push(OptionsProvider { name, entries });
                    }
                }
            }
        }
        Ok(())
    }

    fn parse_camera_wrapper(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<Option<Camera>, CodecError> {
        if !self.enter_tlv_depth(depth, "camera") {
            return Ok(None);
        }
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "camera") {
            if tag != TAG_CAMERA {
                continue;
            }
            let _d = ctx.enter_nested("skp camera")?;
            let mut cam = Camera {
                eye: [0.0; 3],
                target: [0.0; 3],
                up: [0.0, 0.0, 1.0],
                perspective: true,
                fov_deg: None,
                height: None,
                aspect_ratio: None,
                fov_is_height: None,
                clip_near: None,
                clip_far: None,
                is_2d: false,
                scale_2d: None,
                center_2d: None,
                image_width: None,
                description: None,
            };
            let mut c2x = None;
            let mut c2y = None;
            while let Some((ft, fval)) = self.next_tlv(&mut val, "camera fields") {
                let bytes = fval.window();
                match ft {
                    TAG_CAMERA_EYE => {
                        if let Some(v) = read_f64_array::<3>(bytes) {
                            cam.eye = v;
                        }
                    }
                    TAG_CAMERA_TARGET => {
                        if let Some(v) = read_f64_array::<3>(bytes) {
                            cam.target = v;
                        }
                    }
                    TAG_CAMERA_UP => {
                        if let Some(v) = read_f64_array::<3>(bytes) {
                            cam.up = v;
                        }
                    }
                    TAG_CAMERA_CLIP_NEAR => {
                        cam.clip_near = read_f64_array::<1>(bytes).map(|a| a[0]);
                    }
                    TAG_CAMERA_CLIP_FAR => cam.clip_far = read_f64_array::<1>(bytes).map(|a| a[0]),
                    TAG_CAMERA_PERSPECTIVE => {
                        cam.perspective = bytes.first().is_some_and(|&b| b != 0);
                    }
                    TAG_CAMERA_HEIGHT => cam.height = read_f64_array::<1>(bytes).map(|a| a[0]),
                    TAG_CAMERA_FOV => cam.fov_deg = read_f64_array::<1>(bytes).map(|a| a[0]),
                    TAG_CAMERA_ASPECT_RATIO => {
                        cam.aspect_ratio = read_f64_array::<1>(bytes).map(|a| a[0]);
                    }
                    TAG_CAMERA_FOV_IS_HEIGHT => {
                        cam.fov_is_height = bytes.first().map(|&b| b != 0);
                    }
                    TAG_CAMERA_DESCRIPTION => {
                        cam.description =
                            read_utf8_charged(ctx, bytes, &mut self.model, "skp camera desc")
                                .filter(|s| !s.is_empty());
                    }
                    TAG_CAMERA_IMAGE_WIDTH => {
                        cam.image_width = read_f64_array::<1>(bytes).map(|a| a[0]);
                    }
                    TAG_CAMERA_IS_2D => cam.is_2d = bytes.first().is_some_and(|&b| b != 0),
                    TAG_CAMERA_SCALE_2D => cam.scale_2d = read_f64_array::<1>(bytes).map(|a| a[0]),
                    TAG_CAMERA_CENTER_2D_X => c2x = read_f64_array::<1>(bytes).map(|a| a[0]),
                    TAG_CAMERA_CENTER_2D_Y => c2y = read_f64_array::<1>(bytes).map(|a| a[0]),
                    _ => {}
                }
            }
            if let (Some(x), Some(y)) = (c2x, c2y) {
                cam.center_2d = Some([x, y]);
            }
            return Ok(Some(cam));
        }
        Ok(None)
    }

    fn parse_axes_wrapper(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<Option<Axes>, CodecError> {
        if !self.enter_tlv_depth(depth, "axes") {
            return Ok(None);
        }
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "axes") {
            if tag != TAG_AXES_CONTAINER {
                continue;
            }
            let _d = ctx.enter_nested("skp axes")?;
            let mut axes = Axes {
                origin: [0.0; 3],
                x: [1.0, 0.0, 0.0],
                y: [0.0, 1.0, 0.0],
                z: [0.0, 0.0, 1.0],
            };
            while let Some((ft, fval)) = self.next_tlv(&mut val, "axes fields") {
                if let Some(v) = read_f64_array::<3>(fval.window()) {
                    match ft {
                        TAG_AXES_ORIGIN => axes.origin = v,
                        TAG_AXES_X => axes.x = v,
                        TAG_AXES_Y => axes.y = v,
                        TAG_AXES_Z => axes.z = v,
                        _ => {}
                    }
                }
            }
            return Ok(Some(axes));
        }
        Ok(None)
    }

    fn parse_shadows_wrapper(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<Option<ShadowInfo>, CodecError> {
        if !self.enter_tlv_depth(depth, "shadows") {
            return Ok(None);
        }
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "shadows") {
            if tag != TAG_SHADOW_CONTAINER {
                continue;
            }
            let _d = ctx.enter_nested("skp shadows")?;
            let mut info = ShadowInfo::default();
            while let Some((ft, fval)) = self.next_tlv(&mut val, "shadow fields") {
                let bytes = fval.window();
                match ft {
                    TAG_SHADOW_TIME => info.shadow_time = read_u32_exact(bytes),
                    TAG_SHADOW_DST => info.daylight_savings = bytes.first().map(|&b| b != 0),
                    TAG_SHADOW_CITY => {
                        info.city =
                            read_utf8_charged(ctx, bytes, &mut self.model, "skp shadow city")
                                .filter(|s| !s.is_empty());
                    }
                    TAG_SHADOW_COUNTRY => {
                        info.country =
                            read_utf8_charged(ctx, bytes, &mut self.model, "skp shadow country")
                                .filter(|s| !s.is_empty());
                    }
                    TAG_SHADOW_LONGITUDE => {
                        info.longitude = read_f64_array::<1>(bytes).map(|a| a[0]);
                    }
                    TAG_SHADOW_LATITUDE => info.latitude = read_f64_array::<1>(bytes).map(|a| a[0]),
                    TAG_SHADOW_TZ_OFFSET => {
                        info.tz_offset_hours = read_f64_array::<1>(bytes).map(|a| a[0]);
                    }
                    TAG_SHADOW_NORTH_VEC => {
                        if let Some(v) = read_f64_array::<3>(bytes) {
                            info.north_vector = Some(v);
                            let mut deg = libm::atan2(v[0], v[1]).to_degrees();
                            if deg < 0.0 {
                                deg += 360.0;
                            }
                            info.north_angle_deg = Some(deg);
                        }
                    }
                    TAG_SHADOW_DISPLAY => info.display_shadows = bytes.first().map(|&b| b != 0),
                    TAG_SHADOW_DISPLAY_NORTH => {
                        info.display_north = bytes.first().map(|&b| b != 0);
                    }
                    TAG_SHADOW_ON_ALL_FACES => {
                        info.display_on_all_faces = bytes.first().map(|&b| b != 0);
                    }
                    TAG_SHADOW_ON_GROUND => {
                        info.display_on_ground_plane = bytes.first().map(|&b| b != 0);
                    }
                    TAG_SHADOW_EDGES_CAST => {
                        info.edges_cast_shadows = bytes.first().map(|&b| b != 0);
                    }
                    TAG_SHADOW_LIGHT => info.light = read_u32_exact(bytes),
                    TAG_SHADOW_DARK => info.dark = read_u32_exact(bytes),
                    TAG_SHADOW_SUN_SHADING => {
                        info.use_sun_for_all_shading = bytes.first().map(|&b| b != 0);
                    }
                    _ => {}
                }
            }
            return Ok(Some(info));
        }
        Ok(None)
    }

    fn parse_rendering_wrapper(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<Option<RenderingOptions>, CodecError> {
        if !self.enter_tlv_depth(depth, "rendering options") {
            return Ok(None);
        }
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "rendering") {
            if tag != TAG_RO_CONTAINER {
                continue;
            }
            let _d = ctx.enter_nested("skp rendering options")?;
            let mut ro = RenderingOptions::default();
            while let Some((ft, fval)) = self.next_tlv(&mut val, "rendering fields") {
                let bytes = fval.window();
                match ft {
                    TAG_RO_RENDER_MODE => ro.render_mode = read_u32_exact(bytes),
                    TAG_RO_EDGE_DISPLAY_MODE => ro.edge_display_mode = read_u32_exact(bytes),
                    TAG_RO_DISPLAY_COLOR_BY_LAYER => {
                        ro.display_color_by_layer = bytes.first().map(|&b| b != 0);
                    }
                    TAG_RO_EDGE_COLOR_MODE => ro.edge_color_mode = read_u32_exact(bytes),
                    TAG_RO_BACKGROUND_COLOR => {
                        ro.background_color = read_u32_exact(bytes).map(unpack_abgr_u32);
                    }
                    TAG_RO_FACE_FRONT_COLOR => {
                        ro.face_front_color = read_u32_exact(bytes).map(unpack_abgr_u32);
                    }
                    TAG_RO_FACE_BACK_COLOR => {
                        ro.face_back_color = read_u32_exact(bytes).map(unpack_abgr_u32);
                    }
                    TAG_RO_DISPLAY_FOG => ro.display_fog = bytes.first().map(|&b| b != 0),
                    TAG_RO_FOG_COLOR => ro.fog_color = read_u32_exact(bytes).map(unpack_abgr_u32),
                    TAG_RO_SKY_COLOR => ro.sky_color = read_u32_exact(bytes).map(unpack_abgr_u32),
                    TAG_RO_HORIZON_COLOR => {
                        ro.horizon_color = read_u32_exact(bytes).map(unpack_abgr_u32);
                    }
                    TAG_RO_GROUND_COLOR => {
                        ro.ground_color = read_u32_exact(bytes).map(unpack_abgr_u32);
                    }
                    TAG_RO_DRAW_HIDDEN_GEOMETRY => {
                        ro.draw_hidden_geometry = bytes.first().map(|&b| b != 0);
                    }
                    TAG_RO_DRAW_HIDDEN_OBJECTS => {
                        ro.draw_hidden_objects = bytes.first().map(|&b| b != 0);
                    }
                    other => {
                        if !self.note_unmapped_ro(other) {
                            break;
                        }
                    }
                }
            }
            return Ok(Some(ro));
        }
        Ok(None)
    }

    fn parse_styles_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "styles") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp styles")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "styles") {
            if tag != TAG_STYLE_MGR {
                continue;
            }
            while let Some((st, sval)) = self.next_tlv(&mut val, "style mgr") {
                match st {
                    TAG_STYLE_LIST => {
                        let mut list = sval;
                        while let Some((et, eval)) = self.next_tlv(&mut list, "style list") {
                            if et == TAG_STYLE {
                                self.parse_style(ctx, eval, depth + 3)?;
                            }
                        }
                    }
                    TAG_STYLE_SELECTED => {
                        self.pending_selected_style = read_var_le_u64(sval.window());
                    }
                    TAG_STYLE_WORKING => {
                        let mut wrap = sval;
                        while let Some((wt, mut wval)) = self.next_tlv(&mut wrap, "style working") {
                            if wt == TAG_STYLE {
                                while let Some((ft, fval)) =
                                    self.next_tlv(&mut wval, "style working body")
                                {
                                    if ft == TAG_STYLE_NAME {
                                        if let Some(s) = read_utf8_charged(
                                            ctx,
                                            fval.window(),
                                            &mut self.model,
                                            "skp working style name",
                                        ) {
                                            if !s.is_empty() {
                                                self.working_style_name = Some(s);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    // Editor dirty flag (`style_changed`), omitted without loss.
                    0x697C => {}
                    other => {
                        if !self.note_unmapped("sty_sec", other) {
                            break;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn parse_style(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "style") {
            return Ok(());
        }
        let mut eid = 0_u64;
        let mut guid = None;
        let mut path = None;
        let mut name = String::new();
        let mut description = String::new();
        while let Some((tag, val)) = self.next_tlv(&mut payload, "style") {
            let bytes = val.window();
            match tag {
                TAG_ENTITY_BASE => eid = self.parse_entity_base(ctx, val, depth + 1, None)?.0,
                TAG_STYLE_GUID => guid = read_guid_16(bytes),
                TAG_STYLE_PATH => {
                    path = read_utf8_charged(ctx, bytes, &mut self.model, "skp style path")
                        .filter(|s| !s.is_empty());
                }
                TAG_STYLE_NAME => {
                    if let Some(s) =
                        read_utf8_charged(ctx, bytes, &mut self.model, "skp style name")
                    {
                        name = s;
                    }
                }
                TAG_STYLE_DESC => {
                    if let Some(s) =
                        read_utf8_charged(ctx, bytes, &mut self.model, "skp style desc")
                    {
                        description = s;
                    }
                }
                _ => {}
            }
        }
        if ctx
            .admit_optional(u64_from_index(size_of::<Style>()), 1, "skp style")
            .is_err()
        {
            self.model.push_diagnostic(
                DiagnosticKind::ResourceSkipped,
                "style exceeds decode budget",
                (eid != 0).then_some(eid),
            );
            return Ok(());
        }
        if let Some(idx) = StyleIdx::from_usize(self.model.styles.len()) {
            self.model.styles.push(Style {
                entity_id: eid,
                persistent_id: NonZeroU64::new(eid),
                guid,
                name,
                description,
                path,
                member_path: None,
                xml: None,
                properties: BTreeMap::new(),
            });
            if eid != 0 {
                self.model.index_entity(eid, EntityRef::Style(idx));
            }
        }
        Ok(())
    }

    fn parse_pages_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "pages") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp pages")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "pages") {
            if tag != TAG_PAGE_LIST {
                continue;
            }
            while let Some((lt, mut items)) = self.next_tlv(&mut val, "page list") {
                match lt {
                    TAG_PAGE_ITEMS => {
                        while let Some((pt, pval)) = self.next_tlv(&mut items, "pages") {
                            if pt == TAG_PAGE {
                                self.parse_page(ctx, pval, depth + 3)?;
                            }
                        }
                    }
                    TAG_PAGE_ACTIVE => {
                        self.pending_active_scene = read_var_le_u64(items.window());
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn parse_page(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "page") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp page")?;
        let mut eid = 0_u64;
        let mut attr_dicts = Span::EMPTY;
        let mut name = String::new();
        let mut name_fallback = String::new();
        let mut description = String::new();
        let mut flags = 0_u32;
        let mut camera = None;
        let mut shadows = None;
        let mut rendering_options = None;
        let mut axes = None;
        let mut style_id = None;
        let mut hidden_layer_ids = Vec::new();
        let mut hidden_entity_ids = Vec::new();
        let mut active_section_id = None;
        let mut include_in_animation = true;
        let mut transition_time = None;
        let mut delay_time = None;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "page") {
            let bytes = val.window();
            match tag {
                TAG_PAGE_BASE => {
                    while let Some((bt, bval)) = self.next_tlv(&mut val, "page base") {
                        match bt {
                            TAG_ENTITY_BASE => {
                                let (id, attrs) =
                                    self.parse_entity_base(ctx, bval, depth + 2, None)?;
                                eid = id;
                                attr_dicts = attrs;
                            }
                            TAG_PAGE_BASE_NAME => {
                                if let Some(s) = read_utf8_charged(
                                    ctx,
                                    bval.window(),
                                    &mut self.model,
                                    "skp scene name",
                                ) {
                                    name = s;
                                }
                            }
                            TAG_PAGE_BASE_DESC => {
                                if let Some(s) = read_utf8_charged(
                                    ctx,
                                    bval.window(),
                                    &mut self.model,
                                    "skp scene desc",
                                ) {
                                    description = s;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                TAG_PAGE_FLAGS => flags = read_u32_exact(bytes).unwrap_or(0),
                TAG_PAGE_CAMERA => camera = self.parse_camera_wrapper(ctx, val, depth + 1)?,
                TAG_PAGE_HIDDEN_LAYERS => {
                    hidden_layer_ids = read_len_prefixed_id_list_charged(
                        ctx,
                        bytes,
                        &mut self.model,
                        "page hidden layers",
                    );
                }
                TAG_PAGE_STYLE => style_id = read_var_le_u64(bytes),
                TAG_PAGE_RENDERING => {
                    rendering_options = self.parse_rendering_wrapper(ctx, val, depth + 1)?;
                }
                TAG_PAGE_SHADOWS => shadows = self.parse_shadows_wrapper(ctx, val, depth + 1)?,
                TAG_PAGE_AXES => axes = self.parse_axes_wrapper(ctx, val, depth + 1)?,
                TAG_PAGE_HIDDEN_ENTITIES => {
                    hidden_entity_ids = read_len_prefixed_id_list_charged(
                        ctx,
                        bytes,
                        &mut self.model,
                        "page hidden entities",
                    );
                }
                TAG_PAGE_ANIMATION => {
                    include_in_animation = bytes.first().is_some_and(|&b| b != 0);
                }
                TAG_PAGE_NAME_FALLBACK => {
                    if let Some(s) =
                        read_utf8_charged(ctx, bytes, &mut self.model, "skp scene fallback name")
                    {
                        name_fallback = s;
                    }
                }
                TAG_PAGE_ACTIVE_SECTIONS => {
                    active_section_id = read_len_prefixed_id_list_charged(
                        ctx,
                        bytes,
                        &mut self.model,
                        "page active sections",
                    )
                    .into_iter()
                    .next();
                }
                TAG_PAGE_TRANSITION => transition_time = read_f64_array::<1>(bytes).map(|a| a[0]),
                TAG_PAGE_DELAY => delay_time = read_f64_array::<1>(bytes).map(|a| a[0]),
                0x7158 | 0x715C => {}
                0x7159 => {
                    if !bytes.is_empty() && !self.note_unmapped("page", tag) {
                        break;
                    }
                }
                0x7156 | 0x7157 | 0x715A | 0x715B => {
                    if !self.note_unmapped("page", tag) {
                        break;
                    }
                }
                other => {
                    if !self.note_unmapped("page", other) {
                        break;
                    }
                }
            }
        }
        if name.is_empty() {
            name = name_fallback;
        }
        if ctx
            .admit_optional(u64_from_index(size_of::<Scene>()), 1, "skp scene")
            .is_err()
        {
            self.model.push_diagnostic(
                DiagnosticKind::ResourceSkipped,
                "scene exceeds decode budget",
                (eid != 0).then_some(eid),
            );
            return Ok(());
        }
        if let Some(idx) = SceneIdx::from_usize(self.model.scenes.len()) {
            self.model.scenes.push(Scene {
                entity_id: eid,
                persistent_id: NonZeroU64::new(eid),
                name,
                description,
                flags,
                camera,
                shadows,
                rendering_options,
                axes,
                style: None,
                hidden_layer_ids,
                hidden_entity_ids,
                active_section_id,
                include_in_animation,
                transition_time,
                delay_time,
                attr_dicts,
            });
            if eid != 0 {
                self.model.index_entity(eid, EntityRef::Scene(idx));
            }
            self.pending_scenes.push(PendingSceneRefs {
                scene: idx,
                style_id,
            });
        }
        Ok(())
    }

    fn resolve_layer(&self, id: Option<u64>) -> Option<LayerIdx> {
        let id = id?;
        match self.model.entity(id) {
            Some(EntityRef::Layer(idx)) => Some(idx),
            _ => None,
        }
    }

    fn resolve_material(&self, id: Option<u64>) -> Option<MaterialIdx> {
        let id = id?;
        match self.model.entity(id) {
            Some(EntityRef::Material(idx)) => Some(idx),
            _ => None,
        }
    }

    fn resolve_font(&self, id: Option<u64>) -> Option<FontIdx> {
        let id = id?;
        match self.model.entity(id) {
            Some(EntityRef::Font(idx)) => Some(idx),
            _ => None,
        }
    }

    fn resolve_all_refs(&mut self) {
        // 1. Curves (allocate slots first so edges can link their CurveIdx).
        let mut def_curve_maps: Vec<HashMap<u64, crate::model::CurveIdx>> =
            vec![HashMap::new(); self.model.definitions.len()];
        let pending_curves = std::mem::take(&mut self.pending_curves);
        let mut curve_edge_buckets: Vec<Vec<Vec<EdgeIdx>>> =
            vec![Vec::new(); self.model.definitions.len()];
        let mut curve_slot_to_cidx: Vec<Option<(usize, crate::model::CurveIdx)>> =
            Vec::with_capacity(pending_curves.len());
        for pc in &pending_curves {
            let def = &mut self.model.definitions[pc.def.index()];
            let Some(cidx) = crate::model::CurveIdx::from_usize(def.curves.len()) else {
                curve_slot_to_cidx.push(None);
                continue;
            };
            def.curves.push(Curve {
                entity_id: pc.entity_id,
                persistent_id: NonZeroU64::new(pc.entity_id),
                kind: pc.kind,
                edges: Span::EMPTY,
                first_edge: None,
                last_edge: None,
                edge_count: pc.edge_count,
                closed: false,
                arc: pc.arc,
                attr_dicts: pc.attr_dicts,
            });
            curve_edge_buckets[pc.def.index()].push(Vec::new());
            curve_slot_to_cidx.push(Some((pc.def.index(), cidx)));
            if pc.entity_id != 0 {
                def_curve_maps[pc.def.index()].insert(pc.entity_id, cidx);
                self.model
                    .index_entity(pc.entity_id, EntityRef::Curve(pc.def, cidx));
            }
        }

        // 2. Edges.
        let mut def_edge_maps: Vec<HashMap<u64, EdgeIdx>> =
            vec![HashMap::new(); self.model.definitions.len()];
        let pending_edges = std::mem::take(&mut self.pending_edges);
        for pe in pending_edges {
            let vmap = &self.def_vertices[pe.def.index()];
            let (Some(start_id), Some(end_id)) = (pe.start_vid, pe.end_vid) else {
                self.model.push_diagnostic(
                    DiagnosticKind::MalformedRecord,
                    "edge missing vertex endpoint reference",
                    (pe.entity_id != 0).then_some(pe.entity_id),
                );
                continue;
            };
            let (Some(&start), Some(&end)) = (vmap.get(&start_id), vmap.get(&end_id)) else {
                self.model.push_diagnostic(
                    DiagnosticKind::DanglingReference,
                    "edge references missing vertex",
                    (pe.entity_id != 0).then_some(pe.entity_id),
                );
                continue;
            };
            let curve = pe
                .curve_id
                .and_then(|cid| def_curve_maps[pe.def.index()].get(&cid).copied());
            let material = self.resolve_material(pe.mat_id);
            let layer = self.resolve_layer(pe.layer_id);
            let def = &mut self.model.definitions[pe.def.index()];
            let Some(eidx) = EdgeIdx::from_usize(def.edges.len()) else {
                continue;
            };
            def.edges.push(Edge {
                entity_id: pe.entity_id,
                persistent_id: NonZeroU64::new(pe.entity_id),
                start,
                end,
                curve,
                material,
                layer,
                flags: pe.flags,
                attr_dicts: pe.attr_dicts,
            });
            if let Some(cidx) = curve {
                curve_edge_buckets[pe.def.index()][cidx.index()].push(eidx);
            }
            if pe.entity_id != 0 {
                def_edge_maps[pe.def.index()].insert(pe.entity_id, eidx);
                self.model
                    .index_entity(pe.entity_id, EntityRef::Edge(pe.def, eidx));
            }
        }

        // Populate curve edge spans and closed flags.
        for (pc, mapped) in pending_curves.iter().zip(curve_slot_to_cidx) {
            let Some((di, cidx)) = mapped else {
                continue;
            };
            let def = &mut self.model.definitions[di];
            let bucket = &curve_edge_buckets[di][cidx.index()];
            let span_start = def.curve_edges.len();
            def.curve_edges.extend_from_slice(bucket);
            let span = Span::from_usize(span_start, bucket.len()).unwrap_or(Span::EMPTY);
            let first = pc
                .first_edge_id
                .and_then(|eid| def_edge_maps[di].get(&eid).copied())
                .or_else(|| bucket.first().copied());
            let last = pc
                .last_edge_id
                .and_then(|eid| def_edge_maps[di].get(&eid).copied())
                .or_else(|| bucket.last().copied());
            let closed = if bucket.len() == 1 {
                let edge = &def.edges[bucket[0].index()];
                edge.start == edge.end
            } else if bucket.len() == 2 {
                let e0 = &def.edges[bucket[0].index()];
                let e1 = &def.edges[bucket[1].index()];
                (e0.start == e1.start && e0.end == e1.end)
                    || (e0.start == e1.end && e0.end == e1.start)
            } else {
                matches!((first, last), (Some(f), Some(l)) if f != l && {
                    let fe = &def.edges[f.index()];
                    let le = &def.edges[l.index()];
                    fe.start == le.end || fe.start == le.start || fe.end == le.end || fe.end == le.start
                }) && {
                    let mut degree: HashMap<VertexIdx, usize> = HashMap::new();
                    for &eidx in bucket {
                        let edge = &def.edges[eidx.index()];
                        *degree.entry(edge.start).or_insert(0) += 1;
                        *degree.entry(edge.end).or_insert(0) += 1;
                    }
                    !degree.is_empty() && degree.values().all(|&d| d == 2)
                }
            };
            let c = &mut def.curves[cidx.index()];
            c.edges = span;
            c.first_edge = first;
            c.last_edge = last;
            c.closed = closed;
            if let Some(arc) = &mut c.arc {
                arc.num_segments = c.edge_count;
            }
        }

        // 3. Faces & loops.
        let pending_faces = std::mem::take(&mut self.pending_faces);
        for pf in pending_faces {
            let emap = &def_edge_maps[pf.def.index()];
            let front_material = self.resolve_material(pf.front_mat_id);
            let back_material = self.resolve_material(pf.back_mat_id);
            let layer = self.resolve_layer(pf.layer_id);
            let loop_start = self.model.definitions[pf.def.index()].loops.len();
            let mut loop_count = 0usize;
            let mut missing_outer = false;
            for (ordinal, raw_loop) in pf.loops.iter().enumerate() {
                let eu_start = self.model.definitions[pf.def.index()].edge_uses.len();
                let mut eu_count = 0usize;
                for use_rec in raw_loop {
                    let Some(&edge) = emap.get(&use_rec.edge_id) else {
                        self.model.push_diagnostic(
                            DiagnosticKind::DanglingReference,
                            "face loop references missing edge",
                            (pf.entity_id != 0).then_some(pf.entity_id),
                        );
                        continue;
                    };
                    let def = &mut self.model.definitions[pf.def.index()];
                    def.edge_uses.push(EdgeUse {
                        edge,
                        reversed: use_rec.reversed,
                    });
                    let Some(next) = eu_count.checked_add(1) else {
                        break;
                    };
                    eu_count = next;
                }
                if eu_count == 0 {
                    if ordinal == 0 {
                        missing_outer = true;
                        break;
                    }
                    continue;
                }
                let eu_span = Span::from_usize(eu_start, eu_count).unwrap_or(Span::EMPTY);
                let def = &mut self.model.definitions[pf.def.index()];
                def.loops.push(Loop {
                    edge_uses: eu_span,
                    is_outer: ordinal == 0,
                });
                let Some(next_loop) = loop_count.checked_add(1) else {
                    break;
                };
                loop_count = next_loop;
            }
            if missing_outer || loop_count == 0 {
                self.model.push_diagnostic(
                    DiagnosticKind::DanglingReference,
                    if missing_outer {
                        "face outer loop has no valid edges"
                    } else {
                        "face has no valid boundary loops"
                    },
                    (pf.entity_id != 0).then_some(pf.entity_id),
                );
                continue;
            }
            let loop_span = Span::from_usize(loop_start, loop_count).unwrap_or(Span::EMPTY);
            let def = &mut self.model.definitions[pf.def.index()];
            let [front_uv_opt, back_uv_opt] = pf.uv_mappings;
            let front_uv = front_uv_opt.and_then(|uv| {
                let idx = UvMappingIdx::from_usize(def.uv_mappings.len())?;
                def.uv_mappings.push(uv);
                Some(idx)
            });
            let back_uv = back_uv_opt.and_then(|uv| {
                let idx = UvMappingIdx::from_usize(def.uv_mappings.len())?;
                def.uv_mappings.push(uv);
                Some(idx)
            });
            let Some(fidx) = crate::model::FaceIdx::from_usize(def.faces.len()) else {
                continue;
            };
            def.faces.push(Face {
                entity_id: pf.entity_id,
                persistent_id: NonZeroU64::new(pf.entity_id),
                plane: pf.plane,
                loops: loop_span,
                front_material,
                back_material,
                front_uv,
                back_uv,
                layer,
                flags: pf.flags,
                attr_dicts: pf.attr_dicts,
            });
            if pf.entity_id != 0 {
                self.model
                    .index_entity(pf.entity_id, EntityRef::Face(pf.def, fidx));
            }
        }

        // 4. Instances.
        let pending_instances = std::mem::take(&mut self.pending_instances);
        for pi in pending_instances {
            let Some(EntityRef::Definition(def_idx)) = self.model.entity(pi.def_id) else {
                self.model.push_diagnostic(
                    DiagnosticKind::DanglingReference,
                    "instance references missing definition",
                    (pi.entity_id != 0).then_some(pi.entity_id),
                );
                continue;
            };
            let material = self.resolve_material(pi.mat_id);
            let layer = self.resolve_layer(pi.layer_id);
            let owner = &mut self.model.definitions[pi.owner.index()];
            let Some(iidx) = crate::model::InstanceIdx::from_usize(owner.instances.len()) else {
                continue;
            };
            owner.instances.push(Instance {
                entity_id: pi.entity_id,
                persistent_id: NonZeroU64::new(pi.entity_id),
                kind: pi.kind,
                definition: def_idx,
                raw_def_entity_id: Some(pi.def_id),
                transform: pi.transform,
                name: pi.name,
                guid: pi.guid,
                material,
                layer,
                flags: pi.flags,
                attr_dicts: pi.attr_dicts,
            });
            if pi.entity_id != 0 {
                self.model
                    .index_entity(pi.entity_id, EntityRef::Instance(pi.owner, iidx));
            }
        }

        // 5. Layers, scenes, annotations, styles, fonts.
        let pending_layers = std::mem::take(&mut self.pending_layers);
        for pl in pending_layers {
            let ls = pl.line_style_id.and_then(|id| match self.model.entity(id) {
                Some(EntityRef::LineStyle(idx)) => Some(idx),
                _ => None,
            });
            let layer = &mut self.model.layers[pl.layer.index()];
            layer.line_style = ls;
            layer.material = pl.material_idx;
        }
        let pending_folders = std::mem::take(&mut self.pending_layer_folders);
        for (fidx, layer_ids) in pending_folders {
            let mut resolved = Vec::with_capacity(layer_ids.len());
            for lid in layer_ids {
                if let Some(lidx) = self.resolve_layer(Some(lid)) {
                    if let Some(existing) = self.model.layers[lidx.index()].folder {
                        if existing != fidx {
                            self.model.push_diagnostic(
                                DiagnosticKind::MalformedRecord,
                                format!("layer {lid} assigned to multiple folders; keeping first"),
                                Some(self.model.layer_folders[fidx.index()].entity_id),
                            );
                        }
                        continue;
                    }
                    resolved.push(lidx);
                    self.model.layers[lidx.index()].folder = Some(fidx);
                } else {
                    self.model.push_diagnostic(
                        DiagnosticKind::DanglingReference,
                        format!("layer folder references missing layer {lid}"),
                        Some(self.model.layer_folders[fidx.index()].entity_id),
                    );
                }
            }
            self.model.layer_folders[fidx.index()].layers = resolved;
        }
        self.model.active_layer = self.resolve_layer(self.pending_active_layer);
        self.model.active_scene =
            self.pending_active_scene
                .and_then(|id| match self.model.entity(id) {
                    Some(EntityRef::Scene(idx)) => Some(idx),
                    _ => None,
                });
        self.model.selected_style =
            self.pending_selected_style
                .and_then(|id| match self.model.entity(id) {
                    Some(EntityRef::Style(idx)) => Some(idx),
                    _ => None,
                });
        let pending_scenes = std::mem::take(&mut self.pending_scenes);
        for ps in pending_scenes {
            let sty = ps.style_id.and_then(|id| match self.model.entity(id) {
                Some(EntityRef::Style(idx)) => Some(idx),
                _ => None,
            });
            self.model.scenes[ps.scene.index()].style = sty;
        }
        let pending_texts = std::mem::take(&mut self.pending_texts);
        for pt in pending_texts {
            let font = self.resolve_font(pt.font_id);
            let mat = self.resolve_material(pt.mat_id);
            let layer = self.resolve_layer(pt.layer_id);
            let text = &mut self.model.definitions[pt.def.index()].texts[pt.idx];
            text.font = font;
            text.material = mat;
            text.layer = layer;
        }
        let pending_dims = std::mem::take(&mut self.pending_dims);
        for pd in pending_dims {
            let font = self.resolve_font(pd.font_id);
            let mat = self.resolve_material(pd.mat_id);
            let layer = self.resolve_layer(pd.layer_id);
            let dim = &mut self.model.definitions[pd.def.index()].dimensions[pd.idx];
            dim.font = font;
            dim.material = mat;
            dim.layer = layer;
        }
        let pending_guides = std::mem::take(&mut self.pending_guides);
        for pg in pending_guides {
            let layer = self.resolve_layer(pg.layer_id);
            let def = &mut self.model.definitions[pg.def.index()];
            if pg.is_line {
                def.guide_lines[pg.idx].layer = layer;
            } else {
                def.guide_points[pg.idx].layer = layer;
            }
        }
        let pending_sections = std::mem::take(&mut self.pending_sections);
        for ps in pending_sections {
            let layer = self.resolve_layer(ps.layer_id);
            self.model.definitions[ps.def.index()].section_planes[ps.idx].layer = layer;
        }
        let active_secs = std::mem::take(&mut self.pending_active_sections);
        for (def_idx, sec_id) in active_secs {
            if let Some(EntityRef::SectionPlane(sd, sidx)) = self.model.entity(sec_id) {
                if sd == def_idx {
                    let def = &mut self.model.definitions[def_idx.index()];
                    def.active_section_plane = Some(sidx);
                    def.section_planes[sidx.index()].active = true;
                }
            }
        }
        let text_style_font = self.resolve_font(self.pending_text_style_font);
        if let Some(style) = &mut self.model.text_style {
            style.font = text_style_font;
        }
        let dim_style_font = self.resolve_font(self.pending_dim_style_font);
        if let Some(style) = &mut self.model.dim_style {
            style.font = dim_style_font;
        }
    }

    /// Iterative 3-color DFS removing any instance back-edge that forms a
    /// component cycle.
    fn eliminate_definition_cycles(&mut self) {
        let count = self.model.definitions.len();
        let mut color = vec![0_u8; self.model.definitions.len()];
        let mut drop_edges: Vec<(usize, usize)> = Vec::new();
        for start in 0..count {
            if color[start] != 0 {
                continue;
            }
            let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
            color[start] = 1;
            while let Some((node, next_i)) = stack.pop() {
                let len = self.model.definitions[node].instances.len();
                if next_i >= len {
                    color[node] = 2;
                    continue;
                }
                stack.push((node, next_i + 1));
                let target = self.model.definitions[node].instances[next_i]
                    .definition
                    .index();
                if color[target] == 1 {
                    let eid = self.model.definitions[node].instances[next_i].entity_id;
                    drop_edges.push((node, next_i));
                    self.model.push_diagnostic(
                        DiagnosticKind::CycleSkipped,
                        "component definition reference cycle skipped",
                        (eid != 0).then_some(eid),
                    );
                } else if color[target] == 0 {
                    color[target] = 1;
                    stack.push((target, 0));
                }
            }
        }
        let mut drop_by_node: HashMap<usize, Vec<usize>> = HashMap::new();
        for (node, inst_idx) in drop_edges {
            drop_by_node.entry(node).or_default().push(inst_idx);
        }
        for (node, indices) in drop_by_node {
            let insts = &mut self.model.definitions[node].instances;
            let mut drop_flags = vec![false; insts.len()];
            for idx in indices {
                if let Some(flag) = drop_flags.get_mut(idx) {
                    *flag = true;
                }
            }
            let mut i = 0_usize;
            insts.retain(|_| {
                let keep = !drop_flags[i];
                i += 1;
                keep
            });
        }
    }
}

// ---------------------------------------------------------------------------
// Material & style XML parsing
// ---------------------------------------------------------------------------

fn read_archive_xml(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    name: &str,
    model: &mut SkpModel,
) -> Option<String> {
    let bytes = match open_optional_member(ctx, snapshot, name, MAX_XML_BYTES, false, true) {
        Ok(bytes) => bytes,
        Err(MemberOpenError::Rejected(reason) | MemberOpenError::OverBudget(reason)) => {
            model.push_diagnostic(DiagnosticKind::XmlError, reason, None);
            return None;
        }
    };
    let Ok(text) = std::str::from_utf8(bytes.as_slice()) else {
        model.push_diagnostic(
            DiagnosticKind::XmlError,
            format!("`{name}` is not valid UTF-8"),
            None,
        );
        return None;
    };
    if ctx
        .admit_optional(u64_from_index(text.len()), 0, "skp xml text")
        .is_err()
    {
        model.push_diagnostic(
            DiagnosticKind::XmlError,
            format!("`{name}` exceeds remaining retained-byte allowance"),
            None,
        );
        return None;
    }
    Some(text.to_owned())
}

enum CachedTexture {
    Loaded(Option<String>),
    OverBudget,
    Failed,
}

enum LoadedTexture {
    Bytes(Vec<u8>, Option<String>),
    Reused(Option<String>),
    Missing,
}

fn read_texture_bytes(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    member_path: &str,
    texture_count: &mut usize,
    tex_cache: &mut HashMap<String, CachedTexture>,
    model: &mut SkpModel,
) -> LoadedTexture {
    if let Some(cached) = tex_cache.get(member_path) {
        return match cached {
            CachedTexture::Loaded(mime) => LoadedTexture::Reused(mime.clone()),
            CachedTexture::OverBudget | CachedTexture::Failed => LoadedTexture::Missing,
        };
    }
    if *texture_count >= MAX_TEXTURE_MEMBERS {
        if *texture_count == MAX_TEXTURE_MEMBERS {
            model.push_diagnostic(
                DiagnosticKind::TextureError,
                format!("texture member cap of {MAX_TEXTURE_MEMBERS} reached"),
                None,
            );
            *texture_count = MAX_TEXTURE_MEMBERS + 1;
        }
        return LoadedTexture::Missing;
    }
    if MemberPath::of(member_path) != MemberPath::File {
        model.push_diagnostic(
            DiagnosticKind::TextureError,
            format!("texture member path `{member_path}` is invalid"),
            None,
        );
        tex_cache.insert(member_path.to_owned(), CachedTexture::Failed);
        return LoadedTexture::Missing;
    }
    if let Some(next) = texture_count.checked_add(1) {
        *texture_count = next;
    }
    let payload =
        match open_optional_member(ctx, snapshot, member_path, MAX_TEXTURE_BYTES, true, true) {
            Ok(bytes) => bytes,
            Err(MemberOpenError::Rejected(reason) | MemberOpenError::OverBudget(reason)) => {
                model.push_diagnostic(DiagnosticKind::TextureError, reason, None);
                tex_cache.insert(member_path.to_owned(), CachedTexture::Failed);
                return LoadedTexture::Missing;
            }
        };
    let bytes = payload.as_slice();
    if ctx
        .admit_optional(u64_from_index(bytes.len()), 0, "skp material texture")
        .is_err()
    {
        model.over_budget_textures.push(member_path.to_owned());
        tex_cache.insert(member_path.to_owned(), CachedTexture::OverBudget);
        return LoadedTexture::Missing;
    }
    model.charged_texture_members.insert(member_path.to_owned());
    let mime = sniff_image_mime(bytes)
        .or_else(|| image_media_type(member_path))
        .map(str::to_owned);
    tex_cache.insert(member_path.to_owned(), CachedTexture::Loaded(mime.clone()));
    LoadedTexture::Bytes(bytes.to_vec(), mime)
}

struct TextureSpec<'a> {
    folder: &'a str,
    rel_path: Option<&'a str>,
    filename: Option<&'a str>,
    width_inches: Option<f64>,
    height_inches: Option<f64>,
}

fn load_material_texture(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    spec: &TextureSpec<'_>,
    texture_count: &mut usize,
    tex_cache: &mut HashMap<String, CachedTexture>,
    model: &mut SkpModel,
) -> Texture {
    let member_path = spec
        .rel_path
        .map(|rel| rel.strip_prefix("./").unwrap_or(rel))
        .or(spec.filename)
        .map(|file| {
            if file.starts_with("materials/") {
                file.to_owned()
            } else {
                format!("materials/{}/{file}", spec.folder)
            }
        });
    let (image_bytes, mime) = if let Some(ref mp) = member_path {
        match read_texture_bytes(ctx, snapshot, mp, texture_count, tex_cache, model) {
            LoadedTexture::Bytes(bytes, mime) => (Some(bytes), mime),
            LoadedTexture::Reused(mime) => (None, mime),
            LoadedTexture::Missing => (None, None),
        }
    } else {
        (None, None)
    };
    let filename = spec.filename.and_then(|s| {
        if ctx
            .admit_optional(u64_from_index(s.len()), 0, "skp texture filename")
            .is_ok()
        {
            Some(s.to_owned())
        } else {
            None
        }
    });
    Texture {
        filename,
        member_path,
        width_inches: spec.width_inches,
        height_inches: spec.height_inches,
        color_mode: None,
        mime,
        image_bytes,
    }
}

fn parse_material_xml_doc(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    folder: &str,
    xml: &str,
    texture_count: &mut usize,
    tex_cache: &mut HashMap<String, CachedTexture>,
    model: &mut SkpModel,
) -> Option<ParsedMaterialXml> {
    let doc = match roxmltree::Document::parse(xml) {
        Ok(doc) => doc,
        Err(error) => {
            model.push_diagnostic(
                DiagnosticKind::XmlError,
                format!("material XML parse failed: {error}"),
                None,
            );
            return None;
        }
    };
    let mat_el = doc
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name() == "material")?;
    let display_name = mat_el
        .attribute("name")
        .and_then(|s| read_utf8_charged(ctx, s.as_bytes(), model, "skp material display name"));
    let red = mat_el
        .attribute("colorRed")
        .and_then(|v| v.parse::<u8>().ok());
    let green = mat_el
        .attribute("colorGreen")
        .and_then(|v| v.parse::<u8>().ok());
    let blue = mat_el
        .attribute("colorBlue")
        .and_then(|v| v.parse::<u8>().ok());
    let raw_trans = mat_el
        .attribute("trans")
        .and_then(|v| v.parse::<f64>().ok());
    let use_alpha = mat_el.attribute("useTrans").is_some_and(|v| v == "1");
    let opacity = crate::model::opacity_from_transparency(use_alpha, raw_trans);
    let alpha = Some(opacity);
    let alpha_byte = cadmpeg_core::convert::unit_f64_to_u8(opacity);
    let color = match (red, green, blue) {
        (Some(r), Some(g), Some(b)) => Some(Rgba {
            r,
            g,
            b,
            a: alpha_byte,
        }),
        _ => None,
    };
    let material_type = mat_el.attribute("type").and_then(|v| v.parse::<u32>().ok());
    let colorize_type = mat_el
        .attribute("colorizeType")
        .and_then(|v| v.parse::<u32>().ok());
    let colorized = material_type == Some(2);

    let mut texture: Option<Texture> = None;
    let mut avg_color: Option<Rgba> = None;
    if let Some(tex_el) = mat_el
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "texture")
    {
        avg_color = tex_el
            .attribute("avgColor")
            .and_then(|v| v.parse::<u32>().ok())
            .map(unpack_abgr_u32);
        let filename = tex_el.attribute("textureFilename");
        let width_inches = tex_el
            .attribute("xScale")
            .and_then(|v| v.parse::<f64>().ok());
        let height_inches = tex_el
            .attribute("yScale")
            .and_then(|v| v.parse::<f64>().ok());
        let img_rel = tex_el
            .descendants()
            .find(|n| n.is_element() && n.tag_name().name() == "image")
            .and_then(|n| n.attribute("path").or_else(|| n.attribute("file_name")));
        texture = Some(load_material_texture(
            ctx,
            snapshot,
            &TextureSpec {
                folder,
                rel_path: img_rel,
                filename,
                width_inches,
                height_inches,
            },
            texture_count,
            tex_cache,
            model,
        ));
    }

    let pbr = if let Some(el) = mat_el
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "pbrMR")
    {
        let child_text = |name: &str| {
            el.children()
                .find(|n| n.is_element() && n.tag_name().name() == name)
                .and_then(|n| n.text())
                .map(str::trim)
        };
        let pbr_x_scale = el.attribute("xScale").and_then(|v| v.parse::<f64>().ok());
        let pbr_y_scale = el.attribute("yScale").and_then(|v| v.parse::<f64>().ok());
        let mut read_pbr_tex = |tag_name: &str| -> Option<Texture> {
            let tex_el = el
                .children()
                .find(|n| n.is_element() && n.tag_name().name() == tag_name)?;
            let filename = tex_el
                .attribute("file_name")
                .or_else(|| tex_el.attribute("path"));
            let rel = tex_el
                .attribute("path")
                .or_else(|| tex_el.attribute("file_name"));
            Some(load_material_texture(
                ctx,
                snapshot,
                &TextureSpec {
                    folder,
                    rel_path: rel,
                    filename,
                    width_inches: pbr_x_scale,
                    height_inches: pbr_y_scale,
                },
                texture_count,
                tex_cache,
                model,
            ))
        };
        let metallic_texture = read_pbr_tex("metallic_texture");
        let roughness_texture = read_pbr_tex("roughness_texture");
        let normal_texture = read_pbr_tex("normal_texture");
        let ao_texture = read_pbr_tex("occlusion_texture");
        Some(PbrProperties {
            metallic_enabled: child_text("enable_metalness").map(|v| v == "1"),
            metallic_factor: child_text("metallicFactor").and_then(|v| v.parse().ok()),
            metallic_texture,
            roughness_enabled: child_text("enable_roughness").map(|v| v == "1"),
            roughness_factor: child_text("roughnessFactor").and_then(|v| v.parse().ok()),
            roughness_texture,
            normal_enabled: child_text("enable_normal").map(|v| v == "1"),
            normal_scale: child_text("normalScale").and_then(|v| v.parse().ok()),
            normal_style: child_text("normalMapStyle").and_then(|v| v.parse().ok()),
            normal_texture,
            ao_enabled: child_text("enable_occlusion").map(|v| v == "1"),
            ao_strength: child_text("occlusionStrength").and_then(|v| v.parse().ok()),
            ao_texture,
        })
    } else {
        None
    };

    let xml_budget = WorkBudget::new(MAX_XML_NODES);
    let mut xml_capped = false;
    let mut attr_dicts: Vec<(String, Vec<(String, AttrValue)>)> = Vec::new();
    if let Some(dicts_el) = mat_el
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "AttributeDictionaries")
    {
        for dict_el in dicts_el
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "AttributeDictionary")
        {
            if !xml_budget.charge() {
                xml_capped = true;
                break;
            }
            let Some(dname) = dict_el.attribute("name") else {
                continue;
            };
            let Some(dname_owned) =
                read_utf8_charged(ctx, dname.as_bytes(), model, "skp xml attr dict name")
            else {
                break;
            };
            let mut entries = Vec::new();
            for attr_el in dict_el
                .children()
                .filter(|n| n.is_element() && n.tag_name().name() == "Attribute")
            {
                if !xml_budget.charge() {
                    xml_capped = true;
                    break;
                }
                let Some(key) = attr_el.attribute("key") else {
                    continue;
                };
                let Some(key_owned) =
                    read_utf8_charged(ctx, key.as_bytes(), model, "skp xml attr key")
                else {
                    break;
                };
                let value =
                    parse_xml_attr_value(ctx, attr_el, 0, &xml_budget, &mut xml_capped, model);
                if ctx
                    .admit_optional(
                        u64_from_index(size_of::<AttrEntry>()),
                        1,
                        "skp xml attr entry",
                    )
                    .is_err()
                {
                    model.push_diagnostic(
                        DiagnosticKind::ResourceSkipped,
                        "XML attribute entry exceeds decode budget",
                        None,
                    );
                    break;
                }
                entries.push((key_owned, value));
            }
            if ctx
                .admit_optional(
                    u64_from_index(size_of::<AttrDict>()),
                    1,
                    "skp xml attr dict",
                )
                .is_err()
            {
                model.push_diagnostic(
                    DiagnosticKind::ResourceSkipped,
                    "XML attribute dictionary exceeds decode budget",
                    None,
                );
                break;
            }
            attr_dicts.push((dname_owned, entries));
        }
    }
    if xml_capped {
        model.push_diagnostic(
            DiagnosticKind::ScanCapped,
            format!("material XML `{folder}` exceeded node cap of {MAX_XML_NODES}"),
            None,
        );
    }

    Some(ParsedMaterialXml {
        display_name,
        color,
        avg_color,
        material_type,
        use_alpha,
        alpha,
        colorized,
        colorize_type,
        texture,
        pbr,
        attr_dicts,
    })
}

fn parse_xml_attr_value(
    ctx: &DecodeContext<'_>,
    el: roxmltree::Node<'_, '_>,
    arr_depth: usize,
    xml_budget: &WorkBudget,
    xml_capped: &mut bool,
    model: &mut SkpModel,
) -> AttrValue {
    if arr_depth > MAX_ATTR_ARRAY_DEPTH || ctx.nesting_headroom() == 0 {
        model.push_diagnostic(
            DiagnosticKind::NestingExceeded,
            "XML attribute value nesting limit exceeded",
            None,
        );
        return AttrValue::Nil;
    }
    if !xml_budget.charge() {
        *xml_capped = true;
        return AttrValue::Nil;
    }
    let Ok(_guard) = ctx.enter_nested("skp xml attr value") else {
        model.push_diagnostic(
            DiagnosticKind::NestingExceeded,
            "XML attribute value recursion depth exceeded",
            None,
        );
        return AttrValue::Nil;
    };
    let type_code = el.attribute("type").unwrap_or("");
    let raw = el.text().unwrap_or("");
    match type_code {
        "4" => raw
            .trim()
            .parse::<i32>()
            .map_or(AttrValue::Nil, AttrValue::Int32),
        "6" => raw
            .trim()
            .parse::<f64>()
            .map_or(AttrValue::Nil, AttrValue::Float64),
        "7" => AttrValue::Bool(raw.trim() != "0" && !raw.trim().eq_ignore_ascii_case("false")),
        "9" => raw
            .trim()
            .parse::<u32>()
            .map_or(AttrValue::Nil, AttrValue::Time),
        "10" => read_utf8_charged(ctx, raw.as_bytes(), model, "skp xml attr string")
            .map_or(AttrValue::Nil, AttrValue::String),
        "11" => {
            let mut items = Vec::new();
            for v in el
                .children()
                .filter(|n| n.is_element() && n.tag_name().name() == "value")
            {
                let item =
                    parse_xml_attr_value(ctx, v, arr_depth + 1, xml_budget, xml_capped, model);
                if ctx
                    .admit_optional(
                        u64_from_index(size_of::<AttrValue>()),
                        1,
                        "skp xml attr array item",
                    )
                    .is_err()
                {
                    model.push_diagnostic(
                        DiagnosticKind::ResourceSkipped,
                        "XML attribute array item exceeds decode budget",
                        None,
                    );
                    break;
                }
                items.push(item);
                if *xml_capped {
                    break;
                }
            }
            AttrValue::Array(model.push_attr_array(items))
        }
        _ => AttrValue::Nil,
    }
}

struct ParsedMaterialXml {
    display_name: Option<String>,
    color: Option<Rgba>,
    avg_color: Option<Rgba>,
    material_type: Option<u32>,
    use_alpha: bool,
    alpha: Option<f64>,
    colorized: bool,
    colorize_type: Option<u32>,
    texture: Option<Texture>,
    pbr: Option<PbrProperties>,
    attr_dicts: Vec<(String, Vec<(String, AttrValue)>)>,
}

fn merge_material_xml_attrs(
    ctx: &DecodeContext<'_>,
    model: &mut SkpModel,
    idx: usize,
    xml_dicts: Vec<ParsedAttrDict>,
) {
    if xml_dicts.is_empty() {
        return;
    }
    let existing_span = model.materials[idx].attr_dicts;
    if existing_span.is_empty() {
        model.materials[idx].attr_dicts = model.push_attr_dicts(xml_dicts);
        return;
    }
    let existing: Vec<AttrDict> = existing_span.slice(&model.attr_dicts).to_vec();
    let existing_names: BTreeSet<String> = existing.iter().map(|d| d.name.clone()).collect();
    let new_dicts: Vec<ParsedAttrDict> = xml_dicts
        .into_iter()
        .filter(|(name, _)| !existing_names.contains(name))
        .collect();
    if new_dicts.is_empty() {
        return;
    }
    let added_span = model.push_attr_dicts(new_dicts);
    if added_span.is_empty() {
        return;
    }
    let combined_len = existing.len().checked_add(index_from_u32(added_span.len));
    let Some(combined_len) = combined_len else {
        return;
    };
    let Some(cost) =
        u64_from_index(combined_len).checked_mul(u64_from_index(size_of::<AttrDict>()))
    else {
        return;
    };
    if ctx
        .admit_optional(cost, 0, "skp merged material attr dicts")
        .is_err()
    {
        model.push_diagnostic(
            DiagnosticKind::ResourceSkipped,
            "merged material XML attribute dictionaries exceed decode budget",
            Some(model.materials[idx].entity_id),
        );
        return;
    }
    let added_headers: Vec<AttrDict> = added_span.slice(&model.attr_dicts).to_vec();
    let start = model.attr_dicts.len();
    let Some(span) = Span::from_usize(start, combined_len) else {
        return;
    };
    model.attr_dicts.extend(existing);
    model.attr_dicts.extend(added_headers);
    model.materials[idx].attr_dicts = span;
}

fn load_material_xmls(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    model: &mut SkpModel,
    xml_count: &mut usize,
    texture_count: &mut usize,
) {
    let mut by_folder: HashMap<String, usize> = HashMap::new();
    let mut by_display: HashMap<String, usize> = HashMap::new();
    for (idx, mat) in model.materials.iter().enumerate() {
        if !mat.name.is_empty() {
            by_folder.insert(mat.name.clone(), idx);
        }
        if let Some(dn) = &mat.display_name {
            by_display.entry(dn.clone()).or_insert(idx);
        }
    }
    let mut members: Vec<String> = Vec::new();
    for entry in snapshot.entries() {
        if entry.name.starts_with("materials/") && entry.name.ends_with("/material.xml") {
            if *xml_count >= MAX_XML_MEMBERS {
                model.push_diagnostic(
                    DiagnosticKind::ScanCapped,
                    format!("XML member cap of {MAX_XML_MEMBERS} reached"),
                    None,
                );
                break;
            }
            *xml_count += 1;
            members.push(entry.name.clone());
        }
    }
    let mut tex_cache: HashMap<String, CachedTexture> = HashMap::new();
    for member in members {
        let Some(rest) = member.strip_prefix("materials/") else {
            continue;
        };
        let Some(folder) = rest.strip_suffix("/material.xml") else {
            continue;
        };
        let Some(xml) = read_archive_xml(ctx, snapshot, &member, model) else {
            continue;
        };
        let Some(parsed) = parse_material_xml_doc(
            ctx,
            snapshot,
            folder,
            &xml,
            texture_count,
            &mut tex_cache,
            model,
        ) else {
            continue;
        };
        let target_idx = by_folder.get(folder).copied().or_else(|| {
            parsed
                .display_name
                .as_deref()
                .and_then(|dn| by_folder.get(dn).or_else(|| by_display.get(dn)).copied())
        });
        if let Some(idx) = target_idx {
            let xml_attr_dicts = parsed.attr_dicts;
            let mat = &mut model.materials[idx];
            if let Some(ref dn) = parsed.display_name {
                by_display.entry(dn.clone()).or_insert(idx);
            }
            mat.display_name = parsed.display_name;
            mat.color = parsed.color;
            mat.avg_color = parsed.avg_color;
            mat.kind = parsed.material_type;
            mat.use_alpha = parsed.use_alpha;
            mat.alpha = parsed.alpha;
            mat.colorized = parsed.colorized;
            mat.colorize_type = parsed.colorize_type;
            mat.texture = parsed.texture;
            mat.pbr = parsed.pbr;
            mat.member_dir = Some(format!("materials/{folder}"));
            mat.xml = Some(xml);
            merge_material_xml_attrs(ctx, model, idx, xml_attr_dicts);
        }
    }
    for layer in &mut model.layers {
        if let Some(mat_idx) = layer.material {
            if let Some(mat) = model.materials.get(mat_idx.index()) {
                layer.color = mat.color;
            }
        }
    }
}

fn load_style_xmls(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    model: &mut SkpModel,
    working_style_name: Option<&str>,
    xml_count: &mut usize,
) {
    let mut by_style_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (idx, style) in model.styles.iter().enumerate() {
        by_style_name
            .entry(style.name.clone())
            .or_default()
            .push(idx);
    }
    let mut members: Vec<String> = Vec::new();
    for entry in snapshot.entries() {
        if entry.name.starts_with("styles/") && entry.name.ends_with("/style.xml") {
            if *xml_count >= MAX_XML_MEMBERS {
                model.push_diagnostic(
                    DiagnosticKind::ScanCapped,
                    format!("XML member cap of {MAX_XML_MEMBERS} reached"),
                    None,
                );
                break;
            }
            *xml_count += 1;
            members.push(entry.name.clone());
        }
    }
    for member in members {
        let Some(xml) = read_archive_xml(ctx, snapshot, &member, model) else {
            continue;
        };
        let Ok(doc) = roxmltree::Document::parse(&xml) else {
            model.push_diagnostic(
                DiagnosticKind::XmlError,
                format!("style XML parse failed for `{member}`"),
                None,
            );
            continue;
        };
        let Some(sty_el) = doc
            .descendants()
            .find(|node| node.is_element() && node.tag_name().name() == "style")
        else {
            continue;
        };
        let name = sty_el.attribute("name").unwrap_or("");
        let xml_budget = WorkBudget::new(MAX_XML_NODES);
        let mut props = BTreeMap::new();
        for item in sty_el
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "item")
        {
            if !xml_budget.charge() {
                model.push_diagnostic(
                    DiagnosticKind::ScanCapped,
                    format!("style XML `{member}` exceeded node cap of {MAX_XML_NODES}"),
                    None,
                );
                break;
            }
            if let Some(id) = item.attribute("id") {
                if let Some(val) = item
                    .children()
                    .find(|n| n.is_element() && n.tag_name().name() == "variant")
                    .and_then(|n| n.text())
                {
                    let trimmed = val.trim();
                    let Some(cost) = u64_from_index(size_of::<(String, String)>())
                        .checked_add(u64_from_index(id.len()))
                        .and_then(|c| c.checked_add(u64_from_index(trimmed.len())))
                    else {
                        model.push_diagnostic(
                            DiagnosticKind::ResourceSkipped,
                            format!("style XML `{member}` property size overflowed"),
                            None,
                        );
                        break;
                    };
                    if ctx.admit_optional(cost, 1, "skp style property").is_err() {
                        model.push_diagnostic(
                            DiagnosticKind::ResourceSkipped,
                            format!("style XML `{member}` property exceeds decode budget"),
                            None,
                        );
                        break;
                    }
                    props.insert(id.to_owned(), trimmed.to_owned());
                }
            }
        }
        let is_working = match working_style_name {
            Some(wn) if !wn.is_empty() => member == format!("styles/{wn}/style.xml"),
            _ => member.ends_with("_1/style.xml"),
        };
        if is_working && model.working_style_xml.is_none() {
            model.working_style_xml = Some(xml);
            continue;
        }
        if let Some(target_idx) = by_style_name.get(name).and_then(|slots| {
            slots
                .iter()
                .copied()
                .find(|&idx| model.styles[idx].xml.is_none())
        }) {
            let target = &mut model.styles[target_idx];
            target.member_path = Some(member);
            target.xml = Some(xml);
            target.properties = props;
        }
    }
}

fn summarize_diagnostics(state: &VffBuilder, losses: &mut Vec<LossNote>) {
    let model = &state.model;
    let mut counts: BTreeMap<DiagnosticKind, u64> = BTreeMap::new();
    for diag in &model.diagnostics {
        *counts.entry(diag.kind).or_insert(0) += 1;
    }
    for (kind, count) in counts {
        let code = match kind {
            DiagnosticKind::TruncatedRecord
            | DiagnosticKind::MalformedRecord
            | DiagnosticKind::DuplicateEntityId
            | DiagnosticKind::ResourceSkipped => SkpLossCode::RecordMalformed,
            DiagnosticKind::DanglingReference => SkpLossCode::DanglingReference,
            DiagnosticKind::CycleSkipped => SkpLossCode::DefinitionCycle,
            DiagnosticKind::NestingExceeded => SkpLossCode::NestingLimit,
            DiagnosticKind::XmlError => SkpLossCode::MaterialXmlUnreadable,
            DiagnosticKind::TextureError => SkpLossCode::TextureUnreadable,
            DiagnosticKind::ScanCapped => SkpLossCode::ModelScanCapped,
        };
        losses.push(code.note(format!("{count} VFF diagnostic(s) of kind {kind:?}")));
    }
    if model.dropped_diagnostics > 0 {
        losses.push(SkpLossCode::ModelScanCapped.note(format!(
            "{} additional VFF diagnostic(s) dropped past cap",
            model.dropped_diagnostics
        )));
    }
    if state.polyline3d_skipped > 0 {
        losses.push(
            SkpLossCode::PolylineSkipped
                .note(format!(
                    "{} VFF Polyline3d record(s) skipped",
                    state.polyline3d_skipped
                ))
                .with_count(state.polyline3d_skipped),
        );
    }
    for ((scope, tag), count) in &state.unmapped_tags {
        losses.push(SkpLossCode::RecordUnsupported.note(format!(
            "{scope} tag 0x{tag:04x}: {count} record(s) skipped"
        )));
    }
    if state.unmapped_ro_count > 0 {
        losses.push(SkpLossCode::RecordUnsupported.note(format!(
            "rendering-option: {} record(s) across {} tag(s) skipped",
            state.unmapped_ro_count,
            state.unmapped_ro_tags.len()
        )));
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

    use super::{parse_header, parse_meta_tlv};
    use crate::test_support::{build_meta_dat, vff_header_bytes};

    #[test]
    fn parses_vff_header_and_meta_tlv() {
        let mut header_buf = vff_header_bytes(1, 13, 0x1234_5678);
        header_buf.extend_from_slice(b"PK\x03\x04");
        let parsed = parse_header(View::over_retained(&header_buf)).expect("header parses");
        assert_eq!(parsed.header_len, 8);
        assert_eq!(parsed.vff_major, 1);
        assert_eq!(parsed.vff_minor, 13);
        assert_eq!(parsed.header_field, 0x1234_5678);
        assert_eq!(parsed.zip_offset, 13);

        let meta_bytes = build_meta_dat(
            "23.2.0",
            23,
            3,
            1,
            13,
            "Meter",
            Some("meta/preview_thumbnail.png"),
            Some(("SketchUp Web", 1_706_606_654)),
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, meta_view) = DecodeContext::from_root_bytes(&meta_bytes, &arena, &policy)
            .expect("decode context initializes");
        let meta = parse_meta_tlv(&ctx, meta_view).expect("meta.dat parses");
        assert_eq!(meta.app_version.as_deref(), Some("23.2.0"));
        assert_eq!(meta.schema_major, Some(23));
        assert_eq!(meta.schema_minor, Some(3));
        assert_eq!(meta.units_name.as_deref(), Some("Meter"));
        assert_eq!(
            meta.preview_thumbnail_path.as_deref(),
            Some("meta/preview_thumbnail.png")
        );
        assert_eq!(meta.last_saved_by.as_deref(), Some("SketchUp Web"));
        assert_eq!(meta.last_saved_timestamp, Some(1_706_606_654));
        assert!(!meta.scan_capped);
    }
}

#[cfg(test)]
mod vff_reader_tests {
    use cadmpeg_container::ArchiveSnapshot;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use crate::model::{AttrValue, DiagnosticKind, InstanceKind};
    use crate::test_support::{build_meta_dat, build_model_dat, build_vff_skp, push_tlv};
    use crate::vff::{parse_header, read_meta_dat, read_vff_model, MAX_VFF_TLV_DEPTH};

    fn tlv(tag: u16, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(6 + payload.len());
        push_tlv(&mut out, tag, payload);
        out
    }

    fn tlv_many(items: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (tag, payload) in items {
            push_tlv(&mut out, *tag, payload);
        }
        out
    }

    fn var_id(id: u64) -> Vec<u8> {
        if let Ok(v) = u8::try_from(id) {
            vec![v]
        } else if let Ok(v) = u16::try_from(id) {
            v.to_le_bytes().to_vec()
        } else {
            u32::try_from(id)
                .expect("test id fits u32")
                .to_le_bytes()
                .to_vec()
        }
    }

    fn f64s(vals: &[f64]) -> Vec<u8> {
        let mut out = Vec::with_capacity(vals.len() * 8);
        for v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    fn decode_vff_model(
        entries: &[(&str, &[u8])],
    ) -> (
        crate::model::SkpModel,
        Vec<cadmpeg_ir::report::loss::LossNote>,
    ) {
        let bytes = build_vff_skp("25.0.571", 1, 17, entries);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let pre = crate::container::parse_preamble(root);
        let crate::container::PreambleOutcome::Ok(pre) = pre else {
            panic!("preamble parses");
        };
        let after = root.child(pre.body_offset, root.end()).unwrap();
        let hdr = parse_header(after).expect("vff header parses");
        let zip_view = root.child(hdr.zip_offset, root.end()).unwrap();
        let snapshot = ArchiveSnapshot::new(&ctx, zip_view).expect("zip snapshot opens");
        let mut losses = Vec::new();
        let meta = read_meta_dat(&ctx, &snapshot, &mut losses).unwrap();
        let (model, _summary) = read_vff_model(
            &ctx,
            &snapshot,
            &pre.version,
            &hdr,
            meta.as_ref(),
            &mut losses,
        )
        .unwrap()
        .expect("model.dat decodes");
        ctx.finish_session().unwrap();
        (model, losses)
    }

    #[test]
    fn decodes_full_vff_tables_and_xml_metadata() {
        let meta = build_meta_dat(
            "25.0.571",
            24,
            0,
            1,
            17,
            "Meter",
            None,
            Some(("SketchUp Client (Windows) 25.0.571", 1_750_000_000)),
        );
        let mat_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<materialDocument xmlns="http://sketchup.google.com/schemas/sketchup/1.0/material" xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material">
  <mat:material name="Brick [Red]" type="1" workflow="0" colorRed="180" colorGreen="60" colorBlue="40" colorizeType="0" trans="0.75" useTrans="1" hasTexture="1" xmlns:n0="http://sketchup.google.com/schemas/1.0/types">
    <mat:texture textureFilename="brick.png" xScale="12" yScale="24" avgColor="4280826282">
      <mat:images><mat:image id="1" path="./brick.png" file_name="brick.png"/></mat:images>
    </mat:texture>
    <mat:pbrMR xScale="12" yScale="24">
      <mat:enable_metalness>1</mat:enable_metalness>
      <mat:metallicFactor>0.25</mat:metallicFactor>
      <mat:enable_roughness>1</mat:enable_roughness>
      <mat:roughnessFactor>0.6</mat:roughnessFactor>
      <mat:roughness_texture id="1" path="./brick.png" file_name="brick.png"/>
    </mat:pbrMR>
    <n0:AttributeDictionaries count="1">
      <n0:AttributeDictionary name="Finish" count="1">
        <n0:Attribute key="grade" type="10">Matte</n0:Attribute>
      </n0:AttributeDictionary>
    </n0:AttributeDictionaries>
  </mat:material>
</materialDocument>"#;
        let sty_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<styleDocument xmlns="http://sketchup.google.com/schemas/sketchup/1.0/style" xmlns:sty="http://sketchup.google.com/schemas/sketchup/1.0/style">
  <sty:style xmlns:t="http://sketchup.google.com/schemas/1.0/types" name="Clean" desc="Flat">
    <sty:item id="1000"><t:variant type="4">1</t:variant></sty:item>
  </sty:style>
</styleDocument>"#;

        let mats_sec = tlv(
            0x30D4,
            &tlv(
                0x30D5,
                &tlv(
                    0x32C8,
                    &tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(10))),
                        (0x32CC, b"Brick _Red_".to_vec()),
                    ]),
                ),
            ),
        );
        let ls_sec = tlv(
            0x4074,
            &tlv(
                0x4075,
                &tlv(
                    0x4076,
                    &tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(12))),
                        (0x4077, b"Dashed".to_vec()),
                        (0x4078, b"4,2".to_vec()),
                    ]),
                ),
            ),
        );
        let layer_sec = tlv(
            0x3A98,
            &tlv_many(&[
                (
                    0x3A99,
                    tlv(
                        0x3C8C,
                        &tlv_many(&[
                            (0x05DC, tlv(0x05DE, &var_id(11))),
                            (0x3C8D, b"Walls".to_vec()),
                            (0x3C8E, vec![0]),
                            (0x3C91, var_id(12)),
                        ]),
                    ),
                ),
                (0x3A9A, var_id(11)),
                (
                    0x3A9B,
                    tlv(
                        0x3E80,
                        &tlv_many(&[
                            (0x3E81, b"Arch".to_vec()),
                            (0x3E82, vec![0]),
                            (0x3E84, vec![1, 11]),
                        ]),
                    ),
                ),
            ]),
        );
        let font_sec = tlv(
            0x4E20,
            &tlv(
                0x4E21,
                &tlv(
                    0x5014,
                    &tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(13))),
                        (0x5015, b"Arial".to_vec()),
                        (0x5018, 12_u32.to_le_bytes().to_vec()),
                    ]),
                ),
            ),
        );
        let style_sec = tlv(
            0x6978,
            &tlv_many(&[
                (
                    0x6979,
                    tlv(
                        0x6B6C,
                        &tlv_many(&[
                            (0x05DC, tlv(0x05DE, &var_id(14))),
                            (0x6B6F, b"Clean".to_vec()),
                            (0x6B70, b"Flat".to_vec()),
                        ]),
                    ),
                ),
                (0x697A, var_id(14)),
            ]),
        );

        // Root geometry: triangle face (v1, v2, v3), edges (e4, e5, e6), face (f7)
        let verts = tlv_many(&[
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(1))),
                    (0x09C5, f64s(&[0.0, 0.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(2))),
                    (0x09C5, f64s(&[10.0, 0.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(3))),
                    (0x09C5, f64s(&[0.0, 10.0, 0.0])),
                ]),
            ),
        ]);
        let edges = tlv_many(&[
            (
                0x0BB8,
                tlv_many(&[
                    (
                        0x07D0,
                        tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(4))), (0x07D3, vec![0x06])]),
                    ),
                    (0x0BB9, var_id(1)),
                    (0x0BBA, var_id(2)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (
                        0x07D0,
                        tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(5))), (0x07D3, vec![0x1E])]),
                    ),
                    (0x0BB9, var_id(2)),
                    (0x0BBA, var_id(3)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (
                        0x07D0,
                        tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(6))), (0x07D3, vec![0x07])]),
                    ),
                    (0x0BB9, var_id(3)),
                    (0x0BBA, var_id(1)),
                ]),
            ),
        ]);
        let edge_uses = tlv_many(&[
            (0x0FA0, tlv_many(&[(0x0FA1, var_id(4)), (0x0FA2, vec![0])])),
            (0x0FA0, tlv_many(&[(0x0FA1, var_id(5)), (0x0FA2, vec![0])])),
            (0x0FA0, tlv_many(&[(0x0FA1, var_id(6)), (0x0FA2, vec![0])])),
        ]);
        let face = tlv(
            0x0DAC,
            &tlv_many(&[
                (
                    0x07D0,
                    tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(7))),
                        (0x07D1, var_id(10)),
                        (0x07D2, var_id(11)),
                        (0x07D3, vec![0x06]),
                    ]),
                ),
                (0x0DAD, f64s(&[0.0, 0.0, 1.0, 0.0])),
                (0x0DAE, tlv(0x1194, &tlv(0x1195, &edge_uses))),
            ]),
        );
        let gline = tlv(
            0x4269,
            &tlv_many(&[
                (
                    0x4268,
                    tlv(
                        0x07D0,
                        &tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(30))), (0x07D3, vec![0x06])]),
                    ),
                ),
                (0x426A, f64s(&[1.0, 2.0, 3.0, 0.0, 0.0, 1.0, 0.0, 5.0])),
                (0x426B, 0xFFFF_u16.to_le_bytes().to_vec()),
            ]),
        );
        let gpoint = tlv(
            0x426C,
            &tlv_many(&[
                (
                    0x4268,
                    tlv(
                        0x07D0,
                        &tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(31))), (0x07D3, vec![0x07])]),
                    ),
                ),
                (0x426D, f64s(&[4.0, 5.0, 6.0])),
                (0x426E, f64s(&[1.0, 2.0, 3.0])),
                (0x426F, vec![1]),
            ]),
        );
        let sec_plane = tlv(
            0x445C,
            &tlv_many(&[
                (
                    0x07D0,
                    tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(32))), (0x07D3, vec![0x06])]),
                ),
                (0x445D, f64s(&[0.0, 0.0, 1.0, -2.0])),
                (0x445E, b"Cut A".to_vec()),
                (0x445F, b"A".to_vec()),
            ]),
        );
        let def_rec = tlv(
            0x157C,
            &tlv_many(&[
                (0x1388, tlv(0x07D0, &tlv(0x05DC, &tlv(0x05DE, &var_id(40))))),
                (0x157E, b"Box".to_vec()),
                (0x1583, 0_u32.to_le_bytes().to_vec()),
            ]),
        );
        let inst = tlv(
            0x1964,
            &tlv_many(&[
                (
                    0x07D0,
                    tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(41))), (0x07D3, vec![0x06])]),
                ),
                (0x1965, b"Box1".to_vec()),
                (
                    0x1966,
                    f64s(&[
                        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 5.0, 6.0, 7.0, 1.0,
                    ]),
                ),
                (0x1967, var_id(40)),
            ]),
        );
        let rad_dim = tlv(
            0x5DC0,
            &tlv_many(&[
                (
                    0x59D8,
                    tlv_many(&[
                        (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(60)))),
                        (0x59D9, b"D=10".to_vec()),
                        (0x59DA, var_id(13)),
                        (0x59DC, 1_u32.to_le_bytes().to_vec()),
                    ]),
                ),
                (0x5DC1, var_id(4)),
                (0x5DC4, f64s(&[-12.5])),
                (0x5DC5, vec![1]),
            ]),
        );
        let entities = tlv(
            0x1388,
            &tlv_many(&[
                (0x1389, verts),
                (0x138A, edges),
                (0x138B, face),
                (0x138C, inst),
                (0x1391, gline),
                (0x1392, gpoint),
                (0x1393, sec_plane),
                (0x1394, var_id(32)),
                (0x139A, rad_dim),
            ]),
        );
        let opts = tlv(
            0x61A8,
            &tlv(
                0x61A9,
                &tlv(
                    0x61AA,
                    &tlv_many(&[
                        (0x61AB, b"UnitsOptions".to_vec()),
                        (
                            0x61AC,
                            tlv_many(&[
                                (0x61AD, b"LengthUnit".to_vec()),
                                (0x38A4, tlv(0x38A7, &2_i32.to_le_bytes())),
                            ]),
                        ),
                    ]),
                ),
            ),
        );
        let shadows = tlv(
            0x6590,
            &tlv_many(&[
                (0x6593, b"Boulder".to_vec()),
                (0x6595, f64s(&[-105.2])),
                (0x6596, f64s(&[40.0])),
                (0x6598, f64s(&[0.0, 1.0, 0.0])),
            ]),
        );
        let props = tlv(
            0x36B1,
            &tlv(
                0x36B2,
                &tlv(
                    0x36B3,
                    &tlv_many(&[
                        (0x36B4, b"ModelProperties".to_vec()),
                        (
                            0x36B5,
                            tlv_many(&[
                                (0x36B6, b"IsDynamic".to_vec()),
                                (0x38A4, tlv(0x38AA, &[1])),
                            ]),
                        ),
                    ]),
                ),
            ),
        );
        let page = tlv(
            0x6D60,
            &tlv(
                0x6D61,
                &tlv(
                    0x7148,
                    &tlv_many(&[
                        (
                            0x6F54,
                            tlv_many(&[
                                (0x05DC, tlv(0x05DE, &var_id(50))),
                                (0x6F55, b"Plan".to_vec()),
                            ]),
                        ),
                        (0x7149, 0x0FFF_u32.to_le_bytes().to_vec()),
                        (0x7150, vec![1, 11]),
                        (0x714C, var_id(14)),
                        (0x7152, vec![1]),
                    ]),
                ),
            ),
        );
        let model_dat = build_model_dat(&[
            (0x01F6, &entities),
            (0x01F7, &mats_sec),
            (0x01F8, &layer_sec),
            (0x01F9, &tlv(0x1770, &tlv(0x1771, &def_rec))),
            (0x01FD, &font_sec),
            (0x0200, &opts),
            (0x0204, &shadows),
            (0x0206, &style_sec),
            (0x0207, &page),
            (0x0208, &ls_sec),
            (0x0209, &props),
        ]);
        let png = crate::test_support::minimal_png();
        let (model, losses) = decode_vff_model(&[
            ("meta/meta.dat", &meta),
            ("materials/Brick _Red_/material.xml", mat_xml),
            ("materials/Brick _Red_/brick.png", &png),
            ("styles/Clean/style.xml", sty_xml),
            ("model.dat", &model_dat),
        ]);
        assert!(losses.is_empty(), "unexpected losses: {losses:?}");
        assert!(
            model.diagnostics.is_empty(),
            "unexpected diags: {:?}",
            model.diagnostics
        );
        assert_eq!(model.metadata.units_name.as_deref(), Some("Meter"));
        assert_eq!(model.definitions.len(), 2);
        let root = model.root().unwrap();
        assert_eq!(root.vertices.len(), 3);
        assert_eq!(root.edges.len(), 3);
        assert!(root.edges[1].flags.is_soft() && root.edges[1].flags.is_smooth());
        assert!(root.edges[2].flags.is_hidden());
        assert_eq!(root.faces.len(), 1);
        assert_eq!(root.instances.len(), 1);
        assert_eq!(root.instances[0].kind, InstanceKind::Component);
        assert_eq!(root.guide_lines.len(), 1);
        assert_eq!(root.guide_points.len(), 1);
        assert!(root.guide_points[0].flags.is_hidden());
        assert_eq!(root.section_planes.len(), 1);
        assert!(root.section_planes[0].active);
        assert_eq!(root.dimensions.len(), 1);
        assert_eq!(
            root.dimensions[0].kind,
            crate::model::DimensionKind::Diameter
        );
        assert_eq!(root.dimensions[0].text.as_deref(), Some("D=10"));
        assert_eq!(root.dimensions[0].start.target_entity_id, Some(4));
        assert_eq!(root.dimensions[0].offset, Some(-12.5));
        assert_eq!(model.materials.len(), 1);
        assert_eq!(
            model.materials[0].display_name.as_deref(),
            Some("Brick [Red]")
        );
        assert!(model.materials[0]
            .texture
            .as_ref()
            .unwrap()
            .image_bytes
            .is_some());
        assert_eq!(
            model.materials[0].pbr.as_ref().unwrap().metallic_factor,
            Some(0.25)
        );
        let diffuse_tex = model.materials[0].texture.as_ref().unwrap();
        let rough_tex = model.materials[0]
            .pbr
            .as_ref()
            .unwrap()
            .roughness_texture
            .as_ref()
            .unwrap();
        assert_eq!(rough_tex.member_path, diffuse_tex.member_path);
        assert!(rough_tex.image_bytes.is_none());
        assert_eq!(model.dicts(model.materials[0].attr_dicts).len(), 1);
        assert_eq!(model.layers.len(), 1);
        assert!(model.layers[0].line_style.is_some());
        assert_eq!(model.layer_folders.len(), 1);
        assert_eq!(
            model.layer_folders[0].layers,
            vec![crate::model::LayerIdx(0)]
        );
        assert_eq!(
            model.layers[0].folder,
            Some(crate::model::LayerFolderIdx(0))
        );
        assert_eq!(model.styles.len(), 1);
        assert_eq!(
            model.styles[0].properties.get("1000").map(String::as_str),
            Some("1")
        );
        assert_eq!(model.scenes.len(), 1);
        assert_eq!(model.scenes[0].hidden_layer_ids, vec![11]);
        assert_eq!(model.scenes[0].style, Some(crate::model::StyleIdx(0)));
        assert_eq!(model.fonts.len(), 1);
        assert_eq!(
            model.shadows.as_ref().unwrap().city.as_deref(),
            Some("Boulder")
        );
        assert_eq!(model.shadows.as_ref().unwrap().north_angle_deg, Some(0.0));
        let units = model.options_provider("UnitsOptions").unwrap();
        assert_eq!(units.entries.get("LengthUnit"), Some(&AttrValue::Int32(2)));
    }

    #[test]
    fn enforces_vff_tlv_nesting_limit() {
        let mut inner = tlv(0x38AD, b"leaf");
        for _ in 0..(MAX_VFF_TLV_DEPTH + 4) {
            inner = tlv(0x38AE, &tlv(0x38A4, &inner));
        }
        let attrs = tlv(
            0x36B1,
            &tlv(
                0x36B2,
                &tlv(
                    0x36B3,
                    &tlv_many(&[
                        (0x36B4, b"D".to_vec()),
                        (
                            0x36B5,
                            tlv_many(&[(0x36B6, b"k".to_vec()), (0x38A4, inner)]),
                        ),
                    ]),
                ),
            ),
        );
        let model_dat = build_model_dat(&[(0x0209, &attrs)]);
        let (model, losses) = decode_vff_model(&[("model.dat", &model_dat)]);
        assert!(model
            .diagnostics
            .iter()
            .any(|d| d.kind == DiagnosticKind::NestingExceeded));
        assert!(losses
            .iter()
            .any(|n| crate::loss::SkpLossCode::NestingLimit.matches(n)));
    }

    #[test]
    fn isolates_truncated_record_and_keeps_valid_siblings() {
        let v1 = tlv(
            0x09C4,
            &tlv_many(&[
                (0x05DC, tlv(0x05DE, &var_id(1))),
                (0x09C5, f64s(&[0.0, 0.0, 0.0])),
            ]),
        );
        let mut bad_v2 = tlv(0x09C4, &tlv(0x05DC, &tlv(0x05DE, &var_id(2))));
        bad_v2.truncate(bad_v2.len() - 2);
        let mut verts = v1;
        verts.extend_from_slice(&bad_v2);
        let entities = tlv(0x1388, &tlv(0x1389, &verts));
        let model_dat = build_model_dat(&[(0x01F6, &entities)]);
        let (model, losses) = decode_vff_model(&[("model.dat", &model_dat)]);
        assert_eq!(model.root().unwrap().vertices.len(), 1);
        assert!(model
            .diagnostics
            .iter()
            .any(|d| d.kind == DiagnosticKind::TruncatedRecord));
        assert!(losses
            .iter()
            .any(|n| crate::loss::SkpLossCode::RecordMalformed.matches(n)));
    }

    #[test]
    fn drops_dangling_edge_and_instance_references() {
        let bad_edge = tlv(
            0x0BB8,
            &tlv_many(&[
                (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(10)))),
                (0x0BB9, var_id(999)),
                (0x0BBA, var_id(998)),
            ]),
        );
        let bad_inst = tlv(
            0x1964,
            &tlv_many(&[
                (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(20)))),
                (0x1967, var_id(777)),
            ]),
        );
        let entities = tlv(0x1388, &tlv_many(&[(0x138A, bad_edge), (0x138C, bad_inst)]));
        let model_dat = build_model_dat(&[(0x01F6, &entities)]);
        let (model, losses) = decode_vff_model(&[("model.dat", &model_dat)]);
        assert!(model.root().unwrap().edges.is_empty());
        assert!(model.root().unwrap().instances.is_empty());
        assert!(
            model
                .diagnostics
                .iter()
                .filter(|d| d.kind == DiagnosticKind::DanglingReference)
                .count()
                >= 2
        );
        assert!(losses
            .iter()
            .any(|n| crate::loss::SkpLossCode::DanglingReference.matches(n)));
    }

    #[test]
    fn breaks_component_definition_cycles() {
        let def_a = tlv(
            0x157C,
            &tlv_many(&[
                (
                    0x1388,
                    tlv_many(&[
                        (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(100)))),
                        (
                            0x138C,
                            tlv(
                                0x1964,
                                &tlv_many(&[
                                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(101)))),
                                    (0x1967, var_id(200)),
                                ]),
                            ),
                        ),
                    ]),
                ),
                (0x157E, b"A".to_vec()),
            ]),
        );
        let def_b = tlv(
            0x157C,
            &tlv_many(&[
                (
                    0x1388,
                    tlv_many(&[
                        (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(200)))),
                        (
                            0x138C,
                            tlv(
                                0x1964,
                                &tlv_many(&[
                                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(201)))),
                                    (0x1967, var_id(100)),
                                ]),
                            ),
                        ),
                    ]),
                ),
                (0x157E, b"B".to_vec()),
            ]),
        );
        let mut defs = def_a;
        defs.extend_from_slice(&def_b);
        let model_dat = build_model_dat(&[(0x01F9, &tlv(0x1770, &tlv(0x1771, &defs)))]);
        let (model, losses) = decode_vff_model(&[("model.dat", &model_dat)]);
        assert_eq!(model.definitions.len(), 3);
        assert!(model
            .diagnostics
            .iter()
            .any(|d| d.kind == DiagnosticKind::CycleSkipped));
        assert!(losses
            .iter()
            .any(|n| crate::loss::SkpLossCode::DefinitionCycle.matches(n)));
        let total_insts: usize = model.definitions.iter().map(|d| d.instances.len()).sum();
        assert_eq!(total_insts, 1);
    }

    #[test]
    fn reports_malformed_material_xml_and_missing_texture() {
        let mats_sec = tlv(
            0x30D4,
            &tlv(
                0x30D5,
                &tlv(
                    0x32C8,
                    &tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(10))),
                        (0x32CC, b"Broken".to_vec()),
                    ]),
                ),
            ),
        );
        let model_dat = build_model_dat(&[(0x01F7, &mats_sec)]);
        let (_, xml_losses) = decode_vff_model(&[
            ("materials/Broken/material.xml", b"<materialDocument"),
            ("model.dat", &model_dat),
        ]);
        assert!(xml_losses
            .iter()
            .any(|n| crate::loss::SkpLossCode::MaterialXmlUnreadable.matches(n)));

        let tex_xml = br#"<materialDocument><mat:material xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material" name="MissingTex"><mat:texture textureFilename="gone.png"/></mat:material></materialDocument>"#;
        let (_, tex_losses) = decode_vff_model(&[
            ("materials/MissingTex/material.xml", tex_xml),
            (
                "model.dat",
                &build_model_dat(&[(
                    0x01F7,
                    &tlv(
                        0x30D4,
                        &tlv(
                            0x30D5,
                            &tlv(
                                0x32C8,
                                &tlv_many(&[
                                    (0x05DC, tlv(0x05DE, &var_id(10))),
                                    (0x32CC, b"MissingTex".to_vec()),
                                ]),
                            ),
                        ),
                    ),
                )]),
            ),
        ]);
        assert!(tex_losses
            .iter()
            .any(|n| crate::loss::SkpLossCode::TextureUnreadable.matches(n)));
    }

    #[test]
    fn skips_face_without_outer_loop_and_fixes_closed_curves_and_merging() {
        let verts = tlv_many(&[
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(1))),
                    (0x09C5, f64s(&[0.0, 0.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(2))),
                    (0x09C5, f64s(&[1.0, 0.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(3))),
                    (0x09C5, f64s(&[0.0, 1.0, 0.0])),
                ]),
            ),
        ]);
        let edges = tlv_many(&[
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(4)))),
                    (0x0BB9, var_id(1)),
                    (0x0BBA, var_id(2)),
                    (0x0BBB, var_id(30)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(5)))),
                    (0x0BB9, var_id(2)),
                    (0x0BBA, var_id(3)),
                    (0x0BBB, var_id(30)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(6)))),
                    (0x0BB9, var_id(1)),
                    (0x0BBA, var_id(2)),
                    (0x0BBB, var_id(31)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(7)))),
                    (0x0BB9, var_id(2)),
                    (0x0BBA, var_id(3)),
                    (0x0BBB, var_id(31)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(8)))),
                    (0x0BB9, var_id(3)),
                    (0x0BBA, var_id(1)),
                    (0x0BBB, var_id(31)),
                ]),
            ),
        ]);
        let curves = tlv_many(&[
            (
                0x4A38,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(30))),
                    (0x4A39, 2_u32.to_le_bytes().to_vec()),
                    (0x4A3A, vec![1]),
                    (0x4A3B, var_id(4)),
                    (0x4A3C, var_id(5)),
                ]),
            ),
            (
                0x4A38,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(31))),
                    (0x4A39, 3_u32.to_le_bytes().to_vec()),
                    (0x4A3B, var_id(6)),
                    (0x4A3C, var_id(8)),
                ]),
            ),
        ]);
        // Outer loop references missing edge 999; inner loop references valid edge 4.
        let bad_outer_loop = tlv(
            0x1194,
            &tlv(0x1195, &tlv(0x0FA0, &tlv(0x0FA1, &var_id(999)))),
        );
        let valid_inner_loop = tlv(0x1194, &tlv(0x1195, &tlv(0x0FA0, &tlv(0x0FA1, &var_id(4)))));
        let mut loops_payload = bad_outer_loop;
        loops_payload.extend_from_slice(&valid_inner_loop);
        let face = tlv(
            0x0DAC,
            &tlv_many(&[
                (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(9)))),
                (0x0DAD, f64s(&[0.0, 0.0, 1.0, 0.0])),
                (0x0DAE, loops_payload),
            ]),
        );
        let entities = tlv(
            0x1388,
            &tlv_many(&[
                (0x1389, verts),
                (0x138A, edges),
                (0x138B, face),
                (0x1396, curves),
            ]),
        );
        // Material with binary dict "Bin" and XML dicts "Bin" (dup) + "Xml" (new).
        let bin_attrs = tlv(
            0x36B1,
            &tlv(
                0x36B2,
                &tlv(
                    0x36B3,
                    &tlv_many(&[
                        (0x36B4, b"Bin".to_vec()),
                        (
                            0x36B5,
                            tlv_many(&[
                                (0x36B6, b"k".to_vec()),
                                (0x38A4, tlv(0x38AD, b"from-bin")),
                            ]),
                        ),
                    ]),
                ),
            ),
        );
        let mats = tlv(
            0x30D4,
            &tlv_many(&[
                (
                    0x30D5,
                    tlv(
                        0x32C8,
                        &tlv_many(&[
                            (
                                0x05DC,
                                tlv_many(&[(0x05DE, var_id(10)), (0x05DD, bin_attrs)]),
                            ),
                            (0x32CC, b"MergeMat".to_vec()),
                        ]),
                    ),
                ),
                (0x30D6, var_id(10)),
            ]),
        );
        let mat_xml = br#"<materialDocument><mat:material xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material" name="MergeMat" xmlns:n0="http://sketchup.google.com/schemas/1.0/types"><mat:texture textureFilename="..dot.bmp"><mat:images><mat:image path="./..dot.bmp"/></mat:images></mat:texture><n0:AttributeDictionaries><n0:AttributeDictionary name="Bin"><n0:Attribute key="k" type="10">from-xml</n0:Attribute></n0:AttributeDictionary><n0:AttributeDictionary name="Xml"><n0:Attribute key="v" type="4">7</n0:Attribute></n0:AttributeDictionary></n0:AttributeDictionaries></mat:material></materialDocument>"#;
        // Two folders claiming the same layer 11; scene 50 active.
        let layers = tlv(
            0x3A98,
            &tlv_many(&[
                (
                    0x3A99,
                    tlv(
                        0x3C8C,
                        &tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(11))), (0x3C8D, b"L".to_vec())]),
                    ),
                ),
                (
                    0x3A9B,
                    tlv_many(&[
                        (
                            0x3E80,
                            tlv_many(&[(0x3E81, b"F1".to_vec()), (0x3E84, vec![1, 11])]),
                        ),
                        (
                            0x3E80,
                            tlv_many(&[(0x3E81, b"F2".to_vec()), (0x3E84, vec![1, 11])]),
                        ),
                    ]),
                ),
            ]),
        );
        let pages = tlv(
            0x6D60,
            &tlv_many(&[
                (
                    0x6D61,
                    tlv(
                        0x7148,
                        &tlv(0x6F54, &tlv(0x05DC, &tlv(0x05DE, &var_id(50)))),
                    ),
                ),
                (0x6D62, var_id(50)),
            ]),
        );
        let model_dat = build_model_dat(&[
            (0x01F6, &entities),
            (0x01F7, &mats),
            (0x01F8, &layers),
            (0x0207, &pages),
        ]);
        let png = crate::test_support::minimal_png();
        let (model, losses) = decode_vff_model(&[
            ("materials/MergeMat/material.xml", mat_xml),
            ("materials/MergeMat/..dot.bmp", &png),
            ("model.dat", &model_dat),
        ]);
        let root = model.root().unwrap();
        assert!(
            root.faces.is_empty(),
            "face with missing outer loop dropped"
        );
        assert_eq!(root.curves.len(), 2);
        assert!(!root.curves[0].closed, "2-edge open curve is not closed");
        assert!(root.curves[1].closed, "3-edge triangle curve is closed");
        assert_eq!(model.active_scene, Some(crate::model::SceneIdx(0)));
        let tex = model.materials[0].texture.as_ref().unwrap();
        assert_eq!(
            tex.member_path.as_deref(),
            Some("materials/MergeMat/..dot.bmp")
        );
        assert_eq!(tex.mime.as_deref(), Some("image/png"));
        let dicts = model.dicts(model.materials[0].attr_dicts);
        assert_eq!(dicts.len(), 2);
        assert_eq!(dicts[0].name, "Bin");
        assert_eq!(dicts[1].name, "Xml");
        assert_eq!(
            model.layers[0].folder,
            Some(crate::model::LayerFolderIdx(0))
        );
        assert_eq!(
            model.layer_folders[0].layers,
            vec![crate::model::LayerIdx(0)]
        );
        assert!(model.layer_folders[1].layers.is_empty());
        assert!(model
            .diagnostics
            .iter()
            .any(|d| d.kind == DiagnosticKind::MalformedRecord));
        assert!(losses
            .iter()
            .any(|n| crate::loss::SkpLossCode::DanglingReference.matches(n)));
        assert!(losses
            .iter()
            .any(|n| crate::loss::SkpLossCode::RecordUnsupported.matches(n)
                && n.message.contains("0x4a3a")));
    }

    #[test]
    fn technical_tags_emit_no_loss_and_unmapped_tags_aggregate_once() {
        let meta = build_meta_dat("25.0.571", 25, 0, 1, 17, "Inches", None, None);
        let empty_conn = [
            0xFC, 0x53, 0x06, 0x00, 0x00, 0x00, 0xFE, 0x53, 0x00, 0x00, 0x00, 0x00,
        ];
        let text_rec = tlv(
            0x55F0,
            &tlv_many(&[
                (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(1)))),
                (0x55F4, tlv(0x5208, &tlv(0x520C, &empty_conn))),
                (0x55FF, Vec::new()),
            ]),
        );
        let defc = tlv(
            0x1388,
            &tlv_many(&[
                (0x138E, vec![1, 1]),
                (0x139B, vec![0; 12]),
                (0x139E, Vec::new()),
                (0x1398, text_rec),
            ]),
        );
        let ro = tlv(
            0x733C,
            &tlv_many(&[(0x733E, vec![0]), (0x733F, vec![1]), (0x733E, vec![0])]),
        );
        let model_dat = build_model_dat(&[
            (0x0063, &[0, 0, 0, 0]),
            (0x01F5, &tlv(0x03E8, &tlv(0x03E9, &var_id(10)))),
            (0x01F6, &defc),
            (0x01FB, &ro),
            (0x020A, b"meta/meta.dat"),
            (0x020F, &[0, 0, 0, 0]),
            (0x0210, &[0; 12]),
            (0x0211, &[0; 12]),
            (0x0213, &[0; 12]),
            (0x0214, &[0]),
            (0x0215, &[0; 6]),
            (0x0218, &[0; 6]),
        ]);
        let (_model, losses) =
            decode_vff_model(&[("meta/meta.dat", &meta), ("model.dat", &model_dat)]);
        let ro_losses: Vec<_> = losses
            .iter()
            .filter(|n| crate::loss::SkpLossCode::RecordUnsupported.matches(n))
            .collect();
        assert_eq!(
            ro_losses.len(),
            1,
            "expected one grouped RO loss: {losses:?}"
        );
        assert!(ro_losses[0].message.contains("3 record(s) across 2 tag(s)"));
    }
}
