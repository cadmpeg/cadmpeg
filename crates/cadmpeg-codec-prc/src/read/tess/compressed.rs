// SPDX-License-Identifier: Apache-2.0
//! Reader and geometry decoder for `PRC_TYPE_TESS_3D_Compressed` (`173`).
//!
//! Reconstructs vertex positions, triangle winding, edge-based local frames,
//! stored angle-quantized normals, planar face normal sharing, compressed
//! texture coordinates, corner colors, line attribute indices, and behaviors.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use crate::read::common::expect_tag;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

use crate::bits::{BitError, BitReader};
use crate::model::common::prc_type;
use crate::model::tess::{BinaryTextureData, CompressedTextureParameter, Tess3dCompressed};
use crate::read::common::ReadCtx;
use crate::space::{cross, dot};

use super::arrays::{
    read_compressed_index_array, read_compressed_int_array, read_uncompressed_bool_array,
    read_unsigned_u16_array, read_unsigned_u8_array,
};

/// Authoring version that introduced the 3-float `origin` field.
const VERSION_HAS_ORIGIN: u32 = 7031;
/// Hard bound on distinct face indices inferred from `triangle_faces`.
// resource-cap: MAX_COMPRESSED_FACES = 1
const MAX_COMPRESSED_FACES: usize = 2_000_000;
/// Clamping margin for unit-vector dot products before `acos`.
const ANGLE_DOT_CLAMP_EPS: f64 = 1e-12;
/// Minimum edge length threshold matching IEEE-754 binary32 epsilon (`2^-23`).
const MIN_VECTOR_LENGTH: f64 = 1.192_092_895_507_812_5e-7;
/// Maximum Newton-Raphson iterations when reproducing PRC square root.
const SQRT_MAX_ITERS: usize = 100;
/// Sentinel UV index denoting an untextured or truncated corner.
pub(crate) const MISSING_UV_INDEX: u32 = u32::MAX;

/// Decoded geometric payload produced from one [`Tess3dCompressed`].
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct CompressedGeometry {
    pub(crate) points: Vec<[f64; 3]>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) face_of_triangle: Vec<u32>,
    /// Stored unit-ish normals when `must_recalculate_normals` is false.
    pub(crate) normals: Vec<[f64; 3]>,
    /// Per-triangle normal indices matching `triangles` corner order when stored.
    pub(crate) corner_normals: Vec<[u32; 3]>,
    /// Decoded `(u, v)` pairs from `texture.parameters`.
    pub(crate) uvs: Vec<[f64; 2]>,
    /// Per-triangle UV pair indices (or [`MISSING_UV_INDEX`]) matching `triangles`.
    pub(crate) corner_uvs: Vec<[u32; 3]>,
    /// True when the texture bit stream ended before covering all textured corners.
    pub(crate) texture_incomplete: bool,
    /// Per-triangle RGBA8 corner colors when present and complete.
    pub(crate) corner_colors: Vec<[[u8; 4]; 3]>,
    /// True when the point-color array was present but truncated or inconsistent.
    pub(crate) colors_dropped: bool,
}

/// Reads one `PRC_TYPE_TESS_3D_Compressed` (`173`).
pub(crate) fn read_tess_3d_compressed(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<Tess3dCompressed, BitError> {
    let start = reader.bit_pos();
    expect_tag(reader, prc_type::TESS_3D_COMPRESSED)?;
    let _is_calculated = reader.read_bool()?;
    let has_faces = reader.read_bool()?;
    let tolerance = reader.read_double()?;
    let origin = if ctx.authoring_version >= VERSION_HAS_ORIGIN {
        Some([
            reader.read_f32_le()?,
            reader.read_f32_le()?,
            reader.read_f32_le()?,
        ])
    } else {
        None
    };

    let decode_ctx = Some(ctx.decode);
    let points = read_compressed_int_array(reader, decode_ctx)?;
    let edge_status = read_unsigned_u8_array(reader, decode_ctx, true, 2, true)?;
    let triangle_faces = read_compressed_index_array(reader, decode_ctx, true, true)?;

    let mut face_count: usize = 0;
    for &f in &triangle_faces {
        let f_usize = usize::try_from(f)
            .map_err(|_| BitError::invalid(start, "face index overflows usize"))?;
        let candidate = f_usize
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(start, "face count overflow"))?;
        if candidate > face_count {
            face_count = candidate;
        }
    }
    if face_count > MAX_COMPRESSED_FACES {
        return Err(BitError::invalid(
            start,
            format!("compressed face count {face_count} exceeds {MAX_COMPRESSED_FACES}"),
        ));
    }

    let ref_count = reader.read_length(1)?;
    let point_is_reference = read_uncompressed_bool_array(reader, decode_ctx, ref_count)?;
    let num_refs = point_is_reference.iter().filter(|&&b| b).count();
    let point_references = read_compressed_index_array(reader, decode_ctx, false, num_refs > 3)?;

    let must_recalculate_normals = reader.read_bool()?;
    let mut normal_is_reversed = Vec::new();
    let mut crease_angle = None;
    let mut normal_recalculation_flags = None;
    let mut normal_angle_number_of_bits = None;
    let mut normal_binary_data = Vec::new();
    let mut normal_angles = Vec::new();
    let mut is_face_planar = Vec::new();

    if must_recalculate_normals {
        normal_is_reversed =
            read_uncompressed_bool_array(reader, decode_ctx, triangle_faces.len())?;
        crease_angle = Some(reader.read_double()?);
        normal_recalculation_flags = Some(reader.read_i8()?);
    } else {
        let angle_bits = reader.read_u8()?;
        let n_bin = reader.read_length(1)?;
        normal_binary_data = read_uncompressed_bool_array(reader, decode_ctx, n_bin)?;
        let width = u32::from(angle_bits.clamp(1, 16));
        normal_angles = read_unsigned_u16_array(reader, decode_ctx, true, width, true)?;
        is_face_planar = read_uncompressed_bool_array(reader, decode_ctx, face_count)?;
        normal_angle_number_of_bits = Some(angle_bits);
    }

    let per_face = if has_faces || face_count == 0 {
        face_count
    } else {
        1
    };

    let has_point_color = reader.read_bool()?;
    let mut point_color_on_face = None;
    let mut point_colors = Vec::new();
    if has_point_color {
        point_color_on_face = Some(read_uncompressed_bool_array(reader, decode_ctx, per_face)?);
        point_colors = read_unsigned_u8_array(reader, decode_ctx, true, 8, true)?;
    }

    let has_multi_line_attr = reader.read_bool()?;
    let multi_line_attr_on_face = if has_multi_line_attr {
        Some(read_uncompressed_bool_array(reader, decode_ctx, per_face)?)
    } else {
        None
    };
    let line_attributes = read_unsigned_u16_array(reader, decode_ctx, true, 16, true)?;

    let no_texture = reader.read_bool()?;
    let mut texture = None;
    let mut all_faces_have_texture = true;
    let mut face_has_texture = Vec::new();
    if !no_texture {
        let word_count = reader.read_length(32)?;
        let byte_count = word_count
            .checked_mul(4)
            .ok_or_else(|| BitError::truncated(reader.bit_pos(), "texture word count overflow"))?;
        let data = reader.read_bytes(decode_ctx, byte_count)?;
        let last_bit = reader.read_u32()?;
        if last_bit > 32 {
            return Err(BitError::invalid(
                reader.bit_pos(),
                format!("texture last_integer_used_bit_number {last_bit} exceeds 32"),
            ));
        }
        let tref_count = reader.read_length(5)?;
        let mut references = ctx.alloc_vec(tref_count, "PRC compressed texture refs")?;
        for _ in 0..tref_count {
            references.push(reader.read_nbits_then_u32()?);
        }
        let tex_tol = reader.read_double()?;
        let tp_count = reader.read_length(32)?;
        let mut parameters = ctx.alloc_vec(tp_count, "PRC compressed texture params")?;
        for _ in 0..tp_count {
            parameters.push(reader.read_f32_le()?);
        }
        texture = Some(CompressedTextureParameter {
            binary: BinaryTextureData {
                data,
                last_integer_used_bit_number: last_bit,
            },
            references,
            tolerance: tex_tol,
            parameters,
        });
        all_faces_have_texture = reader.read_bool()?;
        if !all_faces_have_texture {
            face_has_texture = read_uncompressed_bool_array(reader, decode_ctx, per_face)?;
        }
    }

    let has_behaviors = reader.read_bool()?;
    let behaviors = if has_behaviors {
        Some(read_unsigned_u8_array(reader, decode_ctx, true, 8, true)?)
    } else {
        None
    };

    ctx.eval_schema(reader, prc_type::TESS_3D_COMPRESSED)?;

    Ok(Tess3dCompressed {
        has_faces,
        tolerance,
        origin,
        points,
        edge_status,
        triangle_faces,
        point_is_reference,
        point_references,
        must_recalculate_normals,
        normal_is_reversed,
        crease_angle,
        normal_recalculation_flags,
        normal_angle_number_of_bits,
        normal_binary_data,
        normal_angles,
        is_face_planar,
        point_color_on_face,
        point_colors,
        multi_line_attr_on_face,
        line_attributes,
        texture,
        all_faces_have_texture,
        face_has_texture,
        behaviors,
    })
}

/// Compact open-addressed undirected edge counter avoiding per-entry heap overhead.
struct EdgeCounts {
    keys: Vec<u64>,
    counts: Vec<u8>,
    len: usize,
}

impl EdgeCounts {
    fn with_capacity(expected_items: usize) -> Result<Self, BitError> {
        let target = expected_items
            .checked_mul(2)
            .ok_or_else(|| BitError::invalid(0, "edge table capacity overflow"))?
            .max(16);
        let mut cap: usize = 16;
        while cap < target {
            cap = cap
                .checked_mul(2)
                .ok_or_else(|| BitError::invalid(0, "edge table capacity overflow"))?;
        }
        let mut keys = Vec::new();
        keys.try_reserve_exact(cap)
            .map_err(|_| BitError::invalid(0, "edge table keys allocation failed"))?;
        keys.extend((0..cap).map(|_| u64::MAX));
        let mut counts = Vec::new();
        counts
            .try_reserve_exact(cap)
            .map_err(|_| BitError::invalid(0, "edge table counts allocation failed"))?;
        counts.extend((0..cap).map(|_| 0_u8));
        Ok(Self {
            keys,
            counts,
            len: 0,
        })
    }

    #[inline]
    fn pack(a: u32, b: u32) -> u64 {
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        (u64::from(lo) << 32) | u64::from(hi)
    }

    #[inline]
    fn hash_slot(key: u64, mask: usize) -> usize {
        let mut h = key;
        // wrapping-exception: splitmix64 mixing for open-addressed undirected edge lookup
        h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        // wrapping-exception: splitmix64 mixing for open-addressed undirected edge lookup
        h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^= h >> 31;
        let idx_u64 = h & u64::try_from(mask).unwrap_or(0);
        usize::try_from(idx_u64).unwrap_or(0)
    }

    fn get(&self, a: u32, b: u32) -> u8 {
        let key = Self::pack(a, b);
        let mask = self.keys.len().checked_sub(1).map_or(0, |v| v);
        let mut slot = Self::hash_slot(key, mask);
        loop {
            let Some(&k) = self.keys.get(slot) else {
                return 0;
            };
            if k == key {
                return self.counts.get(slot).copied().unwrap_or(0);
            }
            if k == u64::MAX {
                return 0;
            }
            slot = slot.checked_add(1).unwrap_or(0) & mask;
        }
    }

    fn increment(&mut self, a: u32, b: u32) -> Result<(), BitError> {
        let needed = self
            .len
            .checked_add(1)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| BitError::invalid(0, "edge table size overflow"))?;
        let cap_thresh = self
            .keys
            .len()
            .checked_mul(3)
            .ok_or_else(|| BitError::invalid(0, "edge table threshold overflow"))?;
        if needed >= cap_thresh {
            self.grow()?;
        }
        let key = Self::pack(a, b);
        let mask = self.keys.len().checked_sub(1).map_or(0, |v| v);
        let mut slot = Self::hash_slot(key, mask);
        loop {
            let Some(&k) = self.keys.get(slot) else {
                return Err(BitError::invalid(0, "edge table slot out of bounds"));
            };
            if k == key {
                if let Some(c) = self.counts.get_mut(slot) {
                    *c = c.checked_add(1).unwrap_or(*c);
                }
                return Ok(());
            }
            if k == u64::MAX {
                if let Some(cell) = self.keys.get_mut(slot) {
                    *cell = key;
                }
                if let Some(c) = self.counts.get_mut(slot) {
                    *c = 1;
                }
                self.len = self
                    .len
                    .checked_add(1)
                    .ok_or_else(|| BitError::invalid(0, "edge table len overflow"))?;
                return Ok(());
            }
            slot = slot.checked_add(1).unwrap_or(0) & mask;
        }
    }

    fn grow(&mut self) -> Result<(), BitError> {
        let new_cap = self
            .keys
            .len()
            .checked_mul(2)
            .ok_or_else(|| BitError::invalid(0, "edge table grow overflow"))?;
        let mut new_keys = Vec::new();
        new_keys
            .try_reserve_exact(new_cap)
            .map_err(|_| BitError::invalid(0, "edge table keys grow failed"))?;
        new_keys.extend((0..new_cap).map(|_| u64::MAX));
        let mut new_counts = Vec::new();
        new_counts
            .try_reserve_exact(new_cap)
            .map_err(|_| BitError::invalid(0, "edge table counts grow failed"))?;
        new_counts.extend((0..new_cap).map(|_| 0_u8));
        let mask = new_cap.checked_sub(1).map_or(0, |v| v);
        for (&k, &c) in self.keys.iter().zip(self.counts.iter()) {
            if k == u64::MAX {
                continue;
            }
            let mut slot = Self::hash_slot(k, mask);
            loop {
                let Some(&existing) = new_keys.get(slot) else {
                    return Err(BitError::invalid(0, "edge table grow slot out of bounds"));
                };
                if existing == u64::MAX {
                    if let Some(cell) = new_keys.get_mut(slot) {
                        *cell = k;
                    }
                    if let Some(cnt) = new_counts.get_mut(slot) {
                        *cnt = c;
                    }
                    break;
                }
                slot = slot.checked_add(1).unwrap_or(0) & mask;
            }
        }
        self.keys = new_keys;
        self.counts = new_counts;
        Ok(())
    }
}

/// Decodes the compressed point, normal, texture, color, and line-attribute
/// streams of a [`Tess3dCompressed`] into explicit geometry buffers.
pub(crate) fn decode_compressed_tess(
    tess: &Tess3dCompressed,
) -> Result<CompressedGeometry, BitError> {
    let raw_pts = &tess.points;
    if !raw_pts.len().is_multiple_of(3) {
        return Err(BitError::invalid(
            0,
            "compressed point array length is not a multiple of 3",
        ));
    }
    let point_count = raw_pts.len() / 3;
    let tri_count = tess.triangle_faces.len();
    if tri_count == 0 {
        return Ok(CompressedGeometry::default());
    }
    let tol = tess.tolerance;
    if !(tol > 0.0 && tol.is_finite()) {
        return Err(BitError::invalid(
            0,
            format!("invalid compressed tessellation tolerance {tol}"),
        ));
    }
    let stored_normals = !tess.must_recalculate_normals;
    let min_edges = tri_count.checked_sub(1).map_or(0, |v| v);
    if tess.edge_status.len() < min_edges {
        return Err(BitError::invalid(
            0,
            format!(
                "edge_status length {} shorter than required {min_edges}",
                tess.edge_status.len()
            ),
        ));
    }
    let angle_step = if stored_normals {
        let bits = tess
            .normal_angle_number_of_bits
            .ok_or_else(|| BitError::invalid(0, "missing normal_angle_number_of_bits"))?;
        if bits == 0 || bits > 16 || (tess.normal_angles.len() & 1) != 0 {
            return Err(BitError::invalid(
                0,
                format!("invalid stored normal angle parameters (bits={bits})"),
            ));
        }
        let denom_u32 = 1u32
            .checked_shl(u32::from(bits))
            .and_then(|v| v.checked_sub(1))
            .ok_or_else(|| BitError::invalid(0, "normal angle step overflow"))?;
        FRAC_PI_2 / f64::from(denom_u32)
    } else {
        0.0
    };

    let origin = tess.origin.map_or([0.0, 0.0, 0.0], |[x, y, z]| {
        [f64::from(x), f64::from(y), f64::from(z)]
    });

    let mut xyz = try_filled_vec(point_count, [0.0f64; 3], "compressed tess points")?;
    let mut triangles = Vec::new();
    let mut face_of_triangle = Vec::new();
    let mut corner_normals = Vec::new();

    let mut edge_counts = EdgeCounts::with_capacity(tri_count)?;
    let mut stack: Vec<(u32, u32, u32)> = Vec::new();

    let mut flag_cur: usize = 0;
    let mut ref_cur: usize = 0;
    let mut pt_cur: usize = 0;
    let mut raw_cur: usize = 0;
    let mut normal_state = NormalDecodeState {
        angle_step,
        n_bits: &tess.normal_binary_data,
        n_angles: &tess.normal_angles,
        nbit_cur: 0,
        nang_cur: 0,
        v_state: try_filled_vec(point_count, 0u8, "compressed tess v_state")?,
        v_normals: try_filled_vec(point_count, Vec::new(), "compressed tess v_normals")?,
        normals: Vec::new(),
    };
    let mut max_face_plus_one: usize = 1;
    for &f in &tess.triangle_faces {
        let candidate = usize::try_from(f)
            .ok()
            .and_then(|v| v.checked_add(1))
            .ok_or_else(|| BitError::invalid(0, "face index overflow"))?;
        if candidate > max_face_plus_one {
            max_face_plus_one = candidate;
        }
    }
    let mut face_normal: Vec<Option<u32>> =
        try_filled_vec(max_face_plus_one, None, "compressed tess face_normal")?;

    // Texture decoding state.
    let (uvs, tex_bits_data, tex_total_bits) = if let Some(tex) = &tess.texture {
        if tex.parameters.len() % 2 != 0 {
            return Err(BitError::invalid(
                0,
                "compressed texture parameter array length is odd",
            ));
        }
        let pair_count = tex.parameters.len() / 2;
        let mut pairs = Vec::new();
        pairs
            .try_reserve_exact(pair_count)
            .map_err(|_| BitError::invalid(0, "compressed texture pairs allocation failed"))?;
        for chunk in tex.parameters.chunks_exact(2) {
            if let [u, v] = chunk {
                pairs.push([f64::from(*u), f64::from(*v)]);
            }
        }
        let word_bits = tex
            .binary
            .data
            .len()
            .checked_mul(8)
            .ok_or_else(|| BitError::invalid(0, "texture bit count overflow"))?;
        let total = if word_bits == 0 {
            0
        } else {
            // A stored 0 says that the last word is full.
            let last_bit = match tex.binary.last_integer_used_bit_number {
                0 => 32,
                stated => stated,
            };
            let last_usize = usize::try_from(last_bit)
                .map_err(|_| BitError::invalid(0, "texture last bit overflows usize"))?;
            word_bits
                .checked_sub(32)
                .and_then(|w| w.checked_add(last_usize))
                .ok_or_else(|| BitError::invalid(0, "texture total bits underflow"))?
        };
        (pairs, tex.binary.data.as_slice(), total)
    } else {
        (Vec::new(), &[][..], 0)
    };
    let mut tex_state = TexDecodeState {
        bit_data: tex_bits_data,
        total_bits: tex_total_bits,
        refs: tess
            .texture
            .as_ref()
            .map_or(&[][..], |t| t.references.as_slice()),
        pair_count: uvs.len(),
        bit_cur: 0,
        ref_cur: 0,
        pair_cur: 0,
        pairs_of_pt: if tess.texture.is_some() {
            try_filled_vec(point_count, Vec::new(), "compressed tess pairs_of_pt")?
        } else {
            Vec::new()
        },
        broken: false,
    };
    let mut corner_uvs = Vec::new();
    if tess.texture.is_some() {
        corner_uvs
            .try_reserve_exact(tri_count)
            .map_err(|_| BitError::invalid(0, "compressed corner uvs allocation failed"))?;
    }

    // Color decoding state (5 bytes per corner: [has_alpha, r, g, b, a]).
    let has_colors = !tess.point_colors.is_empty();
    let mut col_cur: usize = 0;
    let mut colors_dropped = false;
    let mut corner_colors = Vec::new();
    if has_colors {
        corner_colors
            .try_reserve_exact(tri_count)
            .map_err(|_| BitError::invalid(0, "compressed corner colors allocation failed"))?;
    }

    let mut take_offsets = || -> Result<[f64; 3], BitError> {
        let x = raw_pts
            .get(raw_cur)
            .ok_or_else(|| BitError::invalid(0, "compressed point offsets exhausted"))?;
        let y = raw_pts
            .get(raw_cur.checked_add(1).unwrap_or(raw_pts.len()))
            .ok_or_else(|| BitError::invalid(0, "compressed point offsets exhausted"))?;
        let z = raw_pts
            .get(
                raw_pts
                    .len()
                    .min(raw_cur.checked_add(2).unwrap_or(raw_pts.len())),
            )
            .ok_or_else(|| BitError::invalid(0, "compressed point offsets exhausted"))?;
        raw_cur = raw_cur
            .checked_add(3)
            .ok_or_else(|| BitError::invalid(0, "raw cursor overflow"))?;
        Ok([
            f64::from(*x) * tol,
            f64::from(*y) * tol,
            f64::from(*z) * tol,
        ])
    };

    let mut next_point = || -> Result<(u32, bool), BitError> {
        let &is_ref = tess
            .point_is_reference
            .get(flag_cur)
            .ok_or_else(|| BitError::invalid(0, "point_is_reference exhausted"))?;
        flag_cur = flag_cur
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(0, "flag cursor overflow"))?;
        if !is_ref {
            if pt_cur >= point_count {
                return Err(BitError::invalid(0, "compressed point array exhausted"));
            }
            let idx = u32::try_from(pt_cur)
                .map_err(|_| BitError::invalid(0, "point index overflows u32"))?;
            pt_cur = pt_cur
                .checked_add(1)
                .ok_or_else(|| BitError::invalid(0, "point cursor overflow"))?;
            return Ok((idx, true));
        }
        let &val = tess
            .point_references
            .get(ref_cur)
            .ok_or_else(|| BitError::invalid(0, "point_references exhausted"))?;
        ref_cur = ref_cur
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(0, "ref cursor overflow"))?;
        let val_usize = usize::try_from(val)
            .map_err(|_| BitError::invalid(0, "point reference overflows usize"))?;
        if val_usize >= pt_cur {
            return Err(BitError::invalid(
                0,
                format!("point reference {val} >= emitted count {pt_cur}"),
            ));
        }
        Ok((val, false))
    };

    for t in 0..tri_count {
        let mut gate = None;
        while let Some(cand) = stack.pop() {
            if edge_counts.get(cand.0, cand.1) < 2 {
                gate = Some(cand);
                break;
            }
        }
        let (first, second, third) = if let Some((g0, g1, far)) = gate {
            let (apex_idx, is_new) = next_point()?;
            if is_new {
                let lo = get_pt(&xyz, g0)?;
                let hi = get_pt(&xyz, g1)?;
                let fp = get_pt(&xyz, far)?;
                let off = take_offsets()?;
                let pos = reconstruct_apex(lo, hi, fp, off)?;
                set_pt(&mut xyz, apex_idx, pos)?;
            }
            (g0, g1, apex_idx)
        } else {
            let (a, new_a) = next_point()?;
            if new_a {
                let off = take_offsets()?;
                set_pt(&mut xyz, a, v_add(origin, off))?;
            }
            let (b, new_b) = next_point()?;
            if new_b {
                let pa = get_pt(&xyz, a)?;
                let off = take_offsets()?;
                set_pt(&mut xyz, b, v_add(pa, off))?;
            }
            let (c, new_c) = next_point()?;
            if new_c {
                let pa = get_pt(&xyz, a)?;
                let pb = get_pt(&xyz, b)?;
                let mid = v_mul(v_add(pa, pb), 0.5);
                let off = take_offsets()?;
                set_pt(&mut xyz, c, v_add(mid, off))?;
            }
            let (lo, hi) = if a < b { (a, b) } else { (b, a) };
            (lo, hi, c)
        };

        if first == second || third == first || third == second {
            return Err(BitError::invalid(
                0,
                "degenerate repeated vertex index in compressed triangle",
            ));
        }
        edge_counts.increment(first, second)?;
        edge_counts.increment(first, third)?;
        edge_counts.increment(second, third)?;

        let face = *tess
            .triangle_faces
            .get(t)
            .ok_or_else(|| BitError::invalid(0, "triangle_faces index out of range"))?;
        let face_usize = usize::try_from(face)
            .map_err(|_| BitError::invalid(0, "face index overflows usize"))?;

        let reversed_tri = if stored_normals {
            let pf = get_pt(&xyz, first)?;
            let ps = get_pt(&xyz, second)?;
            let pt = get_pt(&xyz, third)?;
            let planar = tess
                .is_face_planar
                .get(face_usize)
                .copied()
                .unwrap_or(false);
            let (n0, n1, n2) = if planar {
                let cached = face_normal.get(face_usize).copied().flatten();
                let ni = if let Some(existing) = cached {
                    existing
                } else {
                    let decoded = normal_state.decode_corner(first, pf, ps, pt)?;
                    if let Some(slot) = face_normal.get_mut(face_usize) {
                        *slot = Some(decoded);
                    }
                    decoded
                };
                (ni, ni, ni)
            } else {
                let a = normal_state.decode_corner(first, pf, ps, pt)?;
                let b = normal_state.decode_corner(second, pf, ps, pt)?;
                let c = normal_state.decode_corner(third, pf, ps, pt)?;
                (a, b, c)
            };
            let derived = cross(v_sub(pt, v_mul(v_add(pf, ps), 0.5)), v_sub(ps, pf));
            let ref_n = normal_state
                .normals
                .get(usize::try_from(n0).unwrap_or(normal_state.normals.len()))
                .copied()
                .ok_or_else(|| BitError::invalid(0, "decoded normal index missing"))?;
            let rev = dot(derived, ref_n) < 0.0;
            corner_normals.push(if rev { [n0, n1, n2] } else { [n0, n2, n1] });
            rev
        } else {
            tess.normal_is_reversed.get(t).copied().unwrap_or(false)
        };

        if tess.texture.is_some() {
            let has_tex = if tess.all_faces_have_texture {
                true
            } else if tess.has_faces {
                tess.face_has_texture
                    .get(face_usize)
                    .copied()
                    .unwrap_or(false)
            } else {
                tess.face_has_texture.first().copied().unwrap_or(false)
            };
            if has_tex && !tex_state.broken {
                let u0 = tex_state.next_corner(first);
                let u1 = tex_state.next_corner(second);
                let u2 = tex_state.next_corner(third);
                corner_uvs.push(if reversed_tri {
                    [u0, u1, u2]
                } else {
                    [u0, u2, u1]
                });
            } else {
                corner_uvs.push([MISSING_UV_INDEX; 3]);
            }
        }

        if has_colors && !colors_dropped {
            let color_on = tess.point_color_on_face.as_ref().is_some_and(|flags| {
                if tess.has_faces {
                    flags.get(face_usize).copied().unwrap_or(false)
                } else {
                    flags.first().copied().unwrap_or(false)
                }
            });
            if color_on {
                let end = col_cur.checked_add(15);
                if let Some(end_idx) = end.filter(|&e| e <= tess.point_colors.len()) {
                    let c0 = decode_point_color(&tess.point_colors, col_cur)?;
                    let c1 = decode_point_color(
                        &tess.point_colors,
                        col_cur.checked_add(5).unwrap_or(end_idx),
                    )?;
                    let c2 = decode_point_color(
                        &tess.point_colors,
                        col_cur.checked_add(10).unwrap_or(end_idx),
                    )?;
                    col_cur = end_idx;
                    corner_colors.push(if reversed_tri {
                        [c0, c1, c2]
                    } else {
                        [c0, c2, c1]
                    });
                } else {
                    colors_dropped = true;
                    corner_colors.clear();
                }
            } else {
                corner_colors.push([[255, 255, 255, 255]; 3]);
            }
        }

        let status = tess.edge_status.get(t).copied().unwrap_or(0) & 3;
        let (left_c, right_c) = if reversed_tri {
            (second, first)
        } else {
            (first, second)
        };
        if (status & 1) != 0 && edge_counts.get(right_c, third) < 2 {
            let (a, b) = if right_c < third {
                (right_c, third)
            } else {
                (third, right_c)
            };
            stack.push((a, b, left_c));
        }
        if (status & 2) != 0 && edge_counts.get(left_c, third) < 2 {
            let (a, b) = if left_c < third {
                (left_c, third)
            } else {
                (third, left_c)
            };
            stack.push((a, b, right_c));
        }

        triangles.push(if reversed_tri {
            [first, second, third]
        } else {
            [first, third, second]
        });
        face_of_triangle.push(face);
    }

    while let Some((a, b, _)) = stack.pop() {
        if edge_counts.get(a, b) < 2 {
            return Err(BitError::invalid(
                0,
                "open announced gate remaining after compressed decode",
            ));
        }
    }

    if flag_cur != tess.point_is_reference.len()
        || ref_cur != tess.point_references.len()
        || pt_cur != point_count
    {
        return Err(BitError::invalid(
            0,
            format!(
                "compressed point arrays not fully consumed (flag={flag_cur}/{}, ref={ref_cur}/{}, pts={pt_cur}/{point_count})",
                tess.point_is_reference.len(),
                tess.point_references.len()
            ),
        ));
    }
    if stored_normals
        && (normal_state.nbit_cur != tess.normal_binary_data.len()
            || normal_state.nang_cur != tess.normal_angles.len())
    {
        return Err(BitError::invalid(
            0,
            format!(
                "compressed normal arrays not fully consumed (bits={}/{}, angles={}/{})",
                normal_state.nbit_cur,
                tess.normal_binary_data.len(),
                normal_state.nang_cur,
                tess.normal_angles.len()
            ),
        ));
    }
    let mut texture_incomplete = tex_state.broken;
    if let Some(tex) = &tess.texture {
        if tex_state.bit_cur != tex_total_bits
            || tex_state.ref_cur != tex.references.len()
            || tex_state.pair_cur != uvs.len()
        {
            texture_incomplete = true;
        }
    }
    if has_colors && col_cur != tess.point_colors.len() {
        colors_dropped = true;
        corner_colors.clear();
    }

    Ok(CompressedGeometry {
        points: xyz,
        triangles,
        face_of_triangle,
        normals: normal_state.normals,
        corner_normals,
        uvs,
        corner_uvs,
        texture_incomplete,
        corner_colors,
        colors_dropped,
    })
}

fn try_filled_vec<T: Clone>(
    count: usize,
    value: T,
    label: &'static str,
) -> Result<Vec<T>, BitError> {
    let mut out = Vec::new();
    out.try_reserve_exact(count)
        .map_err(|_| BitError::invalid(0, format!("{label}: allocation failed")))?;
    out.extend((0..count).map(|_| value.clone()));
    Ok(out)
}

pub(crate) fn filled_vec<T: Clone>(count: usize, value: T) -> Vec<T> {
    let mut out = Vec::new();
    out.extend((0..count).map(|_| value.clone()));
    out
}

fn decode_point_color(raw: &[u8], offset: usize) -> Result<[u8; 4], BitError> {
    let has_alpha = *raw
        .get(offset)
        .ok_or_else(|| BitError::invalid(0, "color flag out of bounds"))?;
    let r = *raw
        .get(offset.checked_add(1).unwrap_or(raw.len()))
        .ok_or_else(|| BitError::invalid(0, "color red out of bounds"))?;
    let g = *raw
        .get(offset.checked_add(2).unwrap_or(raw.len()))
        .ok_or_else(|| BitError::invalid(0, "color green out of bounds"))?;
    let b = *raw
        .get(offset.checked_add(3).unwrap_or(raw.len()))
        .ok_or_else(|| BitError::invalid(0, "color blue out of bounds"))?;
    let a = if has_alpha != 0 {
        *raw.get(offset.checked_add(4).unwrap_or(raw.len()))
            .ok_or_else(|| BitError::invalid(0, "color alpha out of bounds"))?
    } else {
        255
    };
    Ok([r, g, b, a])
}

struct TexDecodeState<'a> {
    bit_data: &'a [u8],
    total_bits: usize,
    refs: &'a [u32],
    pair_count: usize,
    bit_cur: usize,
    ref_cur: usize,
    pair_cur: usize,
    pairs_of_pt: Vec<Vec<u32>>,
    broken: bool,
}

impl TexDecodeState<'_> {
    fn next_corner(&mut self, pidx: u32) -> u32 {
        if self.broken || self.bit_cur >= self.total_bits {
            self.broken = true;
            return MISSING_UV_INDEX;
        }
        let bi = self.bit_cur >> 3;
        let bo = self.bit_cur & 7;
        let Some(&byte) = self.bit_data.get(bi) else {
            self.broken = true;
            return MISSING_UV_INDEX;
        };
        let is_ref = ((byte >> bo) & 1) != 0;
        self.bit_cur = match self.bit_cur.checked_add(1) {
            Some(v) => v,
            None => {
                self.broken = true;
                return MISSING_UV_INDEX;
            }
        };
        let Ok(p_usize) = usize::try_from(pidx) else {
            self.broken = true;
            return MISSING_UV_INDEX;
        };
        if !is_ref {
            if self.pair_cur >= self.pair_count {
                self.broken = true;
                return MISSING_UV_INDEX;
            }
            let Ok(pair_u32) = u32::try_from(self.pair_cur) else {
                self.broken = true;
                return MISSING_UV_INDEX;
            };
            self.pair_cur = match self.pair_cur.checked_add(1) {
                Some(v) => v,
                None => {
                    self.broken = true;
                    return MISSING_UV_INDEX;
                }
            };
            if let Some(list) = self.pairs_of_pt.get_mut(p_usize) {
                list.push(pair_u32);
            }
            return pair_u32;
        }
        let Some(&ref_idx) = self.refs.get(self.ref_cur) else {
            self.broken = true;
            return MISSING_UV_INDEX;
        };
        self.ref_cur = match self.ref_cur.checked_add(1) {
            Some(v) => v,
            None => {
                self.broken = true;
                return MISSING_UV_INDEX;
            }
        };
        let Ok(ref_usize) = usize::try_from(ref_idx) else {
            self.broken = true;
            return MISSING_UV_INDEX;
        };
        let Some(val) = self
            .pairs_of_pt
            .get(p_usize)
            .and_then(|list| list.get(ref_usize))
            .copied()
        else {
            self.broken = true;
            return MISSING_UV_INDEX;
        };
        val
    }
}

struct NormalDecodeState<'a> {
    angle_step: f64,
    n_bits: &'a [bool],
    n_angles: &'a [u16],
    nbit_cur: usize,
    nang_cur: usize,
    v_state: Vec<u8>,
    v_normals: Vec<Vec<u32>>,
    normals: Vec<[f64; 3]>,
}

impl NormalDecodeState<'_> {
    fn decode_corner(
        &mut self,
        pidx: u32,
        pf: [f64; 3],
        ps: [f64; 3],
        pt: [f64; 3],
    ) -> Result<u32, BitError> {
        let p_usize = usize::try_from(pidx)
            .map_err(|_| BitError::invalid(0, "vertex index overflows usize"))?;
        let state = self
            .v_state
            .get(p_usize)
            .copied()
            .ok_or_else(|| BitError::invalid(0, "vertex state out of bounds"))?;
        if state == 0 {
            let several = read_nbit(self.n_bits, &mut self.nbit_cur)?;
            let ni = self.decode_normal(pf, ps, pt)?;
            if let Some(st) = self.v_state.get_mut(p_usize) {
                *st = if several { 2 } else { 1 };
            }
            if let Some(list) = self.v_normals.get_mut(p_usize) {
                list.push(ni);
            }
            return Ok(ni);
        }
        if state == 1 {
            return self
                .v_normals
                .get(p_usize)
                .and_then(|l| l.first())
                .copied()
                .ok_or_else(|| BitError::invalid(0, "missing single vertex normal"));
        }
        if !read_nbit(self.n_bits, &mut self.nbit_cur)? {
            let ni = self.decode_normal(pf, ps, pt)?;
            if let Some(list) = self.v_normals.get_mut(p_usize) {
                list.push(ni);
            }
            return Ok(ni);
        }
        let cnt = self
            .v_normals
            .get(p_usize)
            .map(Vec::len)
            .ok_or_else(|| BitError::invalid(0, "missing vertex normal stack"))?;
        if cnt == 0 {
            return Err(BitError::invalid(0, "empty vertex normal stack"));
        }
        let width = bits_to_store(cnt.checked_sub(1).map_or(0, |v| v));
        let mut back: usize = 0;
        for i in 0..width {
            if read_nbit(self.n_bits, &mut self.nbit_cur)? {
                back |= 1usize
                    .checked_shl(i)
                    .ok_or_else(|| BitError::invalid(0, "back-ref shift overflow"))?;
            }
        }
        if back >= cnt {
            return Err(BitError::invalid(
                0,
                format!("normal back-ref {back} >= {cnt}"),
            ));
        }
        let target = cnt
            .checked_sub(1)
            .and_then(|v| v.checked_sub(back))
            .ok_or_else(|| BitError::invalid(0, "normal back-ref index underflow"))?;
        self.v_normals
            .get(p_usize)
            .and_then(|l| l.get(target))
            .copied()
            .ok_or_else(|| BitError::invalid(0, "normal back-ref target missing"))
    }

    fn decode_normal(&mut self, pf: [f64; 3], ps: [f64; 3], pt: [f64; 3]) -> Result<u32, BitError> {
        let rev = read_nbit(self.n_bits, &mut self.nbit_cur)?;
        let xrev = read_nbit(self.n_bits, &mut self.nbit_cur)?;
        let yrev = read_nbit(self.n_bits, &mut self.nbit_cur)?;
        let a0 = *self
            .n_angles
            .get(self.nang_cur)
            .ok_or_else(|| BitError::invalid(0, "normal_angles exhausted"))?;
        let a1 = *self
            .n_angles
            .get(self.nang_cur.checked_add(1).unwrap_or(self.n_angles.len()))
            .ok_or_else(|| BitError::invalid(0, "normal_angles exhausted"))?;
        self.nang_cur = self
            .nang_cur
            .checked_add(2)
            .ok_or_else(|| BitError::invalid(0, "angle cursor overflow"))?;
        let theta = f64::from(a0) * self.angle_step;
        let phi = f64::from(a1) * self.angle_step;

        let v1 = prc_unitize(v_sub(ps, pf));
        let v2 = prc_unitize(v_sub(pt, pf));
        let v3 = prc_unitize(v_sub(pt, ps));
        let (x, z_raw) = match (v1, v2, v3) {
            (Some(u1), Some(u2), Some(u3)) => {
                let ang1 = prc_angle(u1, u2).unwrap_or(FRAC_PI_2);
                let ang2 = prc_angle(u3, v_neg(u1)).unwrap_or(FRAC_PI_2);
                let ang3 = prc_angle(v_neg(u2), v_neg(u3)).unwrap_or(FRAC_PI_2);
                let t1 = (ang1 - FRAC_PI_2).abs();
                let t2 = (ang2 - FRAC_PI_2).abs();
                let t3 = (ang3 - FRAC_PI_2).abs();
                if t1 < t2 && t1 < t3 {
                    (u1, cross(u1, u2))
                } else if t2 < t3 {
                    (u3, cross(v_neg(u3), u1))
                } else {
                    (v_neg(u2), cross(u2, u3))
                }
            }
            (u1_opt, u2_opt, u3_opt) => {
                let x = u3_opt.unwrap_or([1.0, 0.0, 0.0]);
                let z = match (u1_opt, u2_opt) {
                    (Some(u1), Some(u2)) => cross(u1, u2),
                    _ => [0.0, 0.0, 0.0],
                };
                (x, z)
            }
        };
        let mut zu = match prc_unitize(z_raw) {
            Some(v) => v,
            None => prc_make_ortho_rep(x).map_or([0.0, 0.0, 1.0], |(_, z)| z),
        };
        if rev {
            zu = v_neg(zu);
        }
        let yu = match prc_unitize(cross(zu, x)) {
            Some(v) => v,
            None => {
                if let Some((y, z)) = prc_make_ortho_rep(x) {
                    zu = z;
                    y
                } else {
                    zu = [0.0, 0.0, 1.0];
                    [0.0, 1.0, 0.0]
                }
            }
        };
        let ct = taylor_cos(theta);
        let st = taylor_sin(theta);
        let cp = taylor_cos(phi);
        let sp = taylor_sin(phi);
        let cx = if xrev { -ct * cp } else { ct * cp };
        let cy = if yrev { -st * cp } else { st * cp };
        let n = v_add(v_add(v_mul(x, cx), v_mul(yu, cy)), v_mul(zu, sp));
        let idx = u32::try_from(self.normals.len())
            .map_err(|_| BitError::invalid(0, "normal index overflows u32"))?;
        self.normals.push(n);
        Ok(idx)
    }
}

fn read_nbit(bits: &[bool], cur: &mut usize) -> Result<bool, BitError> {
    let &v = bits
        .get(*cur)
        .ok_or_else(|| BitError::invalid(0, "normal_binary_data exhausted"))?;
    *cur = cur
        .checked_add(1)
        .ok_or_else(|| BitError::invalid(0, "normal bit cursor overflow"))?;
    Ok(v)
}

fn reconstruct_apex(
    lo: [f64; 3],
    hi: [f64; 3],
    far: [f64; 3],
    off: [f64; 3],
) -> Result<[f64; 3], BitError> {
    let o = v_mul(v_add(lo, hi), 0.5);
    let x = prc_unitize(v_sub(lo, hi))
        .ok_or_else(|| BitError::invalid(0, "degenerate gate edge in compressed mesh"))?;
    let to_far = v_sub(far, o);
    let z_opt = prc_unitize(cross(x, to_far));
    let y_opt = z_opt.and_then(|z| prc_unitize(cross(z, x)));
    let (y, z) = match (y_opt, z_opt) {
        (Some(y), Some(z)) => (y, z),
        _ => {
            let (_, z_ortho) = prc_make_ortho_rep(x)
                .ok_or_else(|| BitError::invalid(0, "orthonormal fallback basis failed"))?;
            let y_ortho = prc_unitize(cross(z_ortho, x))
                .ok_or_else(|| BitError::invalid(0, "fallback y axis failed"))?;
            if dot(to_far, y_ortho) < 0.0 {
                (v_neg(y_ortho), v_neg(z_ortho))
            } else {
                (y_ortho, z_ortho)
            }
        }
    };
    let [ox, oy, oz] = off;
    Ok(v_add(
        v_add(v_add(o, v_mul(x, ox)), v_mul(y, oy)),
        v_mul(z, oz),
    ))
}

fn get_pt(pts: &[[f64; 3]], idx: u32) -> Result<[f64; 3], BitError> {
    let i = usize::try_from(idx).map_err(|_| BitError::invalid(0, "point index overflow"))?;
    pts.get(i)
        .copied()
        .ok_or_else(|| BitError::invalid(0, "point index out of bounds"))
}

fn set_pt(pts: &mut [[f64; 3]], idx: u32, pos: [f64; 3]) -> Result<(), BitError> {
    let i = usize::try_from(idx).map_err(|_| BitError::invalid(0, "point index overflow"))?;
    let cell = pts
        .get_mut(i)
        .ok_or_else(|| BitError::invalid(0, "point index out of bounds"))?;
    *cell = pos;
    Ok(())
}

#[inline]
fn v_add([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> [f64; 3] {
    [ax + bx, ay + by, az + bz]
}

#[inline]
fn v_sub([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> [f64; 3] {
    [ax - bx, ay - by, az - bz]
}

#[inline]
fn v_mul([ax, ay, az]: [f64; 3], s: f64) -> [f64; 3] {
    [ax * s, ay * s, az * s]
}

#[inline]
fn v_neg([ax, ay, az]: [f64; 3]) -> [f64; 3] {
    [-ax, -ay, -az]
}

/// Reproduces the PRC compressed-mesh length calculation: float32-rounded
/// squared sum followed by Newton iteration.
fn prc_length(v: [f64; 3]) -> f64 {
    let sq = dot(v, v);
    // Cast to binary32 to match the reference quantizer rounding contract.
    let fsum = {
        let bits = f64_to_f32_round(sq);
        if !bits.is_finite() {
            return f64::INFINITY;
        }
        f64::from(bits)
    };
    if fsum <= 0.0 {
        return 0.0;
    }
    let exp = (fsum.to_bits() >> 52) & 0x7FF;
    let unbiased = i32::try_from(exp)
        .unwrap_or(1023)
        .checked_sub(1023)
        .unwrap_or(0);
    let half_exp = unbiased.div_euclid(2);
    let mut x = f64::from_bits(
        u64::try_from(half_exp.checked_add(1023).unwrap_or(1023)).unwrap_or(1023) << 52,
    );
    if !(x > 0.0 && x.is_finite()) {
        x = fsum.sqrt();
    }
    for _ in 0..SQRT_MAX_ITERS {
        let nxt = 0.5 * (x + (fsum / x));
        if nxt == x {
            break;
        }
        x = nxt;
    }
    x
}

#[inline]
fn f64_to_f32_round(v: f64) -> f32 {
    if v.is_nan() {
        return f32::NAN;
    }
    let max_f32 = f64::from(f32::MAX);
    if v > max_f32 {
        return f32::INFINITY;
    }
    if v < -max_f32 {
        return f32::NEG_INFINITY;
    }
    // `f64::to_bits` round-to-nearest-even to binary32 without an `as` cast.
    let bits = v.to_bits();
    let sign = u32::try_from((bits >> 63) << 31).unwrap_or(0);
    let exp64 = i32::try_from((bits >> 52) & 0x7FF).unwrap_or(0);
    let frac64 = bits & 0x000F_FFFF_FFFF_FFFF;
    if exp64 == 0 {
        return f32::from_bits(sign);
    }
    let unbiased = exp64.checked_sub(1023).map_or(0, |v| v);
    let exp32 = unbiased.checked_add(127).unwrap_or(0);
    if exp32 >= 255 {
        return f32::from_bits(sign | 0x7F80_0000);
    }
    if exp32 <= 0 {
        let shift_i32 = 1i32.checked_sub(exp32).map_or(0, |v| v);
        if shift_i32 > 24 {
            return f32::from_bits(sign);
        }
        let mant = frac64 | (1u64 << 52);
        let shift = u32::try_from(shift_i32.checked_add(29).unwrap_or(53)).unwrap_or(53);
        let main = mant >> shift;
        let rem_mask = 1u64
            .checked_shl(shift)
            .and_then(|x| x.checked_sub(1))
            .unwrap_or(0);
        let rem = mant & rem_mask;
        let half = 1u64
            .checked_shl(shift.checked_sub(1).map_or(0, |v| v))
            .unwrap_or(0);
        let rounded = if rem > half || (rem == half && (main & 1) != 0) {
            main.checked_add(1).unwrap_or(main)
        } else {
            main
        };
        return f32::from_bits(sign | u32::try_from(rounded).unwrap_or(0));
    }
    let main = u32::try_from(frac64 >> 29).unwrap_or(0);
    let rem = frac64 & 0x1FFF_FFFF;
    let half = 0x1000_0000;
    let rounded = if rem > half || (rem == half && (main & 1) != 0) {
        main.checked_add(1).unwrap_or(main)
    } else {
        main
    };
    let e_bits = u32::try_from(exp32).unwrap_or(0) << 23;
    f32::from_bits(sign | e_bits.checked_add(rounded).unwrap_or(e_bits))
}

fn prc_unitize(v: [f64; 3]) -> Option<[f64; 3]> {
    let len = prc_length(v);
    if len.is_nan() || len < MIN_VECTOR_LENGTH {
        return None;
    }
    let [vx, vy, vz] = v;
    Some([vx / len, vy / len, vz / len])
}

fn prc_angle(a: [f64; 3], b: [f64; 3]) -> Option<f64> {
    let la = prc_length(a);
    let lb = prc_length(b);
    if la.is_nan() || lb.is_nan() || la < MIN_VECTOR_LENGTH || lb < MIN_VECTOR_LENGTH {
        return None;
    }
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    let ua = [ax / la, ay / la, az / la];
    let ub = [bx / lb, by / lb, bz / lb];
    let cosine = dot(ua, ub).clamp(-1.0 + ANGLE_DOT_CLAMP_EPS, 1.0 - ANGLE_DOT_CLAMP_EPS);
    Some(cosine.acos())
}

fn prc_make_ortho_rep(x: [f64; 3]) -> Option<([f64; 3], [f64; 3])> {
    let xu = prc_unitize(x)?;
    let z = match prc_unitize(cross(xu, [0.0, 1.0, 0.0])) {
        Some(v) => v,
        None => prc_unitize(cross(xu, [1.0, 0.0, 0.0]))?,
    };
    let y = prc_unitize(cross(z, xu))?;
    Some((y, z))
}

fn taylor_sin_series(a: f64) -> f64 {
    let a2 = a * a;
    a * (1.0 - (a2 / 6.0) * (1.0 - (a2 / 20.0) * (1.0 - (a2 / 42.0))))
}

fn taylor_cos_series(a: f64) -> f64 {
    let a2 = a * a;
    1.0 - (a2 / 2.0) * (1.0 - (a2 / 12.0) * (1.0 - (a2 / 30.0)))
}

fn taylor_sin(a: f64) -> f64 {
    if a > FRAC_PI_4 {
        taylor_cos_series(FRAC_PI_2 - a)
    } else {
        taylor_sin_series(a)
    }
}

fn taylor_cos(a: f64) -> f64 {
    if a > FRAC_PI_4 {
        taylor_sin_series(FRAC_PI_2 - a)
    } else {
        taylor_cos_series(a)
    }
}

fn bits_to_store(value: usize) -> u32 {
    let mut bits: u32 = 1;
    let mut reach: usize = 1;
    while value > reach {
        let Some(next_r) = reach.checked_mul(2) else {
            break;
        };
        reach = next_r;
        bits = bits.checked_add(1).unwrap_or(bits);
    }
    bits
}
