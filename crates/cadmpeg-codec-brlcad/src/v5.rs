// SPDX-License-Identifier: Apache-2.0
//! Bounded BRL-CAD v5 (`.g`) big-endian object framing, `_GLOBAL` metadata
//! parsing, `ID_BOT` mesh parsing, and `ID_COMBINATION` tree parsing.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{
    index_from_u32, index_from_u64, ArenaClass, DecodeContext, View, WorkBudget,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};

use crate::csg::{self, CsgPrimitiveKind, ParsedCsgPrimitive};
use crate::csg_extended::{self, ExtendedPrimitiveKind, ParsedExtendedPrimitive};
use crate::loss::BrlcadLossCode;
use crate::pnts::{self, ParsedPnts};
use crate::v5_gzip::{self, DB5_ZZZ_GZIP, DB5_ZZZ_UNCOMPRESSED};

/// Leading magic byte of every BRL-CAD v5 external object (`'v'`).
pub(crate) const DB5_MAGIC1: u8 = 0x76;

/// Trailing magic byte of every BRL-CAD v5 external object (`'5'`).
pub(crate) const DB5_MAGIC2: u8 = 0x35;

/// Fixed 8-byte alignment chunk size of BRL-CAD v5 object records.
pub(crate) const DB5_CHUNK_BYTES: usize = 8;

/// Minimum length in bytes of any valid BRL-CAD v5 object record.
pub(crate) const DB5_MIN_OBJECT_BYTES: usize = 8;

/// Maximum admitted chunk count for the opening v5 database header object.
// resource-cap: MAX_V5_HEADER_CHUNKS = 1
const MAX_V5_HEADER_CHUNKS: u64 = 8;

/// Maximum work steps across the BRL-CAD v5 object walker and body parsers.
// resource-cap: MAX_V5_SCAN_WORK = 4
pub(crate) const MAX_V5_SCAN_WORK: usize = 1 << 20;

/// Maximum v5 objects retained per database.
// resource-cap: MAX_V5_OBJECTS = 2
const MAX_V5_OBJECTS: usize = 65_536;

/// Maximum attribute key-value pairs parsed from one AVS section.
// resource-cap: MAX_V5_ATTR_PAIRS = 2
const MAX_V5_ATTR_PAIRS: usize = 4_096;

/// Maximum vertices admitted per `ID_BOT` primitive.
// resource-cap: MAX_BOT_VERTICES = 2
const MAX_BOT_VERTICES: usize = 2_000_000;

/// Maximum triangular faces admitted per `ID_BOT` primitive.
// resource-cap: MAX_BOT_FACES = 2
const MAX_BOT_FACES: usize = 4_000_000;

/// Maximum surface normals admitted per `ID_BOT` primitive.
// resource-cap: MAX_BOT_NORMALS = 2
const MAX_BOT_NORMALS: usize = 2_000_000;

/// Maximum transformation matrices admitted per `ID_COMBINATION` object.
// resource-cap: MAX_COMB_MATRICES = 2
const MAX_COMB_MATRICES: usize = 16_384;

/// Maximum leaf references admitted per `ID_COMBINATION` object.
// resource-cap: MAX_COMB_LEAVES = 2
const MAX_COMB_LEAVES: usize = 65_536;

/// Maximum RPN expression tokens admitted per `ID_COMBINATION` object.
// resource-cap: MAX_COMB_RPN_LEN = 2
const MAX_COMB_RPN_LEN: usize = 131_072;

/// Relative tolerance when matching `_GLOBAL` `units` (`local2base` mm/unit)
/// factors to canonical CADIR [`UnitSymbol`] values.
const UNIT_FACTOR_REL_TOL: f64 = 1.0e-5;

/// `ID_BOT` orientation code: unoriented triangles.
pub(crate) const BOT_ORIENT_UNORIENTED: u8 = 1;
/// `ID_BOT` orientation code: right-handed counter-clockwise winding.
pub(crate) const BOT_ORIENT_CCW: u8 = 2;
/// `ID_BOT` orientation code: left-handed clockwise winding.
pub(crate) const BOT_ORIENT_CW: u8 = 3;

/// `ID_BOT` mode code: zero-thickness surface mesh.
pub(crate) const BOT_MODE_SURFACE: u8 = 1;
/// `ID_BOT` mode code: closed solid volume mesh.
pub(crate) const BOT_MODE_SOLID: u8 = 2;
/// `ID_BOT` mode code: plate-mode mesh with face thicknesses.
pub(crate) const BOT_MODE_PLATE: u8 = 3;
/// `ID_BOT` mode code: plate-mode mesh without cosine obliquity factor.
pub(crate) const BOT_MODE_PLATE_NOCOS: u8 = 4;

/// `ID_BOT` flag: surface normals section is present.
pub(crate) const BOT_FLAG_HAS_SURFACE_NORMALS: u16 = 0x0001;
/// `ID_BOT` flag: single-precision `f32` vertex and normal coordinates.
pub(crate) const BOT_FLAG_USE_FLOATS: u16 = 0x0004;
/// `ID_BOT` flag: texture UV coordinates section is present.
pub(crate) const BOT_FLAG_HAS_TEXTURE_UVS: u16 = 0x0008;

/// `ID_COMBINATION` RPN token: leaf reference.
pub(crate) const COMB_TOKEN_LEAF: u8 = 1;
/// `ID_COMBINATION` RPN token: CSG union (`u`).
pub(crate) const COMB_TOKEN_UNION: u8 = 2;
/// `ID_COMBINATION` RPN token: CSG intersection (`+`).
pub(crate) const COMB_TOKEN_INTERSECT: u8 = 3;
/// `ID_COMBINATION` RPN token: CSG subtraction (`-`).
pub(crate) const COMB_TOKEN_SUBTRACT: u8 = 4;
/// `ID_COMBINATION` RPN token: CSG symmetric difference (`^`).
pub(crate) const COMB_TOKEN_XOR: u8 = 5;
/// `ID_COMBINATION` RPN token: CSG complement (`!`).
pub(crate) const COMB_TOKEN_NOT: u8 = 6;

/// Database Layer Indicator (`DLI`) from `HFlags` bits 1..0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum V5Dli {
    ApplicationData,
    HeaderObject,
    FreeStorage,
    Reserved,
}

impl V5Dli {
    const fn from_bits(bits: u8) -> Self {
        match bits & 0x03 {
            0 => Self::ApplicationData,
            1 => Self::HeaderObject,
            2 => Self::FreeStorage,
            _ => Self::Reserved,
        }
    }
}

/// BRL-CAD v5 `Major_Type` classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum V5MajorType {
    Reserved,
    Brlcad,
    AttributeOnly,
    BinaryExpm,
    BinaryUnif,
    BinaryMime,
    Unknown(u8),
}

impl V5MajorType {
    pub(crate) const fn from_raw(raw: u8) -> Self {
        match raw {
            0 => Self::Reserved,
            1 => Self::Brlcad,
            2 => Self::AttributeOnly,
            8 => Self::BinaryExpm,
            9 => Self::BinaryUnif,
            10 => Self::BinaryMime,
            other => Self::Unknown(other),
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Reserved => "RESERVED",
            Self::Brlcad => "BRLCAD",
            Self::AttributeOnly => "ATTRIBUTE_ONLY",
            Self::BinaryExpm => "BINARY_EXPM",
            Self::BinaryUnif => "BINARY_UNIF",
            Self::BinaryMime => "BINARY_MIME",
            Self::Unknown(_) => "UNKNOWN",
        }
    }
}

/// BRL-CAD v5 `Minor_Type` codes under `DB5_MAJORTYPE_BRLCAD` (`1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum V5BrlcadMinor {
    Tor,
    Tgc,
    Ell,
    Arb8,
    Ars,
    Half,
    Rec,
    Poly,
    Bspline,
    Sph,
    Nmg,
    Ebm,
    Vol,
    Arbn,
    Pipe,
    Particle,
    Rpc,
    Rhc,
    Epa,
    Ehy,
    Eto,
    Grip,
    Joint,
    Hf,
    Dsp,
    Sketch,
    Extrude,
    Submodel,
    Cline,
    Bot,
    Combination,
    Binunif,
    Superell,
    Metaball,
    Brep,
    Hyp,
    Constraint,
    Revolve,
    Pnts,
    Annot,
    Hrt,
    Datum,
    Script,
    Material,
    Unknown(u8),
}

impl V5BrlcadMinor {
    pub(crate) const fn from_raw(raw: u8) -> Self {
        match raw {
            1 => Self::Tor,
            2 => Self::Tgc,
            3 => Self::Ell,
            4 => Self::Arb8,
            5 => Self::Ars,
            6 => Self::Half,
            7 => Self::Rec,
            8 => Self::Poly,
            9 => Self::Bspline,
            10 => Self::Sph,
            11 => Self::Nmg,
            12 => Self::Ebm,
            13 => Self::Vol,
            14 => Self::Arbn,
            15 => Self::Pipe,
            16 => Self::Particle,
            17 => Self::Rpc,
            18 => Self::Rhc,
            19 => Self::Epa,
            20 => Self::Ehy,
            21 => Self::Eto,
            22 => Self::Grip,
            23 => Self::Joint,
            24 => Self::Hf,
            25 => Self::Dsp,
            26 => Self::Sketch,
            27 => Self::Extrude,
            28 => Self::Submodel,
            29 => Self::Cline,
            30 => Self::Bot,
            31 => Self::Combination,
            32 => Self::Binunif,
            35 => Self::Superell,
            36 => Self::Metaball,
            37 => Self::Brep,
            38 => Self::Hyp,
            39 => Self::Constraint,
            40 => Self::Revolve,
            41 => Self::Pnts,
            42 => Self::Annot,
            43 => Self::Hrt,
            44 => Self::Datum,
            45 => Self::Script,
            46 => Self::Material,
            other => Self::Unknown(other),
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Tor => "ID_TOR",
            Self::Tgc => "ID_TGC",
            Self::Ell => "ID_ELL",
            Self::Arb8 => "ID_ARB8",
            Self::Ars => "ID_ARS",
            Self::Half => "ID_HALF",
            Self::Rec => "ID_REC",
            Self::Poly => "ID_POLY",
            Self::Bspline => "ID_BSPLINE",
            Self::Sph => "ID_SPH",
            Self::Nmg => "ID_NMG",
            Self::Ebm => "ID_EBM",
            Self::Vol => "ID_VOL",
            Self::Arbn => "ID_ARBN",
            Self::Pipe => "ID_PIPE",
            Self::Particle => "ID_PARTICLE",
            Self::Rpc => "ID_RPC",
            Self::Rhc => "ID_RHC",
            Self::Epa => "ID_EPA",
            Self::Ehy => "ID_EHY",
            Self::Eto => "ID_ETO",
            Self::Grip => "ID_GRIP",
            Self::Joint => "ID_JOINT",
            Self::Hf => "ID_HF",
            Self::Dsp => "ID_DSP",
            Self::Sketch => "ID_SKETCH",
            Self::Extrude => "ID_EXTRUDE",
            Self::Submodel => "ID_SUBMODEL",
            Self::Cline => "ID_CLINE",
            Self::Bot => "ID_BOT",
            Self::Combination => "ID_COMBINATION",
            Self::Binunif => "ID_BINUNIF",
            Self::Superell => "ID_SUPERELL",
            Self::Metaball => "ID_METABALL",
            Self::Brep => "ID_BREP",
            Self::Hyp => "ID_HYP",
            Self::Constraint => "ID_CONSTRAINT",
            Self::Revolve => "ID_REVOLVE",
            Self::Pnts => "ID_PNTS",
            Self::Annot => "ID_ANNOT",
            Self::Hrt => "ID_HRT",
            Self::Datum => "ID_DATUM",
            Self::Script => "ID_SCRIPT",
            Self::Material => "ID_MATERIAL",
            Self::Unknown(_) => "ID_UNKNOWN",
        }
    }

    pub(crate) const fn is_csg_primitive(self) -> bool {
        matches!(
            self,
            Self::Tor
                | Self::Tgc
                | Self::Ell
                | Self::Arb8
                | Self::Half
                | Self::Rec
                | Self::Sph
                | Self::Ebm
                | Self::Vol
                | Self::Arbn
                | Self::Pipe
                | Self::Particle
                | Self::Rpc
                | Self::Rhc
                | Self::Epa
                | Self::Ehy
                | Self::Eto
                | Self::Grip
                | Self::Joint
                | Self::Hf
                | Self::Dsp
                | Self::Sketch
                | Self::Extrude
                | Self::Submodel
                | Self::Cline
                | Self::Superell
                | Self::Metaball
                | Self::Hyp
                | Self::Revolve
                | Self::Hrt
        )
    }
}

/// Parsed `_GLOBAL` attribute-only database metadata.
#[derive(Debug, Clone, Default)]
pub(crate) struct GlobalMeta {
    pub(crate) present: bool,
    pub(crate) title: Option<String>,
    pub(crate) units_raw: Option<String>,
    pub(crate) units_factor: Option<f64>,
    pub(crate) unit_symbol: Option<UnitSymbol>,
    pub(crate) unit_label: Option<&'static str>,
    pub(crate) regionid_colortable_raw: Option<String>,
    pub(crate) regionid_colortable_entries: usize,
    pub(crate) extra_attributes: BTreeMap<String, String>,
}

/// Parsed `ID_BOT` Bag-of-Triangles mesh payload.
#[derive(Debug, Clone)]
pub(crate) struct ParsedBot {
    pub(crate) mode: u8,
    pub(crate) orientation: u8,
    pub(crate) flags: u16,
    pub(crate) vertices: Vec<[f64; 3]>,
    pub(crate) faces: Vec<[u32; 3]>,
    pub(crate) corner_normals: Option<Vec<[[f64; 3]; 3]>>,
    pub(crate) has_plate_thickness: bool,
    pub(crate) has_texture_uvs: bool,
}

/// One leaf reference inside an `ID_COMBINATION` tree.
#[derive(Debug, Clone)]
pub(crate) struct CombLeaf {
    pub(crate) name: String,
    pub(crate) matrix_index: Option<usize>,
}

/// Parsed `ID_COMBINATION` boolean tree and member transforms.
#[derive(Debug, Clone)]
pub(crate) struct ParsedComb {
    pub(crate) matrices: Vec<[f64; 16]>,
    pub(crate) leaves: Vec<CombLeaf>,
    pub(crate) has_non_union_ops: bool,
    pub(crate) rpn_valid: bool,
    pub(crate) union_op_count: usize,
    pub(crate) intersect_op_count: usize,
    pub(crate) subtract_op_count: usize,
    pub(crate) xor_op_count: usize,
    pub(crate) not_op_count: usize,
}

/// Typed decoded payload of a v5 application data object.
#[derive(Debug, Clone)]
pub(crate) enum V5ObjectPayload {
    Bot(ParsedBot),
    Combination(ParsedComb),
    CsgPrimitive(ParsedCsgPrimitive),
    ExtendedPrimitive(ParsedExtendedPrimitive),
    Pnts(ParsedPnts),
    Unparsed,
}

/// One parsed BRL-CAD v5 application data object.
#[derive(Debug, Clone)]
pub(crate) struct V5Object {
    pub(crate) name: String,
    pub(crate) major_type: V5MajorType,
    pub(crate) minor_raw: u8,
    pub(crate) brlcad_minor: Option<V5BrlcadMinor>,
    pub(crate) record_bytes: usize,
    pub(crate) body_bytes: usize,
    pub(crate) attributes: BTreeMap<String, String>,
    pub(crate) payload: V5ObjectPayload,
}

impl V5Object {
    pub(crate) fn is_region(&self) -> bool {
        self.attributes
            .get("region")
            .is_some_and(|val| val.eq_ignore_ascii_case("R") || val == "1")
    }

    pub(crate) fn rgb(&self) -> Option<[u8; 3]> {
        let raw = self.attributes.get("rgb")?;
        parse_rgb_triple(raw)
    }
}

/// Parsed BRL-CAD v5 database inventory and decoded payloads.
#[derive(Debug, Clone)]
pub(crate) struct ParsedV5 {
    pub(crate) global: GlobalMeta,
    pub(crate) objects: Vec<V5Object>,
    pub(crate) free_object_count: usize,
    pub(crate) total_record_count: usize,
}

/// Returns `true` when `bytes` opens with a valid BRL-CAD v5 Header Object
/// (`Magic1 = 0x76`, `DLI = 1` `HeaderObject`, `AFlags = 0`, `BFlags = 0`,
/// `MajorType = 0`, valid 8-byte chunk length, `Magic2 = 0x35`, and if more
/// bytes follow, the next record opens with `Magic1 = 0x76`).
pub(crate) fn looks_like_v5_header(bytes: &[u8]) -> bool {
    if bytes.len() < DB5_MIN_OBJECT_BYTES {
        return false;
    }
    let mut view = View::over_retained(bytes);
    let Some(magic1) = view.u8() else {
        return false;
    };
    if magic1 != DB5_MAGIC1 {
        return false;
    }
    let (Some(hflags), Some(aflags), Some(bflags), Some(major), Some(_minor)) =
        (view.u8(), view.u8(), view.u8(), view.u8(), view.u8())
    else {
        return false;
    };

    let object_width = (hflags & 0xC0) >> 6;
    let name_present = (hflags & 0x20) != 0;
    let dli = V5Dli::from_bits(hflags);

    if dli != V5Dli::HeaderObject || name_present || aflags != 0 || bflags != 0 || major != 0 {
        return false;
    }

    let Some(chunks) = read_var_uint(&mut view, object_width) else {
        return false;
    };
    if chunks == 0 || chunks > MAX_V5_HEADER_CHUNKS {
        return false;
    }
    let Some(total_bytes) = index_from_u64(chunks).and_then(|c| c.checked_mul(DB5_CHUNK_BYTES))
    else {
        return false;
    };
    let Some(min_bytes) = view.read_len().checked_add(1) else {
        return false;
    };
    if total_bytes < min_bytes {
        return false;
    }
    let Some(end_idx) = total_bytes.checked_sub(1) else {
        return false;
    };
    let Some(&magic2) = bytes.get(end_idx) else {
        return false;
    };
    if magic2 != DB5_MAGIC2 {
        return false;
    }
    if let Some(&next_magic1) = bytes.get(total_bytes) {
        if next_magic1 != DB5_MAGIC1 {
            return false;
        }
    }
    true
}

fn read_var_uint(view: &mut View<'_>, width_code: u8) -> Option<u64> {
    match width_code & 0x03 {
        0 => view.u8().map(u64::from),
        1 => view.u16_be().map(u64::from),
        2 => view.u32_be().map(u64::from),
        _ => view.u64_be(),
    }
}

fn width_sentinel(width_code: u8) -> u64 {
    match width_code & 0x03 {
        0 => u64::from(u8::MAX),
        1 => u64::from(u16::MAX),
        2 => u64::from(u32::MAX),
        _ => u64::MAX,
    }
}

/// Walks and parses a BRL-CAD v5 database stream under `budget`.
pub(crate) fn parse_v5(
    ctx: &DecodeContext<'_>,
    mut root: View<'_>,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<ParsedV5, CodecError> {
    if !looks_like_v5_header(root.window()) {
        return Err(CodecError::WrongFormat(
            "input does not open with a valid BRL-CAD v5 header object".into(),
        ));
    }

    let mut global = GlobalMeta::default();
    let mut objects = Vec::new();
    let mut free_object_count = 0_usize;
    let mut total_record_count = 0_usize;

    while !root.is_empty() {
        if objects.len() >= MAX_V5_OBJECTS || !budget.charge() {
            losses.push(BrlcadLossCode::ScanCapped.note(format!(
                "BRL-CAD v5 object walk stopped at {total_record_count} records due to scan bound"
            )));
            break;
        }

        let record_offset = root.position();
        if root.remaining() < DB5_MIN_OBJECT_BYTES {
            losses.push(BrlcadLossCode::ContainerTruncated.note(format!(
                "BRL-CAD v5 record at offset {record_offset} is truncated ({} bytes remaining)",
                root.remaining()
            )));
            break;
        }

        let mut header_probe = root;
        let Some(magic1) = header_probe.u8() else {
            break;
        };
        if magic1 != DB5_MAGIC1 {
            losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
                "BRL-CAD v5 record at offset {record_offset} has invalid start magic 0x{magic1:02x} (expected 0x{DB5_MAGIC1:02x})"
            )));
            break;
        }

        let (Some(hflags), Some(aflags), Some(bflags), Some(major_raw), Some(minor_raw)) = (
            header_probe.u8(),
            header_probe.u8(),
            header_probe.u8(),
            header_probe.u8(),
            header_probe.u8(),
        ) else {
            losses.push(BrlcadLossCode::ContainerTruncated.note(format!(
                "BRL-CAD v5 header at offset {record_offset} is truncated"
            )));
            break;
        };

        let object_width = (hflags & 0xC0) >> 6;
        let name_present = (hflags & 0x20) != 0;
        let name_width = (hflags & 0x18) >> 3;
        let dli = V5Dli::from_bits(hflags);

        let attr_width = (aflags & 0xC0) >> 6;
        let attr_present = (aflags & 0x20) != 0;
        let attr_compression = aflags & 0x07;

        let body_width = (bflags & 0xC0) >> 6;
        let body_present = (bflags & 0x20) != 0;
        let body_compression = bflags & 0x07;

        let Some(chunks) = read_var_uint(&mut header_probe, object_width) else {
            losses.push(BrlcadLossCode::ContainerTruncated.note(format!(
                "BRL-CAD v5 Object_Length at offset {record_offset} is truncated"
            )));
            break;
        };
        let Some(total_bytes) = index_from_u64(chunks).and_then(|c| c.checked_mul(DB5_CHUNK_BYTES))
        else {
            losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
                "BRL-CAD v5 Object_Length ({chunks} chunks) at offset {record_offset} overflows address space"
            )));
            break;
        };

        let Some(fixed_and_len) = header_probe.position().checked_sub(record_offset) else {
            break;
        };
        let Some(min_record_bytes) = fixed_and_len.checked_add(1) else {
            break;
        };
        if total_bytes < min_record_bytes {
            losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
                "BRL-CAD v5 Object_Length ({total_bytes} bytes) at offset {record_offset} is smaller than header"
            )));
            break;
        }
        if root.remaining() < total_bytes {
            losses.push(BrlcadLossCode::ContainerTruncated.note(format!(
                "BRL-CAD v5 record at offset {record_offset} declares {total_bytes} bytes but only {} bytes remain",
                root.remaining()
            )));
            break;
        }

        let Some(record_end) = record_offset.checked_add(total_bytes) else {
            losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
                "BRL-CAD v5 record at offset {record_offset} end overflows"
            )));
            break;
        };
        let Some(record_view) = root.child(record_offset, record_end) else {
            break;
        };
        let Some(magic2_idx) = total_bytes.checked_sub(1) else {
            break;
        };
        let Some(&magic2) = record_view.window().get(magic2_idx) else {
            break;
        };
        if magic2 != DB5_MAGIC2 {
            losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
                "BRL-CAD v5 record at offset {record_offset} has invalid end magic 0x{magic2:02x} (expected 0x{DB5_MAGIC2:02x})"
            )));
            break;
        }

        // Advance outer stream cursor past this record.
        if root.skip(total_bytes).is_none() {
            break;
        }
        total_record_count = total_record_count
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("BRL-CAD v5 record count overflow".into()))?;

        match dli {
            V5Dli::HeaderObject => {
                continue;
            }
            V5Dli::FreeStorage => {
                free_object_count = free_object_count.checked_add(1).ok_or_else(|| {
                    CodecError::Malformed("BRL-CAD v5 free count overflow".into())
                })?;
                continue;
            }
            V5Dli::Reserved => {
                losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
                    "BRL-CAD v5 record at offset {record_offset} uses reserved DLI=3"
                )));
                continue;
            }
            V5Dli::ApplicationData => {}
        }

        // Interior payload excludes the trailing Magic2 byte.
        let (Some(interior_end), Some(interior_start)) = (
            record_end.checked_sub(1),
            record_offset.checked_add(fixed_and_len),
        ) else {
            losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
                "BRL-CAD v5 interior bounds overflow at offset {record_offset}"
            )));
            continue;
        };
        let Some(mut interior) = record_view.child(interior_start, interior_end) else {
            losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
                "BRL-CAD v5 interior bounds invalid at offset {record_offset}"
            )));
            continue;
        };

        let name = if name_present {
            let Some(name_len_u64) = read_var_uint(&mut interior, name_width) else {
                losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
                    "BRL-CAD v5 object at offset {record_offset} has truncated Name_Length"
                )));
                continue;
            };
            let Some(name_len) = index_from_u64(name_len_u64) else {
                losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
                    "BRL-CAD v5 object at offset {record_offset} has out-of-range Name_Length"
                )));
                continue;
            };
            let Some(raw_name) = interior.take(name_len) else {
                losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
                    "BRL-CAD v5 object at offset {record_offset} Name_Length ({name_len}) exceeds record"
                )));
                continue;
            };
            decode_nul_trimmed(raw_name)
        } else {
            String::new()
        };

        let mut attributes = BTreeMap::new();
        if attr_present {
            let Some(attr_len_u64) = read_var_uint(&mut interior, attr_width) else {
                losses.push(BrlcadLossCode::AttributesUnreadable.note(format!(
                    "BRL-CAD v5 object `{name}` has truncated Attributes_Length"
                )));
                continue;
            };
            let Some(attr_len) = index_from_u64(attr_len_u64) else {
                losses.push(BrlcadLossCode::AttributesUnreadable.note(format!(
                    "BRL-CAD v5 object `{name}` has out-of-range Attributes_Length"
                )));
                continue;
            };
            let attr_start = interior.position();
            let Some(attr_end) = attr_start.checked_add(attr_len) else {
                losses.push(BrlcadLossCode::AttributesUnreadable.note(format!(
                    "BRL-CAD v5 object `{name}` Attributes_Length overflow"
                )));
                continue;
            };
            let Some(attr_view) = interior.child(attr_start, attr_end) else {
                losses.push(BrlcadLossCode::AttributesUnreadable.note(format!(
                    "BRL-CAD v5 object `{name}` Attributes_Length ({attr_len}) exceeds record"
                )));
                continue;
            };
            if interior.skip(attr_len).is_none() {
                continue;
            }
            match attr_compression {
                DB5_ZZZ_UNCOMPRESSED => {
                    parse_avs(attr_view.unread(), &name, &mut attributes, losses);
                }
                DB5_ZZZ_GZIP => {
                    let mut part_losses = Vec::new();
                    let outcome = ctx.run_part(|| {
                        v5_gzip::inflate_gzip_section(
                            ctx,
                            attr_view,
                            &name,
                            "attribute",
                            &mut part_losses,
                        )
                    })?;
                    losses.extend(part_losses);
                    match outcome {
                        Ok(Some(inflated)) => {
                            parse_avs(&inflated, &name, &mut attributes, losses);
                        }
                        Ok(None) => {}
                        Err(err) => {
                            let part =
                                Part::new("brlcad", "gzip-section", attr_view, [ArenaClass::Model])
                                    .named(format!("{name}#attributes"));
                            given_up.push(ctx.give_up_part(part, Cause::Unreadable, err)?);
                        }
                    }
                }
                other => {
                    losses.push(BrlcadLossCode::CompressionUnsupported.note(format!(
                        "BRL-CAD v5 object `{name}` uses unsupported attribute compression code {other}"
                    )));
                }
            }
        }

        let mut body_owned: Option<Vec<u8>> = None;
        let raw_body_view: Option<View<'_>> = if body_present {
            let Some(body_len_u64) = read_var_uint(&mut interior, body_width) else {
                losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
                    "BRL-CAD v5 object `{name}` has truncated Body_Length"
                )));
                continue;
            };
            let Some(body_len) = index_from_u64(body_len_u64) else {
                losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
                    "BRL-CAD v5 object `{name}` has out-of-range Body_Length"
                )));
                continue;
            };
            let body_start = interior.position();
            let Some(body_end) = body_start.checked_add(body_len) else {
                losses.push(
                    BrlcadLossCode::ContainerMalformed
                        .note(format!("BRL-CAD v5 object `{name}` Body_Length overflow")),
                );
                continue;
            };
            let Some(bv) = interior.child(body_start, body_end) else {
                losses.push(BrlcadLossCode::ContainerMalformed.note(format!(
                    "BRL-CAD v5 object `{name}` Body_Length ({body_len}) exceeds record"
                )));
                continue;
            };
            if interior.skip(body_len).is_none() {
                continue;
            }
            match body_compression {
                DB5_ZZZ_UNCOMPRESSED => Some(bv),
                DB5_ZZZ_GZIP => {
                    let mut part_losses = Vec::new();
                    let outcome = ctx.run_part(|| {
                        v5_gzip::inflate_gzip_section(ctx, bv, &name, "body", &mut part_losses)
                    })?;
                    losses.extend(part_losses);
                    match outcome {
                        Ok(inflated) => {
                            body_owned = inflated;
                        }
                        Err(err) => {
                            let part = Part::new("brlcad", "gzip-section", bv, [ArenaClass::Model])
                                .named(format!("{name}#body"));
                            given_up.push(ctx.give_up_part(part, Cause::Unreadable, err)?);
                        }
                    }
                    None
                }
                other => {
                    losses.push(BrlcadLossCode::CompressionUnsupported.note(format!(
                        "BRL-CAD v5 object `{name}` uses unsupported body compression code {other}"
                    )));
                    None
                }
            }
        } else {
            None
        };
        let body_view: Option<View<'_>> = match &body_owned {
            Some(buf) => Some(View::over_retained(buf)),
            None => raw_body_view,
        };

        let major_type = V5MajorType::from_raw(major_raw);
        let brlcad_minor =
            (major_type == V5MajorType::Brlcad).then_some(V5BrlcadMinor::from_raw(minor_raw));
        let body_bytes = body_view.map_or(0, |v| v.window().len());

        if major_type == V5MajorType::AttributeOnly && name == "_GLOBAL" {
            populate_global_meta(&attributes, &mut global, losses);
            continue;
        }

        let payload = match brlcad_minor {
            Some(V5BrlcadMinor::Bot) => match body_view {
                Some(bv) => match parse_bot_body(bv, &name, budget, losses) {
                    Some(bot) => V5ObjectPayload::Bot(bot),
                    None => V5ObjectPayload::Unparsed,
                },
                None => {
                    if body_compression == 0 {
                        losses.push(BrlcadLossCode::BotUnreadable.note(format!(
                            "BRL-CAD ID_BOT `{name}` has no readable body payload"
                        )));
                    }
                    V5ObjectPayload::Unparsed
                }
            },
            Some(V5BrlcadMinor::Combination) => match body_view {
                Some(bv) => match parse_comb_body(bv, &name, budget, losses) {
                    Some(comb) => V5ObjectPayload::Combination(comb),
                    None => V5ObjectPayload::Unparsed,
                },
                None if !body_present => V5ObjectPayload::Combination(ParsedComb {
                    matrices: Vec::new(),
                    leaves: Vec::new(),
                    has_non_union_ops: false,
                    rpn_valid: true,
                    union_op_count: 0,
                    intersect_op_count: 0,
                    subtract_op_count: 0,
                    xor_op_count: 0,
                    not_op_count: 0,
                }),
                None => V5ObjectPayload::Unparsed,
            },
            Some(V5BrlcadMinor::Pnts) => match body_view {
                Some(bv) => match pnts::parse_pnts_body(bv, &name, budget, losses) {
                    Some(pc) => V5ObjectPayload::Pnts(pc),
                    None => V5ObjectPayload::Unparsed,
                },
                None => V5ObjectPayload::Unparsed,
            },
            Some(minor) => {
                if let Some(kind) = csg_kind_for_minor(minor) {
                    match body_view {
                        Some(bv) => {
                            match csg::parse_csg_primitive(kind, bv, &name, budget, losses) {
                                Some(prim) => V5ObjectPayload::CsgPrimitive(prim),
                                None => V5ObjectPayload::Unparsed,
                            }
                        }
                        None => V5ObjectPayload::Unparsed,
                    }
                } else if let Some(ext_kind) = extended_kind_for_minor(minor) {
                    match body_view {
                        Some(bv) => match csg_extended::parse_extended_primitive(
                            ext_kind, bv, &name, budget, losses,
                        ) {
                            Some(prim) => V5ObjectPayload::ExtendedPrimitive(prim),
                            None => V5ObjectPayload::Unparsed,
                        },
                        None => V5ObjectPayload::Unparsed,
                    }
                } else {
                    V5ObjectPayload::Unparsed
                }
            }
            _ => V5ObjectPayload::Unparsed,
        };

        objects.push(V5Object {
            name,
            major_type,
            minor_raw,
            brlcad_minor,
            record_bytes: total_bytes,
            body_bytes,
            attributes,
            payload,
        });
    }

    Ok(ParsedV5 {
        global,
        objects,
        free_object_count,
        total_record_count,
    })
}

fn csg_kind_for_minor(minor: V5BrlcadMinor) -> Option<CsgPrimitiveKind> {
    match minor {
        V5BrlcadMinor::Tor => Some(CsgPrimitiveKind::Tor),
        V5BrlcadMinor::Tgc => Some(CsgPrimitiveKind::Tgc),
        V5BrlcadMinor::Rec => Some(CsgPrimitiveKind::Rec),
        V5BrlcadMinor::Ell => Some(CsgPrimitiveKind::Ell),
        V5BrlcadMinor::Sph => Some(CsgPrimitiveKind::Sph),
        V5BrlcadMinor::Arb8 => Some(CsgPrimitiveKind::Arb8),
        V5BrlcadMinor::Arbn => Some(CsgPrimitiveKind::Arbn),
        _ => None,
    }
}

fn extended_kind_for_minor(minor: V5BrlcadMinor) -> Option<ExtendedPrimitiveKind> {
    match minor {
        V5BrlcadMinor::Rpc => Some(ExtendedPrimitiveKind::Rpc),
        V5BrlcadMinor::Rhc => Some(ExtendedPrimitiveKind::Rhc),
        V5BrlcadMinor::Epa => Some(ExtendedPrimitiveKind::Epa),
        V5BrlcadMinor::Ehy => Some(ExtendedPrimitiveKind::Ehy),
        V5BrlcadMinor::Eto => Some(ExtendedPrimitiveKind::Eto),
        V5BrlcadMinor::Pipe => Some(ExtendedPrimitiveKind::Pipe),
        _ => None,
    }
}

fn decode_nul_trimmed(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let slice = bytes.get(..end).unwrap_or_default();
    String::from_utf8_lossy(slice).into_owned()
}

fn parse_avs(
    bytes: &[u8],
    object_name: &str,
    out: &mut BTreeMap<String, String>,
    losses: &mut Vec<LossNote>,
) {
    let mut pos = 0_usize;
    let mut pairs = 0_usize;
    while pos < bytes.len() {
        if pairs >= MAX_V5_ATTR_PAIRS {
            losses.push(BrlcadLossCode::ScanCapped.note(format!(
                "BRL-CAD v5 object `{object_name}` attributes exceeded {MAX_V5_ATTR_PAIRS} entries"
            )));
            break;
        }
        let Some(rest) = bytes.get(pos..) else {
            break;
        };
        let Some(key_rel) = rest.iter().position(|&b| b == 0) else {
            losses.push(BrlcadLossCode::AttributesUnreadable.note(format!(
                "BRL-CAD v5 object `{object_name}` has unterminated attribute key"
            )));
            break;
        };
        if key_rel == 0 {
            // Double-NUL / empty key terminates the AVS list.
            break;
        }
        let key_slice = rest.get(..key_rel).unwrap_or_default();
        let Some(after_key) = pos.checked_add(key_rel).and_then(|p| p.checked_add(1)) else {
            break;
        };
        let Some(val_rest) = bytes.get(after_key..) else {
            losses.push(BrlcadLossCode::AttributesUnreadable.note(format!(
                "BRL-CAD v5 object `{object_name}` attribute key has no value"
            )));
            break;
        };
        let Some(val_rel) = val_rest.iter().position(|&b| b == 0) else {
            losses.push(BrlcadLossCode::AttributesUnreadable.note(format!(
                "BRL-CAD v5 object `{object_name}` has unterminated attribute value"
            )));
            break;
        };
        let val_slice = val_rest.get(..val_rel).unwrap_or_default();
        let key = String::from_utf8_lossy(key_slice).into_owned();
        let value = String::from_utf8_lossy(val_slice).into_owned();
        out.insert(key, value);
        let Some(next_pairs) = pairs.checked_add(1) else {
            break;
        };
        pairs = next_pairs;
        let Some(next_pos) = after_key
            .checked_add(val_rel)
            .and_then(|p| p.checked_add(1))
        else {
            break;
        };
        pos = next_pos;
    }
}

fn populate_global_meta(
    attrs: &BTreeMap<String, String>,
    global: &mut GlobalMeta,
    losses: &mut Vec<LossNote>,
) {
    global.present = true;
    for (key, value) in attrs {
        match key.as_str() {
            "title" => {
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    global.title = Some(trimmed.to_owned());
                }
            }
            "units" => {
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    global.units_raw = Some(trimmed.to_owned());
                    if let Ok(factor) = trimmed.parse::<f64>() {
                        if factor.is_finite() && factor > 0.0 {
                            global.units_factor = Some(factor);
                            if let Some((sym, label)) = match_local2base_unit(factor) {
                                global.unit_symbol = Some(sym);
                                global.unit_label = Some(label);
                            } else {
                                losses.push(BrlcadLossCode::UnitsUnrecognized.note(format!(
                                    "BRL-CAD _GLOBAL units factor `{trimmed}` mm/unit does not match a standard linear unit"
                                )));
                            }
                        } else {
                            losses.push(BrlcadLossCode::UnitsUnrecognized.note(format!(
                                "BRL-CAD _GLOBAL units value `{trimmed}` is non-positive or non-finite"
                            )));
                        }
                    } else {
                        losses.push(BrlcadLossCode::UnitsUnrecognized.note(format!(
                            "BRL-CAD _GLOBAL units value `{trimmed}` is not a valid floating-point factor"
                        )));
                    }
                }
            }
            "regionid_colortable" => {
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    global.regionid_colortable_raw = Some(trimmed.to_owned());
                    global.regionid_colortable_entries = count_colortable_entries(trimmed);
                }
            }
            _ => {
                global.extra_attributes.insert(key.clone(), value.clone());
            }
        }
    }
}

fn match_local2base_unit(mm_per_unit: f64) -> Option<(UnitSymbol, &'static str)> {
    const TABLE: &[UnitSymbol] = &[
        UnitSymbol::Nm,
        UnitSymbol::Um,
        UnitSymbol::Mm,
        UnitSymbol::Cm,
        UnitSymbol::M,
        UnitSymbol::Km,
        UnitSymbol::In,
        UnitSymbol::Ft,
        UnitSymbol::Yd,
        UnitSymbol::Mi,
    ];
    for &symbol in TABLE {
        let expected = symbol.canonical().0;
        let rel_err = (mm_per_unit - expected).abs() / expected;
        if rel_err <= UNIT_FACTOR_REL_TOL {
            return Some((symbol, symbol.name()));
        }
    }
    None
}

fn count_colortable_entries(text: &str) -> usize {
    let mut count = 0_usize;
    let mut in_brace = false;
    for ch in text.chars() {
        if ch == '{' {
            in_brace = true;
        } else if ch == '}' && in_brace {
            in_brace = false;
            if let Some(next) = count.checked_add(1) {
                count = next;
            }
        }
    }
    count
}

fn parse_rgb_triple(raw: &str) -> Option<[u8; 3]> {
    let mut parts = raw.split(['/', ' ', ',']).filter(|part| !part.is_empty());
    let r = parts.next()?.parse::<u8>().ok()?;
    let g = parts.next()?.parse::<u8>().ok()?;
    let b = parts.next()?.parse::<u8>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some([r, g, b])
}

fn parse_bot_body(
    mut view: View<'_>,
    name: &str,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> Option<ParsedBot> {
    let (Some(num_vertices_u32), Some(num_faces_u32), Some(orientation), Some(mode), Some(flags)) = (
        view.u32_be(),
        view.u32_be(),
        view.u8(),
        view.u8(),
        view.u16_be(),
    ) else {
        losses.push(BrlcadLossCode::BotUnreadable.note(format!(
            "BRL-CAD ID_BOT `{name}` body is shorter than the 12-byte BoT header"
        )));
        return None;
    };

    let use_floats = (flags & BOT_FLAG_USE_FLOATS) != 0;
    let coord_bytes = if use_floats { 4_usize } else { 8_usize };
    let vertex_stride = coord_bytes.checked_mul(3)?;
    let face_stride = 12_usize;

    let Some(num_vertices_bounded) = view.counted(u64::from(num_vertices_u32), vertex_stride)
    else {
        losses.push(BrlcadLossCode::BotUnreadable.note(format!(
            "BRL-CAD ID_BOT `{name}` declares {num_vertices_u32} vertices exceeding body size"
        )));
        return None;
    };
    let num_vertices = num_vertices_bounded.get();
    if num_vertices > MAX_BOT_VERTICES {
        losses.push(BrlcadLossCode::ScanCapped.note(format!(
            "BRL-CAD ID_BOT `{name}` vertex count ({num_vertices}) exceeds cap ({MAX_BOT_VERTICES})"
        )));
        return None;
    }

    let num_faces = index_from_u32(num_faces_u32);
    if num_faces > MAX_BOT_FACES {
        losses.push(BrlcadLossCode::ScanCapped.note(format!(
            "BRL-CAD ID_BOT `{name}` face count ({num_faces}) exceeds cap ({MAX_BOT_FACES})"
        )));
        return None;
    }

    let vertex_bytes = num_vertices.checked_mul(vertex_stride)?;
    let face_bytes = num_faces.checked_mul(face_stride)?;
    let needed_core = vertex_bytes.checked_add(face_bytes)?;
    if view.remaining() < needed_core {
        losses.push(BrlcadLossCode::BotUnreadable.note(format!(
            "BRL-CAD ID_BOT `{name}` declares {num_vertices} vertices and {num_faces} faces requiring {needed_core} bytes, but only {} bytes remain",
            view.remaining()
        )));
        return None;
    }

    let total_work = num_vertices.checked_add(num_faces)?;
    if !budget.charge_by(total_work) {
        losses.push(BrlcadLossCode::ScanCapped.note(format!(
            "BRL-CAD ID_BOT `{name}` exceeded work budget ({num_vertices} vertices, {num_faces} faces)"
        )));
        return None;
    }

    let mut vertices = Vec::new();
    if vertices.try_reserve_exact(num_vertices).is_err() {
        return None;
    }
    for _ in 0..num_vertices {
        let (x, y, z) = if use_floats {
            (
                f64::from(view.f32_be()?),
                f64::from(view.f32_be()?),
                f64::from(view.f32_be()?),
            )
        } else {
            (view.f64_be()?, view.f64_be()?, view.f64_be()?)
        };
        vertices.push([x, y, z]);
    }

    let flip_winding = orientation == BOT_ORIENT_CW;
    let mut faces = Vec::new();
    if faces.try_reserve_exact(num_faces).is_err() {
        return None;
    }
    for _ in 0..num_faces {
        let a = view.u32_be()?;
        let b = view.u32_be()?;
        let c = view.u32_be()?;
        if flip_winding {
            faces.push([a, c, b]);
        } else {
            faces.push([a, b, c]);
        }
    }

    let has_plate_thickness = mode == BOT_MODE_PLATE || mode == BOT_MODE_PLATE_NOCOS;
    if has_plate_thickness {
        let thickness_bytes = num_faces.checked_mul(coord_bytes)?;
        let face_mode_bytes = num_faces.checked_add(7).map(|n| n / 8)?;
        let plate_bytes = thickness_bytes.checked_add(face_mode_bytes)?;
        if view.skip(plate_bytes).is_none() {
            losses.push(BrlcadLossCode::BotUnreadable.note(format!(
                "BRL-CAD ID_BOT `{name}` plate-mode thickness section is truncated"
            )));
            return Some(ParsedBot {
                mode,
                orientation,
                flags,
                vertices,
                faces,
                corner_normals: None,
                has_plate_thickness,
                has_texture_uvs: (flags & BOT_FLAG_HAS_TEXTURE_UVS) != 0,
            });
        }
    }

    let mut corner_normals = None;
    if (flags & BOT_FLAG_HAS_SURFACE_NORMALS) != 0 {
        corner_normals = parse_bot_normals(
            &mut view,
            name,
            num_faces,
            use_floats,
            flip_winding,
            budget,
            losses,
        );
    }

    Some(ParsedBot {
        mode,
        orientation,
        flags,
        vertices,
        faces,
        corner_normals,
        has_plate_thickness,
        has_texture_uvs: (flags & BOT_FLAG_HAS_TEXTURE_UVS) != 0,
    })
}

fn parse_bot_normals(
    view: &mut View<'_>,
    name: &str,
    num_faces: usize,
    use_floats: bool,
    flip_winding: bool,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> Option<Vec<[[f64; 3]; 3]>> {
    let (Some(num_normals_u32), Some(num_face_normals_u32)) = (view.u32_be(), view.u32_be()) else {
        losses.push(BrlcadLossCode::BotUnreadable.note(format!(
            "BRL-CAD ID_BOT `{name}` surface normals header is truncated"
        )));
        return None;
    };
    let coord_bytes = if use_floats { 4_usize } else { 8_usize };
    let normal_stride = coord_bytes.checked_mul(3)?;
    let num_normals = view
        .counted(u64::from(num_normals_u32), normal_stride)?
        .get();
    let num_face_normals = index_from_u32(num_face_normals_u32);
    if num_normals > MAX_BOT_NORMALS || num_face_normals > MAX_BOT_FACES {
        losses.push(BrlcadLossCode::ScanCapped.note(format!(
            "BRL-CAD ID_BOT `{name}` normal table exceeds cap ({num_normals} normals, {num_face_normals} face normals)"
        )));
        return None;
    }
    let normals_bytes = num_normals.checked_mul(normal_stride)?;
    let face_normals_bytes = num_face_normals.checked_mul(12)?;
    let total_bytes = normals_bytes.checked_add(face_normals_bytes)?;
    if view.remaining() < total_bytes {
        losses.push(BrlcadLossCode::BotUnreadable.note(format!(
            "BRL-CAD ID_BOT `{name}` surface normals payload is truncated"
        )));
        return None;
    }
    let work = num_normals.checked_add(num_face_normals)?;
    if !budget.charge_by(work) {
        return None;
    }

    let mut normals = Vec::new();
    if normals.try_reserve_exact(num_normals).is_err() {
        return None;
    }
    for _ in 0..num_normals {
        let (nx, ny, nz) = if use_floats {
            (
                f64::from(view.f32_be()?),
                f64::from(view.f32_be()?),
                f64::from(view.f32_be()?),
            )
        } else {
            (view.f64_be()?, view.f64_be()?, view.f64_be()?)
        };
        normals.push([nx, ny, nz]);
    }

    if num_face_normals != num_faces {
        // discarded-value: skip mismatched face-normal indices and fall back to unshaded triangles
        let _ = view.skip(face_normals_bytes);
        return None;
    }

    let mut out = Vec::new();
    if out.try_reserve_exact(num_face_normals).is_err() {
        return None;
    }
    for _ in 0..num_face_normals {
        let i0 = index_from_u32(view.u32_be()?);
        let i1 = index_from_u32(view.u32_be()?);
        let i2 = index_from_u32(view.u32_be()?);
        let (Some(&n0), Some(&n1), Some(&n2)) = (normals.get(i0), normals.get(i1), normals.get(i2))
        else {
            return None;
        };
        if flip_winding {
            out.push([n0, n2, n1]);
        } else {
            out.push([n0, n1, n2]);
        }
    }
    Some(out)
}

fn parse_comb_body(
    mut view: View<'_>,
    name: &str,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> Option<ParsedComb> {
    if view.is_empty() {
        return Some(ParsedComb {
            matrices: Vec::new(),
            leaves: Vec::new(),
            has_non_union_ops: false,
            rpn_valid: true,
            union_op_count: 0,
            intersect_op_count: 0,
            subtract_op_count: 0,
            xor_op_count: 0,
            not_op_count: 0,
        });
    }

    let wid = view.u8()?;
    if wid > 3 {
        losses.push(BrlcadLossCode::CombinationUnreadable.note(format!(
            "BRL-CAD ID_COMBINATION `{name}` declares invalid width code {wid}"
        )));
        return None;
    }

    let (Some(nmat_u64), Some(nleaf_u64), Some(leaf_bytes_u64), Some(rpn_len_u64)) = (
        read_var_uint(&mut view, wid),
        read_var_uint(&mut view, wid),
        read_var_uint(&mut view, wid),
        read_var_uint(&mut view, wid),
    ) else {
        losses.push(BrlcadLossCode::CombinationUnreadable.note(format!(
            "BRL-CAD ID_COMBINATION `{name}` header counts are truncated"
        )));
        return None;
    };

    let Some(nmat_bounded) = view.counted(nmat_u64, 128) else {
        losses.push(BrlcadLossCode::CombinationUnreadable.note(format!(
            "BRL-CAD ID_COMBINATION `{name}` declares {nmat_u64} matrices exceeding body size"
        )));
        return None;
    };
    let nmat = nmat_bounded.get();
    let Some(nleaf) = index_from_u64(nleaf_u64) else {
        losses.push(BrlcadLossCode::CombinationUnreadable.note(format!(
            "BRL-CAD ID_COMBINATION `{name}` leaf count overflows address space"
        )));
        return None;
    };
    let Some(leaf_bytes) = index_from_u64(leaf_bytes_u64) else {
        losses.push(BrlcadLossCode::CombinationUnreadable.note(format!(
            "BRL-CAD ID_COMBINATION `{name}` leaf byte length overflows address space"
        )));
        return None;
    };
    let Some(rpn_len) = index_from_u64(rpn_len_u64) else {
        losses.push(BrlcadLossCode::CombinationUnreadable.note(format!(
            "BRL-CAD ID_COMBINATION `{name}` RPN length overflows address space"
        )));
        return None;
    };

    if nmat > MAX_COMB_MATRICES || nleaf > MAX_COMB_LEAVES || rpn_len > MAX_COMB_RPN_LEN {
        losses.push(BrlcadLossCode::ScanCapped.note(format!(
            "BRL-CAD ID_COMBINATION `{name}` exceeds bounds (nmat={nmat}, nleaf={nleaf}, rpn_len={rpn_len})"
        )));
        return None;
    }

    let mat_bytes = nmat.checked_mul(128)?;
    let needed = mat_bytes.checked_add(leaf_bytes)?.checked_add(rpn_len)?;
    if view.remaining() < needed {
        losses.push(BrlcadLossCode::CombinationUnreadable.note(format!(
            "BRL-CAD ID_COMBINATION `{name}` payload truncated: needs {needed} bytes, {} remain",
            view.remaining()
        )));
        return None;
    }

    let work = nmat.checked_add(nleaf)?.checked_add(rpn_len)?;
    if !budget.charge_by(work) {
        losses.push(BrlcadLossCode::ScanCapped.note(format!(
            "BRL-CAD ID_COMBINATION `{name}` exceeded work budget"
        )));
        return None;
    }

    let mut matrices = Vec::new();
    if matrices.try_reserve_exact(nmat).is_err() {
        return None;
    }
    for _ in 0..nmat {
        let mut mat = [0.0_f64; 16];
        for slot in &mut mat {
            *slot = view.f64_be()?;
        }
        matrices.push(mat);
    }

    let leaf_start = view.position();
    let leaf_end = leaf_start.checked_add(leaf_bytes)?;
    let mut leaf_view = view.child(leaf_start, leaf_end)?;
    view.skip(leaf_bytes)?;

    let sentinel = width_sentinel(wid);
    let mut leaves = Vec::new();
    if leaves.try_reserve_exact(nleaf).is_err() {
        return None;
    }
    for leaf_idx in 0..nleaf {
        let unread = leaf_view.unread();
        let Some(nul_pos) = unread.iter().position(|&b| b == 0) else {
            losses.push(BrlcadLossCode::CombinationUnreadable.note(format!(
                "BRL-CAD ID_COMBINATION `{name}` leaf {leaf_idx} name is not NUL-terminated"
            )));
            break;
        };
        let raw_name = leaf_view.take(nul_pos)?;
        // discarded-value: consume the NUL terminator whose offset was just located
        let _ = leaf_view.u8()?;
        let leaf_name = String::from_utf8_lossy(raw_name).into_owned();

        let matrix_index = if nmat > 0 {
            let Some(raw_idx) = read_var_uint(&mut leaf_view, wid) else {
                losses.push(BrlcadLossCode::CombinationUnreadable.note(format!(
                    "BRL-CAD ID_COMBINATION `{name}` leaf `{leaf_name}` is missing its matrix index"
                )));
                break;
            };
            if raw_idx == sentinel {
                None
            } else if let Some(idx) = index_from_u64(raw_idx).filter(|&i| i < nmat) {
                Some(idx)
            } else {
                losses.push(BrlcadLossCode::CombinationUnreadable.note(format!(
                    "BRL-CAD ID_COMBINATION `{name}` leaf `{leaf_name}` matrix index {raw_idx} is out of range (nmat={nmat})"
                )));
                None
            }
        } else {
            None
        };

        leaves.push(CombLeaf {
            name: leaf_name,
            matrix_index,
        });
    }

    let mut union_op_count = 0_usize;
    let mut intersect_op_count = 0_usize;
    let mut subtract_op_count = 0_usize;
    let mut xor_op_count = 0_usize;
    let mut not_op_count = 0_usize;
    let mut has_non_union_ops = false;
    let mut rpn_valid = true;

    if rpn_len == 0 {
        if let Some(ops) = leaves.len().checked_sub(1) {
            union_op_count = ops;
        }
    } else {
        let rpn_bytes = view.take(rpn_len)?;
        let mut stack_depth = 0_usize;
        let mut leaf_tokens = 0_usize;
        for &tok in rpn_bytes {
            match tok {
                COMB_TOKEN_LEAF => {
                    let Some(next_depth) = stack_depth.checked_add(1) else {
                        rpn_valid = false;
                        break;
                    };
                    let Some(next_leaves) = leaf_tokens.checked_add(1) else {
                        rpn_valid = false;
                        break;
                    };
                    stack_depth = next_depth;
                    leaf_tokens = next_leaves;
                }
                COMB_TOKEN_UNION => {
                    if stack_depth < 2 {
                        rpn_valid = false;
                        break;
                    }
                    let Some(next_depth) = stack_depth.checked_sub(1) else {
                        rpn_valid = false;
                        break;
                    };
                    stack_depth = next_depth;
                    if let Some(next) = union_op_count.checked_add(1) {
                        union_op_count = next;
                    }
                }
                COMB_TOKEN_INTERSECT => {
                    if stack_depth < 2 {
                        rpn_valid = false;
                        break;
                    }
                    let Some(next_depth) = stack_depth.checked_sub(1) else {
                        rpn_valid = false;
                        break;
                    };
                    stack_depth = next_depth;
                    if let Some(next) = intersect_op_count.checked_add(1) {
                        intersect_op_count = next;
                    }
                    has_non_union_ops = true;
                }
                COMB_TOKEN_SUBTRACT => {
                    if stack_depth < 2 {
                        rpn_valid = false;
                        break;
                    }
                    let Some(next_depth) = stack_depth.checked_sub(1) else {
                        rpn_valid = false;
                        break;
                    };
                    stack_depth = next_depth;
                    if let Some(next) = subtract_op_count.checked_add(1) {
                        subtract_op_count = next;
                    }
                    has_non_union_ops = true;
                }
                COMB_TOKEN_XOR => {
                    if stack_depth < 2 {
                        rpn_valid = false;
                        break;
                    }
                    let Some(next_depth) = stack_depth.checked_sub(1) else {
                        rpn_valid = false;
                        break;
                    };
                    stack_depth = next_depth;
                    if let Some(next) = xor_op_count.checked_add(1) {
                        xor_op_count = next;
                    }
                    has_non_union_ops = true;
                }
                COMB_TOKEN_NOT => {
                    if stack_depth < 1 {
                        rpn_valid = false;
                        break;
                    }
                    if let Some(next) = not_op_count.checked_add(1) {
                        not_op_count = next;
                    }
                    has_non_union_ops = true;
                }
                _ => {
                    rpn_valid = false;
                    break;
                }
            }
        }
        if !rpn_valid || stack_depth != 1 || leaf_tokens != leaves.len() {
            rpn_valid = false;
            losses.push(BrlcadLossCode::CombinationUnreadable.note(format!(
                "BRL-CAD ID_COMBINATION `{name}` RPN expression failed validation (tokens={rpn_len}, leaf_tokens={leaf_tokens}, leaves={})",
                leaves.len()
            )));
        }
    }

    Some(ParsedComb {
        matrices,
        leaves,
        has_non_union_ops,
        rpn_valid,
        union_op_count,
        intersect_op_count,
        subtract_op_count,
        xor_op_count,
        not_op_count,
    })
}
