// SPDX-License-Identifier: Apache-2.0
//! Cross-section decoder for `UGS::CS2_constraint` and `UGS::CS2_dim_constraint`
//! records linked from a `model`-section `UGS::SKETCH_new_sketch` object.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{Operand, Planar, PlanarCurve, SketchRelation};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::design::sketch_measure::{Residual, Shape};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, FinitePoint2, Length, NonNegativeLength, PositiveLength};
use cadmpeg_ir::units::Tolerances;

use super::model_objects::{
    parse_model_line, project_point, read_list_len, read_model_ref, read_om_scalar,
    ModelObjectTable, ModelRef, PLANARITY_FLOOR,
};
use super::number_token::read_short;

mod dim;
mod mirror;
mod offset;
mod pattern;

use self::dim::decode_dim_constraint;
#[cfg(test)]
use self::dim::{DIM_ALT_PREFIX_03, DIM_ALT_PREFIX_65, DIM_OBJ_VALUE_MARKER};
use self::mirror::{
    decode_mirror_constraint, parse_mirror_constraint_record, verify_and_make_symmetric,
};
#[cfg(test)]
use self::mirror::{MIRROR_AXIS_FORM_A, MIRROR_AXIS_FORM_B, MIRROR_PREFIX_65, MIRROR_PREFIX_80D8};
use self::offset::{decode_offset_constraint, parse_offset_constraint_record};
use self::pattern::{
    decode_pattern_constraint, parse_aux_pattern_pitch, parse_pattern_constraint_record,
    PatternConstraintRecord,
};

const SKETCH_CONSTRAINTS_MARKER: [u8; 6] = [0xe0, 0x18, 0x01, 0x10, 0x81, 0x01];
const ENT_LIST_MARKER: [u8; 5] = [0xc4, 0x01, 0x0a, 0x81, 0x01];
const ENT_ONE_MARKER: [u8; 4] = [0xc4, 0x01, 0x0a, 0x81];
const OWNER_MARKER: [u8; 5] = [0xe0, 0x38, 0x01, 0x10, 0x81];
const ENTITY_VERTEX_MARKER: [u8; 4] = [0xcc, 0x01, 0x17, 0x21];
const VERTEX_OWNER_MARKER: [u8; 5] = [0xe0, 0x2c, 0x01, 0x17, 0x21];
const DIM_REF_MARKER: [u8; 4] = [0xc4, 0x01, 0x0a, 0x61];
const CLASS_VERSION_PREFIX: [u8; 3] = [0x04, 0x01, 0xc0];

const AXIS_ALIGN_TOLERANCE: f64 = 1.0e-4;
const MIN_REF_LINE_LENGTH: f64 = 1.0e-9;
const CLASS_TOKEN_SEARCH_WINDOW: usize = 9;
// resource-cap: MAX_XFORM_CANDIDATES = 4
const MAX_XFORM_CANDIDATES: usize = 16;
const MIN_XFORM_LINE_LEN: f64 = 1.0e-3;

/// Entity geometry class used to validate decoded constraint operand types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GeomEntityKind {
    Point,
    Line,
    Circular,
    OtherCurve,
}

/// Role of a CS2 vertex object on its owning solved curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SketchVertexRole {
    Start,
    End,
    Center,
}

/// One CS2 vertex object resolved to a unique `Start`, `End`, or `Center` role
/// on a solved sketch entity and referenced by at least one decoded constraint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ResolvedSketchVertex {
    pub(crate) object_id: u32,
    pub(crate) source_offset: u64,
    pub(crate) owner_object_id: u32,
    pub(crate) role: SketchVertexRole,
    pub(crate) point: FinitePoint2,
}

/// Measurement direction of a decoded linear distance constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DistanceDirection {
    Aligned,
    Horizontal,
    Vertical,
}

/// Operand of a decoded `model` sketch constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ResolvedConstraintOperand {
    Entity(u32),
    Vertex(u32),
    FrameOrigin,
    FrameXAxis,
    FrameYAxis,
}

/// Layout of a decoded 1D `(0x27, 0x2a)` sketch pattern constraint.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ResolvedPatternLayout {
    Linear {
        angle: Angle,
        pitch: PositiveLength,
        count: u32,
    },
    Circular {
        center: ResolvedConstraintOperand,
        pitch: Angle,
        count: u32,
    },
}

/// One instance of a decoded `(0x27, 0x2a)` sketch pattern constraint.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedPatternInstance {
    pub(crate) index: i32,
    pub(crate) entities: Vec<ResolvedConstraintOperand>,
}

/// Semantic relation decoded from a `UGS::CS2_constraint` or
/// `UGS::CS2_dim_constraint` record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ResolvedConstraintKind {
    Coincident(ResolvedConstraintOperand, ResolvedConstraintOperand),
    Concentric(u32, u32),
    Horizontal(u32),
    Vertical(u32),
    Parallel(u32, u32),
    Perpendicular(u32, u32),
    Collinear(u32, u32),
    Tangent(u32, u32),
    Equal(u32, u32),
    EqualDistance {
        first: [ResolvedConstraintOperand; 2],
        second: [ResolvedConstraintOperand; 2],
    },
    Symmetric {
        a: ResolvedConstraintOperand,
        b: ResolvedConstraintOperand,
        about: ResolvedConstraintOperand,
    },
    Fixed(ResolvedConstraintOperand),
    Distance {
        a: ResolvedConstraintOperand,
        b: ResolvedConstraintOperand,
        along: DistanceDirection,
        value: NonNegativeLength,
    },
    Radial {
        object_id: u32,
        diameter: bool,
        value: PositiveLength,
    },
    Angle {
        a: ResolvedConstraintOperand,
        b: ResolvedConstraintOperand,
        value: Angle,
    },
    Offset {
        pairs: Vec<[u32; 2]>,
        distance: Length,
    },
    Pattern {
        seeds: Vec<ResolvedConstraintOperand>,
        layout: ResolvedPatternLayout,
        instances: Vec<ResolvedPatternInstance>,
    },
}

/// One decoded constraint owned by a `UGS::SKETCH_new_sketch` object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedSketchConstraint {
    pub(crate) object_id: u32,
    pub(crate) sub_index: Option<u32>,
    pub(crate) source_offset: u64,
    pub(crate) kind: ResolvedConstraintKind,
}

/// Outcome of parsing the constraint list of one `UGS::SKETCH_new_sketch`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ParsedSketchConstraints {
    pub(crate) vertices: Vec<ResolvedSketchVertex>,
    pub(crate) constraints: Vec<ResolvedSketchConstraint>,
    pub(crate) list_decoded: bool,
    pub(crate) unread_count: usize,
}

/// Solved entity entry indexed by OM object index for constraint validation.
pub(super) struct GeomEntityEntry<'a> {
    pub(super) object_id: u32,
    pub(super) kind: GeomEntityKind,
    pub(super) curve: &'a PlanarCurve,
}

enum RefAxis {
    X,
    Y,
}

enum RawRecordKind<'a> {
    Standard {
        refs: Vec<usize>,
        is_dim: bool,
        dim_ref_idx: Option<usize>,
        after: &'a [u8],
    },
    Mirror {
        first: Vec<usize>,
        second: Vec<usize>,
        axis: usize,
    },
    Offset {
        distance: f64,
        pairs: Vec<(usize, usize)>,
    },
    Pattern(PatternConstraintRecord),
    AuxPatternPitch,
    EmptyFixed,
}

struct RawConstraintRecord<'a> {
    object_id: u32,
    source_offset: u64,
    body: RawRecordKind<'a>,
}

#[derive(Clone, Copy)]
struct RawVertexBinding {
    curve_idx: usize,
    vertex_idx: usize,
    is_center: bool,
}

#[derive(Clone, Copy)]
struct Rigid2D {
    tx: f64,
    ty: f64,
    c: f64,
    s: f64,
    refl: f64,
}

impl Rigid2D {
    const IDENTITY: Self = Self {
        tx: 0.0,
        ty: 0.0,
        c: 1.0,
        s: 0.0,
        refl: 1.0,
    };

    fn apply(self, p: Point2) -> Point2 {
        let ry = self.refl * p.v;
        Point2 {
            u: self.tx + self.c * p.u - self.s * ry,
            v: self.ty + self.s * p.u + self.c * ry,
        }
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    cadmpeg_core::bytes::find(haystack, needle)
}

fn inc(count: &mut usize) {
    if let Some(next) = count.checked_add(1) {
        *count = next;
    }
}

fn ref_line_axis(
    table: &ModelObjectTable<'_>,
    ref_idx: usize,
    basis: [Vector3; 3],
    length_scale: f64,
) -> Option<RefAxis> {
    let (bytes, _) = table.object(ref_idx)?;
    let ([p1, p2], _) = parse_model_line(bytes, length_scale)?;
    let dir = Vector3::new(p2.x - p1.x, p2.y - p1.y, p2.z - p1.z);
    let len = dir.dot(dir).sqrt();
    if !len.is_finite() || len <= MIN_REF_LINE_LENGTH {
        return None;
    }
    let ux = (dir.dot(basis[0]) / len).abs();
    let vy = (dir.dot(basis[1]) / len).abs();
    let wz = (dir.dot(basis[2]) / len).abs();
    if wz > AXIS_ALIGN_TOLERANCE {
        return None;
    }
    if (ux - 1.0).abs() <= AXIS_ALIGN_TOLERANCE {
        Some(RefAxis::X)
    } else if (vy - 1.0).abs() <= AXIS_ALIGN_TOLERANCE {
        Some(RefAxis::Y)
    } else {
        None
    }
}

enum EntityRefs {
    Named(Vec<usize>),
    WithNull,
    Absent,
}

/// Reads `01`, a list length and that many model references, moving `at` past
/// them and handing each to `each`.
fn read_ref_list(
    bytes: &[u8],
    at: &mut usize,
    self_idx: usize,
    mut each: impl FnMut(ModelRef) -> Option<()>,
) -> Option<()> {
    if bytes.get(*at) != Some(&0x01) {
        return None;
    }
    *at = at.checked_add(1)?;
    for _ in 0..read_list_len(bytes, at)? {
        each(read_model_ref(bytes, at, self_idx)?)?;
    }
    Some(())
}

/// [`read_ref_list`] for a list in which every reference names an object.
fn read_named_ref_list(bytes: &[u8], at: &mut usize, self_idx: usize) -> Option<Vec<usize>> {
    let mut named = Vec::new();
    read_ref_list(bytes, at, self_idx, |reference| match reference {
        ModelRef::Index(index) => {
            named.push(index);
            Some(())
        }
        ModelRef::Null => None,
    })?;
    Some(named)
}

/// Reads the entity refs that start at `at` and moves `at` past them.
fn read_entity_refs_at(bytes: &[u8], at: &mut usize, self_idx: usize) -> Option<EntityRefs> {
    let rest = bytes.get(*at..)?;
    let mut cur;
    let count;
    if rest.starts_with(&ENT_LIST_MARKER) {
        cur = at.checked_add(ENT_LIST_MARKER.len())?;
        count = read_list_len(bytes, &mut cur)?;
    } else if rest.starts_with(&ENT_ONE_MARKER) {
        cur = at.checked_add(ENT_ONE_MARKER.len())?;
        count = 1;
    } else {
        return Some(EntityRefs::Absent);
    }
    let mut refs = Vec::with_capacity(count);
    let mut with_null = false;
    for _ in 0..count {
        match read_model_ref(bytes, &mut cur, self_idx)? {
            ModelRef::Index(idx) => refs.push(idx),
            ModelRef::Null => with_null = true,
        }
    }
    *at = cur;
    Some(if with_null {
        EntityRefs::WithNull
    } else {
        EntityRefs::Named(refs)
    })
}

struct ConstraintHead<'a> {
    /// `None` when the record states no entity refs, or one that names no object.
    refs: Option<Vec<usize>>,
    is_dim: bool,
    dim_ref_idx: Option<usize>,
    after: &'a [u8],
}

fn parse_constraint_head(bytes: &[u8], self_idx: usize) -> Option<ConstraintHead<'_>> {
    let op = find_bytes(bytes, &OWNER_MARKER)?;
    let mut at = op.checked_add(OWNER_MARKER.len())?;
    let _owner = read_model_ref(bytes, &mut at, self_idx)?;
    // Entity refs sit either immediately after the owner ref or before OWNER_MARKER.
    let refs = match read_entity_refs_at(bytes, &mut at, self_idx)? {
        EntityRefs::Named(refs) => Some(refs),
        EntityRefs::WithNull => None,
        EntityRefs::Absent => leading_entity_refs(bytes.get(..op)?, self_idx),
    };
    let (is_dim, dim_ref_idx) = if bytes.get(at..)?.starts_with(&DIM_REF_MARKER) {
        at = at.checked_add(DIM_REF_MARKER.len())?;
        let dim_ref = match read_model_ref(bytes, &mut at, self_idx)? {
            ModelRef::Index(idx) => Some(idx),
            ModelRef::Null => None,
        };
        (true, dim_ref)
    } else {
        (false, None)
    };
    let search_end = at
        .checked_add(CLASS_TOKEN_SEARCH_WINDOW.checked_add(4)?)?
        .min(bytes.len());
    let window = bytes.get(at..search_end)?;
    let rel = find_bytes(window, &CLASS_VERSION_PREFIX)?;
    if rel > CLASS_TOKEN_SEARCH_WINDOW {
        return None;
    }
    let ver_offset = rel.checked_add(CLASS_VERSION_PREFIX.len())?;
    let ver = *window.get(ver_offset)?;
    if !matches!(ver, 0x40 | 0x43 | 0x45) {
        return None;
    }
    let after = bytes.get(at.checked_add(ver_offset)?.checked_add(1)?..)?;
    Some(ConstraintHead {
        refs,
        is_dim,
        dim_ref_idx,
        after,
    })
}

fn leading_entity_refs(before_owner: &[u8], self_idx: usize) -> Option<Vec<usize>> {
    let mut at = find_bytes(before_owner, &ENT_LIST_MARKER)
        .or_else(|| find_bytes(before_owner, &ENT_ONE_MARKER))?;
    match read_entity_refs_at(before_owner, &mut at, self_idx)? {
        EntityRefs::Named(refs) => Some(refs),
        EntityRefs::WithNull | EntityRefs::Absent => None,
    }
}

fn parse_geo_code(after: &[u8]) -> Option<(u8, u8)> {
    if after.starts_with(&[0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0x01])
        || after.starts_with(&[0x00, 0x00, 0x01, 0x02, 0x00, 0x00, 0x01, 0x01])
        || after.starts_with(&[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01, 0x01])
    {
        return Some((*after.get(8)?, *after.get(9)?));
    }
    if after.starts_with(&[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01])
        || after.starts_with(&[0x00, 0x00, 0x03, 0x02, 0x00, 0x00, 0x01])
        || after.starts_with(&[0x00, 0x00, 0x03, 0x06, 0x00, 0x00, 0x01])
    {
        return Some((*after.get(7)?, *after.get(8)?));
    }
    if after.starts_with(&[0x04, 0x00, 0x65]) {
        let mut at = 3_usize;
        read_short(after, &mut at)?;
        if after.get(at..at.checked_add(3)?) == Some(&[0x00, 0x00, 0x01]) {
            let c0 = *after.get(at.checked_add(3)?)?;
            let c1 = *after.get(at.checked_add(4)?)?;
            return Some((c0, c1));
        }
    }
    if after.starts_with(&[0x04, 0x00, 0x80, 0xd8]) {
        let mut at = 4_usize;
        read_short(after, &mut at)?;
        if after.get(at..at.checked_add(4)?) == Some(&[0x00, 0x00, 0x01, 0x01]) {
            let c0 = *after.get(at.checked_add(4)?)?;
            let c1 = *after.get(at.checked_add(5)?)?;
            return Some((c0, c1));
        }
        if after.get(at..at.checked_add(3)?) == Some(&[0x00, 0x00, 0x01]) {
            let c0 = *after.get(at.checked_add(3)?)?;
            let c1 = *after.get(at.checked_add(4)?)?;
            return Some((c0, c1));
        }
    }
    None
}

const VERTEX_POS_TAG_MARKER: [u8; 2] = [0x01, 0xc0];

fn parse_vertex_pos_3d(bytes: &[u8], length_scale: f64) -> Option<Point3> {
    let mut scan = 1_usize;
    while scan.checked_add(9).is_some_and(|end| end <= bytes.len()) {
        let rel = find_bytes(bytes.get(scan..)?, &VERTEX_POS_TAG_MARKER)?;
        let pos = scan.checked_add(rel)?;
        let prefix = pos.checked_sub(1).and_then(|i| bytes.get(i)).copied();
        let ver = bytes.get(pos.checked_add(2)?).copied();
        let lead = bytes.get(pos.checked_add(3)?).copied();
        let tag = bytes.get(pos.checked_add(4)?).copied();
        if matches!(prefix, Some(0x03 | 0x04))
            && matches!(ver, Some(0x40 | 0x43 | 0x45))
            && matches!(lead, Some(0x00 | 0x04))
            && tag == Some(0x00)
        {
            let mut at = pos.checked_add(5)?;
            if read_short(bytes, &mut at).is_some() && bytes.get(at) == Some(&0x01) {
                let mut v_at = at.checked_add(1)?;
                let triple = (|| {
                    let x = read_om_scalar(bytes, &mut v_at)? * length_scale;
                    let y = read_om_scalar(bytes, &mut v_at)? * length_scale;
                    let z = read_om_scalar(bytes, &mut v_at)? * length_scale;
                    (x.is_finite() && y.is_finite() && z.is_finite()).then(|| Point3::new(x, y, z))
                })();
                if let Some(point) = triple {
                    return Some(point);
                }
            }
        }
        scan = pos.checked_add(1)?;
    }
    None
}

fn point_dist_2d(a: Point2, b: Point2) -> f64 {
    let du = a.u - b.u;
    let dv = a.v - b.v;
    du.hypot(dv)
}

fn arc_endpoint(center: Point2, radius: f64, angle: f64) -> Point2 {
    Point2 {
        u: center.u + radius * angle.cos(),
        v: center.v + radius * angle.sin(),
    }
}

fn curve_endpoints(curve: &PlanarCurve) -> Option<(Point2, Point2)> {
    match curve {
        PlanarCurve::Line { start, end } => Some((start.get(), end.get())),
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let c = center.get();
            let r = radius.get();
            Some((
                arc_endpoint(c, r, start.get()),
                arc_endpoint(c, r, end.get()),
            ))
        }
        _ => None,
    }
}

fn curve_center(curve: &PlanarCurve) -> Option<Point2> {
    match curve {
        PlanarCurve::Circle { center, .. } | PlanarCurve::Arc { center, .. } => Some(center.get()),
        _ => None,
    }
}

fn vertex_matches_curve(
    binding: RawVertexBinding,
    curve: &PlanarCurve,
    world_pt: Point2,
    tol: f64,
) -> bool {
    if binding.is_center {
        curve_center(curve).is_some_and(|c| point_dist_2d(world_pt, c) <= tol)
    } else {
        match curve {
            PlanarCurve::Line { .. } | PlanarCurve::Arc { .. } => curve_endpoints(curve)
                .is_some_and(|(p1, p2)| {
                    point_dist_2d(world_pt, p1) <= tol || point_dist_2d(world_pt, p2) <= tol
                }),
            _ => false,
        }
    }
}

fn count_binding_matches(
    bindings: &[RawVertexBinding],
    vertex_pos: &BTreeMap<usize, Point2>,
    geom_entities: &BTreeMap<usize, GeomEntityEntry<'_>>,
    xform: Rigid2D,
    tol: f64,
) -> (usize, usize) {
    let mut matched = 0_usize;
    let mut total = 0_usize;
    for &b in bindings {
        let (Some(&vp), Some(ent)) = (
            vertex_pos.get(&b.vertex_idx),
            geom_entities.get(&b.curve_idx),
        ) else {
            continue;
        };
        if !matches!(ent.kind, GeomEntityKind::Line | GeomEntityKind::Circular) {
            continue;
        }
        inc(&mut total);
        if vertex_matches_curve(b, ent.curve, xform.apply(vp), tol) {
            inc(&mut matched);
        }
    }
    (matched, total)
}

fn select_vertex_transform(
    bindings: &[RawVertexBinding],
    vertex_pos: &BTreeMap<usize, Point2>,
    geom_entities: &BTreeMap<usize, GeomEntityEntry<'_>>,
    tol: f64,
) -> Rigid2D {
    let (id_ok, id_total) =
        count_binding_matches(bindings, vertex_pos, geom_entities, Rigid2D::IDENTITY, tol);
    if id_total == 0 || id_ok == id_total {
        return Rigid2D::IDENTITY;
    }
    let mut line_verts: BTreeMap<usize, Vec<Point2>> = BTreeMap::new();
    for &b in bindings {
        if b.is_center {
            continue;
        }
        let (Some(&vp), Some(ent)) = (
            vertex_pos.get(&b.vertex_idx),
            geom_entities.get(&b.curve_idx),
        ) else {
            continue;
        };
        if matches!(ent.curve, PlanarCurve::Line { .. }) {
            line_verts.entry(b.curve_idx).or_default().push(vp);
        }
    }
    let mut candidates = Vec::new();
    'outer: for (ci, vs) in line_verts {
        if vs.len() < 2 {
            continue;
        }
        let Some(ent) = geom_entities.get(&ci) else {
            continue;
        };
        let Some((p1, p2)) = curve_endpoints(ent.curve) else {
            continue;
        };
        let (v1, v2) = (vs[0], vs[1]);
        let dlv = point_dist_2d(v1, v2);
        let dlp = point_dist_2d(p1, p2);
        if dlv <= MIN_XFORM_LINE_LEN
            || dlp <= MIN_XFORM_LINE_LEN
            || (dlv - dlp).abs() > tol.max(1.0e-2)
        {
            continue;
        }
        let denom = dlv * dlp;
        for (pa, pb) in [(p1, p2), (p2, p1)] {
            for refl in [1.0_f64, -1.0_f64] {
                let dvx = v2.u - v1.u;
                let dvy = refl * (v2.v - v1.v);
                let dpx = pb.u - pa.u;
                let dpy = pb.v - pa.v;
                let c = (dvx * dpx + dvy * dpy) / denom;
                let s = (dvx * dpy - dvy * dpx) / denom;
                let r1y = refl * v1.v;
                let tx = pa.u - (c * v1.u - s * r1y);
                let ty = pa.v - (s * v1.u + c * r1y);
                if tx.is_finite() && ty.is_finite() && c.is_finite() && s.is_finite() {
                    candidates.push(Rigid2D { tx, ty, c, s, refl });
                    if candidates.len() >= MAX_XFORM_CANDIDATES {
                        break 'outer;
                    }
                }
            }
        }
    }
    let mut best_ok = id_ok;
    let mut best = Rigid2D::IDENTITY;
    for cand in candidates {
        let (ok, total) = count_binding_matches(bindings, vertex_pos, geom_entities, cand, tol);
        if total >= 2 && ok == total && ok > best_ok {
            best_ok = ok;
            best = cand;
        }
    }
    best
}

struct VertexSpace {
    origin: Point3,
    basis: [Vector3; 3],
    length_scale: f64,
    tol: f64,
}

fn resolve_vertices(
    table: &ModelObjectTable<'_>,
    bindings: &[RawVertexBinding],
    ref_entities: &BTreeSet<usize>,
    geom_entities: &BTreeMap<usize, GeomEntityEntry<'_>>,
    space: &VertexSpace,
) -> BTreeMap<usize, ResolvedSketchVertex> {
    let VertexSpace {
        origin,
        basis,
        length_scale,
        tol,
    } = *space;
    let plane_tol = tol.max(PLANARITY_FLOOR);
    let mut vertex_pos = BTreeMap::new();
    for &b in bindings {
        if ref_entities.contains(&b.curve_idx) || b.is_center {
            continue;
        }
        if let Some(pt2) = table
            .object(b.vertex_idx)
            .and_then(|(v_bytes, _)| parse_vertex_pos_3d(v_bytes, length_scale))
            .and_then(|pt3| project_point(pt3, origin, basis, plane_tol))
        {
            vertex_pos.entry(b.vertex_idx).or_insert(pt2.get());
        }
    }
    let xform = select_vertex_transform(bindings, &vertex_pos, geom_entities, tol);
    let mut resolved: BTreeMap<usize, ResolvedSketchVertex> = BTreeMap::new();
    let mut conflicted = BTreeSet::new();
    for &b in bindings {
        if ref_entities.contains(&b.curve_idx) || conflicted.contains(&b.vertex_idx) {
            continue;
        }
        let Some(ent) = geom_entities.get(&b.curve_idx) else {
            continue;
        };
        let (Some(v_oid), Some((_, v_offset))) =
            (table.object_id(b.vertex_idx), table.object(b.vertex_idx))
        else {
            continue;
        };
        let role_and_pt = if b.is_center {
            match ent.curve {
                PlanarCurve::Circle { center, .. } | PlanarCurve::Arc { center, .. } => {
                    Some((SketchVertexRole::Center, *center))
                }
                _ => None,
            }
        } else {
            let Some(&raw_pt) = vertex_pos.get(&b.vertex_idx) else {
                continue;
            };
            let world_pt = xform.apply(raw_pt);
            match ent.curve {
                PlanarCurve::Line { start, end } => {
                    let m1 = point_dist_2d(world_pt, start.get()) <= tol;
                    let m2 = point_dist_2d(world_pt, end.get()) <= tol;
                    match (m1, m2) {
                        (true, false) => Some((SketchVertexRole::Start, *start)),
                        (false, true) => Some((SketchVertexRole::End, *end)),
                        _ => None,
                    }
                }
                PlanarCurve::Arc {
                    center,
                    radius,
                    start,
                    end,
                } => {
                    let c = center.get();
                    let r = radius.get();
                    let p1 = arc_endpoint(c, r, start.get());
                    let p2 = arc_endpoint(c, r, end.get());
                    let m1 = point_dist_2d(world_pt, p1) <= tol;
                    let m2 = point_dist_2d(world_pt, p2) <= tol;
                    match (m1, m2) {
                        (true, false) => {
                            FinitePoint2::new(p1).map(|p| (SketchVertexRole::Start, p))
                        }
                        (false, true) => FinitePoint2::new(p2).map(|p| (SketchVertexRole::End, p)),
                        _ => None,
                    }
                }
                _ => None,
            }
        };
        let Some((role, point)) = role_and_pt else {
            continue;
        };
        let candidate = ResolvedSketchVertex {
            object_id: v_oid,
            source_offset: v_offset,
            owner_object_id: ent.object_id,
            role,
            point,
        };
        if let Some(existing) = resolved.get(&b.vertex_idx) {
            if existing.owner_object_id != candidate.owner_object_id
                || existing.role != candidate.role
            {
                resolved.remove(&b.vertex_idx);
                conflicted.insert(b.vertex_idx);
            }
        } else {
            resolved.insert(b.vertex_idx, candidate);
        }
    }
    resolved
}

/// Resolves single-vertex `CS2_vertex` objects bidirectionally linked to a
/// projected `Point` entity (`cc 01 17 21 <vertex>` on the point and
/// `e0 2c 01 17 21 <point>` on the vertex) without creating a duplicate helper
/// point entity.
fn resolve_point_vertices(
    table: &ModelObjectTable<'_>,
    ref_entities: &BTreeSet<usize>,
    geom_entities: &BTreeMap<usize, GeomEntityEntry<'_>>,
    already_bound: &BTreeMap<usize, ResolvedSketchVertex>,
) -> BTreeMap<usize, usize> {
    let mut point_vertices = BTreeMap::new();
    let mut conflicted = BTreeSet::new();
    for (&ent_idx, ent) in geom_entities {
        if ent.kind != GeomEntityKind::Point {
            continue;
        }
        let Some((ent_bytes, _)) = table.object(ent_idx) else {
            continue;
        };
        let Some(ep) = find_bytes(ent_bytes, &ENTITY_VERTEX_MARKER) else {
            continue;
        };
        let Some(mut at) = ep.checked_add(ENTITY_VERTEX_MARKER.len()) else {
            continue;
        };
        // Skip list-form `cc 01 17 21 01 <len> ...` used by curves.
        if ent_bytes.get(at) == Some(&0x01) {
            continue;
        }
        let Some(ModelRef::Index(vertex_idx)) = read_model_ref(ent_bytes, &mut at, ent_idx) else {
            continue;
        };
        if already_bound.contains_key(&vertex_idx)
            || geom_entities.contains_key(&vertex_idx)
            || ref_entities.contains(&vertex_idx)
        {
            continue;
        }
        let Some((v_bytes, _)) = table.object(vertex_idx) else {
            continue;
        };
        let Some(vp) = find_bytes(v_bytes, &VERTEX_OWNER_MARKER) else {
            continue;
        };
        let Some(mut v_at) = vp.checked_add(VERTEX_OWNER_MARKER.len()) else {
            continue;
        };
        if v_bytes.get(v_at) == Some(&0x01) {
            continue;
        }
        let Some(ModelRef::Index(owner_idx)) = read_model_ref(v_bytes, &mut v_at, vertex_idx)
        else {
            continue;
        };
        if owner_idx != ent_idx {
            continue;
        }
        if let Some(&prev) = point_vertices.get(&vertex_idx) {
            if prev != ent_idx {
                point_vertices.remove(&vertex_idx);
                conflicted.insert(vertex_idx);
            }
        } else if !conflicted.contains(&vertex_idx) {
            point_vertices.insert(vertex_idx, ent_idx);
        }
    }
    point_vertices
}

struct DecodeEnv<'a, 'b> {
    table: &'a ModelObjectTable<'b>,
    origin: Point3,
    basis: [Vector3; 3],
    ref_entities: &'a BTreeSet<usize>,
    geom_entities: &'a BTreeMap<usize, GeomEntityEntry<'a>>,
    vertices: &'a BTreeMap<usize, ResolvedSketchVertex>,
    point_vertices: &'a BTreeMap<usize, usize>,
    vertex_owners: &'a BTreeMap<usize, BTreeSet<usize>>,
    length_scale: f64,
    tolerances: &'a Tolerances,
}

impl<'a> DecodeEnv<'a, '_> {
    fn resolve_point_entity(&self, idx: usize) -> Option<&'a GeomEntityEntry<'a>> {
        let &ent_idx = self.point_vertices.get(&idx)?;
        self.geom_entities
            .get(&ent_idx)
            .filter(|e| e.kind == GeomEntityKind::Point)
    }

    fn is_ref_entity_vertex(&self, idx: usize) -> bool {
        if self.ref_entities.contains(&idx)
            || self.geom_entities.contains_key(&idx)
            || self.vertices.contains_key(&idx)
            || self.point_vertices.contains_key(&idx)
        {
            return false;
        }
        let Some((v_bytes, _)) = self.table.object(idx) else {
            return false;
        };
        let Some(vp) = find_bytes(v_bytes, &VERTEX_OWNER_MARKER) else {
            return false;
        };
        let Some(mut v_at) = vp.checked_add(VERTEX_OWNER_MARKER.len()) else {
            return false;
        };
        if v_bytes.get(v_at) == Some(&0x01) {
            return false;
        }
        let Some(ModelRef::Index(owner_idx)) = read_model_ref(v_bytes, &mut v_at, idx) else {
            return false;
        };
        if !self.ref_entities.contains(&owner_idx) {
            return false;
        }
        self.vertex_owners
            .get(&idx)
            .is_none_or(|owners| owners.iter().all(|o| self.ref_entities.contains(o)))
    }

    fn frame_origin_operand(&self, idx: usize) -> Option<(ResolvedConstraintOperand, Shape)> {
        if !self.is_ref_entity_vertex(idx) {
            return None;
        }
        let (v_bytes, _) = self.table.object(idx)?;
        let pt3 = parse_vertex_pos_3d(v_bytes, self.length_scale)?;
        let plane_tol = self.tolerances.linear.get().max(PLANARITY_FLOOR);
        let pt2 = project_point(pt3, self.origin, self.basis, plane_tol)?;
        if point_dist_2d(pt2.get(), Point2 { u: 0.0, v: 0.0 }) > self.tolerances.linear.get() {
            return None;
        }
        Some((
            ResolvedConstraintOperand::FrameOrigin,
            Shape::of_frame(PrincipalEntity::Origin)?,
        ))
    }

    fn entity_shape(&self, idx: usize) -> Option<(ResolvedConstraintOperand, Shape)> {
        if let Some(v) = self.vertices.get(&idx) {
            return Some((
                ResolvedConstraintOperand::Vertex(v.object_id),
                Shape::of_planar(&PlanarCurve::Point(v.point))?,
            ));
        }
        if let Some(ent) = self.resolve_point_entity(idx) {
            return Some((
                ResolvedConstraintOperand::Entity(ent.object_id),
                Shape::of_planar(ent.curve)?,
            ));
        }
        if let Some(ent) = self.geom_entities.get(&idx) {
            return Some((
                ResolvedConstraintOperand::Entity(ent.object_id),
                Shape::of_planar(ent.curve)?,
            ));
        }
        None
    }

    fn point_operand(&self, idx: usize) -> Option<(ResolvedConstraintOperand, Shape)> {
        if let Some(v) = self.vertices.get(&idx) {
            return Some((
                ResolvedConstraintOperand::Vertex(v.object_id),
                Shape::of_planar(&PlanarCurve::Point(v.point))?,
            ));
        }
        if let Some(ent) = self.resolve_point_entity(idx) {
            return Some((
                ResolvedConstraintOperand::Entity(ent.object_id),
                Shape::of_planar(ent.curve)?,
            ));
        }
        if let Some(ent) = self.geom_entities.get(&idx) {
            if ent.kind == GeomEntityKind::Point {
                return Some((
                    ResolvedConstraintOperand::Entity(ent.object_id),
                    Shape::of_planar(ent.curve)?,
                ));
            }
        }
        None
    }

    fn line_operand(&self, idx: usize) -> Option<(ResolvedConstraintOperand, Shape)> {
        if let Some(ent) = self.geom_entities.get(&idx) {
            if ent.kind == GeomEntityKind::Line {
                return Some((
                    ResolvedConstraintOperand::Entity(ent.object_id),
                    Shape::of_planar(ent.curve)?,
                ));
            }
        }
        if self.ref_entities.contains(&idx) {
            let principal = match ref_line_axis(self.table, idx, self.basis, self.length_scale)? {
                RefAxis::X => PrincipalEntity::XAxis,
                RefAxis::Y => PrincipalEntity::YAxis,
            };
            let op = match principal {
                PrincipalEntity::XAxis => ResolvedConstraintOperand::FrameXAxis,
                PrincipalEntity::YAxis => ResolvedConstraintOperand::FrameYAxis,
                _ => return None,
            };
            return Some((op, Shape::of_frame(principal)?));
        }
        None
    }
}

enum ConstraintOutcome {
    Decoded(ResolvedConstraintKind),
    DecodedMany(Vec<ResolvedConstraintKind>),
    /// Internal vertex-to-curve topology binding or fixed sketch reference axis.
    Internal,
    Unread,
}

fn decode_geo_constraint(
    env: &DecodeEnv<'_, '_>,
    refs: &[usize],
    code: (u8, u8),
) -> ConstraintOutcome {
    match (code, refs) {
        // Internal endpoint (0x0a, 0x01) and arc-center (0x07, 0x01) vertex bindings.
        ((0x0a | 0x07, 0x01), [_, _]) => ConstraintOutcome::Internal,
        // Internal 3-vertex curve binding when all three vertices belong to one curve.
        ((0x15, 0x01), [a, b, c]) if a != b && b != c && a != c => {
            let (Some(oa), Some(ob), Some(oc)) = (
                env.vertex_owners.get(a),
                env.vertex_owners.get(b),
                env.vertex_owners.get(c),
            ) else {
                return ConstraintOutcome::Unread;
            };
            if oa
                .iter()
                .any(|c_idx| ob.contains(c_idx) && oc.contains(c_idx))
            {
                ConstraintOutcome::Internal
            } else {
                ConstraintOutcome::Unread
            }
        }
        ((0x15, 0x10), [a, b, c]) if a != b && a != c && b != c => {
            let (Some(pa), Some(pb), Some(pc)) = (
                env.point_operand(*a),
                env.point_operand(*b),
                env.point_operand(*c),
            ) else {
                return ConstraintOutcome::Unread;
            };
            verify_and_make_equal_distance([pa, pc], [pb, pc], env.tolerances)
        }
        ((0x16, 0x08), [a, b, c, d]) if a != b && c != d => {
            let (Some(pa), Some(pb), Some(pc), Some(pd)) = (
                env.point_operand(*a),
                env.point_operand(*b),
                env.point_operand(*c),
                env.point_operand(*d),
            ) else {
                return ConstraintOutcome::Unread;
            };
            verify_and_make_equal_distance([pa, pb], [pc, pd], env.tolerances)
        }
        ((0x0c, 0x1d), [a, b, axis]) if a != b && a != axis && b != axis => {
            let (Some(pa), Some(pb), Some(ax)) = (
                env.point_operand(*a),
                env.point_operand(*b),
                env.line_operand(*axis),
            ) else {
                return ConstraintOutcome::Unread;
            };
            verify_and_make_symmetric(pa, pb, ax, env.tolerances)
                .map_or(ConstraintOutcome::Unread, ConstraintOutcome::Decoded)
        }
        ((0x0a, 0x0c), [a, b]) if a != b => {
            let (Some((op_a, sa)), Some((op_b, sb))) =
                (env.point_operand(*a), env.point_operand(*b))
            else {
                return ConstraintOutcome::Unread;
            };
            if sa.meets(sb, env.tolerances).is_some_and(Residual::holds) {
                ConstraintOutcome::Decoded(ResolvedConstraintKind::Coincident(op_a, op_b))
            } else {
                ConstraintOutcome::Unread
            }
        }
        ((0x0a, 0x0f), [pt_idx, curve_idx]) => {
            if env.ref_entities.contains(curve_idx) {
                return ConstraintOutcome::Unread;
            }
            let (Some((op_pt, s_pt)), Some(ent)) =
                (env.point_operand(*pt_idx), env.geom_entities.get(curve_idx))
            else {
                return ConstraintOutcome::Unread;
            };
            if !matches!(ent.kind, GeomEntityKind::Line | GeomEntityKind::Circular) {
                return ConstraintOutcome::Unread;
            }
            let Some(s_curve) = Shape::of_planar(ent.curve) else {
                return ConstraintOutcome::Unread;
            };
            if s_pt
                .meets(s_curve, env.tolerances)
                .is_some_and(Residual::holds)
            {
                ConstraintOutcome::Decoded(ResolvedConstraintKind::Coincident(
                    op_pt,
                    ResolvedConstraintOperand::Entity(ent.object_id),
                ))
            } else {
                ConstraintOutcome::Unread
            }
        }
        ((0x07, 0x0d), [a, b]) if a != b => {
            let (Some(ea), Some(eb)) = (env.geom_entities.get(a), env.geom_entities.get(b)) else {
                return ConstraintOutcome::Unread;
            };
            if ea.kind != GeomEntityKind::Circular || eb.kind != GeomEntityKind::Circular {
                return ConstraintOutcome::Unread;
            }
            let (Some(ca), Some(cb)) = (curve_center(ea.curve), curve_center(eb.curve)) else {
                return ConstraintOutcome::Unread;
            };
            if point_dist_2d(ca, cb) <= env.tolerances.linear.get() {
                ConstraintOutcome::Decoded(ResolvedConstraintKind::Concentric(
                    ea.object_id,
                    eb.object_id,
                ))
            } else {
                ConstraintOutcome::Unread
            }
        }
        ((0x13, 0x01), [r]) => {
            if env.ref_entities.contains(r) || env.is_ref_entity_vertex(*r) {
                ConstraintOutcome::Internal
            } else if let Some(ent) = env.geom_entities.get(r) {
                ConstraintOutcome::Decoded(ResolvedConstraintKind::Fixed(
                    ResolvedConstraintOperand::Entity(ent.object_id),
                ))
            } else if let Some(ent) = env.resolve_point_entity(*r) {
                ConstraintOutcome::Decoded(ResolvedConstraintKind::Fixed(
                    ResolvedConstraintOperand::Entity(ent.object_id),
                ))
            } else if let Some(v) = env.vertices.get(r) {
                ConstraintOutcome::Decoded(ResolvedConstraintKind::Fixed(
                    ResolvedConstraintOperand::Vertex(v.object_id),
                ))
            } else {
                ConstraintOutcome::Unread
            }
        }
        ((0x13, 0x02), [r]) if env.ref_entities.contains(r) => ConstraintOutcome::Internal,
        ((0x05, 0x03 | 0x04), [a, b]) => {
            let want_x = code.1 == 0x03;
            let pair = if env.ref_entities.contains(a) {
                Some((*a, *b))
            } else if env.ref_entities.contains(b) {
                Some((*b, *a))
            } else {
                None
            };
            let Some((ref_idx, ent_idx)) = pair else {
                return ConstraintOutcome::Unread;
            };
            let Some(ent) = env
                .geom_entities
                .get(&ent_idx)
                .filter(|e| e.kind == GeomEntityKind::Line)
            else {
                return ConstraintOutcome::Unread;
            };
            match (
                want_x,
                ref_line_axis(env.table, ref_idx, env.basis, env.length_scale),
            ) {
                (true, Some(RefAxis::X)) => {
                    ConstraintOutcome::Decoded(ResolvedConstraintKind::Horizontal(ent.object_id))
                }
                (false, Some(RefAxis::Y)) => {
                    ConstraintOutcome::Decoded(ResolvedConstraintKind::Vertical(ent.object_id))
                }
                _ => ConstraintOutcome::Unread,
            }
        }
        ((0x05, 0x05) | (0x06, 0x06) | (0x0a, 0x07), [a, b]) if a != b => {
            let (Some(ea), Some(eb)) = (
                env.geom_entities
                    .get(a)
                    .filter(|e| e.kind == GeomEntityKind::Line),
                env.geom_entities
                    .get(b)
                    .filter(|e| e.kind == GeomEntityKind::Line),
            ) else {
                return ConstraintOutcome::Unread;
            };
            let kind = match code {
                (0x05, 0x05) => ResolvedConstraintKind::Parallel(ea.object_id, eb.object_id),
                (0x06, 0x06) => ResolvedConstraintKind::Perpendicular(ea.object_id, eb.object_id),
                _ => ResolvedConstraintKind::Collinear(ea.object_id, eb.object_id),
            };
            ConstraintOutcome::Decoded(kind)
        }
        ((0x0b, 0x11), [a, b]) if a != b => {
            let (Some(ea), Some(eb)) = (env.geom_entities.get(a), env.geom_entities.get(b)) else {
                return ConstraintOutcome::Unread;
            };
            if matches!(ea.kind, GeomEntityKind::Point) || matches!(eb.kind, GeomEntityKind::Point)
            {
                return ConstraintOutcome::Unread;
            }
            ConstraintOutcome::Decoded(ResolvedConstraintKind::Tangent(ea.object_id, eb.object_id))
        }
        ((0x11, 0x09), [a, b]) if a != b => {
            let (Some(ea), Some(eb)) = (env.geom_entities.get(a), env.geom_entities.get(b)) else {
                return ConstraintOutcome::Unread;
            };
            if matches!(
                (ea.kind, eb.kind),
                (GeomEntityKind::Line, GeomEntityKind::Line)
                    | (GeomEntityKind::Circular, GeomEntityKind::Circular)
            ) {
                ConstraintOutcome::Decoded(ResolvedConstraintKind::Equal(
                    ea.object_id,
                    eb.object_id,
                ))
            } else {
                ConstraintOutcome::Unread
            }
        }
        _ => ConstraintOutcome::Unread,
    }
}

fn verify_and_make_equal_distance(
    first: [(ResolvedConstraintOperand, Shape); 2],
    second: [(ResolvedConstraintOperand, Shape); 2],
    tolerances: &Tolerances,
) -> ConstraintOutcome {
    let (Ok(id_a), Ok(id_b), Ok(id_c), Ok(id_d)) = (
        SketchEntityId::mint("nx:feature-history:sketch-entity#a"),
        SketchEntityId::mint("nx:feature-history:sketch-entity#b"),
        SketchEntityId::mint("nx:feature-history:sketch-entity#c"),
        SketchEntityId::mint("nx:feature-history:sketch-entity#d"),
    ) else {
        return ConstraintOutcome::Unread;
    };
    let relation = SketchRelation::<Planar>::EqualDistance {
        first: [Operand::Entity(id_a.clone()), Operand::Entity(id_b.clone())],
        second: [Operand::Entity(id_c.clone()), Operand::Entity(id_d)],
    };
    let holds = relation
        .residual(
            |operand| match operand {
                Operand::Entity(id) if id == &id_a => Some(first[0].1),
                Operand::Entity(id) if id == &id_b => Some(first[1].1),
                Operand::Entity(id) if id == &id_c => Some(second[0].1),
                Operand::Entity(_) => Some(second[1].1),
                _ => None,
            },
            None,
            tolerances,
        )
        .is_some_and(Residual::holds);
    if holds {
        ConstraintOutcome::Decoded(ResolvedConstraintKind::EqualDistance {
            first: [first[0].0, first[1].0],
            second: [second[0].0, second[1].0],
        })
    } else {
        ConstraintOutcome::Unread
    }
}

fn note_used_vertices(kind: &ResolvedConstraintKind, used: &mut BTreeSet<u32>) {
    let note_op = |op: &ResolvedConstraintOperand, used: &mut BTreeSet<u32>| {
        if let ResolvedConstraintOperand::Vertex(oid) = op {
            used.insert(*oid);
        }
    };
    match kind {
        ResolvedConstraintKind::Coincident(a, b)
        | ResolvedConstraintKind::Distance { a, b, .. }
        | ResolvedConstraintKind::Angle { a, b, .. } => {
            note_op(a, used);
            note_op(b, used);
        }
        ResolvedConstraintKind::Symmetric { a, b, about } => {
            note_op(a, used);
            note_op(b, used);
            note_op(about, used);
        }
        ResolvedConstraintKind::EqualDistance { first, second } => {
            for op in first.iter().chain(second.iter()) {
                note_op(op, used);
            }
        }
        ResolvedConstraintKind::Fixed(op) => note_op(op, used),
        ResolvedConstraintKind::Pattern {
            seeds,
            layout,
            instances,
        } => {
            for op in seeds {
                note_op(op, used);
            }
            if let ResolvedPatternLayout::Circular { center, .. } = layout {
                note_op(center, used);
            }
            for inst in instances {
                for op in &inst.entities {
                    note_op(op, used);
                }
            }
        }
        _ => {}
    }
}

fn is_empty_fixed_record(bytes: &[u8], self_idx: usize) -> bool {
    let Some(ep) = find_bytes(bytes, &ENT_LIST_MARKER) else {
        return false;
    };
    let Some(after_marker) = ep.checked_add(ENT_LIST_MARKER.len()) else {
        return false;
    };
    if !bytes
        .get(after_marker..)
        .is_some_and(|rest| rest.starts_with(&OWNER_MARKER))
    {
        return false;
    }
    let Some(ConstraintHead {
        is_dim: false,
        dim_ref_idx: None,
        after,
        ..
    }) = parse_constraint_head(bytes, self_idx)
    else {
        return false;
    };
    parse_geo_code(after) == Some((0x13, 0x01))
}

/// Inputs for parsing the constraint list of one `UGS::SKETCH_new_sketch`.
pub(super) struct SketchConstraintInput<'a> {
    pub(super) sketch_index: usize,
    pub(super) sketch_bytes: &'a [u8],
    pub(super) origin: Point3,
    pub(super) basis: [Vector3; 3],
    pub(super) ref_entities: &'a BTreeSet<usize>,
    pub(super) geom_entities: &'a BTreeMap<usize, GeomEntityEntry<'a>>,
    pub(super) length_scale: f64,
    pub(super) tolerances: &'a Tolerances,
}

/// Parses the constraint list of one `UGS::SKETCH_new_sketch` object.
pub(super) fn parse_sketch_constraints(
    table: &ModelObjectTable<'_>,
    input: &SketchConstraintInput<'_>,
) -> ParsedSketchConstraints {
    let SketchConstraintInput {
        sketch_index,
        sketch_bytes,
        origin,
        basis,
        ref_entities,
        geom_entities,
        length_scale,
        tolerances,
    } = *input;
    let mut parsed = ParsedSketchConstraints::default();
    let Some(cp) = find_bytes(sketch_bytes, &SKETCH_CONSTRAINTS_MARKER) else {
        return parsed;
    };
    let Some(mut at) = cp.checked_add(SKETCH_CONSTRAINTS_MARKER.len()) else {
        return parsed;
    };
    let count = if sketch_bytes.get(at) == Some(&0x01) {
        0_usize
    } else {
        let Some(len) = read_list_len(sketch_bytes, &mut at) else {
            return parsed;
        };
        len
    };
    let mut seen = BTreeSet::new();
    let mut list_ok = true;
    let mut raw_records = Vec::new();
    let mut raw_bindings = Vec::new();
    for _ in 0..count {
        let target = match read_model_ref(sketch_bytes, &mut at, sketch_index) {
            Some(ModelRef::Index(idx)) => idx,
            Some(ModelRef::Null) => continue,
            None => {
                list_ok = false;
                break;
            }
        };
        if !seen.insert(target) {
            continue;
        }
        let Some((bytes, source_offset)) = table.object(target) else {
            inc(&mut parsed.unread_count);
            continue;
        };
        let Some(object_id) = table.object_id(target) else {
            inc(&mut parsed.unread_count);
            continue;
        };
        if let Some(ConstraintHead {
            refs: Some(refs),
            is_dim,
            dim_ref_idx,
            after,
        }) = parse_constraint_head(bytes, target)
        {
            if !is_dim {
                if let Some(code @ (0x0a | 0x07, 0x01)) = parse_geo_code(after) {
                    if let [curve_idx, vertex_idx] = refs.as_slice() {
                        raw_bindings.push(RawVertexBinding {
                            curve_idx: *curve_idx,
                            vertex_idx: *vertex_idx,
                            is_center: code.0 == 0x07,
                        });
                    }
                }
            }
            raw_records.push(RawConstraintRecord {
                object_id,
                source_offset,
                body: RawRecordKind::Standard {
                    refs,
                    is_dim,
                    dim_ref_idx,
                    after,
                },
            });
        } else if let Some(mirror) =
            parse_mirror_constraint_record(bytes, target, object_id, source_offset)
        {
            raw_records.push(RawConstraintRecord {
                object_id: mirror.object_id,
                source_offset: mirror.source_offset,
                body: RawRecordKind::Mirror {
                    first: mirror.first,
                    second: mirror.second,
                    axis: mirror.axis,
                },
            });
        } else if let Some(offset) =
            parse_offset_constraint_record(bytes, target, object_id, source_offset)
        {
            raw_records.push(RawConstraintRecord {
                object_id: offset.object_id,
                source_offset: offset.source_offset,
                body: RawRecordKind::Offset {
                    distance: offset.distance,
                    pairs: offset.pairs,
                },
            });
        } else if let Some(pat) =
            parse_pattern_constraint_record(bytes, target, object_id, source_offset)
        {
            raw_records.push(RawConstraintRecord {
                object_id: pat.object_id,
                source_offset: pat.source_offset,
                body: RawRecordKind::Pattern(pat),
            });
        } else if parse_aux_pattern_pitch(bytes, target).is_some() {
            raw_records.push(RawConstraintRecord {
                object_id,
                source_offset,
                body: RawRecordKind::AuxPatternPitch,
            });
        } else if is_empty_fixed_record(bytes, target) {
            raw_records.push(RawConstraintRecord {
                object_id,
                source_offset,
                body: RawRecordKind::EmptyFixed,
            });
        } else {
            inc(&mut parsed.unread_count);
        }
    }

    let has_pattern_record = raw_records
        .iter()
        .any(|r| matches!(r.body, RawRecordKind::Pattern(_)));
    let mut vertex_owners = BTreeMap::<usize, BTreeSet<usize>>::new();
    for b in &raw_bindings {
        vertex_owners
            .entry(b.vertex_idx)
            .or_default()
            .insert(b.curve_idx);
    }
    let vertices = resolve_vertices(
        table,
        &raw_bindings,
        ref_entities,
        geom_entities,
        &VertexSpace {
            origin,
            basis,
            length_scale,
            tol: tolerances.linear.get(),
        },
    );
    let point_vertices = resolve_point_vertices(table, ref_entities, geom_entities, &vertices);
    let env = DecodeEnv {
        table,
        origin,
        basis,
        ref_entities,
        geom_entities,
        vertices: &vertices,
        point_vertices: &point_vertices,
        vertex_owners: &vertex_owners,
        length_scale,
        tolerances,
    };
    let mut used_vertex_oids = BTreeSet::new();
    for rec in raw_records {
        let outcome = match rec.body {
            RawRecordKind::Standard {
                refs,
                is_dim,
                dim_ref_idx,
                after,
            } => {
                if is_dim {
                    decode_dim_constraint(&env, &refs, dim_ref_idx, after)
                } else if let Some(code) = parse_geo_code(after) {
                    decode_geo_constraint(&env, &refs, code)
                } else {
                    ConstraintOutcome::Unread
                }
            }
            RawRecordKind::Mirror {
                first,
                second,
                axis,
            } => decode_mirror_constraint(&env, &first, &second, axis),
            RawRecordKind::Offset { distance, pairs } => {
                decode_offset_constraint(&env, distance, &pairs)
            }
            RawRecordKind::Pattern(pat) => decode_pattern_constraint(&env, &pat),
            RawRecordKind::AuxPatternPitch => {
                if has_pattern_record {
                    ConstraintOutcome::Internal
                } else {
                    ConstraintOutcome::Unread
                }
            }
            RawRecordKind::EmptyFixed => ConstraintOutcome::Internal,
        };
        match outcome {
            ConstraintOutcome::Decoded(kind) => {
                note_used_vertices(&kind, &mut used_vertex_oids);
                parsed.constraints.push(ResolvedSketchConstraint {
                    object_id: rec.object_id,
                    sub_index: None,
                    source_offset: rec.source_offset,
                    kind,
                });
            }
            ConstraintOutcome::DecodedMany(kinds) => {
                for (idx, kind) in kinds.into_iter().enumerate() {
                    let Ok(sub_index) = u32::try_from(idx) else {
                        inc(&mut parsed.unread_count);
                        break;
                    };
                    note_used_vertices(&kind, &mut used_vertex_oids);
                    parsed.constraints.push(ResolvedSketchConstraint {
                        object_id: rec.object_id,
                        sub_index: Some(sub_index),
                        source_offset: rec.source_offset,
                        kind,
                    });
                }
            }
            ConstraintOutcome::Internal => {}
            ConstraintOutcome::Unread => inc(&mut parsed.unread_count),
        }
    }
    if !used_vertex_oids.is_empty() {
        let mut emitted = Vec::with_capacity(used_vertex_oids.len());
        let mut seen_oids = BTreeSet::new();
        for v in vertices.values() {
            if used_vertex_oids.contains(&v.object_id) && seen_oids.insert(v.object_id) {
                emitted.push(*v);
            }
        }
        parsed.vertices = emitted;
    }
    parsed.list_decoded = list_ok;
    parsed
}

#[cfg(test)]
mod tests;
