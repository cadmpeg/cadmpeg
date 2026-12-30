// SPDX-License-Identifier: Apache-2.0
//! Fixed-stride pre-R13 table section parsing (`BLOCK`, `LAYER`, `STYLE`,
//! `LTYPE`, `VIEW`, `UCS`, `VPORT`, `APPID`, `DIMSTYLE`, `VX`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{index_from_u32, View, WorkBudget};

use crate::legacy::header::{
    read_fixed_cstr, read_point2, read_point3, LegacyFileHeader, LegacyTableKind,
    LegacyTableLocator,
};
use crate::legacy::sentinels::legacy_crc16;
use crate::legacy::LegacyVersion;

/// Maximum records admitted from a single pre-R13 table.
// resource-cap: MAX_LEGACY_TABLE_RECORDS = 1
const MAX_LEGACY_TABLE_RECORDS: usize = 65_536;

/// Table record flag bit marking a deleted/erased entry.
pub(crate) const TABLE_FLAG_ERASED: u8 = 0x80;

/// Common header fields of one fixed-stride legacy table record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyTableCommon {
    /// Original 0-based slot index (preserved across erased slots because
    /// entities reference table entries by slot index).
    pub(crate) index: u16,
    pub(crate) flag: u8,
    pub(crate) erased: bool,
    pub(crate) name: String,
    pub(crate) used: Option<u16>,
    pub(crate) crc_ok: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyBlockHeaderRecord {
    pub(crate) common: LegacyTableCommon,
    /// Offset relative to `blocks_start` (bit `0x4000_0000` marks block space).
    pub(crate) block_offset_raw: u32,
    pub(crate) block_entity_index: Option<i16>,
    pub(crate) flag2: Option<i16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyLayerRecord {
    pub(crate) common: LegacyTableCommon,
    /// ACI color index; negative values indicate the layer is turned off.
    pub(crate) color_index: i16,
    pub(crate) ltype_index: i16,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LegacyStyleRecord {
    pub(crate) common: LegacyTableCommon,
    pub(crate) text_size: f64,
    pub(crate) width_factor: f64,
    pub(crate) oblique_angle: f64,
    pub(crate) generation: u8,
    pub(crate) last_height: f64,
    pub(crate) font_file: String,
    pub(crate) bigfont_file: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LegacyLtypeRecord {
    pub(crate) common: LegacyTableCommon,
    pub(crate) description: String,
    pub(crate) alignment: u8,
    pub(crate) num_dashes: u8,
    pub(crate) pattern_len: f64,
    pub(crate) dashes: [f64; 12],
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LegacyViewRecord {
    pub(crate) common: LegacyTableCommon,
    pub(crate) view_height: f64,
    pub(crate) view_center: [f64; 2],
    pub(crate) view_width: Option<f64>,
    pub(crate) view_dir: Option<[f64; 3]>,
    pub(crate) target: Option<[f64; 3]>,
    pub(crate) view_mode: Option<u16>,
    pub(crate) lens_length: Option<f64>,
    pub(crate) front_z: Option<f64>,
    pub(crate) back_z: Option<f64>,
    pub(crate) view_twist: Option<f64>,
    pub(crate) flag_3d: Option<u16>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LegacyUcsRecord {
    pub(crate) common: LegacyTableCommon,
    pub(crate) origin: [f64; 3],
    pub(crate) x_dir: [f64; 3],
    pub(crate) y_dir: [f64; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LegacyVportRecord {
    pub(crate) common: LegacyTableCommon,
    pub(crate) lower_left: [f64; 2],
    pub(crate) upper_right: [f64; 2],
    pub(crate) target: [f64; 3],
    pub(crate) view_dir: [f64; 3],
    pub(crate) view_twist: f64,
    pub(crate) view_height: f64,
    pub(crate) view_center: [f64; 2],
    pub(crate) aspect_ratio: f64,
    pub(crate) lens_length: f64,
    pub(crate) front_z: f64,
    pub(crate) back_z: f64,
    pub(crate) ucs_follow: u16,
    pub(crate) circle_zoom: u16,
    pub(crate) fast_zoom: u16,
    pub(crate) ucs_icon: u16,
    pub(crate) snap_mode: u16,
    pub(crate) grid_mode: u16,
    pub(crate) snap_style: u16,
    pub(crate) snap_isopair: u16,
    pub(crate) snap_angle: f64,
    pub(crate) snap_base: [f64; 2],
    pub(crate) snap_unit: [f64; 2],
    pub(crate) grid_unit: [f64; 2],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyAppIdRecord {
    pub(crate) common: LegacyTableCommon,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LegacyDimStyleRecord {
    pub(crate) common: LegacyTableCommon,
    pub(crate) dimscale: f64,
    pub(crate) dimasz: f64,
    pub(crate) dimexo: f64,
    pub(crate) dimdli: f64,
    pub(crate) dimexe: f64,
    pub(crate) dimrnd: f64,
    pub(crate) dimdle: f64,
    pub(crate) dimtp: f64,
    pub(crate) dimtm: f64,
    pub(crate) dimtxt: f64,
    pub(crate) dimcen: f64,
    pub(crate) dimtsz: f64,
    pub(crate) dimaltf: f64,
    pub(crate) dimlfac: f64,
    pub(crate) dimtvp: f64,
    pub(crate) dimtol: u8,
    pub(crate) dimlim: u8,
    pub(crate) dimtih: u8,
    pub(crate) dimtoh: u8,
    pub(crate) dimse1: u8,
    pub(crate) dimse2: u8,
    pub(crate) dimtad: u8,
    pub(crate) dimzin: u8,
    pub(crate) dimalt: u8,
    pub(crate) dimaltd: u8,
    pub(crate) dimtofl: u8,
    pub(crate) dimsah: u8,
    pub(crate) dimtix: u8,
    pub(crate) dimsoxd: u8,
    pub(crate) dimpost: String,
    pub(crate) dimapost: String,
    pub(crate) dimblk: String,
    pub(crate) dimblk1: String,
    pub(crate) dimblk2: String,
    pub(crate) dimclrd: u16,
    pub(crate) dimclre: u16,
    pub(crate) dimclrt: u16,
    pub(crate) dimupt: u8,
    pub(crate) dimtfac: f64,
    pub(crate) dimgap: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyVxRecord {
    pub(crate) common: LegacyTableCommon,
    /// Absolute file offset of the associated `VIEWPORT` entity, or `0xFFFF_FFFF`.
    pub(crate) vport_entity_address: u32,
    pub(crate) prev_entry_index: i16,
}

/// All decoded pre-R13 table sections.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LegacyTables {
    pub(crate) blocks: Vec<LegacyBlockHeaderRecord>,
    pub(crate) layers: Vec<LegacyLayerRecord>,
    pub(crate) styles: Vec<LegacyStyleRecord>,
    pub(crate) ltypes: Vec<LegacyLtypeRecord>,
    pub(crate) views: Vec<LegacyViewRecord>,
    pub(crate) ucs: Vec<LegacyUcsRecord>,
    pub(crate) vports: Vec<LegacyVportRecord>,
    pub(crate) appids: Vec<LegacyAppIdRecord>,
    pub(crate) dimstyles: Vec<LegacyDimStyleRecord>,
    pub(crate) vxs: Vec<LegacyVxRecord>,
}

/// Parses every table located by `locators` in `root`.
///
/// Table records are read from each locator's own `address` so slack bytes or
/// erased slots between tables never shift subsequent sections. A malformed
/// record costs only itself.
pub(crate) fn parse_tables(
    root: View<'_>,
    header: &LegacyFileHeader,
    locators: &[LegacyTableLocator],
    work: &WorkBudget,
    warnings: &mut Vec<String>,
) -> LegacyTables {
    let mut tables = LegacyTables::default();
    let window = root.window();
    let has_r11 = header.version.has_r11_framing();

    for loc in locators {
        let count_i16 = loc.count;
        if count_i16 < 0 {
            warnings.push(format!(
                "legacy table {} has negative count {count_i16}",
                loc.kind.label()
            ));
            continue;
        }
        let count = usize::try_from(count_i16).unwrap_or(0);
        if count > MAX_LEGACY_TABLE_RECORDS {
            warnings.push(format!(
                "legacy table {} count {count} exceeds cap {MAX_LEGACY_TABLE_RECORDS}",
                loc.kind.label()
            ));
            continue;
        }
        let addr = index_from_u32(loc.address);
        let rec_size = usize::from(loc.record_size);
        if has_r11 {
            if let Some(sent_start) = addr.checked_sub(16) {
                let (begin_sent, _) = loc.kind.sentinels();
                let begin_bytes = begin_sent.bytes();
                if window.get(sent_start..addr) != Some(begin_bytes.as_slice()) {
                    warnings.push(format!(
                        "legacy table {} missing begin sentinel at 0x{sent_start:x}",
                        loc.kind.label()
                    ));
                }
            }
        }

        if count == 0 {
            if has_r11 {
                let (_, end_sent) = loc.kind.sentinels();
                let end_bytes = end_sent.bytes();
                if let Some(end_slice_end) = addr.checked_add(16) {
                    if window.get(addr..end_slice_end) != Some(end_bytes.as_slice()) {
                        warnings.push(format!(
                            "legacy table {} missing end sentinel at 0x{addr:x}",
                            loc.kind.label()
                        ));
                    }
                }
            }
            continue;
        }

        if rec_size < 33 {
            warnings.push(format!(
                "legacy table {} record size {rec_size} is shorter than header",
                loc.kind.label()
            ));
            continue;
        }

        for idx in 0..count {
            if !work.charge() {
                warnings.push(format!(
                    "legacy table {} scan reached work bound at record {idx}",
                    loc.kind.label()
                ));
                break;
            }
            let Some(offset) = idx.checked_mul(rec_size).and_then(|d| addr.checked_add(d)) else {
                warnings.push(format!(
                    "legacy table {} record {idx} offset overflow",
                    loc.kind.label()
                ));
                break;
            };
            let Some(rec_end) = offset.checked_add(rec_size) else {
                warnings.push(format!(
                    "legacy table {} record {idx} end overflow",
                    loc.kind.label()
                ));
                break;
            };
            let Some(rec_bytes) = window.get(offset..rec_end) else {
                warnings.push(format!(
                    "legacy table {} record {idx} extends past end of file",
                    loc.kind.label()
                ));
                break;
            };

            let crc_ok = if has_r11 {
                let Some(payload_len) = rec_size.checked_sub(2) else {
                    break;
                };
                let (Some(payload), Some(stored)) = (
                    rec_bytes.get(..payload_len),
                    View::u16_le_at(rec_bytes, payload_len),
                ) else {
                    break;
                };
                let ok = legacy_crc16(payload) == stored;
                if !ok {
                    warnings.push(format!(
                        "legacy table {} record {idx} CRC-16 mismatch",
                        loc.kind.label()
                    ));
                }
                Some(ok)
            } else {
                None
            };

            let body_end = if has_r11 {
                let Some(end) = rec_size.checked_sub(2) else {
                    break;
                };
                end
            } else {
                rec_size
            };
            let mut cursor = View::over_retained(&rec_bytes[..body_end]);
            let Some(flag) = cursor.u8() else {
                continue;
            };
            let Some(name) = read_fixed_cstr(&mut cursor, 32) else {
                continue;
            };
            let used = if has_r11 { cursor.u16_le() } else { None };
            let Ok(index) = u16::try_from(idx) else {
                warnings.push(format!(
                    "legacy table {} index {idx} exceeds u16 range",
                    loc.kind.label()
                ));
                break;
            };
            let common = LegacyTableCommon {
                index,
                flag,
                erased: (flag & TABLE_FLAG_ERASED) != 0,
                name,
                used,
                crc_ok,
            };

            match loc.kind {
                LegacyTableKind::Block => {
                    let Some(block_offset_raw) = cursor.u32_le() else {
                        warnings.push(format!("legacy BLOCK[{idx}] truncated"));
                        continue;
                    };
                    let (block_entity_index, flag2) = if has_r11 {
                        (cursor.i16_le(), cursor.i16_le())
                    } else {
                        (None, None)
                    };
                    tables.blocks.push(LegacyBlockHeaderRecord {
                        common,
                        block_offset_raw,
                        block_entity_index,
                        flag2,
                    });
                }
                LegacyTableKind::Layer => {
                    let (Some(color_index), Some(ltype_index)) = (cursor.i16_le(), cursor.i16_le())
                    else {
                        warnings.push(format!("legacy LAYER[{idx}] truncated"));
                        continue;
                    };
                    tables.layers.push(LegacyLayerRecord {
                        common,
                        color_index,
                        ltype_index,
                    });
                }
                LegacyTableKind::Style => {
                    let (
                        Some(text_size),
                        Some(width_factor),
                        Some(oblique_angle),
                        Some(generation),
                        Some(last_height),
                        Some(font_file),
                    ) = (
                        cursor.f64_le(),
                        cursor.f64_le(),
                        cursor.f64_le(),
                        cursor.u8(),
                        cursor.f64_le(),
                        read_fixed_cstr(&mut cursor, 64),
                    )
                    else {
                        warnings.push(format!("legacy STYLE[{idx}] truncated"));
                        continue;
                    };
                    let bigfont_file = if cursor.remaining() >= 64 {
                        read_fixed_cstr(&mut cursor, 64).unwrap_or_default()
                    } else {
                        String::new()
                    };
                    tables.styles.push(LegacyStyleRecord {
                        common,
                        text_size,
                        width_factor,
                        oblique_angle,
                        generation,
                        last_height,
                        font_file,
                        bigfont_file,
                    });
                }
                LegacyTableKind::Ltype => {
                    let (Some(description), Some(alignment), Some(num_dashes), Some(pattern_len)) = (
                        read_fixed_cstr(&mut cursor, 48),
                        cursor.u8(),
                        cursor.u8(),
                        cursor.f64_le(),
                    ) else {
                        warnings.push(format!("legacy LTYPE[{idx}] truncated"));
                        continue;
                    };
                    let mut dashes = [0.0; 12];
                    let mut ok = true;
                    for slot in &mut dashes {
                        match cursor.f64_le() {
                            Some(v) => *slot = v,
                            None => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if !ok {
                        warnings.push(format!("legacy LTYPE[{idx}] dash array truncated"));
                        continue;
                    }
                    tables.ltypes.push(LegacyLtypeRecord {
                        common,
                        description,
                        alignment,
                        num_dashes,
                        pattern_len,
                        dashes,
                    });
                }
                LegacyTableKind::View => {
                    let Some(view) = parse_view_record(common, &mut cursor, header.version) else {
                        warnings.push(format!("legacy VIEW[{idx}] truncated"));
                        continue;
                    };
                    tables.views.push(view);
                }
                LegacyTableKind::Ucs => {
                    let (Some(origin), Some(x_dir), Some(y_dir)) = (
                        read_point3(&mut cursor),
                        read_point3(&mut cursor),
                        read_point3(&mut cursor),
                    ) else {
                        warnings.push(format!("legacy UCS[{idx}] truncated"));
                        continue;
                    };
                    tables.ucs.push(LegacyUcsRecord {
                        common,
                        origin,
                        x_dir,
                        y_dir,
                    });
                }
                LegacyTableKind::Vport => {
                    let Some(vport) = parse_vport_record(common, &mut cursor) else {
                        warnings.push(format!("legacy VPORT[{idx}] truncated"));
                        continue;
                    };
                    tables.vports.push(vport);
                }
                LegacyTableKind::AppId => {
                    tables.appids.push(LegacyAppIdRecord { common });
                }
                LegacyTableKind::DimStyle => {
                    let Some(ds) = parse_dimstyle_record(common, &mut cursor) else {
                        warnings.push(format!("legacy DIMSTYLE[{idx}] truncated"));
                        continue;
                    };
                    tables.dimstyles.push(ds);
                }
                LegacyTableKind::Vx => {
                    let (Some(vport_entity_address), Some(prev_entry_index)) =
                        (cursor.u32_le(), cursor.i16_le())
                    else {
                        warnings.push(format!("legacy VX[{idx}] truncated"));
                        continue;
                    };
                    tables.vxs.push(LegacyVxRecord {
                        common,
                        vport_entity_address,
                        prev_entry_index,
                    });
                }
            }
        }

        if has_r11 {
            let (_, end_sent) = loc.kind.sentinels();
            let end_bytes = end_sent.bytes();
            if let Some(end_addr) = count
                .checked_mul(rec_size)
                .and_then(|d| addr.checked_add(d))
            {
                if let Some(end_slice_end) = end_addr.checked_add(16) {
                    if window.get(end_addr..end_slice_end) != Some(end_bytes.as_slice()) {
                        warnings.push(format!(
                            "legacy table {} missing end sentinel at 0x{end_addr:x}",
                            loc.kind.label()
                        ));
                    }
                }
            }
        }
    }

    tables
}

fn parse_view_record(
    common: LegacyTableCommon,
    cursor: &mut View<'_>,
    version: LegacyVersion,
) -> Option<LegacyViewRecord> {
    let view_height = cursor.f64_le()?;
    let view_center = read_point2(cursor)?;
    let view_width = if cursor.remaining() >= 8 {
        cursor.f64_le()
    } else {
        None
    };
    let view_dir = if cursor.remaining() >= 24 {
        read_point3(cursor)
    } else {
        None
    };

    if version.is_r10_or_later() && cursor.remaining() >= 58 {
        // R10/R11/R12 store target, viewmode, lens, front/back clip, twist, then trailing flag_3d.
        let target = read_point3(cursor)?;
        let view_mode = cursor.u16_le()?;
        let lens_length = cursor.f64_le()?;
        let front_z = cursor.f64_le()?;
        let back_z = cursor.f64_le()?;
        let view_twist = cursor.f64_le()?;
        let flag_3d = if cursor.remaining() >= 2 {
            cursor.u16_le()
        } else {
            None
        };
        return Some(LegacyViewRecord {
            common,
            view_height,
            view_center,
            view_width,
            view_dir,
            target: Some(target),
            view_mode: Some(view_mode),
            lens_length: Some(lens_length),
            front_z: Some(front_z),
            back_z: Some(back_z),
            view_twist: Some(view_twist),
            flag_3d,
        });
    }

    let flag_3d = if cursor.remaining() >= 2 {
        cursor.u16_le()
    } else {
        None
    };
    Some(LegacyViewRecord {
        common,
        view_height,
        view_center,
        view_width,
        view_dir,
        target: None,
        view_mode: None,
        lens_length: None,
        front_z: None,
        back_z: None,
        view_twist: None,
        flag_3d,
    })
}

fn parse_vport_record(
    common: LegacyTableCommon,
    cursor: &mut View<'_>,
) -> Option<LegacyVportRecord> {
    Some(LegacyVportRecord {
        common,
        lower_left: read_point2(cursor)?,
        upper_right: read_point2(cursor)?,
        target: read_point3(cursor)?,
        view_dir: read_point3(cursor)?,
        view_twist: cursor.f64_le()?,
        view_height: cursor.f64_le()?,
        view_center: read_point2(cursor)?,
        aspect_ratio: cursor.f64_le()?,
        lens_length: cursor.f64_le()?,
        front_z: cursor.f64_le()?,
        back_z: cursor.f64_le()?,
        ucs_follow: cursor.u16_le()?,
        circle_zoom: cursor.u16_le()?,
        fast_zoom: cursor.u16_le()?,
        ucs_icon: cursor.u16_le()?,
        snap_mode: cursor.u16_le()?,
        grid_mode: cursor.u16_le()?,
        snap_style: cursor.u16_le()?,
        snap_isopair: cursor.u16_le()?,
        snap_angle: cursor.f64_le()?,
        snap_base: read_point2(cursor)?,
        snap_unit: read_point2(cursor)?,
        grid_unit: read_point2(cursor)?,
    })
}

fn parse_dimstyle_record(
    common: LegacyTableCommon,
    cursor: &mut View<'_>,
) -> Option<LegacyDimStyleRecord> {
    Some(LegacyDimStyleRecord {
        common,
        dimscale: cursor.f64_le()?,
        dimasz: cursor.f64_le()?,
        dimexo: cursor.f64_le()?,
        dimdli: cursor.f64_le()?,
        dimexe: cursor.f64_le()?,
        dimrnd: cursor.f64_le()?,
        dimdle: cursor.f64_le()?,
        dimtp: cursor.f64_le()?,
        dimtm: cursor.f64_le()?,
        dimtxt: cursor.f64_le()?,
        dimcen: cursor.f64_le()?,
        dimtsz: cursor.f64_le()?,
        dimaltf: cursor.f64_le()?,
        dimlfac: cursor.f64_le()?,
        dimtvp: cursor.f64_le()?,
        dimtol: cursor.u8()?,
        dimlim: cursor.u8()?,
        dimtih: cursor.u8()?,
        dimtoh: cursor.u8()?,
        dimse1: cursor.u8()?,
        dimse2: cursor.u8()?,
        dimtad: cursor.u8()?,
        dimzin: cursor.u8()?,
        dimalt: cursor.u8()?,
        dimaltd: cursor.u8()?,
        dimtofl: cursor.u8()?,
        dimsah: cursor.u8()?,
        dimtix: cursor.u8()?,
        dimsoxd: cursor.u8()?,
        dimpost: read_fixed_cstr(cursor, 16)?,
        dimapost: read_fixed_cstr(cursor, 16)?,
        dimblk: read_fixed_cstr(cursor, 16)?,
        dimblk1: read_fixed_cstr(cursor, 16)?,
        dimblk2: read_fixed_cstr(cursor, 66)?,
        dimclrd: cursor.u16_le()?,
        dimclre: cursor.u16_le()?,
        dimclrt: cursor.u16_le()?,
        dimupt: cursor.u8()?,
        dimtfac: cursor.f64_le()?,
        dimgap: cursor.f64_le()?,
    })
}
