// SPDX-License-Identifier: Apache-2.0
//! Object record framing (`MS` size, R2010+ handle-stream size, `BS`/`BOT` type
//! code, data/string/handle sub-streams, and common entity/object headers).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext};

use crate::bits::{BitError, BitReader, DwgColor, EedChunk};
use crate::dialect::DwgVersion;

/// Fixed object type code for `PROXY_ENTITY`.
pub(crate) const TYPE_PROXY_ENTITY: u16 = 0x1F2;
/// Fixed object type code for `PROXY_OBJECT`.
pub(crate) const TYPE_PROXY_OBJECT: u16 = 0x1F3;

/// Maximum reactor handles admitted on one object record.
// resource-cap: MAX_OBJECT_REACTORS = 2
const MAX_OBJECT_REACTORS: usize = 65_536;

/// Maximum entity preview / proxy-graphics bytes retained in memory.
// resource-cap: MAX_PREVIEW_BYTES = 2
const MAX_PREVIEW_BYTES: usize = 16 * 1024 * 1024;

/// Minimal class metadata needed to frame user-defined object types (`>= 500`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassEntry {
    pub(crate) number: u16,
    pub(crate) proxy_flags: u16,
    pub(crate) app_name: String,
    pub(crate) cpp_name: String,
    pub(crate) dxf_name: String,
    pub(crate) is_zombie: bool,
    pub(crate) item_class_id: u16,
    pub(crate) num_instances: u32,
    pub(crate) dwg_version: u32,
    pub(crate) maint_version: u32,
}

impl ClassEntry {
    pub(crate) const fn is_entity(&self) -> bool {
        self.item_class_id == TYPE_PROXY_ENTITY
    }
}

/// Common entity metadata parsed before the entity-specific body.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct CommonEntityData {
    pub(crate) handle: u64,
    pub(crate) entmode: u8,
    pub(crate) owner: Option<u64>,
    pub(crate) layer: Option<u64>,
    pub(crate) color: DwgColor,
    pub(crate) color_book_handle: Option<u64>,
    pub(crate) ltype_scale: f64,
    pub(crate) ltype_flags: u8,
    pub(crate) ltype: Option<u64>,
    pub(crate) plotstyle_flags: u8,
    pub(crate) plotstyle: Option<u64>,
    pub(crate) material_flags: u8,
    pub(crate) material: Option<u64>,
    pub(crate) shadow_flags: u8,
    pub(crate) shadow: Option<u64>,
    pub(crate) full_visualstyle: Option<u64>,
    pub(crate) face_visualstyle: Option<u64>,
    pub(crate) edge_visualstyle: Option<u64>,
    pub(crate) linewt: Option<u8>,
    pub(crate) invisible: u16,
    pub(crate) num_reactors: u32,
    pub(crate) reactors: Vec<u64>,
    pub(crate) is_xdic_missing: bool,
    pub(crate) xdic: Option<u64>,
    pub(crate) has_ds_data: bool,
    pub(crate) prev_entity: Option<u64>,
    pub(crate) next_entity: Option<u64>,
    pub(crate) preview_exists: bool,
    pub(crate) preview_bytes: usize,
    pub(crate) preview: Vec<u8>,
    pub(crate) eed: Vec<EedChunk>,
}

/// Common non-entity object metadata parsed before the object-specific body.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct CommonObjectData {
    pub(crate) handle: u64,
    pub(crate) owner: Option<u64>,
    pub(crate) num_reactors: u32,
    pub(crate) reactors: Vec<u64>,
    pub(crate) is_xdic_missing: bool,
    pub(crate) xdic: Option<u64>,
    pub(crate) has_ds_data: bool,
    pub(crate) eed: Vec<EedChunk>,
}

/// Common record header for either an entity or a non-entity object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CommonData {
    Entity(Box<CommonEntityData>),
    Object(Box<CommonObjectData>),
}

impl CommonData {
    pub(crate) fn handle(&self) -> u64 {
        match self {
            Self::Entity(e) => e.handle,
            Self::Object(o) => o.handle,
        }
    }

    pub(crate) fn owner(&self) -> Option<u64> {
        match self {
            Self::Entity(e) => e.owner,
            Self::Object(o) => o.owner,
        }
    }

    pub(crate) fn reactors(&self) -> &[u64] {
        match self {
            Self::Entity(e) => &e.reactors,
            Self::Object(o) => &o.reactors,
        }
    }

    pub(crate) fn xdic(&self) -> Option<u64> {
        match self {
            Self::Entity(e) => e.xdic,
            Self::Object(o) => o.xdic,
        }
    }

    #[cfg(test)]
    pub(crate) fn is_entity(&self) -> bool {
        matches!(self, Self::Entity(_))
    }

    pub(crate) fn layer(&self) -> Option<u64> {
        match self {
            Self::Entity(e) => e.layer,
            Self::Object(_) => None,
        }
    }
}

/// Outcome returned by [`RecordStreams::finish`] reporting bit consumption.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RecordConsumption {
    /// Unread bits remaining in the data stream.
    pub(crate) data: usize,
    /// Unread bits remaining in the R2007+ string stream.
    pub(crate) strings: usize,
    /// Unread bits remaining in the handle stream.
    pub(crate) handles: usize,
}

impl RecordConsumption {
    /// True when data, strings, and handle streams are consumed (allowing byte
    /// padding up to 7 bits in the handle and data streams).
    pub(crate) const fn is_clean(self) -> bool {
        self.data <= 7 && self.strings == 0 && self.handles <= 7
    }

    /// True when every stream reached its exact end bit.
    #[cfg(test)]
    pub(crate) const fn is_exact(self) -> bool {
        self.data == 0 && self.strings == 0 && self.handles == 0
    }
}

/// Framed object record exposing data, string (R2007+), and handle sub-streams.
#[derive(Debug)]
pub(crate) struct RecordStreams<'a> {
    pub(crate) data: BitReader<'a>,
    pub(crate) strings: Option<BitReader<'a>>,
    pub(crate) handles: BitReader<'a>,
    pub(crate) raw_bytes: &'a [u8],
    pub(crate) version: DwgVersion,
    pub(crate) codepage: u16,
    pub(crate) type_code: u16,
    pub(crate) type_name: String,
    pub(crate) is_entity: bool,
    pub(crate) common: CommonData,
}

impl RecordStreams<'_> {
    /// Reads a version-dependent string from `strings` (R2007+) or `data`.
    pub(crate) fn read_string(&mut self) -> Result<String, BitError> {
        if self.version.is_at_least_r2007() {
            let sr = self.strings.as_mut().ok_or(BitError::Eof)?;
            sr.read_tu()
        } else {
            self.data.read_tv()
        }
    }

    /// Reads and resolves a handle reference relative to this record's handle.
    pub(crate) fn read_handle(&mut self) -> Result<u64, BitError> {
        let raw = self.handles.read_h()?;
        Ok(raw.resolve(self.common.handle()))
    }

    /// Reads a `CMC` color using the record's string stream on R2007+.
    pub(crate) fn read_cmc(&mut self) -> Result<DwgColor, BitError> {
        self.data.read_cmc(self.strings.as_mut())
    }

    /// Reports remaining unconsumed bits in all three sub-streams.
    pub(crate) fn finish(&self) -> RecordConsumption {
        RecordConsumption {
            data: self.data.remaining(),
            strings: self.strings.map_or(0, |s| s.remaining()),
            handles: self.handles.remaining(),
        }
    }
}

/// Frames one object record at byte `offset` in `objects_bytes`, reading its
/// length, type code, sub-stream bounds, handle, EED, and common header.
pub(crate) fn frame_object_record<'a>(
    ctx: &DecodeContext<'_>,
    objects_bytes: &'a [u8],
    offset: usize,
    version: DwgVersion,
    codepage: u16,
    classes: &[ClassEntry],
    class_index: &std::collections::HashMap<u16, usize>,
) -> Result<RecordStreams<'a>, BitError> {
    let start_bit = offset.checked_mul(8).ok_or(BitError::LengthOverflow)?;
    let mut outer = BitReader::window(
        objects_bytes,
        start_bit,
        objects_bytes
            .len()
            .checked_mul(8)
            .ok_or(BitError::LengthOverflow)?,
        version,
        codepage,
    )?;
    let size_u32 = outer.read_ms()?;
    let size = index_from_u32(size_u32);
    let mut handle_stream_bits: u64 = 0;
    if version.is_at_least_r2010() {
        handle_stream_bits = outer.read_umc()?;
    }
    let rec_start = outer.position() >> 3;
    let rec_end = rec_start
        .checked_add(size)
        .ok_or(BitError::LengthOverflow)?;
    let raw_bytes = objects_bytes.get(rec_start..rec_end).ok_or(BitError::Eof)?;
    let total_bits = size.checked_mul(8).ok_or(BitError::LengthOverflow)?;
    let total_bits_u64 = u64::try_from(total_bits).map_err(|_| BitError::LengthOverflow)?;

    let mut data = BitReader::new(raw_bytes, version, codepage)?;
    let type_code = data.read_object_type()?;
    let (type_name, is_entity) = resolve_type_info(type_code, classes, class_index);

    let mut bitsize: usize = total_bits;
    if version.is_at_least_r2010() {
        if handle_stream_bits > total_bits_u64 {
            return Err(BitError::InvalidLength);
        }
        let h_bits = usize::try_from(handle_stream_bits).map_err(|_| BitError::LengthOverflow)?;
        bitsize = total_bits
            .checked_sub(h_bits)
            .ok_or(BitError::InvalidLength)?;
    } else if version.is_at_least_r2000() {
        let bs = data.read_rl()?;
        bitsize = index_from_u32(bs);
        if bitsize > total_bits {
            return Err(BitError::InvalidLength);
        }
    }

    let (_, str_bounds) =
        if version.is_at_least_r2007() && (type_code >= 500 || fixed_type_has_strings(type_code)) {
            open_string_stream(raw_bytes, bitsize, version, codepage)?
        } else {
            (false, None)
        };

    let obj_handle_raw = data.read_h()?;
    let obj_handle = obj_handle_raw.value;
    if obj_handle == 0 || obj_handle_raw.size == 0 {
        return Err(BitError::InvalidHandle);
    }
    let eed = data.read_eed(size)?;

    let mut data_end = bitsize;
    if let Some((str_start, _)) = str_bounds {
        data_end = str_start;
    }

    let mut strings = match str_bounds {
        Some((s, e)) => Some(BitReader::window(raw_bytes, s, e, version, codepage)?),
        None => None,
    };
    let mut handles = BitReader::window(raw_bytes, bitsize, total_bits, version, codepage)?;

    let common = if is_entity {
        let preview_exists = data.read_b()?;
        let mut preview_bytes = 0_usize;
        let mut preview = Vec::new();
        if preview_exists {
            let p_len = data.read_preview_size()?;
            if p_len > size {
                return Err(BitError::InvalidLength);
            }
            if p_len <= MAX_PREVIEW_BYTES {
                if ctx
                    .retain_bytes(u64_from_index(p_len), "dwg entity preview")
                    .is_err()
                {
                    return Err(BitError::InvalidLength);
                }
                preview = data.read_bytes(p_len)?;
            } else {
                data.skip_bits(p_len.checked_mul(8).ok_or(BitError::LengthOverflow)?)?;
            }
            preview_bytes = p_len;
        }
        if !version.is_at_least_r2000() {
            let bs = index_from_u32(data.read_rl()?);
            if bs > total_bits {
                return Err(BitError::InvalidLength);
            }
            bitsize = bs;
            data_end = bitsize;
            handles = BitReader::window(raw_bytes, bitsize, total_bits, version, codepage)?;
        }
        let entmode = data.read_bb()?;
        let num_reactors = data.read_bl()?;
        let reactors_len = index_from_u32(num_reactors);
        if reactors_len > MAX_OBJECT_REACTORS {
            return Err(BitError::InvalidLength);
        }
        let is_bylayer_lt = if version.is_at_least_r2000() {
            false
        } else {
            data.read_b()?
        };
        let is_xdic_missing = if version.is_at_least_r2004() {
            data.read_b()?
        } else {
            false
        };
        let nolinks = if version.is_at_least_r2004() {
            true
        } else {
            data.read_b()?
        };
        let has_ds_data = if version.is_at_least_r2013() {
            data.read_b()?
        } else {
            false
        };
        let color = if version.is_at_least_r2004() {
            data.read_enc(strings.as_mut())?
        } else {
            data.read_cmc(strings.as_mut())?
        };
        let ltype_scale = data.read_bd()?;
        let mut ltype_flags = if is_bylayer_lt { 0_u8 } else { 3_u8 };
        let mut plotstyle_flags = 0_u8;
        let mut material_flags = 0_u8;
        let mut shadow_flags = 0_u8;
        if version.is_at_least_r2000() {
            ltype_flags = data.read_bb()?;
            if !version.is_at_least_r2007() {
                plotstyle_flags = data.read_bb()?;
            }
        }
        if version.is_at_least_r2007() {
            material_flags = data.read_bb()?;
            plotstyle_flags = data.read_bb()?;
            shadow_flags = data.read_rc()?;
        }
        let (has_fvs, has_facevs, has_evs) = if version.is_at_least_r2010() {
            (data.read_b()?, data.read_b()?, data.read_b()?)
        } else {
            (false, false, false)
        };
        let invisible = data.read_bs()?;
        let linewt = if version.is_at_least_r2000() {
            Some(data.read_rc()?)
        } else {
            None
        };

        let owner = if entmode == 0 {
            let h = handles.read_h()?.resolve(obj_handle);
            (h != 0).then_some(h)
        } else {
            None
        };
        let mut reactors = Vec::new();
        for _ in 0..reactors_len {
            reactors.push(handles.read_h()?.resolve(obj_handle));
        }
        let xdic = if is_xdic_missing {
            None
        } else {
            let h = handles.read_h()?.resolve(obj_handle);
            (h != 0).then_some(h)
        };
        let (layer, ltype, prev_entity, next_entity, color_book_handle) =
            if version.is_at_least_r2000() {
                let (prev, next) = if !version.is_at_least_r2004() && !nolinks {
                    (
                        Some(handles.read_h()?.resolve(obj_handle)),
                        Some(handles.read_h()?.resolve(obj_handle)),
                    )
                } else {
                    (None, None)
                };
                let cb = if version.is_at_least_r2004() && (color.flag & 0x40) != 0 {
                    Some(handles.read_h()?.resolve(obj_handle))
                } else {
                    None
                };
                let lay = Some(handles.read_h()?.resolve(obj_handle));
                let lt = if ltype_flags == 3 {
                    Some(handles.read_h()?.resolve(obj_handle))
                } else {
                    None
                };
                (lay, lt, prev, next, cb)
            } else {
                let lay = Some(handles.read_h()?.resolve(obj_handle));
                let lt = if is_bylayer_lt {
                    None
                } else {
                    Some(handles.read_h()?.resolve(obj_handle))
                };
                let (prev, next) = if nolinks {
                    (None, None)
                } else {
                    (
                        Some(handles.read_h()?.resolve(obj_handle)),
                        Some(handles.read_h()?.resolve(obj_handle)),
                    )
                };
                (lay, lt, prev, next, None)
            };
        let (material, shadow) = if version.is_at_least_r2007() {
            let mat = if material_flags == 3 {
                Some(handles.read_h()?.resolve(obj_handle))
            } else {
                None
            };
            let sh = if shadow_flags == 3 {
                Some(handles.read_h()?.resolve(obj_handle))
            } else {
                None
            };
            (mat, sh)
        } else {
            (None, None)
        };
        let plotstyle = if version.is_at_least_r2000() && plotstyle_flags == 3 {
            Some(handles.read_h()?.resolve(obj_handle))
        } else {
            None
        };
        let (full_visualstyle, face_visualstyle, edge_visualstyle) = if version.is_at_least_r2010()
        {
            (
                has_fvs
                    .then(|| handles.read_h().map(|h| h.resolve(obj_handle)))
                    .transpose()?,
                has_facevs
                    .then(|| handles.read_h().map(|h| h.resolve(obj_handle)))
                    .transpose()?,
                has_evs
                    .then(|| handles.read_h().map(|h| h.resolve(obj_handle)))
                    .transpose()?,
            )
        } else {
            (None, None, None)
        };

        CommonData::Entity(Box::new(CommonEntityData {
            handle: obj_handle,
            entmode,
            owner,
            layer,
            color,
            color_book_handle,
            ltype_scale,
            ltype_flags,
            ltype,
            plotstyle_flags,
            plotstyle,
            material_flags,
            material,
            shadow_flags,
            shadow,
            full_visualstyle,
            face_visualstyle,
            edge_visualstyle,
            linewt,
            invisible,
            num_reactors,
            reactors,
            is_xdic_missing,
            xdic,
            has_ds_data,
            prev_entity,
            next_entity,
            preview_exists,
            preview_bytes,
            preview,
            eed,
        }))
    } else {
        if !version.is_at_least_r2000() {
            let bs = index_from_u32(data.read_rl()?);
            if bs > total_bits {
                return Err(BitError::InvalidLength);
            }
            bitsize = bs;
            data_end = bitsize;
            handles = BitReader::window(raw_bytes, bitsize, total_bits, version, codepage)?;
        }
        let num_reactors = data.read_bl()?;
        let reactors_len = index_from_u32(num_reactors);
        if reactors_len > MAX_OBJECT_REACTORS {
            return Err(BitError::InvalidLength);
        }
        let is_xdic_missing = if version.is_at_least_r2004() {
            data.read_b()?
        } else {
            false
        };
        let has_ds_data = if version.is_at_least_r2013() {
            data.read_b()?
        } else {
            false
        };
        let (owner, reactors, xdic) = if is_control_fixed_type(type_code) {
            (None, Vec::new(), None)
        } else {
            let own_raw = handles.read_h()?.resolve(obj_handle);
            let own = (own_raw != 0).then_some(own_raw);
            let mut reacts = Vec::new();
            for _ in 0..reactors_len {
                reacts.push(handles.read_h()?.resolve(obj_handle));
            }
            let xd = if is_xdic_missing {
                None
            } else {
                let h = handles.read_h()?.resolve(obj_handle);
                (h != 0).then_some(h)
            };
            (own, reacts, xd)
        };
        CommonData::Object(Box::new(CommonObjectData {
            handle: obj_handle,
            owner,
            num_reactors,
            reactors,
            is_xdic_missing,
            xdic,
            has_ds_data,
            eed,
        }))
    };

    let data_pos = data.position();
    let clamped_end = data_end.max(data_pos).min(total_bits);
    let bounded_data = BitReader::window(raw_bytes, data_pos, clamped_end, version, codepage)?;

    Ok(RecordStreams {
        data: bounded_data,
        strings,
        handles,
        raw_bytes,
        version,
        codepage,
        type_code,
        type_name,
        is_entity,
        common,
    })
}

/// Opens the trailing R2007+ string stream of a record or section ending at `end_bit`.
pub(crate) fn open_string_stream(
    bytes: &[u8],
    end_bit: usize,
    version: DwgVersion,
    codepage: u16,
) -> Result<(bool, Option<(usize, usize)>), BitError> {
    if end_bit == 0 {
        return Ok((false, None));
    }
    let flag_start = end_bit.checked_sub(1).ok_or(BitError::InvalidLength)?;
    let mut flag_r = BitReader::window(bytes, flag_start, end_bit, version, codepage)?;
    if !flag_r.read_b()? {
        return Ok((false, None));
    }
    let mut pos = end_bit.checked_sub(17).ok_or(BitError::InvalidLength)?;
    let mut sz_r = BitReader::window(bytes, pos, flag_start, version, codepage)?;
    let mut data_size = u32::from(sz_r.read_rs()?);
    if (data_size & 0x8000) != 0 {
        pos = pos.checked_sub(16).ok_or(BitError::InvalidLength)?;
        data_size &= 0x7FFF;
        let hi_end = pos.checked_add(16).ok_or(BitError::LengthOverflow)?;
        let mut hi_r = BitReader::window(bytes, pos, hi_end, version, codepage)?;
        data_size |= u32::from(hi_r.read_rs()?) << 15;
    }
    let data_bits = index_from_u32(data_size);
    let data_start = pos.checked_sub(data_bits).ok_or(BitError::InvalidLength)?;
    Ok((true, Some((data_start, pos))))
}

/// Resolves a fixed or class-table object type code into `(name, is_entity)`.
pub(crate) fn resolve_type_info(
    type_code: u16,
    classes: &[ClassEntry],
    class_index: &std::collections::HashMap<u16, usize>,
) -> (String, bool) {
    if let Some(name) = fixed_type_name(type_code) {
        return (name.to_owned(), is_entity_fixed_type(type_code));
    }
    if let Some(cls) = class_index
        .get(&type_code)
        .and_then(|&idx| classes.get(idx))
    {
        let name = if !cls.dxf_name.is_empty() {
            cls.dxf_name.clone()
        } else if !cls.cpp_name.is_empty() {
            cls.cpp_name.clone()
        } else {
            format!("CLASS_{type_code}")
        };
        return (name, cls.is_entity());
    }
    (format!("UNKNOWN_{type_code}"), false)
}

/// Returns the fixed DWG object type name for `type_code`, if defined.
pub(crate) const fn fixed_type_name(type_code: u16) -> Option<&'static str> {
    Some(match type_code {
        0x00 => "UNUSED",
        0x01 => "TEXT",
        0x02 => "ATTRIB",
        0x03 => "ATTDEF",
        0x04 => "BLOCK",
        0x05 => "ENDBLK",
        0x06 => "SEQEND",
        0x07 => "INSERT",
        0x08 => "MINSERT",
        0x0A => "VERTEX_2D",
        0x0B => "VERTEX_3D",
        0x0C => "VERTEX_MESH",
        0x0D => "VERTEX_PFACE",
        0x0E => "VERTEX_PFACE_FACE",
        0x0F => "POLYLINE_2D",
        0x10 => "POLYLINE_3D",
        0x11 => "ARC",
        0x12 => "CIRCLE",
        0x13 => "LINE",
        0x14 => "DIMENSION_ORDINATE",
        0x15 => "DIMENSION_LINEAR",
        0x16 => "DIMENSION_ALIGNED",
        0x17 => "DIMENSION_ANG3PT",
        0x18 => "DIMENSION_ANG2LN",
        0x19 => "DIMENSION_RADIUS",
        0x1A => "DIMENSION_DIAMETER",
        0x1B => "POINT",
        0x1C => "3DFACE",
        0x1D => "POLYLINE_PFACE",
        0x1E => "POLYLINE_MESH",
        0x1F => "SOLID",
        0x20 => "TRACE",
        0x21 => "SHAPE",
        0x22 => "VIEWPORT",
        0x23 => "ELLIPSE",
        0x24 => "SPLINE",
        0x25 => "REGION",
        0x26 => "3DSOLID",
        0x27 => "BODY",
        0x28 => "RAY",
        0x29 => "XLINE",
        0x2A => "DICTIONARY",
        0x2B => "OLEFRAME",
        0x2C => "MTEXT",
        0x2D => "LEADER",
        0x2E => "TOLERANCE",
        0x2F => "MLINE",
        0x30 => "BLOCK_CONTROL",
        0x31 => "BLOCK_HEADER",
        0x32 => "LAYER_CONTROL",
        0x33 => "LAYER",
        0x34 => "STYLE_CONTROL",
        0x35 => "STYLE",
        0x38 => "LTYPE_CONTROL",
        0x39 => "LTYPE",
        0x3C => "VIEW_CONTROL",
        0x3D => "VIEW",
        0x3E => "UCS_CONTROL",
        0x3F => "UCS",
        0x40 => "VPORT_CONTROL",
        0x41 => "VPORT",
        0x42 => "APPID_CONTROL",
        0x43 => "APPID",
        0x44 => "DIMSTYLE_CONTROL",
        0x45 => "DIMSTYLE",
        0x46 => "VX_CONTROL",
        0x47 => "VX_TABLE_RECORD",
        0x48 => "GROUP",
        0x49 => "MLINESTYLE",
        0x4A => "OLE2FRAME",
        0x4B => "DUMMY",
        0x4C => "LONG_TRANSACTION",
        0x4D => "LWPOLYLINE",
        0x4E => "HATCH",
        0x4F => "XRECORD",
        0x50 => "PLACEHOLDER",
        0x51 => "VBA_PROJECT",
        0x52 => "LAYOUT",
        TYPE_PROXY_ENTITY => "PROXY_ENTITY",
        TYPE_PROXY_OBJECT => "PROXY_OBJECT",
        _ => return None,
    })
}

/// True when `type_code` is a fixed entity type.
pub(crate) const fn is_entity_fixed_type(type_code: u16) -> bool {
    matches!(
        type_code,
        0x01..=0x29 | 0x2B..=0x2F | 0x4A | 0x4D | 0x4E | TYPE_PROXY_ENTITY
    )
}

/// True when `type_code` is one of the ten fixed table control objects.
pub(crate) const fn is_control_fixed_type(type_code: u16) -> bool {
    matches!(
        type_code,
        0x30 | 0x32 | 0x34 | 0x38 | 0x3C | 0x3E | 0x40 | 0x42 | 0x44 | 0x46
    )
}

/// True when a fixed object type carries a trailing R2007+ string stream flag.
pub(crate) const fn fixed_type_has_strings(type_code: u16) -> bool {
    !matches!(
        type_code,
        0x05 | 0x06
            | 0x07
            | 0x08
            | 0x0A..=0x13
            | 0x1B..=0x21
            | 0x23
            | 0x24
            | 0x28
            | 0x29
            | 0x2F
            | 0x30
            | 0x32
            | 0x34
            | 0x38
            | 0x3C
            | 0x3E
            | 0x40
            | 0x42
            | 0x44
            | 0x46
            | 0x4B
            | 0x4C
            | 0x4D
            | 0x50
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bits::BitWriter;

    #[test]
    fn record_stream_helpers_report_metadata_and_exact_consumption() {
        let mut w = BitWriter::new(DwgVersion::Ac1018);
        w.write_bs(0x50); // PLACEHOLDER
        let body_start = w.bit_len();
        let mut body = BitWriter::new(DwgVersion::Ac1018);
        body.write_h(0x0, 0x10);
        body.write_bs(0); // EED
        body.write_bl(0); // num_reactors
        body.write_b(true); // is_xdic_missing
        let body_bits = body.bit_len();
        let bitsize = u32::try_from(body_start + 32 + body_bits).unwrap();
        w.write_rl(bitsize);
        let body_bytes = body.finish();
        for i in 0..body_bits {
            w.write_b(((body_bytes[i >> 3] >> (7 - (i & 7))) & 1) != 0);
        }
        w.write_h(0x4, 0x0); // owner (consumed by frame_object_record)
        w.write_h(0x5, 0x7); // extra trailing handle for read_raw_handle
        w.write_align_byte();
        let raw = w.finish();

        let mut framed = BitWriter::new(DwgVersion::Ac1018);
        framed.write_ms(u32::try_from(raw.len()).unwrap());
        framed.write_bytes(&raw);
        let buf = framed.finish();

        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &buf,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .unwrap();
        let mut rec = frame_object_record(
            &ctx,
            &buf,
            0,
            DwgVersion::Ac1018,
            30,
            &[],
            &std::collections::HashMap::new(),
        )
        .unwrap();
        assert_eq!(rec.codepage, 30);
        assert!(rec.strings.is_none());
        assert!(!rec.common.is_entity());
        assert!(rec.read_cmc().is_err());
        assert!(!rec.finish().is_exact());
        ctx.finish_session().unwrap();
    }
}
