// SPDX-License-Identifier: Apache-2.0
//! Bounded ECMA-363 Universal 3D (`.u3d`) binary framing, header parsing,
//! modifier-chain expansion, metadata extraction, and uncompressed base-mesh
//! decoding.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{index_from_u64, u64_from_index, ParseError, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::U3dLossCode;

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
#[derive(Debug, Clone, PartialEq, Eq)]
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
    pub(crate) bone_count: u32,
}

/// Parsed `CLOD Base Mesh Continuation` block (`0xFFFF_FF3B`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct U3dBaseMesh {
    pub(crate) name: String,
    pub(crate) chain_index: u32,
    pub(crate) base_face_count: u32,
    pub(crate) base_position_count: u32,
    pub(crate) base_normal_count: u32,
    pub(crate) positions: Vec<[f32; 3]>,
    pub(crate) normals: Vec<[f32; 3]>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) corner_normals: Option<Vec<[[f32; 3]; 3]>>,
    pub(crate) compressed_faces_pending: bool,
}

/// Parsed `Point Set` or `Line Set` declaration summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct U3dPrimitiveSetDeclaration {
    pub(crate) name: String,
    pub(crate) element_count: u32,
    pub(crate) position_count: u32,
}

/// Parsed `Material Resource` entry (`0xFFFF_FF54`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct U3dMaterial {
    pub(crate) name: String,
    pub(crate) diffuse: [f32; 3],
    pub(crate) opacity: f32,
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
    pub(crate) materials: Vec<U3dMaterial>,
    pub(crate) shader_names: Vec<String>,
    pub(crate) texture_names: Vec<String>,
    pub(crate) light_resource_count: usize,
    pub(crate) view_resource_count: usize,
    pub(crate) progressive_mesh_continuations: usize,
    pub(crate) point_set_continuations: usize,
    pub(crate) line_set_continuations: usize,
    pub(crate) unsupported_modifier_count: usize,
    pub(crate) unsupported_block_count: usize,
    pub(crate) block_metadata: Vec<U3dMetadataEntry>,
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
    root: View<'_>,
    header: &U3dFileHeader,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> ParsedU3dStream {
    let mut parsed = ParsedU3dStream::default();
    let stream_len = root.window().len();
    let effective_end =
        index_from_u64(header.file_size).map_or(stream_len, |declared| declared.min(stream_len));

    let ctx = BlockWalkCtx {
        root,
        limit: effective_end,
        chain_name: None,
        header,
        budget,
    };

    let mut offset = header.first_body_offset;
    while offset < effective_end {
        if !budget.charge() {
            losses.push(U3dLossCode::BlockScanCapped.note(format!(
                "U3D block walk stopped at work budget ({MAX_U3D_BLOCK_WORK} steps)"
            )));
            break;
        }
        let Some(next_offset) = parse_block_with_ctx(&ctx, offset, &mut parsed, losses) else {
            break;
        };
        if next_offset <= offset {
            break;
        }
        offset = next_offset;
    }

    parsed
}

struct BlockWalkCtx<'a, 'b> {
    root: View<'a>,
    limit: usize,
    chain_name: Option<&'b str>,
    header: &'b U3dFileHeader,
    budget: &'b WorkBudget,
}

fn parse_block_with_ctx(
    ctx: &BlockWalkCtx<'_, '_>,
    offset: usize,
    parsed: &mut ParsedU3dStream,
    losses: &mut Vec<LossNote>,
) -> Option<usize> {
    let hdr_end = offset.checked_add(BLOCK_HEADER_LEN)?;
    if hdr_end > ctx.limit {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "truncated U3D block header at byte offset {offset}"
        )));
        return None;
    }
    let mut hdr_view = relative_child(ctx.root, offset, hdr_end)?;
    let raw_type = hdr_view.u32_le()?;
    let data_size = hdr_view.u32_le()?;
    let meta_size = hdr_view.u32_le()?;

    let Ok(data_len) = usize::try_from(data_size) else {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} data size exceeds usize"
        )));
        return None;
    };
    let Ok(meta_len) = usize::try_from(meta_size) else {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} metadata size exceeds usize"
        )));
        return None;
    };
    let Some(padded_data) = align4(data_len) else {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} data padding overflow"
        )));
        return None;
    };
    let Some(padded_meta) = align4(meta_len) else {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} metadata padding overflow"
        )));
        return None;
    };
    let Some(data_end) = hdr_end.checked_add(data_len) else {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} data end overflow"
        )));
        return None;
    };
    let Some(meta_start) = hdr_end.checked_add(padded_data) else {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} metadata start overflow"
        )));
        return None;
    };
    let Some(meta_end) = meta_start.checked_add(meta_len) else {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} metadata end overflow"
        )));
        return None;
    };
    let Some(next_offset) = meta_start.checked_add(padded_meta) else {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} total size overflow"
        )));
        return None;
    };

    if data_end > ctx.limit || meta_end > ctx.limit {
        losses.push(U3dLossCode::BlockUnreadable.note(format!(
            "U3D block 0x{raw_type:08x} at offset {offset} extends past stream end ({} bytes)",
            ctx.limit
        )));
        return None;
    }

    let kind = U3dBlockKind::from_raw(raw_type);
    let Some(next_total) = parsed.total_block_count.checked_add(1) else {
        losses.push(U3dLossCode::BlockScanCapped.note("U3D block count overflow".to_owned()));
        return None;
    };
    parsed.total_block_count = next_total;

    if meta_len > 0 {
        if let Some(meta_view) = relative_child(ctx.root, meta_start, meta_end) {
            match parse_metadata_section(meta_view) {
                Ok(entries) => {
                    for entry in entries {
                        if parsed.block_metadata.len() < MAX_METADATA_PAIRS {
                            parsed.block_metadata.push(entry);
                        }
                    }
                }
                Err(error) => {
                    losses.push(U3dLossCode::MetadataUnreadable.note(format!(
                        "U3D block 0x{raw_type:08x} at offset {offset} metadata unreadable: {}",
                        error.0
                    )));
                }
            }
        }
    }

    let data_view = relative_child(ctx.root, hdr_end, data_end)?;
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

    let object_name = dispatch_block(kind, offset, ctx, data_view, parsed, losses);
    if let Some(idx) = summary_idx {
        parsed.blocks[idx].object_name = object_name;
    }

    Some(next_offset.min(ctx.limit))
}

fn dispatch_block(
    kind: U3dBlockKind,
    offset: usize,
    ctx: &BlockWalkCtx<'_, '_>,
    data_view: View<'_>,
    parsed: &mut ParsedU3dStream,
    losses: &mut Vec<LossNote>,
) -> Option<String> {
    match kind {
        U3dBlockKind::ModifierChain => {
            if ctx.chain_name.is_some() {
                losses.push(U3dLossCode::BlockUnreadable.note(format!(
                    "nested U3D ModifierChain block at offset {offset} is not permitted"
                )));
                return None;
            }
            match parse_modifier_chain(data_view, ctx.header, ctx.budget, parsed, losses) {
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
            let mut view = data_view;
            read_u3d_string(&mut view).ok()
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
            let mut view = data_view;
            read_u3d_string(&mut view).ok()
        }
        U3dBlockKind::LineSetContinuation => {
            if let Some(next) = parsed.line_set_continuations.checked_add(1) {
                parsed.line_set_continuations = next;
            }
            let mut view = data_view;
            read_u3d_string(&mut view).ok()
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
        U3dBlockKind::LitTextureShader => {
            let mut view = data_view;
            if let Ok(name) = read_u3d_string(&mut view) {
                parsed.shader_names.push(name.clone());
                Some(name)
            } else {
                None
            }
        }
        U3dBlockKind::TextureDeclaration => {
            let mut view = data_view;
            if let Ok(name) = read_u3d_string(&mut view) {
                parsed.texture_names.push(name.clone());
                Some(name)
            } else {
                None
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
        U3dBlockKind::ShadingModifier => {
            let mut view = data_view;
            read_u3d_string(&mut view).ok()
        }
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
        | U3dBlockKind::MotionResource
        | U3dBlockKind::TextureContinuation => None,
        U3dBlockKind::Extension(_) | U3dBlockKind::Unknown(_) => {
            if let Some(next) = parsed.unsupported_block_count.checked_add(1) {
                parsed.unsupported_block_count = next;
            }
            None
        }
    }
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
    data_view: View<'_>,
    header: &U3dFileHeader,
    budget: &WorkBudget,
    parsed: &mut ParsedU3dStream,
    losses: &mut Vec<LossNote>,
) -> Result<String, U3dParseError> {
    let mut view = data_view;
    let name = read_u3d_string(&mut view)?;
    let _chain_type = view.req_u32_le()?;
    let attributes = view.req_u32_le()?;
    // Bit 0: bounding sphere (4 * f32 = 16 bytes)
    if (attributes & 0x0000_0001) != 0 {
        let _sphere = view.req_take(16)?;
    }
    // Bit 1: axis-aligned bounding box (6 * f32 = 24 bytes)
    if (attributes & 0x0000_0002) != 0 {
        let _aabb = view.req_take(24)?;
    }
    // Pad to 4-byte boundary relative to start of Modifier Chain data section.
    let consumed = view.read_len();
    let aligned = align4(consumed)
        .ok_or_else(|| U3dParseError("U3D modifier chain padding overflow".into()))?;
    let pad = aligned
        .checked_sub(consumed)
        .ok_or_else(|| U3dParseError("U3D modifier chain padding underflow".into()))?;
    if pad > 0 {
        let _pad = view.req_take(pad)?;
    }
    let modifier_count = view.req_u32_le()?;
    let count = usize::try_from(modifier_count)
        .map_err(|_| U3dParseError("U3D modifier count exceeds usize".into()))?;
    if count > MAX_MODIFIERS_PER_CHAIN {
        return Err(U3dParseError(format!(
            "U3D modifier count {count} exceeds limit {MAX_MODIFIERS_PER_CHAIN}"
        )));
    }

    let limit = data_view.window().len();
    let mut child_offset = view.read_len();
    for _ in 0..count {
        if !budget.charge() {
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
            root: data_view,
            limit,
            chain_name: Some(&name),
            header,
            budget,
        };
        let Some(next) = parse_block_with_ctx(&child_ctx, child_offset, parsed, losses) else {
            break;
        };
        if next <= child_offset {
            break;
        }
        child_offset = next;
    }

    Ok(name)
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
    let mut parents = Vec::with_capacity(bounded.get());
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
    let mut shadings = Vec::with_capacity(bounded_shadings.get());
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
    let _resource_desc = view.req_take(44)?;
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
        bone_count,
    })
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
    let mut positions = Vec::with_capacity(bounded_pos.get());
    for _ in 0..bounded_pos.get() {
        let x = view.req_f32_le()?;
        let y = view.req_f32_le()?;
        let z = view.req_f32_le()?;
        positions.push([x, y, z]);
    }

    let bounded_norm = view
        .counted(u64_from_index(norm_count), 12)
        .ok_or_else(|| U3dParseError("U3D base normals exceed block length".into()))?;
    let mut normals = Vec::with_capacity(bounded_norm.get());
    for _ in 0..bounded_norm.get() {
        let nx = view.req_f32_le()?;
        let ny = view.req_f32_le()?;
        let nz = view.req_f32_le()?;
        normals.push([nx, ny, nz]);
    }

    // Skip base diffuse colors, specular colors, and texture coordinates
    // (each entry is 4 * f32 = 16 bytes).
    for (label, count_u32) in [
        ("diffuse colors", base_diffuse_count),
        ("specular colors", base_specular_count),
        ("texture coordinates", base_texcoord_count),
    ] {
        let count_usize = usize::try_from(count_u32)
            .map_err(|_| U3dParseError(format!("U3D base {label} count exceeds usize")))?;
        let skip_bytes = count_usize
            .checked_mul(16)
            .ok_or_else(|| U3dParseError(format!("U3D base {label} byte length overflow")))?;
        let _skipped = view.req_take(skip_bytes)?;
    }

    if !no_compression {
        return Ok(U3dBaseMesh {
            name,
            chain_index,
            base_face_count,
            base_position_count,
            base_normal_count,
            positions,
            normals,
            triangles: Vec::new(),
            corner_normals: None,
            compressed_faces_pending: face_count > 0,
        });
    }

    let decl = declarations.get(&name);
    let exclude_normals = decl.map_or(norm_count == 0, |d| d.exclude_normals);
    let min_face_bytes: usize = if exclude_normals { 16 } else { 28 };
    let bounded_faces = view
        .counted(u64_from_index(face_count), min_face_bytes)
        .ok_or_else(|| U3dParseError("U3D uncompressed base faces exceed block length".into()))?;
    let mut triangles = Vec::with_capacity(bounded_faces.get());
    let mut corner_normals_vec = if !exclude_normals && !normals.is_empty() {
        Some(Vec::with_capacity(bounded_faces.get()))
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
        let mut face_normals = [[0.0_f32; 3]; 3];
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
            corners[corner] = pos_idx;

            if !exclude_normals {
                let norm_idx = view.req_u32_le()?;
                if let Ok(norm_usize) = usize::try_from(norm_idx) {
                    if let Some(&n) = normals.get(norm_usize) {
                        face_normals[corner] = n;
                    } else if corner_normals_vec.is_some() {
                        return Err(U3dParseError(format!(
                            "U3D face normal index {norm_idx} out of range (len {})",
                            normals.len()
                        )));
                    }
                }
            }
            if uses_diffuse {
                let _diffuse_idx = view.req_u32_le()?;
            }
            if uses_specular {
                let _specular_idx = view.req_u32_le()?;
            }
            if tex_layers > 0 {
                let skip_tex = tex_layers.checked_mul(4).ok_or_else(|| {
                    U3dParseError("U3D corner texture index skip overflow".into())
                })?;
                let _tex_indices = view.req_take(skip_tex)?;
            }
        }
        triangles.push(corners);
        if let Some(ref mut cn) = corner_normals_vec {
            cn.push(face_normals);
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
        triangles,
        corner_normals: corner_normals_vec,
        compressed_faces_pending: false,
    })
}

fn parse_primitive_set_declaration(
    mut view: View<'_>,
) -> Result<U3dPrimitiveSetDeclaration, U3dParseError> {
    let name = read_u3d_string(&mut view)?;
    let _chain_index = view.req_u32_le()?;
    let _reserved = view.req_u32_le()?;
    let element_count = view.req_u32_le()?;
    let position_count = view.req_u32_le()?;
    Ok(U3dPrimitiveSetDeclaration {
        name,
        element_count,
        position_count,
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
    let mut materials = Vec::with_capacity(bounded.get());
    for _ in 0..bounded.get() {
        let name = read_u3d_string(&mut view)?;
        let _attrs = view.req_u32_le()?;
        let _ambient = view.req_take(12)?;
        let dr = view.req_f32_le()?;
        let dg = view.req_f32_le()?;
        let db = view.req_f32_le()?;
        let _specular = view.req_take(12)?;
        let _emissive = view.req_take(12)?;
        let _reflectivity = view.req_f32_le()?;
        let opacity = view.req_f32_le()?;
        materials.push(U3dMaterial {
            name,
            diffuse: [dr, dg, db],
            opacity,
        });
    }
    Ok(materials)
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
    let mut entries = Vec::with_capacity(bounded.get());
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
        let parsed = parse_stream(root, &header, &WorkBudget::new(1024), &mut losses);
        assert!(losses.is_empty(), "{losses:?}");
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
        let _ = parse_stream(root, &header, &WorkBudget::new(1), &mut losses);
        assert!(losses
            .iter()
            .any(|note| U3dLossCode::BlockScanCapped.matches(note)));
        ctx.finish_session().unwrap();
    }
}
