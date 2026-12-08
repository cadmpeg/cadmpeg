// SPDX-License-Identifier: Apache-2.0
//! Emitted NURBS carriers, counted arrays, and their exact-read spans.
//!
//! The emitter writes NURBS curves and surfaces as a wrapper (`00 86` /
//! `00 7c`), a descriptor (`00 88` / `00 7e`), and shared value arrays
//! (`00 2d`/`00 80`/`00 7f` expanded, or compact tag-zero records). The reader
//! assembles the control points, knots, and multiplicities through
//! [`crate::geometry::nurbs`] and reports the exact body-relative extent of
//! the wrapper, descriptor, and semantic array lanes for the ledger.
//!
//! The `B_CURVE` and type-45 header offsets come from
//! `docs/layouts/parasolid.toml`; the descriptor offsets are the §6.2
//! tag-relative offsets less the two-byte type tag.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{index_from_u32, View};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface};
use cadmpeg_ir::units::FinitePoint3;

use crate::layout::{b_curve_short as b_curve, bspline_vertices_header as arr_hdr};
use crate::xt::emitted::topology::word_at;
use crate::xt::encode::{metres, weighted_metres};

/// One retained-array write a host patch applies without changing the storage
/// shape.
#[derive(Debug, Clone)]
pub struct ArrayWrite {
    /// Body-relative offset of the first f64 slot.
    pub start: usize,
    /// The values to store, in slot order.
    pub values: Vec<f64>,
}

/// Byte length of a type-45 value-array header after its type tag.
pub const ARRAY_HEADER_LEN: usize = arr_hdr::LEN;

/// Byte length of a short `B_CURVE` payload after its type tag.
pub const B_CURVE_SHORT_LEN: usize = b_curve::LEN;

/// Offsets of a compact tag-zero value array.
pub(crate) mod compact_arr {
    /// Record layout constant.
    pub(crate) const COUNT: usize = 1;
    /// Record layout constant.
    pub(crate) const ATTR: usize = 2;
}

/// Offsets of the type-136 curve descriptor after its type tag.
pub(crate) mod curve_desc {
    /// Record layout constant.
    pub(crate) const ATTR: usize = 0;
    /// Record layout constant.
    pub(crate) const DEGREE: usize = 2;
    /// Record layout constant.
    pub(crate) const CONTROL_COUNT: usize = 4;
    /// Record layout constant.
    pub(crate) const DIMENSION: usize = 8;
    /// Record layout constant.
    pub(crate) const KNOT_COUNT: usize = 10;
    /// Record layout constant.
    pub(crate) const PERIODIC: usize = 15;
    /// Record layout constant.
    pub(crate) const RATIONAL: usize = 17;
    /// Record layout constant.
    pub(crate) const CONTROL_ATTR: usize = 19;
    /// Record layout constant.
    pub(crate) const MULTIPLICITY_ATTR: usize = 21;
    /// Record layout constant.
    pub(crate) const KNOT_ATTR: usize = 23;
}

/// Offsets of the type-126 surface descriptor after its type tag.
pub(crate) mod surf_desc {
    /// Record layout constant.
    pub(crate) const LEN: usize = 42;
    /// Record layout constant.
    pub(crate) const ATTR: usize = 0;
    /// Record layout constant.
    pub(crate) const U_PERIODIC: usize = 2;
    /// Record layout constant.
    pub(crate) const V_PERIODIC: usize = 3;
    /// Record layout constant.
    pub(crate) const U_DEGREE: usize = 4;
    /// Record layout constant.
    pub(crate) const V_DEGREE: usize = 6;
    /// Record layout constant.
    pub(crate) const U_POLE_COUNT: usize = 8;
    /// Record layout constant.
    pub(crate) const V_POLE_COUNT: usize = 12;
    /// Record layout constant.
    pub(crate) const U_KNOT_TYPE: usize = 16;
    /// Record layout constant.
    pub(crate) const V_KNOT_TYPE: usize = 17;
    /// Record layout constant.
    pub(crate) const U_DISTINCT_KNOT_COUNT: usize = 18;
    /// Record layout constant.
    pub(crate) const V_DISTINCT_KNOT_COUNT: usize = 22;
    /// Record layout constant.
    pub(crate) const RATIONAL: usize = 26;
    /// Record layout constant.
    pub(crate) const U_CLOSED: usize = 27;
    /// Record layout constant.
    pub(crate) const V_CLOSED: usize = 28;
    /// Record layout constant.
    pub(crate) const SURFACE_FORM: usize = 29;
    /// Record layout constant.
    pub(crate) const VERTEX_DIM: usize = 30;
    /// Record layout constant.
    pub(crate) const ARRAY_REFS: usize = 32;
}

#[derive(Debug, Default)]
struct Arrays {
    f64s: HashMap<u32, Vec<f64>>,
    u16s: HashMap<u32, Vec<u16>>,
    compact: HashMap<u32, Vec<CompactArray>>,
}

#[derive(Debug, Clone, Copy)]
struct CompactArray {
    values_at: usize,
    count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ArraySpan {
    start: usize,
    count: usize,
}

#[derive(Debug)]
struct CurveDescriptor {
    degree: u32,
    control_count: usize,
    dimension: usize,
    /// The descriptor's `rational` logical, which tells a rational
    /// two-dimensional curve (`dimension` 3: `u·w v·w w`) from a polynomial
    /// model-space one with the same `dimension`.
    rational: bool,
    control_attr: u32,
    knot_attr: u32,
}

impl CurveDescriptor {
    /// A model-space curve: `x y z`, or `x·w y·w z·w w`.
    fn spatial(&self) -> bool {
        self.dimension == 4 || (self.dimension == 3 && !self.rational)
    }
}

#[derive(Debug, Clone, Copy)]
struct SurfaceDescriptor {
    attr: u32,
    u_periodic: bool,
    v_periodic: bool,
    u_degree: u32,
    v_degree: u32,
    u_count: usize,
    v_count: usize,
    u_knot_count: usize,
    v_knot_count: usize,
    dimension: usize,
    refs: [u32; 5],
}

/// Largest value count one retained array may declare.
// resource-cap: MAX_ARRAY_VALUES = 2
pub(crate) const MAX_ARRAY_VALUES: usize = 1_000_000;

fn logical_byte(bytes: &[u8], at: usize) -> Option<bool> {
    match bytes.get(at) {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    }
}

fn parse_surface_descriptor_at(bytes: &[u8], payload: usize) -> Option<SurfaceDescriptor> {
    let p = payload;
    let mut fields = p + surf_desc::ATTR;
    let attr = crate::pointer::read_at(bytes, &mut fields)?;
    let p = fields.checked_sub(2)?;
    let end = p.checked_add(surf_desc::LEN)?;
    if end > bytes.len() {
        return None;
    }
    let u_periodic = logical_byte(bytes, p + surf_desc::U_PERIODIC)?;
    let v_periodic = logical_byte(bytes, p + surf_desc::V_PERIODIC)?;
    let u_degree = View::u16_be_at(bytes, p + surf_desc::U_DEGREE).map(u32::from)?;
    let v_degree = View::u16_be_at(bytes, p + surf_desc::V_DEGREE).map(u32::from)?;
    let u_degree_usize = usize::try_from(u_degree).ok()?;
    let v_degree_usize = usize::try_from(v_degree).ok()?;
    let u_count = usize::try_from(View::u32_be_at(bytes, p + surf_desc::U_POLE_COUNT)?).ok()?;
    let v_count = usize::try_from(View::u32_be_at(bytes, p + surf_desc::V_POLE_COUNT)?).ok()?;
    // Knot-type bytes, closure flags, and surface form have no IR fields, but
    // their positions are part of the fixed descriptor and are consumed here
    // so the following count and reference fields cannot slide into them.
    let _u_knot_type = *bytes.get(p + surf_desc::U_KNOT_TYPE)?;
    let _v_knot_type = *bytes.get(p + surf_desc::V_KNOT_TYPE)?;
    let u_knot_count = usize::try_from(View::u32_be_at(
        bytes,
        p + surf_desc::U_DISTINCT_KNOT_COUNT,
    )?)
    .ok()?;
    let v_knot_count = usize::try_from(View::u32_be_at(
        bytes,
        p + surf_desc::V_DISTINCT_KNOT_COUNT,
    )?)
    .ok()?;
    let rational = logical_byte(bytes, p + surf_desc::RATIONAL)?;
    let _u_closed = logical_byte(bytes, p + surf_desc::U_CLOSED)?;
    let _v_closed = logical_byte(bytes, p + surf_desc::V_CLOSED)?;
    let _surface_form = *bytes.get(p + surf_desc::SURFACE_FORM)?;
    let dimension = View::u16_be_at(bytes, p + surf_desc::VERTEX_DIM).map(usize::from)?;
    let mut refs_end = p + surf_desc::ARRAY_REFS;
    let refs = crate::xt::emitted::topology::native_refs::<5>(bytes, &mut refs_end)?;

    if attr <= 1
        || u_degree == 0
        || v_degree == 0
        || u_count <= u_degree_usize
        || v_count <= v_degree_usize
        || u_knot_count == 0
        || v_knot_count == 0
        || !matches!(dimension, 3 | 4)
        || rational != (dimension == 4)
        || refs.iter().any(|&reference| reference <= 1)
    {
        return None;
    }

    Some(SurfaceDescriptor {
        attr,
        u_periodic,
        v_periodic,
        u_degree,
        v_degree,
        u_count,
        v_count,
        u_knot_count,
        v_knot_count,
        dimension,
        refs,
    })
}

fn parse_surface_descriptor(bytes: &[u8], off: usize) -> Option<SurfaceDescriptor> {
    let mut candidates = crate::xt::emitted::topology::record_starts(bytes, off, 0x7e)
        .filter_map(|p| parse_surface_descriptor_at(bytes, p));
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}

fn array_body(bytes: &[u8], off: usize, tag: u8) -> Option<usize> {
    if bytes.get(off..off + 2) != Some(&[0x00, tag]) {
        return None;
    }
    let mut p = off + 2;
    if matches!(bytes.get(p), Some(0x2b | 0x2d)) {
        p += 1;
    }
    if bytes.get(p) == Some(&0xff) {
        p += 1;
    }
    Some(p)
}

fn array_header(bytes: &[u8], p: usize) -> Option<(usize, u32, usize)> {
    let count = View::u32_be_at(bytes, p + arr_hdr::COUNT).map(index_from_u32)?;
    let mut at = p + arr_hdr::XMT;
    let attr = crate::pointer::read_at(bytes, &mut at)?;
    Some((count, attr, at))
}

fn wrapper_fields(bytes: &[u8], p: usize) -> Option<(u32, u32, usize)> {
    let mut at = p;
    let attr = crate::pointer::read_at(bytes, &mut at)?;
    View::u32_be_at(bytes, at)?;
    at += 4;
    crate::xt::emitted::topology::native_refs::<5>(bytes, &mut at)?;
    matches!(bytes.get(at), Some(0x2b | 0x2d)).then_some(())?;
    at += b_curve::NURBS - b_curve::SENSE;
    let descriptor = crate::pointer::read_at(bytes, &mut at)?;
    Some((attr, descriptor, at))
}

fn scan_arrays(
    bytes: &[u8],
    referenced_attrs: Option<&HashSet<u32>>,
    compact_attrs: Option<&HashSet<u32>>,
) -> Arrays {
    let mut arrays = Arrays::default();
    for off in 0..bytes.len().checked_sub(9).map_or(0, |end| end) {
        if bytes.get(off) == Some(&0) {
            let count = usize::from(bytes[off + compact_arr::COUNT]);
            if count > 0 {
                let mut values_at = off + compact_arr::ATTR;
                if let Some(attr) = crate::pointer::read_at(bytes, &mut values_at)
                    .filter(|attr| compact_attrs.is_some_and(|attrs| attrs.contains(attr)))
                {
                    arrays
                        .compact
                        .entry(attr)
                        .or_default()
                        .push(CompactArray { values_at, count });
                }
            }
        }
        let tag = match bytes.get(off..off + 2) {
            Some([0x00, tag @ (0x2d | 0x7f | 0x80)]) => *tag,
            _ => continue,
        };
        let Some(p) = array_body(bytes, off, tag) else {
            continue;
        };
        let Some((count, attr, values_at)) = array_header(bytes, p) else {
            continue;
        };
        if attr <= 1
            || count > MAX_ARRAY_VALUES
            || referenced_attrs.is_some_and(|attrs| !attrs.contains(&attr))
        {
            continue;
        }
        if tag == 0x7f {
            if count
                .checked_mul(2)
                .and_then(|size| values_at.checked_add(size))
                .is_none_or(|end| end > bytes.len())
            {
                continue;
            }
            if arrays.u16s.contains_key(&attr) {
                continue;
            }
            let Some(values) = (0..count)
                .map(|i| View::u16_be_at(bytes, values_at + i * 2))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            arrays.u16s.entry(attr).or_insert(values);
        } else {
            if count
                .checked_mul(8)
                .and_then(|size| values_at.checked_add(size))
                .is_none_or(|end| end > bytes.len())
            {
                continue;
            }
            if arrays.f64s.contains_key(&attr) {
                continue;
            }
            let Some(values) = (0..count)
                .map(|i| View::f64_be_at(bytes, values_at + i * 8))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            // The native surface format can reserve physical knot slots beyond
            // the descriptor's distinct-knot count. Their bits are not
            // semantic data when the matching multiplicities are zero, so
            // defer finite-value checks until descriptor binding.
            arrays.f64s.entry(attr).or_insert(values);
        }
    }
    arrays
}

fn descriptor_refs<const N: usize>(
    bytes: &[u8],
    base: usize,
    offsets: [usize; N],
) -> Option<([u32; N], usize)> {
    let mut references = [0; N];
    let mut extra = 0;
    let mut at = base;
    for (reference, offset) in references.iter_mut().zip(offsets) {
        at = base.checked_add(offset)?.checked_add(extra)?;
        let start = at;
        *reference = crate::pointer::read_at(bytes, &mut at)?;
        extra = extra.checked_add(at.checked_sub(start)?.checked_sub(2)?)?;
    }
    Some((references, at))
}

fn parse_curve_descriptor(bytes: &[u8], p: usize) -> Option<(u32, CurveDescriptor, usize)> {
    let mut at = p + curve_desc::ATTR;
    let attr = crate::pointer::read_at(bytes, &mut at)?;
    let p = at.checked_sub(2)?;
    let degree = View::u16_be_at(bytes, p + curve_desc::DEGREE).map(u32::from)?;
    let control_count =
        View::u32_be_at(bytes, p + curve_desc::CONTROL_COUNT).map(index_from_u32)?;
    let dimension = View::u16_be_at(bytes, p + curve_desc::DIMENSION).map(usize::from)?;
    let _knot_count = View::u32_be_at(bytes, p + curve_desc::KNOT_COUNT).map(index_from_u32)?;
    let ([control_attr, _multiplicity_attr, knot_attr], at) = descriptor_refs(
        bytes,
        p,
        [
            curve_desc::CONTROL_ATTR,
            curve_desc::MULTIPLICITY_ATTR,
            curve_desc::KNOT_ATTR,
        ],
    )?;
    (attr > 1 && (2..=4).contains(&dimension) && control_count > 0).then_some(())?;
    let _periodic = logical_byte(bytes, p + curve_desc::PERIODIC)?;
    Some((
        attr,
        CurveDescriptor {
            degree,
            control_count,
            dimension,
            rational: logical_byte(bytes, p + curve_desc::RATIONAL)?,
            control_attr,
            knot_attr,
        },
        at,
    ))
}

fn scan_curve_descriptors(
    bytes: &[u8],
    kind: fn(&CurveDescriptor) -> bool,
) -> HashMap<u32, CurveDescriptor> {
    let mut out = HashMap::new();
    for (off, _) in bytes.windows(2).enumerate() {
        for p in crate::xt::emitted::topology::record_starts(bytes, off, 0x88) {
            if let Some((attr, descriptor, _)) = parse_curve_descriptor(bytes, p) {
                if kind(&descriptor) {
                    out.entry(attr).or_insert(descriptor);
                }
            }
        }
    }
    out
}

fn curve_descriptor<'a>(
    bytes: &[u8],
    attr_at: usize,
    descriptors: &'a HashMap<u32, CurveDescriptor>,
) -> Option<&'a CurveDescriptor> {
    curve_descriptor_link(bytes, attr_at, descriptors)
        .and_then(|(reference, _)| descriptors.get(&reference))
}

/// The `B_CURVE` pointers between its node identifier and its sense byte.
const B_CURVE_POINTERS: usize = (b_curve::SENSE - b_curve::ATTRIBUTES) / std::mem::size_of::<u16>();
/// Bytes a tripled pointer cell adds to a short pointer (`parasolid.md` §1).
const TRIPLED_CELL_EXTRA: usize = 1;
/// The flag byte that ends a tripled pointer cell (`parasolid.md` §1).
const TRIPLED_CELL_FLAG: u8 = 1;

fn bare_b_curve_nurbs(bytes: &[u8], attr_at: usize) -> Option<(u32, usize)> {
    wrapper_fields(bytes, attr_at).map(|(_, descriptor, end)| (descriptor, end))
}

/// The `nurbs` pointer of the tripled `B_CURVE` whose attribute is at
/// `attr_at` and the end of that pointer, when the record frames: five
/// `[hi][lo][01]` cells, then the sense byte and the `nurbs` cell.
fn tripled_b_curve_nurbs(bytes: &[u8], attr_at: usize) -> Option<(u32, usize)> {
    let mut first = attr_at;
    crate::pointer::read_at(bytes, &mut first)?;
    View::u32_be_at(bytes, first)?;
    first = first.checked_add(4)?;
    let cell = 2 + TRIPLED_CELL_EXTRA;
    for index in 0..B_CURVE_POINTERS {
        let flag_at = first.checked_add(index * cell + 2)?;
        if bytes.get(flag_at) != Some(&TRIPLED_CELL_FLAG) {
            return None;
        }
    }
    let sense_at = first.checked_add(B_CURVE_POINTERS * cell)?;
    if !matches!(bytes.get(sense_at), Some(b'+' | b'-')) {
        return None;
    }
    let nurbs_at = sense_at.checked_add(1)?;
    let nurbs = View::u16_be_at(bytes, nurbs_at)?;
    Some((u32::from(nurbs), nurbs_at.checked_add(2)?))
}

fn unique_knots(knots: &[f64]) -> (Vec<f64>, Vec<usize>) {
    let mut values = Vec::new();
    let mut multiplicities = Vec::<usize>::new();
    for &knot in knots {
        if values.last() == Some(&knot) {
            if let Some(multiplicity) = multiplicities.last_mut() {
                *multiplicity += 1;
            }
        } else {
            values.push(knot);
            multiplicities.push(1);
        }
    }
    (values, multiplicities)
}

fn array_span(bytes: &[u8], tag: u8, attr: u32) -> Option<(usize, usize)> {
    for off in 0..bytes.len().checked_sub(9).map_or(0, |end| end) {
        let Some(p) = array_body(bytes, off, tag) else {
            continue;
        };
        let Some(count) = View::u32_be_at(bytes, p + arr_hdr::COUNT).map(index_from_u32) else {
            continue;
        };
        if array_header(bytes, p).map(|(_, attr, _)| attr) == Some(attr) {
            return Some((array_header(bytes, p)?.2, count));
        }
    }
    None
}

fn array_spans(bytes: &[u8], arrays: &Arrays, tag: u8, attr: u32) -> Vec<ArraySpan> {
    let mut spans = Vec::new();
    for off in 0..bytes.len().checked_sub(9).map_or(0, |end| end) {
        let Some(p) = array_body(bytes, off, tag) else {
            continue;
        };
        let Some(count) = View::u32_be_at(bytes, p + arr_hdr::COUNT)
            .and_then(|value| usize::try_from(value).ok())
        else {
            continue;
        };
        if count <= MAX_ARRAY_VALUES
            && array_header(bytes, p).map(|(_, attr, _)| attr) == Some(attr)
        {
            spans.push(ArraySpan {
                start: array_header(bytes, p).map_or(p + arr_hdr::LEN, |(_, _, at)| at),
                count,
            });
        }
    }
    for array in arrays.compact.get(&attr).into_iter().flatten() {
        spans.push(ArraySpan {
            start: array.values_at,
            count: array.count,
        });
    }
    spans.sort_by_key(|span| (span.start, span.count));
    spans.dedup();
    spans
}

fn f64_values(bytes: &[u8], span: ArraySpan) -> Option<Vec<f64>> {
    (0..span.count)
        .map(|index| {
            span.start
                .checked_add(index.checked_mul(8)?)
                .and_then(|offset| View::f64_be_at(bytes, offset))
        })
        .collect()
}

fn u16_values(bytes: &[u8], span: ArraySpan) -> Option<Vec<u16>> {
    (0..span.count)
        .map(|index| {
            span.start
                .checked_add(index.checked_mul(2)?)
                .and_then(|offset| View::u16_be_at(bytes, offset))
        })
        .collect()
}

fn unique_control_span(
    bytes: &[u8],
    arrays: &Arrays,
    attr: u32,
    old_values: &[f64],
) -> Option<ArraySpan> {
    let mut spans = array_spans(bytes, arrays, 0x2d, attr);
    spans.retain(|span| span.count == old_values.len());
    if let [span] = spans.as_slice() {
        return Some(*span);
    }
    let mut selected = None;
    for span in spans {
        let Some(values) = f64_values(bytes, span) else {
            continue;
        };
        if values.iter().zip(old_values).all(|(native, expected)| {
            let scale = native.abs().max(expected.abs()).max(1.0);
            (native - expected).abs() <= 16.0 * f64::EPSILON * scale
        }) && selected.replace(span).is_some()
        {
            return None;
        }
    }
    selected
}

fn unique_surface_knot_span(
    bytes: &[u8],
    arrays: &Arrays,
    (knot_attr, multiplicity_attr): (u32, u32),
    declared_count: usize,
    old_values: &[f64],
    old_multiplicities: &[usize],
) -> Option<ArraySpan> {
    if old_values.len() != declared_count || old_multiplicities.len() != declared_count {
        return None;
    }
    let knot_spans = array_spans(bytes, arrays, 0x80, knot_attr);
    let multiplicity_spans = array_spans(bytes, arrays, 0x7f, multiplicity_attr);
    let mut pairs = Vec::new();
    for knot_span in knot_spans {
        let Some(knots) = f64_values(bytes, knot_span) else {
            continue;
        };
        for multiplicity_span in multiplicity_spans
            .iter()
            .copied()
            .filter(|span| span.count == knot_span.count)
        {
            let Some(multiplicities) = u16_values(bytes, multiplicity_span) else {
                continue;
            };
            let Some((knots, multiplicities)) =
                surface_knot_arrays(&knots, &multiplicities, declared_count)
            else {
                continue;
            };
            if knots == old_values
                && multiplicities
                    .iter()
                    .copied()
                    .map(usize::from)
                    .eq(old_multiplicities.iter().copied())
            {
                pairs.push((knot_span, multiplicity_span));
            }
        }
    }
    pairs.sort_by_key(|(knots, multiplicities)| (knots.start, knots.count, multiplicities.start));
    pairs.dedup();
    match pairs.as_slice() {
        [(knots, _)] => Some(*knots),
        _ => None,
    }
}

fn append_homogeneous_pole(
    out: &mut Vec<f64>,
    point: FinitePoint3,
    weight: Option<f64>,
    scale: f64,
) -> Option<()> {
    let point = point.get();
    let factor = weight.unwrap_or(1.0);
    if factor.abs() <= f64::EPSILON {
        return None;
    }
    let homogeneous = [point.x, point.y, point.z].map(|value| match weight {
        Some(weight) => weighted_metres(value, weight, scale),
        None => metres(value, scale),
    });
    if !homogeneous.iter().all(|value| value.is_finite()) {
        return None;
    }
    out.extend(homogeneous);
    if let Some(weight) = weight {
        out.push(weight);
    }
    Some(())
}

fn homogeneous_poles(poles: &NurbsPoles3<FinitePoint3>, scale: f64) -> Option<Vec<f64>> {
    let mut out = Vec::new();
    match poles {
        NurbsPoles3::Polynomial { points } => {
            for point in points {
                append_homogeneous_pole(&mut out, *point, None, scale)?;
            }
        }
        NurbsPoles3::Rational { points } => {
            for pole in points {
                append_homogeneous_pole(&mut out, pole.point, Some(pole.weight.get()), scale)?;
            }
        }
    }
    Some(out)
}

fn homogeneous_grid_poles(poles: &NurbsPoleGrid<FinitePoint3>, scale: f64) -> Option<Vec<f64>> {
    let mut out = Vec::new();
    match poles {
        NurbsPoleGrid::Polynomial { rows } => {
            for point in rows.iter().flatten() {
                append_homogeneous_pole(&mut out, *point, None, scale)?;
            }
        }
        NurbsPoleGrid::Rational { rows } => {
            for pole in rows.iter().flatten() {
                append_homogeneous_pole(&mut out, pole.point, Some(pole.weight.get()), scale)?;
            }
        }
    }
    Some(out)
}

fn scan_surface_descriptors(bytes: &[u8]) -> HashMap<u32, SurfaceDescriptor> {
    let mut out = HashMap::new();
    for off in 0..bytes.len().checked_sub(1).map_or(0, |end| end) {
        if bytes.get(off..off + 2) != Some(&[0x00, 0x7e]) {
            continue;
        }
        let Some(descriptor) = parse_surface_descriptor(bytes, off) else {
            continue;
        };
        out.entry(descriptor.attr).or_insert(descriptor);
    }
    out
}

fn surface_knot_arrays<'a>(
    unique: &'a [f64],
    multiplicities: &'a [u16],
    declared_count: usize,
) -> Option<(&'a [f64], &'a [u16])> {
    if unique.len() != multiplicities.len() {
        return None;
    }
    let declared = declared_multiplicities(multiplicities, declared_count)?;
    Some((unique.get(..declared_count)?, declared))
}

/// The first `declared_count` multiplicities, when each is non-zero and every
/// later one is zero.
fn declared_multiplicities(multiplicities: &[u16], declared_count: usize) -> Option<&[u16]> {
    if declared_count == 0 {
        return None;
    }
    let (declared, rest) = multiplicities.split_at_checked(declared_count)?;
    (declared.iter().all(|&value| value != 0) && rest.iter().all(|&value| value == 0))
        .then_some(declared)
}

/// The descriptor attribute the record at `attr_at` links, with the end of
/// the link. A tripled or bare `B_CURVE` links the descriptor its `nurbs`
/// pointer names, or none. A record that neither form frames links the first
/// descriptor pointer between the node identifier and the end of the short
/// record.
fn curve_descriptor_link(
    bytes: &[u8],
    attr_at: usize,
    descriptors: &HashMap<u32, CurveDescriptor>,
) -> Option<(u32, usize)> {
    // The tripled frame checks five cell flags, so it goes first: a tripled
    // record can also read as a bare one.
    if let Some((nurbs, end)) =
        tripled_b_curve_nurbs(bytes, attr_at).or_else(|| bare_b_curve_nurbs(bytes, attr_at))
    {
        return descriptors.contains_key(&nurbs).then_some((nurbs, end));
    }
    let mut start = attr_at;
    crate::pointer::read_at(bytes, &mut start)?;
    start = start.checked_add(4)?;
    let limit = attr_at
        .checked_add(b_curve::LEN - 1)?
        .min(bytes.len().checked_sub(1).map_or(0, |end| end));
    (start..limit)
        .filter_map(|at| {
            crate::xt::emitted::topology::word_at(bytes, at).map(|reference| (at, reference))
        })
        .find_map(|(at, reference)| {
            descriptors
                .contains_key(&reference)
                .then_some(reference)
                .zip(at.checked_add(2))
        })
}

/// The retained-array writes that patch `old` to `new` without changing the
/// stored shape, or `None` when the stored descriptor or arrays do not match.
pub fn curve_patch_plan(
    bytes: &[u8],
    wrapper_offset: usize,
    old: &NurbsCurve,
    new: &NurbsCurve,
    scale: f64,
) -> Option<Vec<ArrayWrite>> {
    if old.degree() != new.degree()
        || old.control_points().len() != new.control_points().len()
        || old.weights().is_some() != new.weights().is_some()
        || old.periodic() != new.periodic()
    {
        return None;
    }
    let (old_unique, old_mult) = unique_knots(old.knots());
    let (new_unique, new_mult) = unique_knots(new.knots());
    if old_mult != new_mult || old_unique.len() != new_unique.len() {
        return None;
    }
    let mut p = wrapper_offset.checked_add(2)?;
    if bytes.get(p) == Some(&0xff) {
        p += 1;
    }
    let descriptors = scan_curve_descriptors(bytes, CurveDescriptor::spatial);
    let descriptor = curve_descriptor(bytes, p, &descriptors)?;
    if descriptor.degree != old.degree()
        || descriptor.control_count != old.control_points().len()
        || descriptor.dimension != if old.weights().is_some() { 4 } else { 3 }
    {
        return None;
    }
    let poles = homogeneous_poles(new.pole_rows(), scale)?;
    let (control_start, control_count) = array_span(bytes, 0x2d, descriptor.control_attr)?;
    let (knot_start, knot_count) = array_span(bytes, 0x80, descriptor.knot_attr)?;
    if control_count != poles.len() || knot_count != new_unique.len() {
        return None;
    }
    Some(vec![
        ArrayWrite {
            start: control_start,
            values: poles,
        },
        ArrayWrite {
            start: knot_start,
            values: new_unique,
        },
    ])
}

/// The retained-array writes that patch `old` to `new` without changing the
/// stored shape, or `None` when the stored descriptor or arrays do not match.
pub fn surface_patch_plan(
    bytes: &[u8],
    wrapper_offset: usize,
    old: &NurbsSurface,
    new: &NurbsSurface,
    scale: f64,
) -> Option<Vec<ArrayWrite>> {
    if old.u_degree() != new.u_degree()
        || old.v_degree() != new.v_degree()
        || old.u_count() != new.u_count()
        || old.v_count() != new.v_count()
        || old.poles().len() != new.poles().len()
        || old.weights().is_some() != new.weights().is_some()
        || old.u_periodic() != new.u_periodic()
        || old.v_periodic() != new.v_periodic()
    {
        return None;
    }
    let (old_u, old_u_mult) = unique_knots(old.u_knots());
    let (new_u, new_u_mult) = unique_knots(new.u_knots());
    let (old_v, old_v_mult) = unique_knots(old.v_knots());
    let (new_v, new_v_mult) = unique_knots(new.v_knots());
    if old_u_mult != new_u_mult
        || old_v_mult != new_v_mult
        || old_u.len() != new_u.len()
        || old_v.len() != new_v.len()
    {
        return None;
    }
    let descriptors = scan_surface_descriptors(bytes);
    let compact_attrs = descriptors
        .values()
        .flat_map(|descriptor| descriptor.refs)
        .collect::<HashSet<_>>();
    let arrays = scan_arrays(bytes, Some(&compact_attrs), Some(&compact_attrs));
    let mut p = wrapper_offset.checked_add(2)?;
    if bytes.get(p) == Some(&0xff) {
        p += 1;
    }
    let descriptor_at = p.checked_add(17)?;
    let descriptor_attr = wrapper_fields(bytes, p)
        .map(|(_, descriptor, _)| descriptor)
        .or_else(|| word_at(bytes, descriptor_at))?;
    let descriptor = descriptors.get(&descriptor_attr)?;
    let [control_attr, _, _, u_knot_attr, v_knot_attr] = descriptor.refs;
    let dimension = if old.weights().is_some() { 4 } else { 3 };
    if descriptor.u_degree != old.u_degree()
        || descriptor.v_degree != old.v_degree()
        || descriptor.u_count != old.u_count()
        || descriptor.v_count != old.v_count()
        || descriptor.dimension != dimension
        || descriptor.u_periodic != old.u_periodic()
        || descriptor.v_periodic != old.v_periodic()
    {
        return None;
    }
    let old_poles = homogeneous_grid_poles(old.pole_grid(), scale)?;
    let poles = homogeneous_grid_poles(new.pole_grid(), scale)?;
    let control_span = unique_control_span(bytes, &arrays, control_attr, &old_poles)?;
    let u_knot_span = unique_surface_knot_span(
        bytes,
        &arrays,
        (u_knot_attr, descriptor.refs[1]),
        descriptor.u_knot_count,
        &old_u,
        &old_u_mult,
    )?;
    let v_knot_span = unique_surface_knot_span(
        bytes,
        &arrays,
        (v_knot_attr, descriptor.refs[2]),
        descriptor.v_knot_count,
        &old_v,
        &old_v_mult,
    )?;
    if control_span.count < poles.len()
        || u_knot_span.count < new_u.len()
        || v_knot_span.count < new_v.len()
    {
        return None;
    }
    Some(vec![
        ArrayWrite {
            start: control_span.start,
            values: poles,
        },
        ArrayWrite {
            start: u_knot_span.start,
            values: new_u,
        },
        ArrayWrite {
            start: v_knot_span.start,
            values: new_v,
        },
    ])
}

#[cfg(test)]
mod tests;
