// SPDX-License-Identifier: Apache-2.0
//! Pre-R13 (`MC0.0`, `AC1.2` through `AC1009`) file header, header variables,
//! table directory entries, and R11/R12 auxiliary header decoding.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{index_from_u32, u64_from_index, View};

use crate::legacy::sentinels::{legacy_crc16, LegacySentinel};
use crate::legacy::LegacyVersion;

/// Fixed byte offset where the 5-entry table directory starts in R2.10..R12.
pub(crate) const LEGACY_TABLE_DIR_OFFSET: usize = 0x2C;

/// Fixed byte offset where header variables start in R2.10..R12.
pub(crate) const LEGACY_HEADER_VARS_OFFSET: usize = 0x5E;

/// Fixed byte offset where header variables start in R1.1..R1.4 (`MC0.0`, `AC1.2`, `AC1.40`).
pub(crate) const LEGACY_EARLY_VARS_OFFSET: usize = 0x0C;

/// Number of fixed-size table directory records stored at `0x2C` in R2.10..R12.
const FIXED_TABLE_COUNT: usize = 5;

/// Fixed slot width in bytes of one table directory record.
const TABLE_DIR_ENTRY_LEN: usize = 10;

/// Bit mask applied to `blocks_size` and `extras_size` header fields.
pub(crate) const SECTION_SIZE_MASK: u32 = 0x00FF_FFFF;

/// Maximum number of table check entries accepted inside an R11/R12 auxiliary header.
// resource-cap: MAX_AUX_TABLE_CHECKS = 1
const MAX_AUX_TABLE_CHECKS: usize = 16;

/// Table slot identifiers matching pre-R13 header ordering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum LegacyTableKind {
    Block,
    Layer,
    Style,
    Ltype,
    View,
    Ucs,
    Vport,
    AppId,
    DimStyle,
    Vx,
}

impl LegacyTableKind {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Block => "BLOCK",
            Self::Layer => "LAYER",
            Self::Style => "STYLE",
            Self::Ltype => "LTYPE",
            Self::View => "VIEW",
            Self::Ucs => "UCS",
            Self::Vport => "VPORT",
            Self::AppId => "APPID",
            Self::DimStyle => "DIMSTYLE",
            Self::Vx => "VX",
        }
    }

    pub(crate) const fn sentinels(self) -> (LegacySentinel, LegacySentinel) {
        match self {
            Self::Block => (LegacySentinel::BlockBegin, LegacySentinel::BlockEnd),
            Self::Layer => (LegacySentinel::LayerBegin, LegacySentinel::LayerEnd),
            Self::Style => (LegacySentinel::StyleBegin, LegacySentinel::StyleEnd),
            Self::Ltype => (LegacySentinel::LtypeBegin, LegacySentinel::LtypeEnd),
            Self::View => (LegacySentinel::ViewBegin, LegacySentinel::ViewEnd),
            Self::Ucs => (LegacySentinel::UcsBegin, LegacySentinel::UcsEnd),
            Self::Vport => (LegacySentinel::VportBegin, LegacySentinel::VportEnd),
            Self::AppId => (LegacySentinel::AppIdBegin, LegacySentinel::AppIdEnd),
            Self::DimStyle => (LegacySentinel::DimStyleBegin, LegacySentinel::DimStyleEnd),
            Self::Vx => (LegacySentinel::VxBegin, LegacySentinel::VxEnd),
        }
    }
}

/// Directory locator describing one fixed-stride table section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyTableLocator {
    pub(crate) kind: LegacyTableKind,
    pub(crate) record_size: u16,
    pub(crate) count: i16,
    pub(crate) flags: u16,
    pub(crate) address: u32,
}

/// Fixed header fields preceding the variable block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyFileHeader {
    pub(crate) version: LegacyVersion,
    pub(crate) maintenance_version: u8,
    pub(crate) header_flag: u8,
    pub(crate) num_entity_sections: u16,
    pub(crate) num_table_sections: u16,
    pub(crate) num_header_vars: u16,
    pub(crate) dwg_version_byte: u8,
    pub(crate) entities_start: u32,
    pub(crate) entities_end: u32,
    pub(crate) blocks_start: u32,
    pub(crate) blocks_size: u32,
    pub(crate) blocks_size_raw: u32,
    pub(crate) extras_start: u32,
    pub(crate) extras_size: u32,
    pub(crate) extras_size_raw: u32,
}

/// Parsed pre-R13 drawing header variables.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LegacyHeaderVars {
    pub(crate) insbase: [f64; 3],
    pub(crate) dwg_size: Option<u32>,
    pub(crate) num_entities: Option<u16>,
    pub(crate) plinegen: Option<bool>,
    pub(crate) extmin: [f64; 3],
    pub(crate) extmax: [f64; 3],
    pub(crate) limmin: [f64; 2],
    pub(crate) limmax: [f64; 2],
    pub(crate) viewctr: [f64; 3],
    pub(crate) viewsize: f64,
    pub(crate) snapmode: u16,
    pub(crate) snapunit: [f64; 2],
    pub(crate) snapbase: Option<[f64; 2]>,
    pub(crate) snapang: Option<f64>,
    pub(crate) snapstyle: Option<u16>,
    pub(crate) snapisopair: Option<u16>,
    pub(crate) gridmode: u16,
    pub(crate) gridunit: [f64; 2],
    pub(crate) orthomode: bool,
    pub(crate) regenmode: bool,
    pub(crate) fillmode: bool,
    pub(crate) qtextmode: Option<bool>,
    pub(crate) dragmode: Option<u16>,
    pub(crate) ltscale: Option<f64>,
    pub(crate) textsize: f64,
    pub(crate) tracewid: f64,
    pub(crate) clayer: i16,
    pub(crate) cecolor: u16,
    pub(crate) old_cecolor_lo: Option<u32>,
    pub(crate) old_cecolor_hi: Option<u32>,
    pub(crate) layer_colors: Vec<u16>,
    pub(crate) dimarrow: Option<f64>,
    pub(crate) psltscale: Option<bool>,
    pub(crate) treedepth: Option<u16>,
    pub(crate) aspect_ratio: Option<f64>,
    pub(crate) lunits: u16,
    pub(crate) luprec: u16,
    pub(crate) axismode: u16,
    pub(crate) axisunit: [f64; 2],
    pub(crate) sketchinc: f64,
    pub(crate) filletrad: f64,
    pub(crate) aunits: Option<u16>,
    pub(crate) auprec: Option<u16>,
    pub(crate) textstyle: Option<i16>,
    pub(crate) osmode: Option<u16>,
    pub(crate) attmode: Option<u16>,
    pub(crate) menu: Option<String>,
    pub(crate) dimscale: Option<f64>,
    pub(crate) dimasz: Option<f64>,
    pub(crate) dimexo: Option<f64>,
    pub(crate) dimdli: Option<f64>,
    pub(crate) dimexe: Option<f64>,
    pub(crate) dimtp: Option<f64>,
    pub(crate) dimtm: Option<f64>,
    pub(crate) dimtxt: Option<f64>,
    pub(crate) dimcen: Option<f64>,
    pub(crate) dimtsz: Option<f64>,
    pub(crate) dimtol: Option<u16>,
    pub(crate) dimlim: Option<u16>,
    pub(crate) dimtih: Option<u8>,
    pub(crate) dimtoh: Option<u8>,
    pub(crate) dimse1: Option<u8>,
    pub(crate) dimse2: Option<u8>,
    pub(crate) dimtad: Option<u8>,
    pub(crate) limcheck: Option<bool>,
    pub(crate) elevation: Option<f64>,
    pub(crate) thickness: Option<f64>,
    pub(crate) viewdir: Option<[f64; 3]>,
    pub(crate) flag_3d: Option<u16>,
    pub(crate) blipmode: Option<bool>,
    pub(crate) dimzin: Option<u8>,
    pub(crate) dimrnd: Option<f64>,
    pub(crate) dimdle: Option<f64>,
    pub(crate) dimblk: Option<String>,
    pub(crate) circle_zoom: Option<u16>,
    pub(crate) coords: Option<u16>,
    pub(crate) celtype: Option<i16>,
    pub(crate) tdcreate: Option<(u32, u32)>,
    pub(crate) tdupdate: Option<(u32, u32)>,
    pub(crate) tdindwg: Option<(u32, u32)>,
    pub(crate) tdusrtimer: Option<(u32, u32)>,
    pub(crate) usrtimer: Option<bool>,
    pub(crate) fastzoom: Option<bool>,
    pub(crate) skpoly: Option<bool>,
    pub(crate) angbase: Option<f64>,
    pub(crate) angdir: Option<bool>,
    pub(crate) pdmode: Option<u16>,
    pub(crate) pdsize: Option<f64>,
    pub(crate) plinewid: Option<f64>,
    pub(crate) useri: Option<[i16; 5]>,
    pub(crate) userr: Option<[f64; 5]>,
    pub(crate) dimalt: Option<u8>,
    pub(crate) dimaltd: Option<u8>,
    pub(crate) dimaso: Option<u8>,
    pub(crate) dimsho: Option<u8>,
    pub(crate) dimpost: Option<String>,
    pub(crate) dimapost: Option<String>,
    pub(crate) dimaltf: Option<f64>,
    pub(crate) dimlfac: Option<f64>,
    pub(crate) splinesegs: Option<u16>,
    pub(crate) splframe: Option<bool>,
    pub(crate) attreq: Option<u16>,
    pub(crate) attdia: Option<u16>,
    pub(crate) chamfera: Option<f64>,
    pub(crate) chamferb: Option<f64>,
    pub(crate) mirrtext: Option<bool>,
    pub(crate) codepage: Option<u16>,
    pub(crate) ucsorg: Option<[f64; 3]>,
    pub(crate) ucsxdir: Option<[f64; 3]>,
    pub(crate) ucsydir: Option<[f64; 3]>,
    pub(crate) target: Option<[f64; 3]>,
    pub(crate) lenslength: Option<f64>,
    pub(crate) viewtwist: Option<f64>,
    pub(crate) frontz: Option<f64>,
    pub(crate) backz: Option<f64>,
    pub(crate) viewmode: Option<u16>,
    pub(crate) dimtofl: Option<u8>,
    pub(crate) dimblk1: Option<String>,
    pub(crate) dimblk2: Option<String>,
    pub(crate) dimsah: Option<u8>,
    pub(crate) dimtix: Option<u8>,
    pub(crate) dimsoxd: Option<u8>,
    pub(crate) dimtvp: Option<f64>,
    pub(crate) handling: Option<u16>,
    pub(crate) handseed: Option<u64>,
    pub(crate) surfu: Option<u16>,
    pub(crate) surfv: Option<u16>,
    pub(crate) surftype: Option<u16>,
    pub(crate) surftab1: Option<u16>,
    pub(crate) surftab2: Option<u16>,
    pub(crate) flatland: Option<bool>,
    pub(crate) splinetype: Option<u16>,
    pub(crate) ucsicon: Option<u16>,
    pub(crate) ucsname: Option<i16>,
    pub(crate) worldview: Option<bool>,
    pub(crate) dimclrd: Option<u16>,
    pub(crate) dimclre: Option<u16>,
    pub(crate) dimclrt: Option<u16>,
    pub(crate) shadedge: Option<u16>,
    pub(crate) shadedif: Option<u16>,
    pub(crate) unitmode: Option<u16>,
    pub(crate) unit_ratios: Option<[f64; 4]>,
    pub(crate) unit_names: Option<[String; 4]>,
    pub(crate) dimtfac: Option<f64>,
    pub(crate) pucsorg: Option<[f64; 3]>,
    pub(crate) pucsxdir: Option<[f64; 3]>,
    pub(crate) pucsydir: Option<[f64; 3]>,
    pub(crate) pucsname: Option<i16>,
    pub(crate) tilemode: Option<bool>,
    pub(crate) plimcheck: Option<bool>,
    pub(crate) pextmin: Option<[f64; 3]>,
    pub(crate) pextmax: Option<[f64; 3]>,
    pub(crate) plimmin: Option<[f64; 2]>,
    pub(crate) plimmax: Option<[f64; 2]>,
    pub(crate) pinsbase: Option<[f64; 3]>,
    pub(crate) maxactvp: Option<u16>,
    pub(crate) dimgap: Option<f64>,
    pub(crate) pelevation: Option<f64>,
    pub(crate) visretain: Option<bool>,
}

/// R11/R12 (`AC1009`) trailing auxiliary header record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyAuxHeader {
    pub(crate) num_vars: u16,
    pub(crate) size: u16,
    pub(crate) entities_start: u32,
    pub(crate) entities_end: u32,
    pub(crate) blocks_start: u32,
    pub(crate) extras_start: u32,
    pub(crate) handling: u16,
    pub(crate) handseed: u64,
    pub(crate) aux_address: u32,
    pub(crate) crc_ok: bool,
    pub(crate) end_sentinel_ok: bool,
    pub(crate) table_checks_ok: bool,
}

/// Parsed file header, header variables, table locators, and diagnostics.
pub(crate) struct ParsedLegacyHeader {
    pub(crate) header: LegacyFileHeader,
    pub(crate) vars: LegacyHeaderVars,
    pub(crate) table_locators: Vec<LegacyTableLocator>,
    pub(crate) header_crc_ok: Option<bool>,
    pub(crate) entities_sentinel_ok: Option<bool>,
    pub(crate) warnings: Vec<String>,
}

/// Reads a fixed-width single-byte NUL-terminated string from `cursor`.
pub(crate) fn read_fixed_cstr(cursor: &mut View<'_>, len: usize) -> Option<String> {
    let raw = cursor.take(len)?;
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    Some(raw.get(..end)?.iter().map(|&b| char::from(b)).collect())
}

pub(crate) fn read_point2(cursor: &mut View<'_>) -> Option<[f64; 2]> {
    Some([cursor.f64_le()?, cursor.f64_le()?])
}

pub(crate) fn read_point3(cursor: &mut View<'_>) -> Option<[f64; 3]> {
    Some([cursor.f64_le()?, cursor.f64_le()?, cursor.f64_le()?])
}

fn read_table_locator(cursor: &mut View<'_>, kind: LegacyTableKind) -> Option<LegacyTableLocator> {
    Some(LegacyTableLocator {
        kind,
        record_size: cursor.u16_le()?,
        count: cursor.i16_le()?,
        flags: cursor.u16_le()?,
        address: cursor.u32_le()?,
    })
}

/// Parses the fixed header, table locators, and header variables from `root`.
pub(crate) fn parse_header(root: View<'_>, version: LegacyVersion) -> Option<ParsedLegacyHeader> {
    if !version.has_table_directory() {
        return parse_early_header(root, version);
    }
    parse_tabled_header(root, version)
}

fn parse_early_header(root: View<'_>, version: LegacyVersion) -> Option<ParsedLegacyHeader> {
    let mut cursor = root;
    cursor.seek(LEGACY_EARLY_VARS_OFFSET)?;

    let mut warnings = Vec::new();
    let mut vars = LegacyHeaderVars {
        insbase: read_point3(&mut cursor)?,
        ..LegacyHeaderVars::default()
    };
    let dwg_size = cursor.u32_le()?;
    let num_entities = cursor.u16_le()?;
    vars.dwg_size = Some(dwg_size);
    vars.num_entities = Some(num_entities);
    vars.extmin = read_point3(&mut cursor)?;
    vars.extmax = read_point3(&mut cursor)?;
    vars.limmin = read_point2(&mut cursor)?;
    vars.limmax = read_point2(&mut cursor)?;
    vars.viewctr = read_point3(&mut cursor)?;
    vars.viewsize = cursor.f64_le()?;
    vars.snapmode = cursor.u16_le()?;
    vars.snapunit = [cursor.f64_le()?, 0.0];
    vars.gridmode = cursor.u16_le()?;
    vars.gridunit = [cursor.f64_le()?, 0.0];
    vars.orthomode = cursor.u16_le()? != 0;
    vars.regenmode = cursor.u16_le()? != 0;
    vars.fillmode = cursor.u16_le()? != 0;
    vars.textsize = cursor.f64_le()?;
    vars.tracewid = cursor.f64_le()?;
    vars.clayer = cursor.i16_le()?;
    vars.cecolor = cursor.u16_le()?;

    let mut layer_colors = Vec::with_capacity(128);
    for _ in 0..128 {
        layer_colors.push(cursor.u16_le()?);
    }
    vars.layer_colors = layer_colors;

    if version != LegacyVersion::Mc00 {
        vars.dimarrow = Some(cursor.f64_le()?);
        vars.aspect_ratio = Some(cursor.f64_le()?);
    }
    if version == LegacyVersion::Ac140 {
        vars.lunits = cursor.u16_le()?;
        vars.luprec = cursor.u16_le()?;
        vars.dimtol = Some(cursor.u16_le()?);
        vars.dimlim = Some(cursor.u16_le()?);
        vars.axismode = cursor.u16_le()?;
        vars.axisunit = read_point2(&mut cursor)?;
        vars.sketchinc = cursor.f64_le()?;
        vars.filletrad = cursor.f64_le()?;
    }

    let ent_start = u32::try_from(cursor.position()).ok()?;
    let file_len = u64_from_index(root.window().len());
    let ent_end = if u64::from(dwg_size) > file_len {
        warnings.push(format!(
            "early legacy dwg_size 0x{dwg_size:x} exceeds {file_len}-byte input"
        ));
        u32::try_from(file_len).ok()?
    } else {
        dwg_size
    };

    let header = LegacyFileHeader {
        version,
        maintenance_version: 0,
        header_flag: 0,
        num_entity_sections: 1,
        num_table_sections: 0,
        num_header_vars: 0,
        dwg_version_byte: 0,
        entities_start: ent_start,
        entities_end: ent_end,
        blocks_start: 0,
        blocks_size: 0,
        blocks_size_raw: 0,
        extras_start: 0,
        extras_size: 0,
        extras_size_raw: 0,
    };

    Some(ParsedLegacyHeader {
        header,
        vars,
        table_locators: Vec::new(),
        header_crc_ok: None,
        entities_sentinel_ok: None,
        warnings,
    })
}

fn parse_tabled_header(root: View<'_>, version: LegacyVersion) -> Option<ParsedLegacyHeader> {
    const INITIAL_TABLE_CAP: usize = FIXED_TABLE_COUNT + 5;
    let mut cursor = root;
    cursor.seek(0x0B)?;

    let maintenance_version = cursor.u8()?;
    let header_flag = cursor.u8()?;
    let num_entity_sections = cursor.u16_le()?;
    let num_table_sections = cursor.u16_le()?;
    let num_header_vars = cursor.u16_le()?;
    let dwg_version_byte = cursor.u8()?;
    let entities_start = cursor.u32_le()?;
    let entities_end = cursor.u32_le()?;
    let blocks_start = cursor.u32_le()?;
    let blocks_size_raw = cursor.u32_le()?;
    let extras_start = cursor.u32_le()?;
    let extras_size_raw = cursor.u32_le()?;

    if cursor.position() != LEGACY_TABLE_DIR_OFFSET {
        return None;
    }

    let fixed_kinds = [
        LegacyTableKind::Block,
        LegacyTableKind::Layer,
        LegacyTableKind::Style,
        LegacyTableKind::Ltype,
        LegacyTableKind::View,
    ];
    let mut table_locators = Vec::with_capacity(INITIAL_TABLE_CAP);
    for kind in fixed_kinds {
        table_locators.push(read_table_locator(&mut cursor, kind)?);
    }

    if cursor.position() != LEGACY_HEADER_VARS_OFFSET {
        return None;
    }

    let header = LegacyFileHeader {
        version,
        maintenance_version,
        header_flag,
        num_entity_sections,
        num_table_sections,
        num_header_vars,
        dwg_version_byte,
        entities_start,
        entities_end,
        blocks_start,
        blocks_size: blocks_size_raw & SECTION_SIZE_MASK,
        blocks_size_raw,
        extras_start,
        extras_size: extras_size_raw & SECTION_SIZE_MASK,
        extras_size_raw,
    };

    let mut warnings = Vec::new();
    let mut vars = LegacyHeaderVars {
        insbase: read_point3(&mut cursor)?,
        ..LegacyHeaderVars::default()
    };
    if version.is_r10_or_later() {
        vars.plinegen = Some(cursor.u16_le()? != 0);
    } else {
        vars.num_entities = Some(cursor.u16_le()?);
    }
    vars.extmin = read_point3(&mut cursor)?;
    vars.extmax = read_point3(&mut cursor)?;
    vars.limmin = read_point2(&mut cursor)?;
    vars.limmax = read_point2(&mut cursor)?;
    vars.viewctr = read_point3(&mut cursor)?;
    vars.viewsize = cursor.f64_le()?;
    vars.snapmode = cursor.u16_le()?;
    vars.snapunit = read_point2(&mut cursor)?;
    vars.snapbase = Some(read_point2(&mut cursor)?);
    vars.snapang = Some(cursor.f64_le()?);
    vars.snapstyle = Some(cursor.u16_le()?);
    vars.snapisopair = Some(cursor.u16_le()?);
    vars.gridmode = cursor.u16_le()?;
    vars.gridunit = read_point2(&mut cursor)?;
    vars.orthomode = cursor.u16_le()? != 0;
    vars.regenmode = cursor.u16_le()? != 0;
    vars.fillmode = cursor.u16_le()? != 0;
    vars.qtextmode = Some(cursor.u16_le()? != 0);
    vars.dragmode = Some(cursor.u16_le()?);
    vars.ltscale = Some(cursor.f64_le()?);
    vars.textsize = cursor.f64_le()?;
    vars.tracewid = cursor.f64_le()?;
    vars.clayer = cursor.i16_le()?;
    vars.old_cecolor_lo = Some(cursor.u32_le()?);
    vars.old_cecolor_hi = Some(cursor.u32_le()?);
    cursor.skip(2)?; // unknown word
    if version.is_r10_or_later() {
        vars.psltscale = Some(cursor.u16_le()? != 0);
        vars.treedepth = Some(cursor.u16_le()?);
        cursor.skip(2)?; // unknown word
    } else {
        cursor.skip(6)?; // three pre-R10 unknown words
    }
    vars.aspect_ratio = Some(cursor.f64_le()?);
    vars.lunits = cursor.u16_le()?;
    vars.luprec = cursor.u16_le()?;
    vars.axismode = cursor.u16_le()?;
    vars.axisunit = read_point2(&mut cursor)?;
    vars.sketchinc = cursor.f64_le()?;
    vars.filletrad = cursor.f64_le()?;
    vars.aunits = Some(cursor.u16_le()?);
    vars.auprec = Some(cursor.u16_le()?);
    vars.textstyle = Some(cursor.i16_le()?);
    vars.osmode = Some(cursor.u16_le()?);
    vars.attmode = Some(cursor.u16_le()?);
    let mut menu = read_fixed_cstr(&mut cursor, 15)?;
    vars.dimscale = Some(cursor.f64_le()?);
    vars.dimasz = Some(cursor.f64_le()?);
    vars.dimexo = Some(cursor.f64_le()?);
    vars.dimdli = Some(cursor.f64_le()?);
    vars.dimexe = Some(cursor.f64_le()?);
    vars.dimtp = Some(cursor.f64_le()?);
    vars.dimtm = Some(cursor.f64_le()?);
    vars.dimtxt = Some(cursor.f64_le()?);
    vars.dimcen = Some(cursor.f64_le()?);
    vars.dimtsz = Some(cursor.f64_le()?);
    vars.dimtol = Some(u16::from(cursor.u8()?));
    vars.dimlim = Some(u16::from(cursor.u8()?));
    vars.dimtih = Some(cursor.u8()?);
    vars.dimtoh = Some(cursor.u8()?);
    vars.dimse1 = Some(cursor.u8()?);
    vars.dimse2 = Some(cursor.u8()?);
    vars.dimtad = Some(cursor.u8()?);

    if num_header_vars > 74 {
        vars.limcheck = Some(cursor.u8()? != 0);
        let menu_ext = cursor.take(46)?;
        if menu_ext.get(1).copied().unwrap_or(0) != 0 {
            let tail = &menu_ext[1..];
            let end = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
            for &b in &tail[..end] {
                menu.push(char::from(b));
            }
        }
        vars.elevation = Some(cursor.f64_le()?);
        vars.thickness = Some(cursor.f64_le()?);
        vars.viewdir = Some(read_point3(&mut cursor)?);
        cursor.skip(144)?; // legacy alternate vpoint axes
        vars.flag_3d = Some(cursor.u16_le()?);
        vars.blipmode = Some(cursor.u16_le()? != 0);
    }
    vars.menu = Some(menu);

    if num_header_vars > 83 {
        vars.dimzin = Some(cursor.u8()?);
        vars.dimrnd = Some(cursor.f64_le()?);
        vars.dimdle = Some(cursor.f64_le()?);
        vars.dimblk = Some(read_fixed_cstr(&mut cursor, 33)?);
        vars.circle_zoom = Some(cursor.u16_le()?);
        vars.coords = Some(cursor.u16_le()?);
        vars.cecolor = cursor.u16_le()?;
        vars.celtype = Some(cursor.i16_le()?);
        vars.tdcreate = Some((cursor.u32_le()?, cursor.u32_le()?));
        vars.tdupdate = Some((cursor.u32_le()?, cursor.u32_le()?));
        vars.tdindwg = Some((cursor.u32_le()?, cursor.u32_le()?));
        vars.tdusrtimer = Some((cursor.u32_le()?, cursor.u32_le()?));
        vars.usrtimer = Some(cursor.u16_le()? != 0);
        vars.fastzoom = Some(cursor.u16_le()? != 0);
        vars.skpoly = Some(cursor.u16_le()? != 0);
        cursor.skip(14)?; // save timestamp fields
        vars.angbase = Some(cursor.f64_le()?);
        vars.angdir = Some(cursor.u16_le()? != 0);
    }

    if num_header_vars > 101 {
        vars.pdmode = Some(cursor.u16_le()?);
        vars.pdsize = Some(cursor.f64_le()?);
        vars.plinewid = Some(cursor.f64_le()?);
    }

    if num_header_vars > 104 {
        vars.useri = Some([
            cursor.i16_le()?,
            cursor.i16_le()?,
            cursor.i16_le()?,
            cursor.i16_le()?,
            cursor.i16_le()?,
        ]);
        vars.userr = Some([
            cursor.f64_le()?,
            cursor.f64_le()?,
            cursor.f64_le()?,
            cursor.f64_le()?,
            cursor.f64_le()?,
        ]);
    }

    if num_header_vars > 114 {
        vars.dimalt = Some(cursor.u8()?);
        vars.dimaltd = Some(cursor.u8()?);
        vars.dimaso = Some(cursor.u8()?);
        vars.dimsho = Some(cursor.u8()?);
        vars.dimpost = Some(read_fixed_cstr(&mut cursor, 16)?);
        vars.dimapost = Some(read_fixed_cstr(&mut cursor, 16)?);
    }

    if num_header_vars > 120 {
        vars.dimaltf = Some(cursor.f64_le()?);
        vars.dimlfac = Some(cursor.f64_le()?);
    }

    if num_header_vars > 122 {
        vars.splinesegs = Some(cursor.u16_le()?);
        vars.splframe = Some(cursor.u16_le()? != 0);
        vars.attreq = Some(cursor.u16_le()?);
        vars.attdia = Some(cursor.u16_le()?);
        vars.chamfera = Some(cursor.f64_le()?);
        vars.chamferb = Some(cursor.f64_le()?);
        vars.mirrtext = Some(cursor.u16_le()? != 0);
    }

    if num_header_vars > 129 {
        table_locators.push(read_table_locator(&mut cursor, LegacyTableKind::Ucs)?);
        vars.codepage = Some(cursor.u16_le()?);
        vars.ucsorg = Some(read_point3(&mut cursor)?);
        vars.ucsxdir = Some(read_point3(&mut cursor)?);
        vars.ucsydir = Some(read_point3(&mut cursor)?);
        vars.target = Some(read_point3(&mut cursor)?);
        vars.lenslength = Some(cursor.f64_le()?);
        vars.viewtwist = Some(cursor.f64_le()?);
        vars.frontz = Some(cursor.f64_le()?);
        vars.backz = Some(cursor.f64_le()?);
        vars.viewmode = Some(cursor.u16_le()?);
        vars.dimtofl = Some(cursor.u8()?);
        vars.dimblk1 = Some(read_fixed_cstr(&mut cursor, 33)?);
        vars.dimblk2 = Some(read_fixed_cstr(&mut cursor, 33)?);
        vars.dimsah = Some(cursor.u8()?);
        vars.dimtix = Some(cursor.u8()?);
        vars.dimsoxd = Some(cursor.u8()?);
        vars.dimtvp = Some(cursor.f64_le()?);
        cursor.skip(33)?; // unknown string slot
        vars.handling = Some(cursor.u16_le()?);
        vars.handseed = Some(cursor.u64_be()?);
        vars.surfu = Some(cursor.u16_le()?);
        vars.surfv = Some(cursor.u16_le()?);
        vars.surftype = Some(cursor.u16_le()?);
        vars.surftab1 = Some(cursor.u16_le()?);
        vars.surftab2 = Some(cursor.u16_le()?);
        table_locators.push(read_table_locator(&mut cursor, LegacyTableKind::Vport)?);
        vars.flatland = Some(cursor.u16_le()? != 0);
        vars.splinetype = Some(cursor.u16_le()?);
        vars.ucsicon = Some(cursor.u16_le()?);
        vars.ucsname = Some(cursor.i16_le()?);
    }

    if num_header_vars > 158 {
        table_locators.push(read_table_locator(&mut cursor, LegacyTableKind::AppId)?);
        vars.worldview = Some(cursor.u16_le()? != 0);
    }

    if num_header_vars > 160 {
        cursor.skip(4)?; // two pre-DIMSTYLE unknown words
        table_locators.push(read_table_locator(&mut cursor, LegacyTableKind::DimStyle)?);
        cursor.skip(5)?; // five unknown bytes before dimension colors
        vars.dimclrd = Some(cursor.u16_le()?);
        vars.dimclre = Some(cursor.u16_le()?);
        vars.dimclrt = Some(cursor.u16_le()?);
        vars.shadedge = Some(cursor.u16_le()?);
        vars.shadedif = Some(cursor.u16_le()?);
        cursor.skip(2)?; // unknown word
        vars.unitmode = Some(cursor.u16_le()?);
        vars.unit_ratios = Some([
            cursor.f64_le()?,
            cursor.f64_le()?,
            cursor.f64_le()?,
            cursor.f64_le()?,
        ]);
        vars.unit_names = Some([
            read_fixed_cstr(&mut cursor, 32)?,
            read_fixed_cstr(&mut cursor, 32)?,
            read_fixed_cstr(&mut cursor, 32)?,
            read_fixed_cstr(&mut cursor, 32)?,
        ]);
        vars.dimtfac = Some(cursor.f64_le()?);
        vars.pucsorg = Some(read_point3(&mut cursor)?);
        vars.pucsxdir = Some(read_point3(&mut cursor)?);
        vars.pucsydir = Some(read_point3(&mut cursor)?);
        vars.pucsname = Some(cursor.i16_le()?);
        vars.tilemode = Some(cursor.u16_le()? != 0);
        vars.plimcheck = Some(cursor.u16_le()? != 0);
        cursor.skip(2)?; // unknown word
        vars.pextmin = Some(read_point3(&mut cursor)?);
        vars.pextmax = Some(read_point3(&mut cursor)?);
        vars.plimmin = Some(read_point2(&mut cursor)?);
        vars.plimmax = Some(read_point2(&mut cursor)?);
        vars.pinsbase = Some(read_point3(&mut cursor)?);
        table_locators.push(read_table_locator(&mut cursor, LegacyTableKind::Vx)?);
        vars.maxactvp = Some(cursor.u16_le()?);
        vars.dimgap = Some(cursor.f64_le()?);
        vars.pelevation = Some(cursor.f64_le()?);
    }

    if num_header_vars > 204 {
        vars.visretain = Some(cursor.u16_le()? != 0);
    }

    let header_end_offset = cursor.position();
    let mut header_crc_ok = None;
    let mut entities_sentinel_ok = None;

    if version.has_r11_framing() {
        let stored_crc = cursor.u16_le()?;
        let computed = root.window().get(..header_end_offset).map(legacy_crc16)?;
        let crc_ok = computed == stored_crc;
        if !crc_ok {
            warnings.push(format!(
                "legacy header CRC-16 mismatch: stored 0x{stored_crc:04x}, computed 0x{computed:04x}"
            ));
        }
        header_crc_ok = Some(crc_ok);

        let sentinel = cursor.array::<16>()?;
        let sent_ok = sentinel == LegacySentinel::EntitiesBegin.bytes();
        if !sent_ok {
            warnings.push("legacy header is not followed by ENTITIES begin sentinel".to_owned());
        }
        entities_sentinel_ok = Some(sent_ok);
    }

    if u64_from_index(cursor.position()) != u64::from(entities_start) {
        warnings.push(format!(
            "legacy header ends at 0x{:x}, entities_start is 0x{entities_start:x}",
            cursor.position()
        ));
    }

    Some(ParsedLegacyHeader {
        header,
        vars,
        table_locators,
        header_crc_ok,
        entities_sentinel_ok,
        warnings,
    })
}

/// Scans for the R11/R12 trailing auxiliary header and validates its CRC and
/// section pointers.
pub(crate) fn parse_aux_header(
    root: View<'_>,
    header: &LegacyFileHeader,
    locators: &[LegacyTableLocator],
    warnings: &mut Vec<String>,
) -> Option<LegacyAuxHeader> {
    if !header.version.has_r11_framing() {
        return None;
    }
    let window = root.window();
    let begin_sig = LegacySentinel::AuxHeaderBegin.bytes();
    let pos = window
        .windows(begin_sig.len())
        .rposition(|w| w == begin_sig)?;
    let body_start = pos.checked_add(16)?;
    let mut cursor = root;
    cursor.seek(body_start)?;

    let num_vars = cursor.u16_le()?;
    let size = cursor.u16_le()?;
    let entities_start = cursor.u32_le()?;
    let entities_end = cursor.u32_le()?;
    let blocks_start = cursor.u32_le()?;
    let extras_start = cursor.u32_le()?;
    let handling = cursor.u16_le()?;
    let handseed = cursor.u64_be()?;
    let num_tables = usize::from(cursor.u16_le()?).min(MAX_AUX_TABLE_CHECKS);

    let mut table_checks_ok = true;
    for idx in 0..num_tables {
        let _table_id = cursor.u16_le()?;
        let rec_size = cursor.u16_le()?;
        let count = cursor.i16_le()?;
        let address = cursor.u32_le()?;
        if let Some(expected) = locators.get(idx) {
            if expected.record_size != rec_size
                || expected.count != count
                || expected.address != address
            {
                table_checks_ok = false;
            }
        }
    }

    let aux_address = cursor.u32_le()?;
    let stored_crc = cursor.u16_le()?;
    let end_sentinel_ok = cursor
        .array::<16>()
        .is_some_and(|s| s == LegacySentinel::AuxHeaderEnd.bytes());

    let crc_len = usize::from(size).checked_sub(2)?;
    let crc_end = body_start.checked_add(crc_len)?;
    let crc_ok = window
        .get(body_start..crc_end)
        .is_some_and(|slice| legacy_crc16(slice) == stored_crc);

    if !crc_ok {
        warnings.push("R11/R12 auxiliary header CRC-16 mismatch".to_owned());
    }
    if !end_sentinel_ok {
        warnings.push("R11/R12 auxiliary header missing trailing end sentinel".to_owned());
    }
    if index_from_u32(aux_address) != pos {
        warnings.push(format!(
            "R11/R12 auxiliary header self-address 0x{aux_address:x} differs from 0x{pos:x}"
        ));
    }

    Some(LegacyAuxHeader {
        num_vars,
        size,
        entities_start,
        entities_end,
        blocks_start,
        extras_start,
        handling,
        handseed,
        aux_address,
        crc_ok,
        end_sentinel_ok,
        table_checks_ok,
    })
}

/// Validates a lightweight table-directory slice during `detect()`.
pub(crate) fn probe_table_dir_looks_valid(window: &[u8], file_len: usize) -> bool {
    if window.len() < LEGACY_HEADER_VARS_OFFSET {
        return false;
    }
    let Some(header_flag) = window.get(0x0C).copied() else {
        return false;
    };
    if !matches!(header_flag, 0x00 | 0x01 | 0x03 | 0x05 | 0xCD) {
        return false;
    }
    let Some(nentsec) = View::u16_le_at(window, 0x0D) else {
        return false;
    };
    let Some(nvars) = View::u16_le_at(window, 0x11) else {
        return false;
    };
    if nentsec != 3 || !(50..=300).contains(&nvars) {
        return false;
    }
    let Some(ent_start) = View::u32_le_at(window, 0x14).map(index_from_u32) else {
        return false;
    };
    let Some(ent_end) = View::u32_le_at(window, 0x18).map(index_from_u32) else {
        return false;
    };
    if ent_start < LEGACY_HEADER_VARS_OFFSET || ent_start > ent_end || ent_end > file_len {
        return false;
    }
    // Check that each fixed table slot has a plausible address inside the file.
    for idx in 0..FIXED_TABLE_COUNT {
        let Some(base) = idx
            .checked_mul(TABLE_DIR_ENTRY_LEN)
            .and_then(|off| LEGACY_TABLE_DIR_OFFSET.checked_add(off))
        else {
            return false;
        };
        let Some(rec_size) = View::u16_le_at(window, base) else {
            return false;
        };
        let Some(count) = base
            .checked_add(2)
            .and_then(|off| View::i16_le_at(window, off))
        else {
            return false;
        };
        let Some(addr) = base
            .checked_add(6)
            .and_then(|off| View::u32_le_at(window, off))
            .map(index_from_u32)
        else {
            return false;
        };
        if count < 0 {
            return false;
        }
        if count > 0 {
            let Ok(count_usize) = usize::try_from(count) else {
                return false;
            };
            let Some(span) = count_usize.checked_mul(usize::from(rec_size)) else {
                return false;
            };
            let Some(end) = addr.checked_add(span) else {
                return false;
            };
            if rec_size < 33 || addr < LEGACY_HEADER_VARS_OFFSET || end > file_len {
                return false;
            }
        }
    }
    true
}
