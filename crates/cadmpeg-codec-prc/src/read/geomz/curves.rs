// SPDX-License-Identifier: Apache-2.0
//! Compressed points, vertices, dual iso/ana reference tables, and compressed
//! curves (`Line`, `Circle`, `BsplineHermiteCurve`, `CompositeCurve`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{u64_from_index, DecodeContext};

use crate::bits::{BitError, BitReader};
use crate::model::common::prc_type;
use crate::model::geom::BaseTopology;

use crate::model::geomz::{
    CompressedCircle, CompressedComposite, CompressedCurve, CompressedCurveEnds,
    CompressedCurveKind, CompressedHermite,
};

/// Maximum nesting depth permitted for recursive composite curves.
// resource-cap: MAX_CURVE_NESTING = 1
const MAX_CURVE_NESTING: usize = 64;

/// Compressed curve tag values (`is_curve == true`).
pub(super) const HCG_LINE: u8 = 0;
pub(super) const HCG_CIRCLE: u8 = 1;
pub(super) const HCG_HERMITE: u8 = 2;
pub(super) const HCG_ELLIPSE: u8 = 12;
pub(super) const HCG_COMPOSITE: u8 = 13;

/// The isoparametric constructs the reader stands in.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct IsoScope {
    pub(super) face: bool,
    pub(super) spline: bool,
}

/// Shared dual-range numbering state for one compressed body.
pub(super) struct CompressedRefState {
    pub(super) body_tolerance: f64,
    pub(super) point_tolerance: f64,
    pub(super) ref_bits: u32,
    pub(super) iso_vertex_refs: u32,
    pub(super) iso_edge_refs: u32,
    pub(super) is_wire: bool,
    pub(super) iso: IsoScope,
    pub(super) curve_trimming_face: bool,
    pub(super) curve_depth: usize,
    pub(super) vertices: Vec<[f64; 3]>,
    pub(super) vertex_tolerances: Vec<Option<f64>>,
    iso_vertex_ids: Vec<usize>,
    ana_vertex_ids: Vec<usize>,
    pub(super) curves: Vec<CompressedCurve>,
    iso_curve_ids: Vec<usize>,
    ana_curve_ids: Vec<usize>,
}

impl CompressedRefState {
    pub(super) fn new(
        body_tolerance: f64,
        ref_bits: u32,
        iso_vertex_refs: u32,
        iso_edge_refs: u32,
        is_wire: bool,
    ) -> Result<Self, BitError> {
        if !body_tolerance.is_finite() || body_tolerance <= 0.0 {
            return Err(BitError::invalid(
                0,
                format!("compressed body tolerance {body_tolerance} is not positive finite"),
            ));
        }
        if ref_bits > 32 {
            return Err(BitError::invalid(
                0,
                format!("compressed body ref_bits {ref_bits} exceeds 32"),
            ));
        }
        let point_tolerance = body_tolerance / 100.0;
        if !point_tolerance.is_finite() || point_tolerance <= 0.0 {
            return Err(BitError::invalid(
                0,
                format!("compressed point tolerance {point_tolerance} underflowed"),
            ));
        }
        Ok(Self {
            body_tolerance,
            point_tolerance,
            ref_bits,
            iso_vertex_refs,
            iso_edge_refs,
            is_wire,
            iso: IsoScope::default(),
            curve_trimming_face: !is_wire,
            curve_depth: 0,
            vertices: Vec::new(),
            vertex_tolerances: Vec::new(),
            iso_vertex_ids: Vec::new(),
            ana_vertex_ids: Vec::new(),
            curves: Vec::new(),
            iso_curve_ids: Vec::new(),
            ana_curve_ids: Vec::new(),
        })
    }

    /// Registers a vertex position in the active range (`iso` vs `ana`).
    /// When `iso_vertex_refs == 0`, both ranges merge into one zero-based sequence.
    pub(super) fn push_vertex(
        &mut self,
        bit_pos: usize,
        point: [f64; 3],
        explicit_tol: Option<f64>,
    ) -> Result<usize, BitError> {
        let vid = self.vertices.len();
        if self.iso.face && !self.is_wire && self.iso_vertex_refs > 0 {
            let max_iso = usize::try_from(self.iso_vertex_refs)
                .map_err(|_| BitError::invalid(bit_pos, "iso_vertex_refs overflows usize"))?;
            if self.iso_vertex_ids.len() >= max_iso {
                return Err(BitError::invalid(
                    bit_pos,
                    format!("iso vertex count exceeded declared {max_iso}"),
                ));
            }
            self.iso_vertex_ids.push(vid);
        } else {
            self.ana_vertex_ids.push(vid);
        }
        self.vertices.push(point);
        self.vertex_tolerances.push(explicit_tol);
        Ok(vid)
    }

    pub(super) fn resolve_vertex(&self, bit_pos: usize, ref_no: u32) -> Result<usize, BitError> {
        if ref_no < self.iso_vertex_refs {
            let idx = usize::try_from(ref_no)
                .map_err(|_| BitError::invalid(bit_pos, "vertex ref overflows usize"))?;
            self.iso_vertex_ids.get(idx).copied().ok_or_else(|| {
                BitError::invalid(
                    bit_pos,
                    format!(
                        "iso vertex ref {ref_no} not stored ({}/{})",
                        self.iso_vertex_ids.len(),
                        self.iso_vertex_refs
                    ),
                )
            })
        } else {
            let idx_u32 = ref_no
                .checked_sub(self.iso_vertex_refs)
                .ok_or_else(|| BitError::invalid(bit_pos, "ana vertex ref underflow"))?;
            let idx = usize::try_from(idx_u32)
                .map_err(|_| BitError::invalid(bit_pos, "vertex ref overflows usize"))?;
            self.ana_vertex_ids.get(idx).copied().ok_or_else(|| {
                BitError::invalid(
                    bit_pos,
                    format!(
                        "ana vertex ref {ref_no} not stored (iso_base={}, stored={})",
                        self.iso_vertex_refs,
                        self.ana_vertex_ids.len()
                    ),
                )
            })
        }
    }

    /// Reserves a curve table slot in the active range before parsing inline
    /// sub-curves (composite curves append their members after claiming their own slot).
    pub(super) fn reserve_curve_slot(&mut self, bit_pos: usize) -> Result<usize, BitError> {
        let cid = self.curves.len();
        if self.iso.face && !self.is_wire && self.iso_edge_refs > 0 {
            let max_iso = usize::try_from(self.iso_edge_refs)
                .map_err(|_| BitError::invalid(bit_pos, "iso_edge_refs overflows usize"))?;
            if self.iso_curve_ids.len() >= max_iso {
                return Err(BitError::invalid(
                    bit_pos,
                    format!("iso curve count exceeded declared {max_iso}"),
                ));
            }
            self.iso_curve_ids.push(cid);
        } else {
            self.ana_curve_ids.push(cid);
        }
        self.curves.push(CompressedCurve {
            kind: CompressedCurveKind::Line,
            ends: CompressedCurveEnds::Omitted,
        });
        Ok(cid)
    }

    pub(super) fn resolve_curve(&self, bit_pos: usize, ref_no: u32) -> Result<usize, BitError> {
        if ref_no < self.iso_edge_refs {
            let idx = usize::try_from(ref_no)
                .map_err(|_| BitError::invalid(bit_pos, "curve ref overflows usize"))?;
            self.iso_curve_ids.get(idx).copied().ok_or_else(|| {
                BitError::invalid(
                    bit_pos,
                    format!(
                        "iso curve ref {ref_no} not stored ({}/{})",
                        self.iso_curve_ids.len(),
                        self.iso_edge_refs
                    ),
                )
            })
        } else {
            let idx_u32 = ref_no
                .checked_sub(self.iso_edge_refs)
                .ok_or_else(|| BitError::invalid(bit_pos, "ana curve ref underflow"))?;
            let idx = usize::try_from(idx_u32)
                .map_err(|_| BitError::invalid(bit_pos, "curve ref overflows usize"))?;
            self.ana_curve_ids.get(idx).copied().ok_or_else(|| {
                BitError::invalid(
                    bit_pos,
                    format!(
                        "ana curve ref {ref_no} not stored (iso_base={}, stored={})",
                        self.iso_edge_refs,
                        self.ana_curve_ids.len()
                    ),
                )
            })
        }
    }
}

/// Reads a `CompressedPoint` scaled by `tolerance` (`body_tol / 100`).
/// Widths `1..=30` store quantized coordinates; `31`/`32` store three plain
/// doubles; `0` and `33..=63` encode a tagged `UniqueVertex` (`144`).
pub(super) fn read_compressed_point<F>(
    reader: &mut BitReader<'_>,
    tolerance: f64,
    read_base_topo: &mut F,
) -> Result<([f64; 3], Option<f64>), BitError>
where
    F: FnMut(&mut BitReader<'_>) -> Result<BaseTopology, BitError>,
{
    let start = reader.bit_pos();
    let width = reader.read_u32_varbits(6)?;
    if (1..=30).contains(&width) {
        let p = reader.read_point_varbits(width, tolerance)?;
        if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
            return Err(BitError::invalid(start, "quantized point is not finite"));
        }
        return Ok((p, None));
    }
    if width == 31 || width == 32 {
        let p = reader.read_vec3()?;
        if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
            return Err(BitError::invalid(
                start,
                "full-precision point is not finite",
            ));
        }
        return Ok((p, None));
    }
    let tag_pos = reader.bit_pos();
    let tag = reader.read_u32()?;
    if tag != prc_type::TOPO_UNIQUE_VERTEX {
        return Err(BitError::invalid(
            tag_pos,
            format!("expected UniqueVertex (144) for point width {width}, got {tag}"),
        ));
    }
    let _base = read_base_topo(reader)?;
    let p = reader.read_vec3()?;
    let explicit_tol = if reader.read_bool()? {
        Some(reader.read_double()?)
    } else {
        None
    };
    if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
        return Err(BitError::invalid(start, "UniqueVertex point is not finite"));
    }
    Ok((p, explicit_tol))
}

/// Reads a `CompressedVertex` (either a newly stored point or a table reference).
pub(super) fn read_compressed_vertex<F>(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    state: &mut CompressedRefState,
    read_base_topo: &mut F,
) -> Result<usize, BitError>
where
    F: FnMut(&mut BitReader<'_>) -> Result<BaseTopology, BitError>,
{
    let start = reader.bit_pos();
    let not_already_stored = reader.read_bool()?;
    if not_already_stored {
        ctx.charge_entities(1, "PRC compressed vertex")?;
        let (pt, tol) = read_compressed_point(reader, state.point_tolerance, read_base_topo)?;
        state.push_vertex(start, pt, tol)
    } else {
        let ref_no = reader.read_u32_varbits(state.ref_bits)?;
        state.resolve_vertex(start, ref_no)
    }
}

/// Reads `StartEndData` according to `iso_spline` and `curve_trimming_face`.
pub(super) fn read_start_end_data<F>(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    state: &mut CompressedRefState,
    read_base_topo: &mut F,
) -> Result<CompressedCurveEnds, BitError>
where
    F: FnMut(&mut BitReader<'_>) -> Result<BaseTopology, BitError>,
{
    if state.iso.spline {
        return Ok(CompressedCurveEnds::Omitted);
    }
    if state.curve_trimming_face {
        let start = read_compressed_vertex(reader, ctx, state, read_base_topo)?;
        let end = read_compressed_vertex(reader, ctx, state, read_base_topo)?;
        Ok(CompressedCurveEnds::Vertices { start, end })
    } else {
        let (start, _) = read_compressed_point(reader, state.point_tolerance, read_base_topo)?;
        let (end, _) = read_compressed_point(reader, state.point_tolerance, read_base_topo)?;
        Ok(CompressedCurveEnds::Points { start, end })
    }
}

/// Reads a `PRC_HCG_Circle` body after its entity tag (or with no tag when
/// `state.iso.spline` is true).
pub(super) fn read_circle_body<F>(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    state: &mut CompressedRefState,
    read_base_topo: &mut F,
) -> Result<CompressedCurve, BitError>
where
    F: FnMut(&mut BitReader<'_>) -> Result<BaseTopology, BitError>,
{
    let is_particular = reader.read_bool()?;
    if is_particular {
        let full = reader.read_bool()?;
        let ends = read_start_end_data(reader, ctx, state, read_base_topo)?;
        if full {
            let (center, _) = read_compressed_point(reader, state.point_tolerance, read_base_topo)?;
            let (normal, _) = read_compressed_point(reader, state.point_tolerance, read_base_topo)?;
            Ok(CompressedCurve {
                kind: CompressedCurveKind::Circle(CompressedCircle::ParticularFull {
                    center,
                    normal,
                }),
                ends,
            })
        } else {
            let (middle, _) = read_compressed_point(reader, state.point_tolerance, read_base_topo)?;
            Ok(CompressedCurve {
                kind: CompressedCurveKind::Circle(CompressedCircle::ParticularHalf { middle }),
                ends,
            })
        }
    } else {
        let ends = read_start_end_data(reader, ctx, state, read_base_topo)?;
        let (center, _) = read_compressed_point(reader, state.point_tolerance, read_base_topo)?;
        let over_half_turn = reader.read_bool()?;
        Ok(CompressedCurve {
            kind: CompressedCurveKind::Circle(CompressedCircle::General {
                center,
                over_half_turn,
            }),
            ends,
        })
    }
}

fn read_hermite_vectors(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    count: usize,
    bits: u32,
    tolerance: f64,
    label: &'static str,
) -> Result<Vec<[f64; 3]>, BitError> {
    let start = reader.bit_pos();
    if count == 0 {
        return Ok(Vec::new());
    }
    if bits == 0 {
        return Err(BitError::invalid(
            start,
            format!("{label} bit width is zero"),
        ));
    }
    let min_bits = if bits > 30 {
        count
            .checked_mul(3)
            .ok_or_else(|| BitError::invalid(start, "hermite bit count overflow"))?
    } else {
        let b_usize = usize::try_from(bits)
            .map_err(|_| BitError::invalid(start, "hermite bit width overflows usize"))?;
        count
            .checked_mul(b_usize)
            .and_then(|v| v.checked_mul(3))
            .ok_or_else(|| BitError::invalid(start, "hermite bit count overflow"))?
    };
    if min_bits > reader.bits_left() {
        return Err(BitError::truncated(
            start,
            format!(
                "{label} count {count} requires >= {min_bits} bits ({} left)",
                reader.bits_left()
            ),
        ));
    }
    ctx.charge_entities(u64_from_index(count), label)?;
    let mut out = Vec::new();
    out.try_reserve_exact(count)
        .map_err(|_| BitError::invalid(start, "hermite vector allocation failed"))?;
    if bits > 30 {
        for _ in 0..count {
            let v = reader.read_vec3()?;
            if !v[0].is_finite() || !v[1].is_finite() || !v[2].is_finite() {
                return Err(BitError::invalid(
                    reader.bit_pos(),
                    "non-finite hermite vector",
                ));
            }
            out.push(v);
        }
    } else {
        for _ in 0..count {
            let v = reader.read_point_varbits(bits, tolerance)?;
            if !v[0].is_finite() || !v[1].is_finite() || !v[2].is_finite() {
                return Err(BitError::invalid(
                    reader.bit_pos(),
                    "non-finite hermite vector",
                ));
            }
            out.push(v);
        }
    }
    Ok(out)
}

fn read_hermite_body<F>(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    state: &mut CompressedRefState,
    read_base_topo: &mut F,
) -> Result<CompressedCurve, BitError>
where
    F: FnMut(&mut BitReader<'_>) -> Result<BaseTopology, BitError>,
{
    let start = reader.bit_pos();
    let ends = read_start_end_data(reader, ctx, state, read_base_topo)?;
    let count_width = reader.read_u32_varbits(4)?;
    let npts_u32 = reader.read_u32_varbits(count_width)?;
    let point_bits = reader.read_u32_varbits(6)?;
    let npts = usize::try_from(npts_u32)
        .map_err(|_| BitError::invalid(start, "hermite point count overflows usize"))?;
    if npts < 2 || npts > reader.bits_left() {
        return Err(BitError::invalid(
            start,
            format!(
                "hermite point count {npts} out of range (bits_left={})",
                reader.bits_left()
            ),
        ));
    }
    // Interior point deltas and tangents scale by `body_tol / 2` (`50 * point_tol`).
    let hermite_tol = state.body_tolerance * 0.5;
    let inner_count = npts
        .checked_sub(2)
        .ok_or_else(|| BitError::invalid(start, "hermite point count underflow"))?;
    let inner_deltas = read_hermite_vectors(
        reader,
        ctx,
        inner_count,
        point_bits,
        hermite_tol,
        "PRC compressed hermite inner points",
    )?;
    let tangent_bits = reader.read_u32_varbits(6)?;
    let tangents = read_hermite_vectors(
        reader,
        ctx,
        npts,
        tangent_bits,
        hermite_tol,
        "PRC compressed hermite tangents",
    )?;
    Ok(CompressedCurve {
        kind: CompressedCurveKind::Hermite(CompressedHermite {
            inner_deltas,
            tangents,
        }),
        ends,
    })
}

fn read_composite_body<F>(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    state: &mut CompressedRefState,
    read_base_topo: &mut F,
) -> Result<CompressedCurve, BitError>
where
    F: FnMut(&mut BitReader<'_>) -> Result<BaseTopology, BitError>,
{
    let start = reader.bit_pos();
    if state.curve_depth >= MAX_CURVE_NESTING {
        return Err(BitError::invalid(
            start,
            format!("composite curve nesting exceeded {MAX_CURVE_NESTING}"),
        ));
    }
    let ends = read_start_end_data(reader, ctx, state, read_base_topo)?;
    let dimension = reader.read_u32()?;
    let is_closed = reader.read_bool()?;
    let count = reader.read_length(1)?;
    ctx.charge_entities(u64_from_index(count), "PRC compressed composite members")?;
    let mut members = Vec::new();
    members
        .try_reserve_exact(count)
        .map_err(|_| BitError::invalid(start, "composite members allocation failed"))?;

    state.curve_depth = state
        .curve_depth
        .checked_add(1)
        .ok_or_else(|| BitError::invalid(start, "composite curve depth overflow"))?;
    let saved_trim = state.curve_trimming_face;
    // Sub-curves of a composite store point endpoints even on compressed faces.
    state.curve_trimming_face = false;
    let res = (|| -> Result<(), BitError> {
        for _ in 0..count {
            let member = read_ref_or_curve(reader, ctx, state, read_base_topo)?;
            members.push(member);
        }
        Ok(())
    })();
    state.curve_trimming_face = saved_trim;
    state.curve_depth = state.curve_depth.checked_sub(1).map_or(0, |v| v);
    res?;

    Ok(CompressedCurve {
        kind: CompressedCurveKind::Composite(CompressedComposite {
            dimension,
            is_closed,
            members,
        }),
        ends,
    })
}

/// Decodes a curve body given its already-consumed compressed curve tag `kind`.
pub(super) fn read_curve_body<F>(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    state: &mut CompressedRefState,
    kind: u8,
    read_base_topo: &mut F,
) -> Result<CompressedCurve, BitError>
where
    F: FnMut(&mut BitReader<'_>) -> Result<BaseTopology, BitError>,
{
    match kind {
        HCG_LINE => {
            let ends = read_start_end_data(reader, ctx, state, read_base_topo)?;
            Ok(CompressedCurve {
                kind: CompressedCurveKind::Line,
                ends,
            })
        }
        HCG_CIRCLE => read_circle_body(reader, ctx, state, read_base_topo),
        HCG_HERMITE => read_hermite_body(reader, ctx, state, read_base_topo),
        HCG_COMPOSITE => read_composite_body(reader, ctx, state, read_base_topo),
        HCG_ELLIPSE => Err(BitError::unsupported(
            reader.bit_pos(),
            "compressed ellipse (code 12) has no defined payload layout",
        )),
        other => Err(BitError::invalid(
            reader.bit_pos(),
            format!("unknown compressed curve code {other}"),
        )),
    }
}

/// Reads an inline `CompressedCurve` (entity tag followed by payload) and
/// appends it to `state.curves`, returning its curve table index.
pub(super) fn read_inline_curve<F>(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    state: &mut CompressedRefState,
    read_base_topo: &mut F,
) -> Result<usize, BitError>
where
    F: FnMut(&mut BitReader<'_>) -> Result<BaseTopology, BitError>,
{
    let start = reader.bit_pos();
    let tag = reader.read_compressed_entity_type()?;
    if !tag.is_curve {
        return Err(BitError::invalid(
            start,
            format!("expected compressed curve tag, got face tag {}", tag.kind),
        ));
    }
    ctx.charge_entities(1, "PRC compressed curve")?;
    let cid = state.reserve_curve_slot(start)?;
    let curve = read_curve_body(reader, ctx, state, tag.kind, read_base_topo)?;
    if let Some(slot) = state.curves.get_mut(cid) {
        *slot = curve;
    }
    Ok(cid)
}

/// Reads `RefOrCompressedCurve`, returning an index into `state.curves`.
pub(super) fn read_ref_or_curve<F>(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    state: &mut CompressedRefState,
    read_base_topo: &mut F,
) -> Result<usize, BitError>
where
    F: FnMut(&mut BitReader<'_>) -> Result<BaseTopology, BitError>,
{
    let start = reader.bit_pos();
    let not_already_stored = reader.read_bool()?;
    if not_already_stored {
        read_inline_curve(reader, ctx, state, read_base_topo)
    } else {
        let ref_no = reader.read_u32_varbits(state.ref_bits)?;
        state.resolve_curve(start, ref_no)
    }
}
