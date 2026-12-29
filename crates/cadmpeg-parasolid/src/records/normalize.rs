// SPDX-License-Identifier: Apache-2.0
//! Normalizes framed pre-11004 direct-schema transmit streams (`1012`, `3000`,
//! `4035`, `4039`, `5054`, and `5059`) into the base-11004 neutral-binary
//! layout so the shared topology graph and carrier readers decode them without
//! changing fixed-record offsets.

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
    geometry.resolve_fin_senses(primary, &mut fin_senses, &mut assumed_fin_senses);
    let topology = RegionSynthesis::collect(primary)?;

    let mut out = Vec::with_capacity(source.len());
    write_header(&mut out);

    for node in primary.nodes() {
        let kind = node.kind();
        let xmt = node.index();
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
                padded.resize(14, 0);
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

#[derive(Default)]
struct RegionSynthesis {
    body_region: BTreeMap<u32, u32>,
    body_edge: BTreeMap<u32, u32>,
    body_vertex: BTreeMap<u32, u32>,
    shell_region: BTreeMap<u32, u32>,
    attrib_identifier: BTreeMap<u32, u32>,
    face_shells: BTreeSet<u32>,
    regions: Vec<SyntheticRegion>,
    identifiers: Vec<SyntheticIdentifier>,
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
            let region_type = if body_type == 1 { b'S' } else { b'V' };
            let mut region_xmts = Vec::with_capacity(owned.len());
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
                let next = region_xmts.get(i + 1).copied().unwrap_or(NULL_XMT);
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
        Ok(out)
    }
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
            DataType::Pointer => write_pointer(out, NULL_XMT)?,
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
    let reference = if a[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let c = cross(a, reference);
    let clen = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
    if !clen.is_finite() || clen <= 1.0e-15 {
        [1.0, 0.0, 0.0]
    } else {
        [c[0] / clen, c[1] / clen, c[2] / clen]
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
    ) {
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
            *assumed += 1;
        }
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
