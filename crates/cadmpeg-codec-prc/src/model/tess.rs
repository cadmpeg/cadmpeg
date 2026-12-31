// SPDX-License-Identifier: Apache-2.0
//! Typed ISO 14739-1 `FileStructureTessellation` (`305`) entities.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::common::ContentPrcBase;

/// `ContentBaseTessData`.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ContentBaseTessData {
    pub(crate) is_calculated: bool,
    pub(crate) coordinates: Vec<f64>,
}

/// Vertex color payload attached to a tessellated face or wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VertexColors {
    pub(crate) is_rgba: bool,
    pub(crate) is_segment_color: Option<bool>,
    pub(crate) is_optimized: bool,
    /// Flat RGB or RGBA bytes when decoded.
    pub(crate) bytes: Vec<u8>,
}

/// `PRC_TYPE_TESS_Face` (`174`).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct TessFace {
    pub(crate) line_attributes: Vec<u32>,
    pub(crate) start_of_wire_data: u32,
    pub(crate) sizes_wire: Vec<u32>,
    pub(crate) used_entities_flag: u32,
    pub(crate) start_triangulated: u32,
    pub(crate) triangulated_data: Vec<u32>,
    pub(crate) number_of_textured_coordinate_indices: u32,
    pub(crate) vertex_colors: Option<VertexColors>,
    pub(crate) behavior: Option<u32>,
}

/// `PRC_TYPE_TESS_3D` (`172`).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Tess3d {
    pub(crate) base: ContentBaseTessData,
    pub(crate) has_faces: bool,
    pub(crate) has_loops: bool,
    pub(crate) must_calculate_normals: bool,
    pub(crate) normal_recalculation_flags: Option<i8>,
    pub(crate) crease_angle: Option<f64>,
    pub(crate) normal_coordinates: Vec<f64>,
    pub(crate) wire_indices: Vec<u32>,
    pub(crate) triangulated_indices: Vec<u32>,
    pub(crate) faces: Vec<TessFace>,
    pub(crate) texture_coordinates: Vec<f64>,
}

/// `BinaryTextureData` inside compressed tessellation.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct BinaryTextureData {
    pub(crate) data: Vec<u8>,
    pub(crate) last_integer_used_bit_number: u32,
}

/// `CompressedTextureParameter` inside compressed tessellation.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct CompressedTextureParameter {
    pub(crate) binary: BinaryTextureData,
    pub(crate) references: Vec<u32>,
    pub(crate) tolerance: f64,
    pub(crate) parameters: Vec<f32>,
}

/// `PRC_TYPE_TESS_3D_Compressed` (`173`).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Tess3dCompressed {
    pub(crate) has_faces: bool,
    pub(crate) tolerance: f64,
    pub(crate) origin: Option<[f32; 3]>,
    pub(crate) points: Vec<i32>,
    pub(crate) edge_status: Vec<u8>,
    pub(crate) triangle_faces: Vec<u32>,
    pub(crate) point_is_reference: Vec<bool>,
    pub(crate) point_references: Vec<u32>,
    pub(crate) must_recalculate_normals: bool,
    pub(crate) normal_is_reversed: Vec<bool>,
    pub(crate) crease_angle: Option<f64>,
    pub(crate) normal_recalculation_flags: Option<i8>,
    pub(crate) normal_angle_number_of_bits: Option<u8>,
    pub(crate) normal_binary_data: Vec<bool>,
    pub(crate) normal_angles: Vec<u16>,
    pub(crate) is_face_planar: Vec<bool>,
    pub(crate) point_color_on_face: Option<Vec<bool>>,
    pub(crate) point_colors: Vec<u8>,
    pub(crate) multi_line_attr_on_face: Option<Vec<bool>>,
    pub(crate) line_attributes: Vec<u16>,
    pub(crate) texture: Option<CompressedTextureParameter>,
    pub(crate) all_faces_have_texture: bool,
    pub(crate) face_has_texture: Vec<bool>,
    pub(crate) behaviors: Option<Vec<u8>>,
}

/// `PRC_TYPE_TESS_3D_Wire` (`175`).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Tess3dWire {
    pub(crate) base: ContentBaseTessData,
    pub(crate) wire_indices: Vec<u32>,
    pub(crate) vertex_colors: Option<VertexColors>,
}

/// `PRC_TYPE_TESS_Markup` (`176`).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct TessMarkup {
    pub(crate) base: ContentBaseTessData,
    pub(crate) codes: Vec<u32>,
    pub(crate) text_strings: Vec<String>,
    pub(crate) label: String,
    pub(crate) behavior: i8,
}

/// One entry in `FileStructureTessellation`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TessItem {
    Solid(Tess3d),
    SolidCompressed(Box<Tess3dCompressed>),
    Wire(Tess3dWire),
    Markup(TessMarkup),
}

/// Tessellation entries left unread after one of them failed; entries have no
/// length, so nothing after the failure can be located.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnreadEntries {
    pub(crate) count: usize,
    pub(crate) error: String,
}

/// Complete `PRC_TYPE_ASM_FileStructureTessellation` (`305`) section.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct FileStructureTessellation {
    pub(crate) base: ContentPrcBase,
    pub(crate) items: Vec<TessItem>,
    pub(crate) user_data_bits: u32,
    /// Why reading stopped, when entries after `items` could not be read.
    pub(crate) unread: Option<UnreadEntries>,
}
