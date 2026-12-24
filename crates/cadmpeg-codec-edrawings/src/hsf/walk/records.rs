// SPDX-License-Identifier: Apache-2.0
//! Record operand parsers for [`Walker`].

use cadmpeg_core::decode::View;
use cadmpeg_ir::unknown::part::Cause;

use super::{
    AxisQuantization, Faces, Grid, Heuristics, Image, Material, MaterialValue, NamedStyle, Normals,
    Points, PolyPolyline, Record, RenderingOptions, Shell, TextFont, TextRegion, Texture, UserData,
    UserDataKind, ViewCamera, WalkError, Walker, F32_BYTES, MAX_COLOUR_MAP_ENTRIES,
    MAX_IMAGE_PIXELS, MAX_RECORD_ITEMS, MAX_SHELL_VERTICES, MAX_TRAILER_BITMAPS, NONNEG_MAX,
    POINT_BYTES, PRECISION_BYTE_VERSION,
};

/// Marker byte of the application user-data envelope (`[`).
const USER_DATA_MARKER: u8 = 0xbe;
/// Declared length carried by the terminal user-data envelope.
const TRAILER_DECLARED_LEN: u32 = 9;
/// Size of one DIB bitmap carrier inside a terminal bitmap envelope.
const BITMAP_CARRIER_LEN: u32 = 96;
/// Size of the `BITMAPINFOHEADER` prefix inside a bitmap carrier.
const DIB_HEADER_LEN: u32 = 40;
/// Maximum bitmap width or height accepted in a terminal envelope.
// resource-cap: MAX_BITMAP_DIM = 2
const MAX_BITMAP_DIM: u32 = 4096;
/// Maximum parameter width accepted on shell or grid attributes.
// resource-cap: MAX_PARAMETER_WIDTH = 2
const MAX_PARAMETER_WIDTH: u8 = 128;
/// Supported second-word mask bits on `R` rendering options records.
const RENDER_HIGH_ALLOWED: u32 = 2
    | 4
    | 0x10
    | 0x20
    | 0x40
    | 0x80
    | 0x100
    | 0x400
    | 0x800
    | 0x1000
    | 0x2000
    | 0x4000
    | 0x8000
    | 0x1_0000
    | 0x2_0000
    | 0x8_0000
    | 0x100_0000
    | 0x400_0000
    | 0x800_0000
    | 0x1000_0000
    | 0x8000_0000;
/// Supported third-word mask bits on `R` rendering options records.
const RENDER_MORE_ALLOWED: u32 = 2 | 4 | 0x100 | 0x200;

/// Returns the byte length of packed quantized values.
///
/// Legacy 8-bit XYZ triplets pack to bytes; all other widths pack to 32-bit words.
fn packed_length(count: u32, width: u8, bits: u8) -> u64 {
    let values = u64::from(count) * u64::from(width);
    if width == 3 && bits == 8 {
        values
    } else {
        (values * u64::from(bits)).div_ceil(32) * 4
    }
}

/// Returns whether a semicolon-terminated revision history ends with `revision`.
fn revision_history_matches(text: &[u8], revision: u32) -> bool {
    let text = text.strip_prefix(b"<none>").unwrap_or(text);
    let Some(body) = text.strip_suffix(b";") else {
        return false;
    };
    if body.is_empty() || body.len() > 128 {
        return false;
    }
    let mut last = None;
    for part in body.split(|&b| b == b';') {
        if part.is_empty() || part.len() > 10 || !part.iter().all(u8::is_ascii_digit) {
            return false;
        }
        last = std::str::from_utf8(part)
            .ok()
            .and_then(|s| s.parse::<u32>().ok());
        if last.is_none() {
            return false;
        }
    }
    last == Some(revision)
}

impl<'a> Walker<'a> {
    pub(super) fn rgb8(&mut self) -> Result<[u8; 3], WalkError> {
        match self.take(3)? {
            [r, g, b] => Ok([*r, *g, *b]),
            _ => self.fail("record is truncated"),
        }
    }

    pub(super) fn user_data(&mut self) -> Result<Record<'a>, WalkError> {
        if self.mark == 0 {
            self.first_user_data()
        } else {
            self.last_user_data()
        }
    }

    fn first_user_data(&mut self) -> Result<Record<'a>, WalkError> {
        let declared_length = self.u32()?;
        let payload_start = self.view.read_len();
        let marker = self.u8()?;
        if marker != USER_DATA_MARKER {
            return self.undecoded_flag(u32::from(marker), "unsupported user data header marker");
        }
        for _ in 0..4 {
            self.pstr()?;
        }
        let flag0 = self.u8()?;
        if flag0 > 1 {
            return self.undecoded_flag(u32::from(flag0), "unsupported user data header flag");
        }
        self.skip(64)?;
        let revision = self.u32()?;
        let tail_len = match revision {
            17 => None,
            22 => Some(4),
            26 => Some(12),
            33 | 35 | 39 | 41 | 43..=51 => Some(48),
            _ => {
                return self.undecoded_flag(revision, "unsupported user data header revision");
            }
        };
        let flag1 = self.u8()?;
        if flag1 > 1 {
            return self.undecoded_flag(u32::from(flag1), "unsupported user data header flag");
        }
        self.skip(16)?;
        let include_path = self.pstr()?;
        let blob0 = self.u8()?;
        if !matches!(blob0, 16 | 24) {
            return self.undecoded_flag(u32::from(blob0), "unsupported user data blob size");
        }
        self.skip(usize::from(blob0))?;
        let blob1 = self.u8()?;
        if blob1 != 16 {
            return self.undecoded_flag(u32::from(blob1), "unsupported user data blob size");
        }
        self.skip(usize::from(blob1))?;
        self.pstr()?;
        self.skip(2)?;
        let revision_text = self.pstr()?;
        if !revision_history_matches(revision_text, revision) {
            return self.fail_flag(revision, "user data revision integer and history disagree");
        }
        if let Some(tail) = tail_len {
            self.skip(1)?;
            let blob2 = self.u8()?;
            if !matches!(blob2, 16 | 24) {
                return self.undecoded_flag(u32::from(blob2), "unsupported user data blob size");
            }
            self.skip(usize::from(blob2))?;
            self.skip(tail)?;
        }
        let payload = self.slice_from(payload_start);
        let Ok(payload_len) = u32::try_from(payload.len()) else {
            return self.fail("user data payload overflows u32");
        };
        let deficit = match tail_len {
            None => u32::from(include_path.is_empty()),
            Some(_) => 1 + u32::from(include_path.is_empty()),
        };
        let short_by = payload_len.checked_sub(declared_length);
        let flagged =
            (tail_len.is_some() && flag0 == 1 && !include_path.is_empty()).then_some(deficit + 3);
        if short_by != Some(deficit) && (flagged.is_none() || short_by != flagged) {
            return self.fail_flag(
                declared_length,
                "user data header length accounting mismatch",
            );
        }
        if self.u8()? != b']' {
            return self.fail("user data header is missing closing bracket");
        }
        Ok(Record::UserData(UserData {
            kind: UserDataKind::Header {
                revision,
                include_path,
            },
            declared_length,
            payload,
        }))
    }

    fn last_user_data(&mut self) -> Result<Record<'a>, WalkError> {
        let declared_length = self.u32()?;
        let payload_start = self.view.read_len();
        let marker = self.u8()?;
        if marker != USER_DATA_MARKER {
            return self.undecoded_flag(u32::from(marker), "unsupported user data trailer marker");
        }
        if declared_length != TRAILER_DECLARED_LEN {
            return self.undecoded_flag(declared_length, "unsupported user data trailer length");
        }
        let revision = self.u32()?;
        let zeros = if matches!(revision, 17 | 22 | 26) {
            8
        } else {
            12
        };
        let rest = self.view.unread();
        if rest.len() >= zeros + 2
            && rest.get(zeros..zeros + 2) == Some(b"]z".as_slice())
            && rest.get(..zeros).is_some_and(|t| t.iter().all(|&b| b == 0))
        {
            self.skip(zeros)?;
            let payload = self.slice_from(payload_start);
            if self.u8()? != b']' {
                return self.fail("user data trailer is missing closing bracket");
            }
            return Ok(Record::UserData(UserData {
                kind: UserDataKind::Trailer {
                    revision,
                    bitmap_count: 0,
                },
                declared_length,
                payload,
            }));
        }
        if revision < 45 {
            return self.undecoded_flag(revision, "unsupported user data trailer layout");
        }
        let reserved = self.u32()?;
        if reserved != 0 {
            return self.undecoded_flag(reserved, "unsupported user data bitmap trailer flag");
        }
        let count = self.u32()?;
        if count == 0 || count > MAX_TRAILER_BITMAPS {
            return self.undecoded_flag(count, "unsupported user data bitmap count");
        }
        for _ in 0..count {
            let carrier_len = self.u32()?;
            if carrier_len != BITMAP_CARRIER_LEN {
                return self.undecoded_flag(carrier_len, "unsupported user data bitmap carrier");
            }
            let carrier = self.take(96)?;
            let (Some(header_len), Some(width_raw), Some(height_raw), Some(planes), Some(bpp)) = (
                View::u32_le_at(carrier, 32),
                View::u32_le_at(carrier, 36),
                View::u32_le_at(carrier, 40),
                View::u16_le_at(carrier, 44),
                View::u16_le_at(carrier, 46),
            ) else {
                return self.fail("user data bitmap carrier is truncated");
            };
            let height_abs = height_raw.cast_signed().unsigned_abs();
            let compression = View::u32_le_at(carrier, 48);
            let declared_bytes = View::u32_le_at(carrier, 52);
            let colours_used = View::u32_le_at(carrier, 64);
            if header_len != DIB_HEADER_LEN
                || !(1..=MAX_BITMAP_DIM).contains(&width_raw)
                || height_abs == 0
                || height_abs > MAX_BITMAP_DIM
                || planes != 1
                || bpp != 24
                || compression != Some(0)
                || colours_used != Some(0)
            {
                return self.undecoded_flag(header_len, "unsupported user data bitmap DIB header");
            }
            let Some(expected) = width_raw
                .checked_mul(24)
                .map(|bits| bits.div_ceil(32))
                .and_then(|words| words.checked_mul(4))
                .and_then(|stride| stride.checked_mul(height_abs))
            else {
                return self.fail("user data bitmap size overflows");
            };
            let pixel_len = self.u32()?;
            if pixel_len != expected || declared_bytes != Some(expected) {
                return self.fail_flag(pixel_len, "user data bitmap length mismatch");
            }
            let pixel_bytes = usize::try_from(pixel_len)
                .map_err(|_| self.fail_msg("length exceeds the address space"))?;
            self.skip(pixel_bytes)?;
        }
        let trailing = self.u32()?;
        if trailing != 0 {
            return self.undecoded_flag(trailing, "unsupported user data bitmap suffix");
        }
        let payload = self.slice_from(payload_start);
        if self.u8()? != b']' {
            return self.fail("user data bitmap trailer is missing closing bracket");
        }
        Ok(Record::UserData(UserData {
            kind: UserDataKind::Trailer {
                revision,
                bitmap_count: count,
            },
            declared_length,
            payload,
        }))
    }

    pub(super) fn bounds(&mut self, is_info: bool) -> Result<Record<'a>, WalkError> {
        self.precision_byte("unsupported bounds precision")?;
        let kind = self.u8()?;
        let length = match kind {
            0 => 24,
            1 => 16,
            _ => return self.undecoded_flag(u32::from(kind), "unsupported bounds kind"),
        };
        Ok(Record::Bounds {
            is_info,
            kind,
            payload: self.take(length)?,
        })
    }

    pub(super) fn view_camera(&mut self, named: bool) -> Result<Record<'a>, WalkError> {
        self.precision_byte("unsupported camera precision")?;
        let projection = self.u8()?;
        if projection & !0x1f != 0 {
            return self
                .undecoded_flag(u32::from(projection), "unsupported camera projection bits");
        }
        if projection & 0x10 != 0 && self.version() <= (10, 0) {
            return self.undecoded_flag(
                u32::from(projection),
                "unsupported near-limit camera field for stream version",
            );
        }
        let count = 11 + usize::try_from((projection & 0x1c).count_ones()).unwrap_or(0);
        let values = self.take(count * F32_BYTES)?;
        let name = if named { Some(self.pstr()?) } else { None };
        Ok(Record::ViewCamera(ViewCamera {
            projection,
            values,
            name,
        }))
    }

    pub(super) fn condition(&mut self) -> Result<Record<'a>, WalkError> {
        if self.version() < (11, 50) {
            return self.undecoded("conditions require stream version 11.50 or later");
        }
        let length = match self.u8()? {
            254 => usize::from(self.u16()?),
            255 => self.len32()?,
            n => usize::from(n),
        };
        Ok(Record::Condition(self.take(length)?))
    }

    pub(super) fn user_index(&mut self) -> Result<Record<'a>, WalkError> {
        let count = self.nonneg_u32()?;
        if count > MAX_RECORD_ITEMS {
            return self.undecoded_flag(count, "user index count exceeds cap");
        }
        let indices = self.take_array(count, F32_BYTES)?;
        let values = self.take_array(count, F32_BYTES)?;
        Ok(Record::UserIndex {
            count,
            indices,
            values,
        })
    }

    pub(super) fn user_index_data(&mut self) -> Result<Record<'a>, WalkError> {
        let count = self.nonneg_u32()?;
        if count > MAX_RECORD_ITEMS {
            return self.undecoded_flag(count, "user index data count exceeds cap");
        }
        let start = self.view.read_len();
        for _ in 0..count {
            self.skip(F32_BYTES)?;
            let size = self.len32()?;
            self.skip(size)?;
        }
        Ok(Record::UserIndexData {
            count,
            entries: self.slice_from(start),
        })
    }

    pub(super) fn color_mask(&mut self, opaque: bool) -> Result<u32, WalkError> {
        let mut mask = u32::from(self.u8()?);
        for (flag, shift) in [(0x80_u32, 8), (0x8000, 16), (0x0080_0000, 24)] {
            if mask & flag != 0 {
                mask |= u32::from(self.u8()?) << shift;
            }
        }
        let extra = match (opaque, self.version() >= (19, 10)) {
            (true, true) => 0x0600_0000,
            (false, true) => 0x0200_0000,
            _ => 0,
        };
        if mask & !(0x017f_7f7f | 0x0080_8080 | extra) != 0 {
            return self.undecoded_flag(mask, "unsupported colour mask bits");
        }
        Ok(mask)
    }

    pub(super) fn colour_map(&mut self) -> Result<Record<'a>, WalkError> {
        let format = self.u8()?;
        if format != 0 {
            return self.undecoded_flag(u32::from(format), "unsupported colour map format");
        }
        let count = self.nonneg_u32()?;
        if count > MAX_COLOUR_MAP_ENTRIES {
            return self.undecoded_flag(count, "colour map entry count exceeds cap");
        }
        let colours = self.take_array(count, 3)?;
        Ok(Record::ColourMap {
            format,
            count,
            colours,
        })
    }

    fn material_value(&mut self, extended: bool) -> Result<MaterialValue<'a>, WalkError> {
        let length = match self.u8()? {
            255 if extended => self.len32()?,
            n => usize::from(n),
        };
        if length == 0 {
            Ok(MaterialValue::Rgb(self.rgb8()?))
        } else {
            Ok(MaterialValue::Text(self.take(length)?))
        }
    }

    pub(super) fn material(&mut self) -> Result<Record<'a>, WalkError> {
        let mask = self.color_mask(true)?;
        let mut channels = u32::from(self.u8()?);
        if channels & 0x80 != 0 {
            channels |= u32::from(self.u8()?) << 8;
        }
        if channels & !0x03ff != 0 {
            return self.undecoded_flag(channels, "unsupported material channel bits");
        }
        let mut mat = Material {
            mask,
            channels,
            ..Material::default()
        };
        if channels & 1 != 0 {
            mat.diffuse = Some(self.material_value(true)?);
        }
        if channels & 2 != 0 {
            mat.specular = Some(self.material_value(false)?);
        }
        if channels & 4 != 0 {
            mat.mirror = Some(self.material_value(false)?);
        }
        if channels & 8 != 0 {
            mat.transmission = Some(self.material_value(false)?);
        }
        if channels & 16 != 0 {
            mat.emission = Some(self.material_value(false)?);
        }
        if channels & 32 != 0 {
            mat.gloss = Some(self.f32()?);
        }
        if channels & 64 != 0 {
            mat.index = Some(self.f32()?);
        }
        if channels & 256 != 0 {
            mat.environment = Some(self.pstr()?);
        }
        if channels & 512 != 0 {
            mat.bump = Some(self.pstr()?);
        }
        Ok(Record::Material(mat))
    }

    pub(super) fn visibility(&mut self) -> Result<Record<'a>, WalkError> {
        let mut mask = u32::from(self.u8()?);
        let mut value = u32::from(self.u8()?);
        if mask & 0x80 != 0 {
            mask |= u32::from(self.u16()?) << 8;
            value |= u32::from(self.u16()?) << 8;
        }
        if mask & 0x0080_0000 != 0 {
            if self.version() < (13, 5) {
                return self.undecoded_flag(
                    mask,
                    "secondary visibility extension requires stream version 13.05 or later",
                );
            }
            mask |= u32::from(self.u8()?) << 24;
            value |= u32::from(self.u8()?) << 24;
        }
        if mask & !(0x037f_ff7f | 0x0080_0080 | 0x0400_0000) != 0 {
            return self.undecoded_flag(mask, "unsupported visibility mask bits");
        }
        Ok(Record::Visibility { mask, value })
    }

    pub(super) fn heuristics(&mut self) -> Result<Record<'a>, WalkError> {
        let version = self.version();
        let mut mask = u32::from(self.u16()?);
        if mask & 0x8000 != 0 {
            mask |= u32::from(self.u16()?) << 16;
        }
        let mut value = u32::from(self.u16()?);
        if mask & 0x8000 != 0 {
            value |= u32::from(self.u16()?) << 16;
        }
        if mask & !0x03ff_ffff != 0 {
            return self.undecoded_flag(mask, "unsupported heuristics mask bits");
        }
        if (version < (12, 1) && mask & 0x1_0000 != 0)
            || (version < (14, 1) && mask & 0x60_0000 != 0)
            || (version < (15, 15) && mask & 0x100_0000 != 0)
        {
            return self.undecoded_flag(mask, "heuristics mask requires newer stream version");
        }
        let start = self.view.read_len();
        let enabled = mask & value;
        if enabled & 0x40 != 0 {
            self.skip(4)?;
        }
        if enabled & 0x80 != 0 {
            self.skip(4)?;
        }
        if enabled & 0x0c != 0 {
            self.skip(1)?;
        }
        let mut culling = 0_u32;
        if enabled & 0x1_0000 != 0 {
            culling = u32::from(self.u8()?);
            if culling & 0x80 != 0 {
                culling |= u32::from(self.u8()?) << 8;
            }
            if culling & !0x3ff7 != 0 {
                return self.undecoded_flag(culling, "unsupported heuristics culling bits");
            }
            if (version < (14, 15) && culling & 0x80 != 0)
                || (version < (15, 10) && culling & 0x200 != 0)
                || (version < (15, 50) && culling & 0xc00 != 0)
            {
                return self
                    .undecoded_flag(culling, "heuristics culling requires newer stream version");
            }
            for bit in [2_u32, 4, 0x200] {
                if culling & bit != 0 {
                    self.skip(4)?;
                }
            }
        }
        if mask & 0x20_0000 != 0 {
            let weights = self.u8()?;
            if weights & !0x3f != 0 {
                return self.undecoded_flag(u32::from(weights), "unsupported ordered weight bits");
            }
            self.skip(usize::try_from(weights.count_ones()).unwrap_or(0) * F32_BYTES)?;
        }
        if enabled & 0x40_0000 != 0 {
            self.skip(4)?;
        }
        if mask & 0x100_0000 != 0 {
            self.skip(1)?;
        }
        if culling & 0x400 != 0 {
            self.skip(POINT_BYTES)?;
        }
        if culling & 0x800 != 0 {
            self.skip(F32_BYTES)?;
        }
        Ok(Record::Heuristics(Heuristics {
            mask,
            value,
            operands: self.slice_from(start),
        }))
    }

    pub(super) fn rendering_options(&mut self) -> Result<Record<'a>, WalkError> {
        let version = self.version();
        let mask = self.u32()?;
        let high_mask = if mask & 0x8000_0000 != 0 {
            self.u32()?
        } else {
            0
        };
        let more_mask = if high_mask & 0x8000_0000 != 0 {
            self.u32()?
        } else {
            0
        };
        let value = self.u32()?;
        let high_value = if mask & 0x8000_0000 != 0 {
            self.u32()?
        } else {
            0
        };
        let more_value = if high_mask & 0x8000_0000 != 0 {
            self.u32()?
        } else {
            0
        };
        if mask & 0x1800_0000 != 0 {
            return self.undecoded_flag(mask, "unsupported rendering options mask bits");
        }
        if high_mask & !RENDER_HIGH_ALLOWED != 0 {
            return self.undecoded_flag(
                high_mask,
                "unsupported rendering options extended mask bits",
            );
        }
        if more_mask & !RENDER_MORE_ALLOWED != 0 {
            return self.undecoded_flag(
                more_mask,
                "unsupported rendering options second extended mask bits",
            );
        }
        let start = self.view.read_len();
        let active = mask & value;
        let high_active = high_mask & high_value;
        for bits in [0x3000_u32, 0xc_0000] {
            if mask & bits != 0 {
                self.skip(1)?;
            }
        }
        if active & 0x20_0000 != 0 {
            self.skip(4)?;
        }
        if active & 0x10_0000 != 0 {
            self.rendering_locks(version)?;
        }
        for (bits, len) in [(0x40_0000_u32, 8), (0x2_0000, 4), (0x4000_0000, 4)] {
            if active & bits != 0 {
                self.skip(len)?;
            }
        }
        if high_active & 0x2_0000 != 0 {
            self.skip(4)?;
        }
        if active & 0x80_0000 != 0 {
            let bm = self.u8()?;
            let bv = self.u8()?;
            if bm & !0x0f != 0 {
                return self.undecoded_flag(u32::from(bm), "unsupported buffer options mask bits");
            }
            if bm & bv & 1 != 0 {
                self.skip(4)?;
            }
        }
        if active & 0x100_0000 != 0 {
            self.hidden_line(version)?;
        }
        if active & 0x0400_0000 != 0 {
            self.lod_options(version)?;
        }
        if high_active & 0x2002 != 0 {
            self.transparency(version)?;
        }
        for (bits, len) in [(0x10_u32, 8), (0x20, 1), (0x40, 8)] {
            if high_active & bits != 0 {
                self.skip(len)?;
            }
        }
        if high_active & 0x100 != 0 {
            self.simple_shadow(version)?;
        }
        if high_active & 0x8_0000 != 0 {
            self.simple_reflection()?;
        }
        for (bits, len) in [(0x400_u32, 3), (0x4000, 4), (0x8000, 4), (0x1_0000, 16)] {
            if high_active & bits != 0 {
                self.skip(len)?;
            }
        }
        if active & 0x1_0000 != 0 && version >= (15, 15) {
            self.skip(1)?;
        }
        Ok(Record::RenderingOptions(RenderingOptions {
            mask: u64::from(mask) | (u64::from(high_mask) << 32),
            value: u64::from(value) | (u64::from(high_value) << 32),
            extended2_mask: more_mask,
            extended2_value: more_value,
            operands: self.slice_from(start),
        }))
    }

    fn rendering_locks(&mut self, version: (u16, u16)) -> Result<(), WalkError> {
        let locks = self.u32()?;
        let locked = self.u32()?;
        if locks & !0x7fff_ffff != 0 {
            return self.undecoded_flag(locks, "unsupported attribute lock mask bits");
        }
        if locks & locked & 4 != 0 {
            let cm = self.u32()?;
            let cv = self.u32()?;
            let known = if version >= (18, 0) {
                0x077f_7f7f
            } else {
                0x017f_7f7f
            };
            if (cm | cv) & !known != 0 {
                return self.undecoded_flag(cm | cv, "unsupported colour lock selector bits");
            }
            if version > (11, 5) {
                let text_contrast = 0x100_0000 | if version < (15, 55) { 0x10_0000 } else { 0 };
                let entries = [
                    (0x1001_u32, (0, 0)),
                    (0x2000, (0, 0)),
                    (2, (0, 0)),
                    (4, (0, 0)),
                    (16, (0, 0)),
                    (8, (0, 0)),
                    (0x4000, (0, 0)),
                    (32, (0, 0)),
                    (0x400, (0, 0)),
                    (0x1_0000, (0, 0)),
                    (0x2_0000, (0, 0)),
                    (text_contrast, (0, 0)),
                    (0x4_0000, (0, 0)),
                    (0x8_0000, (0, 0)),
                    (0x800, (0, 0)),
                    (0x20_0000, (15, 50)),
                    (0x40_0000, (12, 20)),
                    (0x10_0000, (12, 20)),
                ];
                for (bits, minimum) in entries {
                    if cv & bits != 0 && version >= minimum {
                        self.skip(4)?;
                    }
                }
            }
        }
        if locks & locked & 0x0800_0000 != 0 {
            self.skip(8)?;
        }
        Ok(())
    }

    fn hidden_line(&mut self, version: (u16, u16)) -> Result<(), WalkError> {
        let mut flags = u32::from(self.u8()?);
        if flags & 0x80 != 0 {
            flags |= u32::from(self.u8()?) << 8;
        }
        if flags & 0x8000 != 0 {
            if version < (11, 50) {
                return self.undecoded_flag(flags, "extended hidden-line requires version 11.50");
            }
            flags |= u32::from(self.u16()?) << 16;
        }
        if flags & !0x1f_83ff != 0 {
            return self.undecoded_flag(flags, "unsupported hidden-line option bits");
        }
        for (bit, len) in [(4_u32, 4), (16, 4), (8, 4), (0x1_0000, 12)] {
            if flags & bit != 0 {
                self.skip(len)?;
            }
        }
        if flags & 0x2_0000 != 0 {
            let weight = self.f32()?;
            if weight != -1.0 {
                self.skip(1)?;
            }
        }
        if flags & 0x10_0000 != 0 {
            self.skip(1)?;
        }
        Ok(())
    }

    fn lod_options(&mut self, version: (u16, u16)) -> Result<(), WalkError> {
        let mask = self.u32()?;
        let value = self.u32()?;
        if mask & !0x1f_ffff != 0 || (version > (15, 55) && mask != 0x2_0000) {
            return self.undecoded_flag(mask, "unsupported LOD options mask bits");
        }
        let on = mask & value;
        if mask & 0x8_0000 != 0 {
            self.skip(1)?;
        }
        if on & 0x80 != 0 {
            self.skip(24)?;
        }
        if on & 0x1_0000 != 0 {
            let count = usize::from(self.u8()?);
            self.skip(count * F32_BYTES)?;
        }
        if on & 0x800 != 0 {
            self.skip(1)?;
        }
        if on & 0x2_0000 != 0 {
            self.skip(1)?;
        }
        if on & 0x2000 != 0 {
            self.skip(4)?;
        }
        if mask & 0x400 != 0 {
            self.skip(4)?;
        }
        if mask & 0x1000 != 0 {
            self.skip(1)?;
        }
        if mask & 0x100 != 0 {
            let count = usize::from(self.u8()?);
            self.skip(count * F32_BYTES)?;
        }
        if mask & 0x200 != 0 {
            let count = usize::from(self.u8()?);
            self.skip(count * F32_BYTES)?;
            if version >= (9, 8) {
                self.skip(1)?;
            }
        }
        if on & 0x8000 != 0 {
            self.skip(1)?;
        }
        Ok(())
    }

    fn transparency(&mut self, version: (u16, u16)) -> Result<(), WalkError> {
        let mut flags = u32::from(self.u8()?);
        if flags & 0x80 != 0 {
            flags |= u32::from(self.u8()?) << 8;
        }
        if flags & !0x03bf != 0 {
            return self.undecoded_flag(flags, "unsupported transparency option bits");
        }
        if flags & 0x30 != 0 && version < (13, 10) {
            return self.undecoded_flag(flags, "depth peeling options require version 13.10");
        }
        if flags & 0x10 != 0 {
            self.skip(1)?;
        }
        if flags & 0x20 != 0 {
            self.skip(F32_BYTES)?;
        }
        Ok(())
    }

    fn simple_shadow(&mut self, version: (u16, u16)) -> Result<(), WalkError> {
        let mut flags = u32::from(self.u8()?);
        if flags & 0x80 != 0 {
            if version < (11, 70) {
                return self.undecoded_flag(flags, "extended simple shadow requires version 11.70");
            }
            flags |= u32::from(self.u8()?) << 8;
        }
        if flags & !0x03ff != 0 {
            return self.undecoded_flag(flags, "unsupported simple shadow option bits");
        }
        if flags & 0x200 != 0 && version < (14, 10) {
            return self.undecoded_flag(flags, "shadow opacity requires version 14.10");
        }
        for (bit, len) in [(4_u32, 16), (8, 12), (16, 3), (64, 1), (32, 2), (0x200, 4)] {
            if flags & bit != 0 {
                self.skip(len)?;
            }
        }
        Ok(())
    }

    fn simple_reflection(&mut self) -> Result<(), WalkError> {
        let mut flags = u32::from(self.u8()?);
        if flags & 0x80 != 0 {
            flags |= u32::from(self.u8()?) << 8;
        }
        if flags & !0x01ff != 0 {
            return self.undecoded_flag(flags, "unsupported simple reflection option bits");
        }
        for (bit, len) in [(4_u32, 16), (8, 4), (0x40, 4), (0x100, 8)] {
            if flags & bit != 0 {
                self.skip(len)?;
            }
        }
        Ok(())
    }

    pub(super) fn size_with_units(&mut self) -> Result<(f32, Option<u8>), WalkError> {
        let value = self.f32()?;
        let units = if value < 0.0 {
            let unit = self.u8()?;
            if unit > 4 {
                return self.undecoded_flag(u32::from(unit), "unsupported size unit code");
            }
            Some(unit)
        } else {
            None
        };
        Ok((value, units))
    }

    pub(super) fn named_style(&mut self, single_byte: bool) -> Result<NamedStyle<'a>, WalkError> {
        let low = self.u8()?;
        if low == 255 && self.version() >= (11, 60) {
            return Ok(NamedStyle::Name(self.pstr()?));
        }
        if low == 255 && single_byte {
            return self.undecoded_flag(
                u32::from(low),
                "named marker symbols require stream version 11.60 or later",
            );
        }
        let index = if single_byte {
            u16::from(low)
        } else {
            u16::from(low) | (u16::from(self.u8()?) << 8)
        };
        Ok(NamedStyle::Index(index))
    }

    pub(super) fn line_style_or_glyph(&mut self, glyph: bool) -> Result<Record<'a>, WalkError> {
        let minimum = if glyph { (12, 0) } else { (11, 60) };
        if self.version() < minimum {
            return self.undecoded("line style or glyph requires newer stream version");
        }
        let name = self.pstr()?;
        let def_len = usize::from(self.u16()?);
        let definition = self.take(def_len)?;
        if glyph {
            Ok(Record::Glyph { name, definition })
        } else {
            Ok(Record::LineStyle { name, definition })
        }
    }

    pub(super) fn font(&mut self) -> Result<Record<'a>, WalkError> {
        let format = self.u8()?;
        if format != 0 {
            return self.undecoded_flag(u32::from(format), "unsupported font format");
        }
        let name = self.pstr()?;
        let encoding = self.u8()?;
        let lookup = self.pstr()?;
        let data_len = self.len32()?;
        let data = self.take(data_len)?;
        Ok(Record::Font {
            format,
            name,
            encoding,
            lookup,
            data,
        })
    }

    pub(super) fn text_font(&mut self) -> Result<Record<'a>, WalkError> {
        let version = self.version();
        let mut mask = u32::from(self.u8()?);
        let mut value = u32::from(self.u8()?);
        if mask & 0x80 != 0 {
            mask |= u32::from(self.u8()?) << 8;
            value |= u32::from(self.u8()?) << 8;
        }
        if mask & 0x8000 != 0 {
            mask |= u32::from(self.u16()?) << 16;
            value |= u32::from(self.u16()?) << 16;
        }
        if mask & !0x7f_ffff != 0 {
            return self.undecoded_flag(mask, "unsupported text font mask bits");
        }
        if (version < (12, 10) && mask & !0x7fff != 0)
            || (version < (12, 20) && mask & !0x3_ffff != 0)
            || (version < (13, 25) && mask & !0x1f_ffff != 0)
        {
            return self.undecoded_flag(mask, "text font mask requires newer stream version");
        }
        let start = self.view.read_len();
        let enabled = mask & value;
        if enabled & 1 != 0 {
            self.pstr()?;
        }
        for (bit, len) in [
            (2_u32, 5),
            (4, 5),
            (8, 1),
            (16, 4),
            (32, 4),
            (64, 4),
            (256, 5),
            (512, 4),
            (0x1_0000, 5),
            (0x20_0000, 1),
        ] {
            if enabled & bit != 0 {
                self.skip(len)?;
            }
        }
        for bit in [0x10_0000_u32, 0x40_0000] {
            if mask & bit != 0 {
                self.skip(if version >= (13, 25) { 6 } else { 1 })?;
            }
        }
        Ok(Record::TextFont(TextFont {
            mask,
            value,
            operands: self.slice_from(start),
        }))
    }

    pub(super) fn clip_region(&mut self) -> Result<Record<'a>, WalkError> {
        self.precision_byte("unsupported clip region precision")?;
        let options = self.u8()?;
        let allowed_opaque = options == 5 && self.version() >= (18, 0);
        if options & !1 != 0 && !allowed_opaque {
            return self.undecoded_flag(u32::from(options), "unsupported clip region options");
        }
        let count = self.nonneg_u32()?;
        if usize::try_from(count).map_or(true, |n| n > MAX_SHELL_VERTICES) {
            return self.undecoded_flag(count, "clip region point count exceeds cap");
        }
        let points = self.take_array(count, POINT_BYTES)?;
        Ok(Record::ClipRegion {
            options,
            count,
            points,
        })
    }

    pub(super) fn selectability(&mut self) -> Result<Record<'a>, WalkError> {
        let mut mask = u16::from(self.u8()?);
        let extended = mask & 0x80 != 0;
        if extended {
            mask |= u16::from(self.u8()?) << 8;
        }
        let values = self.take(if extended { 10 } else { 5 })?;
        Ok(Record::Selectability { mask, values })
    }

    pub(super) fn texture(&mut self) -> Result<Record<'a>, WalkError> {
        let name = self.pstr_ext()?;
        let image = self.pstr_ext()?;
        let mut flags = u32::from(self.u16()?);
        if flags & 0x8000 != 0 {
            if self.version() < (11, 65) {
                return self.undecoded_flag(
                    flags,
                    "extended texture flags require version 11.65 or later",
                );
            }
            flags |= u32::from(self.u16()?) << 16;
        }
        if flags & !0x7_ffff != 0 {
            return self.undecoded_flag(flags, "unsupported texture flags");
        }
        let start = self.view.read_len();
        for bit in [1_u32, 2, 4, 8, 16, 32, 64, 128, 256, 512] {
            if flags & bit != 0 {
                self.skip(1)?;
            }
        }
        if flags & 0x800 != 0 {
            self.skip(8)?;
        }
        if flags & 0x400 != 0 {
            self.pstr()?;
        }
        if flags & 0x3_0000 != 0 {
            self.skip(1)?;
        }
        if flags & 0x4_0000 != 0 {
            self.skip(1)?;
        }
        Ok(Record::Texture(Texture {
            name,
            image,
            flags,
            operands: self.slice_from(start),
        }))
    }

    pub(super) fn image(&mut self) -> Result<Record<'a>, WalkError> {
        self.precision_byte("unsupported image precision")?;
        let position = self.f32s::<3>()?;
        let format_options = if self.version() >= (19, 0) {
            self.u32()?
        } else {
            u32::from(self.u8()?)
        };
        let format = format_options & 0x0f;
        if format_options & !0xaf != 0 || format_options & 0x80 == 0 || !matches!(format, 2 | 3 | 7)
        {
            return self.undecoded_flag(format_options, "unsupported image format options");
        }
        let name = self.pstr()?;
        if name.is_empty() {
            return self.fail("named image has an empty name");
        }
        let width = self.nonneg_u32()?;
        let height = self.nonneg_u32()?;
        if width == 0 || height == 0 {
            return self.fail("image dimensions must be positive");
        }
        let pixels = u64::from(width) * u64::from(height);
        if pixels > MAX_IMAGE_PIXELS {
            return self.undecoded("image pixel count exceeds cap");
        }
        let compression = self.u8()?;
        let data = match (format, compression) {
            (2, 0) => {
                let bytes = pixels
                    .checked_mul(3)
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| self.fail_msg("length exceeds the address space"))?;
                self.take(bytes)?
            }
            (3, 0) => {
                let bytes = pixels
                    .checked_mul(4)
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| self.fail_msg("length exceeds the address space"))?;
                self.take(bytes)?
            }
            (2 | 3 | 7, 2) => {
                let len = self.len32()?;
                self.take(len)?
            }
            _ => {
                return self
                    .undecoded_flag(u32::from(compression), "unsupported image compression mode");
            }
        };
        let alpha = if format == 3 && compression != 0 {
            let alpha_comp = self.u8()?;
            let bytes = match alpha_comp {
                0 => self.take(1)?,
                1 => {
                    let len = self.len32()?;
                    self.take(len)?
                }
                _ => {
                    return self.undecoded_flag(
                        u32::from(alpha_comp),
                        "unsupported image alpha compression",
                    );
                }
            };
            Some((alpha_comp, bytes))
        } else {
            None
        };
        Ok(Record::Image(Image {
            position,
            format_options,
            name,
            width,
            height,
            compression,
            data,
            alpha,
        }))
    }

    fn fail_msg(&self, reason: &'static str) -> WalkError {
        WalkError {
            offset: self.mark,
            opcode: self.opcode,
            flag: None,
            reason,
            cause: Cause::Unreadable,
        }
    }

    pub(super) fn distant_light(&mut self) -> Result<Record<'a>, WalkError> {
        let direction = self.f32s::<3>()?;
        let options = if self.version() >= (11, 70) {
            Some(self.u8()?)
        } else {
            None
        };
        Ok(Record::DistantLight { direction, options })
    }

    pub(super) fn nurbs_curve(&mut self) -> Result<Record<'a>, WalkError> {
        let options = self.u8()?;
        if options & !0x0f != 0 {
            return self.undecoded_flag(u32::from(options), "unsupported NURBS curve options");
        }
        let degree = self.u8()?;
        let count = self.nonneg_u32()?;
        if usize::try_from(count).map_or(true, |n| n > MAX_SHELL_VERTICES) {
            return self.undecoded_flag(count, "NURBS curve point count exceeds cap");
        }
        let control_points = self.take_array(count, POINT_BYTES)?;
        let rest_start = self.view.read_len();
        if options & 1 != 0 {
            self.take_array(count, F32_BYTES)?;
        }
        if options & 2 != 0 {
            let knot_count = count
                .checked_add(u32::from(degree))
                .and_then(|n| n.checked_add(1))
                .ok_or_else(|| self.fail_msg("NURBS knot count overflows"))?;
            self.take_array(knot_count, F32_BYTES)?;
        }
        self.skip(usize::try_from((options & 0x0c).count_ones()).unwrap_or(0) * F32_BYTES)?;
        Ok(Record::NurbsCurve {
            options,
            degree,
            count,
            control_points,
            rest: self.slice_from(rest_start),
        })
    }

    pub(super) fn primitive(&mut self, opcode: u8) -> Result<Record<'a>, WalkError> {
        self.precision_byte("unsupported primitive precision")?;
        match opcode {
            b'X' => Ok(Record::Marker(self.f32s::<3>()?)),
            b'l' => Ok(Record::Line {
                points: self.take(2 * POINT_BYTES)?,
            }),
            b'L' | b'G' => {
                let count = self.nonneg_u32()?;
                if usize::try_from(count).map_or(true, |n| n > MAX_SHELL_VERTICES) {
                    return self.undecoded_flag(count, "primitive point count exceeds cap");
                }
                let points = self.take_array(count, POINT_BYTES)?;
                if opcode == b'L' {
                    Ok(Record::Polyline { count, points })
                } else {
                    Ok(Record::Polygon { count, points })
                }
            }
            b'C' | b'c' => {
                let points = self.take(3 * POINT_BYTES)?;
                let center = if self.version() >= (12, 15) {
                    let flags = self.u8()?;
                    if flags & !1 != 0 {
                        return self
                            .undecoded_flag(u32::from(flags), "unsupported circle or arc flags");
                    }
                    if flags & 1 != 0 {
                        Some(self.take(POINT_BYTES)?)
                    } else {
                        None
                    }
                } else {
                    None
                };
                if opcode == b'C' {
                    Ok(Record::Circle { points, center })
                } else {
                    Ok(Record::CircularArc { points, center })
                }
            }
            b'T' | b'x' => {
                let anchor = self.f32s::<3>()?;
                let encoding = if opcode == b'x' {
                    Some(self.u8()?)
                } else {
                    None
                };
                let length = match self.u8()? {
                    254 => usize::from(self.u16()?),
                    255 => self.len32()?,
                    n => usize::from(n),
                };
                let text = self.take(length)?;
                let region = if self.version() >= (10, 2) {
                    let options = self.u8()?;
                    if options & !1 != 0 {
                        return self.undecoded_flag(u32::from(options), "unsupported text options");
                    }
                    if options & 1 != 0 {
                        let region_options = self.u8()?;
                        if region_options & !0x1f != 0 {
                            return self.undecoded_flag(
                                u32::from(region_options),
                                "unsupported text region options",
                            );
                        }
                        let point_count = self.u8()?;
                        if point_count > 4 {
                            return self.undecoded_flag(
                                u32::from(point_count),
                                "unsupported text region point count",
                            );
                        }
                        let points = self.take(usize::from(point_count) * POINT_BYTES)?;
                        Some(TextRegion {
                            options: region_options,
                            point_count,
                            points,
                        })
                    } else {
                        None
                    }
                } else {
                    None
                };
                Ok(Record::Text {
                    encoding,
                    anchor,
                    text,
                    region,
                })
            }
            _ => self.undecoded_flag(u32::from(opcode), "unexpected primitive opcode"),
        }
    }

    pub(super) fn ellipse(&mut self, opcode: u8) -> Result<Record<'a>, WalkError> {
        if self.version() >= PRECISION_BYTE_VERSION {
            return self.undecoded("unsupported ellipse framing for stream version");
        }
        let points = self.take(3 * POINT_BYTES)?;
        if opcode == b'E' {
            Ok(Record::Ellipse { points })
        } else {
            Ok(Record::EllipticalArc {
                points,
                limits: self.take(8)?,
            })
        }
    }

    pub(super) fn poly_polyline(&mut self) -> Result<Record<'a>, WalkError> {
        self.precision_byte("unsupported poly-polyline precision")?;
        let flags = self.u16()?;
        if flags & !0x3f03 != 0 {
            return self.undecoded_flag(u32::from(flags), "unsupported poly-polyline flags");
        }
        let axes: [u16; 3] = std::array::from_fn(|a| (flags >> (8 + 2 * a)) & 3);
        let dimensions = u8::try_from(axes.iter().filter(|&&mode| mode == 0).count()).unwrap_or(0);
        if dimensions == 0 && flags & 1 != 0 {
            return self.undecoded_flag(
                u32::from(flags),
                "quantized poly-polyline has no unrestricted axis",
            );
        }
        let point_count = self.nonneg_u32()?;
        if point_count < 2 {
            return self.fail_flag(point_count, "poly-polyline requires at least two points");
        }
        if usize::try_from(point_count).map_or(true, |n| n > MAX_SHELL_VERTICES) {
            return self.undecoded_flag(point_count, "poly-polyline point count exceeds cap");
        }
        let explicit = if flags & 2 != 0 {
            let value = self.nonneg_u32()?;
            if value == 0 || value > point_count / 2 {
                return self.fail_flag(value, "poly-polyline primitive count is invalid");
            }
            Some(value)
        } else {
            None
        };
        let lengths_start = self.view.read_len();
        let mut total = 0_u32;
        let mut primitive_count = 0_u32;
        while explicit.map_or(total < point_count, |n| primitive_count < n) {
            let count = self.nonneg_u32()?;
            if count < 2 || count > point_count - total {
                return self.fail_flag(count, "poly-polyline lengths do not sum to point count");
            }
            total += count;
            primitive_count += 1;
            if primitive_count > MAX_RECORD_ITEMS {
                return self
                    .undecoded_flag(primitive_count, "poly-polyline primitive count exceeds cap");
            }
        }
        if total != point_count {
            return self.fail("poly-polyline lengths are incomplete");
        }
        let lengths = self.slice_from(lengths_start);
        let leftover_count: u32 = axes
            .iter()
            .map(|&mode| match mode {
                2 => 1,
                3 => primitive_count,
                _ => 0,
            })
            .sum();
        if flags & 1 == 0 {
            let points = self.take_array(point_count, usize::from(dimensions) * F32_BYTES)?;
            let leftovers = self.take_array(leftover_count, F32_BYTES)?;
            return Ok(Record::PolyPolyline(PolyPolyline {
                flags,
                point_count,
                primitive_count,
                dimensions,
                lengths,
                points,
                leftovers,
                point_quantization: None,
                leftover_quantization: None,
            }));
        }
        let scheme = self.u8()?;
        if scheme != 1 {
            return self.undecoded_flag(
                u32::from(scheme),
                "unsupported poly-polyline point compression",
            );
        }
        let restricted = axes.iter().filter(|&&mode| mode >= 2).count();
        if restricted > 1 {
            return self.undecoded_flag(
                u32::from(flags),
                "quantized poly-polyline with multiple restricted axes is unsupported",
            );
        }
        let bounds = self.take(usize::from(dimensions) * 8)?;
        let bits = self.u32()?;
        if !(2..=31).contains(&bits) || (dimensions == 3 && bits == 8) {
            return self.undecoded_flag(bits, "unsupported poly-polyline quantization width");
        }
        let bits_u8 = u8::try_from(bits).unwrap_or(0);
        let packed_len = self.nonneg_u32()?;
        if u64::from(packed_len) != packed_length(point_count, dimensions, bits_u8) {
            return self.fail_flag(packed_len, "poly-polyline packed point length mismatch");
        }
        let points = self.take_array(packed_len, 1)?;
        let (leftovers, leftover_quantization) = if leftover_count == 0 {
            (&[][..], None)
        } else {
            let scheme = self.u8()?;
            if scheme != 1 {
                return self.undecoded_flag(
                    u32::from(scheme),
                    "unsupported poly-polyline value compression",
                );
            }
            let range = self.take(8)?;
            let len = self.nonneg_u32()?;
            if u64::from(len) != packed_length(leftover_count, 1, bits_u8) {
                return self.fail_flag(len, "poly-polyline packed value length mismatch");
            }
            (
                self.take_array(len, 1)?,
                Some(AxisQuantization {
                    bits: bits_u8,
                    bounds: range,
                }),
            )
        };
        Ok(Record::PolyPolyline(PolyPolyline {
            flags,
            point_count,
            primitive_count,
            dimensions,
            lengths,
            points,
            leftovers,
            point_quantization: Some(AxisQuantization {
                bits: bits_u8,
                bounds,
            }),
            leftover_quantization,
        }))
    }

    fn quantized_points(&mut self) -> Result<(u32, Points<'a>), WalkError> {
        let scheme = self.u8()?;
        if scheme != 1 {
            return self.undecoded_flag(u32::from(scheme), "unsupported point compression scheme");
        }
        let vertex_count = self.nonneg_u32()?;
        if usize::try_from(vertex_count).map_or(true, |n| n > MAX_SHELL_VERTICES) {
            return self.undecoded_flag(vertex_count, "vertex count exceeds the cap");
        }
        let bounds = self.f32s::<6>()?;
        if (0..3).any(|i| bounds[i] > bounds[i + 3]) {
            return self.fail("quantized point minimum exceeds maximum");
        }
        let bits = self.u8()?;
        if !(2..=31).contains(&bits) {
            return self.undecoded_flag(u32::from(bits), "unsupported quantized point bit width");
        }
        let length = self.nonneg_u32()?;
        if u64::from(length) != packed_length(vertex_count, 3, bits) {
            return self.fail_flag(length, "quantized point byte length mismatch");
        }
        let codes = self.take_array(length, 1)?;
        Ok((
            vertex_count,
            Points::Quantized {
                bits,
                bounds,
                codes,
            },
        ))
    }

    pub(super) fn grid_mesh(&mut self) -> Result<Record<'a>, WalkError> {
        let flags = self.u8()?;
        if flags & !0x09 != 0 {
            return self.undecoded_flag(u32::from(flags), "unsupported grid mesh flags");
        }
        let rows = self.nonneg_u32()?;
        let columns = self.nonneg_u32()?;
        if rows < 2 || columns < 2 {
            return self.undecoded("grid mesh requires at least two rows and columns");
        }
        let Some(vertex_count) = rows
            .checked_mul(columns)
            .filter(|&n| usize::try_from(n).is_ok_and(|c| c <= MAX_SHELL_VERTICES))
        else {
            return self.undecoded("grid mesh vertex count exceeds the cap");
        };
        let points = if flags & 1 != 0 {
            let (count, quantized) = self.quantized_points()?;
            if count != vertex_count {
                return self.fail_flag(count, "grid mesh quantized point count mismatch");
            }
            quantized
        } else {
            Points::Raw(self.take_array(vertex_count, POINT_BYTES)?)
        };
        let attributes = if flags & 8 != 0 {
            self.grid_attributes(vertex_count)?
        } else {
            &[]
        };
        Ok(Record::Grid {
            flags,
            grid: Grid {
                rows,
                columns,
                points,
            },
            attributes,
        })
    }

    fn grid_attributes(&mut self, vertex_count: u32) -> Result<&'a [u8], WalkError> {
        let start = self.view.read_len();
        let mut seen = 0_u8;
        loop {
            let opcode = self.u8()?;
            if opcode == 0 {
                let end = self.view.read_len().checked_sub(1).unwrap_or(start);
                return Ok(self.view.window().get(start..end).unwrap_or(&[]));
            }
            let bit = match opcode {
                17 => 1_u8,
                3 | 27 => 2,
                _ => {
                    return self.undecoded_flag(
                        u32::from(opcode),
                        "unsupported grid mesh attribute opcode",
                    );
                }
            };
            if seen & bit != 0 {
                return self
                    .undecoded_flag(u32::from(opcode), "duplicate grid mesh attribute family");
            }
            seen |= bit;
            if opcode == 3 {
                let scheme = self.u8()?;
                if scheme != 1 {
                    return self.undecoded_flag(
                        u32::from(scheme),
                        "unsupported grid mesh parameter compression",
                    );
                }
            }
            let width = if opcode == 17 || (opcode == 3 && self.version() < (11, 75)) {
                3
            } else {
                self.u8()?
            };
            if !(1..=MAX_PARAMETER_WIDTH).contains(&width) {
                return self
                    .undecoded_flag(u32::from(width), "unsupported grid mesh parameter width");
            }
            if opcode == 3 {
                self.skip(usize::from(width) * 8)?;
                let bits = self.u8()?;
                if bits != 8 {
                    return self.undecoded_flag(
                        u32::from(bits),
                        "unsupported grid mesh parameter bit width",
                    );
                }
                let length = self.nonneg_u32()?;
                if u64::from(length) != packed_length(vertex_count, width, bits) {
                    return self.fail_flag(length, "grid mesh packed parameter length mismatch");
                }
                self.take_array(length, 1)?;
            } else {
                self.take_array(vertex_count, usize::from(width) * F32_BYTES)?;
            }
        }
    }

    pub(super) fn shell(&mut self) -> Result<Record<'a>, WalkError> {
        self.precision_byte("unsupported shell precision")?;
        let flags = self.u8()?;
        let extended_flags = if flags & 0x80 != 0 { self.u16()? } else { 0 };
        let combined_flags = u32::from(flags) | (u32::from(extended_flags) << 16);
        if extended_flags & 0x02 != 0 {
            if extended_flags & !0x0f != 0 {
                return self.undecoded_flag(combined_flags, "unsupported null shell flags");
            }
            let lod = self.u8()?;
            return Ok(Record::NullShell {
                flags,
                extended_flags,
                lod,
            });
        }
        if flags & 0x20 != 0 || extended_flags & !0x04 != 0 {
            return self.undecoded_flag(combined_flags, "unsupported shell flags");
        }
        let refinement_index = if flags & 0x10 == 0 {
            Some(self.u32()?)
        } else {
            None
        };
        let lod = self.u8()?;
        if flags & 0x40 != 0 {
            return self.connected_shell(flags, extended_flags, refinement_index, lod);
        }
        let (vertex_count, points) = if flags & 1 != 0 {
            self.quantized_points()?
        } else {
            let count = self.nonneg_u32()?;
            if usize::try_from(count).map_or(true, |n| n > MAX_SHELL_VERTICES) {
                return self.undecoded_flag(count, "shell vertex count exceeds the cap");
            }
            (count, Points::Raw(self.take_array(count, POINT_BYTES)?))
        };
        let face_encoding = self.u8()?;
        if face_encoding != 1 {
            return self
                .undecoded_flag(u32::from(face_encoding), "unsupported shell face encoding");
        }
        let face_len = self.len32()?;
        if face_len == 0 {
            return self.fail("shell face list is empty");
        }
        let face_bytes = self.take(face_len)?;
        let (&width, values) = face_bytes
            .split_first()
            .ok_or_else(|| self.fail_msg("shell face list is empty"))?;
        if !matches!(width, 8 | 16 | 32) {
            return self.undecoded_flag(u32::from(width), "unsupported shell face index width");
        }
        let byte_width = usize::from(width / 8);
        if values.len() % byte_width != 0 {
            return self.fail_flag(
                u32::from(width),
                "shell face list length is not aligned to index width",
            );
        }
        let (normals, attributes) = if flags & 8 != 0 {
            self.shell_attributes(vertex_count)?
        } else {
            (None, &[][..])
        };
        Ok(Record::Shell {
            flags,
            extended_flags,
            refinement_index,
            lod,
            shell: Shell {
                vertex_count,
                points,
                faces: Faces::List { width, values },
                normals,
            },
            attributes,
        })
    }

    fn connected_shell(
        &mut self,
        flags: u8,
        extended_flags: u16,
        refinement_index: Option<u32>,
        lod: u8,
    ) -> Result<Record<'a>, WalkError> {
        let scheme = self.u8()?;
        if scheme != 5 {
            return self.undecoded_flag(
                u32::from(scheme),
                "unsupported shell connectivity compression scheme",
            );
        }
        let length = self.len32()?;
        let stream = self.take(length)?;
        if stream.len() < 24 {
            return self.fail("connectivity stream is shorter than its header");
        }
        if stream[0] != 2 || stream[1] != 0 {
            return self.undecoded_flag(
                u32::from(stream[0]) | (u32::from(stream[1]) << 8),
                "unsupported connectivity stream layout",
            );
        }
        if (flags & 1 != 0) != (stream[2] != 0) {
            return self.undecoded_flag(
                u32::from(stream[2]),
                "connectivity point scheme disagrees with shell flags",
            );
        }
        let section = |at: usize| -> Result<usize, WalkError> {
            let value = View::u32_le_at(stream, at)
                .ok_or_else(|| self.fail_msg("connectivity header is truncated"))?;
            if value > NONNEG_MAX {
                return self.fail_flag(value, "negative connectivity section length");
            }
            usize::try_from(value).map_err(|_| self.fail_msg("length exceeds the address space"))
        };
        let ops_len = section(4)?;
        let table_len = section(8)?;
        let points_len = section(12)?;
        let vertex_count = View::u32_le_at(stream, 16)
            .ok_or_else(|| self.fail_msg("connectivity header is truncated"))?;
        if vertex_count > NONNEG_MAX {
            return self.fail_flag(vertex_count, "negative connectivity point count");
        }
        let align4 = |n: usize| n.checked_add(3).map(|v| v & !3);
        let ops_end = 24usize
            .checked_add(ops_len)
            .ok_or_else(|| self.fail_msg("connectivity sections overflow"))?;
        let table_start =
            align4(ops_end).ok_or_else(|| self.fail_msg("connectivity sections overflow"))?;
        let table_end = table_start
            .checked_add(table_len)
            .ok_or_else(|| self.fail_msg("connectivity sections overflow"))?;
        let points_start =
            align4(table_end).ok_or_else(|| self.fail_msg("connectivity sections overflow"))?;
        let points_end = points_start
            .checked_add(points_len)
            .ok_or_else(|| self.fail_msg("connectivity sections overflow"))?;
        if ops_end > stream.len() || points_end > stream.len() {
            return self.fail("connectivity sections extend past the stream");
        }
        if usize::try_from(vertex_count).map_or(true, |n| n > MAX_SHELL_VERTICES) {
            return self.undecoded_flag(vertex_count, "shell vertex count exceeds the cap");
        }
        let points = if flags & 1 == 0 {
            Points::Raw(self.take_array(vertex_count, POINT_BYTES)?)
        } else {
            Points::Quantized {
                bits: 0,
                bounds: [0.0; 6],
                codes: stream.get(points_start..points_end).unwrap_or(&[]),
            }
        };
        let (normals, attributes) = if flags & 8 != 0 {
            self.shell_attributes(vertex_count)?
        } else {
            (None, &[][..])
        };
        Ok(Record::Shell {
            flags,
            extended_flags,
            refinement_index,
            lod,
            shell: Shell {
                vertex_count,
                points,
                faces: Faces::Connectivity { stream },
                normals,
            },
            attributes,
        })
    }

    fn shell_attributes(
        &mut self,
        vertex_count: u32,
    ) -> Result<(Option<Normals<'a>>, &'a [u8]), WalkError> {
        let start = self.view.read_len();
        let mut seen = 0_u8;
        let mut normals = None;
        loop {
            let opcode = self.u8()?;
            if opcode == 0 {
                let end = self.view.read_len().checked_sub(1).unwrap_or(start);
                return Ok((normals, self.view.window().get(start..end).unwrap_or(&[])));
            }
            let family_bit = match opcode {
                1 | 17 => 1_u8,
                3 | 27 => 2,
                99 => 4,
                28 => 8,
                5 => 16,
                7 => 32,
                9 => 64,
                _ => {
                    return self
                        .undecoded_flag(u32::from(opcode), "unsupported shell attribute opcode");
                }
            };
            if seen & family_bit != 0 {
                return self.undecoded_flag(u32::from(opcode), "duplicate shell attribute family");
            }
            seen |= family_bit;
            match opcode {
                99 => self.shell_entity_attributes()?,
                5 | 7 | 9 => self.shell_vertex_colours(vertex_count)?,
                17 => {
                    let values = self.take_array(vertex_count, POINT_BYTES)?;
                    normals = Some(Normals {
                        scheme: 0,
                        bits: 32,
                        values,
                    });
                }
                1 => {
                    let scheme = self.u8()?;
                    let table_codes = scheme == 3 && self.version() == (7, 0);
                    if !matches!(scheme, 1 | 7) && !table_codes {
                        return self.undecoded_flag(
                            u32::from(scheme),
                            "unsupported shell normal compression scheme",
                        );
                    }
                    let width = match scheme {
                        7 => 2,
                        3 => 1,
                        _ => 3,
                    };
                    let bits = self.u8()?;
                    if !(2..=31).contains(&bits) || (table_codes && !matches!(bits, 8 | 10)) {
                        return self
                            .undecoded_flag(u32::from(bits), "unsupported shell normal bit width");
                    }
                    let length = self.nonneg_u32()?;
                    let expected = if table_codes {
                        (u64::from(vertex_count) * u64::from(bits)).div_ceil(8)
                    } else {
                        packed_length(vertex_count, width, bits)
                    };
                    if u64::from(length) != expected {
                        return self.fail_flag(length, "shell normal packed length mismatch");
                    }
                    let values = self.take_array(length, 1)?;
                    normals = Some(Normals {
                        scheme,
                        bits,
                        values,
                    });
                }
                3 => {
                    let scheme = self.u8()?;
                    if scheme != 1 {
                        return self.undecoded_flag(
                            u32::from(scheme),
                            "unsupported shell parameter compression scheme",
                        );
                    }
                    let width = if self.version() < (11, 75) {
                        3
                    } else {
                        self.u8()?
                    };
                    if !(1..=MAX_PARAMETER_WIDTH).contains(&width) {
                        return self
                            .undecoded_flag(u32::from(width), "unsupported shell parameter width");
                    }
                    self.skip(usize::from(width) * 8)?;
                    let bits = self.u8()?;
                    if !(2..=31).contains(&bits) {
                        return self.undecoded_flag(
                            u32::from(bits),
                            "unsupported shell parameter bit width",
                        );
                    }
                    let length = self.nonneg_u32()?;
                    if u64::from(length) != packed_length(vertex_count, width, bits) {
                        return self.fail_flag(length, "shell parameter packed length mismatch");
                    }
                    self.take_array(length, 1)?;
                }
                27 | 28 => {
                    let width = self.u8()?;
                    if !(1..=MAX_PARAMETER_WIDTH).contains(&width) {
                        return self
                            .undecoded_flag(u32::from(width), "unsupported shell parameter width");
                    }
                    self.take_array(vertex_count, usize::from(width) * F32_BYTES)?;
                }
                _ => {
                    return self
                        .undecoded_flag(u32::from(opcode), "unsupported shell attribute opcode");
                }
            }
        }
    }

    fn shell_entity_attributes(&mut self) -> Result<(), WalkError> {
        loop {
            let opcode = self.u8()?;
            match opcode {
                0 => return Ok(()),
                b'U' => {
                    self.user_option(false)?;
                }
                0x16 => {
                    self.user_option(true)?;
                }
                _ => {
                    return self.undecoded_flag(
                        u32::from(opcode),
                        "unsupported shell entity attribute opcode",
                    );
                }
            }
        }
    }

    fn shell_vertex_colours(&mut self, vertex_count: u32) -> Result<(), WalkError> {
        let scheme = self.u8()?;
        if scheme != 1 {
            return self.undecoded_flag(
                u32::from(scheme),
                "unsupported shell vertex colour compression scheme",
            );
        }
        let bits = self.u8()?;
        if bits != 8 {
            return self
                .undecoded_flag(u32::from(bits), "unsupported shell vertex colour bit width");
        }
        let length = self.nonneg_u32()?;
        if u64::from(length) != packed_length(vertex_count, 3, 8) {
            return self.fail_flag(length, "shell vertex colour packed length mismatch");
        }
        self.take_array(length, 1)?;
        Ok(())
    }
}
