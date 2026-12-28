// SPDX-License-Identifier: Apache-2.0
//! TLV tag identifiers and constant frames for `meta/meta.dat` and `model.dat`.

// meta/meta.dat tags
pub(super) const TAG_META_ROOT: u16 = 0x0064;
pub(super) const TAG_META_GUID: u16 = 0x0066;
pub(super) const TAG_META_MODEL_THUMBNAIL: u16 = 0x0067;
pub(super) const TAG_META_PREVIEW_THUMBNAIL: u16 = 0x0068;
pub(super) const TAG_META_NAME: u16 = 0x006A;
pub(super) const TAG_META_DESCRIPTION: u16 = 0x006B;
pub(super) const TAG_META_UNITS: u16 = 0x006D;
pub(super) const TAG_META_SAVED_PATH: u16 = 0x006F;
pub(super) const TAG_META_NATIVE_FLAG: u16 = 0x0070;
pub(super) const TAG_META_VFF_MAJOR: u16 = 0x0073;
pub(super) const TAG_META_VFF_MINOR: u16 = 0x0074;
pub(super) const TAG_META_VERSION: u16 = 0x0075;
pub(super) const TAG_META_SCHEMA_MAJOR: u16 = 0x0076;
pub(super) const TAG_META_SCHEMA_MINOR: u16 = 0x0077;
pub(super) const TAG_META_SAVE_HISTORY: u16 = 0x0078;

pub(super) const TAG_HISTORY_WRAPPER: u16 = 0x00C8;
pub(super) const TAG_HISTORY_LIST: u16 = 0x00C9;
pub(super) const TAG_HISTORY_ENTRY: u16 = 0x00CA;
pub(super) const TAG_HISTORY_CLIENT: u16 = 0x00CB;
pub(super) const TAG_HISTORY_TIMESTAMP: u16 = 0x00CC;
pub(super) const TAG_HISTORY_TOKEN: u16 = 0x00CD;

pub(super) const TAG_THUMBNAIL_RECORD: u16 = 0x2328;
pub(super) const TAG_THUMBNAIL_PATH: u16 = 0x232A;

// model.dat document section tags
pub(super) const TAG_MODEL_ROOT: u16 = 0x01F4;
pub(super) const TAG_ENTITIES: u16 = 0x01F6;
pub(super) const TAG_MATERIALS: u16 = 0x01F7;
pub(super) const TAG_LAYERS: u16 = 0x01F8;
pub(super) const TAG_DEFINITIONS: u16 = 0x01F9;
pub(super) const TAG_CAMERA_MODEL: u16 = 0x01FA;
pub(super) const TAG_RENDERING: u16 = 0x01FB;
pub(super) const TAG_AXES: u16 = 0x01FC;
pub(super) const TAG_FONTS: u16 = 0x01FD;
pub(super) const TAG_TEXT_STYLE: u16 = 0x01FE;
pub(super) const TAG_DIM_STYLE: u16 = 0x01FF;
pub(super) const TAG_OPTIONS_MODEL: u16 = 0x0200;
pub(super) const TAG_SHADOWS: u16 = 0x0204;
pub(super) const TAG_CLASSIFICATIONS: u16 = 0x0205;
pub(super) const TAG_STYLES: u16 = 0x0206;
pub(super) const TAG_PAGES_MODEL: u16 = 0x0207;
pub(super) const TAG_LINE_STYLES: u16 = 0x0208;
pub(super) const TAG_MODEL_PROPS: u16 = 0x0209;
pub(super) const TAG_ROOT_NATIVE_FLAG: u16 = 0x020C;
pub(super) const TAG_ROOT_NATIVE_WORD: u16 = 0x020D;
pub(super) const TAG_CLASSIF_SCHEMA: u16 = 0x6784;
pub(super) const TAG_CLASSIF_DIR: u16 = 0x6785;
pub(super) const TAG_CLASSIF_NAME: u16 = 0x6786;
pub(super) const TAG_CLASSIF_MEMBER: u16 = 0x6787;

// Entity base & drawing element tags
pub(super) const TAG_ENTITY_BASE: u16 = 0x05DC;
pub(super) const TAG_ENTITY_ATTRS: u16 = 0x05DD;
pub(super) const TAG_ENTITY_ID: u16 = 0x05DE;
pub(super) const TAG_DRAWING: u16 = 0x07D0;
pub(super) const TAG_FRONT_MATERIAL: u16 = 0x07D1;
pub(super) const TAG_LAYER_REF: u16 = 0x07D2;
pub(super) const TAG_FLAGS: u16 = 0x07D3;

// Geometry & topology tags
pub(super) const TAG_VERTEX: u16 = 0x09C4;
pub(super) const TAG_VERTEX_POINT: u16 = 0x09C5;
pub(super) const TAG_EDGE: u16 = 0x0BB8;
pub(super) const TAG_EDGE_START: u16 = 0x0BB9;
pub(super) const TAG_EDGE_END: u16 = 0x0BBA;
pub(super) const TAG_EDGE_CURVE: u16 = 0x0BBB;
pub(super) const TAG_FACE: u16 = 0x0DAC;
pub(super) const TAG_FACE_PLANE: u16 = 0x0DAD;
pub(super) const TAG_FACE_LOOPS: u16 = 0x0DAE;
pub(super) const TAG_FACE_BACK_MATERIAL: u16 = 0x0DAF;
pub(super) const TAG_EDGE_USE: u16 = 0x0FA0;
pub(super) const TAG_EDGE_USE_ID: u16 = 0x0FA1;
pub(super) const TAG_EDGE_USE_REVERSED: u16 = 0x0FA2;
pub(super) const TAG_LOOP: u16 = 0x1194;
pub(super) const TAG_LOOP_EDGES: u16 = 0x1195;

// Definition container list tags
pub(super) const TAG_DEF_CONTAINER: u16 = 0x1388;
pub(super) const TAG_VERTICES: u16 = 0x1389;
pub(super) const TAG_EDGES: u16 = 0x138A;
pub(super) const TAG_FACES: u16 = 0x138B;
pub(super) const TAG_COMPONENTS: u16 = 0x138C;
pub(super) const TAG_GROUPS: u16 = 0x138D;
pub(super) const TAG_IMAGES: u16 = 0x1390;
pub(super) const TAG_GUIDE_LINES: u16 = 0x1391;
pub(super) const TAG_GUIDE_POINTS: u16 = 0x1392;
pub(super) const TAG_SECTION_PLANES: u16 = 0x1393;
pub(super) const TAG_ACTIVE_SECTION: u16 = 0x1394;
pub(super) const TAG_POLYLINES: u16 = 0x1395;
pub(super) const TAG_CURVES: u16 = 0x1396;
pub(super) const TAG_ARC_CURVES: u16 = 0x1397;
pub(super) const TAG_TEXTS: u16 = 0x1398;
pub(super) const TAG_DIMENSIONS: u16 = 0x1399;
pub(super) const TAG_DIM_RADIALS: u16 = 0x139A;
pub(super) const TAG_BOUNDS: u16 = 0x13A0;

// Definitions, instances, groups, images
pub(super) const TAG_DEFINITION: u16 = 0x157C;
pub(super) const TAG_DEF_GUID: u16 = 0x157D;
pub(super) const TAG_DEF_NAME: u16 = 0x157E;
pub(super) const TAG_DEF_DESCRIPTION: u16 = 0x157F;
pub(super) const TAG_DEF_PATH: u16 = 0x1580;
pub(super) const TAG_DEF_LOAD_TIME: u16 = 0x1581;
pub(super) const TAG_DEF_INTERNAL: u16 = 0x1582;
pub(super) const TAG_DEF_KIND: u16 = 0x1583;
pub(super) const TAG_DEF_THUMBNAIL: u16 = 0x1585;
pub(super) const TAG_DEF_SECTION: u16 = 0x1770;
pub(super) const TAG_DEF_LIST: u16 = 0x1771;
pub(super) const TAG_INSTANCE: u16 = 0x1964;
pub(super) const TAG_INSTANCE_NAME: u16 = 0x1965;
pub(super) const TAG_INSTANCE_TRANSFORM: u16 = 0x1966;
pub(super) const TAG_INSTANCE_DEF_REF: u16 = 0x1967;
pub(super) const TAG_INSTANCE_GUID: u16 = 0x1968;
pub(super) const TAG_DEF_BEHAVIOUR: u16 = 0x1B58;
pub(super) const TAG_BEHAVIOUR_SNAP_TO: u16 = 0x1B59;
pub(super) const TAG_BEHAVIOUR_NO_SCALE: u16 = 0x1B5A;
pub(super) const TAG_BEHAVIOUR_CUTS_OPENING: u16 = 0x1B5B;
pub(super) const TAG_BEHAVIOUR_IS_2D: u16 = 0x1B5C;
pub(super) const TAG_BEHAVIOUR_ALWAYS_FACE_CAM: u16 = 0x1B5D;
pub(super) const TAG_BEHAVIOUR_SHADOWS_FACE_SUN: u16 = 0x1B5E;
pub(super) const TAG_GROUP: u16 = 0x1D4C;
pub(super) const TAG_IMAGE: u16 = 0x1F40;
pub(super) const TAG_THUMB_WRAP_A: u16 = 0x251C;
pub(super) const TAG_THUMB_WRAP_PATH: u16 = 0x251E;
pub(super) const TAG_WATERMARK_MGR: u16 = 0x2CEC;
pub(super) const TAG_WATERMARK_LIST: u16 = 0x2CED;
pub(super) const TAG_WATERMARK_SELECTED: u16 = 0x2CEE;
pub(super) const TAG_POLYLINE_ITEM: u16 = 0x4844;

// Materials
pub(super) const TAG_MATERIAL_SECTION: u16 = 0x30D4;
pub(super) const TAG_MATERIAL_LIST: u16 = 0x30D5;
pub(super) const TAG_MATERIAL_ACTIVE: u16 = 0x30D6;
pub(super) const TAG_MATERIAL: u16 = 0x32C8;
pub(super) const TAG_MATERIAL_NAME: u16 = 0x32CC;

// Camera
pub(super) const TAG_CAMERA: u16 = 0x34BC;
pub(super) const TAG_CAMERA_EYE: u16 = 0x34BD;
pub(super) const TAG_CAMERA_TARGET: u16 = 0x34BE;
pub(super) const TAG_CAMERA_UP: u16 = 0x34BF;
pub(super) const TAG_CAMERA_CLIP_NEAR: u16 = 0x34C0;
pub(super) const TAG_CAMERA_CLIP_FAR: u16 = 0x34C1;
pub(super) const TAG_CAMERA_PERSPECTIVE: u16 = 0x34C2;
pub(super) const TAG_CAMERA_HEIGHT: u16 = 0x34C3;
pub(super) const TAG_CAMERA_FOV: u16 = 0x34C4;
pub(super) const TAG_CAMERA_ASPECT_RATIO: u16 = 0x34C5;
pub(super) const TAG_CAMERA_FOV_IS_HEIGHT: u16 = 0x34C6;
pub(super) const TAG_CAMERA_DESCRIPTION: u16 = 0x34C8;
pub(super) const TAG_CAMERA_IMAGE_WIDTH: u16 = 0x34C9;
pub(super) const TAG_CAMERA_IS_2D: u16 = 0x34CA;
pub(super) const TAG_CAMERA_SCALE_2D: u16 = 0x34CB;
pub(super) const TAG_CAMERA_CENTER_2D_X: u16 = 0x34CC;
pub(super) const TAG_CAMERA_CENTER_2D_Y: u16 = 0x34CD;

// Attribute dictionaries
pub(super) const TAG_ATTR_LIST: u16 = 0x36B1;
pub(super) const TAG_ATTR_SET: u16 = 0x36B2;
pub(super) const TAG_ATTR_DICT: u16 = 0x36B3;
pub(super) const TAG_ATTR_NAME: u16 = 0x36B4;
pub(super) const TAG_ATTR_ENTRIES: u16 = 0x36B5;
pub(super) const TAG_ATTR_KEY: u16 = 0x36B6;
pub(super) const TAG_FACE_UV: u16 = 0x2710;
pub(super) const TAG_FACE_UV_FRONT: u16 = 0x2711;
pub(super) const TAG_FACE_UV_BACK: u16 = 0x2712;
pub(super) const TAG_FACE_UV_SIDE: u16 = 0x2713;
pub(super) const TAG_FACE_UV_FLAGS: u16 = 0x2714;
pub(super) const TAG_FACE_UV_MATRIX: u16 = 0x2715;
pub(super) const TAG_FACE_UV_PROJ: u16 = 0x2716;
pub(super) const TAG_FACE_UV_PINS: u16 = 0x2717;
pub(super) const TAG_FACE_UV_PIN: u16 = 0x2718;
pub(super) const TAG_FACE_UV_PIN_UV: u16 = 0x2719;
pub(super) const TAG_FACE_UV_PIN_PT: u16 = 0x271A;
pub(super) const TAG_ATTR_VALUE: u16 = 0x38A4;
pub(super) const TAG_ATTR_VAL_INT: u16 = 0x38A7;
pub(super) const TAG_ATTR_VAL_DOUBLE: u16 = 0x38A9;
pub(super) const TAG_ATTR_VAL_BOOL: u16 = 0x38AA;
pub(super) const TAG_ATTR_VAL_TIME: u16 = 0x38AC;
pub(super) const TAG_ATTR_VAL_STRING: u16 = 0x38AD;
pub(super) const TAG_ATTR_VAL_ARRAY: u16 = 0x38AE;
pub(super) const TAG_ATTR_VAL_LENGTH: u16 = 0x38AF;
pub(super) const TAG_ATTR_VAL_POINT3D: u16 = 0x38B4;
pub(super) const TAG_ATTR_VAL_VECTOR3D: u16 = 0x38B5;

// Layers / folders / line styles
pub(super) const TAG_LAYER_SECTION: u16 = 0x3A98;
pub(super) const TAG_LAYER_LIST: u16 = 0x3A99;
pub(super) const TAG_LAYER_ACTIVE: u16 = 0x3A9A;
pub(super) const TAG_LAYER_FOLDERS: u16 = 0x3A9B;
pub(super) const TAG_LAYER: u16 = 0x3C8C;
pub(super) const TAG_LAYER_NAME: u16 = 0x3C8D;
pub(super) const TAG_LAYER_HIDDEN: u16 = 0x3C8E;
pub(super) const TAG_LAYER_MATERIAL: u16 = 0x3C8F;
pub(super) const TAG_LAYER_LINESTYLE: u16 = 0x3C91;
pub(super) const TAG_LAYER_FOLDER: u16 = 0x3E80;
pub(super) const TAG_LAYER_FOLDER_NAME: u16 = 0x3E81;
pub(super) const TAG_LAYER_FOLDER_VIS: u16 = 0x3E82;
pub(super) const TAG_LAYER_FOLDER_SUBS: u16 = 0x3E83;
pub(super) const TAG_LAYER_FOLDER_ITEMS: u16 = 0x3E84;
pub(super) const TAG_LINESTYLE_MGR: u16 = 0x4074;
pub(super) const TAG_LINESTYLE_LIST: u16 = 0x4075;
pub(super) const TAG_LINESTYLE: u16 = 0x4076;
pub(super) const TAG_LINESTYLE_NAME: u16 = 0x4077;
pub(super) const TAG_LINESTYLE_PATTERN: u16 = 0x4078;
pub(super) const TAG_LINESTYLE_LENGTH_SCALE: u16 = 0x4079;
pub(super) const TAG_LINESTYLE_WIDTH_SCALE: u16 = 0x407A;
pub(super) const TAG_LINESTYLE_TYPE: u16 = 0x407B;
pub(super) const TAG_LINESTYLE_USER_FLAG: u16 = 0x407C;

// Guides, section planes, axes
pub(super) const TAG_ANNOTATION_BASE: u16 = 0x4268;
pub(super) const TAG_GUIDE_LINE: u16 = 0x4269;
pub(super) const TAG_GUIDE_BODY: u16 = 0x426A;
pub(super) const TAG_GUIDE_STIPPLE: u16 = 0x426B;
pub(super) const TAG_GUIDE_POINT: u16 = 0x426C;
pub(super) const TAG_GUIDE_POSITION: u16 = 0x426D;
pub(super) const TAG_GUIDE_ANCHOR: u16 = 0x426E;
pub(super) const TAG_GUIDE_DISPLAY_LINE: u16 = 0x426F;
pub(super) const TAG_SECTION_PLANE: u16 = 0x445C;
pub(super) const TAG_SECTION_PLANE_EQ: u16 = 0x445D;
pub(super) const TAG_SECTION_NAME: u16 = 0x445E;
pub(super) const TAG_SECTION_SYMBOL: u16 = 0x445F;
pub(super) const TAG_AXES_CONTAINER: u16 = 0x4650;
pub(super) const TAG_AXES_ORIGIN: u16 = 0x4651;
pub(super) const TAG_AXES_X: u16 = 0x4652;
pub(super) const TAG_AXES_Y: u16 = 0x4653;
pub(super) const TAG_AXES_Z: u16 = 0x4654;

// Curves & arcs
pub(super) const TAG_CURVE: u16 = 0x4A38;
pub(super) const TAG_CURVE_COUNT: u16 = 0x4A39;
pub(super) const TAG_CURVE_FIRST: u16 = 0x4A3B;
pub(super) const TAG_CURVE_LAST: u16 = 0x4A3C;
pub(super) const TAG_ARC_CURVE: u16 = 0x4C2C;
pub(super) const TAG_ARC_FRAME: u16 = 0x4C2D;

// Fonts & connections
pub(super) const TAG_FONT_MGR: u16 = 0x4E20;
pub(super) const TAG_FONT_LIST: u16 = 0x4E21;
pub(super) const TAG_FONT: u16 = 0x5014;
pub(super) const TAG_FONT_NAME: u16 = 0x5015;
pub(super) const TAG_FONT_ITALIC: u16 = 0x5016;
pub(super) const TAG_FONT_BOLD: u16 = 0x5017;
pub(super) const TAG_FONT_POINT_SIZE: u16 = 0x5018;
pub(super) const TAG_FONT_USE_WORLD_SIZE: u16 = 0x5019;
pub(super) const TAG_FONT_WORLD_SIZE: u16 = 0x501A;
pub(super) const TAG_CONNECTION: u16 = 0x5208;
pub(super) const TAG_CONNECTION_POINT: u16 = 0x520A;
pub(super) const TAG_CONNECTION_REF_A: u16 = 0x520B;
pub(super) const TAG_CONNECTION_REF: u16 = 0x53FC;
pub(super) const TAG_CONNECTION_VERTEX: u16 = 0x53FD;
pub(super) const TAG_CONNECTION_PATH: u16 = 0x53FE;

// Texts & dimensions
pub(super) const TAG_TEXT: u16 = 0x55F0;
pub(super) const TAG_TEXT_STRING: u16 = 0x55F1;
pub(super) const TAG_TEXT_SCREEN_X: u16 = 0x55F2;
pub(super) const TAG_TEXT_SCREEN_Y: u16 = 0x55F3;
pub(super) const TAG_TEXT_ANCHOR: u16 = 0x55F4;
pub(super) const TAG_TEXT_VECTOR: u16 = 0x55F5;
pub(super) const TAG_TEXT_UP: u16 = 0x55F7;
pub(super) const TAG_TEXT_FONT: u16 = 0x55F9;
pub(super) const TAG_TEXT_ARROW: u16 = 0x55FA;
pub(super) const TAG_TEXT_HAS_LEADER: u16 = 0x55FC;
pub(super) const TAG_TEXT_LEADER_TYPE: u16 = 0x55FD;
pub(super) const TAG_TEXT_STYLE_CONTAINER: u16 = 0x57E4;
pub(super) const TAG_DIM_HEAD: u16 = 0x59D8;
pub(super) const TAG_DIM_HEAD_TEXT: u16 = 0x59D9;
pub(super) const TAG_DIM_HEAD_FONT: u16 = 0x59DA;
pub(super) const TAG_DIM_HEAD_ARROW: u16 = 0x59DC;
pub(super) const TAG_DIMENSION: u16 = 0x5BCC;
pub(super) const TAG_DIM_START: u16 = 0x5BCD;
pub(super) const TAG_DIM_END: u16 = 0x5BCE;
pub(super) const TAG_DIM_NORMAL: u16 = 0x5BCF;
pub(super) const TAG_DIM_XAXIS: u16 = 0x5BD0;
pub(super) const TAG_DIM_ALIGN_MODE: u16 = 0x5BD1;
pub(super) const TAG_DIM_OFFSET: u16 = 0x5BD2;
pub(super) const TAG_DIM_ARROW: u16 = 0x5BD4;
pub(super) const TAG_DIM_RADIAL: u16 = 0x5DC0;
pub(super) const TAG_DIM_RADIAL_TARGET: u16 = 0x5DC1;
pub(super) const TAG_DIM_RADIAL_ANGLE: u16 = 0x5DC3;
pub(super) const TAG_DIM_RADIAL_OFFSET: u16 = 0x5DC4;
pub(super) const TAG_DIM_RADIAL_IS_DIAMETER: u16 = 0x5DC5;
pub(super) const TAG_DIM_STYLE_CONTAINER: u16 = 0x5FB4;

// Options, shadows, styles, pages, rendering options
pub(super) const TAG_OPTIONS_MGR: u16 = 0x61A8;
pub(super) const TAG_OPTIONS_PROVIDERS: u16 = 0x61A9;
pub(super) const TAG_OPTIONS_PROVIDER: u16 = 0x61AA;
pub(super) const TAG_OPTIONS_PROV_NAME: u16 = 0x61AB;
pub(super) const TAG_OPTIONS_PROV_ENTRIES: u16 = 0x61AC;
pub(super) const TAG_OPTIONS_KEY: u16 = 0x61AD;
pub(super) const TAG_SHADOW_CONTAINER: u16 = 0x6590;
pub(super) const TAG_SHADOW_TIME: u16 = 0x6591;
pub(super) const TAG_SHADOW_DST: u16 = 0x6592;
pub(super) const TAG_SHADOW_CITY: u16 = 0x6593;
pub(super) const TAG_SHADOW_COUNTRY: u16 = 0x6594;
pub(super) const TAG_SHADOW_LONGITUDE: u16 = 0x6595;
pub(super) const TAG_SHADOW_LATITUDE: u16 = 0x6596;
pub(super) const TAG_SHADOW_TZ_OFFSET: u16 = 0x6597;
pub(super) const TAG_SHADOW_NORTH_VEC: u16 = 0x6598;
pub(super) const TAG_SHADOW_DISPLAY: u16 = 0x6599;
pub(super) const TAG_SHADOW_DISPLAY_NORTH: u16 = 0x659A;
pub(super) const TAG_SHADOW_ON_ALL_FACES: u16 = 0x659B;
pub(super) const TAG_SHADOW_ON_GROUND: u16 = 0x659C;
pub(super) const TAG_SHADOW_EDGES_CAST: u16 = 0x659D;
pub(super) const TAG_SHADOW_LIGHT: u16 = 0x659E;
pub(super) const TAG_SHADOW_DARK: u16 = 0x659F;
pub(super) const TAG_SHADOW_SUN_SHADING: u16 = 0x65A0;
pub(super) const TAG_STYLE_MGR: u16 = 0x6978;
pub(super) const TAG_STYLE_LIST: u16 = 0x6979;
pub(super) const TAG_STYLE_SELECTED: u16 = 0x697A;
pub(super) const TAG_STYLE_WORKING: u16 = 0x697B;
pub(super) const TAG_STYLE: u16 = 0x6B6C;
pub(super) const TAG_STYLE_GUID: u16 = 0x6B6D;
pub(super) const TAG_STYLE_PATH: u16 = 0x6B6E;
pub(super) const TAG_STYLE_NAME: u16 = 0x6B6F;
pub(super) const TAG_STYLE_DESC: u16 = 0x6B70;
pub(super) const TAG_PAGE_LIST: u16 = 0x6D60;
pub(super) const TAG_PAGE_ITEMS: u16 = 0x6D61;
pub(super) const TAG_PAGE_ACTIVE: u16 = 0x6D62;
pub(super) const TAG_PAGE_BASE: u16 = 0x6F54;
pub(super) const TAG_PAGE_BASE_NAME: u16 = 0x6F55;
pub(super) const TAG_PAGE_BASE_DESC: u16 = 0x6F56;
pub(super) const TAG_PAGE: u16 = 0x7148;
pub(super) const TAG_PAGE_FLAGS: u16 = 0x7149;
pub(super) const TAG_PAGE_CAMERA: u16 = 0x714A;
pub(super) const TAG_PAGE_HIDDEN_ENTITIES: u16 = 0x714B;
pub(super) const TAG_PAGE_STYLE: u16 = 0x714C;
pub(super) const TAG_PAGE_RENDERING: u16 = 0x714D;
pub(super) const TAG_PAGE_SHADOWS: u16 = 0x714E;
pub(super) const TAG_PAGE_AXES: u16 = 0x714F;
pub(super) const TAG_PAGE_HIDDEN_LAYERS: u16 = 0x7150;
pub(super) const TAG_PAGE_ACTIVE_SECTIONS: u16 = 0x7151;
pub(super) const TAG_PAGE_ANIMATION: u16 = 0x7152;
pub(super) const TAG_PAGE_NAME_FALLBACK: u16 = 0x7153;
pub(super) const TAG_PAGE_TRANSITION: u16 = 0x7154;
pub(super) const TAG_PAGE_DELAY: u16 = 0x7155;
pub(super) const TAG_RO_CONTAINER: u16 = 0x733C;
pub(super) const TAG_RO_RENDER_MODE: u16 = 0x733D;
pub(super) const TAG_RO_EDGE_DISPLAY_MODE: u16 = 0x7341;
pub(super) const TAG_RO_DISPLAY_COLOR_BY_LAYER: u16 = 0x7347;
pub(super) const TAG_RO_EDGE_COLOR_MODE: u16 = 0x7348;
pub(super) const TAG_RO_BACKGROUND_COLOR: u16 = 0x7357;
pub(super) const TAG_RO_FACE_FRONT_COLOR: u16 = 0x735C;
pub(super) const TAG_RO_FACE_BACK_COLOR: u16 = 0x735D;
pub(super) const TAG_RO_DISPLAY_FOG: u16 = 0x735F;
pub(super) const TAG_RO_FOG_COLOR: u16 = 0x7360;
pub(super) const TAG_RO_SKY_COLOR: u16 = 0x7365;
pub(super) const TAG_RO_HORIZON_COLOR: u16 = 0x7366;
pub(super) const TAG_RO_GROUND_COLOR: u16 = 0x7367;
pub(super) const TAG_RO_DRAW_HIDDEN_GEOMETRY: u16 = 0x7380;
pub(super) const TAG_RO_DRAW_HIDDEN_OBJECTS: u16 = 0x7381;

/// Empty `0x520C` connection reference wrapper (`0x53FC` -> empty `0x53FE`).
pub(super) const EMPTY_CONN_REF: [u8; 12] = [
    0xFC, 0x53, 0x06, 0x00, 0x00, 0x00, 0xFE, 0x53, 0x00, 0x00, 0x00, 0x00,
];
