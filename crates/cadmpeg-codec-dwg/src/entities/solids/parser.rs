// SPDX-License-Identifier: Apache-2.0
//! Bit-stream parsers for `3DSOLID`, `REGION`, `BODY`, and ACIS-backed
//! surface entities across `AutoCAD` R13 through R2018+ (`AC1012`..`AC1032`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use crate::bits::BitError;
use crate::model::ObjectPayload;
use crate::record::RecordStreams;

/// Maximum single SAT text chunk length admitted (bytes).
// resource-cap: MAX_SAT_BLOCK_BYTES = 2
pub(crate) const MAX_SAT_BLOCK_BYTES: usize = 64 * 1024 * 1024;

/// Maximum cumulative SAT text payload admitted per entity (bytes).
// resource-cap: MAX_SAT_TOTAL_BYTES = 2
const MAX_SAT_TOTAL_BYTES: usize = 128 * 1024 * 1024;

/// Maximum number of SAT text chunks admitted per entity.
// resource-cap: MAX_SAT_BLOCKS = 2
pub(crate) const MAX_SAT_BLOCKS: usize = 65_536;

/// Maximum binary SAB payload admitted per entity (bytes).
// resource-cap: MAX_SAB_BYTES = 2
const MAX_SAB_BYTES: usize = 128 * 1024 * 1024;

/// Maximum wireframe records admitted per entity.
// resource-cap: MAX_WIRE_COUNT = 2
const MAX_WIRE_COUNT: usize = 65_536;

/// Maximum polyline points admitted in one wireframe record.
// resource-cap: MAX_WIRE_POINTS = 2
const MAX_WIRE_POINTS: usize = 262_144;

/// Maximum silhouette records admitted per entity.
// resource-cap: MAX_SILHOUETTES = 2
const MAX_SILHOUETTES: usize = 4_096;

/// Maximum material or visual-style override slots admitted per entity.
// resource-cap: MAX_STYLE_SLOTS = 2
const MAX_STYLE_SLOTS: usize = 16_384;

/// Binary SAB terminator markers observed across ACIS and ASM streams.
const SAB_END_ACIS: &[u8] = b"\x0e\x03End\x0e\x02of\x0e\x04ACIS\r\x04data";
const SAB_END_ASM: &[u8] = b"\x0e\x03End\x0e\x02of\x0e\x03ASM\r\x04data";
const SAB_END_ACIS_DASH: &[u8] = b"\r\x10End-of-ACIS-data";

/// Kind of ACIS-backed solid, region, body, or surface entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SolidEntityKind {
    Solid3d,
    Region,
    Body,
    Surface,
    PlaneSurface,
    ExtrudedSurface,
    RevolvedSurface,
    LoftedSurface,
    SweptSurface,
    NurbSurface,
}

impl SolidEntityKind {
    pub(crate) const fn is_surface(self) -> bool {
        matches!(
            self,
            Self::Surface
                | Self::PlaneSurface
                | Self::ExtrudedSurface
                | Self::RevolvedSurface
                | Self::LoftedSurface
                | Self::SweptSurface
                | Self::NurbSurface
        )
    }

    pub(crate) const fn is_region(self) -> bool {
        matches!(self, Self::Region)
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Solid3d => "3DSOLID",
            Self::Region => "REGION",
            Self::Body => "BODY",
            Self::Surface => "SURFACE",
            Self::PlaneSurface => "PLANESURFACE",
            Self::ExtrudedSurface => "EXTRUDEDSURFACE",
            Self::RevolvedSurface => "REVOLVEDSURFACE",
            Self::LoftedSurface => "LOFTEDSURFACE",
            Self::SweptSurface => "SWEPTSURFACE",
            Self::NurbSurface => "NURBSURFACE",
        }
    }
}

/// Modeler payload framing attached to one solid, region, body, or surface entity.
#[derive(Debug, Clone)]
pub(crate) enum AcisPayload {
    /// Entity explicitly carries no inline ACIS geometry.
    Empty,
    /// Unscrambled ASCII SAT text stream (version 1, R13–R2000).
    SatV1(Vec<u8>),
    /// Framed binary SAB stream (version 2, R2004–R2010 or inline R2013+).
    SabV2(Vec<u8>),
    /// R2013+ entity whose primary stream resides in `AcDb:AcDsPrototype_1b`.
    ExternalAcDs,
}

/// One wire or silhouette count summary on a solid/region/surface record.
#[derive(Debug, Clone)]
pub(crate) struct SolidEntityData {
    pub(crate) handle: u64,
    pub(crate) kind: SolidEntityKind,
    pub(crate) owner_handle: Option<u64>,
    pub(crate) acis: AcisPayload,
    pub(crate) surface_tail_unparsed: bool,
}

/// Parses a `3DSOLID` entity (`0x26`).
pub(crate) fn parse_3dsolid(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_solid_entity(rec, SolidEntityKind::Solid3d)
}

/// Parses a `REGION` entity (`0x25`).
pub(crate) fn parse_region(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_solid_entity(rec, SolidEntityKind::Region)
}

/// Parses a `BODY` entity (`0x27`).
pub(crate) fn parse_body(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_solid_entity(rec, SolidEntityKind::Body)
}

/// Parses a base `SURFACE` entity.
pub(crate) fn parse_surface(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_solid_entity(rec, SolidEntityKind::Surface)
}

/// Parses a `PLANESURFACE` entity.
pub(crate) fn parse_plane_surface(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_solid_entity(rec, SolidEntityKind::PlaneSurface)
}

/// Parses an `EXTRUDEDSURFACE` entity.
pub(crate) fn parse_extruded_surface(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    parse_solid_entity(rec, SolidEntityKind::ExtrudedSurface)
}

/// Parses a `REVOLVEDSURFACE` entity.
pub(crate) fn parse_revolved_surface(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    parse_solid_entity(rec, SolidEntityKind::RevolvedSurface)
}

/// Parses a `LOFTEDSURFACE` entity.
pub(crate) fn parse_lofted_surface(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_solid_entity(rec, SolidEntityKind::LoftedSurface)
}

/// Parses a `SWEPTSURFACE` entity.
pub(crate) fn parse_swept_surface(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_solid_entity(rec, SolidEntityKind::SweptSurface)
}

/// Parses a `NURBSURFACE` entity.
pub(crate) fn parse_nurb_surface(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_solid_entity(rec, SolidEntityKind::NurbSurface)
}

fn parse_solid_entity(
    rec: &mut RecordStreams<'_>,
    kind: SolidEntityKind,
) -> Result<ObjectPayload, BitError> {
    let ver = rec.version;
    let has_ds_data = match &rec.common {
        crate::record::CommonData::Entity(e) => e.has_ds_data,
        crate::record::CommonData::Object(o) => o.has_ds_data,
    };

    let (acis, acis_ver) = if ver.is_at_least_r2013() {
        (AcisPayload::ExternalAcDs, 2_u16)
    } else {
        let empty = rec.data.read_b()?;
        if empty {
            (AcisPayload::Empty, 0_u16)
        } else {
            let _unk = rec.data.read_b()?;
            let av = rec.data.read_bs()?;
            let payload = read_inline_acis(rec, av)?;
            (payload, av)
        }
    };

    let wireframe_present = rec.data.read_b()?;

    if wireframe_present {
        if rec.data.read_b()? {
            let _wireframe_point = rec.data.read_3bd()?;
        }
        let _isolines = rec.data.read_bl()?;
        if rec.data.read_b()? {
            let nw = usize::try_from(rec.data.read_bl()?).map_err(|_| BitError::InvalidLength)?;
            if nw > MAX_WIRE_COUNT {
                return Err(BitError::InvalidLength);
            }
            for _ in 0..nw {
                read_wirestruct(rec)?;
            }
        }
        let nsil = usize::try_from(rec.data.read_bl()?).map_err(|_| BitError::InvalidLength)?;
        if nsil > MAX_SILHOUETTES {
            return Err(BitError::InvalidLength);
        }
        for _ in 0..nsil {
            let _vp_id = if ver.is_at_least_r2013() {
                rec.data.read_bll()?
            } else {
                u64::from(rec.data.read_bl()?)
            };
            // vp_dir_from_target, vp_target, vp_up_dir
            for _ in 0..9 {
                let _vp_coord = rec.data.read_bd()?;
            }
            let _perspective = rec.data.read_b()?;
            if rec.data.read_b()? {
                let nw =
                    usize::try_from(rec.data.read_bl()?).map_err(|_| BitError::InvalidLength)?;
                if nw > MAX_WIRE_COUNT {
                    return Err(BitError::InvalidLength);
                }
                for _ in 0..nw {
                    read_wirestruct(rec)?;
                }
            }
        }
    }

    let acis_empty_bit = if ver.is_at_least_r2007() || rec.data.remaining() >= 1 {
        Some(rec.data.read_b()?)
    } else {
        None
    };

    // Some extruded/lofted surfaces on R2004 and inline R2013+ surfaces carry a
    // second SAB stream gated by acis_empty_bit == false.
    let mut secondary_acis = None;
    let mut inline_fallback = false;
    if acis_empty_bit == Some(false)
        && ((ver.is_at_least_r2013() && !has_ds_data)
            || matches!(
                kind,
                SolidEntityKind::ExtrudedSurface | SolidEntityKind::LoftedSurface
            )
            || (ver.is_at_least_r2013() && lookahead_is_inline_acis(rec)))
        && lookahead_is_inline_acis(rec)
    {
        let _unk = rec.data.read_b()?;
        let av = rec.data.read_bs()?;
        let payload = read_inline_acis(rec, av)?;
        if matches!(acis, AcisPayload::ExternalAcDs) && !has_ds_data {
            inline_fallback = true;
        }
        secondary_acis = Some(payload);
    }

    let mut surface_tail_unparsed = false;

    let solid_v2 = acis_ver == 2;
    let solid_sat1_r2007 = acis_ver == 1 && ver.is_at_least_r2007();
    let has_materials =
        ver.is_at_least_r2007() && (solid_v2 || solid_sat1_r2007 || kind.is_surface());

    if kind.is_surface() {
        if ver.is_at_least_r2013() && !wireframe_present {
            if rec.data.remaining() >= 1 {
                let _acis_empty2 = rec.data.read_b()?;
            }
        } else if has_materials && rec.data.remaining() >= 2 {
            let _num_materials = read_materials(rec)?;
        }
        if ver.is_at_least_r2013() && rec.data.remaining() >= 1 {
            let (_maj, _nvs) = read_r2013_revision_and_styles(rec)?;
        }
        if rec.data.remaining() >= 4 {
            let _u_isolines = rec.data.read_bs()?;
            let _v_isolines = rec.data.read_bs()?;
        }
        if !matches!(
            kind,
            SolidEntityKind::PlaneSurface | SolidEntityKind::Surface
        ) && rec.data.remaining() > 7
        {
            // Keep exact ACIS B-rep without failing on unmapped sweep/loft/revolve options.
            surface_tail_unparsed = true;
            let rem = rec.data.remaining();
            rec.data.skip_bits(rem)?;
        }
    } else {
        if ver.is_at_least_r2013() && !wireframe_present {
            if rec.data.remaining() >= 1 {
                let _acis_empty2 = rec.data.read_b()?;
            }
        } else if has_materials && rec.data.remaining() >= 2 {
            let _num_materials = read_materials(rec)?;
        }
        if ver.is_at_least_r2013() && rec.data.remaining() >= 1 {
            let (_maj, _nvs) = read_r2013_revision_and_styles(rec)?;
        }
        if (solid_v2 || solid_sat1_r2007) && rec.handles.remaining() >= 8 {
            let _history_id = rec.read_handle()?;
        }
    }

    let primary_acis = if inline_fallback {
        secondary_acis.unwrap_or(AcisPayload::Empty)
    } else {
        acis
    };

    Ok(ObjectPayload::Slice(Box::new(SolidEntityData {
        handle: rec.common.handle(),
        kind,
        owner_handle: rec.common.owner(),
        acis: primary_acis,
        surface_tail_unparsed,
    })))
}

fn read_materials(rec: &mut RecordStreams<'_>) -> Result<u32, BitError> {
    let nmat = rec.data.read_bl()?;
    let count = usize::try_from(nmat).map_err(|_| BitError::InvalidLength)?;
    if count > MAX_STYLE_SLOTS {
        return Err(BitError::InvalidLength);
    }
    for _ in 0..count {
        let _array_index = rec.data.read_bl()?;
        let _mat_absref = rec.data.read_bl()?;
        if rec.handles.remaining() >= 8 {
            let _material = rec.read_handle()?;
        }
    }
    Ok(nmat)
}

fn read_r2013_revision_and_styles(rec: &mut RecordStreams<'_>) -> Result<(u32, u32), BitError> {
    let _has_revision_guid = rec.data.read_b()?;
    let major = rec.data.read_bl()?;
    let _minor1 = rec.data.read_bs()?;
    let _minor2 = rec.data.read_bs()?;
    let _guid_tail = rec.data.read_array::<8>()?;
    let nvs = rec.data.read_bl()?;
    let count = usize::try_from(nvs).map_err(|_| BitError::InvalidLength)?;
    if count > MAX_STYLE_SLOTS {
        return Err(BitError::InvalidLength);
    }
    for _ in 0..count {
        let _array_index = rec.data.read_bl()?;
        let _vs_absref = rec.data.read_bl()?;
        if rec.handles.remaining() >= 8 {
            let _vs_handle = rec.read_handle()?;
        }
    }
    Ok((major, nvs))
}

fn read_wirestruct(rec: &mut RecordStreams<'_>) -> Result<(), BitError> {
    let _wire_type = rec.data.read_rc()?;
    let _selection_marker = rec.data.read_bl()?;
    let _color = rec.data.read_bs()?;
    let _acis_index = rec.data.read_bl()?;
    let npts = usize::try_from(rec.data.read_bl()?).map_err(|_| BitError::InvalidLength)?;
    if npts > MAX_WIRE_POINTS {
        return Err(BitError::InvalidLength);
    }
    for _ in 0..npts {
        let _pt = rec.data.read_3bd()?;
    }
    let has_transform = rec.data.read_b()?;
    if has_transform {
        for _ in 0..13 {
            let _xf_entry = rec.data.read_bd()?;
        }
        let _xf_flag0 = rec.data.read_b()?;
        let _xf_flag1 = rec.data.read_b()?;
        let _xf_flag2 = rec.data.read_b()?;
    }
    Ok(())
}

/// Checks whether the next bits begin an inline SAB v2 stream (`B unk`, `BS 2`,
/// followed by `ACIS BinaryFile` or `ASM BinaryFile4`/`8`).
fn lookahead_is_inline_acis(rec: &RecordStreams<'_>) -> bool {
    let mut probe = rec.data;
    if probe.remaining() < 128 {
        return false;
    }
    let Ok(_unk) = probe.read_b() else {
        return false;
    };
    let Ok(av) = probe.read_bs() else {
        return false;
    };
    if av != 2 {
        return false;
    }
    let Ok(head) = probe.read_array::<15>() else {
        return false;
    };
    &head == b"ACIS BinaryFile" || &head == b"ASM BinaryFile4" || &head == b"ASM BinaryFile8"
}

/// Reads an inline SAT v1 (scrambled ASCII chunks) or SAB v2 (unaligned binary) stream.
pub(crate) fn read_inline_acis(
    rec: &mut RecordStreams<'_>,
    acis_version: u16,
) -> Result<AcisPayload, BitError> {
    match acis_version {
        1 => read_sat_v1(rec),
        2 => read_sab_v2(rec),
        _ => Err(BitError::InvalidCode),
    }
}

fn read_sat_v1(rec: &mut RecordStreams<'_>) -> Result<AcisPayload, BitError> {
    let mut out = Vec::new();
    for _ in 0..MAX_SAT_BLOCKS {
        let block_len =
            usize::try_from(rec.data.read_bl()?).map_err(|_| BitError::InvalidLength)?;
        if block_len == 0 {
            return Ok(AcisPayload::SatV1(out));
        }
        if block_len > MAX_SAT_BLOCK_BYTES {
            return Err(BitError::InvalidLength);
        }
        let next_total = out
            .len()
            .checked_add(block_len)
            .ok_or(BitError::LengthOverflow)?;
        if next_total > MAX_SAT_TOTAL_BYTES {
            return Err(BitError::InvalidLength);
        }
        let chunk = rec.data.read_bytes(block_len)?;
        out.try_reserve(chunk.len())
            .map_err(|_| BitError::InvalidLength)?;
        for b in chunk {
            // Legacy DWG scrambles printable ASCII SAT bytes (33..=126) with `159 - b`.
            let plain = if (33..=126).contains(&b) {
                159_u8.checked_sub(b).ok_or(BitError::InvalidCode)?
            } else {
                b
            };
            out.push(plain);
        }
    }
    Err(BitError::InvalidLength)
}

/// Reads an unaligned binary SAB stream starting at the current bit cursor
/// through its trailing end marker without double-copying large payloads.
pub(crate) fn read_sab_v2(rec: &mut RecordStreams<'_>) -> Result<AcisPayload, BitError> {
    let start_bit = rec.data.position();
    let max_bytes = rec
        .data
        .remaining()
        .checked_div(8)
        .ok_or(BitError::LengthOverflow)?
        .min(MAX_SAB_BYTES);
    if max_bytes == 0 {
        return Err(BitError::Eof);
    }
    let (end_len, payload) = if start_bit.is_multiple_of(8) {
        let start_byte = start_bit.checked_div(8).ok_or(BitError::LengthOverflow)?;
        let end_byte = start_byte
            .checked_add(max_bytes)
            .ok_or(BitError::LengthOverflow)?;
        let slice = rec
            .raw_bytes
            .get(start_byte..end_byte)
            .ok_or(BitError::Eof)?;
        let end_len = find_sab_end(slice).ok_or(BitError::Eof)?;
        let mut out = Vec::new();
        out.try_reserve_exact(end_len)
            .map_err(|_| BitError::InvalidLength)?;
        let src = slice.get(..end_len).ok_or(BitError::Eof)?;
        out.extend_from_slice(src);
        (end_len, out)
    } else {
        let mut rest = rec.data.read_bytes(max_bytes)?;
        let end_len = find_sab_end(&rest).ok_or(BitError::Eof)?;
        rest.truncate(end_len);
        (end_len, rest)
    };
    let end_bit = start_bit
        .checked_add(end_len.checked_mul(8).ok_or(BitError::LengthOverflow)?)
        .ok_or(BitError::LengthOverflow)?;
    rec.data.seek(end_bit)?;
    Ok(AcisPayload::SabV2(payload))
}

fn find_sab_end(buf: &[u8]) -> Option<usize> {
    let mut best: Option<usize> = None;
    for marker in [SAB_END_ACIS, SAB_END_ASM, SAB_END_ACIS_DASH] {
        if let Some(pos) = memchr::memmem::find(buf, marker) {
            let end = pos.checked_add(marker.len())?;
            best = Some(best.map_or(end, |prev| prev.min(end)));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bits::BitWriter;
    use crate::dialect::DwgVersion;

    #[test]
    fn finds_all_sab_terminators_and_unscrambles_sat() {
        let mut s = b"ASM BinaryFile4payload".to_vec();
        s.extend_from_slice(SAB_END_ASM);
        s.extend_from_slice(b"trailing");
        assert_eq!(find_sab_end(&s), Some(22 + SAB_END_ASM.len()));

        let plain = b"400 0 1 0\nbody $-1\n";
        let scrambled: Vec<u8> = plain
            .iter()
            .map(|&b| if b <= 32 { b } else { 159 - b })
            .collect();
        let mut w = BitWriter::new(DwgVersion::Ac1015);
        let len_u32 = u32::try_from(scrambled.len()).unwrap();
        w.write_bl(len_u32);
        w.write_bytes(&scrambled);
        w.write_bl(0);
        let bytes = w.finish();
        let mut rec = RecordStreams {
            data: crate::bits::BitReader::new(&bytes, DwgVersion::Ac1015, 30).expect("data reader"),
            strings: None,
            handles: crate::bits::BitReader::new(&[], DwgVersion::Ac1015, 30)
                .expect("handle reader"),
            raw_bytes: &bytes,
            version: DwgVersion::Ac1015,
            codepage: 30,
            type_code: 0x26,
            type_name: "3DSOLID".to_owned(),
            is_entity: true,
            common: crate::record::CommonData::Entity(Box::default()),
        };
        let AcisPayload::SatV1(decoded) = read_sat_v1(&mut rec).unwrap() else {
            panic!("expected SatV1");
        };
        assert_eq!(decoded, plain);
    }

    #[test]
    fn reads_unaligned_sab_stream() {
        let mut sab = b"ASM BinaryFile4hdr".to_vec();
        sab.extend_from_slice(SAB_END_ASM);
        let mut w = BitWriter::new(DwgVersion::Ac1018);
        w.write_b(false); // acis_empty = 0
        w.write_b(false); // unknown = 0
        w.write_bs(2); // version = 2 (leaves bit_pos non-byte-aligned!)
        w.write_bytes(&sab);
        w.write_b(false); // wireframe = 0
        let bytes = w.finish();
        let mut rec = RecordStreams {
            data: crate::bits::BitReader::new(&bytes, DwgVersion::Ac1018, 30).expect("data reader"),
            strings: None,
            handles: crate::bits::BitReader::new(&[], DwgVersion::Ac1018, 30)
                .expect("handle reader"),
            raw_bytes: &bytes,
            version: DwgVersion::Ac1018,
            codepage: 30,
            type_code: 0x26,
            type_name: "3DSOLID".to_owned(),
            is_entity: true,
            common: crate::record::CommonData::Entity(Box::default()),
        };
        let ObjectPayload::Slice(boxed) = parse_3dsolid(&mut rec).unwrap() else {
            panic!("expected slice");
        };
        let parsed = boxed.downcast::<SolidEntityData>().unwrap();
        let AcisPayload::SabV2(got) = parsed.acis else {
            panic!("expected SabV2");
        };
        assert_eq!(got, sab);
    }
}
