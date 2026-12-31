// SPDX-License-Identifier: Apache-2.0
//! Pre-R13 entity decoding for `ENTITIES`, `BLOCKS`, and `EXTRAS` sections.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{index_from_u32, View, WorkBudget};

use crate::legacy::eed::{parse_eed, LegacyEed};
use crate::legacy::header::{read_point2, read_point3, LegacyFileHeader};
use crate::legacy::sentinels::{legacy_crc16, LegacySentinel};
use crate::legacy::LegacyVersion;

/// Maximum entity records scanned per section.
// resource-cap: MAX_LEGACY_ENTITIES = 1
const MAX_LEGACY_ENTITIES: usize = 1_000_000;

/// Maximum byte length of a single pre-R13 length-prefixed string field.
// resource-cap: MAX_LEGACY_STRING_BYTES = 2
const MAX_LEGACY_STRING_BYTES: usize = 64 * 1024;

/// Common entity flag bits (`flag_r11`).
pub(crate) const FLAG_HAS_COLOR: u8 = 0x01;
pub(crate) const FLAG_HAS_LTYPE: u8 = 0x02;
pub(crate) const FLAG_HAS_ELEVATION: u8 = 0x04;
pub(crate) const FLAG_HAS_THICKNESS: u8 = 0x08;
pub(crate) const FLAG_HAS_HANDLING: u8 = 0x20;
pub(crate) const FLAG_HAS_EXTRA: u8 = 0x40;
pub(crate) const FLAG_HAS_ATTRIBS: u8 = 0x80;

/// Extra entity byte bits (`extra_r11`).
pub(crate) const EXTRA_HAS_EED: u8 = 0x02;
pub(crate) const EXTRA_HAS_VIEWPORT: u8 = 0x04;

/// Which of the three pre-R13 entity regions holds a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacyEntitySection {
    Entities,
    Blocks,
    Extras,
}

impl LegacyEntitySection {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Entities => "ENTITIES",
            Self::Blocks => "BLOCKS",
            Self::Extras => "EXTRAS",
        }
    }

    pub(crate) const fn sentinels(self) -> (LegacySentinel, LegacySentinel) {
        match self {
            Self::Entities => (LegacySentinel::EntitiesBegin, LegacySentinel::EntitiesEnd),
            Self::Blocks => (
                LegacySentinel::BlockEntitiesBegin,
                LegacySentinel::BlockEntitiesEnd,
            ),
            Self::Extras => (
                LegacySentinel::ExtraEntitiesBegin,
                LegacySentinel::ExtraEntitiesEnd,
            ),
        }
    }
}

/// Common fields carried by every pre-R13 entity record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LegacyEntityCommon {
    pub(crate) section: LegacyEntitySection,
    pub(crate) offset: u32,
    pub(crate) size: u32,
    pub(crate) raw_type: u16,
    pub(crate) erased: bool,
    pub(crate) flag: u8,
    pub(crate) opts: u16,
    pub(crate) extra: u8,
    pub(crate) layer_index: i16,
    pub(crate) color_index: Option<u8>,
    pub(crate) ltype_index: Option<i16>,
    pub(crate) elevation: Option<f64>,
    pub(crate) thickness: Option<f64>,
    pub(crate) handle: Option<u64>,
    pub(crate) viewport_index: Option<i16>,
    pub(crate) in_paper_space: bool,
    pub(crate) eed: Option<LegacyEed>,
    pub(crate) crc_ok: Option<bool>,
    pub(crate) trailing_bytes: usize,
}

/// Subtype discriminant of a legacy `DIMENSION` entity (`flag & 0x0F`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacyDimensionKind {
    Linear,
    Aligned,
    Ang2Ln,
    Diameter,
    Radius,
    Ang3Pt,
    Ordinate,
    Unknown(u8),
}

impl LegacyDimensionKind {
    pub(crate) const fn from_flag(flag: u8) -> Self {
        match flag & 0x0F {
            0 => Self::Linear,
            1 => Self::Aligned,
            2 => Self::Ang2Ln,
            3 => Self::Diameter,
            4 => Self::Radius,
            5 => Self::Ang3Pt,
            6 => Self::Ordinate,
            other => Self::Unknown(other),
        }
    }
}

/// Subtype of a legacy `POLYLINE` entity inferred from its flag byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacyPolylineKind {
    Polyline2d,
    Polyline3d,
    PolygonMesh,
    PolyFaceMesh,
}

/// Subtype of a legacy `VERTEX` entity inferred from its flag byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacyVertexKind {
    Vertex2d,
    Vertex3d,
    MeshVertex,
    PolyFaceVertex,
    PolyFaceFace,
}

/// Decoded body of one pre-R13 entity record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LegacyEntityKind {
    Line {
        start: [f64; 3],
        end: [f64; 3],
        extrusion: [f64; 3],
    },
    Point {
        position: [f64; 3],
        extrusion: [f64; 3],
        x_angle: f64,
    },
    Circle {
        center: [f64; 3],
        radius: f64,
        extrusion: [f64; 3],
    },
    Shape {
        ins_pt: [f64; 3],
        scale: f64,
        style_id: u16,
        rotation: f64,
        style_index: Option<i8>,
        width_factor: f64,
        oblique_angle: f64,
        extrusion: [f64; 3],
    },
    Repeat,
    EndRep {
        cols: u16,
        rows: u16,
        col_spacing: f64,
        row_spacing: f64,
    },
    Text {
        ins_pt: [f64; 3],
        height: f64,
        text: String,
        rotation: f64,
        width_factor: f64,
        oblique_angle: f64,
        style_index: Option<i8>,
        generation: u8,
        horiz_align: u8,
        vert_align: u8,
        alignment_pt: Option<[f64; 2]>,
        extrusion: [f64; 3],
    },
    Arc {
        center: [f64; 3],
        radius: f64,
        start_angle: f64,
        end_angle: f64,
        extrusion: [f64; 3],
    },
    Trace {
        corners: [[f64; 2]; 4],
        elevation: Option<f64>,
        extrusion: [f64; 3],
    },
    Load {
        name: String,
    },
    Solid {
        corners: [[f64; 2]; 4],
        elevation: Option<f64>,
        extrusion: [f64; 3],
    },
    Block {
        base_pt: [f64; 3],
        name: Option<String>,
        xref_path: Option<String>,
    },
    EndBlk,
    Insert {
        block_index: Option<i16>,
        block_name: Option<String>,
        ins_pt: [f64; 3],
        scale: [f64; 3],
        rotation: f64,
        num_cols: u16,
        num_rows: u16,
        col_spacing: f64,
        row_spacing: f64,
        has_attribs: bool,
        extrusion: [f64; 3],
    },
    AttDef {
        ins_pt: [f64; 3],
        height: f64,
        default_value: String,
        prompt: String,
        tag: String,
        att_flags: u8,
        rotation: f64,
        width_factor: f64,
        oblique_angle: f64,
        style_index: Option<i8>,
        generation: u8,
        horiz_align: u8,
        vert_align: u8,
        alignment_pt: Option<[f64; 2]>,
        extrusion: [f64; 3],
    },
    Attrib {
        ins_pt: [f64; 3],
        height: f64,
        value: String,
        tag: String,
        att_flags: u8,
        rotation: f64,
        width_factor: f64,
        oblique_angle: f64,
        style_index: Option<i8>,
        generation: u8,
        horiz_align: u8,
        vert_align: u8,
        alignment_pt: Option<[f64; 2]>,
        extrusion: [f64; 3],
    },
    SeqEnd {
        begin_address: u32,
    },
    Jump {
        target: u32,
    },
    Polyline {
        kind: LegacyPolylineKind,
        flags: u8,
        start_width: f64,
        end_width: f64,
        extrusion: [f64; 3],
        num_m_verts: u16,
        num_n_verts: u16,
        m_density: u16,
        n_density: u16,
        curve_type: u16,
        has_vertex: bool,
        in_extra: bool,
    },
    Vertex {
        kind: LegacyVertexKind,
        point: Option<[f64; 3]>,
        start_width: f64,
        end_width: f64,
        bulge: f64,
        flags: u8,
        tangent_dir: f64,
        face_indices: [i16; 4],
    },
    Line3d {
        start: [f64; 3],
        end: [f64; 3],
        extrusion: [f64; 3],
    },
    Face3d {
        corners: [[f64; 3]; 4],
        invis_flags: u16,
    },
    Dimension {
        kind: LegacyDimensionKind,
        block_index: i16,
        def_pt: [f64; 3],
        text_midpt: [f64; 2],
        clone_ins_pt: Option<[f64; 2]>,
        dim_flag: u8,
        user_text: Option<String>,
        pt13: Option<[f64; 3]>,
        pt14: Option<[f64; 3]>,
        pt15: Option<[f64; 3]>,
        pt16: Option<[f64; 2]>,
        dim_rotation: f64,
        oblique_angle: f64,
        text_rotation: f64,
        leader_len: f64,
        extrusion: [f64; 3],
        dimstyle_index: Option<i16>,
    },
    Viewport {
        center: [f64; 3],
        width: f64,
        height: f64,
        id: u16,
    },
    Unknown {
        entity_type: u16,
        raw_len: usize,
    },
}

/// Complete decoded pre-R13 entity record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LegacyEntity {
    pub(crate) common: LegacyEntityCommon,
    pub(crate) kind: LegacyEntityKind,
}

const DEFAULT_EXTRUSION: [f64; 3] = [0.0, 0.0, 1.0];

fn read_tv(cursor: &mut View<'_>) -> Option<String> {
    let len = usize::from(cursor.u16_le()?);
    if len > MAX_LEGACY_STRING_BYTES {
        return None;
    }
    let raw = cursor.take(len)?;
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    Some(raw.get(..end)?.iter().map(|&b| char::from(b)).collect())
}

fn read_i8(cursor: &mut View<'_>) -> Option<i8> {
    cursor.u8().map(u8::cast_signed)
}

fn read_variable_handle(cursor: &mut View<'_>) -> Option<u64> {
    let len = usize::from(cursor.u8()?);
    if len > 8 {
        return None;
    }
    let raw = cursor.take(len)?;
    let mut val = 0_u64;
    for &b in raw {
        val = (val << 8) | u64::from(b);
    }
    Some(val)
}

fn read_point_2_or_3(cursor: &mut View<'_>, is_3d: bool, default_z: f64) -> Option<[f64; 3]> {
    if is_3d {
        read_point3(cursor)
    } else {
        let [x, y] = read_point2(cursor)?;
        Some([x, y, default_z])
    }
}

/// Byte span and optional record-count hint for one legacy entity section.
#[derive(Clone, Copy)]
pub(crate) struct LegacySectionSpan {
    pub(crate) section: LegacyEntitySection,
    pub(crate) start: u32,
    pub(crate) size: u32,
    pub(crate) num_entities_hint: Option<u16>,
}

/// Decodes all entities in one legacy section (`ENTITIES`, `BLOCKS`, or `EXTRAS`).
pub(crate) fn parse_entity_section(
    root: View<'_>,
    header: &LegacyFileHeader,
    span: LegacySectionSpan,
    work: &WorkBudget,
    warnings: &mut Vec<String>,
) -> Vec<LegacyEntity> {
    let LegacySectionSpan {
        section,
        start: start_u32,
        size: size_u32,
        num_entities_hint,
    } = span;
    if size_u32 == 0 {
        return Vec::new();
    }
    let window = root.window();
    let start = index_from_u32(start_u32);
    let size = index_from_u32(size_u32);
    let Some(end) = start.checked_add(size) else {
        warnings.push(format!(
            "legacy {} section range overflows",
            section.label()
        ));
        return Vec::new();
    };
    if start > window.len() || end > window.len() {
        warnings.push(format!(
            "legacy {} section (0x{start:x}..0x{end:x}) exceeds {}-byte file",
            section.label(),
            window.len()
        ));
        return Vec::new();
    }

    let has_r11 = header.version.has_r11_framing();
    if has_r11 {
        let (begin_sent, end_sent) = section.sentinels();
        let begin_bytes = begin_sent.bytes();
        let end_bytes = end_sent.bytes();
        match start.checked_sub(16) {
            Some(begin_off) if window.get(begin_off..start) == Some(begin_bytes.as_slice()) => {}
            Some(begin_off) => {
                warnings.push(format!(
                    "legacy {} missing begin sentinel at 0x{begin_off:x}",
                    section.label()
                ));
            }
            None => {
                warnings.push(format!(
                    "legacy {} missing begin sentinel before 0x{start:x}",
                    section.label()
                ));
            }
        }
        if let Some(end_sent_end) = end.checked_add(16) {
            if window.get(end..end_sent_end) != Some(end_bytes.as_slice()) {
                warnings.push(format!(
                    "legacy {} missing end sentinel at 0x{end:x}",
                    section.label()
                ));
            }
        }
    }

    let bounds = EntitySectionBounds {
        version: header.version,
        section,
        start,
        end,
        has_r11,
        num_entities_hint,
    };
    if header.version.uses_2byte_entity_type() {
        parse_early_entities(window, bounds, work, warnings)
    } else {
        parse_framed_entities(window, bounds, work, warnings)
    }
}

#[derive(Clone, Copy)]
struct EntitySectionBounds {
    version: LegacyVersion,
    section: LegacyEntitySection,
    start: usize,
    end: usize,
    has_r11: bool,
    num_entities_hint: Option<u16>,
}

fn parse_early_entities(
    window: &[u8],
    bounds: EntitySectionBounds,
    work: &WorkBudget,
    warnings: &mut Vec<String>,
) -> Vec<LegacyEntity> {
    let EntitySectionBounds {
        version,
        section,
        start,
        end,
        num_entities_hint,
        ..
    } = bounds;
    let mut entities = Vec::new();
    let Some(slice) = window.get(start..end) else {
        return entities;
    };
    let mut cursor = View::over_retained(slice);
    let max_count = num_entities_hint
        .map_or(MAX_LEGACY_ENTITIES, usize::from)
        .min(MAX_LEGACY_ENTITIES);

    while cursor.remaining() >= 4 && entities.len() < max_count {
        if !work.charge() {
            warnings.push(format!(
                "legacy {} scan reached work bound",
                section.label()
            ));
            break;
        }
        let rec_rel = cursor.position();
        let Some(rec_abs) = start.checked_add(rec_rel) else {
            break;
        };
        let Some(raw_type_signed) = cursor.i16_le() else {
            break;
        };
        let erased = raw_type_signed < 0;
        let abs_type = raw_type_signed.unsigned_abs();
        let Some(layer_index) = cursor.i16_le() else {
            warnings.push(format!(
                "legacy {} entity at 0x{rec_abs:x} truncated in layer field",
                section.label()
            ));
            break;
        };

        let Some(kind) = parse_early_body(&mut cursor, abs_type, version) else {
            warnings.push(format!(
                "legacy {} early entity type {abs_type} at 0x{rec_abs:x} truncated or unknown",
                section.label()
            ));
            break;
        };
        let Some(rec_len) = cursor.position().checked_sub(rec_rel) else {
            break;
        };
        let (Ok(offset_u32), Ok(size_u32)) = (u32::try_from(rec_abs), u32::try_from(rec_len))
        else {
            warnings.push(format!(
                "legacy {} early entity offset/size exceeds u32 at 0x{rec_abs:x}",
                section.label()
            ));
            break;
        };
        entities.push(LegacyEntity {
            common: LegacyEntityCommon {
                section,
                offset: offset_u32,
                size: size_u32,
                raw_type: raw_type_signed.cast_unsigned(),
                erased,
                flag: 0,
                opts: 0,
                extra: 0,
                layer_index,
                color_index: None,
                ltype_index: None,
                elevation: None,
                thickness: None,
                handle: None,
                viewport_index: None,
                in_paper_space: false,
                eed: None,
                crc_ok: None,
                trailing_bytes: 0,
            },
            kind,
        });
    }
    entities
}

fn parse_early_body(
    cursor: &mut View<'_>,
    entity_type: u16,
    version: LegacyVersion,
) -> Option<LegacyEntityKind> {
    match entity_type {
        1 => {
            let [x1, y1] = read_point2(cursor)?;
            let [x2, y2] = read_point2(cursor)?;
            Some(LegacyEntityKind::Line {
                start: [x1, y1, 0.0],
                end: [x2, y2, 0.0],
                extrusion: DEFAULT_EXTRUSION,
            })
        }
        2 => {
            let [x, y] = read_point2(cursor)?;
            Some(LegacyEntityKind::Point {
                position: [x, y, 0.0],
                extrusion: DEFAULT_EXTRUSION,
                x_angle: 0.0,
            })
        }
        3 => {
            let [cx, cy] = read_point2(cursor)?;
            let radius = cursor.f64_le()?;
            Some(LegacyEntityKind::Circle {
                center: [cx, cy, 0.0],
                radius,
                extrusion: DEFAULT_EXTRUSION,
            })
        }
        4 => {
            let [x, y] = read_point2(cursor)?;
            let scale = cursor.f64_le()?;
            let rotation = cursor.f64_le()?;
            let style_id = cursor.u16_le()?;
            Some(LegacyEntityKind::Shape {
                ins_pt: [x, y, 0.0],
                scale,
                style_id,
                rotation,
                style_index: None,
                width_factor: 1.0,
                oblique_angle: 0.0,
                extrusion: DEFAULT_EXTRUSION,
            })
        }
        5 => Some(LegacyEntityKind::Repeat),
        6 => Some(LegacyEntityKind::EndRep {
            cols: cursor.u16_le()?,
            rows: cursor.u16_le()?,
            col_spacing: cursor.f64_le()?,
            row_spacing: cursor.f64_le()?,
        }),
        7 => {
            let [x, y] = read_point2(cursor)?;
            let height = cursor.f64_le()?;
            let oblique_angle = if version <= LegacyVersion::Ac140 {
                cursor.f64_le()?
            } else {
                0.0
            };
            let text = read_tv(cursor)?;
            Some(LegacyEntityKind::Text {
                ins_pt: [x, y, 0.0],
                height,
                text,
                rotation: 0.0,
                width_factor: 1.0,
                oblique_angle,
                style_index: None,
                generation: 0,
                horiz_align: 0,
                vert_align: 0,
                alignment_pt: None,
                extrusion: DEFAULT_EXTRUSION,
            })
        }
        8 => {
            let [cx, cy] = read_point2(cursor)?;
            let radius = cursor.f64_le()?;
            let start_angle = cursor.f64_le()?;
            let end_angle = cursor.f64_le()?;
            Some(LegacyEntityKind::Arc {
                center: [cx, cy, 0.0],
                radius,
                start_angle,
                end_angle,
                extrusion: DEFAULT_EXTRUSION,
            })
        }
        9 => Some(LegacyEntityKind::Trace {
            corners: [
                read_point2(cursor)?,
                read_point2(cursor)?,
                read_point2(cursor)?,
                read_point2(cursor)?,
            ],
            elevation: None,
            extrusion: DEFAULT_EXTRUSION,
        }),
        10 => Some(LegacyEntityKind::Load {
            name: read_tv(cursor)?,
        }),
        11 => Some(LegacyEntityKind::Solid {
            corners: [
                read_point2(cursor)?,
                read_point2(cursor)?,
                read_point2(cursor)?,
                read_point2(cursor)?,
            ],
            elevation: None,
            extrusion: DEFAULT_EXTRUSION,
        }),
        12 => {
            let name = read_tv(cursor)?;
            let [x, y] = read_point2(cursor)?;
            Some(LegacyEntityKind::Block {
                base_pt: [x, y, 0.0],
                name: Some(name),
                xref_path: None,
            })
        }
        13 => Some(LegacyEntityKind::EndBlk),
        14 => {
            let block_name = read_tv(cursor)?;
            let [x, y] = read_point2(cursor)?;
            let sx = cursor.f64_le()?;
            let sy = cursor.f64_le()?;
            let rotation = cursor.f64_le()?;
            Some(LegacyEntityKind::Insert {
                block_index: None,
                block_name: Some(block_name),
                ins_pt: [x, y, 0.0],
                scale: [sx, sy, 1.0],
                rotation,
                num_cols: 1,
                num_rows: 1,
                col_spacing: 0.0,
                row_spacing: 0.0,
                has_attribs: false,
                extrusion: DEFAULT_EXTRUSION,
            })
        }
        17 => Some(LegacyEntityKind::SeqEnd { begin_address: 0 }),
        _ => None,
    }
}

fn parse_framed_entities(
    window: &[u8],
    bounds: EntitySectionBounds,
    work: &WorkBudget,
    warnings: &mut Vec<String>,
) -> Vec<LegacyEntity> {
    let EntitySectionBounds {
        version,
        section,
        start,
        end,
        has_r11,
        ..
    } = bounds;
    let mut entities = Vec::new();
    let mut pos = start;

    while pos < end && entities.len() < MAX_LEGACY_ENTITIES {
        if !work.charge() {
            warnings.push(format!(
                "legacy {} scan reached work bound",
                section.label()
            ));
            break;
        }
        let Some(head_end) = pos.checked_add(4) else {
            break;
        };
        let Some(head) = window.get(pos..head_end) else {
            warnings.push(format!(
                "legacy {} truncated record header at 0x{pos:x}",
                section.label()
            ));
            break;
        };
        let raw_type = head[0];
        let erased = (raw_type & 0x80) != 0;
        let entity_type = raw_type & 0x7F;
        let flag = head[1];
        let rec_size = usize::from(View::u16_le_at(head, 2).unwrap_or(0));

        if rec_size < 4 {
            warnings.push(format!(
                "legacy {} invalid record size {rec_size} at 0x{pos:x}",
                section.label()
            ));
            break;
        }
        let Some(rec_end) = pos.checked_add(rec_size) else {
            warnings.push(format!(
                "legacy {} record end overflow at 0x{pos:x}",
                section.label()
            ));
            break;
        };
        if rec_end > end {
            warnings.push(format!(
                "legacy {} record at 0x{pos:x} (size {rec_size}) extends past section end 0x{end:x}",
                section.label()
            ));
            break;
        }
        let Some(rec_bytes) = window.get(pos..rec_end) else {
            break;
        };
        let (Ok(offset_u32), Ok(size_u32)) = (u32::try_from(pos), u32::try_from(rec_size)) else {
            warnings.push(format!(
                "legacy {} record offset/size exceeds u32 at 0x{pos:x}",
                section.label()
            ));
            break;
        };

        if entity_type == 18 {
            let target = View::u32_le_at(rec_bytes, 4).unwrap_or(0);
            entities.push(LegacyEntity {
                common: LegacyEntityCommon {
                    section,
                    offset: offset_u32,
                    size: size_u32,
                    raw_type: u16::from(raw_type),
                    erased,
                    flag,
                    opts: 0,
                    extra: 0,
                    layer_index: 0,
                    color_index: None,
                    ltype_index: None,
                    elevation: None,
                    thickness: None,
                    handle: None,
                    viewport_index: None,
                    in_paper_space: false,
                    eed: None,
                    crc_ok: None,
                    trailing_bytes: 0,
                },
                kind: LegacyEntityKind::Jump { target },
            });
            pos = rec_end;
            continue;
        }

        let payload_end = if has_r11 && rec_size >= 6 {
            rec_size.checked_sub(2).unwrap_or(rec_size)
        } else {
            rec_size
        };
        let crc_ok = if has_r11 && rec_size >= 6 {
            let stored = View::u16_le_at(rec_bytes, payload_end).unwrap_or(0);
            let ok = legacy_crc16(&rec_bytes[..payload_end]) == stored;
            if !ok {
                warnings.push(format!(
                    "legacy {} entity type {entity_type} at 0x{pos:x} CRC-16 mismatch",
                    section.label()
                ));
            }
            Some(ok)
        } else {
            None
        };

        let mut cursor = View::over_retained(&rec_bytes[..payload_end]);
        if cursor.skip(4).is_none() {
            warnings.push(format!(
                "legacy {} truncated record header at 0x{pos:x}",
                section.label()
            ));
            break;
        }
        let parsed = parse_framed_common_and_body(
            &mut cursor,
            version,
            entity_type,
            flag,
            has_r11,
            payload_end,
        );

        let (common_fields, kind) = match parsed {
            Ok(pair) => pair,
            Err(reason) => {
                warnings.push(format!(
                    "legacy {} entity type {entity_type} at 0x{pos:x} failed: {reason}",
                    section.label()
                ));
                (
                    CommonFields::default(),
                    LegacyEntityKind::Unknown {
                        entity_type: u16::from(entity_type),
                        raw_len: rec_size,
                    },
                )
            }
        };

        let trailing_bytes = cursor.remaining();
        if trailing_bytes > 0 && !matches!(kind, LegacyEntityKind::Unknown { .. }) {
            warnings.push(format!(
                "legacy {} entity type {entity_type} at 0x{pos:x} left {trailing_bytes} unread byte(s)",
                section.label()
            ));
        }

        entities.push(LegacyEntity {
            common: LegacyEntityCommon {
                section,
                offset: offset_u32,
                size: size_u32,
                raw_type: u16::from(raw_type),
                erased,
                flag,
                opts: common_fields.opts,
                extra: common_fields.extra,
                layer_index: common_fields.layer_index,
                color_index: common_fields.color_index,
                ltype_index: common_fields.ltype_index,
                elevation: common_fields.elevation,
                thickness: common_fields.thickness,
                handle: common_fields.handle,
                viewport_index: common_fields.viewport_index,
                in_paper_space: (common_fields.extra & EXTRA_HAS_VIEWPORT) != 0,
                eed: common_fields.eed,
                crc_ok,
                trailing_bytes,
            },
            kind,
        });

        pos = rec_end;
    }

    entities
}

#[derive(Default)]
struct CommonFields {
    layer_index: i16,
    opts: u16,
    extra: u8,
    color_index: Option<u8>,
    ltype_index: Option<i16>,
    elevation: Option<f64>,
    thickness: Option<f64>,
    handle: Option<u64>,
    viewport_index: Option<i16>,
    eed: Option<LegacyEed>,
}

fn parse_framed_common_and_body(
    cursor: &mut View<'_>,
    version: LegacyVersion,
    entity_type: u8,
    flag: u8,
    has_r11: bool,
    payload_end: usize,
) -> Result<(CommonFields, LegacyEntityKind), &'static str> {
    let layer_index = cursor.i16_le().ok_or("truncated layer index")?;
    let opts = cursor.u16_le().ok_or("truncated opts")?;
    let extra = if (flag & FLAG_HAS_EXTRA) != 0 {
        cursor.u8().ok_or("truncated extra flag")?
    } else {
        0
    };
    let eed = if (extra & EXTRA_HAS_EED) != 0 {
        let eed_len = usize::from(cursor.u16_le().ok_or("truncated EED length")?);
        let eed_bytes = cursor.take(eed_len).ok_or("truncated EED payload")?;
        Some(parse_eed(eed_bytes))
    } else {
        None
    };
    let color_index = if (flag & FLAG_HAS_COLOR) != 0 {
        Some(cursor.u8().ok_or("truncated color index")?)
    } else {
        None
    };
    let ltype_index = if (flag & FLAG_HAS_LTYPE) != 0 {
        if has_r11 {
            Some(cursor.i16_le().ok_or("truncated linetype index")?)
        } else {
            Some(i16::from(
                read_i8(cursor).ok_or("truncated linetype index")?,
            ))
        }
    } else {
        None
    };
    let suppress_common_elev = version.is_r10_or_later() && matches!(entity_type, 1 | 2 | 21 | 22);
    let elevation = if (flag & FLAG_HAS_ELEVATION) != 0 && !suppress_common_elev {
        Some(cursor.f64_le().ok_or("truncated elevation")?)
    } else {
        None
    };
    let thickness = if (flag & FLAG_HAS_THICKNESS) != 0 {
        Some(cursor.f64_le().ok_or("truncated thickness")?)
    } else {
        None
    };
    let handle = if (flag & FLAG_HAS_HANDLING) != 0 {
        Some(read_variable_handle(cursor).ok_or("invalid handle length")?)
    } else {
        None
    };
    let viewport_index = if (extra & EXTRA_HAS_VIEWPORT) != 0 {
        Some(cursor.i16_le().ok_or("truncated viewport index")?)
    } else {
        None
    };

    let common = CommonFields {
        layer_index,
        opts,
        extra,
        color_index,
        ltype_index,
        elevation,
        thickness,
        handle,
        viewport_index,
        eed,
    };
    let elev_z = elevation.unwrap_or(0.0);
    let is_r10 = version.is_r10_or_later();

    let kind = match entity_type {
        1 => {
            let is_3d = is_r10 && (flag & FLAG_HAS_ELEVATION) == 0;
            let start = read_point_2_or_3(cursor, is_3d, 0.0).ok_or("truncated LINE start")?;
            let end = read_point_2_or_3(cursor, is_3d, 0.0).ok_or("truncated LINE end")?;
            let extrusion = if (opts & 0x01) != 0 {
                read_point3(cursor).ok_or("truncated LINE extrusion")?
            } else {
                DEFAULT_EXTRUSION
            };
            LegacyEntityKind::Line {
                start,
                end,
                extrusion,
            }
        }
        2 => {
            let is_3d = is_r10 && (flag & FLAG_HAS_ELEVATION) == 0;
            let position = read_point_2_or_3(cursor, is_3d, 0.0).ok_or("truncated POINT")?;
            let extrusion = if (opts & 0x01) != 0 {
                read_point3(cursor).ok_or("truncated POINT extrusion")?
            } else {
                DEFAULT_EXTRUSION
            };
            let x_angle = if (opts & 0x02) != 0 {
                cursor.f64_le().ok_or("truncated POINT angle")?
            } else {
                0.0
            };
            LegacyEntityKind::Point {
                position,
                extrusion,
                x_angle,
            }
        }
        3 => {
            let [cx, cy] = read_point2(cursor).ok_or("truncated CIRCLE center")?;
            let radius = cursor.f64_le().ok_or("truncated CIRCLE radius")?;
            let extrusion = if (opts & 0x01) != 0 {
                read_point3(cursor).ok_or("truncated CIRCLE extrusion")?
            } else {
                DEFAULT_EXTRUSION
            };
            let cz = if (opts & 0x02) != 0 {
                cursor.f64_le().ok_or("truncated CIRCLE z")?
            } else {
                elev_z
            };
            LegacyEntityKind::Circle {
                center: [cx, cy, cz],
                radius,
                extrusion,
            }
        }
        4 => {
            let [x, y] = read_point2(cursor).ok_or("truncated SHAPE point")?;
            let scale = cursor.f64_le().ok_or("truncated SHAPE scale")?;
            let style_id = u16::from(cursor.u8().ok_or("truncated SHAPE id")?);
            let rotation = if (opts & 0x01) != 0 {
                cursor.f64_le().ok_or("truncated SHAPE rotation")?
            } else {
                0.0
            };
            let style_index = if (opts & 0x02) != 0 {
                Some(read_i8(cursor).ok_or("truncated SHAPE style")?)
            } else {
                None
            };
            let width_factor = if (opts & 0x04) != 0 {
                cursor.f64_le().ok_or("truncated SHAPE width_factor")?
            } else {
                1.0
            };
            let oblique_angle = if (opts & 0x08) != 0 {
                cursor.f64_le().ok_or("truncated SHAPE oblique_angle")?
            } else {
                0.0
            };
            LegacyEntityKind::Shape {
                ins_pt: [x, y, elev_z],
                scale,
                style_id,
                rotation,
                style_index,
                width_factor,
                oblique_angle,
                extrusion: DEFAULT_EXTRUSION,
            }
        }
        5 => LegacyEntityKind::Repeat,
        6 => LegacyEntityKind::EndRep {
            cols: cursor.u16_le().ok_or("truncated ENDREP cols")?,
            rows: cursor.u16_le().ok_or("truncated ENDREP rows")?,
            col_spacing: cursor.f64_le().ok_or("truncated ENDREP col_spacing")?,
            row_spacing: cursor.f64_le().ok_or("truncated ENDREP row_spacing")?,
        },
        7 => {
            let [x, y] = read_point2(cursor).ok_or("truncated TEXT point")?;
            let height = cursor.f64_le().ok_or("truncated TEXT height")?;
            let text = read_tv(cursor).ok_or("truncated TEXT value")?;
            let rotation = if (opts & 0x01) != 0 {
                cursor.f64_le().ok_or("truncated TEXT rotation")?
            } else {
                0.0
            };
            let width_factor = if (opts & 0x02) != 0 {
                cursor.f64_le().ok_or("truncated TEXT width_factor")?
            } else {
                1.0
            };
            let oblique_angle = if (opts & 0x04) != 0 {
                cursor.f64_le().ok_or("truncated TEXT oblique_angle")?
            } else {
                0.0
            };
            let style_index = if (opts & 0x08) != 0 {
                Some(read_i8(cursor).ok_or("truncated TEXT style")?)
            } else {
                None
            };
            let generation = if (opts & 0x10) != 0 {
                cursor.u8().ok_or("truncated TEXT generation")?
            } else {
                0
            };
            let horiz_align = if (opts & 0x20) != 0 {
                cursor.u8().ok_or("truncated TEXT halign")?
            } else {
                0
            };
            let alignment_pt = if (opts & 0x40) != 0 {
                Some(read_point2(cursor).ok_or("truncated TEXT align point")?)
            } else {
                None
            };
            let extrusion = if (opts & 0x80) != 0 {
                read_point3(cursor).ok_or("truncated TEXT extrusion")?
            } else {
                DEFAULT_EXTRUSION
            };
            let vert_align = if (opts & 0x100) != 0 {
                cursor.u8().ok_or("truncated TEXT valign")?
            } else {
                0
            };
            LegacyEntityKind::Text {
                ins_pt: [x, y, elev_z],
                height,
                text,
                rotation,
                width_factor,
                oblique_angle,
                style_index,
                generation,
                horiz_align,
                vert_align,
                alignment_pt,
                extrusion,
            }
        }
        8 => {
            let [cx, cy] = read_point2(cursor).ok_or("truncated ARC center")?;
            let radius = cursor.f64_le().ok_or("truncated ARC radius")?;
            let start_angle = cursor.f64_le().ok_or("truncated ARC start_angle")?;
            let end_angle = cursor.f64_le().ok_or("truncated ARC end_angle")?;
            let extrusion = if (opts & 0x01) != 0 {
                read_point3(cursor).ok_or("truncated ARC extrusion")?
            } else {
                DEFAULT_EXTRUSION
            };
            let cz = if (opts & 0x02) != 0 {
                cursor.f64_le().ok_or("truncated ARC z")?
            } else {
                elev_z
            };
            LegacyEntityKind::Arc {
                center: [cx, cy, cz],
                radius,
                start_angle,
                end_angle,
                extrusion,
            }
        }
        9 => {
            let corners = [
                read_point2(cursor).ok_or("truncated TRACE corner 0")?,
                read_point2(cursor).ok_or("truncated TRACE corner 1")?,
                read_point2(cursor).ok_or("truncated TRACE corner 2")?,
                read_point2(cursor).ok_or("truncated TRACE corner 3")?,
            ];
            let extrusion = if (opts & 0x01) != 0 {
                read_point3(cursor).ok_or("truncated TRACE extrusion")?
            } else {
                DEFAULT_EXTRUSION
            };
            let own_elev = if (opts & 0x02) != 0 {
                Some(cursor.f64_le().ok_or("truncated TRACE z")?)
            } else {
                elevation
            };
            LegacyEntityKind::Trace {
                corners,
                elevation: own_elev,
                extrusion,
            }
        }
        10 => LegacyEntityKind::Load {
            name: read_tv(cursor).ok_or("truncated LOAD name")?,
        },
        11 => {
            let corners = [
                read_point2(cursor).ok_or("truncated SOLID corner 0")?,
                read_point2(cursor).ok_or("truncated SOLID corner 1")?,
                read_point2(cursor).ok_or("truncated SOLID corner 2")?,
                read_point2(cursor).ok_or("truncated SOLID corner 3")?,
            ];
            let extrusion = if (opts & 0x01) != 0 {
                read_point3(cursor).ok_or("truncated SOLID extrusion")?
            } else {
                DEFAULT_EXTRUSION
            };
            let own_elev = if (opts & 0x02) != 0 {
                Some(cursor.f64_le().ok_or("truncated SOLID z")?)
            } else {
                elevation
            };
            LegacyEntityKind::Solid {
                corners,
                elevation: own_elev,
                extrusion,
            }
        }
        12 => {
            let [bx, by] = read_point2(cursor).ok_or("truncated BLOCK base_pt")?;
            let xref_path = if (opts & 0x02) != 0 {
                Some(read_tv(cursor).ok_or("truncated BLOCK xref_path")?)
            } else {
                None
            };
            let name = if (opts & 0x04) != 0 {
                Some(read_tv(cursor).ok_or("truncated BLOCK name")?)
            } else {
                None
            };
            LegacyEntityKind::Block {
                base_pt: [bx, by, elev_z],
                name,
                xref_path,
            }
        }
        13 => LegacyEntityKind::EndBlk,
        14 => {
            let block_index = cursor.i16_le().ok_or("truncated INSERT block index")?;
            let [x, y] = read_point2(cursor).ok_or("truncated INSERT point")?;
            let sx = if (opts & 0x01) != 0 {
                cursor.f64_le().ok_or("truncated INSERT scale.x")?
            } else {
                1.0
            };
            let sy = if (opts & 0x02) != 0 {
                cursor.f64_le().ok_or("truncated INSERT scale.y")?
            } else {
                1.0
            };
            let rotation = if (opts & 0x04) != 0 {
                cursor.f64_le().ok_or("truncated INSERT rotation")?
            } else {
                0.0
            };
            let sz = if (opts & 0x08) != 0 {
                cursor.f64_le().ok_or("truncated INSERT scale.z")?
            } else {
                1.0
            };
            let num_cols = if (opts & 0x10) != 0 {
                cursor.u16_le().ok_or("truncated INSERT num_cols")?
            } else {
                1
            };
            let num_rows = if (opts & 0x20) != 0 {
                cursor.u16_le().ok_or("truncated INSERT num_rows")?
            } else {
                1
            };
            let col_spacing = if (opts & 0x40) != 0 {
                cursor.f64_le().ok_or("truncated INSERT col_spacing")?
            } else {
                0.0
            };
            let row_spacing = if (opts & 0x80) != 0 {
                cursor.f64_le().ok_or("truncated INSERT row_spacing")?
            } else {
                0.0
            };
            let extrusion = if (opts & 0x100) != 0 {
                read_point3(cursor).ok_or("truncated INSERT extrusion")?
            } else {
                DEFAULT_EXTRUSION
            };
            LegacyEntityKind::Insert {
                block_index: Some(block_index),
                block_name: None,
                ins_pt: [x, y, elev_z],
                scale: [sx, sy, sz],
                rotation,
                num_cols,
                num_rows,
                col_spacing,
                row_spacing,
                has_attribs: (flag & FLAG_HAS_ATTRIBS) != 0,
                extrusion,
            }
        }
        15 => {
            let [x, y] = read_point2(cursor).ok_or("truncated ATTDEF point")?;
            let height = cursor.f64_le().ok_or("truncated ATTDEF height")?;
            let default_value = read_tv(cursor).ok_or("truncated ATTDEF default")?;
            let prompt = read_tv(cursor).ok_or("truncated ATTDEF prompt")?;
            let tag = read_tv(cursor).ok_or("truncated ATTDEF tag")?;
            let att_flags = cursor.u8().ok_or("truncated ATTDEF flags")?;
            let opt = read_att_optional_fields(cursor, opts)?;
            LegacyEntityKind::AttDef {
                ins_pt: [x, y, elev_z],
                height,
                default_value,
                prompt,
                tag,
                att_flags,
                rotation: opt.rotation,
                width_factor: opt.width_factor,
                oblique_angle: opt.oblique_angle,
                style_index: opt.style_index,
                generation: opt.generation,
                horiz_align: opt.horiz_align,
                vert_align: opt.vert_align,
                alignment_pt: opt.alignment_pt,
                extrusion: opt.extrusion,
            }
        }
        16 => {
            let [x, y] = read_point2(cursor).ok_or("truncated ATTRIB point")?;
            let height = cursor.f64_le().ok_or("truncated ATTRIB height")?;
            let value = read_tv(cursor).ok_or("truncated ATTRIB value")?;
            let tag = read_tv(cursor).ok_or("truncated ATTRIB tag")?;
            let att_flags = cursor.u8().ok_or("truncated ATTRIB flags")?;
            let opt = read_att_optional_fields(cursor, opts)?;
            LegacyEntityKind::Attrib {
                ins_pt: [x, y, elev_z],
                height,
                value,
                tag,
                att_flags,
                rotation: opt.rotation,
                width_factor: opt.width_factor,
                oblique_angle: opt.oblique_angle,
                style_index: opt.style_index,
                generation: opt.generation,
                horiz_align: opt.horiz_align,
                vert_align: opt.vert_align,
                alignment_pt: opt.alignment_pt,
                extrusion: opt.extrusion,
            }
        }
        17 => LegacyEntityKind::SeqEnd {
            begin_address: cursor.u32_le().ok_or("truncated SEQEND address")?,
        },
        19 => parse_polyline(cursor, flag, opts, payload_end)?,
        20 => parse_vertex(cursor, opts, elev_z)?,
        21 => {
            let (start, end, extrusion) = if is_r10 {
                let is_3d = (flag & FLAG_HAS_ELEVATION) == 0;
                let s = read_point_2_or_3(cursor, is_3d, 0.0).ok_or("truncated 3DLINE start")?;
                let e = read_point_2_or_3(cursor, is_3d, 0.0).ok_or("truncated 3DLINE end")?;
                let ext = if (opts & 0x01) != 0 {
                    read_point3(cursor).ok_or("truncated 3DLINE extrusion")?
                } else {
                    DEFAULT_EXTRUSION
                };
                (s, e, ext)
            } else {
                let s = read_point_2_or_3(cursor, (opts & 0x01) != 0, 0.0)
                    .ok_or("truncated 3DLINE start")?;
                let e = read_point_2_or_3(cursor, (opts & 0x02) != 0, 0.0)
                    .ok_or("truncated 3DLINE end")?;
                (s, e, DEFAULT_EXTRUSION)
            };
            LegacyEntityKind::Line3d {
                start,
                end,
                extrusion,
            }
        }
        22 => {
            if is_r10 {
                let is_3d = (flag & FLAG_HAS_ELEVATION) == 0;
                let corners = [
                    read_point_2_or_3(cursor, is_3d, 0.0).ok_or("truncated 3DFACE c0")?,
                    read_point_2_or_3(cursor, is_3d, 0.0).ok_or("truncated 3DFACE c1")?,
                    read_point_2_or_3(cursor, is_3d, 0.0).ok_or("truncated 3DFACE c2")?,
                    read_point_2_or_3(cursor, is_3d, 0.0).ok_or("truncated 3DFACE c3")?,
                ];
                let invis_flags = if (opts & 0x01) != 0 {
                    cursor.u16_le().ok_or("truncated 3DFACE invis_flags")?
                } else {
                    0
                };
                LegacyEntityKind::Face3d {
                    corners,
                    invis_flags,
                }
            } else {
                let corners = [
                    read_point_2_or_3(cursor, (opts & 0x01) != 0, 0.0)
                        .ok_or("truncated 3DFACE c0")?,
                    read_point_2_or_3(cursor, (opts & 0x02) != 0, 0.0)
                        .ok_or("truncated 3DFACE c1")?,
                    read_point_2_or_3(cursor, (opts & 0x04) != 0, 0.0)
                        .ok_or("truncated 3DFACE c2")?,
                    read_point_2_or_3(cursor, (opts & 0x08) != 0, 0.0)
                        .ok_or("truncated 3DFACE c3")?,
                ];
                LegacyEntityKind::Face3d {
                    corners,
                    invis_flags: 0,
                }
            }
        }
        23 => parse_dimension(cursor, version, flag, opts)?,
        24 => LegacyEntityKind::Viewport {
            center: read_point3(cursor).ok_or("truncated VIEWPORT center")?,
            width: cursor.f64_le().ok_or("truncated VIEWPORT width")?,
            height: cursor.f64_le().ok_or("truncated VIEWPORT height")?,
            id: cursor.u16_le().ok_or("truncated VIEWPORT id")?,
        },
        other => LegacyEntityKind::Unknown {
            entity_type: u16::from(other),
            raw_len: payload_end,
        },
    };

    Ok((common, kind))
}

struct AttOptionalFields {
    rotation: f64,
    width_factor: f64,
    oblique_angle: f64,
    style_index: Option<i8>,
    generation: u8,
    horiz_align: u8,
    alignment_pt: Option<[f64; 2]>,
    extrusion: [f64; 3],
    vert_align: u8,
}

fn read_att_optional_fields(
    cursor: &mut View<'_>,
    opts: u16,
) -> Result<AttOptionalFields, &'static str> {
    let rotation = if (opts & 0x02) != 0 {
        cursor.f64_le().ok_or("truncated att rotation")?
    } else {
        0.0
    };
    let width_factor = if (opts & 0x04) != 0 {
        cursor.f64_le().ok_or("truncated att width_factor")?
    } else {
        1.0
    };
    let oblique_angle = if (opts & 0x08) != 0 {
        cursor.f64_le().ok_or("truncated att oblique_angle")?
    } else {
        0.0
    };
    let style_index = if (opts & 0x10) != 0 {
        Some(read_i8(cursor).ok_or("truncated att style")?)
    } else {
        None
    };
    let generation = if (opts & 0x20) != 0 {
        cursor.u8().ok_or("truncated att generation")?
    } else {
        0
    };
    let horiz_align = if (opts & 0x40) != 0 {
        cursor.u8().ok_or("truncated att halign")?
    } else {
        0
    };
    let alignment_pt = if (opts & 0x80) != 0 {
        Some(read_point2(cursor).ok_or("truncated att align point")?)
    } else {
        None
    };
    let extrusion = if (opts & 0x100) != 0 {
        read_point3(cursor).ok_or("truncated att extrusion")?
    } else {
        DEFAULT_EXTRUSION
    };
    let vert_align = if (opts & 0x200) != 0 {
        cursor.u8().ok_or("truncated att valign")?
    } else {
        0
    };
    Ok(AttOptionalFields {
        rotation,
        width_factor,
        oblique_angle,
        style_index,
        generation,
        horiz_align,
        alignment_pt,
        extrusion,
        vert_align,
    })
}

fn parse_polyline(
    cursor: &mut View<'_>,
    flag: u8,
    opts: u16,
    payload_end: usize,
) -> Result<LegacyEntityKind, &'static str> {
    let flags = if (opts & 0x01) != 0 {
        cursor.u8().ok_or("truncated POLYLINE flag")?
    } else {
        0
    };
    let kind = if (flags & 0x08) != 0 {
        LegacyPolylineKind::Polyline3d
    } else if (flags & 0x10) != 0 {
        LegacyPolylineKind::PolygonMesh
    } else if (flags & 0x40) != 0 {
        LegacyPolylineKind::PolyFaceMesh
    } else {
        LegacyPolylineKind::Polyline2d
    };

    let mut start_width = 0.0;
    let mut end_width = 0.0;
    let mut extrusion = DEFAULT_EXTRUSION;
    let mut num_m_verts = 0;
    let mut num_n_verts = 0;
    let mut m_density = 0;
    let mut n_density = 0;
    let mut curve_type = 0;
    let in_extra = (opts & 0x8000) != 0;

    match kind {
        LegacyPolylineKind::Polyline3d => {
            if (opts & 0x02) != 0 {
                start_width = cursor.f64_le().ok_or("truncated POLYLINE start_width")?;
            }
            if (opts & 0x04) != 0 {
                end_width = cursor.f64_le().ok_or("truncated POLYLINE end_width")?;
            }
            if (opts & 0x08) != 0 {
                extrusion = read_point3(cursor).ok_or("truncated POLYLINE extrusion")?;
            }
            if (opts & 0x100) != 0 {
                curve_type = cursor.u16_le().ok_or("truncated POLYLINE curve_type")?;
            }
        }
        LegacyPolylineKind::PolygonMesh => {
            if (opts & 0x10) != 0 {
                num_m_verts = cursor.u16_le().ok_or("truncated MESH m_verts")?;
            }
            if (opts & 0x20) != 0 {
                num_n_verts = cursor.u16_le().ok_or("truncated MESH n_verts")?;
            }
            if (opts & 0x40) != 0 {
                m_density = cursor.u16_le().ok_or("truncated MESH m_density")?;
            }
            if (opts & 0x80) != 0 {
                n_density = cursor.u16_le().ok_or("truncated MESH n_density")?;
            }
            if (opts & 0x100) != 0 {
                curve_type = cursor.u16_le().ok_or("truncated MESH curve_type")?;
            }
        }
        LegacyPolylineKind::PolyFaceMesh => {
            if (opts & 0x10) != 0 {
                num_m_verts = cursor.u16_le().ok_or("truncated PFACE num_verts")?;
            }
            if (opts & 0x20) != 0 {
                num_n_verts = cursor.u16_le().ok_or("truncated PFACE num_faces")?;
            }
        }
        LegacyPolylineKind::Polyline2d => {
            if (opts & 0x02) != 0 {
                start_width = cursor.f64_le().ok_or("truncated POLYLINE start_width")?;
            }
            if (opts & 0x04) != 0 {
                end_width = cursor.f64_le().ok_or("truncated POLYLINE end_width")?;
            }
            if (opts & 0x08) != 0 {
                extrusion = read_point3(cursor).ok_or("truncated POLYLINE extrusion")?;
            }
            if (opts & 0x10) != 0 {
                num_m_verts = cursor.u16_le().ok_or("truncated POLYLINE m_verts")?;
            }
            if (opts & 0x20) != 0 {
                num_n_verts = cursor.u16_le().ok_or("truncated POLYLINE n_verts")?;
            }
            if (opts & 0x100) != 0 {
                curve_type = cursor.u16_le().ok_or("truncated POLYLINE curve_type")?;
            }
            if in_extra && payload_end > cursor.position() {
                let tail_skip = payload_end
                    .checked_sub(cursor.position())
                    .ok_or("POLYLINE extra tail underflow")?;
                cursor
                    .skip(tail_skip)
                    .ok_or("truncated POLYLINE extra tail")?;
            }
        }
    }

    Ok(LegacyEntityKind::Polyline {
        kind,
        flags,
        start_width,
        end_width,
        extrusion,
        num_m_verts,
        num_n_verts,
        m_density,
        n_density,
        curve_type,
        has_vertex: (flag & FLAG_HAS_ATTRIBS) != 0,
        in_extra,
    })
}

fn parse_vertex(
    cursor: &mut View<'_>,
    opts: u16,
    elev_z: f64,
) -> Result<LegacyEntityKind, &'static str> {
    let point = if (opts & 0x4000) == 0 {
        let [x, y] = read_point2(cursor).ok_or("truncated VERTEX point")?;
        Some([x, y, elev_z])
    } else {
        None
    };
    let start_width = if (opts & 0x01) != 0 {
        cursor.f64_le().ok_or("truncated VERTEX start_width")?
    } else {
        0.0
    };
    let end_width = if (opts & 0x02) != 0 {
        cursor.f64_le().ok_or("truncated VERTEX end_width")?
    } else {
        0.0
    };
    let bulge = if (opts & 0x04) != 0 {
        cursor.f64_le().ok_or("truncated VERTEX bulge")?
    } else {
        0.0
    };
    let flags = if (opts & 0x08) != 0 {
        cursor.u8().ok_or("truncated VERTEX flag")?
    } else {
        0
    };
    let tangent_dir = if (opts & 0x10) != 0 {
        cursor.f64_le().ok_or("truncated VERTEX tangent_dir")?
    } else {
        0.0
    };
    let mut face_indices = [0_i16; 4];
    for (bit, slot) in [0x20_u16, 0x40, 0x80, 0x100]
        .into_iter()
        .zip(face_indices.iter_mut())
    {
        if (opts & bit) != 0 {
            *slot = cursor.i16_le().ok_or("truncated VERTEX face index")?;
        }
    }

    let kind = if (flags & 0x40) != 0 && (flags & 0x80) != 0 {
        LegacyVertexKind::PolyFaceVertex
    } else if (flags & 0x40) != 0 {
        LegacyVertexKind::MeshVertex
    } else if (flags & 0x80) != 0 {
        LegacyVertexKind::PolyFaceFace
    } else if (flags & 0x20) != 0 {
        LegacyVertexKind::Vertex3d
    } else {
        LegacyVertexKind::Vertex2d
    };

    Ok(LegacyEntityKind::Vertex {
        kind,
        point,
        start_width,
        end_width,
        bulge,
        flags,
        tangent_dir,
        face_indices,
    })
}

fn parse_dimension(
    cursor: &mut View<'_>,
    version: LegacyVersion,
    flag: u8,
    opts: u16,
) -> Result<LegacyEntityKind, &'static str> {
    let is_r10 = version.is_r10_or_later();
    let block_index = cursor.i16_le().ok_or("truncated DIMENSION block index")?;
    let def_pt = read_point_2_or_3(cursor, is_r10, 0.0).ok_or("truncated DIMENSION def_pt")?;
    let text_midpt = read_point2(cursor).ok_or("truncated DIMENSION text_midpt")?;
    let clone_ins_pt = if (opts & 0x01) != 0 {
        Some(read_point2(cursor).ok_or("truncated DIMENSION clone_ins_pt")?)
    } else {
        None
    };
    let dim_flag = if (opts & 0x02) != 0 {
        cursor.u8().ok_or("truncated DIMENSION flag")?
    } else {
        0
    };
    let user_text = if (opts & 0x04) != 0 {
        Some(read_tv(cursor).ok_or("truncated DIMENSION user_text")?)
    } else {
        None
    };

    let kind = LegacyDimensionKind::from_flag(dim_flag);
    let mut pt13 = None;
    let mut pt14 = None;
    let mut pt15 = None;
    let mut pt16 = None;
    let mut dim_rotation = 0.0;
    let mut oblique_angle = 0.0;
    let mut text_rotation = 0.0;
    let mut leader_len = 0.0;
    let mut extrusion = DEFAULT_EXTRUSION;
    let mut dimstyle_index = None;

    match kind {
        LegacyDimensionKind::Linear => {
            if (opts & 0x08) != 0 {
                pt13 = Some(read_point_2_or_3(cursor, is_r10, 0.0).ok_or("truncated DIM pt13")?);
            }
            if (opts & 0x10) != 0 {
                pt14 = Some(read_point_2_or_3(cursor, is_r10, 0.0).ok_or("truncated DIM pt14")?);
            }
            if (opts & 0x100) != 0 {
                dim_rotation = cursor.f64_le().ok_or("truncated DIM rotation")?;
            }
            if (opts & 0x200) != 0 {
                oblique_angle = cursor.f64_le().ok_or("truncated DIM oblique")?;
            }
            if (opts & 0x400) != 0 {
                text_rotation = cursor.f64_le().ok_or("truncated DIM text_rotation")?;
            }
            if (opts & 0x4000) != 0 {
                extrusion = read_point3(cursor).ok_or("truncated DIM extrusion")?;
            }
        }
        LegacyDimensionKind::Aligned => {
            if (opts & 0x08) != 0 {
                pt13 = Some(read_point_2_or_3(cursor, is_r10, 0.0).ok_or("truncated DIM pt13")?);
            }
            if (opts & 0x10) != 0 {
                pt14 = Some(read_point_2_or_3(cursor, is_r10, 0.0).ok_or("truncated DIM pt14")?);
            }
            if (opts & 0x100) != 0 {
                oblique_angle = cursor.f64_le().ok_or("truncated DIM oblique")?;
            }
            if (opts & 0x400) != 0 {
                text_rotation = cursor.f64_le().ok_or("truncated DIM text_rotation")?;
            }
        }
        LegacyDimensionKind::Ang2Ln | LegacyDimensionKind::Ang3Pt => {
            if (opts & 0x08) != 0 {
                pt13 = Some(read_point_2_or_3(cursor, is_r10, 0.0).ok_or("truncated DIM pt13")?);
            }
            if (opts & 0x10) != 0 {
                pt14 = Some(read_point_2_or_3(cursor, is_r10, 0.0).ok_or("truncated DIM pt14")?);
            }
            if (opts & 0x20) != 0 {
                pt15 = Some(read_point_2_or_3(cursor, is_r10, 0.0).ok_or("truncated DIM pt15")?);
            }
            if (opts & 0x40) != 0 {
                pt16 = Some(read_point2(cursor).ok_or("truncated DIM pt16")?);
            }
            if (opts & 0x400) != 0 {
                text_rotation = cursor.f64_le().ok_or("truncated DIM text_rotation")?;
            }
        }
        LegacyDimensionKind::Diameter => {
            if (opts & 0x20) != 0 {
                let pt15_3d = is_r10 && (flag & FLAG_HAS_ELEVATION) == 0;
                pt15 = Some(read_point_2_or_3(cursor, pt15_3d, 0.0).ok_or("truncated DIM pt15")?);
            }
            if (opts & 0x80) != 0 {
                leader_len = cursor.f64_le().ok_or("truncated DIM leader_len")?;
            }
            if (opts & 0x400) != 0 {
                text_rotation = cursor.f64_le().ok_or("truncated DIM text_rotation")?;
            }
            if (opts & 0x4000) != 0 {
                extrusion = read_point3(cursor).ok_or("truncated DIM extrusion")?;
            }
        }
        LegacyDimensionKind::Radius => {
            if (opts & 0x20) != 0 {
                pt15 = Some(read_point_2_or_3(cursor, is_r10, 0.0).ok_or("truncated DIM pt15")?);
            }
            if (opts & 0x80) != 0 {
                leader_len = cursor.f64_le().ok_or("truncated DIM leader_len")?;
            }
            if (opts & 0x400) != 0 {
                text_rotation = cursor.f64_le().ok_or("truncated DIM text_rotation")?;
            }
            if (opts & 0x4000) != 0 {
                extrusion = read_point3(cursor).ok_or("truncated DIM extrusion")?;
            }
        }
        LegacyDimensionKind::Ordinate => {
            if (opts & 0x08) != 0 {
                pt13 = Some(read_point_2_or_3(cursor, is_r10, 0.0).ok_or("truncated DIM pt13")?);
            }
            if (opts & 0x10) != 0 {
                pt14 = Some(read_point_2_or_3(cursor, is_r10, 0.0).ok_or("truncated DIM pt14")?);
            }
            if (opts & 0x400) != 0 {
                text_rotation = cursor.f64_le().ok_or("truncated DIM text_rotation")?;
            }
        }
        LegacyDimensionKind::Unknown(_) => {
            return Err("unknown DIMENSION subtype");
        }
    }

    if (opts & 0x8000) != 0 {
        dimstyle_index = Some(cursor.i16_le().ok_or("truncated DIM style index")?);
    }

    Ok(LegacyEntityKind::Dimension {
        kind,
        block_index,
        def_pt,
        text_midpt,
        clone_ins_pt,
        dim_flag,
        user_text,
        pt13,
        pt14,
        pt15,
        pt16,
        dim_rotation,
        oblique_angle,
        text_rotation,
        leader_len,
        extrusion,
        dimstyle_index,
    })
}
