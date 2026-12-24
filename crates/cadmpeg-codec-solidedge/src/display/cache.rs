// SPDX-License-Identifier: Apache-2.0
//! Strict sequential parser for Solid Edge `Display/Cache<n>` `Info` and
//! `L<k>-T1` display-mesh streams (`docs/formats/solidedge.md` §16.3).

use cadmpeg_core::decode::View;

/// Level header magic bytes (`04 00 vv bb`).
const LEVEL_MAGIC: [u8; 2] = [0x04, 0x00];
/// Face header magic bytes (`03 00 vv bb`).
const FACE_MAGIC: [u8; 2] = [0x03, 0x00];
/// Mesh header magic bytes (`02 00 vv bb`).
const MESH_MAGIC: [u8; 2] = [0x02, 0x00];
/// Info header magic bytes (`05 00 vv 02`).
const INFO_MAGIC: [u8; 2] = [0x05, 0x00];
/// Constant word at the start of every face header payload.
const FACE_HDR_TAG: u32 = 0x46;
/// Closing byte for mesh, face, level, and info records.
const RECORD_END: u8 = 0xED;
/// Vertex format flag carrying positions, normals, UVs, and one flag byte (`45 B`).
pub(crate) const VERTEX_FORMAT_UV: u8 = 0x52;
/// Vertex format flag carrying positions, normals, per-vertex `u32`, and one flag byte (`41 B`).
pub(crate) const VERTEX_FORMAT_COLOR: u8 = 0x92;
/// Strip-end sentinel written in the position coordinates.
const STRIP_END_SENTINEL: f64 = f64::MAX;
/// `f1` flag bit indicating the extra per-vertex `u32` lane in mesh version 3
/// (and the overstated `mesh_sz` quirk in mesh version 1).
const FLAG_EXTRA_U32: u8 = 0x02;

/// Bounding box stored in metres (`[min_x, min_y, min_z, max_x, max_y, max_z]`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CacheBox {
    pub(crate) min: [f64; 3],
    pub(crate) max: [f64; 3],
}

/// Decoded `Display/Cache<n>/Info` metadata.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CacheInfo {
    pub(crate) version: u8,
    pub(crate) bbox: CacheBox,
}

/// One decoded vertex strip inside a face mesh record (positions in metres).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FaceStrip {
    pub(crate) positions: Vec<[f64; 3]>,
    pub(crate) normals: Vec<[f32; 3]>,
    pub(crate) uvs: Option<Vec<[f32; 2]>>,
}

/// One decoded face record from an `L<k>-T1` level stream.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CacheFace {
    pub(crate) face_num: u32,
    pub(crate) owner_id: Option<u32>,
    pub(crate) style_word: Option<u32>,
    pub(crate) has_per_vertex_colors: bool,
    pub(crate) size_overstated: bool,
    pub(crate) strips: Vec<FaceStrip>,
}

/// Decoded `L<k>-T1` display-mesh level.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CacheLevel {
    pub(crate) version: u8,
    pub(crate) faces: Vec<CacheFace>,
}

/// Parse an unpacked `Display/Cache<n>/Info` stream strictly to exact EOF.
pub(crate) fn parse_info(bytes: &[u8]) -> Result<CacheInfo, String> {
    if bytes.len() < 9 || bytes[0..2] != INFO_MAGIC || !matches!(bytes[3], 1 | 2) {
        return Err("invalid cache Info header".to_owned());
    }
    let version = bytes[2];
    let size =
        usize::try_from(read_u32(bytes, 4)?).map_err(|_| "cache Info size overflow".to_owned())?;
    if !matches!(size, 81 | 85) {
        return Err(format!("unexpected cache Info size {size}"));
    }
    let expected = 8usize
        .checked_add(size)
        .ok_or_else(|| "cache Info length overflow".to_owned())?;
    if bytes.len() != expected || bytes[expected - 1] != RECORD_END {
        return Err(format!(
            "cache Info length {} does not match declared {expected}",
            bytes.len()
        ));
    }
    let bbox = read_box(bytes, 8)?;
    Ok(CacheInfo { version, bbox })
}

/// Select the finest `L<k>-T1` level name (lowest numeric `k`) from level names.
pub(crate) fn finest_t1_level<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    names
        .into_iter()
        .filter_map(|name| {
            let level = parse_t1_level_number(name)?;
            Some((level, name))
        })
        .min_by_key(|(level, _)| *level)
        .map(|(_, name)| name)
}

fn parse_t1_level_number(name: &str) -> Option<u32> {
    let rest = name.strip_prefix('L')?.strip_suffix("-T1")?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

/// Parse an unpacked `L<k>-T1` level stream strictly to exact EOF.
pub(crate) fn parse_level(bytes: &[u8]) -> Result<CacheLevel, String> {
    if bytes.len() < 5 || bytes[0..2] != LEVEL_MAGIC || !matches!(bytes[3], 1 | 2) {
        return Err("invalid cache level header".to_owned());
    }
    let version = bytes[2];
    let mut pos = 4usize;
    let mut faces = Vec::new();
    while pos < bytes.len() && bytes[pos] != RECORD_END {
        let (face, next) = parse_face(bytes, pos)?;
        faces.push(face);
        pos = next;
    }
    if bytes.get(pos) != Some(&RECORD_END) {
        return Err(format!("missing level closing byte at {pos}"));
    }
    if pos + 1 != bytes.len() {
        return Err(format!(
            "trailing bytes after level close ({} vs {})",
            pos + 1,
            bytes.len()
        ));
    }
    Ok(CacheLevel { version, faces })
}

fn parse_face(bytes: &[u8], start: usize) -> Result<(CacheFace, usize), String> {
    let hdr_head = bytes
        .get(start..start.checked_add(8).ok_or("face header overflow")?)
        .ok_or_else(|| format!("truncated face header at {start}"))?;
    if hdr_head[0..2] != FACE_MAGIC || !matches!(hdr_head[3], 1 | 2) {
        return Err(format!("invalid face header magic at {start}"));
    }
    let hdr_size = usize::try_from(read_u32(bytes, start + 4)?)
        .map_err(|_| format!("face header size overflow at {start}"))?;
    if !matches!(hdr_size, 57 | 61 | 65 | 69) {
        return Err(format!(
            "unsupported face header size {hdr_size} at {start}"
        ));
    }
    let payload_start = start + 8;
    let payload_len = hdr_size - 1;
    let mesh_start = payload_start
        .checked_add(payload_len)
        .ok_or_else(|| format!("face payload overflow at {start}"))?;
    if mesh_start > bytes.len() {
        return Err(format!("truncated face payload at {start}"));
    }
    let tag = read_u32(bytes, payload_start)?;
    if tag != FACE_HDR_TAG {
        return Err(format!("unexpected face tag {tag:#x} at {payload_start}"));
    }
    let face_num = read_u32(bytes, payload_start + 4)?;
    let (style_word, owner_id) = match hdr_size {
        57 => (None, None),
        61 => (None, Some(read_u32(bytes, payload_start + 8)?)),
        65 => {
            let sw = read_u32(bytes, payload_start + 8)?;
            let oid = read_u32(bytes, payload_start + 12)?;
            ((sw != 0).then_some(sw), Some(oid))
        }
        69 => {
            let sw = read_u32(bytes, payload_start + 12)?;
            let oid = read_u32(bytes, payload_start + 16)?;
            ((sw != 0).then_some(sw), Some(oid))
        }
        other => return Err(format!("unsupported face header size {other} at {start}")),
    };

    // Child mesh record: [0x02, 0x00, mver, mb3], u32 mesh_sz, payload, 0xED.
    let m_head = bytes
        .get(mesh_start..mesh_start.checked_add(8).ok_or("mesh header overflow")?)
        .ok_or_else(|| format!("truncated mesh header at {mesh_start}"))?;
    if m_head[0..2] != MESH_MAGIC || !matches!(m_head[3], 1 | 2) {
        return Err(format!("invalid mesh header magic at {mesh_start}"));
    }
    let mver = m_head[2];
    let declared_size = usize::try_from(read_u32(bytes, mesh_start + 4)?)
        .map_err(|_| format!("mesh size overflow at {mesh_start}"))?;
    let body_start = mesh_start + 8;
    let body_head = bytes
        .get(
            body_start
                ..body_start
                    .checked_add(12)
                    .ok_or("mesh body header overflow")?,
        )
        .ok_or_else(|| format!("truncated mesh body header at {body_start}"))?;
    let vertex_count = usize::try_from(read_u32(bytes, body_start)?)
        .map_err(|_| format!("mesh vertex count overflow at {body_start}"))?;
    let _strip_ends = read_u32(bytes, body_start + 4)?;
    let format = body_head[8];
    let f1 = body_head[9];
    let has_per_vertex_colors = match format {
        VERTEX_FORMAT_UV => false,
        VERTEX_FORMAT_COLOR => true,
        other => {
            return Err(format!(
                "unsupported mesh vertex format {other:#x} at {body_start}"
            ))
        }
    };
    let tail_len = match mver {
        0 | 1 => 0usize,
        3 => 51usize,
        other => return Err(format!("unsupported mesh version {other} at {mesh_start}")),
    };
    let extra_u32_lane = mver == 3 && (f1 & FLAG_EXTRA_U32) != 0;
    let pos_bytes = vertex_count
        .checked_mul(24)
        .ok_or("position lane overflow")?;
    let norm_bytes = vertex_count.checked_mul(12).ok_or("normal lane overflow")?;
    let mid_bytes = vertex_count
        .checked_mul(if has_per_vertex_colors { 4 } else { 8 })
        .ok_or("uv/color lane overflow")?;
    let flag_bytes = vertex_count;
    let extra_bytes = if extra_u32_lane {
        vertex_count.checked_mul(4).ok_or("extra lane overflow")?
    } else {
        0
    };
    let actual_size = 12usize
        .checked_add(pos_bytes)
        .and_then(|v| v.checked_add(norm_bytes))
        .and_then(|v| v.checked_add(mid_bytes))
        .and_then(|v| v.checked_add(flag_bytes))
        .and_then(|v| v.checked_add(extra_bytes))
        .and_then(|v| v.checked_add(tail_len))
        .and_then(|v| v.checked_add(1))
        .ok_or("mesh byte length overflow")?;
    let overstated_len = actual_size
        .checked_add(
            vertex_count
                .checked_mul(4)
                .ok_or("overstated size overflow")?,
        )
        .ok_or("overstated size overflow")?;
    let size_overstated = if declared_size == actual_size {
        false
    } else if mver == 1 && (f1 & FLAG_EXTRA_U32) != 0 && declared_size == overstated_len {
        true
    } else {
        return Err(format!(
            "mesh size mismatch at {mesh_start}: declared {declared_size}, actual {actual_size}"
        ));
    };

    let mesh_end = body_start
        .checked_add(actual_size)
        .ok_or("mesh end overflow")?;
    if mesh_end > bytes.len() {
        return Err(format!("truncated mesh payload at {mesh_start}"));
    }
    if bytes[mesh_end - 1] != RECORD_END {
        return Err(format!("missing mesh closing byte at {}", mesh_end - 1));
    }
    if bytes.get(mesh_end) != Some(&RECORD_END) {
        return Err(format!("missing face closing byte at {mesh_end}"));
    }

    let pos_at = body_start + 12;
    let norm_at = pos_at + pos_bytes;
    let mid_at = norm_at + norm_bytes;
    let strips = split_strips(
        bytes,
        vertex_count,
        pos_at,
        norm_at,
        (!has_per_vertex_colors).then_some(mid_at),
    )?;
    Ok((
        CacheFace {
            face_num,
            owner_id,
            style_word,
            has_per_vertex_colors,
            size_overstated,
            strips,
        },
        mesh_end + 1,
    ))
}

fn split_strips(
    bytes: &[u8],
    vertex_count: usize,
    pos_at: usize,
    norm_at: usize,
    uv_at: Option<usize>,
) -> Result<Vec<FaceStrip>, String> {
    let mut strips = Vec::new();
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs: Option<Vec<[f32; 2]>> = uv_at.map(|_| Vec::new());

    for index in 0..vertex_count {
        let p_off = pos_at + index * 24;
        let px = read_f64(bytes, p_off)?;
        let py = read_f64(bytes, p_off + 8)?;
        let pz = read_f64(bytes, p_off + 16)?;
        if px == STRIP_END_SENTINEL {
            if positions.len() >= 3 {
                strips.push(FaceStrip {
                    positions,
                    normals,
                    uvs,
                });
            }
            positions = Vec::new();
            normals = Vec::new();
            uvs = uv_at.map(|_| Vec::new());
            continue;
        }
        let n_off = norm_at + index * 12;
        let nx = read_f32(bytes, n_off)?;
        let ny = read_f32(bytes, n_off + 4)?;
        let nz = read_f32(bytes, n_off + 8)?;
        positions.push([px, py, pz]);
        normals.push([nx, ny, nz]);
        if let (Some(base), Some(uv_vec)) = (uv_at, uvs.as_mut()) {
            let u_off = base + index * 8;
            uv_vec.push([read_f32(bytes, u_off)?, read_f32(bytes, u_off + 4)?]);
        }
    }
    if positions.len() >= 3 {
        strips.push(FaceStrip {
            positions,
            normals,
            uvs,
        });
    }
    Ok(strips)
}

fn read_box(bytes: &[u8], at: usize) -> Result<CacheBox, String> {
    Ok(CacheBox {
        min: [
            read_f64(bytes, at)?,
            read_f64(bytes, at + 8)?,
            read_f64(bytes, at + 16)?,
        ],
        max: [
            read_f64(bytes, at + 24)?,
            read_f64(bytes, at + 32)?,
            read_f64(bytes, at + 40)?,
        ],
    })
}

fn read_u32(bytes: &[u8], at: usize) -> Result<u32, String> {
    View::u32_le_at(bytes, at).ok_or_else(|| format!("truncated u32 at {at}"))
}

fn read_f32(bytes: &[u8], at: usize) -> Result<f32, String> {
    Ok(f32::from_bits(read_u32(bytes, at)?))
}

fn read_f64(bytes: &[u8], at: usize) -> Result<f64, String> {
    let slice = bytes
        .get(at..at.checked_add(8).ok_or("f64 offset overflow")?)
        .ok_or_else(|| format!("truncated f64 at {at}"))?;
    let mut buf = [0u8; 8];
    buf.copy_from_slice(slice);
    Ok(f64::from_le_bytes(buf))
}

#[cfg(test)]
pub(crate) struct SyntheticFace {
    pub(crate) face_num: u32,
    pub(crate) owner_id: Option<u32>,
    pub(crate) style_word: Option<u32>,
    pub(crate) format: u8,
    pub(crate) overstate: bool,
}

#[cfg(test)]
pub(crate) fn synthetic_level(faces: &[SyntheticFace]) -> Vec<u8> {
    let mut out = vec![0x04, 0x00, 1, 2];
    for face in faces {
        let SyntheticFace {
            face_num,
            owner_id,
            style_word,
            format,
            overstate,
        } = *face;
        let mver = u8::from(overstate);
        let f1 = if overstate { FLAG_EXTRA_U32 } else { 0u8 };
        let hdr_size = match (owner_id, style_word) {
            (None, None) => 57u32,
            (Some(_), None) => 61u32,
            (Some(_), Some(_)) => 65u32,
            (None, Some(_)) => 65u32,
        };
        out.extend_from_slice(&[0x03, 0x00, 1, 2]);
        out.extend_from_slice(&hdr_size.to_le_bytes());
        out.extend_from_slice(&FACE_HDR_TAG.to_le_bytes());
        out.extend_from_slice(&face_num.to_le_bytes());
        if let Some(style) = style_word {
            out.extend_from_slice(&style.to_le_bytes());
        }
        if owner_id.is_some() || style_word.is_some() {
            out.extend_from_slice(&owner_id.unwrap_or(1).to_le_bytes());
        }
        // empty bbox placeholder (6 f64)
        for _ in 0..6 {
            out.extend_from_slice(&0.0f64.to_le_bytes());
        }

        // 4 vertices: one triangle + strip-end sentinel
        let n = 4u32;
        let per_v = if format == VERTEX_FORMAT_COLOR {
            41u32
        } else {
            45u32
        };
        let actual_size = 12 + n * per_v + 1;
        let declared_size = if overstate {
            actual_size + n * 4
        } else {
            actual_size
        };
        out.extend_from_slice(&[0x02, 0x00, mver, 2]);
        out.extend_from_slice(&declared_size.to_le_bytes());
        out.extend_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&[format, f1, 0, 0]);
        let pts = [
            [0.0f64, 0.0, 0.0],
            [0.01, 0.0, 0.0],
            [0.0, 0.01, 0.0],
            [f64::MAX, f64::MAX, f64::MAX],
        ];
        for p in pts {
            for c in p {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
        for _ in 0..4 {
            for c in [0.0f32, 0.0, 1.0] {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
        if format == VERTEX_FORMAT_COLOR {
            for _ in 0..4 {
                out.extend_from_slice(&0x00ff_8800u32.to_le_bytes());
            }
        } else {
            for _ in 0..4 {
                out.extend_from_slice(&0.25f32.to_le_bytes());
                out.extend_from_slice(&0.75f32.to_le_bytes());
            }
        }
        out.extend_from_slice(&[0u8; 4]);
        out.push(RECORD_END);
        out.push(RECORD_END);
    }
    out.push(RECORD_END);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_finest_t1_level() {
        assert_eq!(
            finest_t1_level(["L2-T1", "L0-T0", "L1-T1", "Info"]),
            Some("L1-T1")
        );
        assert_eq!(finest_t1_level(["L10-T1", "L2-T1"]), Some("L2-T1"));
        assert_eq!(finest_t1_level(["L0-T0", "Info"]), None);
    }

    #[test]
    fn parses_info_exact_eof() {
        let mut bytes = vec![0x05, 0x00, 2, 2];
        bytes.extend_from_slice(&85u32.to_le_bytes());
        for v in [0.0f64, 0.0, 0.0, 0.1, 0.2, 0.3, 1.0, 1.0, 12.0, 12.0] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.push(RECORD_END);
        let info = parse_info(&bytes).unwrap();
        assert_eq!(info.version, 2);
        assert_eq!(info.bbox.max, [0.1, 0.2, 0.3]);
    }

    #[test]
    fn parses_all_header_sizes_and_quirks() {
        let bytes = synthetic_level(&[
            SyntheticFace {
                face_num: 10,
                owner_id: None,
                style_word: None,
                format: VERTEX_FORMAT_UV,
                overstate: false,
            },
            SyntheticFace {
                face_num: 20,
                owner_id: Some(1),
                style_word: None,
                format: VERTEX_FORMAT_UV,
                overstate: true,
            },
            SyntheticFace {
                face_num: 30,
                owner_id: Some(1),
                style_word: Some(0x8000_0007),
                format: VERTEX_FORMAT_COLOR,
                overstate: false,
            },
        ]);
        let level = parse_level(&bytes).unwrap();
        assert_eq!(level.faces.len(), 3);
        assert_eq!(level.faces[0].face_num, 10);
        assert_eq!(level.faces[0].owner_id, None);
        assert!(level.faces[1].size_overstated);
        assert_eq!(level.faces[2].style_word, Some(0x8000_0007));
        assert!(level.faces[2].has_per_vertex_colors);
        assert_eq!(level.faces[0].strips.len(), 1);
        assert_eq!(level.faces[0].strips[0].positions.len(), 3);
    }
}
