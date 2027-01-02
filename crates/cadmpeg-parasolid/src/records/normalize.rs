// SPDX-License-Identifier: Apache-2.0
//! Normalizes framed pre-11004 direct-schema transmit streams (`1012`, `3000`,
//! `4035`, `4039`, `5054`, and `5059`) into the base-11004 neutral-binary
//! layout so the shared topology graph and carrier readers decode them without
//! changing fixed-record offsets.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::insert_unique;
use cadmpeg_lower::joined_knots::knot_runs;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;

use super::fields::NULL_REAL_BYTES;
use super::primary::node::Node;
use super::{base, node_type, AssumedFieldLists, BaseVersion, DataType, PrimaryRecords, NULL_XMT};

/// A pre-11004 stream rewritten into the canonical base-11004 neutral-binary
/// encoding.
#[derive(Debug)]
pub struct NormalizedStream {
    /// The canonical base-11004 neutral-binary bytes.
    pub binary: Vec<u8>,
    /// The pre-11004 schema number from the source stream.
    pub source_schema: u32,
    /// The assumed field lists used to frame the source stream.
    pub lists: AssumedFieldLists,
    /// Number of edge `FIN` records whose `sense` was not uniquely determined
    /// by their curve and endpoint geometry (paired opposite or assumed `+`).
    pub assumed_fin_senses: usize,
}

/// Whether `lists` is a pre-11004 direct schema whose record layouts require
/// normalization into base 11004 before fixed-layout graph reading.
#[must_use]
pub const fn needs_pre11004_normalization(lists: AssumedFieldLists) -> bool {
    matches!(
        lists,
        AssumedFieldLists::V1012
            | AssumedFieldLists::V3000
            | AssumedFieldLists::V4039
            | AssumedFieldLists::V5059
    )
}

/// Normalize a framed, terminated pre-11004 `primary` stream into base 11004.
///
/// Returns `Ok(None)` when the stream does not use a pre-11004 schema that
/// requires normalization or when it did not frame to its terminator.
///
/// # Errors
///
/// Returns an error only if an integer `BODY.{state,body_type}` exceeds `u8`.
pub fn normalize_pre11004(
    primary: &PrimaryRecords<'_>,
) -> Result<Option<NormalizedStream>, CodecError> {
    let Some(assumed) = primary.assumed_schema() else {
        return Ok(None);
    };
    if !needs_pre11004_normalization(assumed.lists) || !primary.is_terminated() {
        return Ok(None);
    }

    let source = primary.source_bytes();
    let geometry = FinOrientationContext::collect(primary);
    let mut fin_senses = BTreeMap::<u32, u8>::new();
    let mut assumed_fin_senses = 0_usize;
    geometry.resolve_fin_senses(primary, &mut fin_senses, &mut assumed_fin_senses)?;
    let mut topology = RegionSynthesis::collect(primary)?;
    let legacy_surfaces = LegacySurfaceSynthesis::collect(primary, &mut topology.next_xmt)?;

    let mut out = Vec::new();
    // discarded-value: best-effort preallocation bounded by source.len()
    let _ = out.try_reserve(source.len());
    write_header(&mut out);

    for node in primary.nodes() {
        let kind = node.kind();
        let xmt = node.index();
        if matches!(kind, LEGACY_PATCH_SURFACE | LEGACY_CP_SURFACE) {
            if let Some(nurbs_xmt) = legacy_surfaces.nurbs_for.get(&xmt).copied() {
                write_legacy_b_surface(&mut out, source, &node, xmt, nurbs_xmt)?;
                continue;
            }
        }
        match kind {
            node_type::BODY
            | node_type::SHELL
            | node_type::FACE
            | node_type::EDGE
            | node_type::FIN
            | node_type::VERTEX
            | node_type::LINE
            | node_type::CIRCLE
            | node_type::ELLIPSE
            | 35 // B_CURVE
            | node_type::INTERSECTION
            | node_type::CHART
            | 48 // CP_CURVE
            | node_type::PLANE
            | node_type::CYLINDER
            | node_type::CONE
            | node_type::SPHERE
            | node_type::TORUS
            | node_type::LIST
            | node_type::ATTRIB_DEF => {
                write_normalized_node(
                    &mut out,
                    source,
                    &node,
                    kind,
                    xmt,
                    fin_senses.get(&xmt).copied(),
                    &topology,
                )?;
            }
            _ => {
                let bytes = source.get(node.range()).ok_or_else(|| {
                    CodecError::malformed("pre-11004 node range exceeds stream bounds")
                })?;
                out.extend_from_slice(bytes);
            }
        }
    }

    for region in &topology.regions {
        write_synthetic_region(&mut out, region)?;
    }
    for identifier in &topology.identifiers {
        write_synthetic_identifier(&mut out, identifier)?;
    }
    for surface in &legacy_surfaces.surfaces {
        write_synthetic_nurbs_surface(&mut out, surface)?;
    }

    // Terminator: kind = 1, encoded index = 1 (logical 0).
    out.extend_from_slice(&node_type::TERMINATOR.to_be_bytes());
    write_pointer(&mut out, NULL_XMT)?;

    Ok(Some(NormalizedStream {
        binary: out,
        source_schema: assumed.schema,
        lists: assumed.lists,
        assumed_fin_senses,
    }))
}

fn write_header(out: &mut Vec<u8>) {
    const DESC: &[u8] = b": TRANSMIT FILE normalized to base 11004";
    const SCHEMA: &[u8] = b"SCH_0_11004";
    out.extend_from_slice(b"PS");
    out.extend_from_slice(&u32::try_from(DESC.len()).unwrap_or(0).to_be_bytes());
    out.extend_from_slice(DESC);
    out.extend_from_slice(&u32::try_from(SCHEMA.len()).unwrap_or(0).to_be_bytes());
    out.extend_from_slice(SCHEMA);
    out.extend_from_slice(&0_u32.to_be_bytes()); // user_fields = 0
}

fn write_normalized_node(
    out: &mut Vec<u8>,
    source: &[u8],
    node: &Node<'_>,
    kind: u16,
    xmt: u32,
    fin_sense: Option<u8>,
    topology: &RegionSynthesis,
) -> Result<(), CodecError> {
    let target = base::fields(BaseVersion::V11004, kind)
        .ok_or_else(|| CodecError::malformed("missing base-11004 field list"))?;

    out.extend_from_slice(&kind.to_be_bytes());
    if target.iter().any(|field| field.n_elements == 1) {
        let count = node.field_layout().count.unwrap_or(0);
        out.extend_from_slice(&count.to_be_bytes());
    }
    write_pointer(out, xmt)?;

    for field in target {
        if kind == node_type::SHELL
            && matches!(field.name, "edge" | "vertex")
            && topology.face_shells.contains(&xmt)
        {
            write_pointer(out, NULL_XMT)?;
            continue;
        }
        if let Some(range) = node.field_range(field.name) {
            let bytes = source.get(range.clone()).ok_or_else(|| {
                CodecError::malformed("pre-11004 field range exceeds stream bounds")
            })?;
            if kind == node_type::BODY
                && matches!(field.name, "state" | "body_type")
                && range.len() == 4
            {
                let value = node.integer(field.name).unwrap_or(0);
                let byte = u8::try_from(value).map_err(|_| {
                    CodecError::malformed("pre-11004 BODY state/body_type exceeds byte range")
                })?;
                out.push(byte);
            } else if kind == node_type::ATTRIB_DEF && field.name == "legal_owners" {
                let mut padded = bytes.to_vec();
                let pad = 14_usize.checked_sub(padded.len()).unwrap_or(0);
                padded.extend(std::iter::repeat_with(|| 0_u8).take(pad));
                out.extend_from_slice(padded.get(..14).unwrap_or(&padded));
            } else {
                out.extend_from_slice(bytes);
            }
            continue;
        }
        // Synthesize missing base-11004 fields.
        match (kind, field.name) {
            (node_type::BODY, "region") => {
                write_pointer(
                    out,
                    topology.body_region.get(&xmt).copied().unwrap_or(NULL_XMT),
                )?;
            }
            (node_type::BODY, "edge") => {
                write_pointer(
                    out,
                    topology.body_edge.get(&xmt).copied().unwrap_or(NULL_XMT),
                )?;
            }
            (node_type::BODY, "vertex") => {
                write_pointer(
                    out,
                    topology.body_vertex.get(&xmt).copied().unwrap_or(NULL_XMT),
                )?;
            }
            (node_type::SHELL, "region") => {
                write_pointer(
                    out,
                    topology.shell_region.get(&xmt).copied().unwrap_or(NULL_XMT),
                )?;
            }
            (node_type::FIN, "sense") => {
                out.push(fin_sense.unwrap_or(b'+'));
            }
            (node_type::CHART, "base_scale") => {
                out.extend_from_slice(&1.0_f64.to_be_bytes());
            }
            (node_type::CIRCLE | node_type::PLANE, "x_axis") => {
                let normal = node.vector("normal").unwrap_or([0.0, 0.0, 1.0]);
                write_vec(out, orthonormal_x_axis(normal));
            }
            (node_type::CYLINDER | node_type::CONE | node_type::TORUS, "x_axis") => {
                let axis = node.vector("axis").unwrap_or([0.0, 0.0, 1.0]);
                write_vec(out, orthonormal_x_axis(axis));
            }
            (node_type::SPHERE, "axis") => {
                write_vec(out, [0.0, 0.0, 1.0]);
            }
            (node_type::SPHERE, "x_axis") => {
                let axis = node.vector("axis").unwrap_or([0.0, 0.0, 1.0]);
                write_vec(out, orthonormal_x_axis(axis));
            }
            (node_type::ATTRIB_DEF, "identifier") => {
                write_pointer(
                    out,
                    topology
                        .attrib_identifier
                        .get(&xmt)
                        .copied()
                        .unwrap_or(NULL_XMT),
                )?;
            }
            _ => write_default(out, field.data_type, field.n_elements)?,
        }
    }
    Ok(())
}

struct SyntheticRegion {
    xmt: u32,
    body: u32,
    next: u32,
    previous: u32,
    shell: u32,
    region_type: u8,
}

struct SyntheticIdentifier {
    xmt: u32,
    name: &'static [u8],
}

/// System attribute type ID and character field code for `SDL/TYSA_NAME`.
const SYSTEM_NAME_TYPE_ID: u32 = 8017;
const CHARACTER_FIELD_CODE: u8 = 3;

struct RegionSynthesis {
    body_region: BTreeMap<u32, u32>,
    body_edge: BTreeMap<u32, u32>,
    body_vertex: BTreeMap<u32, u32>,
    shell_region: BTreeMap<u32, u32>,
    attrib_identifier: BTreeMap<u32, u32>,
    face_shells: BTreeSet<u32>,
    regions: Vec<SyntheticRegion>,
    identifiers: Vec<SyntheticIdentifier>,
    next_xmt: u32,
}

impl Default for RegionSynthesis {
    fn default() -> Self {
        Self {
            body_region: BTreeMap::new(),
            body_edge: BTreeMap::new(),
            body_vertex: BTreeMap::new(),
            shell_region: BTreeMap::new(),
            attrib_identifier: BTreeMap::new(),
            face_shells: BTreeSet::new(),
            regions: Vec::new(),
            identifiers: Vec::new(),
            next_xmt: NULL_XMT,
        }
    }
}

impl RegionSynthesis {
    fn collect(primary: &PrimaryRecords<'_>) -> Result<Self, CodecError> {
        let mut out = Self::default();
        let mut has_existing_regions = false;
        let mut max_xmt = NULL_XMT;
        let mut body_heads = Vec::<(u32, u32, u8)>::new();
        let mut shell_next = BTreeMap::<u32, u32>::new();
        let mut shell_body = BTreeMap::<u32, u32>::new();
        let mut shell_edge = BTreeMap::<u32, u32>::new();
        let mut shell_vertex = BTreeMap::<u32, u32>::new();
        let mut shells_in_order = Vec::<u32>::new();
        let mut system_name_defs = Vec::<u32>::new();

        for node in primary.nodes() {
            let xmt = node.index();
            if xmt > max_xmt {
                max_xmt = xmt;
            }
            match node.kind() {
                node_type::REGION => {
                    has_existing_regions = true;
                }
                node_type::BODY => {
                    let shell_head = node.pointer("shell").unwrap_or(NULL_XMT);
                    let body_type = node
                        .byte("body_type")
                        .or_else(|| node.integer("body_type").and_then(|v| u8::try_from(v).ok()))
                        .unwrap_or(0);
                    body_heads.push((xmt, shell_head, body_type));
                }
                node_type::SHELL => {
                    shells_in_order.push(xmt);
                    if let Some(body) = node.pointer("body").filter(|&b| b > NULL_XMT) {
                        shell_body.insert(xmt, body);
                    }
                    if let Some(next) = node.pointer("next").filter(|&n| n > NULL_XMT) {
                        shell_next.insert(xmt, next);
                    }
                    if let Some(edge) = node.pointer("edge").filter(|&e| e > NULL_XMT) {
                        shell_edge.insert(xmt, edge);
                    }
                    if let Some(vertex) = node.pointer("vertex").filter(|&v| v > NULL_XMT) {
                        shell_vertex.insert(xmt, vertex);
                    }
                    if node.pointer("face").is_some_and(|f| f > NULL_XMT) {
                        out.face_shells.insert(xmt);
                    }
                }
                node_type::ATTRIB_DEF
                    if node.field_range("identifier").is_none()
                        && node.integer("type_id") == Some(SYSTEM_NAME_TYPE_ID)
                        && node
                            .bytes("fields")
                            .is_some_and(|fields| fields == [CHARACTER_FIELD_CODE]) =>
                {
                    system_name_defs.push(xmt);
                }
                _ => {}
            }
        }

        let mut next_xmt = max_xmt;
        for def_xmt in system_name_defs {
            next_xmt = next_xmt
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("synthetic ATT_DEF_ID index overflow"))?;
            out.attrib_identifier.insert(def_xmt, next_xmt);
            out.identifiers.push(SyntheticIdentifier {
                xmt: next_xmt,
                name: b"SDL/TYSA_NAME",
            });
        }

        out.next_xmt = next_xmt;
        if has_existing_regions {
            return Ok(out);
        }
        for (body_xmt, shell_head, body_type) in body_heads {
            let mut owned = Vec::<u32>::new();
            let mut current = shell_head;
            while current > NULL_XMT && !owned.contains(&current) {
                owned.push(current);
                current = shell_next.get(&current).copied().unwrap_or(NULL_XMT);
            }
            for &shell_xmt in &shells_in_order {
                if shell_body.get(&shell_xmt) == Some(&body_xmt) && !owned.contains(&shell_xmt) {
                    owned.push(shell_xmt);
                }
            }
            if owned.is_empty() {
                continue;
            }
            for &shell_xmt in &owned {
                if !out.face_shells.contains(&shell_xmt) {
                    continue;
                }
                if let Some(&edge) = shell_edge.get(&shell_xmt) {
                    out.body_edge.entry(body_xmt).or_insert(edge);
                }
                if let Some(&vertex) = shell_vertex.get(&shell_xmt) {
                    out.body_vertex.entry(body_xmt).or_insert(vertex);
                }
            }
            // Pre-7007 bodies have no REGION records; synthesize one REGION per
            // shell so the shared base-11004 topology graph accepts the body.
            let region_type = if crate::records::stored_body_kind(body_type)
                == Some(cadmpeg_ir::topology::BodyKind::Solid)
            {
                b'S'
            } else {
                b'V'
            };
            let mut region_xmts = Vec::new();
            region_xmts
                .try_reserve_exact(owned.len())
                .map_err(|_| CodecError::malformed("synthetic REGION list allocation failed"))?;
            for _ in &owned {
                next_xmt = next_xmt
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("synthetic REGION index overflow"))?;
                region_xmts.push(next_xmt);
            }
            if let Some(&head) = region_xmts.first() {
                out.body_region.insert(body_xmt, head);
            }
            for (i, (&shell_xmt, &region_xmt)) in owned.iter().zip(&region_xmts).enumerate() {
                let previous = i
                    .checked_sub(1)
                    .and_then(|idx| region_xmts.get(idx).copied())
                    .unwrap_or(NULL_XMT);
                let next = i
                    .checked_add(1)
                    .and_then(|idx| region_xmts.get(idx).copied())
                    .unwrap_or(NULL_XMT);
                out.shell_region.insert(shell_xmt, region_xmt);
                out.regions.push(SyntheticRegion {
                    xmt: region_xmt,
                    body: body_xmt,
                    next,
                    previous,
                    shell: shell_xmt,
                    region_type,
                });
            }
        }
        out.next_xmt = next_xmt;
        Ok(out)
    }
}

/// Legacy pre-`B_SURFACE` (type 124) node kinds normalized into base 11004.
const LEGACY_PATCH_SURFACE: u16 = 61;
const LEGACY_BEZIER_PATCH: u16 = 64;
const LEGACY_BSPLINE_SURF_DATA: u16 = 66;
const LEGACY_CP_SURFACE: u16 = 69;
const LEGACY_KNOT_VECTOR: u16 = 44;
const LEGACY_BEZIER_GRID: u16 = 104;
const LEGACY_SPLIT_PATCH: u16 = 105;

/// Knot-type code for a general/piecewise knot vector in `NURBS_SURF` (126).
const NURBS_KNOT_TYPE_GENERAL: u8 = 1;
/// Seam agreement bound for merging a single-level split Bézier patch (105).
const SPLIT_PATCH_SEAM_TOL: f64 = 1.0e-12;

struct SyntheticNurbsSurface {
    nurbs_xmt: u32,
    vertices_xmt: u32,
    u_mult_xmt: u32,
    v_mult_xmt: u32,
    u_knots_xmt: u32,
    v_knots_xmt: u32,
    u_periodic: bool,
    v_periodic: bool,
    u_degree: u16,
    v_degree: u16,
    n_u_vertices: u32,
    n_v_vertices: u32,
    rational: bool,
    vertex_dim: u16,
    /// Control points in `u`-major order (`iu * n_v + iv`), as `NURBS_SURF` (126) stores.
    vertices: Vec<f64>,
    u_mult: Vec<u16>,
    v_mult: Vec<u16>,
    u_knots: Vec<f64>,
    v_knots: Vec<f64>,
}

#[derive(Default)]
struct LegacySurfaceSynthesis {
    nurbs_for: BTreeMap<u32, u32>,
    surfaces: Vec<SyntheticNurbsSurface>,
}

struct LegacySurfaceData {
    u_periodic: bool,
    v_periodic: bool,
    u_order: usize,
    v_order: usize,
    n_u: usize,
    n_v: usize,
    vertex_dim: usize,
    /// Control points in `u`-major order (`iu * n_v + iv`).
    vertices: Vec<f64>,
    u_mult: Vec<u16>,
    v_mult: Vec<u16>,
    u_knots: Vec<f64>,
    v_knots: Vec<f64>,
}

fn unique_node<'a>(map: &BTreeMap<u32, Option<Node<'a>>>, xmt: u32) -> Option<Node<'a>> {
    if xmt <= NULL_XMT {
        return None;
    }
    map.get(&xmt).and_then(Option::as_ref).copied()
}

fn alloc_xmt(next_xmt: &mut u32) -> Result<u32, CodecError> {
    *next_xmt = next_xmt
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("synthetic NURBS index overflow"))?;
    Ok(*next_xmt)
}

impl LegacySurfaceSynthesis {
    fn collect(primary: &PrimaryRecords<'_>, next_xmt: &mut u32) -> Result<Self, CodecError> {
        let mut knots = BTreeMap::new();
        let mut vertices = BTreeMap::new();
        let mut bezier_patches = BTreeMap::new();
        let mut bspline_data = BTreeMap::new();
        let mut cp_surfaces = BTreeMap::new();
        let mut bezier_grids = BTreeMap::new();
        let mut split_patches = BTreeMap::new();
        let mut targets = Vec::new();

        for node in primary.nodes() {
            match node.kind() {
                LEGACY_KNOT_VECTOR => insert_unique(&mut knots, node.index(), node),
                node_type::BSPLINE_VERTICES => insert_unique(&mut vertices, node.index(), node),
                LEGACY_BEZIER_PATCH => insert_unique(&mut bezier_patches, node.index(), node),
                LEGACY_BSPLINE_SURF_DATA => insert_unique(&mut bspline_data, node.index(), node),
                LEGACY_CP_SURFACE => {
                    insert_unique(&mut cp_surfaces, node.index(), node);
                    targets.push((LEGACY_CP_SURFACE, node));
                }
                LEGACY_PATCH_SURFACE => targets.push((LEGACY_PATCH_SURFACE, node)),
                LEGACY_BEZIER_GRID => insert_unique(&mut bezier_grids, node.index(), node),
                LEGACY_SPLIT_PATCH => insert_unique(&mut split_patches, node.index(), node),
                _ => {}
            }
        }

        let mut out = Self::default();
        for (kind, node) in targets {
            let data = match kind {
                LEGACY_CP_SURFACE => extract_cp_surface(
                    &node,
                    &knots,
                    &vertices,
                    &bspline_data,
                    &bezier_grids,
                    &bezier_patches,
                    &split_patches,
                ),
                LEGACY_PATCH_SURFACE => extract_patch_surface(
                    &node,
                    &cp_surfaces,
                    &bezier_grids,
                    &bezier_patches,
                    &split_patches,
                ),
                _ => None,
            };
            let Some(data) = data else {
                continue;
            };
            let Some(u_degree) = data
                .u_order
                .checked_sub(1)
                .and_then(|d| u16::try_from(d).ok())
            else {
                continue;
            };
            let Some(v_degree) = data
                .v_order
                .checked_sub(1)
                .and_then(|d| u16::try_from(d).ok())
            else {
                continue;
            };
            let (Ok(n_u_vertices), Ok(n_v_vertices), Ok(vertex_dim)) = (
                u32::try_from(data.n_u),
                u32::try_from(data.n_v),
                u16::try_from(data.vertex_dim),
            ) else {
                continue;
            };
            let nurbs_xmt = alloc_xmt(next_xmt)?;
            let vertices_xmt = alloc_xmt(next_xmt)?;
            let u_mult_xmt = alloc_xmt(next_xmt)?;
            let v_mult_xmt = alloc_xmt(next_xmt)?;
            let u_knots_xmt = alloc_xmt(next_xmt)?;
            let v_knots_xmt = alloc_xmt(next_xmt)?;
            out.nurbs_for.insert(node.index(), nurbs_xmt);
            out.surfaces.push(SyntheticNurbsSurface {
                nurbs_xmt,
                vertices_xmt,
                u_mult_xmt,
                v_mult_xmt,
                u_knots_xmt,
                v_knots_xmt,
                u_periodic: data.u_periodic,
                v_periodic: data.v_periodic,
                u_degree,
                v_degree,
                n_u_vertices,
                n_v_vertices,
                rational: vertex_dim == 4,
                vertex_dim,
                vertices: data.vertices,
                u_mult: data.u_mult,
                v_mult: data.v_mult,
                u_knots: data.u_knots,
                v_knots: data.v_knots,
            });
        }
        Ok(out)
    }
}

fn valid_surface_shape(
    u_order: usize,
    v_order: usize,
    n_u: usize,
    n_v: usize,
    vertex_dim: usize,
) -> bool {
    matches!(vertex_dim, 3 | 4) && u_order >= 2 && v_order >= 2 && n_u >= u_order && n_v >= v_order
}

/// Convert `v`-major control points (`iv * n_u + iu`) into the `u`-major order
/// (`iu * n_v + iv`) expected by `NURBS_SURF` (126), validating finiteness and
/// positive weights for homogeneous coordinates.
fn transpose_v_major_to_u_major(
    src: &[f64],
    n_u: usize,
    n_v: usize,
    vertex_dim: usize,
) -> Option<Vec<f64>> {
    let expected = n_u.checked_mul(n_v)?.checked_mul(vertex_dim)?;
    if src.len() != expected {
        return None;
    }
    let mut dst = Vec::new();
    dst.try_reserve_exact(expected).ok()?;
    for iu in 0..n_u {
        for iv in 0..n_v {
            let start = iv
                .checked_mul(n_u)?
                .checked_add(iu)?
                .checked_mul(vertex_dim)?;
            let end = start.checked_add(vertex_dim)?;
            let pole = src.get(start..end)?;
            if !pole.iter().all(|v| v.is_finite()) {
                return None;
            }
            if vertex_dim == 4 && pole.get(3).is_some_and(|&w| w <= 0.0) {
                return None;
            }
            dst.extend_from_slice(pole);
        }
    }
    Some(dst)
}

fn compress_knots(knots: &[f64], expected_len: usize) -> Option<(Vec<f64>, Vec<u16>)> {
    if knots.len() != expected_len || knots.is_empty() {
        return None;
    }
    if knots.iter().any(|knot| !knot.is_finite()) || knots.windows(2).any(|at| at[1] < at[0]) {
        return None;
    }
    let (distinct, runs) = knot_runs(knots);
    let mult = runs.into_iter().map(|run| u16::try_from(run).ok());
    Some((distinct, mult.collect::<Option<_>>()?))
}

fn extract_cp_surface(
    node: &Node<'_>,
    knots: &BTreeMap<u32, Option<Node<'_>>>,
    vertices: &BTreeMap<u32, Option<Node<'_>>>,
    bspline_data: &BTreeMap<u32, Option<Node<'_>>>,
    bezier_grids: &BTreeMap<u32, Option<Node<'_>>>,
    bezier_patches: &BTreeMap<u32, Option<Node<'_>>>,
    split_patches: &BTreeMap<u32, Option<Node<'_>>>,
) -> Option<LegacySurfaceData> {
    if let Some(bs) = node
        .pointer("bspline")
        .and_then(|x| unique_node(bspline_data, x))
    {
        return extract_bspline_data(&bs, knots, vertices);
    }
    let grid = node
        .pointer("bezier")
        .and_then(|x| unique_node(bezier_grids, x))?;
    let col_count = usize::try_from(grid.integer("col_count")?).ok()?;
    let row_count = usize::try_from(grid.integer("row_count")?).ok()?;
    if col_count != 1 || row_count != 1 {
        return None;
    }
    extract_grid_patch(&grid, 0, 0, bezier_patches, split_patches)
}

fn extract_bspline_data(
    node: &Node<'_>,
    knots_map: &BTreeMap<u32, Option<Node<'_>>>,
    vertices_map: &BTreeMap<u32, Option<Node<'_>>>,
) -> Option<LegacySurfaceData> {
    let n_u = usize::try_from(node.integer("col_count")?).ok()?;
    let n_v = usize::try_from(node.integer("row_count")?).ok()?;
    let u_order = usize::from(node.short("u_order")?);
    let v_order = usize::from(node.short("v_order")?);
    let vertex_dim = usize::from(node.short("vertex_dimension")?);
    if !valid_surface_shape(u_order, v_order, n_u, n_v, vertex_dim) {
        return None;
    }
    // In legacy type 66, `row_knots` runs along each row (across columns = u)
    // and `col_knots` runs along each column (across rows = v).
    let row_knots_node = unique_node(knots_map, node.pointer("row_knots")?)?;
    let col_knots_node = unique_node(knots_map, node.pointer("col_knots")?)?;
    let u_periodic = row_knots_node.logical("periodic")?;
    let v_periodic = col_knots_node.logical("periodic")?;
    let (u_knots, u_mult) =
        compress_knots(&row_knots_node.reals("knots")?, n_u.checked_add(u_order)?)?;
    let (v_knots, v_mult) =
        compress_knots(&col_knots_node.reals("knots")?, n_v.checked_add(v_order)?)?;
    let raw_vertices =
        unique_node(vertices_map, node.pointer("bspline_vertices")?)?.reals("vertices")?;
    let vertices = transpose_v_major_to_u_major(&raw_vertices, n_u, n_v, vertex_dim)?;
    Some(LegacySurfaceData {
        u_periodic,
        v_periodic,
        u_order,
        v_order,
        n_u,
        n_v,
        vertex_dim,
        vertices,
        u_mult,
        v_mult,
        u_knots,
        v_knots,
    })
}

fn extract_patch_surface(
    node: &Node<'_>,
    cp_surfaces: &BTreeMap<u32, Option<Node<'_>>>,
    bezier_grids: &BTreeMap<u32, Option<Node<'_>>>,
    bezier_patches: &BTreeMap<u32, Option<Node<'_>>>,
    split_patches: &BTreeMap<u32, Option<Node<'_>>>,
) -> Option<LegacySurfaceData> {
    let col = usize::try_from(node.integer("col")?).ok()?;
    let row = usize::try_from(node.integer("row")?).ok()?;
    let cps = unique_node(cp_surfaces, node.pointer("cps")?)?;
    let grid = unique_node(bezier_grids, cps.pointer("bezier")?)?;
    extract_grid_patch(&grid, col, row, bezier_patches, split_patches)
}

fn extract_grid_patch(
    grid: &Node<'_>,
    col: usize,
    row: usize,
    bezier_patches: &BTreeMap<u32, Option<Node<'_>>>,
    split_patches: &BTreeMap<u32, Option<Node<'_>>>,
) -> Option<LegacySurfaceData> {
    let col_count = usize::try_from(grid.integer("col_count")?).ok()?;
    let row_count = usize::try_from(grid.integer("row_count")?).ok()?;
    if col >= col_count || row >= row_count {
        return None;
    }
    let u_order = usize::from(grid.short("u_order")?);
    let v_order = usize::from(grid.short("v_order")?);
    let vertex_dim = usize::from(grid.short("vertex_dimension")?);
    if !valid_surface_shape(u_order, v_order, u_order, v_order, vertex_dim) {
        return None;
    }
    let patches = grid.pointer_list("patch")?;
    let expected = row_count.checked_mul(col_count)?;
    if patches.len() != expected {
        return None;
    }
    let patch_xmt = *patches.get(row.checked_mul(col_count)?.checked_add(col)?)?;
    if let Some(patch) = unique_node(bezier_patches, patch_xmt) {
        let raw = patch.reals("bezier_vertices")?;
        let vertices = transpose_v_major_to_u_major(&raw, u_order, v_order, vertex_dim)?;
        let u_ord_u16 = u16::try_from(u_order).ok()?;
        let v_ord_u16 = u16::try_from(v_order).ok()?;
        return Some(LegacySurfaceData {
            u_periodic: false,
            v_periodic: false,
            u_order,
            v_order,
            n_u: u_order,
            n_v: v_order,
            vertex_dim,
            vertices,
            u_mult: vec![u_ord_u16, u_ord_u16],
            v_mult: vec![v_ord_u16, v_ord_u16],
            u_knots: vec![0.0, 1.0],
            v_knots: vec![0.0, 1.0],
        });
    }
    let split_node = unique_node(split_patches, patch_xmt)?;
    extract_split_patch(&split_node, u_order, v_order, vertex_dim, bezier_patches)
}

fn poles_agree(a: &[f64], b: &[f64]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let d2: f64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| {
            let d = x - y;
            d * d
        })
        .sum();
    d2.is_finite() && d2 <= SPLIT_PATCH_SEAM_TOL * SPLIT_PATCH_SEAM_TOL
}

fn merge_split_patch_vertices(
    split_dir: u8,
    u_order: usize,
    v_order: usize,
    vertex_dim: usize,
    first_v: &[f64],
    last_v: &[f64],
) -> Option<(usize, usize, Vec<f64>)> {
    if u_order == 0 || v_order == 0 || vertex_dim == 0 {
        return None;
    }
    let patch_len = u_order.checked_mul(v_order)?.checked_mul(vertex_dim)?;
    if first_v.len() != patch_len || last_v.len() != patch_len {
        return None;
    }
    let row_width = u_order.checked_mul(vertex_dim)?;
    match split_dir {
        b'U' => {
            let u_deg = u_order.checked_sub(1)?;
            let n_u = u_order.checked_mul(2)?.checked_sub(1)?;
            let merged_len = n_u.checked_mul(v_order)?.checked_mul(vertex_dim)?;
            let f_seam_offset = u_deg.checked_mul(vertex_dim)?;
            let mut merged_v_major = Vec::new();
            merged_v_major.try_reserve_exact(merged_len).ok()?;
            for iv in 0..v_order {
                let row_off = iv.checked_mul(row_width)?;
                let row_end = row_off.checked_add(row_width)?;
                let f_seam_start = row_off.checked_add(f_seam_offset)?;
                let f_seam = first_v.get(f_seam_start..row_end)?;
                let l_seam_end = row_off.checked_add(vertex_dim)?;
                let l_seam = last_v.get(row_off..l_seam_end)?;
                if !poles_agree(f_seam, l_seam) {
                    return None;
                }
                merged_v_major.extend_from_slice(first_v.get(row_off..row_end)?);
                merged_v_major.extend_from_slice(last_v.get(l_seam_end..row_end)?);
            }
            Some((n_u, v_order, merged_v_major))
        }
        b'V' => {
            let v_deg = v_order.checked_sub(1)?;
            let n_v = v_order.checked_mul(2)?.checked_sub(1)?;
            let f_seam_start = v_deg.checked_mul(row_width)?;
            for iu in 0..u_order {
                let l_start = iu.checked_mul(vertex_dim)?;
                let l_end = l_start.checked_add(vertex_dim)?;
                let f_start = f_seam_start.checked_add(l_start)?;
                let f_end = f_seam_start.checked_add(l_end)?;
                let f_pole = first_v.get(f_start..f_end)?;
                let l_pole = last_v.get(l_start..l_end)?;
                if !poles_agree(f_pole, l_pole) {
                    return None;
                }
            }
            let merged_len = u_order.checked_mul(n_v)?.checked_mul(vertex_dim)?;
            let mut merged_v_major = Vec::new();
            merged_v_major.try_reserve_exact(merged_len).ok()?;
            merged_v_major.extend_from_slice(first_v);
            merged_v_major.extend_from_slice(last_v.get(row_width..)?);
            Some((u_order, n_v, merged_v_major))
        }
        _ => None,
    }
}

fn extract_split_patch(
    split_node: &Node<'_>,
    u_order: usize,
    v_order: usize,
    vertex_dim: usize,
    bezier_patches: &BTreeMap<u32, Option<Node<'_>>>,
) -> Option<LegacySurfaceData> {
    let split = split_node.real("split")?;
    if !split.is_finite() || split <= 0.0 || split >= 1.0 {
        return None;
    }
    let split_dir = split_node.char("split_dir")?;
    let first = unique_node(bezier_patches, split_node.pointer("first")?)?;
    let last = unique_node(bezier_patches, split_node.pointer("last")?)?;
    let first_v = first.reals("bezier_vertices")?;
    let last_v = last.reals("bezier_vertices")?;
    let u_ord_u16 = u16::try_from(u_order).ok()?;
    let v_ord_u16 = u16::try_from(v_order).ok()?;
    let (n_u, n_v, merged_v_major) =
        merge_split_patch_vertices(split_dir, u_order, v_order, vertex_dim, &first_v, &last_v)?;
    let vertices = transpose_v_major_to_u_major(&merged_v_major, n_u, n_v, vertex_dim)?;
    let (u_mult, v_mult, u_knots, v_knots) = match split_dir {
        b'U' => (
            vec![u_ord_u16, u_ord_u16.checked_sub(1)?, u_ord_u16],
            vec![v_ord_u16, v_ord_u16],
            vec![0.0, split, 1.0],
            vec![0.0, 1.0],
        ),
        b'V' => (
            vec![u_ord_u16, u_ord_u16],
            vec![v_ord_u16, v_ord_u16.checked_sub(1)?, v_ord_u16],
            vec![0.0, 1.0],
            vec![0.0, split, 1.0],
        ),
        _ => return None,
    };
    Some(LegacySurfaceData {
        u_periodic: false,
        v_periodic: false,
        u_order,
        v_order,
        n_u,
        n_v,
        vertex_dim,
        vertices,
        u_mult,
        v_mult,
        u_knots,
        v_knots,
    })
}

fn write_legacy_b_surface(
    out: &mut Vec<u8>,
    source: &[u8],
    node: &Node<'_>,
    xmt: u32,
    nurbs_xmt: u32,
) -> Result<(), CodecError> {
    out.extend_from_slice(&node_type::B_SURFACE.to_be_bytes());
    write_pointer(out, xmt)?;
    for field_name in [
        "node_id",
        "attributes_features",
        "owner",
        "next",
        "previous",
        "geometric_owner",
        "sense",
    ] {
        let range = node
            .field_range(field_name)
            .ok_or_else(|| CodecError::malformed("legacy surface missing common header field"))?;
        let bytes = source.get(range).ok_or_else(|| {
            CodecError::malformed("legacy surface header field range exceeds stream bounds")
        })?;
        out.extend_from_slice(bytes);
    }
    write_pointer(out, nurbs_xmt)?;
    write_pointer(out, NULL_XMT)?; // data = null
    Ok(())
}

fn write_synthetic_nurbs_surface(
    out: &mut Vec<u8>,
    s: &SyntheticNurbsSurface,
) -> Result<(), CodecError> {
    // BSPLINE_VERTICES (45)
    out.extend_from_slice(&node_type::BSPLINE_VERTICES.to_be_bytes());
    out.extend_from_slice(
        &u32::try_from(s.vertices.len())
            .map_err(|_| CodecError::malformed("synthetic vertex count overflow"))?
            .to_be_bytes(),
    );
    write_pointer(out, s.vertices_xmt)?;
    for &v in &s.vertices {
        out.extend_from_slice(&v.to_be_bytes());
    }
    // KNOT_MULT (127) for u and v
    for (xmt, mult) in [(s.u_mult_xmt, &s.u_mult), (s.v_mult_xmt, &s.v_mult)] {
        out.extend_from_slice(&node_type::KNOT_MULT.to_be_bytes());
        out.extend_from_slice(
            &u32::try_from(mult.len())
                .map_err(|_| CodecError::malformed("synthetic knot-mult count overflow"))?
                .to_be_bytes(),
        );
        write_pointer(out, xmt)?;
        for &m in mult {
            out.extend_from_slice(&m.to_be_bytes());
        }
    }
    // KNOT_SET (128) for u and v
    for (xmt, knots) in [(s.u_knots_xmt, &s.u_knots), (s.v_knots_xmt, &s.v_knots)] {
        out.extend_from_slice(&node_type::KNOT_SET.to_be_bytes());
        out.extend_from_slice(
            &u32::try_from(knots.len())
                .map_err(|_| CodecError::malformed("synthetic knot count overflow"))?
                .to_be_bytes(),
        );
        write_pointer(out, xmt)?;
        for &k in knots {
            out.extend_from_slice(&k.to_be_bytes());
        }
    }
    // NURBS_SURF (126)
    out.extend_from_slice(&node_type::NURBS_SURF.to_be_bytes());
    write_pointer(out, s.nurbs_xmt)?;
    out.push(u8::from(s.u_periodic));
    out.push(u8::from(s.v_periodic));
    out.extend_from_slice(&s.u_degree.to_be_bytes());
    out.extend_from_slice(&s.v_degree.to_be_bytes());
    out.extend_from_slice(&s.n_u_vertices.to_be_bytes());
    out.extend_from_slice(&s.n_v_vertices.to_be_bytes());
    out.push(NURBS_KNOT_TYPE_GENERAL);
    out.push(NURBS_KNOT_TYPE_GENERAL);
    out.extend_from_slice(
        &u32::try_from(s.u_knots.len())
            .map_err(|_| CodecError::malformed("synthetic u knot count overflow"))?
            .to_be_bytes(),
    );
    out.extend_from_slice(
        &u32::try_from(s.v_knots.len())
            .map_err(|_| CodecError::malformed("synthetic v knot count overflow"))?
            .to_be_bytes(),
    );
    out.push(u8::from(s.rational));
    out.push(u8::from(s.u_periodic)); // u_closed
    out.push(u8::from(s.v_periodic)); // v_closed
    out.push(0); // surface_form
    out.extend_from_slice(&s.vertex_dim.to_be_bytes());
    write_pointer(out, s.vertices_xmt)?;
    write_pointer(out, s.u_mult_xmt)?;
    write_pointer(out, s.v_mult_xmt)?;
    write_pointer(out, s.u_knots_xmt)?;
    write_pointer(out, s.v_knots_xmt)?;
    Ok(())
}

fn write_synthetic_identifier(
    out: &mut Vec<u8>,
    identifier: &SyntheticIdentifier,
) -> Result<(), CodecError> {
    out.extend_from_slice(&node_type::ATT_DEF_ID.to_be_bytes());
    out.extend_from_slice(
        &u32::try_from(identifier.name.len())
            .unwrap_or(0)
            .to_be_bytes(),
    );
    write_pointer(out, identifier.xmt)?;
    out.extend_from_slice(identifier.name);
    Ok(())
}

fn write_synthetic_region(out: &mut Vec<u8>, region: &SyntheticRegion) -> Result<(), CodecError> {
    out.extend_from_slice(&node_type::REGION.to_be_bytes());
    write_pointer(out, region.xmt)?;
    out.extend_from_slice(&0_u32.to_be_bytes()); // node_id
    write_pointer(out, NULL_XMT)?; // attributes_features
    write_pointer(out, region.body)?;
    write_pointer(out, region.next)?;
    write_pointer(out, region.previous)?;
    write_pointer(out, region.shell)?;
    out.push(region.region_type);
    Ok(())
}

fn write_pointer(out: &mut Vec<u8>, value: u32) -> Result<(), CodecError> {
    crate::pointer::write(out, value)
        .and(Some(()))
        .ok_or_else(|| CodecError::malformed("invalid node index during normalization"))
}

fn write_vec(out: &mut Vec<u8>, v: [f64; 3]) {
    for c in v {
        out.extend_from_slice(&c.to_be_bytes());
    }
}

fn write_default(
    out: &mut Vec<u8>,
    data_type: DataType,
    n_elements: u32,
) -> Result<(), CodecError> {
    let count = n_elements.max(1);
    for _ in 0..count {
        match data_type {
            DataType::Pointer | DataType::Tag => write_pointer(out, NULL_XMT)?,
            DataType::Integer => out.extend_from_slice(&0_u32.to_be_bytes()),
            DataType::Real => out.extend_from_slice(&NULL_REAL_BYTES),
            DataType::Byte | DataType::Logical | DataType::Char => out.push(0),
            DataType::Short => out.extend_from_slice(&0_u16.to_be_bytes()),
            DataType::Vector => write_vec(out, [0.0, 0.0, 0.0]),
            DataType::Box => {
                for _ in 0..6 {
                    out.extend_from_slice(&NULL_REAL_BYTES);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn orthonormal_x_axis(axis: [f64; 3]) -> [f64; 3] {
    let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    if !len.is_finite() || len <= 1.0e-15 {
        return [1.0, 0.0, 0.0];
    }
    let a = [axis[0] / len, axis[1] / len, axis[2] / len];
    let Some(unit) =
        cadmpeg_ir::scalar::UnitVector3::new(cadmpeg_ir::math::Vector3::new(a[0], a[1], a[2]))
    else {
        return [1.0, 0.0, 0.0];
    };
    let d = *cadmpeg_ir::scalar::reference::ReferenceRule::PARASOLID_AXIS
        .direction(unit)
        .as_raw();
    if d.is_finite() {
        [d.x, d.y, d.z]
    } else {
        [1.0, 0.0, 0.0]
    }
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

struct FinInfo {
    forward: u32,
    backward: u32,
    vertex: u32,
    other: u32,
    edge: u32,
}

enum CurveInfo {
    Line([f64; 3], bool),            // (direction, reversed)
    Conic([f64; 3], [f64; 3], bool), // (centre, normal, reversed)
}

#[derive(Default)]
struct FinOrientationContext {
    points: BTreeMap<u32, [f64; 3]>,
    vertex_points: BTreeMap<u32, u32>,
    edge_curves: BTreeMap<u32, u32>,
    curves: BTreeMap<u32, CurveInfo>,
    fins: BTreeMap<u32, FinInfo>,
}

impl FinOrientationContext {
    fn collect(primary: &PrimaryRecords<'_>) -> Self {
        let mut ctx = Self::default();
        for node in primary.nodes() {
            let xmt = node.index();
            match node.kind() {
                node_type::POINT => {
                    if let Some(xyz) = node.vector("pvec") {
                        ctx.points.insert(xmt, xyz);
                    }
                }
                node_type::VERTEX => {
                    if let Some(pt) = node.pointer("point") {
                        ctx.vertex_points.insert(xmt, pt);
                    }
                }
                node_type::EDGE => {
                    if let Some(curve) = node.pointer("curve") {
                        ctx.edge_curves.insert(xmt, curve);
                    }
                }
                node_type::LINE => {
                    if let Some(dir) = node.vector("direction") {
                        let reversed = node.char("sense") == Some(b'-');
                        ctx.curves.insert(xmt, CurveInfo::Line(dir, reversed));
                    }
                }
                node_type::CIRCLE | node_type::ELLIPSE => {
                    if let (Some(centre), Some(normal)) =
                        (node.vector("centre"), node.vector("normal"))
                    {
                        let reversed = node.char("sense") == Some(b'-');
                        ctx.curves
                            .insert(xmt, CurveInfo::Conic(centre, normal, reversed));
                    }
                }
                node_type::FIN => {
                    if let (Some(forward), Some(backward), Some(vertex), Some(other), Some(edge)) = (
                        node.pointer("forward"),
                        node.pointer("backward"),
                        node.pointer("vertex"),
                        node.pointer("other"),
                        node.pointer("edge"),
                    ) {
                        ctx.fins.insert(
                            xmt,
                            FinInfo {
                                forward,
                                backward,
                                vertex,
                                other,
                                edge,
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        ctx
    }

    fn point_of_vertex(&self, vertex: u32) -> Option<[f64; 3]> {
        let pt = *self.vertex_points.get(&vertex)?;
        self.points.get(&pt).copied()
    }

    fn resolve_fin_senses(
        &self,
        primary: &PrimaryRecords<'_>,
        out: &mut BTreeMap<u32, u8>,
        assumed: &mut usize,
    ) -> Result<(), CodecError> {
        // First pass: vertex-loop fins and fins whose endpoints determine sense.
        for node in primary.nodes().filter(|n| n.kind() == node_type::FIN) {
            let xmt = node.index();
            let Some(fin) = self.fins.get(&xmt) else {
                continue;
            };
            if fin.forward == xmt
                && fin.backward == xmt
                && fin.other == NULL_XMT
                && fin.edge == NULL_XMT
            {
                out.insert(xmt, b'?');
                continue;
            }
            if let Some(sense) = self.sense_from_endpoints(fin) {
                out.insert(xmt, sense);
            }
        }
        // Second pass: derive from partner fin where available, else assume `+`
        // (and pair its partner as `-`).
        for node in primary.nodes().filter(|n| n.kind() == node_type::FIN) {
            let xmt = node.index();
            if out.contains_key(&xmt) {
                continue;
            }
            let Some(fin) = self.fins.get(&xmt) else {
                continue;
            };
            if let Some(&partner) = out.get(&fin.other) {
                if partner == b'+' {
                    out.insert(xmt, b'-');
                    continue;
                }
                if partner == b'-' {
                    out.insert(xmt, b'+');
                    continue;
                }
            }
            out.insert(xmt, b'+');
            if fin.other != NULL_XMT && fin.other != xmt && !out.contains_key(&fin.other) {
                out.insert(fin.other, b'-');
            }
            *assumed = assumed
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("assumed FIN sense count overflow"))?;
        }
        Ok(())
    }

    fn sense_from_endpoints(&self, fin: &FinInfo) -> Option<u8> {
        let start_fin = if fin.other == NULL_XMT {
            None
        } else {
            self.fins.get(&fin.other)
        }
        .or_else(|| self.fins.get(&fin.backward))?;
        let p_start = self.point_of_vertex(start_fin.vertex)?;
        let p_end = self.point_of_vertex(fin.vertex)?;
        let chord = sub(p_end, p_start);
        if dot(chord, chord) <= 1.0e-20 {
            return None;
        }
        let curve_xmt = *self.edge_curves.get(&fin.edge)?;
        let (along_raw, reversed) = match self.curves.get(&curve_xmt)? {
            CurveInfo::Line(dir, reversed) => {
                let d = dot(chord, *dir);
                if d.abs() <= 1.0e-15 {
                    return None;
                }
                (d > 0.0, *reversed)
            }
            CurveInfo::Conic(centre, normal, reversed) => {
                let c = cross(sub(p_start, *centre), sub(p_end, *centre));
                let s = dot(c, *normal);
                if s.abs() <= 1.0e-15 {
                    return None;
                }
                (s > 0.0, *reversed)
            }
        };
        // `FIN.sense` is relative to the curve's oriented direction (`parasolid.md` §5.3).
        Some(if along_raw == reversed { b'-' } else { b'+' })
    }
}

#[cfg(test)]
mod tests {
    use super::merge_split_patch_vertices;

    #[test]
    fn merge_split_patch_vertices_rejects_zero_orders_and_overflow() {
        assert_eq!(merge_split_patch_vertices(b'U', 0, 2, 3, &[], &[]), None);
        assert_eq!(merge_split_patch_vertices(b'V', 2, 0, 3, &[], &[]), None);
        assert_eq!(merge_split_patch_vertices(b'U', 2, 0, 3, &[], &[]), None);
        assert_eq!(merge_split_patch_vertices(b'V', 0, 2, 3, &[], &[]), None);
        assert_eq!(merge_split_patch_vertices(b'U', 2, 2, 0, &[], &[]), None);
        assert_eq!(
            merge_split_patch_vertices(b'U', usize::MAX, 2, 3, &[], &[]),
            None
        );
        assert_eq!(
            merge_split_patch_vertices(b'V', 2, usize::MAX, 3, &[], &[]),
            None
        );
    }

    #[test]
    fn merge_split_patch_vertices_merges_valid_u_and_v_seams() {
        let first_u = [
            0.0, 0.0, 0.0, 1.0, 0.0, 0.0, // row 0
            0.0, 1.0, 0.0, 1.0, 1.0, 0.0, // row 1
        ];
        let last_u = [
            1.0, 0.0, 0.0, 2.0, 0.0, 0.0, // row 0
            1.0, 1.0, 0.0, 2.0, 1.0, 0.0, // row 1
        ];
        let Some((n_u, n_v, merged_u)) =
            merge_split_patch_vertices(b'U', 2, 2, 3, &first_u, &last_u)
        else {
            panic!("expected valid U split merge");
        };
        assert_eq!((n_u, n_v, merged_u.len()), (3, 2, 18));

        let first_v = [
            0.0, 0.0, 0.0, 1.0, 0.0, 0.0, // row 0
            0.0, 1.0, 0.0, 1.0, 1.0, 0.0, // row 1
        ];
        let last_v = [
            0.0, 1.0, 0.0, 1.0, 1.0, 0.0, // row 0 (shared seam)
            0.0, 2.0, 0.0, 1.0, 2.0, 0.0, // row 1
        ];
        let Some((n_u, n_v, merged_v)) =
            merge_split_patch_vertices(b'V', 2, 2, 3, &first_v, &last_v)
        else {
            panic!("expected valid V split merge");
        };
        assert_eq!((n_u, n_v, merged_v.len()), (2, 3, 18));
    }
}
