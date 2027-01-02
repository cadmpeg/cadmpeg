// SPDX-License-Identifier: Apache-2.0
//! Bounded ECMA-363 Universal 3D (`.u3d`) binary framing, header parsing,
//! modifier-chain expansion, metadata extraction, and uncompressed base-mesh
//! decoding.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{
    index_from_u64, u64_from_index, ArenaClass, DecodeContext, ParseError, View, WorkBudget,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};

use crate::bitstream::{BitStreamReader, MAX_AC_WORK};
use crate::loss::U3dLossCode;
use crate::texture::{
    self, U3dTextureContinuation, U3dTextureDeclaration, MAX_TEXTURES_PER_STREAM,
};

/// Four-byte file header block type signature (`0x0044_3355` little-endian =
/// ASCII `"U3D\0"`).
pub(crate) const U3D_MAGIC: &[u8; 4] = b"U3D\0";

/// Block type code for the ECMA-363 File Header Block (`"U3D\0"` LE).
pub(crate) const BLOCK_FILE_HEADER: u32 = 0x0044_3355;

/// Fixed byte length of every U3D block header (`block_type` + `data_size` +
/// `meta_data_size`).
pub(crate) const BLOCK_HEADER_LEN: usize = 12;

/// Minimum byte length of a valid File Header Block (`12`-byte block header +
/// `24`-byte base File Header data).
pub(crate) const MIN_HEADER_PREFIX_LEN: usize = 36;

/// Minimum File Header data section size without the optional units scalar.
const MIN_HEADER_DATA_LEN: usize = 24;

/// Minimum File Header data section size when `PROFILE_DEFINED_UNITS` is set.
const DEFINED_UNITS_HEADER_DATA_LEN: usize = 32;

/// ECMA-363 Profile Identifier flag: Extensible profile.
pub(crate) const PROFILE_EXTENSIBLE: u32 = 0x0000_0002;
/// ECMA-363 Profile Identifier flag: No compression mode (uncompressed
/// bit-stream).
pub(crate) const PROFILE_NO_COMPRESSION: u32 = 0x0000_0004;
/// ECMA-363 Profile Identifier flag: Defined units (`F64` units scaling factor
/// follows `Character Encoding`).
pub(crate) const PROFILE_DEFINED_UNITS: u32 = 0x0000_0008;

/// Maximum admitted File Header data section length.
// resource-cap: MAX_HEADER_DATA_BYTES = 2
const MAX_HEADER_DATA_BYTES: usize = 4_096;

/// Maximum admitted File Header metadata section length during prefix probing.
// resource-cap: MAX_HEADER_META_BYTES = 2
const MAX_HEADER_META_BYTES: usize = 16 * 1024 * 1024;

/// Maximum metadata key-value pairs parsed from one metadata section.
// resource-cap: MAX_METADATA_PAIRS = 2
const MAX_METADATA_PAIRS: usize = 4_096;

/// Maximum work steps across all top-level and modifier-chain blocks per U3D
/// stream.
// resource-cap: MAX_U3D_BLOCK_WORK = 4
pub(crate) const MAX_U3D_BLOCK_WORK: usize = 1 << 20;

/// Maximum block summaries retained for `cadmpeg inspect` per U3D stream.
// resource-cap: MAX_RECORDED_BLOCKS = 2
const MAX_RECORDED_BLOCKS: usize = 4_096;

/// Maximum nested modifier blocks unpacked from one `ModifierChain` block.
// resource-cap: MAX_MODIFIERS_PER_CHAIN = 2
const MAX_MODIFIERS_PER_CHAIN: usize = 4_096;

/// Maximum parent links read from one U3D scene node block.
// resource-cap: MAX_NODE_PARENTS = 2
const MAX_NODE_PARENTS: usize = 1_024;

/// Maximum shading descriptions read from one mesh/point/line declaration.
// resource-cap: MAX_SHADING_DESCRIPTIONS = 2
const MAX_SHADING_DESCRIPTIONS: usize = 4_096;

/// Maximum texture coordinate layers admitted per shading description.
// resource-cap: MAX_TEXTURE_LAYERS = 2
const MAX_TEXTURE_LAYERS: usize = 64;

/// Maximum base mesh positions admitted per uncompressed base mesh block.
// resource-cap: MAX_BASE_MESH_POSITIONS = 2
const MAX_BASE_MESH_POSITIONS: usize = 2_000_000;

/// Maximum base mesh faces admitted per uncompressed base mesh block.
// resource-cap: MAX_BASE_MESH_FACES = 2
const MAX_BASE_MESH_FACES: usize = 4_000_000;

/// Maximum points admitted per point set continuation block.
// resource-cap: MAX_POINTS = 2
const MAX_POINTS: usize = 2_000_000;

/// Maximum line segments admitted per line set continuation block.
// resource-cap: MAX_LINES = 2
const MAX_LINES: usize = 2_000_000;

/// Maximum shader texture layers parsed per `Lit Texture Shader` block.
// resource-cap: MAX_SHADER_TEXTURE_LAYERS = 2
const MAX_SHADER_TEXTURE_LAYERS: usize = 8;

/// Dynamic arithmetic context IDs for ECMA-363 continuations (`< 0x0400`).
const CTX_SHADING_ID: u32 = 0x0001;
const CTX_BASE_POS_IDX: u32 = 0x0002;
const CTX_BASE_NORM_IDX: u32 = 0x0003;
const CTX_BASE_DIFFUSE_IDX: u32 = 0x0004;
const CTX_BASE_SPECULAR_IDX: u32 = 0x0005;
const CTX_BASE_TEXCOORD_IDX: u32 = 0x0006;
const CTX_PROG_SPLIT_IDX: u32 = 0x0010;
const CTX_PROG_SIGN: u32 = 0x0011;
const CTX_PROG_POS_DIFF: u32 = 0x0012;
const CTX_PROG_NORM_COUNT: u32 = 0x0013;
const CTX_PROG_NORM_DIFF: u32 = 0x0014;
const CTX_PROG_NEW_FACE_COUNT: u32 = 0x0015;
const CTX_PROG_UPD_FACE_COUNT: u32 = 0x0016;
const CTX_PROG_FACE_IDX: u32 = 0x0017;
const CTX_PROG_CORNER_SLOT: u32 = 0x0018;
const CTX_PROG_TEX_FLAG: u32 = 0x0019;
const CTX_PROG_TEX_COUNT: u32 = 0x001A;
const CTX_PROG_TEX_DIFF: u32 = 0x001B;
const CTX_POINT_SIGN: u32 = 0x0020;
const CTX_POINT_POS_DIFF: u32 = 0x0021;
const CTX_POINT_NORM_DIFF: u32 = 0x0022;
const CTX_POINT_SHADING_ID: u32 = 0x0023;
const CTX_LINE_SIGN: u32 = 0x0030;
const CTX_LINE_POS_DIFF: u32 = 0x0031;
const CTX_LINE_SEG_START: u32 = 0x0032;
const CTX_LINE_SEG_END: u32 = 0x0033;
const CTX_LINE_SHADING_ID: u32 = 0x0034;

/// Maximum material entries parsed from one `MaterialResource` block.
// resource-cap: MAX_MATERIALS_PER_BLOCK = 2
const MAX_MATERIALS_PER_BLOCK: usize = 4_096;

/// Maximum resource entries parsed from one Light/View resource block.
// resource-cap: MAX_RESOURCES_PER_BLOCK = 2
const MAX_RESOURCES_PER_BLOCK: usize = 4_096;

/// Local parse error converted into [`CodecError`].
struct U3dParseError(String);

impl From<ParseError> for U3dParseError {
    fn from(error: ParseError) -> Self {
        Self(CodecError::from(error).to_string())
    }
}

impl From<U3dParseError> for CodecError {
    fn from(error: U3dParseError) -> Self {
        Self::Malformed(error.0)
    }
}

/// Classification of ECMA-363 block types (§9.4–§9.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum U3dBlockKind {
    FileHeader,
    FileReference,
    ModifierChain,
    PriorityUpdate,
    NewObjectType,
    GroupNode,
    ModelNode,
    LightNode,
    ViewNode,
    ClodMeshDeclaration,
    PointSetDeclaration,
    LineSetDeclaration,
    ClodBaseMeshContinuation,
    ClodProgressiveMeshContinuation,
    PointSetContinuation,
    LineSetContinuation,
    Glyph2dModifier,
    SubdivisionModifier,
    AnimationModifier,
    BoneWeightModifier,
    ShadingModifier,
    ClodModifier,
    LightResource,
    ViewResource,
    LitTextureShader,
    MaterialResource,
    TextureDeclaration,
    MotionResource,
    TextureContinuation,
    Extension(u32),
    Unknown(u32),
}

impl U3dBlockKind {
    pub(crate) const fn from_raw(raw: u32) -> Self {
        match raw {
            0x0044_3355 => Self::FileHeader,
            0xFFFF_FF12 => Self::FileReference,
            0xFFFF_FF14 => Self::ModifierChain,
            0xFFFF_FF15 => Self::PriorityUpdate,
            0xFFFF_FF16 => Self::NewObjectType,
            0xFFFF_FF21 => Self::GroupNode,
            0xFFFF_FF22 => Self::ModelNode,
            0xFFFF_FF23 => Self::LightNode,
            0xFFFF_FF24 => Self::ViewNode,
            0xFFFF_FF31 => Self::ClodMeshDeclaration,
            0xFFFF_FF36 => Self::PointSetDeclaration,
            0xFFFF_FF37 => Self::LineSetDeclaration,
            0xFFFF_FF3B => Self::ClodBaseMeshContinuation,
            0xFFFF_FF3C => Self::ClodProgressiveMeshContinuation,
            0xFFFF_FF3E => Self::PointSetContinuation,
            0xFFFF_FF3F => Self::LineSetContinuation,
            0xFFFF_FF41 => Self::Glyph2dModifier,
            0xFFFF_FF42 => Self::SubdivisionModifier,
            0xFFFF_FF43 => Self::AnimationModifier,
            0xFFFF_FF44 => Self::BoneWeightModifier,
            0xFFFF_FF45 => Self::ShadingModifier,
            0xFFFF_FF46 => Self::ClodModifier,
            0xFFFF_FF51 => Self::LightResource,
            0xFFFF_FF52 => Self::ViewResource,
            0xFFFF_FF53 => Self::LitTextureShader,
            0xFFFF_FF54 => Self::MaterialResource,
            0xFFFF_FF55 => Self::TextureDeclaration,
            0xFFFF_FF56 => Self::MotionResource,
            0xFFFF_FF5C => Self::TextureContinuation,
            0x0000_0100..=0x00FF_FFFF => Self::Extension(raw),
            other => Self::Unknown(other),
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::FileHeader => "file-header",
            Self::FileReference => "file-reference",
            Self::ModifierChain => "modifier-chain",
            Self::PriorityUpdate => "priority-update",
            Self::NewObjectType => "new-object-type",
            Self::GroupNode => "group-node",
            Self::ModelNode => "model-node",
            Self::LightNode => "light-node",
            Self::ViewNode => "view-node",
            Self::ClodMeshDeclaration => "clod-mesh-declaration",
            Self::PointSetDeclaration => "point-set-declaration",
            Self::LineSetDeclaration => "line-set-declaration",
            Self::ClodBaseMeshContinuation => "clod-base-mesh-continuation",
            Self::ClodProgressiveMeshContinuation => "clod-progressive-mesh-continuation",
            Self::PointSetContinuation => "point-set-continuation",
            Self::LineSetContinuation => "line-set-continuation",
            Self::Glyph2dModifier => "glyph-2d-modifier",
            Self::SubdivisionModifier => "subdivision-modifier",
            Self::AnimationModifier => "animation-modifier",
            Self::BoneWeightModifier => "bone-weight-modifier",
            Self::ShadingModifier => "shading-modifier",
            Self::ClodModifier => "clod-modifier",
            Self::LightResource => "light-resource",
            Self::ViewResource => "view-resource",
            Self::LitTextureShader => "lit-texture-shader",
            Self::MaterialResource => "material-resource",
            Self::TextureDeclaration => "texture-declaration",
            Self::MotionResource => "motion-resource",
            Self::TextureContinuation => "texture-continuation",
            Self::Extension(_) => "extension-block",
            Self::Unknown(_) => "unknown-block",
        }
    }
}

/// One key-value metadata entry from a U3D block's Meta Data section (§9.2.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct U3dMetadataEntry {
    pub(crate) key: String,
    pub(crate) value: U3dMetadataValue,
}

/// Typed value inside a U3D metadata entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum U3dMetadataValue {
    String(String),
    BinaryLen(usize),
}

/// Parsed ECMA-363 File Header Block (`0x0044_3355`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct U3dFileHeader {
    pub(crate) major_version: i16,
    pub(crate) minor_version: i16,
    pub(crate) profile_identifier: u32,
    pub(crate) declaration_size: u32,
    pub(crate) file_size: u64,
    pub(crate) character_encoding: u32,
    pub(crate) units_scaling_factor: Option<f64>,
    pub(crate) header_data_size: u32,
    pub(crate) header_meta_size: u32,
    pub(crate) first_body_offset: usize,
    pub(crate) metadata: Vec<U3dMetadataEntry>,
}

impl U3dFileHeader {
    pub(crate) const fn no_compression(&self) -> bool {
        (self.profile_identifier & PROFILE_NO_COMPRESSION) != 0
    }

    pub(crate) fn profile_flags_label(&self) -> String {
        let mut flags = Vec::new();
        if (self.profile_identifier & PROFILE_EXTENSIBLE) != 0 {
            flags.push("extensible");
        }
        if (self.profile_identifier & PROFILE_NO_COMPRESSION) != 0 {
            flags.push("no-compression");
        }
        if (self.profile_identifier & PROFILE_DEFINED_UNITS) != 0 {
            flags.push("defined-units");
        }
        if flags.is_empty() {
            "base".to_owned()
        } else {
            flags.join("+")
        }
    }
}

/// Summary of one framed U3D block for `cadmpeg inspect`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct U3dBlockSummary {
    pub(crate) kind: U3dBlockKind,
    pub(crate) raw_type: u32,
    pub(crate) data_size: u32,
    pub(crate) meta_size: u32,
    pub(crate) in_modifier_chain: Option<String>,
    pub(crate) object_name: Option<String>,
}

/// Scene node category in ECMA-363 §9.5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum U3dNodeKind {
    Group,
    Model,
    Light,
    View,
}

/// One parent link on a U3D scene node (§9.5.1).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct U3dParentLink {
    pub(crate) parent_name: String,
    pub(crate) matrix: [f32; 16],
}

/// Parsed U3D scene node block (`0xFFFF_FF21`..=`0xFFFF_FF24`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct U3dNode {
    pub(crate) kind: U3dNodeKind,
    pub(crate) name: String,
    pub(crate) parents: Vec<U3dParentLink>,
    pub(crate) resource_name: Option<String>,
    pub(crate) visibility: Option<u32>,
}

/// One shading description row inside a CLOD Mesh Declaration (§9.6.1.1.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct U3dShadingDesc {
    pub(crate) attributes: u32,
    pub(crate) texture_layer_count: u32,
}

impl U3dShadingDesc {
    pub(crate) const fn uses_diffuse_colors(&self) -> bool {
        (self.attributes & 0x0000_0001) != 0
    }

    pub(crate) const fn uses_specular_colors(&self) -> bool {
        (self.attributes & 0x0000_0002) != 0
    }
}

/// Parsed `CLOD Mesh Declaration` block (`0xFFFF_FF31`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct U3dMeshDeclaration {
    pub(crate) name: String,
    pub(crate) chain_index: u32,
    pub(crate) exclude_normals: bool,
    pub(crate) face_count: u32,
    pub(crate) position_count: u32,
    pub(crate) normal_count: u32,
    pub(crate) diffuse_color_count: u32,
    pub(crate) specular_color_count: u32,
    pub(crate) texcoord_count: u32,
    pub(crate) shadings: Vec<U3dShadingDesc>,
    pub(crate) min_resolution: u32,
    pub(crate) max_resolution: u32,
    pub(crate) inv_quant_pos: f32,
    pub(crate) inv_quant_norm: f32,
    pub(crate) inv_quant_tex: f32,
    pub(crate) bone_count: u32,
}

/// Parsed `CLOD Base Mesh Continuation` block (`0xFFFF_FF3B`), optionally
/// refined by `CLOD Progressive Mesh Continuation` (`0xFFFF_FF3C`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct U3dBaseMesh {
    pub(crate) name: String,
    pub(crate) chain_index: u32,
    pub(crate) base_face_count: u32,
    pub(crate) base_position_count: u32,
    pub(crate) base_normal_count: u32,
    pub(crate) positions: Vec<[f64; 3]>,
    pub(crate) normals: Vec<[f64; 3]>,
    pub(crate) diffuse_colors: Vec<[f64; 4]>,
    pub(crate) texcoords: Vec<[f64; 2]>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) face_shading_ids: Vec<u32>,
    pub(crate) corner_normals: Option<Vec<[[f64; 3]; 3]>>,
    pub(crate) corner_diffuse_colors: Option<Vec<[[f64; 4]; 3]>>,
    pub(crate) corner_texcoords: Option<Vec<[[f64; 2]; 3]>>,
    pub(crate) compressed_faces_pending: bool,
    pub(crate) progressive_texcoord_diffs_omitted: bool,
}

/// Parsed `Point Set` or `Line Set` declaration summary.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct U3dPrimitiveSetDeclaration {
    pub(crate) name: String,
    pub(crate) chain_index: u32,
    pub(crate) element_count: u32,
    pub(crate) position_count: u32,
    pub(crate) normal_count: u32,
    pub(crate) inv_quant_pos: f32,
    pub(crate) inv_quant_norm: f32,
}

/// Decoded `Point Set Continuation` geometry (`0xFFFF_FF3E`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct U3dPointSet {
    pub(crate) name: String,
    pub(crate) positions: Vec<[f64; 3]>,
    pub(crate) normals: Vec<[f64; 3]>,
}

/// One segment in a decoded `Line Set Continuation` (`0xFFFF_FF3F`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct U3dLineSegment {
    pub(crate) start: u32,
    pub(crate) end: u32,
}

/// Decoded `Line Set Continuation` geometry (`0xFFFF_FF3F`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct U3dLineSet {
    pub(crate) name: String,
    pub(crate) positions: Vec<[f64; 3]>,
    pub(crate) segments: Vec<U3dLineSegment>,
}

/// Parsed `Material Resource` entry (`0xFFFF_FF54`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct U3dMaterial {
    pub(crate) name: String,
    pub(crate) ambient: [f32; 3],
    pub(crate) diffuse: [f32; 3],
    pub(crate) specular: [f32; 3],
    pub(crate) emissive: [f32; 3],
    pub(crate) reflectivity: f32,
    pub(crate) opacity: f32,
}

/// One texture layer entry inside a `Lit Texture Shader` block (`0xFFFF_FF53`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct U3dTextureLayer {
    pub(crate) channel_bit: u8,
    pub(crate) texture_name: String,
    pub(crate) repeat: Option<bool>,
}

/// Parsed `Lit Texture Shader` resource (`0xFFFF_FF53`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct U3dLitTextureShader {
    pub(crate) name: String,
    pub(crate) material_name: String,
    pub(crate) texture_layers: Vec<U3dTextureLayer>,
}

/// Parsed `Shading Modifier` block (`0xFFFF_FF45`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct U3dShadingModifier {
    pub(crate) name: String,
    pub(crate) shader_lists: Vec<Vec<String>>,
}

/// Full parsed inventory and decoded base geometry of one U3D stream.
#[derive(Debug, Default)]
pub(crate) struct ParsedU3dStream {
    pub(crate) total_block_count: usize,
    pub(crate) blocks: Vec<U3dBlockSummary>,
    pub(crate) nodes: Vec<U3dNode>,
    pub(crate) mesh_declarations: BTreeMap<String, U3dMeshDeclaration>,
    pub(crate) base_meshes: Vec<U3dBaseMesh>,
    pub(crate) point_sets: Vec<U3dPrimitiveSetDeclaration>,
    pub(crate) line_sets: Vec<U3dPrimitiveSetDeclaration>,
    pub(crate) decoded_point_sets: Vec<U3dPointSet>,
    pub(crate) decoded_line_sets: Vec<U3dLineSet>,
    pub(crate) materials: Vec<U3dMaterial>,
    pub(crate) shaders: Vec<U3dLitTextureShader>,
    pub(crate) shading_modifiers: Vec<U3dShadingModifier>,
    pub(crate) shader_names: Vec<String>,
    pub(crate) texture_names: Vec<String>,
    pub(crate) texture_declarations: Vec<U3dTextureDeclaration>,
    pub(crate) texture_continuations: Vec<U3dTextureContinuation>,
    pub(crate) total_texture_bytes: usize,
    pub(crate) light_resource_count: usize,
    pub(crate) view_resource_count: usize,
    pub(crate) progressive_mesh_continuations: usize,
    pub(crate) progressive_mesh_failed: usize,
    pub(crate) point_set_continuations: usize,
    pub(crate) point_set_failed: usize,
    pub(crate) line_set_continuations: usize,
    pub(crate) line_set_failed: usize,
    pub(crate) unsupported_modifier_count: usize,
    pub(crate) unsupported_block_count: usize,
    pub(crate) block_metadata: Vec<U3dMetadataEntry>,
}

/// Cuts a stream payload at the size its file header declares, so that bytes a
/// container appends after the last block are not read as blocks.
pub(crate) fn trim_to_declared_size(view: View<'_>) -> View<'_> {
    let mut ignored = Vec::new();
    parse_file_header(view, &mut ignored)
        .ok()
        .and_then(|header| usize::try_from(header.file_size).ok())
        .filter(|&declared| declared <= view.window().len())
        .and_then(|declared| relative_child(view, 0, declared))
        .unwrap_or(view)
}

/// Slices a child [`View`] using offsets relative to `view.window()`.
pub(crate) fn relative_child(view: View<'_>, rel_start: usize, rel_end: usize) -> Option<View<'_>> {
    let abs_start = view.start().checked_add(rel_start)?;
    let abs_end = view.start().checked_add(rel_end)?;
    view.child(abs_start, abs_end)
}

/// Rounds a section length up to the next 4-byte boundary per ECMA-363 §9.2.
pub(crate) fn align4(len: usize) -> Option<usize> {
    let rem = len % 4;
    if rem == 0 {
        Some(len)
    } else {
        let pad = 4_usize.checked_sub(rem)?;
        len.checked_add(pad)
    }
}

/// Fast prefix plausibility check for standalone U3D binary streams and embedded
/// PDF payloads.
pub(crate) fn looks_like_u3d_header(bytes: &[u8]) -> bool {
    if bytes.len() < MIN_HEADER_PREFIX_LEN {
        return false;
    }
    if bytes.get(..4) != Some(U3D_MAGIC) {
        return false;
    }
    let Some(data_size) = View::u32_le_at(bytes, 4).and_then(|v| usize::try_from(v).ok()) else {
        return false;
    };
    let Some(meta_size) = View::u32_le_at(bytes, 8).and_then(|v| usize::try_from(v).ok()) else {
        return false;
    };
    if !(MIN_HEADER_DATA_LEN..=MAX_HEADER_DATA_BYTES).contains(&data_size)
        || meta_size > MAX_HEADER_META_BYTES
    {
        return false;
    }
    let Some(major_version) = View::i16_le_at(bytes, 12) else {
        return false;
    };
    let Some(minor_version) = View::i16_le_at(bytes, 14) else {
        return false;
    };
    if major_version < 0 || minor_version < 0 {
        return false;
    }
    let Some(profile_id) = View::u32_le_at(bytes, 16) else {
        return false;
    };
    if (profile_id & PROFILE_DEFINED_UNITS) != 0 {
        if data_size < DEFINED_UNITS_HEADER_DATA_LEN {
            return false;
        }
        let Some(units_end) = BLOCK_HEADER_LEN.checked_add(DEFINED_UNITS_HEADER_DATA_LEN) else {
            return false;
        };
        if bytes.len() >= units_end {
            let Some(units) = View::f64_le_at(bytes, 36) else {
                return false;
            };
            if !units.is_finite() || units <= 0.0 {
                return false;
            }
        }
    }
    let Some(file_size) = View::u64_le_at(bytes, 24) else {
        return false;
    };
    let Some(padded_data) = align4(data_size) else {
        return false;
    };
    let Some(padded_meta) = align4(meta_size) else {
        return false;
    };
    let Some(min_total) = BLOCK_HEADER_LEN
        .checked_add(padded_data)
        .and_then(|n| n.checked_add(padded_meta))
    else {
        return false;
    };
    file_size >= u64_from_index(min_total)
}

/// Parses the ECMA-363 File Header Block (`0x0044_3355`) from `root`.
pub(crate) fn parse_file_header(
    root: View<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<U3dFileHeader, CodecError> {
    parse_file_header_inner(root, losses).map_err(CodecError::from)
}

fn parse_file_header_inner(
    root: View<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<U3dFileHeader, U3dParseError> {
    let mut cursor = root;
    let block_type = cursor.req_u32_le()?;
    if block_type != BLOCK_FILE_HEADER {
        return Err(U3dParseError(format!(
            "expected U3D file header block type 0x{BLOCK_FILE_HEADER:08x}, found 0x{block_type:08x}"
        )));
    }
    let header_data_size = cursor.req_u32_le()?;
    let header_meta_size = cursor.req_u32_le()?;
    let data_len = usize::try_from(header_data_size)
        .map_err(|_| U3dParseError("U3D header data size exceeds usize".into()))?;
    let meta_len = usize::try_from(header_meta_size)
        .map_err(|_| U3dParseError("U3D header metadata size exceeds usize".into()))?;
    if !(MIN_HEADER_DATA_LEN..=MAX_HEADER_DATA_BYTES).contains(&data_len) {
        return Err(U3dParseError(format!(
            "U3D file header data size {data_len} outside {MIN_HEADER_DATA_LEN}..={MAX_HEADER_DATA_BYTES}"
        )));
    }
    if meta_len > MAX_HEADER_META_BYTES {
        return Err(U3dParseError(format!(
            "U3D file header metadata size {meta_len} exceeds limit {MAX_HEADER_META_BYTES}"
        )));
    }
    let padded_data = align4(data_len)
        .ok_or_else(|| U3dParseError("U3D file header data alignment overflow".into()))?;
    let padded_meta = align4(meta_len)
        .ok_or_else(|| U3dParseError("U3D file header metadata alignment overflow".into()))?;

    let data_end = BLOCK_HEADER_LEN
        .checked_add(data_len)
        .ok_or_else(|| U3dParseError("U3D file header data end overflow".into()))?;
    let meta_start = BLOCK_HEADER_LEN
        .checked_add(padded_data)
        .ok_or_else(|| U3dParseError("U3D file header metadata start overflow".into()))?;
    let meta_end = meta_start
        .checked_add(meta_len)
        .ok_or_else(|| U3dParseError("U3D file header metadata end overflow".into()))?;
    let first_body_offset = meta_start
        .checked_add(padded_meta)
        .ok_or_else(|| U3dParseError("U3D file header total length overflow".into()))?;

    let Some(mut data_view) = relative_child(root, BLOCK_HEADER_LEN, data_end) else {
        return Err(U3dParseError(
            "U3D file header data section is truncated".into(),
        ));
    };

    let major_version = data_view.req_i16_le()?;
    let minor_version = data_view.req_i16_le()?;
    if major_version < 0 || minor_version < 0 {
        return Err(U3dParseError(format!(
            "U3D file header version {major_version}.{minor_version} must be non-negative"
        )));
    }
    let profile_identifier = data_view.req_u32_le()?;
    let declaration_size = data_view.req_u32_le()?;
    let file_size = data_view.req_u64_le()?;
    let character_encoding = data_view.req_u32_le()?;

    let units_scaling_factor = if (profile_identifier & PROFILE_DEFINED_UNITS) != 0 {
        if data_len < DEFINED_UNITS_HEADER_DATA_LEN {
            return Err(U3dParseError(
                "U3D profile sets defined-units flag but header data is shorter than 32 bytes"
                    .into(),
            ));
        }
        let units = data_view.req_f64_le()?;
        if !units.is_finite() || units <= 0.0 {
            return Err(U3dParseError(format!(
                "U3D units scaling factor {units} must be finite and positive"
            )));
        }
        Some(units)
    } else {
        None
    };

    if file_size < u64_from_index(first_body_offset) {
        return Err(U3dParseError(format!(
            "U3D declared file size {file_size} is smaller than header block length {first_body_offset}"
        )));
    }

    let metadata = if meta_len > 0 {
        match relative_child(root, meta_start, meta_end) {
            Some(meta_view) => match parse_metadata_section(meta_view) {
                Ok(entries) => entries,
                Err(error) => {
                    losses.push(U3dLossCode::MetadataUnreadable.note(format!(
                        "U3D file header metadata section unreadable: {}",
                        error.0
                    )));
                    Vec::new()
                }
            },
            None => {
                losses.push(U3dLossCode::MetadataUnreadable.note(
                    "U3D file header metadata section truncated before stream end".to_owned(),
                ));
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };

    Ok(U3dFileHeader {
        major_version,
        minor_version,
        profile_identifier,
        declaration_size,
        file_size,
        character_encoding,
        units_scaling_factor,
        header_data_size,
        header_meta_size,
        first_body_offset,
        metadata,
    })
}

/// Walks all blocks in a U3D stream after `header` under `budget`.
pub(crate) fn parse_stream(
    decode_ctx: &DecodeContext<'_>,
    root: View<'_>,
    header: &U3dFileHeader,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<ParsedU3dStream, CodecError> {
    let mut parsed = ParsedU3dStream::default();
    let stream_len = root.window().len();
    let effective_end =
        index_from_u64(header.file_size).map_or(stream_len, |declared| declared.min(stream_len));

    let texture_budget = texture::new_texture_budget();
    let ctx = BlockWalkCtx {
        decode_ctx,
        root,
        limit: effective_end,
        chain_name: None,
        header,
        budget,
        texture_budget: &texture_budget,
    };

    let mut offset = header.first_body_offset;
    while offset < effective_end {
        if !budget.charge() {
            losses.push(U3dLossCode::BlockScanCapped.note(format!(
                "U3D block walk stopped at work budget ({MAX_U3D_BLOCK_WORK} steps)"
            )));
            break;
        }
        let Some(next_offset) = parse_block_with_ctx(&ctx, offset, &mut parsed, losses, given_up)?
        else {
            break;
        };
        if next_offset <= offset {
            break;
        }
        offset = next_offset;
    }

    Ok(parsed)
}

struct BlockWalkCtx<'a, 'b, 'c> {
    decode_ctx: &'b DecodeContext<'c>,
    root: View<'a>,
    limit: usize,
    chain_name: Option<&'b str>,
    header: &'b U3dFileHeader,
    budget: &'b WorkBudget,
    texture_budget: &'b WorkBudget,
}

fn parse_block_with_ctx(
    ctx: &BlockWalkCtx<'_, '_, '_>,
    offset: usize,
    parsed: &mut ParsedU3dStream,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<usize>, CodecError> {
    let Some(hdr_end) = offset.checked_add(BLOCK_HEADER_LEN) else {
        return Ok(None);
    };
    if hdr_end > ctx.limit {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "truncated U3D block header at byte offset {offset}"
        )));
        return Ok(None);
    }
    let Some(mut hdr_view) = relative_child(ctx.root, offset, hdr_end) else {
        return Ok(None);
    };
    let (Some(raw_type), Some(data_size), Some(meta_size)) =
        (hdr_view.u32_le(), hdr_view.u32_le(), hdr_view.u32_le())
    else {
        return Ok(None);
    };

    let Ok(data_len) = usize::try_from(data_size) else {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} data size exceeds usize"
        )));
        return Ok(None);
    };
    let Ok(meta_len) = usize::try_from(meta_size) else {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} metadata size exceeds usize"
        )));
        return Ok(None);
    };
    let Some(padded_data) = align4(data_len) else {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} data padding overflow"
        )));
        return Ok(None);
    };
    let Some(padded_meta) = align4(meta_len) else {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} metadata padding overflow"
        )));
        return Ok(None);
    };
    let Some(data_end) = hdr_end.checked_add(data_len) else {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} data end overflow"
        )));
        return Ok(None);
    };
    let Some(meta_start) = hdr_end.checked_add(padded_data) else {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} metadata start overflow"
        )));
        return Ok(None);
    };
    let Some(meta_end) = meta_start.checked_add(meta_len) else {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} metadata end overflow"
        )));
        return Ok(None);
    };
    let Some(next_offset) = meta_start.checked_add(padded_meta) else {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} total size overflow"
        )));
        return Ok(None);
    };

    if data_end > ctx.limit || meta_end > ctx.limit {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} extends past stream end ({} bytes)",
            ctx.limit
        )));
        return Ok(None);
    }

    let kind = U3dBlockKind::from_raw(raw_type);
    let Some(next_total) = parsed.total_block_count.checked_add(1) else {
        losses.push(U3dLossCode::BlockScanCapped.note("U3D block count overflow".to_owned()));
        return Ok(None);
    };
    parsed.total_block_count = next_total;

    if meta_len > 0 {
        if let Some(meta_view) = relative_child(ctx.root, meta_start, meta_end) {
            match ctx
                .decode_ctx
                .run_part(|| parse_metadata_section(meta_view).map_err(CodecError::from))?
            {
                Ok(entries) => {
                    for entry in entries {
                        if parsed.block_metadata.len() < MAX_METADATA_PAIRS {
                            parsed.block_metadata.push(entry);
                        }
                    }
                }
                Err(error) => {
                    let part = Part::new("u3d", "block-metadata", meta_view, [ArenaClass::Model])
                        .named(format!("block-0x{raw_type:08x}@{offset}"))
                        .digest_only();
                    let note = format!(
                        "U3D block 0x{raw_type:08x} at offset {offset} metadata unreadable: {error}"
                    );
                    given_up.push(
                        ctx.decode_ctx
                            .give_up_part(part, Cause::Unreadable, error)?,
                    );
                    losses.push(U3dLossCode::MetadataUnreadable.note(note));
                }
            }
        }
    }

    let Some(data_view) = relative_child(ctx.root, hdr_end, data_end) else {
        return Ok(None);
    };
    let summary_idx = if parsed.blocks.len() < MAX_RECORDED_BLOCKS {
        let idx = parsed.blocks.len();
        parsed.blocks.push(U3dBlockSummary {
            kind,
            raw_type,
            data_size,
            meta_size,
            in_modifier_chain: ctx.chain_name.map(str::to_owned),
            object_name: None,
        });
        Some(idx)
    } else {
        None
    };

    let block_outcome = ctx
        .decode_ctx
        .run_part(|| dispatch_block(kind, offset, ctx, data_view, parsed, losses, given_up))?;
    let object_name = match block_outcome {
        Ok(name) => name,
        Err(error) => {
            let part = Part::new("u3d", "block", data_view, [ArenaClass::Model])
                .named(format!("block-0x{raw_type:08x}@{offset}"))
                .digest_only();
            let note = format!("U3D block 0x{raw_type:08x} at offset {offset} unreadable: {error}");
            given_up.push(
                ctx.decode_ctx
                    .give_up_part(part, Cause::Unreadable, error)?,
            );
            losses.push(U3dLossCode::BlockUnreadable.note(note));
            None
        }
    };
    if let Some(idx) = summary_idx {
        if let Some(summary) = parsed.blocks.get_mut(idx) {
            summary.object_name = object_name;
        }
    }

    Ok(Some(next_offset.min(ctx.limit)))
}

fn dispatch_block(
    kind: U3dBlockKind,
    offset: usize,
    ctx: &BlockWalkCtx<'_, '_, '_>,
    data_view: View<'_>,
    parsed: &mut ParsedU3dStream,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<String>, CodecError> {
    let name = match kind {
        U3dBlockKind::ModifierChain => {
            if ctx.chain_name.is_some() {
                losses.push(U3dLossCode::BlockUnreadable.note(format!(
                    "nested U3D ModifierChain block at offset {offset} is not permitted"
                )));
                return Ok(None);
            }
            match parse_modifier_chain(ctx, data_view, parsed, losses, given_up)? {
                Ok(name) => Some(name),
                Err(error) => {
                    losses.push(U3dLossCode::BlockUnreadable.note(format!(
                        "U3D ModifierChain block at offset {offset} unreadable: {}",
                        error.0
                    )));
                    None
                }
            }
        }
        U3dBlockKind::GroupNode => {
            parse_node_into(U3dNodeKind::Group, offset, data_view, parsed, losses)
        }
        U3dBlockKind::ModelNode => {
            parse_node_into(U3dNodeKind::Model, offset, data_view, parsed, losses)
        }
        U3dBlockKind::LightNode => {
            parse_node_into(U3dNodeKind::Light, offset, data_view, parsed, losses)
        }
        U3dBlockKind::ViewNode => {
            parse_node_into(U3dNodeKind::View, offset, data_view, parsed, losses)
        }
        U3dBlockKind::ClodMeshDeclaration => match parse_clod_mesh_declaration(data_view) {
            Ok(decl) => {
                let name = decl.name.clone();
                parsed.mesh_declarations.insert(name.clone(), decl);
                Some(name)
            }
            Err(error) => {
                losses.push(U3dLossCode::MeshUnreadable.note(format!(
                    "U3D CLOD Mesh Declaration at offset {offset} unreadable: {}",
                    error.0
                )));
                None
            }
        },
        U3dBlockKind::ClodBaseMeshContinuation => {
            match parse_clod_base_mesh_continuation(
                data_view,
                ctx.header.no_compression(),
                &parsed.mesh_declarations,
            ) {
                Ok(mesh) => {
                    let name = mesh.name.clone();
                    parsed.base_meshes.push(mesh);
                    Some(name)
                }
                Err(error) => {
                    losses.push(U3dLossCode::MeshUnreadable.note(format!(
                        "U3D CLOD Base Mesh Continuation at offset {offset} unreadable: {}",
                        error.0
                    )));
                    None
                }
            }
        }
        U3dBlockKind::ClodProgressiveMeshContinuation => {
            if let Some(next) = parsed.progressive_mesh_continuations.checked_add(1) {
                parsed.progressive_mesh_continuations = next;
            }
            match parse_clod_progressive_mesh_continuation(
                data_view,
                ctx.header.no_compression(),
                &parsed.mesh_declarations,
                &mut parsed.base_meshes,
            ) {
                Ok(name) => Some(name),
                Err(error) => {
                    if let Some(next) = parsed.progressive_mesh_failed.checked_add(1) {
                        parsed.progressive_mesh_failed = next;
                    }
                    losses.push(U3dLossCode::ProgressiveContinuationPending.note(format!(
                        "U3D CLOD Progressive Mesh Continuation at offset {offset} unreadable: {}",
                        error.0
                    )));
                    None
                }
            }
        }
        U3dBlockKind::PointSetDeclaration => match parse_primitive_set_declaration(data_view) {
            Ok(decl) => {
                let name = decl.name.clone();
                parsed.point_sets.push(decl);
                Some(name)
            }
            Err(error) => {
                losses.push(U3dLossCode::BlockUnreadable.note(format!(
                    "U3D Point Set Declaration at offset {offset} unreadable: {}",
                    error.0
                )));
                None
            }
        },
        U3dBlockKind::LineSetDeclaration => match parse_primitive_set_declaration(data_view) {
            Ok(decl) => {
                let name = decl.name.clone();
                parsed.line_sets.push(decl);
                Some(name)
            }
            Err(error) => {
                losses.push(U3dLossCode::BlockUnreadable.note(format!(
                    "U3D Line Set Declaration at offset {offset} unreadable: {}",
                    error.0
                )));
                None
            }
        },
        U3dBlockKind::PointSetContinuation => {
            if let Some(next) = parsed.point_set_continuations.checked_add(1) {
                parsed.point_set_continuations = next;
            }
            match parse_point_set_continuation(
                data_view,
                ctx.header.no_compression(),
                &parsed.point_sets,
            ) {
                Ok(set) => {
                    let name = set.name.clone();
                    parsed.decoded_point_sets.push(set);
                    Some(name)
                }
                Err(error) => {
                    if let Some(next) = parsed.point_set_failed.checked_add(1) {
                        parsed.point_set_failed = next;
                    }
                    losses.push(U3dLossCode::PointSetPending.note(format!(
                        "U3D Point Set Continuation at offset {offset} unreadable: {}",
                        error.0
                    )));
                    None
                }
            }
        }
        U3dBlockKind::LineSetContinuation => {
            if let Some(next) = parsed.line_set_continuations.checked_add(1) {
                parsed.line_set_continuations = next;
            }
            match parse_line_set_continuation(
                data_view,
                ctx.header.no_compression(),
                &parsed.line_sets,
            ) {
                Ok(set) => {
                    let name = set.name.clone();
                    parsed.decoded_line_sets.push(set);
                    Some(name)
                }
                Err(error) => {
                    if let Some(next) = parsed.line_set_failed.checked_add(1) {
                        parsed.line_set_failed = next;
                    }
                    losses.push(U3dLossCode::LineSetPending.note(format!(
                        "U3D Line Set Continuation at offset {offset} unreadable: {}",
                        error.0
                    )));
                    None
                }
            }
        }
        U3dBlockKind::MaterialResource => match parse_material_resource(data_view) {
            Ok(materials) => {
                let first = materials.first().map(|m| m.name.clone());
                parsed.materials.extend(materials);
                first
            }
            Err(error) => {
                losses.push(U3dLossCode::BlockUnreadable.note(format!(
                    "U3D Material Resource at offset {offset} unreadable: {}",
                    error.0
                )));
                None
            }
        },
        U3dBlockKind::LitTextureShader => match parse_lit_texture_shader(data_view) {
            Ok(shader) => {
                let name = shader.name.clone();
                parsed.shader_names.push(name.clone());
                parsed.shaders.push(shader);
                Some(name)
            }
            Err(error) => {
                losses.push(U3dLossCode::BlockUnreadable.note(format!(
                    "U3D Lit Texture Shader at offset {offset} unreadable: {}",
                    error.0
                )));
                None
            }
        },
        U3dBlockKind::TextureDeclaration => {
            if parsed.texture_declarations.len() >= MAX_TEXTURES_PER_STREAM {
                losses.push(U3dLossCode::BlockScanCapped.note(format!(
                    "U3D texture declaration count reached limit ({MAX_TEXTURES_PER_STREAM})"
                )));
                return Ok(None);
            }
            match texture::parse_texture_declaration(data_view, ctx.texture_budget) {
                Ok(decl) => {
                    let name = decl.name.clone();
                    parsed.texture_names.push(name.clone());
                    parsed.texture_declarations.push(decl);
                    Some(name)
                }
                Err(error) => {
                    let mut fallback = data_view;
                    let maybe_name = read_u3d_string(&mut fallback).ok();
                    if let Some(ref name) = maybe_name {
                        parsed.texture_names.push(name.clone());
                    }
                    losses.push(U3dLossCode::BlockUnreadable.note(format!(
                        "U3D Texture Declaration at offset {offset} unreadable: {error}"
                    )));
                    maybe_name
                }
            }
        }
        U3dBlockKind::TextureContinuation => {
            match texture::parse_texture_continuation(
                data_view,
                ctx.texture_budget,
                parsed.total_texture_bytes,
            ) {
                Ok(cont) => {
                    let name = cont.name.clone();
                    if let Some(next_total) =
                        parsed.total_texture_bytes.checked_add(cont.data.len())
                    {
                        parsed.total_texture_bytes = next_total;
                    }
                    parsed.texture_continuations.push(cont);
                    Some(name)
                }
                Err(error) => {
                    losses.push(U3dLossCode::BlockUnreadable.note(format!(
                        "U3D Texture Continuation at offset {offset} unreadable: {error}"
                    )));
                    None
                }
            }
        }
        U3dBlockKind::LightResource => {
            let mut view = data_view;
            if let Ok(count) = view.req_u32_le() {
                if let Ok(count_usize) = usize::try_from(count) {
                    if let Some(next) = parsed
                        .light_resource_count
                        .checked_add(count_usize.min(MAX_RESOURCES_PER_BLOCK))
                    {
                        parsed.light_resource_count = next;
                    }
                }
            }
            None
        }
        U3dBlockKind::ViewResource => {
            let mut view = data_view;
            if let Ok(count) = view.req_u32_le() {
                if let Ok(count_usize) = usize::try_from(count) {
                    if let Some(next) = parsed
                        .view_resource_count
                        .checked_add(count_usize.min(MAX_RESOURCES_PER_BLOCK))
                    {
                        parsed.view_resource_count = next;
                    }
                }
            }
            None
        }
        U3dBlockKind::ShadingModifier => match parse_shading_modifier(data_view) {
            Ok(modifier) => {
                let name = modifier.name.clone();
                parsed.shading_modifiers.push(modifier);
                Some(name)
            }
            Err(error) => {
                losses.push(U3dLossCode::BlockUnreadable.note(format!(
                    "U3D Shading Modifier at offset {offset} unreadable: {}",
                    error.0
                )));
                None
            }
        },
        U3dBlockKind::Glyph2dModifier
        | U3dBlockKind::SubdivisionModifier
        | U3dBlockKind::AnimationModifier
        | U3dBlockKind::BoneWeightModifier
        | U3dBlockKind::ClodModifier => {
            if let Some(next) = parsed.unsupported_modifier_count.checked_add(1) {
                parsed.unsupported_modifier_count = next;
            }
            let mut view = data_view;
            read_u3d_string(&mut view).ok()
        }
        U3dBlockKind::FileHeader
        | U3dBlockKind::FileReference
        | U3dBlockKind::PriorityUpdate
        | U3dBlockKind::NewObjectType
        | U3dBlockKind::MotionResource => None,
        U3dBlockKind::Extension(_) | U3dBlockKind::Unknown(_) => {
            if let Some(next) = parsed.unsupported_block_count.checked_add(1) {
                parsed.unsupported_block_count = next;
            }
            None
        }
    };
    Ok(name)
}

fn parse_node_into(
    kind: U3dNodeKind,
    offset: usize,
    data_view: View<'_>,
    parsed: &mut ParsedU3dStream,
    losses: &mut Vec<LossNote>,
) -> Option<String> {
    match parse_node_block(kind, data_view) {
        Ok(node) => {
            let name = node.name.clone();
            parsed.nodes.push(node);
            Some(name)
        }
        Err(error) => {
            losses.push(U3dLossCode::BlockUnreadable.note(format!(
                "U3D scene node block at offset {offset} unreadable: {}",
                error.0
            )));
            None
        }
    }
}

fn parse_modifier_chain(
    parent_ctx: &BlockWalkCtx<'_, '_, '_>,
    data_view: View<'_>,
    parsed: &mut ParsedU3dStream,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Result<String, U3dParseError>, CodecError> {
    let mut view = data_view;
    let name = match read_u3d_string(&mut view) {
        Ok(name) => name,
        Err(err) => return Ok(Err(err)),
    };
    let _chain_type = match view.req_u32_le() {
        Ok(v) => v,
        Err(err) => return Ok(Err(err.into())),
    };
    let attributes = match view.req_u32_le() {
        Ok(v) => v,
        Err(err) => return Ok(Err(err.into())),
    };
    // Bit 0: bounding sphere (4 * f32 = 16 bytes)
    if (attributes & 0x0000_0001) != 0 {
        if let Err(err) = view.req_take(16) {
            return Ok(Err(err.into()));
        }
    }
    // Bit 1: axis-aligned bounding box (6 * f32 = 24 bytes)
    if (attributes & 0x0000_0002) != 0 {
        if let Err(err) = view.req_take(24) {
            return Ok(Err(err.into()));
        }
    }
    // Pad to 4-byte boundary relative to start of Modifier Chain data section.
    let consumed = view.read_len();
    let Some(aligned) = align4(consumed) else {
        return Ok(Err(U3dParseError(
            "U3D modifier chain padding overflow".into(),
        )));
    };
    let Some(pad) = aligned.checked_sub(consumed) else {
        return Ok(Err(U3dParseError(
            "U3D modifier chain padding underflow".into(),
        )));
    };
    if pad > 0 {
        if let Err(err) = view.req_take(pad) {
            return Ok(Err(err.into()));
        }
    }
    let modifier_count = match view.req_u32_le() {
        Ok(v) => v,
        Err(err) => return Ok(Err(err.into())),
    };
    let Ok(count) = usize::try_from(modifier_count) else {
        return Ok(Err(U3dParseError(
            "U3D modifier count exceeds usize".into(),
        )));
    };
    if count > MAX_MODIFIERS_PER_CHAIN {
        return Ok(Err(U3dParseError(format!(
            "U3D modifier count {count} exceeds limit {MAX_MODIFIERS_PER_CHAIN}"
        ))));
    }

    let limit = data_view.window().len();
    let mut child_offset = view.read_len();
    for _ in 0..count {
        if !parent_ctx.budget.charge() {
            losses.push(U3dLossCode::BlockScanCapped.note(format!(
                "U3D modifier chain `{name}` stopped at work budget ({MAX_U3D_BLOCK_WORK} steps)"
            )));
            break;
        }
        if child_offset >= limit {
            losses.push(U3dLossCode::BlockUnreadable.note(format!(
                "U3D modifier chain `{name}` ended before all {count} modifier block(s)"
            )));
            break;
        }
        let child_ctx = BlockWalkCtx {
            decode_ctx: parent_ctx.decode_ctx,
            root: data_view,
            limit,
            chain_name: Some(&name),
            header: parent_ctx.header,
            budget: parent_ctx.budget,
            texture_budget: parent_ctx.texture_budget,
        };
        let Some(next) = parse_block_with_ctx(&child_ctx, child_offset, parsed, losses, given_up)?
        else {
            break;
        };
        if next <= child_offset {
            break;
        }
        child_offset = next;
    }

    Ok(Ok(name))
}

fn parse_node_block(kind: U3dNodeKind, mut view: View<'_>) -> Result<U3dNode, U3dParseError> {
    let name = read_u3d_string(&mut view)?;
    let parent_count = view.req_u32_le()?;
    let count = usize::try_from(parent_count)
        .map_err(|_| U3dParseError("U3D node parent count exceeds usize".into()))?;
    if count > MAX_NODE_PARENTS {
        return Err(U3dParseError(format!(
            "U3D node parent count {count} exceeds limit {MAX_NODE_PARENTS}"
        )));
    }
    // Each parent link carries at least a 2-byte string length and 64-byte matrix.
    let bounded = view
        .counted(u64_from_index(count), 66)
        .ok_or_else(|| U3dParseError("U3D node parent list exceeds block length".into()))?;
    let mut parents = Vec::new();
    for _ in 0..bounded.get() {
        let parent_name = read_u3d_string(&mut view)?;
        let mut matrix = [0.0_f32; 16];
        for slot in &mut matrix {
            *slot = view.req_f32_le()?;
        }
        parents.push(U3dParentLink {
            parent_name,
            matrix,
        });
    }

    let (resource_name, visibility) = match kind {
        U3dNodeKind::Group => (None, None),
        U3dNodeKind::Model => {
            let res = read_u3d_string(&mut view)?;
            let vis = view.req_u32_le()?;
            (Some(res), Some(vis))
        }
        U3dNodeKind::Light | U3dNodeKind::View => {
            let res = read_u3d_string(&mut view)?;
            (Some(res), None)
        }
    };

    Ok(U3dNode {
        kind,
        name,
        parents,
        resource_name,
        visibility,
    })
}

fn parse_clod_mesh_declaration(mut view: View<'_>) -> Result<U3dMeshDeclaration, U3dParseError> {
    let name = read_u3d_string(&mut view)?;
    let chain_index = view.req_u32_le()?;
    let mesh_attributes = view.req_u32_le()?;
    let exclude_normals = (mesh_attributes & 0x0000_0001) != 0;
    let face_count = view.req_u32_le()?;
    let position_count = view.req_u32_le()?;
    let normal_count = view.req_u32_le()?;
    let diffuse_color_count = view.req_u32_le()?;
    let specular_color_count = view.req_u32_le()?;
    let texcoord_count = view.req_u32_le()?;
    let shading_count = view.req_u32_le()?;
    let shading_len = usize::try_from(shading_count)
        .map_err(|_| U3dParseError("U3D shading count exceeds usize".into()))?;
    if shading_len > MAX_SHADING_DESCRIPTIONS {
        return Err(U3dParseError(format!(
            "U3D shading count {shading_len} exceeds limit {MAX_SHADING_DESCRIPTIONS}"
        )));
    }
    let bounded_shadings = view
        .counted(u64_from_index(shading_len), 12)
        .ok_or_else(|| U3dParseError("U3D shading descriptions exceed block length".into()))?;
    let mut shadings = Vec::new();
    for _ in 0..bounded_shadings.get() {
        let attributes = view.req_u32_le()?;
        let texture_layer_count = view.req_u32_le()?;
        let layer_len = usize::try_from(texture_layer_count)
            .map_err(|_| U3dParseError("U3D texture layer count exceeds usize".into()))?;
        if layer_len > MAX_TEXTURE_LAYERS {
            return Err(U3dParseError(format!(
                "U3D texture layer count {layer_len} exceeds limit {MAX_TEXTURE_LAYERS}"
            )));
        }
        let dims_bytes = layer_len
            .checked_mul(4)
            .ok_or_else(|| U3dParseError("U3D texture layer dims overflow".into()))?;
        let _dims = view.req_take(dims_bytes)?;
        let _orig_shading_id = view.req_u32_le()?;
        shadings.push(U3dShadingDesc {
            attributes,
            texture_layer_count,
        });
    }

    let min_resolution = view.req_u32_le()?;
    let max_resolution = view.req_u32_le()?;
    // Quality factors (3 * u32) + inverse quantization (5 * f32) + resource
    // parameters (3 * f32) = 44 bytes.
    let _quality_factors = view.req_take(12)?;
    let inv_quant_pos = view.req_f32_le()?;
    let inv_quant_norm = view.req_f32_le()?;
    let inv_quant_tex = view.req_f32_le()?;
    let _other_quant_and_params = view.req_take(20)?;
    let bone_count = view.req_u32_le()?;

    Ok(U3dMeshDeclaration {
        name,
        chain_index,
        exclude_normals,
        face_count,
        position_count,
        normal_count,
        diffuse_color_count,
        specular_color_count,
        texcoord_count,
        shadings,
        min_resolution,
        max_resolution,
        inv_quant_pos,
        inv_quant_norm,
        inv_quant_tex,
        bone_count,
    })
}

fn effective_inv_quant(raw: f32) -> f32 {
    if raw.is_finite() && raw > 0.0 {
        raw
    } else {
        1.0
    }
}

fn dequant_i32_to_f64(value: i32, inv_quant: f32) -> Result<f64, U3dParseError> {
    let scaled = f64::from(value) * f64::from(inv_quant);
    if !scaled.is_finite() {
        return Err(U3dParseError("dequantized coordinate is not finite".into()));
    }
    Ok(scaled)
}

fn parse_clod_base_mesh_continuation(
    mut view: View<'_>,
    no_compression: bool,
    declarations: &BTreeMap<String, U3dMeshDeclaration>,
) -> Result<U3dBaseMesh, U3dParseError> {
    let name = read_u3d_string(&mut view)?;
    let chain_index = view.req_u32_le()?;
    let base_face_count = view.req_u32_le()?;
    let base_position_count = view.req_u32_le()?;
    let base_normal_count = view.req_u32_le()?;
    let base_diffuse_count = view.req_u32_le()?;
    let base_specular_count = view.req_u32_le()?;
    let base_texcoord_count = view.req_u32_le()?;

    let pos_count = usize::try_from(base_position_count)
        .map_err(|_| U3dParseError("U3D base position count exceeds usize".into()))?;
    let norm_count = usize::try_from(base_normal_count)
        .map_err(|_| U3dParseError("U3D base normal count exceeds usize".into()))?;
    let face_count = usize::try_from(base_face_count)
        .map_err(|_| U3dParseError("U3D base face count exceeds usize".into()))?;

    if pos_count > MAX_BASE_MESH_POSITIONS {
        return Err(U3dParseError(format!(
            "U3D base position count {pos_count} exceeds limit {MAX_BASE_MESH_POSITIONS}"
        )));
    }
    if norm_count > MAX_BASE_MESH_POSITIONS {
        return Err(U3dParseError(format!(
            "U3D base normal count {norm_count} exceeds limit {MAX_BASE_MESH_POSITIONS}"
        )));
    }
    if face_count > MAX_BASE_MESH_FACES {
        return Err(U3dParseError(format!(
            "U3D base face count {face_count} exceeds limit {MAX_BASE_MESH_FACES}"
        )));
    }

    let bounded_pos = view
        .counted(u64_from_index(pos_count), 12)
        .ok_or_else(|| U3dParseError("U3D base positions exceed block length".into()))?;
    let mut positions = Vec::new();
    for _ in 0..bounded_pos.get() {
        let x = f64::from(view.req_f32_le()?);
        let y = f64::from(view.req_f32_le()?);
        let z = f64::from(view.req_f32_le()?);
        positions.push([x, y, z]);
    }

    let bounded_norm = view
        .counted(u64_from_index(norm_count), 12)
        .ok_or_else(|| U3dParseError("U3D base normals exceed block length".into()))?;
    let mut normals = Vec::new();
    for _ in 0..bounded_norm.get() {
        let nx = f64::from(view.req_f32_le()?);
        let ny = f64::from(view.req_f32_le()?);
        let nz = f64::from(view.req_f32_le()?);
        normals.push([nx, ny, nz]);
    }

    let diffuse_count = usize::try_from(base_diffuse_count)
        .map_err(|_| U3dParseError("U3D base diffuse color count exceeds usize".into()))?;
    if diffuse_count > MAX_BASE_MESH_POSITIONS {
        return Err(U3dParseError(format!(
            "U3D base diffuse color count {diffuse_count} exceeds limit {MAX_BASE_MESH_POSITIONS}"
        )));
    }
    let bounded_diff = view
        .counted(u64_from_index(diffuse_count), 16)
        .ok_or_else(|| U3dParseError("U3D base diffuse colors exceed block length".into()))?;
    let mut diffuse_colors = Vec::new();
    for _ in 0..bounded_diff.get() {
        let r = f64::from(view.req_f32_le()?);
        let g = f64::from(view.req_f32_le()?);
        let b = f64::from(view.req_f32_le()?);
        let a = f64::from(view.req_f32_le()?);
        diffuse_colors.push([r, g, b, a]);
    }

    let spec_count = usize::try_from(base_specular_count)
        .map_err(|_| U3dParseError("U3D base specular color count exceeds usize".into()))?;
    let skip_spec = spec_count
        .checked_mul(16)
        .ok_or_else(|| U3dParseError("U3D base specular color byte length overflow".into()))?;
    let _skipped_spec = view.req_take(skip_spec)?;

    let tex_count = usize::try_from(base_texcoord_count)
        .map_err(|_| U3dParseError("U3D base texture coordinate count exceeds usize".into()))?;
    if tex_count > MAX_BASE_MESH_POSITIONS {
        return Err(U3dParseError(format!(
            "U3D base texture coordinate count {tex_count} exceeds limit {MAX_BASE_MESH_POSITIONS}"
        )));
    }
    let bounded_tex = view
        .counted(u64_from_index(tex_count), 16)
        .ok_or_else(|| U3dParseError("U3D base texture coordinates exceed block length".into()))?;
    let mut texcoords = Vec::new();
    for _ in 0..bounded_tex.get() {
        let u = f64::from(view.req_f32_le()?);
        let v = f64::from(view.req_f32_le()?);
        let _r = view.req_f32_le()?;
        let _t = view.req_f32_le()?;
        texcoords.push([u, v]);
    }

    let decl = declarations.get(&name);
    let exclude_normals = decl.map_or(norm_count == 0, |d| d.exclude_normals);
    let any_diffuse_shading = decl.map_or(!diffuse_colors.is_empty(), |d| {
        d.shadings.iter().any(U3dShadingDesc::uses_diffuse_colors)
    });
    let any_tex_shading = decl.map_or(!texcoords.is_empty(), |d| {
        d.shadings.iter().any(|s| s.texture_layer_count > 0)
    });

    if !no_compression {
        let mut triangles = Vec::new();
        let mut face_shading_ids = Vec::new();
        let mut corner_normals_vec = if !exclude_normals && !normals.is_empty() {
            Some(Vec::new())
        } else {
            None
        };
        let mut corner_diffuse_vec = if any_diffuse_shading && !diffuse_colors.is_empty() {
            Some(Vec::new())
        } else {
            None
        };
        let mut corner_tex_vec = if any_tex_shading && !texcoords.is_empty() {
            Some(Vec::new())
        } else {
            None
        };
        if face_count > 0 {
            let remaining = view.window().get(view.read_len()..).ok_or_else(|| {
                U3dParseError("U3D compressed base face bitstream slice out of bounds".into())
            })?;
            let ac_budget = WorkBudget::new(MAX_AC_WORK);
            let mut reader = BitStreamReader::new(remaining, true, &ac_budget);
            for _ in 0..face_count {
                let shading_id = reader
                    .read_compressed_u32(CTX_SHADING_ID)
                    .map_err(|e| U3dParseError(format!("U3D compressed shading_id: {e}")))?;
                let shading_idx = usize::try_from(shading_id).ok();
                let shading = decl.and_then(|d| shading_idx.and_then(|idx| d.shadings.get(idx)));
                let uses_diffuse =
                    shading.map_or(base_diffuse_count > 0, U3dShadingDesc::uses_diffuse_colors);
                let uses_specular = shading.map_or(
                    base_specular_count > 0,
                    U3dShadingDesc::uses_specular_colors,
                );
                let tex_layers = shading.map_or(usize::from(base_texcoord_count > 0), |s| {
                    usize::try_from(s.texture_layer_count).unwrap_or(0)
                });

                let mut corners = [0_u32; 3];
                let mut face_normals = [[0.0_f64; 3]; 3];
                let mut face_colors = [[1.0_f64; 4]; 3];
                let mut face_uvs = [[0.0_f64; 2]; 3];
                for corner in 0..3 {
                    let pos_idx = reader
                        .read_compressed_u32(CTX_BASE_POS_IDX)
                        .map_err(|e| U3dParseError(format!("U3D compressed pos_idx: {e}")))?;
                    let pos_usize = usize::try_from(pos_idx).map_err(|_| {
                        U3dParseError("U3D face position index exceeds usize".into())
                    })?;
                    if pos_usize >= positions.len() {
                        return Err(U3dParseError(format!(
                            "U3D face position index {pos_idx} out of range (len {})",
                            positions.len()
                        )));
                    }
                    if let Some(slot) = corners.get_mut(corner) {
                        *slot = pos_idx;
                    }

                    if !exclude_normals {
                        let norm_idx = reader
                            .read_compressed_u32(CTX_BASE_NORM_IDX)
                            .map_err(|e| U3dParseError(format!("U3D compressed norm_idx: {e}")))?;
                        if let Ok(norm_usize) = usize::try_from(norm_idx) {
                            if let Some(&n) = normals.get(norm_usize) {
                                if let Some(slot) = face_normals.get_mut(corner) {
                                    *slot = n;
                                }
                            } else if corner_normals_vec.is_some() {
                                return Err(U3dParseError(format!(
                                    "U3D face normal index {norm_idx} out of range (len {})",
                                    normals.len()
                                )));
                            }
                        }
                    }
                    if uses_diffuse {
                        let diffuse_idx = reader
                            .read_compressed_u32(CTX_BASE_DIFFUSE_IDX)
                            .map_err(|e| {
                                U3dParseError(format!("U3D compressed diffuse_idx: {e}"))
                            })?;
                        if let Ok(diff_usize) = usize::try_from(diffuse_idx) {
                            if let Some(&c) = diffuse_colors.get(diff_usize) {
                                if let Some(slot) = face_colors.get_mut(corner) {
                                    *slot = c;
                                }
                            } else if corner_diffuse_vec.is_some() {
                                return Err(U3dParseError(format!(
                                    "U3D face diffuse color index {diffuse_idx} out of range (len {})",
                                    diffuse_colors.len()
                                )));
                            }
                        }
                    }
                    if uses_specular {
                        let _specular_idx = reader
                            .read_compressed_u32(CTX_BASE_SPECULAR_IDX)
                            .map_err(|e| {
                                U3dParseError(format!("U3D compressed specular_idx: {e}"))
                            })?;
                    }
                    for layer in 0..tex_layers {
                        let tex_idx =
                            reader
                                .read_compressed_u32(CTX_BASE_TEXCOORD_IDX)
                                .map_err(|e| {
                                    U3dParseError(format!("U3D compressed texcoord_idx: {e}"))
                                })?;
                        if layer == 0 {
                            if let Ok(tex_usize) = usize::try_from(tex_idx) {
                                if let Some(&uv) = texcoords.get(tex_usize) {
                                    if let Some(slot) = face_uvs.get_mut(corner) {
                                        *slot = uv;
                                    }
                                } else if corner_tex_vec.is_some() {
                                    return Err(U3dParseError(format!(
                                        "U3D face texcoord index {tex_idx} out of range (len {})",
                                        texcoords.len()
                                    )));
                                }
                            }
                        }
                    }
                }
                triangles.push(corners);
                face_shading_ids.push(shading_id);
                if let Some(ref mut cn) = corner_normals_vec {
                    cn.push(face_normals);
                }
                if let Some(ref mut cc) = corner_diffuse_vec {
                    cc.push(face_colors);
                }
                if let Some(ref mut ct) = corner_tex_vec {
                    ct.push(face_uvs);
                }
            }
        }
        return Ok(U3dBaseMesh {
            name,
            chain_index,
            base_face_count,
            base_position_count,
            base_normal_count,
            positions,
            normals,
            diffuse_colors,
            texcoords,
            triangles,
            face_shading_ids,
            corner_normals: corner_normals_vec,
            corner_diffuse_colors: corner_diffuse_vec,
            corner_texcoords: corner_tex_vec,
            compressed_faces_pending: false,
            progressive_texcoord_diffs_omitted: false,
        });
    }

    let min_face_bytes: usize = if exclude_normals { 16 } else { 28 };
    let bounded_faces = view
        .counted(u64_from_index(face_count), min_face_bytes)
        .ok_or_else(|| U3dParseError("U3D uncompressed base faces exceed block length".into()))?;
    let mut triangles = Vec::new();
    let mut face_shading_ids = Vec::new();
    let mut corner_normals_vec = if !exclude_normals && !normals.is_empty() {
        Some(Vec::new())
    } else {
        None
    };
    let mut corner_diffuse_vec = if any_diffuse_shading && !diffuse_colors.is_empty() {
        Some(Vec::new())
    } else {
        None
    };
    let mut corner_tex_vec = if any_tex_shading && !texcoords.is_empty() {
        Some(Vec::new())
    } else {
        None
    };

    for _ in 0..bounded_faces.get() {
        let shading_id = view.req_u32_le()?;
        let shading_idx = usize::try_from(shading_id).ok();
        let shading = decl.and_then(|d| shading_idx.and_then(|idx| d.shadings.get(idx)));
        let uses_diffuse =
            shading.map_or(base_diffuse_count > 0, U3dShadingDesc::uses_diffuse_colors);
        let uses_specular = shading.map_or(
            base_specular_count > 0,
            U3dShadingDesc::uses_specular_colors,
        );
        let tex_layers = shading.map_or(usize::from(base_texcoord_count > 0), |s| {
            usize::try_from(s.texture_layer_count).unwrap_or(0)
        });

        let mut corners = [0_u32; 3];
        let mut face_normals = [[0.0_f64; 3]; 3];
        let mut face_colors = [[1.0_f64; 4]; 3];
        let mut face_uvs = [[0.0_f64; 2]; 3];
        for corner in 0..3 {
            let pos_idx = view.req_u32_le()?;
            let pos_usize = usize::try_from(pos_idx)
                .map_err(|_| U3dParseError("U3D face position index exceeds usize".into()))?;
            if pos_usize >= positions.len() {
                return Err(U3dParseError(format!(
                    "U3D face position index {pos_idx} out of range (len {})",
                    positions.len()
                )));
            }
            if let Some(slot) = corners.get_mut(corner) {
                *slot = pos_idx;
            }

            if !exclude_normals {
                let norm_idx = view.req_u32_le()?;
                if let Ok(norm_usize) = usize::try_from(norm_idx) {
                    if let Some(&n) = normals.get(norm_usize) {
                        if let Some(slot) = face_normals.get_mut(corner) {
                            *slot = n;
                        }
                    } else if corner_normals_vec.is_some() {
                        return Err(U3dParseError(format!(
                            "U3D face normal index {norm_idx} out of range (len {})",
                            normals.len()
                        )));
                    }
                }
            }
            if uses_diffuse {
                let diffuse_idx = view.req_u32_le()?;
                if let Ok(diff_usize) = usize::try_from(diffuse_idx) {
                    if let Some(&c) = diffuse_colors.get(diff_usize) {
                        if let Some(slot) = face_colors.get_mut(corner) {
                            *slot = c;
                        }
                    } else if corner_diffuse_vec.is_some() {
                        return Err(U3dParseError(format!(
                            "U3D face diffuse color index {diffuse_idx} out of range (len {})",
                            diffuse_colors.len()
                        )));
                    }
                }
            }
            if uses_specular {
                let _specular_idx = view.req_u32_le()?;
            }
            for layer in 0..tex_layers {
                let tex_idx = view.req_u32_le()?;
                if layer == 0 {
                    if let Ok(tex_usize) = usize::try_from(tex_idx) {
                        if let Some(&uv) = texcoords.get(tex_usize) {
                            if let Some(slot) = face_uvs.get_mut(corner) {
                                *slot = uv;
                            }
                        } else if corner_tex_vec.is_some() {
                            return Err(U3dParseError(format!(
                                "U3D face texcoord index {tex_idx} out of range (len {})",
                                texcoords.len()
                            )));
                        }
                    }
                }
            }
        }
        triangles.push(corners);
        face_shading_ids.push(shading_id);
        if let Some(ref mut cn) = corner_normals_vec {
            cn.push(face_normals);
        }
        if let Some(ref mut cc) = corner_diffuse_vec {
            cc.push(face_colors);
        }
        if let Some(ref mut ct) = corner_tex_vec {
            ct.push(face_uvs);
        }
    }

    Ok(U3dBaseMesh {
        name,
        chain_index,
        base_face_count,
        base_position_count,
        base_normal_count,
        positions,
        normals,
        diffuse_colors,
        texcoords,
        triangles,
        face_shading_ids,
        corner_normals: corner_normals_vec,
        corner_diffuse_colors: corner_diffuse_vec,
        corner_texcoords: corner_tex_vec,
        compressed_faces_pending: false,
        progressive_texcoord_diffs_omitted: false,
    })
}

fn parse_clod_progressive_mesh_continuation(
    mut view: View<'_>,
    no_compression: bool,
    declarations: &BTreeMap<String, U3dMeshDeclaration>,
    base_meshes: &mut [U3dBaseMesh],
) -> Result<String, U3dParseError> {
    let name = read_u3d_string(&mut view)?;
    let chain_index = view.req_u32_le()?;
    let res_start = view.req_u32_le()?;
    let res_end = view.req_u32_le()?;
    if res_end < res_start {
        return Err(U3dParseError(format!(
            "progressive mesh resolution range {res_start}..{res_end} is reversed"
        )));
    }
    let update_count_u32 = res_end
        .checked_sub(res_start)
        .ok_or_else(|| U3dParseError("progressive mesh resolution count underflow".into()))?;
    let update_count = usize::try_from(update_count_u32)
        .map_err(|_| U3dParseError("progressive mesh update count exceeds usize".into()))?;
    if update_count > MAX_BASE_MESH_POSITIONS {
        return Err(U3dParseError(format!(
            "progressive mesh update count {update_count} exceeds limit {MAX_BASE_MESH_POSITIONS}"
        )));
    }

    let Some(mesh) = base_meshes
        .iter_mut()
        .find(|m| m.name == name && m.chain_index == chain_index)
    else {
        return Err(U3dParseError(format!(
            "progressive mesh `{name}` (chain {chain_index}) has no matching base mesh"
        )));
    };

    let decl = declarations.get(&name);
    let exclude_normals = decl.map_or(mesh.normals.is_empty(), |d| d.exclude_normals);
    let inv_quant_pos = decl.map_or(1.0, |d| effective_inv_quant(d.inv_quant_pos));
    let inv_quant_norm = decl.map_or(1.0, |d| effective_inv_quant(d.inv_quant_norm));
    let inv_quant_tex = decl.map_or(1.0, |d| effective_inv_quant(d.inv_quant_tex));
    let has_declared_texcoords = decl.is_some_and(|d| d.texcoord_count > 0);
    let max_tex_layers = decl.map_or(usize::from(!mesh.texcoords.is_empty()), |d| {
        d.shadings
            .iter()
            .map(|s| usize::try_from(s.texture_layer_count).unwrap_or(0))
            .max()
            .unwrap_or(0)
    });

    let orig_pos_len = mesh.positions.len();
    let orig_norm_len = mesh.normals.len();
    let orig_tex_len = mesh.texcoords.len();
    let orig_tri_len = mesh.triangles.len();
    let orig_sid_len = mesh.face_shading_ids.len();
    let orig_cn_len = mesh.corner_normals.as_ref().map(Vec::len);
    let orig_ct_len = mesh.corner_texcoords.as_ref().map(Vec::len);
    let orig_cc_len = mesh.corner_diffuse_colors.as_ref().map(Vec::len);
    let orig_tex_omitted = mesh.progressive_texcoord_diffs_omitted;
    let mut overwritten_corners: Vec<OverwrittenCorner> = Vec::new();

    let result = apply_progressive_updates(
        &mut ProgressiveUpdateArgs {
            view,
            no_compression,
            update_count,
            exclude_normals,
            inv_quant_pos,
            inv_quant_norm,
            inv_quant_tex,
            has_declared_texcoords,
            max_tex_layers,
            overwritten_corners: &mut overwritten_corners,
        },
        mesh,
    );
    if result.is_err() {
        for (face_idx, corner_slot, old_pos, old_norm, old_uv) in
            overwritten_corners.into_iter().rev()
        {
            if let Some(tri) = mesh.triangles.get_mut(face_idx) {
                if let Some(slot) = tri.get_mut(corner_slot) {
                    *slot = old_pos;
                }
            }
            if let (Some(n), Some(cn)) = (old_norm, mesh.corner_normals.as_mut()) {
                if let Some(fnorms) = cn.get_mut(face_idx) {
                    if let Some(slot) = fnorms.get_mut(corner_slot) {
                        *slot = n;
                    }
                }
            }
            if let (Some(uv), Some(ct)) = (old_uv, mesh.corner_texcoords.as_mut()) {
                if let Some(fuvs) = ct.get_mut(face_idx) {
                    if let Some(slot) = fuvs.get_mut(corner_slot) {
                        *slot = uv;
                    }
                }
            }
        }
        mesh.positions.truncate(orig_pos_len);
        mesh.normals.truncate(orig_norm_len);
        mesh.texcoords.truncate(orig_tex_len);
        mesh.triangles.truncate(orig_tri_len);
        mesh.face_shading_ids.truncate(orig_sid_len);
        if let (Some(len), Some(cn)) = (orig_cn_len, mesh.corner_normals.as_mut()) {
            cn.truncate(len);
        }
        if let (Some(len), Some(ct)) = (orig_ct_len, mesh.corner_texcoords.as_mut()) {
            ct.truncate(len);
        }
        if let (Some(len), Some(cc)) = (orig_cc_len, mesh.corner_diffuse_colors.as_mut()) {
            cc.truncate(len);
        }
        mesh.progressive_texcoord_diffs_omitted = orig_tex_omitted;
    }
    result?;
    Ok(name)
}

type OverwrittenCorner = (usize, usize, u32, Option<[f64; 3]>, Option<[f64; 2]>);

struct ProgressiveUpdateArgs<'a> {
    view: View<'a>,
    no_compression: bool,
    update_count: usize,
    exclude_normals: bool,
    inv_quant_pos: f32,
    inv_quant_norm: f32,
    inv_quant_tex: f32,
    has_declared_texcoords: bool,
    max_tex_layers: usize,
    overwritten_corners: &'a mut Vec<OverwrittenCorner>,
}

fn apply_progressive_updates(
    args: &mut ProgressiveUpdateArgs<'_>,
    mesh: &mut U3dBaseMesh,
) -> Result<(), U3dParseError> {
    let view = &mut args.view;
    let no_compression = args.no_compression;
    let update_count = args.update_count;
    let exclude_normals = args.exclude_normals;
    let inv_quant_pos = args.inv_quant_pos;
    let inv_quant_norm = args.inv_quant_norm;
    let inv_quant_tex = args.inv_quant_tex;
    let decode_tex_diffs = args.has_declared_texcoords || !mesh.texcoords.is_empty();
    let extra_tex_layers = args.max_tex_layers > 1;
    let overwritten_corners = &mut *args.overwritten_corners;
    if no_compression {
        for _ in 0..update_count {
            let split_idx = view.req_u32_le()?;
            let split_usize = usize::try_from(split_idx)
                .map_err(|_| U3dParseError("split position index exceeds usize".into()))?;
            let Some(&split_pos) = mesh.positions.get(split_usize) else {
                return Err(U3dParseError(format!(
                    "split position index {split_idx} out of range (len {})",
                    mesh.positions.len()
                )));
            };
            let dx = f64::from(view.req_f32_le()?);
            let dy = f64::from(view.req_f32_le()?);
            let dz = f64::from(view.req_f32_le()?);
            if mesh.positions.len() >= MAX_BASE_MESH_POSITIONS {
                return Err(U3dParseError(
                    "progressive mesh exceeded MAX_BASE_MESH_POSITIONS".into(),
                ));
            }
            let new_pos = [split_pos[0] + dx, split_pos[1] + dy, split_pos[2] + dz];
            if !new_pos.iter().all(|v| v.is_finite()) {
                return Err(U3dParseError(
                    "progressive mesh produced non-finite position".into(),
                ));
            }
            mesh.positions.push(new_pos);

            let new_norm_count = usize::try_from(view.req_u32_le()?)
                .map_err(|_| U3dParseError("new normal count exceeds usize".into()))?;
            if new_norm_count > MAX_BASE_MESH_POSITIONS {
                return Err(U3dParseError("new normal count exceeds limit".into()));
            }
            for _ in 0..new_norm_count {
                let nx = f64::from(view.req_f32_le()?);
                let ny = f64::from(view.req_f32_le()?);
                let nz = f64::from(view.req_f32_le()?);
                if mesh.normals.len() < MAX_BASE_MESH_POSITIONS {
                    mesh.normals.push([nx, ny, nz]);
                }
            }

            let new_face_count = usize::try_from(view.req_u32_le()?)
                .map_err(|_| U3dParseError("new face count exceeds usize".into()))?;
            if new_face_count > MAX_BASE_MESH_FACES {
                return Err(U3dParseError("new face count exceeds limit".into()));
            }
            let new_face_start = mesh.triangles.len();
            for _ in 0..new_face_count {
                if mesh.triangles.len() >= MAX_BASE_MESH_FACES {
                    return Err(U3dParseError(
                        "progressive mesh exceeded MAX_BASE_MESH_FACES".into(),
                    ));
                }
                let shading_id = view.req_u32_le()?;
                let mut corners = [0_u32; 3];
                let mut face_normals = [[0.0_f64; 3]; 3];
                for corner in 0..3 {
                    let pos_idx = view.req_u32_le()?;
                    let pos_usize = usize::try_from(pos_idx).map_err(|_| {
                        U3dParseError("new face position index exceeds usize".into())
                    })?;
                    if pos_usize >= mesh.positions.len() {
                        return Err(U3dParseError(format!(
                            "new face position index {pos_idx} out of range (len {})",
                            mesh.positions.len()
                        )));
                    }
                    if let Some(slot) = corners.get_mut(corner) {
                        *slot = pos_idx;
                    }
                    if !exclude_normals {
                        let norm_idx = view.req_u32_le()?;
                        if let Ok(norm_usize) = usize::try_from(norm_idx) {
                            if let Some(&n) = mesh.normals.get(norm_usize) {
                                if let Some(slot) = face_normals.get_mut(corner) {
                                    *slot = n;
                                }
                            }
                        }
                    }
                }
                mesh.triangles.push(corners);
                mesh.face_shading_ids.push(shading_id);
                if let Some(ref mut cn) = mesh.corner_normals {
                    cn.push(face_normals);
                }
                if let Some(ref mut ct) = mesh.corner_texcoords {
                    ct.push([[0.0, 0.0]; 3]);
                }
                if let Some(ref mut cc) = mesh.corner_diffuse_colors {
                    cc.push([[1.0, 1.0, 1.0, 1.0]; 3]);
                }
            }

            let upd_face_count = usize::try_from(view.req_u32_le()?)
                .map_err(|_| U3dParseError("updated face count exceeds usize".into()))?;
            if upd_face_count > MAX_BASE_MESH_FACES {
                return Err(U3dParseError("updated face count exceeds limit".into()));
            }
            let mut upd_targets: Vec<(usize, usize)> = Vec::new();
            for _ in 0..upd_face_count {
                let face_idx = usize::try_from(view.req_u32_le()?)
                    .map_err(|_| U3dParseError("updated face index exceeds usize".into()))?;
                let corner_slot = usize::try_from(view.req_u32_le()?)
                    .map_err(|_| U3dParseError("updated corner slot exceeds usize".into()))?;
                let new_pos_idx = view.req_u32_le()?;
                let new_pos_usize = usize::try_from(new_pos_idx)
                    .map_err(|_| U3dParseError("updated pos index exceeds usize".into()))?;
                if face_idx >= mesh.triangles.len()
                    || corner_slot >= 3
                    || new_pos_usize >= mesh.positions.len()
                {
                    return Err(U3dParseError(
                        "updated face record index out of range".into(),
                    ));
                }
                let old_pos = *mesh
                    .triangles
                    .get(face_idx)
                    .and_then(|tri| tri.get(corner_slot))
                    .ok_or_else(|| {
                        U3dParseError("updated face record index out of range".into())
                    })?;
                let old_norm = mesh
                    .corner_normals
                    .as_ref()
                    .and_then(|cn| cn.get(face_idx))
                    .and_then(|fnorms| fnorms.get(corner_slot).copied());
                let old_uv = mesh
                    .corner_texcoords
                    .as_ref()
                    .and_then(|ct| ct.get(face_idx))
                    .and_then(|fuvs| fuvs.get(corner_slot).copied());
                overwritten_corners.push((face_idx, corner_slot, old_pos, old_norm, old_uv));
                upd_targets.push((face_idx, corner_slot));
                if let Some(slot) = mesh
                    .triangles
                    .get_mut(face_idx)
                    .and_then(|tri| tri.get_mut(corner_slot))
                {
                    *slot = new_pos_idx;
                }
                if !exclude_normals {
                    let new_norm_idx = view.req_u32_le()?;
                    if let (Some(ref mut cn), Ok(norm_usize)) =
                        (&mut mesh.corner_normals, usize::try_from(new_norm_idx))
                    {
                        if let (Some(fnorms), Some(&n)) =
                            (cn.get_mut(face_idx), mesh.normals.get(norm_usize))
                        {
                            if let Some(slot) = fnorms.get_mut(corner_slot) {
                                *slot = n;
                            }
                        }
                    }
                }
            }

            let tex_diff_flag = view.req_u32_le()?;
            if tex_diff_flag != 0 {
                if decode_tex_diffs {
                    let new_tex_count = usize::try_from(view.req_u32_le()?)
                        .map_err(|_| U3dParseError("new texcoord count exceeds usize".into()))?;
                    if new_tex_count > MAX_BASE_MESH_POSITIONS {
                        return Err(U3dParseError("new texcoord count exceeds limit".into()));
                    }
                    for _ in 0..new_tex_count {
                        let u = f64::from(view.req_f32_le()?);
                        let v = f64::from(view.req_f32_le()?);
                        if !u.is_finite() || !v.is_finite() {
                            return Err(U3dParseError(
                                "progressive mesh produced non-finite texcoord".into(),
                            ));
                        }
                        if mesh.texcoords.len() < MAX_BASE_MESH_POSITIONS {
                            mesh.texcoords.push([u, v]);
                        }
                    }
                    for face_offset in 0..new_face_count {
                        let mut face_uvs = [[0.0_f64; 2]; 3];
                        for slot in &mut face_uvs {
                            let tidx = view.req_u32_le()?;
                            let tusize = usize::try_from(tidx).map_err(|_| {
                                U3dParseError("progressive new face texcoord index overflow".into())
                            })?;
                            let Some(&uv) = mesh.texcoords.get(tusize) else {
                                return Err(U3dParseError(format!(
                                    "progressive new face texcoord index {tidx} out of range (len {})",
                                    mesh.texcoords.len()
                                )));
                            };
                            *slot = uv;
                        }
                        if let Some(target_idx) = new_face_start.checked_add(face_offset) {
                            if let Some(ref mut ct) = mesh.corner_texcoords {
                                if let Some(dest) = ct.get_mut(target_idx) {
                                    *dest = face_uvs;
                                }
                            }
                        }
                    }
                    for (face_idx, corner_slot) in upd_targets {
                        let tidx = view.req_u32_le()?;
                        let tusize = usize::try_from(tidx).map_err(|_| {
                            U3dParseError("progressive upd texcoord index overflow".into())
                        })?;
                        let Some(&uv) = mesh.texcoords.get(tusize) else {
                            return Err(U3dParseError(format!(
                                "progressive upd texcoord index {tidx} out of range (len {})",
                                mesh.texcoords.len()
                            )));
                        };
                        if let Some(ref mut ct) = mesh.corner_texcoords {
                            if let Some(fuvs) = ct.get_mut(face_idx) {
                                if let Some(slot) = fuvs.get_mut(corner_slot) {
                                    *slot = uv;
                                }
                            }
                        }
                    }
                    if extra_tex_layers {
                        mesh.progressive_texcoord_diffs_omitted = true;
                    }
                } else {
                    mesh.progressive_texcoord_diffs_omitted = true;
                }
            }
        }
        return Ok(());
    }

    let remaining = view.window().get(view.read_len()..).ok_or_else(|| {
        U3dParseError("U3D progressive mesh bitstream slice out of bounds".into())
    })?;
    let ac_budget = WorkBudget::new(MAX_AC_WORK);
    let mut reader = BitStreamReader::new(remaining, true, &ac_budget);
    for _ in 0..update_count {
        let split_idx = reader
            .read_compressed_u32(CTX_PROG_SPLIT_IDX)
            .map_err(|e| U3dParseError(format!("progressive split_idx: {e}")))?;
        let split_usize = usize::try_from(split_idx)
            .map_err(|_| U3dParseError("split position index exceeds usize".into()))?;
        let Some(&split_pos) = mesh.positions.get(split_usize) else {
            return Err(U3dParseError(format!(
                "split position index {split_idx} out of range (len {})",
                mesh.positions.len()
            )));
        };
        let qdx = reader
            .read_compressed_i32(CTX_PROG_SIGN, CTX_PROG_POS_DIFF)
            .map_err(|e| U3dParseError(format!("progressive dx: {e}")))?;
        let qdy = reader
            .read_compressed_i32(CTX_PROG_SIGN, CTX_PROG_POS_DIFF)
            .map_err(|e| U3dParseError(format!("progressive dy: {e}")))?;
        let qdz = reader
            .read_compressed_i32(CTX_PROG_SIGN, CTX_PROG_POS_DIFF)
            .map_err(|e| U3dParseError(format!("progressive dz: {e}")))?;
        if mesh.positions.len() >= MAX_BASE_MESH_POSITIONS {
            return Err(U3dParseError(
                "progressive mesh exceeded MAX_BASE_MESH_POSITIONS".into(),
            ));
        }
        let new_pos = [
            split_pos[0] + dequant_i32_to_f64(qdx, inv_quant_pos)?,
            split_pos[1] + dequant_i32_to_f64(qdy, inv_quant_pos)?,
            split_pos[2] + dequant_i32_to_f64(qdz, inv_quant_pos)?,
        ];
        if !new_pos.iter().all(|v| v.is_finite()) {
            return Err(U3dParseError(
                "progressive mesh produced non-finite position".into(),
            ));
        }
        mesh.positions.push(new_pos);

        let new_norm_count = usize::try_from(
            reader
                .read_compressed_u32(CTX_PROG_NORM_COUNT)
                .map_err(|e| U3dParseError(format!("progressive norm count: {e}")))?,
        )
        .map_err(|_| U3dParseError("new normal count exceeds usize".into()))?;
        if new_norm_count > MAX_BASE_MESH_POSITIONS {
            return Err(U3dParseError("new normal count exceeds limit".into()));
        }
        for _ in 0..new_norm_count {
            let qnx = reader
                .read_compressed_i32(CTX_PROG_SIGN, CTX_PROG_NORM_DIFF)
                .map_err(|e| U3dParseError(format!("progressive nx: {e}")))?;
            let qny = reader
                .read_compressed_i32(CTX_PROG_SIGN, CTX_PROG_NORM_DIFF)
                .map_err(|e| U3dParseError(format!("progressive ny: {e}")))?;
            let qnz = reader
                .read_compressed_i32(CTX_PROG_SIGN, CTX_PROG_NORM_DIFF)
                .map_err(|e| U3dParseError(format!("progressive nz: {e}")))?;
            if mesh.normals.len() < MAX_BASE_MESH_POSITIONS {
                mesh.normals.push([
                    dequant_i32_to_f64(qnx, inv_quant_norm)?,
                    dequant_i32_to_f64(qny, inv_quant_norm)?,
                    dequant_i32_to_f64(qnz, inv_quant_norm)?,
                ]);
            }
        }

        let new_face_count = usize::try_from(
            reader
                .read_compressed_u32(CTX_PROG_NEW_FACE_COUNT)
                .map_err(|e| U3dParseError(format!("progressive new face count: {e}")))?,
        )
        .map_err(|_| U3dParseError("new face count exceeds usize".into()))?;
        if new_face_count > MAX_BASE_MESH_FACES {
            return Err(U3dParseError("new face count exceeds limit".into()));
        }
        let new_face_start = mesh.triangles.len();
        for _ in 0..new_face_count {
            if mesh.triangles.len() >= MAX_BASE_MESH_FACES {
                return Err(U3dParseError(
                    "progressive mesh exceeded MAX_BASE_MESH_FACES".into(),
                ));
            }
            let shading_id = reader
                .read_compressed_u32(CTX_SHADING_ID)
                .map_err(|e| U3dParseError(format!("progressive shading_id: {e}")))?;
            let mut corners = [0_u32; 3];
            let mut face_normals = [[0.0_f64; 3]; 3];
            for corner in 0..3 {
                let pos_idx = reader
                    .read_compressed_u32(CTX_BASE_POS_IDX)
                    .map_err(|e| U3dParseError(format!("progressive new face pos_idx: {e}")))?;
                let pos_usize = usize::try_from(pos_idx)
                    .map_err(|_| U3dParseError("new face position index exceeds usize".into()))?;
                if pos_usize >= mesh.positions.len() {
                    return Err(U3dParseError(format!(
                        "new face position index {pos_idx} out of range (len {})",
                        mesh.positions.len()
                    )));
                }
                if let Some(slot) = corners.get_mut(corner) {
                    *slot = pos_idx;
                }
                if !exclude_normals {
                    let norm_idx = reader.read_compressed_u32(CTX_BASE_NORM_IDX).map_err(|e| {
                        U3dParseError(format!("progressive new face norm_idx: {e}"))
                    })?;
                    if let Ok(norm_usize) = usize::try_from(norm_idx) {
                        if let Some(&n) = mesh.normals.get(norm_usize) {
                            if let Some(slot) = face_normals.get_mut(corner) {
                                *slot = n;
                            }
                        }
                    }
                }
            }
            mesh.triangles.push(corners);
            mesh.face_shading_ids.push(shading_id);
            if let Some(ref mut cn) = mesh.corner_normals {
                cn.push(face_normals);
            }
            if let Some(ref mut ct) = mesh.corner_texcoords {
                ct.push([[0.0, 0.0]; 3]);
            }
            if let Some(ref mut cc) = mesh.corner_diffuse_colors {
                cc.push([[1.0, 1.0, 1.0, 1.0]; 3]);
            }
        }

        let upd_face_count = usize::try_from(
            reader
                .read_compressed_u32(CTX_PROG_UPD_FACE_COUNT)
                .map_err(|e| U3dParseError(format!("progressive updated face count: {e}")))?,
        )
        .map_err(|_| U3dParseError("updated face count exceeds usize".into()))?;
        if upd_face_count > MAX_BASE_MESH_FACES {
            return Err(U3dParseError("updated face count exceeds limit".into()));
        }
        let mut upd_targets: Vec<(usize, usize)> = Vec::new();
        for _ in 0..upd_face_count {
            let face_idx = usize::try_from(
                reader
                    .read_compressed_u32(CTX_PROG_FACE_IDX)
                    .map_err(|e| U3dParseError(format!("progressive face_idx: {e}")))?,
            )
            .map_err(|_| U3dParseError("updated face index exceeds usize".into()))?;
            let corner_slot = usize::try_from(
                reader
                    .read_compressed_u32(CTX_PROG_CORNER_SLOT)
                    .map_err(|e| U3dParseError(format!("progressive corner_slot: {e}")))?,
            )
            .map_err(|_| U3dParseError("updated corner slot exceeds usize".into()))?;
            let new_pos_idx = reader
                .read_compressed_u32(CTX_BASE_POS_IDX)
                .map_err(|e| U3dParseError(format!("progressive upd pos_idx: {e}")))?;
            let new_pos_usize = usize::try_from(new_pos_idx)
                .map_err(|_| U3dParseError("updated pos index exceeds usize".into()))?;
            if face_idx >= mesh.triangles.len()
                || corner_slot >= 3
                || new_pos_usize >= mesh.positions.len()
            {
                return Err(U3dParseError(
                    "updated face record index out of range".into(),
                ));
            }
            let old_pos = *mesh
                .triangles
                .get(face_idx)
                .and_then(|tri| tri.get(corner_slot))
                .ok_or_else(|| U3dParseError("updated face record index out of range".into()))?;
            let old_norm = mesh
                .corner_normals
                .as_ref()
                .and_then(|cn| cn.get(face_idx))
                .and_then(|fnorms| fnorms.get(corner_slot).copied());
            let old_uv = mesh
                .corner_texcoords
                .as_ref()
                .and_then(|ct| ct.get(face_idx))
                .and_then(|fuvs| fuvs.get(corner_slot).copied());
            overwritten_corners.push((face_idx, corner_slot, old_pos, old_norm, old_uv));
            upd_targets.push((face_idx, corner_slot));
            if let Some(slot) = mesh
                .triangles
                .get_mut(face_idx)
                .and_then(|tri| tri.get_mut(corner_slot))
            {
                *slot = new_pos_idx;
            }
            if !exclude_normals {
                let new_norm_idx = reader
                    .read_compressed_u32(CTX_BASE_NORM_IDX)
                    .map_err(|e| U3dParseError(format!("progressive upd norm_idx: {e}")))?;
                if let (Some(ref mut cn), Ok(norm_usize)) =
                    (&mut mesh.corner_normals, usize::try_from(new_norm_idx))
                {
                    if let (Some(fnorms), Some(&n)) =
                        (cn.get_mut(face_idx), mesh.normals.get(norm_usize))
                    {
                        if let Some(slot) = fnorms.get_mut(corner_slot) {
                            *slot = n;
                        }
                    }
                }
            }
        }

        let tex_diff_flag = reader
            .read_compressed_u32(CTX_PROG_TEX_FLAG)
            .map_err(|e| U3dParseError(format!("progressive tex_diff_flag: {e}")))?;
        if tex_diff_flag != 0 {
            if decode_tex_diffs {
                let new_tex_count = usize::try_from(
                    reader
                        .read_compressed_u32(CTX_PROG_TEX_COUNT)
                        .map_err(|e| U3dParseError(format!("progressive tex count: {e}")))?,
                )
                .map_err(|_| U3dParseError("new texcoord count exceeds usize".into()))?;
                if new_tex_count > MAX_BASE_MESH_POSITIONS {
                    return Err(U3dParseError("new texcoord count exceeds limit".into()));
                }
                for _ in 0..new_tex_count {
                    let qu = reader
                        .read_compressed_i32(CTX_PROG_SIGN, CTX_PROG_TEX_DIFF)
                        .map_err(|e| U3dParseError(format!("progressive tex u: {e}")))?;
                    let qv = reader
                        .read_compressed_i32(CTX_PROG_SIGN, CTX_PROG_TEX_DIFF)
                        .map_err(|e| U3dParseError(format!("progressive tex v: {e}")))?;
                    let uv = [
                        dequant_i32_to_f64(qu, inv_quant_tex)?,
                        dequant_i32_to_f64(qv, inv_quant_tex)?,
                    ];
                    if mesh.texcoords.len() < MAX_BASE_MESH_POSITIONS {
                        mesh.texcoords.push(uv);
                    }
                }
                for face_offset in 0..new_face_count {
                    let mut face_uvs = [[0.0_f64; 2]; 3];
                    for slot in &mut face_uvs {
                        let tidx =
                            reader
                                .read_compressed_u32(CTX_BASE_TEXCOORD_IDX)
                                .map_err(|e| {
                                    U3dParseError(format!("progressive new face tex_idx: {e}"))
                                })?;
                        let tusize = usize::try_from(tidx).map_err(|_| {
                            U3dParseError("progressive new face texcoord index overflow".into())
                        })?;
                        let Some(&uv) = mesh.texcoords.get(tusize) else {
                            return Err(U3dParseError(format!(
                                "progressive new face texcoord index {tidx} out of range (len {})",
                                mesh.texcoords.len()
                            )));
                        };
                        *slot = uv;
                    }
                    if let Some(target_idx) = new_face_start.checked_add(face_offset) {
                        if let Some(ref mut ct) = mesh.corner_texcoords {
                            if let Some(dest) = ct.get_mut(target_idx) {
                                *dest = face_uvs;
                            }
                        }
                    }
                }
                for (face_idx, corner_slot) in upd_targets {
                    let tidx = reader
                        .read_compressed_u32(CTX_BASE_TEXCOORD_IDX)
                        .map_err(|e| U3dParseError(format!("progressive upd tex_idx: {e}")))?;
                    let tusize = usize::try_from(tidx).map_err(|_| {
                        U3dParseError("progressive upd texcoord index overflow".into())
                    })?;
                    let Some(&uv) = mesh.texcoords.get(tusize) else {
                        return Err(U3dParseError(format!(
                            "progressive upd texcoord index {tidx} out of range (len {})",
                            mesh.texcoords.len()
                        )));
                    };
                    if let Some(ref mut ct) = mesh.corner_texcoords {
                        if let Some(fuvs) = ct.get_mut(face_idx) {
                            if let Some(slot) = fuvs.get_mut(corner_slot) {
                                *slot = uv;
                            }
                        }
                    }
                }
                if extra_tex_layers {
                    mesh.progressive_texcoord_diffs_omitted = true;
                }
            } else {
                mesh.progressive_texcoord_diffs_omitted = true;
            }
        }
    }

    Ok(())
}

fn parse_primitive_set_declaration(
    mut view: View<'_>,
) -> Result<U3dPrimitiveSetDeclaration, U3dParseError> {
    let name = read_u3d_string(&mut view)?;
    let chain_index = view.req_u32_le()?;
    let _reserved = view.req_u32_le()?;
    let element_count = view.req_u32_le()?;
    let position_count = view.req_u32_le()?;
    let remaining = view.window().get(view.read_len()..).map_or(0, <[u8]>::len);
    let (normal_count, inv_quant_pos, inv_quant_norm) = if remaining >= 12 {
        let nc = view.req_u32_le()?;
        let iqp = view.req_f32_le()?;
        let iqn = view.req_f32_le()?;
        (nc, effective_inv_quant(iqp), effective_inv_quant(iqn))
    } else if remaining >= 4 {
        let nc = view.req_u32_le()?;
        (nc, 1.0, 1.0)
    } else {
        (0, 1.0, 1.0)
    };
    Ok(U3dPrimitiveSetDeclaration {
        name,
        chain_index,
        element_count,
        position_count,
        normal_count,
        inv_quant_pos,
        inv_quant_norm,
    })
}

fn parse_point_set_continuation(
    mut view: View<'_>,
    no_compression: bool,
    decls: &[U3dPrimitiveSetDeclaration],
) -> Result<U3dPointSet, U3dParseError> {
    let name = read_u3d_string(&mut view)?;
    let chain_index = view.req_u32_le()?;
    let _res_start = view.req_u32_le()?;
    let _res_end = view.req_u32_le()?;
    let point_count_u32 = view.req_u32_le()?;
    let point_count = usize::try_from(point_count_u32)
        .map_err(|_| U3dParseError("point set count exceeds usize".into()))?;
    if point_count > MAX_POINTS {
        return Err(U3dParseError(format!(
            "point set count {point_count} exceeds limit {MAX_POINTS}"
        )));
    }
    let decl = decls
        .iter()
        .find(|d| d.name == name && d.chain_index == chain_index);
    let has_normals = decl.is_some_and(|d| d.normal_count > 0);
    let inv_quant_pos = decl.map_or(1.0, |d| effective_inv_quant(d.inv_quant_pos));
    let inv_quant_norm = decl.map_or(1.0, |d| effective_inv_quant(d.inv_quant_norm));

    let mut positions = Vec::new();
    let mut normals = Vec::new();

    if no_compression {
        let min_bytes: usize = if has_normals { 28 } else { 16 };
        let bounded = view
            .counted(u64_from_index(point_count), min_bytes)
            .ok_or_else(|| U3dParseError("uncompressed point set exceeds block length".into()))?;
        for _ in 0..bounded.get() {
            let x = f64::from(view.req_f32_le()?);
            let y = f64::from(view.req_f32_le()?);
            let z = f64::from(view.req_f32_le()?);
            positions.push([x, y, z]);
            if has_normals {
                let nx = f64::from(view.req_f32_le()?);
                let ny = f64::from(view.req_f32_le()?);
                let nz = f64::from(view.req_f32_le()?);
                normals.push([nx, ny, nz]);
            }
            let _shading_id = view.req_u32_le()?;
        }
    } else {
        let remaining = view.window().get(view.read_len()..).ok_or_else(|| {
            U3dParseError("compressed point set bitstream slice out of bounds".into())
        })?;
        let ac_budget = WorkBudget::new(MAX_AC_WORK);
        let mut reader = BitStreamReader::new(remaining, true, &ac_budget);
        let mut pred_pos = [0_i32; 3];
        let mut pred_norm = [0_i32; 3];
        for _ in 0..point_count {
            let mut pos = [0.0_f64; 3];
            for (pred_slot, pos_slot) in pred_pos.iter_mut().zip(&mut pos) {
                let delta = reader
                    .read_compressed_i32(CTX_POINT_SIGN, CTX_POINT_POS_DIFF)
                    .map_err(|e| U3dParseError(format!("compressed point delta: {e}")))?;
                *pred_slot = pred_slot
                    .checked_add(delta)
                    .ok_or_else(|| U3dParseError("compressed point position overflow".into()))?;
                *pos_slot = dequant_i32_to_f64(*pred_slot, inv_quant_pos)?;
            }
            positions.push(pos);
            if has_normals {
                let mut norm = [0.0_f64; 3];
                for (pred_slot, norm_slot) in pred_norm.iter_mut().zip(&mut norm) {
                    let delta = reader
                        .read_compressed_i32(CTX_POINT_SIGN, CTX_POINT_NORM_DIFF)
                        .map_err(|e| {
                            U3dParseError(format!("compressed point normal delta: {e}"))
                        })?;
                    *pred_slot = pred_slot
                        .checked_add(delta)
                        .ok_or_else(|| U3dParseError("compressed point normal overflow".into()))?;
                    *norm_slot = dequant_i32_to_f64(*pred_slot, inv_quant_norm)?;
                }
                normals.push(norm);
            }
            let _sid = reader
                .read_compressed_u32(CTX_POINT_SHADING_ID)
                .map_err(|e| U3dParseError(format!("compressed point shading_id: {e}")))?;
        }
    }

    Ok(U3dPointSet {
        name,
        positions,
        normals,
    })
}

fn parse_line_set_continuation(
    mut view: View<'_>,
    no_compression: bool,
    decls: &[U3dPrimitiveSetDeclaration],
) -> Result<U3dLineSet, U3dParseError> {
    let name = read_u3d_string(&mut view)?;
    let chain_index = view.req_u32_le()?;
    let _res_start = view.req_u32_le()?;
    let _res_end = view.req_u32_le()?;
    let pos_count_u32 = view.req_u32_le()?;
    let seg_count_u32 = view.req_u32_le()?;
    let pos_count = usize::try_from(pos_count_u32)
        .map_err(|_| U3dParseError("line set position count exceeds usize".into()))?;
    let seg_count = usize::try_from(seg_count_u32)
        .map_err(|_| U3dParseError("line set segment count exceeds usize".into()))?;
    if pos_count > MAX_LINES.checked_mul(2).unwrap_or(MAX_LINES) {
        return Err(U3dParseError(format!(
            "line set position count {pos_count} exceeds limit"
        )));
    }
    if seg_count > MAX_LINES {
        return Err(U3dParseError(format!(
            "line set segment count {seg_count} exceeds limit {MAX_LINES}"
        )));
    }
    let decl = decls
        .iter()
        .find(|d| d.name == name && d.chain_index == chain_index);
    let inv_quant_pos = decl.map_or(1.0, |d| effective_inv_quant(d.inv_quant_pos));

    let mut positions = Vec::new();
    let mut segments = Vec::new();

    if no_compression {
        let bounded_pos = view.counted(u64_from_index(pos_count), 12).ok_or_else(|| {
            U3dParseError("uncompressed line positions exceed block length".into())
        })?;
        for _ in 0..bounded_pos.get() {
            let x = f64::from(view.req_f32_le()?);
            let y = f64::from(view.req_f32_le()?);
            let z = f64::from(view.req_f32_le()?);
            positions.push([x, y, z]);
        }
        let bounded_seg = view.counted(u64_from_index(seg_count), 12).ok_or_else(|| {
            U3dParseError("uncompressed line segments exceed block length".into())
        })?;
        for _ in 0..bounded_seg.get() {
            let start = view.req_u32_le()?;
            let end = view.req_u32_le()?;
            let _shading_id = view.req_u32_le()?;
            let start_ok = usize::try_from(start).is_ok_and(|i| i < positions.len());
            let end_ok = usize::try_from(end).is_ok_and(|i| i < positions.len());
            if !start_ok || !end_ok {
                return Err(U3dParseError(format!(
                    "line segment ({start}, {end}) out of range (len {})",
                    positions.len()
                )));
            }
            segments.push(U3dLineSegment { start, end });
        }
    } else {
        let remaining = view.window().get(view.read_len()..).ok_or_else(|| {
            U3dParseError("compressed line set bitstream slice out of bounds".into())
        })?;
        let ac_budget = WorkBudget::new(MAX_AC_WORK);
        let mut reader = BitStreamReader::new(remaining, true, &ac_budget);
        let mut pred_pos = [0_i32; 3];
        for _ in 0..pos_count {
            let mut pos = [0.0_f64; 3];
            for (pred_slot, pos_slot) in pred_pos.iter_mut().zip(&mut pos) {
                let delta = reader
                    .read_compressed_i32(CTX_LINE_SIGN, CTX_LINE_POS_DIFF)
                    .map_err(|e| U3dParseError(format!("compressed line delta: {e}")))?;
                *pred_slot = pred_slot
                    .checked_add(delta)
                    .ok_or_else(|| U3dParseError("compressed line position overflow".into()))?;
                *pos_slot = dequant_i32_to_f64(*pred_slot, inv_quant_pos)?;
            }
            positions.push(pos);
        }
        for _ in 0..seg_count {
            let start = reader
                .read_compressed_u32(CTX_LINE_SEG_START)
                .map_err(|e| U3dParseError(format!("compressed line start: {e}")))?;
            let end = reader
                .read_compressed_u32(CTX_LINE_SEG_END)
                .map_err(|e| U3dParseError(format!("compressed line end: {e}")))?;
            let _shading_id = reader
                .read_compressed_u32(CTX_LINE_SHADING_ID)
                .map_err(|e| U3dParseError(format!("compressed line shading_id: {e}")))?;
            let start_ok = usize::try_from(start).is_ok_and(|i| i < positions.len());
            let end_ok = usize::try_from(end).is_ok_and(|i| i < positions.len());
            if !start_ok || !end_ok {
                return Err(U3dParseError(format!(
                    "line segment ({start}, {end}) out of range (len {})",
                    positions.len()
                )));
            }
            segments.push(U3dLineSegment { start, end });
        }
    }

    Ok(U3dLineSet {
        name,
        positions,
        segments,
    })
}

fn parse_material_resource(mut view: View<'_>) -> Result<Vec<U3dMaterial>, U3dParseError> {
    let count_u32 = view.req_u32_le()?;
    let count = usize::try_from(count_u32)
        .map_err(|_| U3dParseError("U3D material count exceeds usize".into()))?;
    if count > MAX_MATERIALS_PER_BLOCK {
        return Err(U3dParseError(format!(
            "U3D material count {count} exceeds limit {MAX_MATERIALS_PER_BLOCK}"
        )));
    }
    // Each material entry has at least 2-byte name length + 4 attr + 12*4 colors
    // + 8 reflectivity/opacity = 62 bytes.
    let bounded = view
        .counted(u64_from_index(count), 62)
        .ok_or_else(|| U3dParseError("U3D material resource list exceeds block length".into()))?;
    let mut materials = Vec::new();
    for _ in 0..bounded.get() {
        let name = read_u3d_string(&mut view)?;
        let _attributes = view.req_u32_le()?;
        let ambient = [view.req_f32_le()?, view.req_f32_le()?, view.req_f32_le()?];
        let diffuse = [view.req_f32_le()?, view.req_f32_le()?, view.req_f32_le()?];
        let specular = [view.req_f32_le()?, view.req_f32_le()?, view.req_f32_le()?];
        let emissive = [view.req_f32_le()?, view.req_f32_le()?, view.req_f32_le()?];
        let reflectivity = view.req_f32_le()?;
        let opacity = view.req_f32_le()?;
        materials.push(U3dMaterial {
            name,
            ambient,
            diffuse,
            specular,
            emissive,
            reflectivity,
            opacity,
        });
    }
    Ok(materials)
}

fn parse_lit_texture_shader(mut view: View<'_>) -> Result<U3dLitTextureShader, U3dParseError> {
    let name = read_u3d_string(&mut view)?;
    let _attributes = view.req_u32_le()?;
    let _alpha_test_reference = view.req_f32_le()?;
    let _alpha_test_function = view.req_u32_le()?;
    let _color_blend_function = view.req_u32_le()?;
    let _render_pass_flags = view.req_u32_le()?;
    let shader_channels = view.req_u32_le()?;
    let _alpha_texture_channels = view.req_u32_le()?;
    let material_name = read_u3d_string(&mut view)?;

    let mut texture_layers = Vec::new();
    for bit in 0..MAX_SHADER_TEXTURE_LAYERS {
        let mask = 1_u32 << bit;
        if (shader_channels & mask) == 0 {
            continue;
        }
        let texture_name = read_u3d_string(&mut view)?;
        let _intensity = view.req_f32_le()?;
        let _blend_function = view.req_u8()?;
        let _blend_source = view.req_u8()?;
        let _blend_constant = view.req_f32_le()?;
        let _texture_mode = view.req_u8()?;
        // Skip optional 2x 4x4 f32 texture transforms + u8 repeat if present.
        let rem = view.window().get(view.read_len()..).map_or(0, <[u8]>::len);
        let repeat = if rem >= 129 {
            let _transforms = view.req_take(128)?;
            let rep = view.req_u8()?;
            Some(rep != 0)
        } else {
            None
        };
        let channel_bit = u8::try_from(bit).unwrap_or(0);
        texture_layers.push(U3dTextureLayer {
            channel_bit,
            texture_name,
            repeat,
        });
    }

    Ok(U3dLitTextureShader {
        name,
        material_name,
        texture_layers,
    })
}

fn parse_shading_modifier(mut view: View<'_>) -> Result<U3dShadingModifier, U3dParseError> {
    let name = read_u3d_string(&mut view)?;
    let _chain_index = view.req_u32_le()?;
    let _shading_attributes = view.req_u32_le()?;
    let list_count_u32 = view.req_u32_le()?;
    let list_count = usize::try_from(list_count_u32)
        .map_err(|_| U3dParseError("U3D shader list count exceeds usize".into()))?;
    if list_count > MAX_SHADING_DESCRIPTIONS {
        return Err(U3dParseError(format!(
            "U3D shader list count {list_count} exceeds limit {MAX_SHADING_DESCRIPTIONS}"
        )));
    }
    let bounded_lists = view
        .counted(u64_from_index(list_count), 4)
        .ok_or_else(|| U3dParseError("U3D shader lists exceed block length".into()))?;
    let mut shader_lists = Vec::new();
    for _ in 0..bounded_lists.get() {
        let shader_count_u32 = view.req_u32_le()?;
        let shader_count = usize::try_from(shader_count_u32)
            .map_err(|_| U3dParseError("U3D shader entry count exceeds usize".into()))?;
        if shader_count > MAX_SHADING_DESCRIPTIONS {
            return Err(U3dParseError(format!(
                "U3D shader entry count {shader_count} exceeds limit {MAX_SHADING_DESCRIPTIONS}"
            )));
        }
        let bounded_shaders = view
            .counted(u64_from_index(shader_count), 2)
            .ok_or_else(|| U3dParseError("U3D shader entries exceed block length".into()))?;
        let mut names = Vec::new();
        for _ in 0..bounded_shaders.get() {
            names.push(read_u3d_string(&mut view)?);
        }
        shader_lists.push(names);
    }

    Ok(U3dShadingModifier { name, shader_lists })
}

fn parse_metadata_section(mut view: View<'_>) -> Result<Vec<U3dMetadataEntry>, U3dParseError> {
    let pair_count = view.req_u32_le()?;
    let count = usize::try_from(pair_count)
        .map_err(|_| U3dParseError("U3D metadata pair count exceeds usize".into()))?;
    if count > MAX_METADATA_PAIRS {
        return Err(U3dParseError(format!(
            "U3D metadata pair count {count} exceeds limit {MAX_METADATA_PAIRS}"
        )));
    }
    // Minimum per pair: 4-byte attrs + 2-byte key len + 2-byte value len = 8 bytes.
    let bounded = view
        .counted(u64_from_index(count), 8)
        .ok_or_else(|| U3dParseError("U3D metadata pairs exceed metadata section length".into()))?;
    let mut entries = Vec::new();
    for _ in 0..bounded.get() {
        let attrs = view.req_u32_le()?;
        let key = read_u3d_string(&mut view)?;
        let value = if (attrs & 0x0000_0001) != 0 {
            let bin_len_u32 = view.req_u32_le()?;
            let bin_len = usize::try_from(bin_len_u32)
                .map_err(|_| U3dParseError("U3D binary metadata length exceeds usize".into()))?;
            let _bin = view.req_take(bin_len)?;
            U3dMetadataValue::BinaryLen(bin_len)
        } else {
            U3dMetadataValue::String(read_u3d_string(&mut view)?)
        };
        entries.push(U3dMetadataEntry { key, value });
    }
    Ok(entries)
}

fn read_u3d_string(view: &mut View<'_>) -> Result<String, U3dParseError> {
    let len = usize::from(view.req_u16_le()?);
    let raw = view.req_take(len)?;
    Ok(String::from_utf8_lossy(raw).into_owned())
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, WorkBudget};

    use super::{looks_like_u3d_header, parse_file_header, parse_stream, U3dBlockKind};
    use crate::loss::U3dLossCode;
    use crate::test_support::{
        build_minimal_u3d, build_u3d_with_metadata, build_u3d_with_uncompressed_triangle,
    };

    #[test]
    fn validates_and_parses_file_header_with_units_and_metadata() {
        let bytes = build_u3d_with_metadata(
            Some(0.001),
            &[("Author", "CadmpegTest"), ("Title", "Bracket")],
        );
        assert!(looks_like_u3d_header(&bytes));

        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        let mut losses = Vec::new();
        let header = parse_file_header(root, &mut losses).unwrap();
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(header.major_version, 0);
        assert_eq!(header.minor_version, 0);
        assert_eq!(header.units_scaling_factor, Some(0.001));
        assert_eq!(header.metadata.len(), 2);
        ctx.finish_session().unwrap();
    }

    #[test]
    fn rejects_short_or_corrupt_u3d_prefixes() {
        assert!(!looks_like_u3d_header(b"U3D\0"));
        assert!(!looks_like_u3d_header(b"PRC\x00\x00\x00\x00"));
        let mut bad = build_minimal_u3d(false, None);
        // Corrupt file_size to be smaller than the 36-byte header.
        bad[24..32].copy_from_slice(&12_u64.to_le_bytes());
        assert!(!looks_like_u3d_header(&bad));
    }

    #[test]
    fn walks_modifier_chains_and_decodes_uncompressed_base_mesh() {
        let bytes = build_u3d_with_uncompressed_triangle(Some(0.001));
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        let mut losses = Vec::new();
        let header = parse_file_header(root, &mut losses).unwrap();
        let mut given_up = Vec::new();
        let parsed = parse_stream(
            &ctx,
            root,
            &header,
            &WorkBudget::new(1024),
            &mut losses,
            &mut given_up,
        )
        .unwrap();
        assert!(losses.is_empty(), "{losses:?}");
        assert!(given_up.is_empty());
        assert_eq!(parsed.nodes.len(), 2);
        assert_eq!(parsed.mesh_declarations.len(), 1);
        assert_eq!(parsed.base_meshes.len(), 1);
        let mesh = &parsed.base_meshes[0];
        assert_eq!(mesh.positions.len(), 3);
        assert_eq!(mesh.triangles, vec![[0, 1, 2]]);
        assert!(!mesh.compressed_faces_pending);
        assert!(parsed
            .blocks
            .iter()
            .any(|b| b.kind == U3dBlockKind::ModifierChain));
        ctx.finish_session().unwrap();
    }

    #[test]
    fn block_walk_stops_cleanly_at_tight_work_budget() {
        let bytes = build_u3d_with_uncompressed_triangle(Some(0.001));
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        let mut losses = Vec::new();
        let header = parse_file_header(root, &mut losses).unwrap();
        let mut given_up = Vec::new();
        let _ = parse_stream(
            &ctx,
            root,
            &header,
            &WorkBudget::new(1),
            &mut losses,
            &mut given_up,
        )
        .unwrap();
        assert!(losses
            .iter()
            .any(|note| U3dLossCode::BlockScanCapped.matches(note)));
        ctx.finish_session().unwrap();
    }
}
