// SPDX-License-Identifier: Apache-2.0
//! Intermediate slot and record types produced by the classic MFC `CArchive`
//! stream walker before conversion into [`crate::model::SkpModel`].

use std::collections::BTreeMap;

/// Discriminant for an MFC store-map slot.
#[derive(Debug, Clone)]
pub(crate) enum RawSlot {
    Class {
        name: String,
    },
    Obj {
        name: String,
        pid: u64,
        data: Box<RawObject>,
    },
}

/// Compact representation of one serialized MFC object body.
#[derive(Debug, Clone)]
pub(crate) enum RawObject {
    Pending,
    VersionMap,
    AttrContainer {
        attrs: Option<u32>,
        pid: u64,
        children: Vec<u32>,
    },
    AttrNamed {
        attrs: Option<u32>,
        pid: u64,
        name: String,
        entries: Vec<(String, RawAttrValue)>,
    },
    FaceTextureCoords {
        pid: u64,
        front_matrix: [f64; 9],
        front_plane_vec: [f64; 3],
        back_matrix: [f64; 9],
        back_plane_vec: [f64; 3],
        front_points: Vec<[f64; 4]>,
        back_points: Vec<[f64; 4]>,
        front_flags: u32,
        back_flags: u32,
    },
    Camera(RawCamera),
    Dib(RawDib),
    Layer {
        attrs: Option<u32>,
        pid: u64,
        name: String,
        hidden: bool,
        color: Option<[u8; 4]>,
        line_style: Option<u32>,
    },
    CustomLineStyle {
        attrs: Option<u32>,
        pid: u64,
        name: String,
        pattern: String,
        vals: [f64; 3],
    },
    Material {
        attrs: Option<u32>,
        pid: u64,
        name: String,
        color: [u8; 4],
        avg_color: Option<[u8; 4]>,
        mat_type: u32,
        colorize: u32,
        transparency: f64,
        use_transparency: bool,
        texture: Option<RawTextureBlock>,
    },
    Vertex {
        attrs: Option<u32>,
        pid: u64,
        pos: [f64; 3],
    },
    Edge {
        attrs: Option<u32>,
        pid: u64,
        draw: RawDrawBase,
        v1: Option<u32>,
        v2: Option<u32>,
        curve: Option<u32>,
    },
    Curve {
        attrs: Option<u32>,
        pid: u64,
        declared_segments: u32,
    },
    ArcCurve {
        attrs: Option<u32>,
        pid: u64,
        declared_segments: u32,
        center: [f64; 3],
        normal: [f64; 3],
        x_axis: [f64; 3],
        y_axis: [f64; 3],
        start_angle: f64,
        end_angle: f64,
    },
    EdgeUse {
        pid: u64,
        edge: Option<u32>,
        reversed: bool,
    },
    Loop {
        attrs: Option<u32>,
        pid: u64,
        flags: [u8; 2],
        uses: Vec<u32>,
    },
    Face {
        attrs: Option<u32>,
        pid: u64,
        draw: RawDrawBase,
        plane: [f64; 4],
        loops: Vec<u32>,
        back_material: Option<u32>,
    },
    Thumbnail,
    ComponentDefinition {
        attrs: Option<u32>,
        pid: u64,
        layers: Vec<u32>,
        active_layer: Option<u32>,
        entities: Vec<u32>,
        active_section: Option<u32>,
        guid: [u8; 16],
        name: String,
        description: String,
        path: String,
        timestamp: u32,
        behaviour: RawBehaviour,
        kind: u32,
    },
    Instance {
        attrs: Option<u32>,
        pid: u64,
        inst_kind: RawInstanceKind,
        draw: RawDrawBase,
        definition: Option<u32>,
        transform: [f64; 13],
        name: Option<String>,
        guid: Option<[u8; 16]>,
    },
    Relationship,
    ConstructionLine {
        attrs: Option<u32>,
        pid: u64,
        draw: RawDrawBase,
        point: [f64; 3],
        direction: [f64; 3],
        start_param: f64,
        end_param: f64,
        stipple: Option<u32>,
    },
    ConstructionPoint {
        attrs: Option<u32>,
        pid: u64,
        draw: RawDrawBase,
        position: [f64; 3],
        from_position: [f64; 3],
        display_as_line: bool,
    },
    SectionPlane {
        attrs: Option<u32>,
        pid: u64,
        draw: RawDrawBase,
        plane: [f64; 4],
        name: String,
        symbol: String,
    },
    SkFont {
        face: String,
        bold: bool,
        italic: bool,
        point_size: Option<u32>,
        use_world_size: bool,
        world_size: Option<f64>,
    },
    DimensionLinear {
        attrs: Option<u32>,
        pid: u64,
        draw: RawDrawBase,
        text: String,
        font: Option<u32>,
        c1: RawConnBlock,
        c2: RawConnBlock,
        normal: [f64; 3],
        plane_x: [f64; 3],
        axis: u32,
        offset: f64,
    },
    DimensionRadial {
        attrs: Option<u32>,
        pid: u64,
        draw: RawDrawBase,
        text: String,
        font: Option<u32>,
        curve_slot: Option<u32>,
        leader: [f64; 2],
        is_diameter: bool,
    },
    Polyline3d,
    BackgroundImage,
    Text {
        attrs: Option<u32>,
        pid: u64,
        draw: RawDrawBase,
        font: Option<u32>,
        screen: [f64; 2],
        conn: RawConnBlock,
        leader: [f64; 3],
        view_normal: [f64; 3],
        leader_type: u32,
        arrow_type: u32,
        display_leader: bool,
        text: String,
    },
    Style {
        attrs: Option<u32>,
        pid: u64,
        guid: [u8; 16],
        src_path: String,
        name: String,
        description: String,
        properties: BTreeMap<String, String>,
        pending_wm_key: Option<u32>,
        pending_wms: Vec<u32>,
    },
    ViewPage {
        attrs: Option<u32>,
        pid: u64,
        name: String,
        description: String,
        flags: u32,
        camera: Option<u32>,
        inline_camera: Option<Box<RawCamera>>,
        rendering_options: Option<RawRenderingOptions>,
        style: Option<u32>,
        shadow_info: Option<RawShadowInfo>,
        hidden_entities: Vec<u32>,
        hidden_layers: Vec<u32>,
        active_sections: Vec<u32>,
        include_in_animation: bool,
        transition_time: Option<f64>,
        delay_time: Option<f64>,
    },
    LayerGroup {
        pid: u64,
        name: String,
        subfolders: Vec<u32>,
        layers: Vec<u32>,
        visible: bool,
    },
    Watermark,
    SchemaZipFile {
        dir_path: String,
        schema_name: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawInstanceKind {
    Component,
    Group,
    Image,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct RawDrawBase {
    pub(crate) material_slot: Option<u32>,
    pub(crate) layer_slot: Option<u32>,
    pub(crate) flags: crate::model::DrawFlags,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct RawBehaviour {
    pub(crate) value: crate::model::DefBehaviour,
}

#[derive(Debug, Clone)]
pub(crate) struct RawCamera {
    pub(crate) eye: [f64; 3],
    pub(crate) target: [f64; 3],
    pub(crate) up: [f64; 3],
    pub(crate) clip_near: f64,
    pub(crate) clip_far: f64,
    pub(crate) perspective: bool,
    pub(crate) fov_deg: f64,
    pub(crate) ortho_height: f64,
    pub(crate) aspect_ratio: f64,
    pub(crate) fov_is_height: bool,
    pub(crate) description: String,
    pub(crate) image_width: Option<f64>,
    pub(crate) is_2d: bool,
    pub(crate) scale_2d: Option<f64>,
    pub(crate) center_2d: Option<[f64; 2]>,
}

#[derive(Debug, Clone)]
pub(crate) struct RawDib {
    pub(crate) subtype: u32,
    pub(crate) bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub(crate) struct RawTextureBlock {
    pub(crate) dib_slot: Option<u32>,
    pub(crate) inline_dib: Option<RawDib>,
    pub(crate) width_inches: f64,
    pub(crate) height_inches: f64,
    pub(crate) filename: String,
    pub(crate) colorize: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct RawConnBlock {
    pub(crate) kind: u32,
    pub(crate) params: [f64; 3],
    pub(crate) target_slot: Option<u32>,
    pub(crate) extra_slot: Option<u32>,
    pub(crate) path1: Vec<u32>,
    pub(crate) path2: Vec<u32>,
}

#[derive(Debug, Clone)]
pub(crate) enum RawAttrValue {
    Nil,
    Bool(bool),
    Int32(i32),
    Float64(f64),
    Length(f64),
    String(String),
    Time(u32),
    Point3d([f64; 3]),
    Vector3d([f64; 3]),
    Array(Vec<RawAttrValue>),
}

#[derive(Debug, Clone)]
pub(crate) struct RawRenderingOptions {
    pub(crate) render_mode: Option<u32>,
    pub(crate) display_color_by_layer: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct RawShadowInfo {
    pub(crate) timestamp: u32,
    pub(crate) daylight_savings: bool,
    pub(crate) city: String,
    pub(crate) country: String,
    pub(crate) longitude: f64,
    pub(crate) latitude: f64,
    pub(crate) tz_offset: f64,
    pub(crate) north_vector: [f64; 3],
    pub(crate) flags: [u8; 4],
    pub(crate) light: u32,
    pub(crate) dark: u32,
    pub(crate) use_sun: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct RawDimStyle {
    pub(crate) font_slot: Option<u32>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct RawTextStyle {
    pub(crate) font_slot: Option<u32>,
}

/// Counts of classic records walked for stream alignment without a model representation.
#[derive(Debug, Clone, Default)]
pub(crate) struct SkippedCounts {
    pub(crate) polylines: u64,
    pub(crate) background_images: u64,
    pub(crate) watermarks: u64,
    pub(crate) component_thumbnails: u64,
    pub(crate) layer_textures: u64,
    pub(crate) relationships: u64,
    pub(crate) scene_axes: u64,
    pub(crate) scene_thumbnails: u64,
    pub(crate) style_sketchy: u64,
    pub(crate) schema_payloads: u64,
    pub(crate) conn_path2: u64,
    pub(crate) text_path1: u64,
    pub(crate) scene_extra_active_sections: u64,
    pub(crate) unverified_behaviour: u64,
    pub(crate) rare_attr_values: u64,
}

/// Top-level `CSketchUpModel` sections collected in stream order.
#[derive(Debug, Default)]
pub(crate) struct ParsedClassic {
    pub(crate) version: String,
    pub(crate) guid: [u8; 16],
    pub(crate) saved_path: String,
    pub(crate) timestamp: u32,
    pub(crate) header_flag: Option<u32>,
    pub(crate) description: String,
    pub(crate) preview_slot: Option<u32>,
    pub(crate) options: Vec<(String, Vec<(String, RawAttrValue)>)>,
    pub(crate) model_attrs_slot: Option<u32>,
    pub(crate) camera_slot: Option<u32>,
    pub(crate) inline_camera: Option<RawCamera>,
    pub(crate) rendering_options: Option<RawRenderingOptions>,
    pub(crate) material_slots: Vec<u32>,
    pub(super) layer_slots: Vec<u32>,
    pub(super) active_layer_slot: Option<u32>,
    pub(super) root_layer_folder_slots: Vec<u32>,
    pub(super) definition_slots: Vec<u32>,
    pub(crate) root_entity_slots: Vec<u32>,
    pub(crate) root_active_section_slot: Option<u32>,
    pub(crate) shadow_info: Option<RawShadowInfo>,
    pub(crate) page_slots: Vec<u32>,
    pub(crate) axes: Option<[[f64; 3]; 4]>,
    pub(crate) dim_style: Option<RawDimStyle>,
    pub(crate) text_style: Option<RawTextStyle>,
    pub(crate) font_slots: Vec<u32>,
    pub(crate) line_style_slots: Vec<u32>,
    pub(crate) style_slots: Vec<u32>,
    pub(crate) active_style_slot: Option<u32>,
    pub(crate) working_style_slot: Option<u32>,
    pub(crate) schema_slots: Vec<u32>,
    pub(crate) slots: Vec<RawSlot>,
    pub(crate) skipped: SkippedCounts,
    pub(crate) stop_reason: Option<String>,
}
