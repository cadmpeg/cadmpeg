// SPDX-License-Identifier: Apache-2.0
//! Typed ISO 14739-1 `FileStructureGlobals` (`303`) entities.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::common::{
    ContentPrcBase, ContentPrcRefBase, MiscTransformation, RepresentationItemContent, SurfacePlane,
    Transform2d, Uuid128,
};
use super::tess::TessMarkup;

/// One font size and style entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FontKey {
    pub(crate) font_size: u32,
    pub(crate) font_attributes: i8,
}

/// Font key list grouped under one font family and character set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FontKeysSameFont {
    pub(crate) font_name: String,
    pub(crate) character_set: u32,
    pub(crate) keys: Vec<FontKey>,
}

/// Normalized RGB color entry (`[0.0, 1.0]`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RgbColor {
    pub(crate) r: f64,
    pub(crate) g: f64,
    pub(crate) b: f64,
}

/// `PRC_TYPE_GRAPH_Picture` (`703`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Picture {
    pub(crate) base: ContentPrcBase,
    pub(crate) format: u32,
    pub(crate) biased_uncompressed_file_index: u32,
    pub(crate) pixel_width: u32,
    pub(crate) pixel_height: u32,
}

/// `PRC_TYPE_GRAPH_TextureTransformation` (`713`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TextureTransformation {
    pub(crate) invert_s: bool,
    pub(crate) invert_t: bool,
    pub(crate) transform: Option<Transform2d>,
}

/// `PRC_TYPE_GRAPH_TextureDefinition` (`712`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextureDefinition {
    pub(crate) base: ContentPrcRefBase,
    pub(crate) biased_picture_index: u32,
    pub(crate) texture_dimension: i8,
    pub(crate) mapping_type: i32,
    pub(crate) mapping_operator: Option<i32>,
    pub(crate) mapping_transform: Option<MiscTransformation>,
    pub(crate) mapping_attributes: u32,
    pub(crate) mapping_intensities: Vec<f64>,
    pub(crate) mapping_components: Vec<i8>,
    pub(crate) texture_function: i32,
    pub(crate) blend_src: Option<f64>,
    pub(crate) blend_src_rgb: i32,
    pub(crate) blend_dst_rgb: Option<i32>,
    pub(crate) blend_src_alpha: i32,
    pub(crate) blend_dst_alpha: Option<i32>,
    pub(crate) application_mode: i8,
    pub(crate) alpha_test: Option<i32>,
    pub(crate) alpha_test_reference: Option<f64>,
    pub(crate) wrapping_mode_s: i32,
    pub(crate) wrapping_mode_t: Option<i32>,
    pub(crate) wrapping_mode_r: Option<i32>,
    pub(crate) texture_transform: Option<TextureTransformation>,
}

/// `PRC_TYPE_GRAPH_Material` (`702`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MaterialGeneric {
    pub(crate) base: ContentPrcRefBase,
    pub(crate) biased_ambient_index: u32,
    pub(crate) biased_diffuse_index: u32,
    pub(crate) biased_emissive_index: u32,
    pub(crate) biased_specular_index: u32,
    pub(crate) shininess: f64,
    pub(crate) ambient_alpha: f64,
    pub(crate) diffuse_alpha: f64,
    pub(crate) emissive_alpha: f64,
    pub(crate) specular_alpha: f64,
}

/// `PRC_TYPE_GRAPH_TextureApplication` (`711`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextureApplication {
    pub(crate) base: ContentPrcRefBase,
    pub(crate) biased_material_generic_index: u32,
    pub(crate) biased_texture_definition_index: u32,
    pub(crate) biased_next_texture_index: u32,
    pub(crate) biased_uv_coordinates_index: u32,
}

/// Entry in the `materials` table of `FileStructureGlobals`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MaterialEntry {
    Generic(MaterialGeneric),
    TextureApp(TextureApplication),
}

/// `PRC_TYPE_GRAPH_LinePattern` (`721`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LinePattern {
    pub(crate) base: ContentPrcRefBase,
    pub(crate) lengths: Vec<f64>,
    pub(crate) start_offset: f64,
    pub(crate) is_real_length: bool,
}

/// `PRC_TYPE_GRAPH_Style` (`701`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Style {
    pub(crate) base: ContentPrcRefBase,
    pub(crate) line_width: f64,
    pub(crate) is_vpicture: bool,
    pub(crate) biased_pattern_index: u32,
    pub(crate) is_material: bool,
    pub(crate) biased_color_index: u32,
    pub(crate) transparency: Option<u8>,
    pub(crate) additional_params: [Option<u8>; 3],
}

/// One hatch line inside a [`HatchingPattern`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HatchingLine {
    pub(crate) start: [f64; 2],
    pub(crate) end: [f64; 2],
    pub(crate) angle: f64,
    pub(crate) biased_style_index: i32,
}

/// Entry in the `fill_patterns` table (`723`–`726`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FillPattern {
    Dotting {
        base: ContentPrcRefBase,
        biased_next_pattern_index: u32,
        pitch: f64,
        is_offset: bool,
        biased_color_index: i32,
    },
    Hatching {
        base: ContentPrcRefBase,
        biased_next_pattern_index: u32,
        lines: Vec<HatchingLine>,
    },
    Solid {
        base: ContentPrcRefBase,
        biased_next_pattern_index: u32,
        is_material: bool,
        biased_index: u32,
    },
    Vpicture {
        base: ContentPrcRefBase,
        biased_next_pattern_index: u32,
        size: [f64; 2],
        markup: TessMarkup,
    },
}

/// `PRC_TYPE_RI_CoordinateSystem` (`240`) stored in globals or tree.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CoordinateSystemItem {
    pub(crate) item_content: RepresentationItemContent,
    pub(crate) transform: MiscTransformation,
    pub(crate) user_data_bits: u32,
}

/// Light entity (`731`–`734`) inside [`SceneDisplayParameters`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Light {
    Ambient {
        base: ContentPrcRefBase,
        biased_ambient_index: u32,
        biased_diffuse_index: u32,
        biased_specular_index: u32,
    },
    Point {
        base: ContentPrcRefBase,
        biased_ambient_index: u32,
        biased_diffuse_index: u32,
        biased_specular_index: u32,
        location: [f64; 3],
        attenuation: [f64; 3],
    },
    Directional {
        base: ContentPrcRefBase,
        biased_ambient_index: u32,
        biased_diffuse_index: u32,
        biased_specular_index: u32,
        direction: [f64; 3],
        intensity: Option<f64>,
    },
    Spot {
        base: ContentPrcRefBase,
        biased_ambient_index: u32,
        biased_diffuse_index: u32,
        biased_specular_index: u32,
        location: [f64; 3],
        attenuation: [f64; 3],
        direction: [f64; 3],
        fall_off_angle: f64,
        fall_off_exponent: f64,
    },
}

/// `PRC_TYPE_GRAPH_Camera` (`742`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Camera {
    pub(crate) base: ContentPrcRefBase,
    pub(crate) is_orthographic: bool,
    pub(crate) position: [f64; 3],
    pub(crate) look: [f64; 3],
    pub(crate) up: [f64; 3],
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) ratio: f64,
    pub(crate) clip_near: f64,
    pub(crate) clip_far: f64,
    pub(crate) zoom: f64,
}

/// `PRC_TYPE_GRAPH_SceneDisplayParameters` (`741`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SceneDisplayParameters {
    pub(crate) base: ContentPrcRefBase,
    pub(crate) is_active: bool,
    pub(crate) lights: Vec<Light>,
    pub(crate) camera: Option<Camera>,
    pub(crate) rotation_center: Option<[f64; 3]>,
    pub(crate) clipping_planes: Vec<SurfacePlane>,
    pub(crate) biased_background_style_index: u32,
    pub(crate) biased_default_style_index: u32,
    pub(crate) default_styles_per_type: Vec<(u32, u32)>,
    pub(crate) is_absolute: Option<bool>,
}

/// Complete `PRC_TYPE_ASM_FileStructureGlobals` (`303`) section.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct FileStructureGlobals {
    pub(crate) base: ContentPrcBase,
    pub(crate) referenced_file_structures: Vec<Uuid128>,
    pub(crate) tessellation_chord_height_ratio: f64,
    pub(crate) tessellation_angle_degree: f64,
    pub(crate) default_font_family_name: String,
    pub(crate) font_keys: Vec<FontKeysSameFont>,
    pub(crate) colors: Vec<RgbColor>,
    pub(crate) pictures: Vec<Picture>,
    pub(crate) textures: Vec<TextureDefinition>,
    pub(crate) materials: Vec<MaterialEntry>,
    pub(crate) line_patterns: Vec<LinePattern>,
    pub(crate) styles: Vec<Style>,
    pub(crate) fill_patterns: Vec<FillPattern>,
    pub(crate) reference_coordinate_systems: Vec<CoordinateSystemItem>,
    pub(crate) user_data_bits: u32,
}
