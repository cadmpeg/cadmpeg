// SPDX-License-Identifier: Apache-2.0
//! SMBH body encoders and edge/vertex/point normalization for source-less
//! generation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_asm::brep::records::{EndpointSlot, EvaluatedToleranceSlot};
use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    pcurve::{PcurveGeometry, PcurveMetadata},
    SolvedCurveGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, EdgeId, ShellId, VertexId};
use cadmpeg_ir::topology::Sense;

use super::{
    attributes::{
        edge_persistent_attribute_ref, encode_source_less_attributes, link_chain_attribute_ref,
        owner_attribute_ref, source_less_body_key, AttributeIndex, AttributeOwner,
        AttributeOwnerStarts,
    },
    index::NativeGenerationIndex,
    native_bytes::{
        native_curve_base, native_f64, native_history_tail, native_i64, native_ident,
        native_intcurve_base, native_length_point, native_length_prefixed_string,
        native_record_index, native_ref, native_string, native_surface_base, native_transform,
        native_vector,
    },
    native_geometry::{
        native_analytic_surface, native_nurbs_curve, native_nurbs_surface, native_pcurve,
        native_procedural_curve, native_procedural_surface, native_ref_pcurve_companion,
        native_smbh_header, Carriers, NativePcurveForm, MAX_GENERATED_CONIC_SPANS,
    },
    ownership::{first_positions, partial_owner, source_less_wire_count, OwnerLinks},
    pcurve_domains::{PcurveDomain, PcurveDomains},
    pcurve_supports::PcurveSupports,
    preconditions::{validate_source_less_body_kinds, whole_faces_of_sheets},
    records::{native_tolerant_coedge_extension, tolerant_coedge_range},
};
use crate::writer::primitives::{native_bool, native_edge_range, normalized_face_sense_to_native};
use cadmpeg_asm::units::LEN_TO_MM;

pub(super) fn encode_smbh(
    target: &CadIr,
    native: &F3dNative,
    attributes: &AttributeIndex<'_>,
) -> Result<Vec<u8>, CodecError> {
    let topology = NativeGenerationIndex::new(native);
    let geometry = &target.geometry;
    if geometry.bodies.is_empty()
        && geometry.regions.is_empty()
        && geometry.shells.is_empty()
        && geometry.faces.is_empty()
    {
        let mut bytes = native_smbh_header(target)?;
        native_ident(&mut bytes, "asmheader")?;
        native_string(&mut bytes, "231.6.3.65535")?;
        bytes.push(0x11);
        native_history_tail(&mut bytes, &F3dNative::default())?;
        return Ok(bytes);
    }
    encode_body_records(
        target,
        native,
        attributes,
        &topology,
        &Carriers::new(geometry),
    )
}

#[derive(Debug)]
struct PlannedPcurve<'a> {
    geometry: &'a PcurveGeometry,
    support: &'a SurfaceGeometry,
    form: NativePcurveForm<'a>,
    domain: PcurveDomain,
}

#[derive(Debug)]
struct NativeRecordPlan<'a> {
    body: i64,
    region: i64,
    shell: i64,
    wire: i64,
    face: i64,
    loop_: i64,
    surface: i64,
    curve: i64,
    pcurve: i64,
    coedge: i64,
    wire_coedge: i64,
    edge: i64,
    vertex: i64,
    point: i64,
    transform: i64,
    attribute: i64,
    pcurves: Vec<PlannedPcurve<'a>>,
}

impl<'a> NativeRecordPlan<'a> {
    fn for_model(
        geometry: &'a cadmpeg_ir::brep::Topology,
        native: &F3dNative,
    ) -> Result<Self, CodecError> {
        let body_start = 1;
        let region_start = native_record_index(body_start, geometry.bodies.len())?;
        let shell_start = native_record_index(region_start, geometry.regions.len())?;
        let wire_count = geometry.shells.iter().try_fold(0_usize, |total, shell| {
            total
                .checked_add(source_less_wire_count(shell)?)
                .ok_or_else(|| CodecError::NotImplemented("wire count overflows usize".into()))
        })?;
        let wire_start = native_record_index(shell_start, geometry.shells.len())?;
        let face_start = native_record_index(wire_start, wire_count)?;
        let loop_start = native_record_index(face_start, geometry.faces.len())?;
        let surface_start = native_record_index(loop_start, geometry.loops.len())?;
        let curve_start = native_record_index(surface_start, geometry.surfaces.len())?;
        let pcurve_start = native_record_index(curve_start, geometry.curves.len())?;
        let ref_pcurve_start = native_record_index(pcurve_start, geometry.pcurves.len())?;
        let mut ref_pcurve_count = 0usize;
        let mut pcurves = Vec::new();
        let supports = PcurveSupports::new(geometry);
        let domains = PcurveDomains::new(geometry, &supports, &native.tolerant_coedge_parameters)?;
        for pcurve in &geometry.pcurves {
            let domain = domains.of(&pcurve.id)?;
            let form = native_pcurve_form(pcurve, domain.descending(), || {
                let companion_ref = native_record_index(ref_pcurve_start, ref_pcurve_count)?;
                ref_pcurve_count = ref_pcurve_count.checked_add(1_usize).ok_or_else(|| {
                    CodecError::NotImplemented("reference pcurve count overflows usize".into())
                })?;
                Ok(companion_ref)
            })?;
            pcurves.push(PlannedPcurve {
                geometry: &pcurve.geometry,
                support: supports.geometry(&pcurve.id)?,
                form,
                domain,
            });
        }
        let pcurve_record_count = geometry
            .pcurves
            .len()
            .checked_add(ref_pcurve_count)
            .ok_or_else(|| {
                CodecError::NotImplemented("pcurve record count overflows usize".into())
            })?;
        let coedge_start = native_record_index(pcurve_start, pcurve_record_count)?;
        let wire_coedge_start = native_record_index(coedge_start, geometry.coedges.len())?;
        let wire_edge_count = geometry
            .shells
            .iter()
            .map(|shell| shell.wire_edges().count())
            .sum::<usize>();
        let edge_start = native_record_index(wire_coedge_start, wire_edge_count)?;
        let vertex_start = native_record_index(edge_start, geometry.edges.len())?;
        let point_start = native_record_index(vertex_start, geometry.vertices.len())?;
        let transform_start = native_record_index(point_start, geometry.points.len())?;
        let transform_count = geometry
            .bodies
            .iter()
            .filter(|body| body.transform.is_some())
            .count();
        let attribute_start = native_record_index(transform_start, transform_count)?;
        Ok(Self {
            body: body_start,
            region: region_start,
            shell: shell_start,
            wire: wire_start,
            face: face_start,
            loop_: loop_start,
            surface: surface_start,
            curve: curve_start,
            pcurve: pcurve_start,
            coedge: coedge_start,
            wire_coedge: wire_coedge_start,
            edge: edge_start,
            vertex: vertex_start,
            point: point_start,
            transform: transform_start,
            attribute: attribute_start,
            pcurves,
        })
    }
}

fn native_pcurve_form(
    pcurve: &cadmpeg_ir::geometry::pcurve::Pcurve,
    reversed: Option<bool>,
    companion_ref: impl FnOnce() -> Result<i64, CodecError>,
) -> Result<NativePcurveForm<'_>, CodecError> {
    Ok(match &pcurve.metadata {
        PcurveMetadata::AsmInline { form } => {
            let mut form = Cow::Borrowed(form);
            if let Some(reversed) = reversed.filter(|reversed| *reversed != form.wrapper_reversed) {
                form.to_mut().wrapper_reversed = reversed;
            }
            NativePcurveForm::Inline(form)
        }
        PcurveMetadata::General { form }
            if form.wrapper_reversed.is_some() || form.fit_tolerance().is_some() =>
        {
            NativePcurveForm::Inline(Cow::Owned(
                cadmpeg_ir::geometry::pcurve::PcurveInlineForm::new(
                    reversed.or(form.wrapper_reversed).unwrap_or(false),
                    [false; 4],
                    form.uv_offset
                        .unwrap_or(cadmpeg_ir::scalar::FinitePoint2::ZERO.into()),
                    form.fit_tolerance()
                        .unwrap_or(cadmpeg_ir::geometry::legacy_cache::FitTolerance::ZERO),
                ),
            ))
        }
        PcurveMetadata::General { form } => NativePcurveForm::Reference {
            reversed: reversed.unwrap_or(false),
            uv_offset: form
                .uv_offset
                .map_or([0.0, 0.0], cadmpeg_ir::scalar::FiniteVector::get),
            companion_ref: companion_ref()?,
        },
    })
}

/// The pcurves that one record cannot write for all their uses.
pub(super) fn pcurves_with_different_uses(
    geometry: &cadmpeg_ir::brep::Topology,
    native: Option<&F3dNative>,
) -> Result<HashSet<cadmpeg_ir::ids::PcurveId>, CodecError> {
    let supports = PcurveSupports::new(geometry);
    let domains = PcurveDomains::new(geometry, &supports, tolerant_coedges(native))?;
    Ok(geometry
        .pcurves
        .iter()
        .filter(|pcurve| domains.uses_differ(&pcurve.id))
        .map(|pcurve| pcurve.id.clone())
        .collect())
}

fn tolerant_coedges(
    native: Option<&F3dNative>,
) -> impl Iterator<Item = &cadmpeg_asm::brep::records::TolerantCoedgeParameters> {
    native
        .into_iter()
        .flat_map(|native| &native.tolerant_coedge_parameters)
}

pub(super) fn unwritable_pcurves(
    geometry: &cadmpeg_ir::brep::Topology,
    native: Option<&F3dNative>,
) -> Result<Vec<(cadmpeg_ir::ids::PcurveId, CodecError)>, CodecError> {
    let mut unwritable = Vec::new();
    for coedge in &geometry.coedges {
        if coedge.pcurves.len() > 1 {
            for use_ in &coedge.pcurves {
                unwritable.push((
                    use_.pcurve.clone(),
                    CodecError::NotImplemented(format!(
                        "coedge {} has an ordered pcurve collection",
                        coedge.id
                    )),
                ));
            }
        }
    }
    let mut scratch = Vec::new();
    let supports = PcurveSupports::new(geometry);
    let domains = PcurveDomains::new(geometry, &supports, tolerant_coedges(native))?;
    for pcurve in &geometry.pcurves {
        scratch.clear();
        let written = domains.of(&pcurve.id).and_then(|domain| {
            let form = native_pcurve_form(pcurve, domain.descending(), || Ok(0))?;
            let support = supports.geometry(&pcurve.id)?;
            native_pcurve(&mut scratch, &pcurve.geometry, &form, support, &domain)?;
            if let NativePcurveForm::Reference { uv_offset, .. } = form {
                native_ref_pcurve_companion(
                    &mut scratch,
                    &pcurve.geometry,
                    uv_offset,
                    support,
                    &domain,
                )?;
            }
            Ok(())
        });
        if let Err(error) = written {
            unwritable.push((pcurve.id.clone(), error));
        }
    }
    Ok(unwritable)
}

fn wire_offsets(geometry: &cadmpeg_ir::brep::Topology) -> Result<Vec<usize>, CodecError> {
    let mut total = 0_usize;
    geometry
        .shells
        .iter()
        .map(|shell| {
            let offset = total;
            total = total
                .checked_add(source_less_wire_count(shell)?)
                .ok_or_else(|| CodecError::NotImplemented("wire offset overflows usize".into()))?;
            Ok(offset)
        })
        .collect()
}

fn encode_source_less_wires(
    records: &mut Vec<u8>,
    target: &CadIr,
    topology: &NativeGenerationIndex<'_>,
    wire_start: i64,
    wire_coedge_start: i64,
    shell_start: i64,
    vertex_start: i64,
) -> Result<BTreeMap<VertexId, i64>, CodecError> {
    let geometry = &target.geometry;
    let vertex_ordinals = first_positions(geometry.vertices.iter().map(|vertex| &vertex.id));
    let edge_vertex_ids = geometry
        .edges
        .iter()
        .flat_map(cadmpeg_ir::topology::Edge::vertices)
        .collect::<BTreeSet<_>>();
    let mut free_vertex_owners = BTreeMap::new();
    let mut edge_base = 0usize;
    let mut wire_ordinal = 0usize;
    for (shell_ordinal, shell) in geometry.shells.iter().enumerate() {
        let shell_wire_count = source_less_wire_count(shell)?;
        if shell.wire_edges().next().is_some() {
            native_ident(records, "wire")?;
            native_ref(records, -1);
            native_i64(records, -1);
            native_ref(records, -1);
            native_ref(
                records,
                if shell_wire_count > 1 {
                    let next_wire = wire_ordinal.checked_add(1_usize).ok_or_else(|| {
                        CodecError::NotImplemented("wire ordinal overflows usize".into())
                    })?;
                    native_record_index(wire_start, next_wire)?
                } else {
                    -1
                },
            );
            native_ref(records, native_record_index(wire_coedge_start, edge_base)?);
            native_ref(records, native_record_index(shell_start, shell_ordinal)?);
            native_ref(records, -1);
            records.push(native_wire_side(
                topology,
                &shell.id,
                &shell.wire_edges().cloned().collect::<Vec<_>>(),
                None,
            )?);
            records.push(0x11);
            wire_ordinal = wire_ordinal
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::NotImplemented("wire ordinal overflows usize".into()))?;
            edge_base = edge_base
                .checked_add(shell.wire_edges().count())
                .ok_or_else(|| {
                    CodecError::NotImplemented("wire edge base overflows usize".into())
                })?;
        }
        for (free_ordinal, vertex_id) in shell.free_vertices().enumerate() {
            let vertex_ordinal = vertex_ordinals.get(vertex_id).copied().ok_or_else(|| {
                CodecError::InvalidInput(format!("wire references missing free vertex {vertex_id}"))
            })?;
            if edge_vertex_ids.contains(vertex_id) {
                return Err(CodecError::InvalidInput(format!(
                    "wire vertex {vertex_id} is both free and an edge endpoint"
                )));
            }
            let owner = native_record_index(wire_start, wire_ordinal)?;
            if free_vertex_owners
                .insert(vertex_id.clone(), owner)
                .is_some()
            {
                return Err(CodecError::InvalidInput(format!(
                    "free vertex {vertex_id} belongs to more than one wire"
                )));
            }
            native_ident(records, "wire")?;
            native_ref(records, -1);
            native_i64(records, -1);
            native_ref(records, -1);
            let next_free = free_ordinal.checked_add(1_usize).ok_or_else(|| {
                CodecError::NotImplemented("free vertex ordinal overflows usize".into())
            })?;
            native_ref(
                records,
                if next_free < shell.free_vertices().count() {
                    let next_wire = wire_ordinal.checked_add(1_usize).ok_or_else(|| {
                        CodecError::NotImplemented("wire ordinal overflows usize".into())
                    })?;
                    native_record_index(wire_start, next_wire)?
                } else {
                    -1
                },
            );
            native_ref(records, -1);
            native_ref(records, native_record_index(shell_start, shell_ordinal)?);
            native_ref(records, native_record_index(vertex_start, vertex_ordinal)?);
            records.push(native_wire_side(topology, &shell.id, &[], Some(vertex_id))?);
            records.push(0x11);
            wire_ordinal = wire_ordinal
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::NotImplemented("wire ordinal overflows usize".into()))?;
        }
    }
    if edge_vertex_ids
        .iter()
        .any(|vertex| !vertex_ordinals.contains_key(vertex))
        || vertex_ordinals.keys().any(|vertex| {
            !edge_vertex_ids.contains(vertex) && !free_vertex_owners.contains_key(*vertex)
        })
    {
        return Err(CodecError::InvalidInput(
            "source-less F3D vertices must be edge endpoints or free wire vertices".into(),
        ));
    }
    Ok(free_vertex_owners)
}

fn encode_owner_records(
    records: &mut Vec<u8>,
    geometry: &cadmpeg_ir::brep::Topology,
    attributes: &AttributeIndex<'_>,
    starts: &NativeRecordPlan<'_>,
    wire_offsets: &[usize],
    first_faces: &HashMap<&ShellId, i64>,
) -> Result<(), CodecError> {
    let links = OwnerLinks::new(geometry)?;
    let index = |start: i64, position: Option<usize>| {
        position.map_or(Ok(-1), |position| native_record_index(start, position))
    };
    let mut next_transform = 0_usize;
    for ((ordinal, body), link) in geometry.bodies.iter().enumerate().zip(&links.bodies) {
        let transform = body.transform.is_some().then_some(next_transform);
        next_transform = next_transform
            .checked_add(usize::from(body.transform.is_some()))
            .ok_or_else(|| CodecError::NotImplemented("transform count overflows usize".into()))?;
        native_ident(records, "body")?;
        native_ref(
            records,
            owner_attribute_ref(
                attributes,
                AttributeOwner::Body(body),
                ordinal,
                starts.attribute,
            )?,
        );
        native_i64(records, source_less_body_key(attributes, body)?);
        let first_wire = link.first_wire_shell.map(|shell| wire_offsets[shell]);
        for reference in [
            -1,
            native_record_index(starts.region, link.first_region)?,
            index(starts.wire, first_wire)?,
            index(starts.transform, transform)?,
        ] {
            native_ref(records, reference);
        }
        records.push(0x11);
    }
    for link in &links.regions {
        native_ident(records, "region")?;
        native_ref(records, -1);
        native_i64(records, -1);
        for reference in [
            -1,
            index(starts.region, link.next)?,
            native_record_index(starts.shell, link.first_shell)?,
            native_record_index(starts.body, link.body)?,
        ] {
            native_ref(records, reference);
        }
        records.push(0x11);
    }
    for ((shell, link), wire) in geometry.shells.iter().zip(&links.shells).zip(wire_offsets) {
        let first_wire = (source_less_wire_count(shell)? != 0).then_some(*wire);
        native_ident(records, "shell")?;
        native_ref(records, -1);
        native_i64(records, -1);
        for reference in [
            -1,
            index(starts.shell, link.next)?,
            -1,
            first_faces.get(&shell.id).copied().unwrap_or(-1),
            index(starts.wire, first_wire)?,
            native_record_index(starts.region, link.region)?,
        ] {
            native_ref(records, reference);
        }
        records.push(0x11);
    }
    Ok(())
}

fn encode_wire_coedges(
    records: &mut Vec<u8>,
    geometry: &cadmpeg_ir::brep::Topology,
    edge_positions: &HashMap<&EdgeId, usize>,
    wire_offsets: &[usize],
    wire_start: i64,
    wire_coedge_start: i64,
    edge_start: i64,
) -> Result<BTreeMap<EdgeId, i64>, CodecError> {
    let mut owners = BTreeMap::new();
    let mut base = 0usize;
    for (shell, wire) in geometry.shells.iter().zip(wire_offsets) {
        let count = shell.wire_edges().count();
        for (ordinal, edge_id) in shell.wire_edges().enumerate() {
            let edge = edge_positions.get(edge_id).copied().ok_or_else(|| {
                CodecError::malformed(format_args!("wire references missing edge {edge_id}"))
            })?;
            let coedge = |ordinal: usize| -> Result<i64, CodecError> {
                let index = base.checked_add(ordinal).ok_or_else(|| {
                    CodecError::NotImplemented("wire coedge index overflows usize".into())
                })?;
                native_record_index(wire_coedge_start, index)
            };
            if owners.insert(edge_id.clone(), coedge(ordinal)?).is_some() {
                return Err(CodecError::malformed(format_args!(
                    "wire edge {edge_id} belongs to more than one shell"
                )));
            }
            native_ident(records, "coedge")?;
            native_ref(records, -1);
            native_i64(records, -1);
            let next_ordinal = ordinal
                .checked_add(1_usize)
                .and_then(|next| next.checked_rem(count))
                .ok_or_else(|| {
                    CodecError::NotImplemented("wire coedge next ordinal overflows usize".into())
                })?;
            let prev_ordinal = if ordinal == 0 {
                count.checked_sub(1_usize)
            } else {
                ordinal.checked_sub(1_usize)
            }
            .ok_or_else(|| {
                CodecError::NotImplemented("wire coedge previous ordinal underflows usize".into())
            })?;
            for reference in [
                -1,
                coedge(next_ordinal)?,
                coedge(prev_ordinal)?,
                -1,
                native_record_index(edge_start, edge)?,
            ] {
                native_ref(records, reference);
            }
            records.push(0x0b);
            native_ref(records, native_record_index(wire_start, *wire)?);
            native_i64(records, 0);
            native_ref(records, -1);
            records.push(0x11);
        }
        base = base
            .checked_add(count)
            .ok_or_else(|| CodecError::NotImplemented("wire coedge base overflows usize".into()))?;
    }
    Ok(owners)
}

/// The curves every edge of which carries a retained reversed sense. The
/// decoder states such a curve on its edges' own parameterization, the
/// reverse of the native record (asm.md §5, "Edge"), so the writer writes the
/// record as the reverse of the curve.
fn reversed_curves<'a>(
    target: &'a CadIr,
    topology: &NativeGenerationIndex<'_>,
) -> HashSet<&'a CurveId> {
    crate::writer::primitives::reversed_curve_ids(&target.geometry.edges, |edge| {
        retained_sense(topology, edge)
    })
}

fn retained_sense(
    topology: &NativeGenerationIndex<'_>,
    edge: &cadmpeg_ir::topology::Edge,
) -> Sense {
    topology
        .edge_continuities
        .get(edge.id.as_str())
        .map_or(Sense::Forward, |metadata| metadata.sense)
}

pub(super) fn surface_has_no_form(
    model: &Carriers<'_>,
    surface: &cadmpeg_ir::geometry::Surface,
) -> Result<bool, CodecError> {
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

    match surface.geometry.solved() {
        Some(
            SolvedSurfaceGeometry::Plane(_)
            | SolvedSurfaceGeometry::Cylinder(_)
            | SolvedSurfaceGeometry::Cone(_)
            | SolvedSurfaceGeometry::Sphere(_)
            | SolvedSurfaceGeometry::Torus(_)
            | SolvedSurfaceGeometry::Nurbs(_),
        ) => Ok(false),
        Some(SolvedSurfaceGeometry::Polygonal(_) | SolvedSurfaceGeometry::Transformed(_)) => {
            Ok(true)
        }
        None | Some(SolvedSurfaceGeometry::Unknown { .. }) => {
            native_procedural_surface(&mut Vec::new(), model, surface).map(|written| !written)
        }
    }
}

pub(super) fn edge_curve_ranges(
    geometry: &cadmpeg_ir::brep::Topology,
) -> HashMap<&CurveId, [f64; 2]> {
    let mut ranges = HashMap::<&CurveId, [f64; 2]>::new();
    for edge in &geometry.edges {
        let (Some(curve), Some(range)) = (edge.curve(), edge.param_range()) else {
            continue;
        };
        let [a, b] = range.get();
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        if lo < hi && lo.is_finite() && hi.is_finite() {
            ranges
                .entry(curve)
                .and_modify(|existing| {
                    existing[0] = existing[0].min(lo);
                    existing[1] = existing[1].max(hi);
                })
                .or_insert([lo, hi]);
        }
    }
    ranges
}

pub(super) fn curve_has_no_form(
    model: &Carriers<'_>,
    curve: &cadmpeg_ir::geometry::Curve,
    range: Option<[f64; 2]>,
) -> Result<bool, CodecError> {
    match curve.geometry.solved() {
        Some(
            SolvedCurveGeometry::Line(_)
            | SolvedCurveGeometry::Circle(_)
            | SolvedCurveGeometry::Ellipse(_)
            | SolvedCurveGeometry::Nurbs(_)
            | SolvedCurveGeometry::Degenerate(_),
        ) => Ok(false),
        Some(
            solved @ (SolvedCurveGeometry::Parabola(_)
            | SolvedCurveGeometry::Hyperbola(_)
            | SolvedCurveGeometry::Polyline(_)),
        ) => Ok(range.is_none_or(|span| solved.to_nurbs(span, MAX_GENERATED_CONIC_SPANS).is_err())),
        Some(
            SolvedCurveGeometry::Composite { .. }
            | SolvedCurveGeometry::Transformed(_)
            | SolvedCurveGeometry::Unknown { .. },
        ) => Ok(true),
        None => {
            native_procedural_curve(&mut Vec::new(), model, curve, false).map(|written| !written)
        }
    }
}

fn encode_source_less_curves(
    records: &mut Vec<u8>,
    target: &CadIr,
    topology: &NativeGenerationIndex<'_>,
    model: &Carriers<'_>,
) -> Result<(), CodecError> {
    let geometry = &target.geometry;
    let reversed = reversed_curves(target, topology);
    let ranges = edge_curve_ranges(geometry);
    for carrier in &geometry.curves {
        let reverse = reversed.contains(&carrier.id);
        match carrier.geometry.solved() {
            Some(SolvedCurveGeometry::Line(line_curve)) => {
                let mut line_curve = *line_curve;
                if reverse {
                    line_curve.reverse_parameterization();
                }
                let origin = line_curve.origin().get();
                let direction = *line_curve.direction().as_raw();
                native_curve_base(records, "straight")?;
                native_length_point(records, [origin.x, origin.y, origin.z]);
                native_vector(records, [direction.x, direction.y, direction.z]);
            }
            Some(SolvedCurveGeometry::Circle(circle_curve)) => {
                let mut circle_curve = *circle_curve;
                if reverse {
                    circle_curve.reverse_parameterization();
                }
                let center = circle_curve.center().get();
                let axis = *circle_curve.frame().axis().as_raw();
                let ref_direction = *circle_curve.frame().reference().as_raw();
                let radius = circle_curve.radius().get();
                native_curve_base(records, "ellipse")?;
                native_length_point(records, [center.x, center.y, center.z]);
                native_vector(records, [axis.x, axis.y, axis.z]);
                native_vector(
                    records,
                    [
                        ref_direction.x * radius / LEN_TO_MM,
                        ref_direction.y * radius / LEN_TO_MM,
                        ref_direction.z * radius / LEN_TO_MM,
                    ],
                );
                native_f64(records, 1.0);
            }
            Some(SolvedCurveGeometry::Ellipse(ellipse_curve)) => {
                let mut ellipse_curve = *ellipse_curve;
                if reverse {
                    ellipse_curve.reverse_parameterization();
                }
                let center = ellipse_curve.center().get();
                let axis = *ellipse_curve.frame().axis().as_raw();
                let major_direction = *ellipse_curve.frame().reference().as_raw();
                let major_radius = ellipse_curve.major_radius().get();
                let minor_radius = ellipse_curve.minor_radius().get();
                native_curve_base(records, "ellipse")?;
                native_length_point(records, [center.x, center.y, center.z]);
                native_vector(records, [axis.x, axis.y, axis.z]);
                native_vector(
                    records,
                    [
                        major_direction.x * major_radius / LEN_TO_MM,
                        major_direction.y * major_radius / LEN_TO_MM,
                        major_direction.z * major_radius / LEN_TO_MM,
                    ],
                );
                native_f64(records, minor_radius / major_radius);
            }
            Some(SolvedCurveGeometry::Nurbs(ref curve)) => {
                if !native_procedural_curve(records, model, carrier, reverse)? {
                    native_intcurve_base(records, reverse)?;
                    native_nurbs_curve(records, curve)?;
                }
            }
            Some(
                solved @ (SolvedCurveGeometry::Parabola(_)
                | SolvedCurveGeometry::Hyperbola(_)
                | SolvedCurveGeometry::Polyline(_)),
            ) => {
                let range = ranges.get(&carrier.id).copied().ok_or_else(|| {
                    CodecError::NotImplemented(format!(
                        "source-less F3D cannot serialize unbounded conic or polyline curve {}",
                        carrier.id
                    ))
                })?;
                let nurbs = solved
                    .to_nurbs(range, MAX_GENERATED_CONIC_SPANS)
                    .map_err(|error| CodecError::NotImplemented(error.to_string()))?;
                native_intcurve_base(records, reverse)?;
                native_nurbs_curve(records, &nurbs)?;
            }
            None => {
                if !native_procedural_curve(records, model, carrier, reverse)? {
                    return Err(CodecError::NotImplemented(format!(
                        "source-less F3D cannot serialize cacheless procedural curve {}",
                        carrier.id
                    )));
                }
            }
            Some(SolvedCurveGeometry::Degenerate(degenerate_curve)) => {
                let point = degenerate_curve.point().get();
                native_curve_base(records, "degenerate_curve")?;
                native_length_point(records, [point.x, point.y, point.z]);
                records.extend_from_slice(&[0x0b, 0x0b]);
            }
            _ => {
                return Err(CodecError::NotImplemented(
                    "source-less F3D does not support this curve carrier".into(),
                ));
            }
        }
        records.push(0x11);
    }
    Ok(())
}

fn encode_body_records(
    target: &CadIr,
    native: &F3dNative,
    attributes: &AttributeIndex<'_>,
    topology: &NativeGenerationIndex<'_>,
    model: &Carriers<'_>,
) -> Result<Vec<u8>, CodecError> {
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

    let geometry = &target.geometry;
    let mut any_wires = false;
    for shell in &geometry.shells {
        if source_less_wire_count(shell)? != 0 {
            any_wires = true;
            break;
        }
    }
    if geometry.bodies.is_empty()
        || geometry.regions.is_empty()
        || geometry.shells.is_empty()
        || geometry.loops.len() < geometry.faces.len()
        || geometry.faces.is_empty() && !any_wires
    {
        return Err(CodecError::NotImplemented(
            "source-less F3D generation requires owned face topology".into(),
        ));
    }
    let double_sided = |face: &cadmpeg_ir::ids::FaceId| {
        (topology.face_sidedness.get(face.as_str())).is_some_and(|side| side.containment.is_some())
    };
    let sheet_faces = whole_faces_of_sheets(geometry, double_sided);
    validate_source_less_body_kinds(geometry, |face| {
        double_sided(face) || sheet_faces.contains(face)
    })?;

    let plan = NativeRecordPlan::for_model(geometry, native)?;
    let NativeRecordPlan {
        body: body_start,
        shell: shell_start,
        wire: wire_start,
        face: face_start,
        loop_: loop_start,
        surface: surface_start,
        pcurve: pcurve_start,
        coedge: coedge_start,
        wire_coedge: wire_coedge_start,
        edge: edge_start,
        vertex: vertex_start,
        attribute: attribute_start,
        ref pcurves,
        ..
    } = plan;
    let offsets = wire_offsets(geometry)?;
    let shell_positions = first_positions(geometry.shells.iter().map(|shell| &shell.id));
    let face_positions = first_positions(geometry.faces.iter().map(|face| &face.id));
    let loop_positions = first_positions(geometry.loops.iter().map(|loop_| &loop_.id));
    let surface_positions = first_positions(geometry.surfaces.iter().map(|surface| &surface.id));
    let coedge_positions = first_positions(geometry.coedges.iter().map(|coedge| &coedge.id));
    let edge_positions = first_positions(geometry.edges.iter().map(|edge| &edge.id));
    let pcurve_positions = first_positions(geometry.pcurves.iter().map(|pcurve| &pcurve.id));
    let mut shell_face_positions = HashMap::<&ShellId, Vec<usize>>::new();
    let mut first_faces = HashMap::new();
    for (position, face) in geometry.faces.iter().enumerate() {
        shell_face_positions
            .entry(&face.shell)
            .or_default()
            .push(position);
        if let Entry::Vacant(first) = first_faces.entry(&face.shell) {
            first.insert(native_record_index(face_start, position)?);
        }
    }

    let mut records = Vec::new();
    native_ident(&mut records, "asmheader")?;
    native_string(&mut records, "231.6.3.65535")?;
    records.push(0x11);
    encode_owner_records(
        &mut records,
        geometry,
        attributes,
        &plan,
        &offsets,
        &first_faces,
    )?;

    let free_vertex_owners = encode_source_less_wires(
        &mut records,
        target,
        topology,
        wire_start,
        wire_coedge_start,
        shell_start,
        vertex_start,
    )?;

    for (face_ordinal_global, face) in geometry.faces.iter().enumerate() {
        let shell_ordinal = shell_positions
            .get(&face.shell)
            .copied()
            .ok_or_else(|| CodecError::malformed(format_args!("face {} has no shell", face.id)))?;
        let siblings = shell_face_positions
            .get(&geometry.shells[shell_ordinal].id)
            .map_or(&[][..], Vec::as_slice);
        let ordinal = siblings.binary_search(&face_ordinal_global).map_err(|_| {
            CodecError::malformed(format_args!("shell does not own face {}", face.id))
        })?;
        let first_loop = face
            .loops
            .boundary()
            .ok_or_else(|| partial_owner(face.id.as_str()))?
            .iter()
            .next()
            .ok_or_else(|| {
                CodecError::NotImplemented(
                    "source-less F3D face generation requires every face to own a loop".into(),
                )
            })?;
        let loop_position = loop_positions.get(first_loop).copied().ok_or_else(|| {
            CodecError::malformed(format_args!("face references missing loop {first_loop}"))
        })?;
        let surface_position = surface_positions
            .get(&face.surface)
            .copied()
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "face references missing surface {}",
                    face.surface
                ))
            })?;
        native_ident(&mut records, "face")?;
        native_ref(
            &mut records,
            owner_attribute_ref(
                attributes,
                AttributeOwner::Face(face),
                face_ordinal_global,
                attribute_start,
            )?,
        );
        native_i64(&mut records, -1);
        native_ref(&mut records, -1);
        let next_ordinal = ordinal.checked_add(1_usize).ok_or_else(|| {
            CodecError::NotImplemented("face sibling ordinal overflows usize".into())
        })?;
        native_ref(
            &mut records,
            match siblings.get(next_ordinal) {
                None => -1,
                Some(position) => native_record_index(face_start, *position)?,
            },
        );
        native_ref(
            &mut records,
            native_record_index(loop_start, loop_position)?,
        );
        native_ref(
            &mut records,
            native_record_index(shell_start, shell_ordinal)?,
        );
        native_ref(&mut records, -1);
        native_ref(
            &mut records,
            native_record_index(surface_start, surface_position)?,
        );
        records.push(native_bool(
            native_face_sense(face, &geometry.surfaces[surface_position].geometry)
                == Sense::Reversed,
        ));
        native_face_sidedness(&mut records, topology, face, sheet_faces.contains(&face.id));
        records.push(0x11);
    }

    let mut next_loops =
        HashMap::<&cadmpeg_ir::ids::LoopId, Option<&cadmpeg_ir::ids::LoopId>>::new();
    for face in &geometry.faces {
        if let Some(face_loops) = face.loops.boundary() {
            let mut iter = face_loops.iter().peekable();
            while let Some(loop_id) = iter.next() {
                next_loops.insert(loop_id, iter.peek().copied());
            }
        }
    }
    for loop_ in &geometry.loops {
        let face_position = face_positions.get(&loop_.face).copied().ok_or_else(|| {
            CodecError::malformed(format_args!("loop references missing face {}", loop_.face))
        })?;
        let first = loop_.coedges().first().ok_or_else(|| {
            CodecError::malformed(format_args!("loop {} has no coedges", loop_.id))
        })?;
        let coedge_position = coedge_positions.get(first).copied().ok_or_else(|| {
            CodecError::malformed(format_args!("loop references missing coedge {first}"))
        })?;
        native_ident(&mut records, "loop")?;
        native_ref(&mut records, -1);
        native_i64(&mut records, -1);
        native_ref(&mut records, -1);
        let face = &geometry.faces[face_position];
        let next_id = next_loops.get(&loop_.id).copied().ok_or_else(|| {
            if face.loops.boundary().is_none() {
                partial_owner(face.id.as_str())
            } else {
                CodecError::malformed(format_args!(
                    "face {} does not own loop {}",
                    face.id, loop_.id
                ))
            }
        })?;
        let next_loop = if let Some(next_id) = next_id {
            let position = loop_positions.get(next_id).copied().ok_or_else(|| {
                CodecError::malformed(format_args!("face references missing loop {next_id}"))
            })?;
            native_record_index(loop_start, position)?
        } else {
            -1
        };
        native_ref(&mut records, next_loop);
        native_ref(
            &mut records,
            native_record_index(coedge_start, coedge_position)?,
        );
        native_ref(
            &mut records,
            native_record_index(face_start, face_position)?,
        );
        records.push(0x11);
    }

    for surface in &geometry.surfaces {
        match surface.geometry.solved() {
            Some(SolvedSurfaceGeometry::Nurbs(ref nurbs)) => {
                if !native_procedural_surface(&mut records, model, surface)? {
                    native_surface_base(&mut records, "spline")?;
                    native_nurbs_surface(&mut records, nurbs)?;
                }
            }
            Some(SolvedSurfaceGeometry::Polygonal(_)) => {
                return Err(CodecError::NotImplemented(format!(
                    "source-less F3D face generation does not support polygonal surface carrier {}",
                    surface.id
                )));
            }
            Some(SolvedSurfaceGeometry::Transformed(_)) => {
                return Err(CodecError::NotImplemented(format!(
                    "source-less F3D face generation does not support transformed surface carrier {}",
                    surface.id
                )));
            }
            None | Some(SolvedSurfaceGeometry::Unknown { .. }) => {
                if !native_procedural_surface(&mut records, model, surface)? {
                    return Err(CodecError::NotImplemented(format!(
                        "source-less F3D face generation does not support surface carrier {}",
                        surface.id
                    )));
                }
            }
            Some(analytic) => {
                native_analytic_surface(&mut records, analytic, native_surface_base, None)?;
            }
        }
        records.push(0x11);
    }

    encode_source_less_curves(&mut records, target, topology, model)?;

    for pcurve in pcurves {
        native_pcurve(
            &mut records,
            pcurve.geometry,
            &pcurve.form,
            pcurve.support,
            &pcurve.domain,
        )?;
        records.push(0x11);
    }
    for pcurve in pcurves {
        if let NativePcurveForm::Reference { uv_offset, .. } = pcurve.form {
            native_ref_pcurve_companion(
                &mut records,
                pcurve.geometry,
                uv_offset,
                pcurve.support,
                &pcurve.domain,
            )?;
            records.push(0x11);
        }
    }

    for (coedge_ordinal, coedge) in geometry.coedges.iter().enumerate() {
        if coedge.pcurves.len() > 1 {
            return Err(CodecError::NotImplemented(format!(
                "coedge {} has an ordered pcurve collection",
                coedge.id
            )));
        }
        let Some((next_id, previous_id)) = loop_positions
            .get(&coedge.owner_loop)
            .and_then(|position| geometry.loops[*position].ring_neighbors_of(coedge))
        else {
            return Err(CodecError::malformed(format_args!(
                "coedge {} is absent from its owning loop ring",
                coedge.id
            )));
        };
        let next = coedge_positions.get(&next_id).copied();
        let previous = coedge_positions.get(&previous_id).copied();
        let radial = coedge_positions.get(&coedge.radial_next).copied();
        let edge = edge_positions.get(&coedge.edge).copied();
        let owner = loop_positions.get(&coedge.owner_loop).copied();
        let (Some(next), Some(previous), Some(radial), Some(edge), Some(owner)) =
            (next, previous, radial, edge, owner)
        else {
            return Err(CodecError::malformed(format_args!(
                "coedge {} has an unresolved topology reference",
                coedge.id
            )));
        };
        let tolerant_range = tolerant_coedge_range(topology, &coedge.id);
        native_ident(
            &mut records,
            if tolerant_range.is_some() {
                "tcoedge"
            } else {
                "coedge"
            },
        )?;
        native_ref(
            &mut records,
            link_chain_attribute_ref(
                attributes,
                &cadmpeg_ir::attributes::AttributeTarget::Coedge(coedge.id.clone()),
                attribute_start,
            )?,
        );
        native_i64(&mut records, -1);
        native_ref(&mut records, -1);
        native_ref(&mut records, native_record_index(coedge_start, next)?);
        native_ref(&mut records, native_record_index(coedge_start, previous)?);
        native_ref(
            &mut records,
            if radial == coedge_ordinal {
                -1
            } else {
                native_record_index(coedge_start, radial)?
            },
        );
        native_ref(&mut records, native_record_index(edge_start, edge)?);
        records.push(native_bool(coedge.sense == Sense::Reversed));
        native_ref(&mut records, native_record_index(loop_start, owner)?);
        native_i64(&mut records, 0);
        let pcurve_ref = coedge
            .pcurves
            .first()
            .map(|use_| {
                let pcurve_id = &use_.pcurve;
                pcurve_positions
                    .get(pcurve_id)
                    .copied()
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "coedge references missing pcurve {pcurve_id}"
                        ))
                    })
                    .and_then(|ordinal| native_record_index(pcurve_start, ordinal))
            })
            .transpose()?
            .unwrap_or(-1);
        native_ref(&mut records, pcurve_ref);
        if let Some(range) = tolerant_range {
            native_f64(&mut records, range[0]);
            native_f64(&mut records, range[1]);
            native_tolerant_coedge_extension(&mut records, &model.records, topology, &coedge.id)?;
        }
        records.push(0x11);
    }

    let mut wire_edge_owners = encode_wire_coedges(
        &mut records,
        geometry,
        &edge_positions,
        &offsets,
        wire_start,
        wire_coedge_start,
        edge_start,
    )?;
    apply_native_edge_owners(target, topology, coedge_start, &mut wire_edge_owners)?;

    encode_source_less_edges_vertices_points(
        &mut records,
        target,
        attributes,
        topology,
        &plan,
        SourceLessOwners {
            edges: &wire_edge_owners,
            free_vertices: &free_vertex_owners,
        },
    )?;
    for body in &geometry.bodies {
        if let Some(transform) = body.transform {
            native_transform(&mut records, topology, body, transform)?;
            records.push(0x11);
        }
    }
    encode_source_less_attributes(
        &mut records,
        target,
        attributes,
        attribute_start,
        AttributeOwnerStarts {
            body: body_start,
            face: face_start,
            coedge: coedge_start,
            edge: edge_start,
            vertex: vertex_start,
        },
    )?;
    native_history_tail(&mut records, native)?;
    let mut bytes = native_smbh_header(target)?;
    bytes.extend_from_slice(&records);
    Ok(bytes)
}

#[derive(Clone, Copy)]
struct SourceLessOwners<'o> {
    edges: &'o BTreeMap<cadmpeg_ir::ids::EdgeId, i64>,
    free_vertices: &'o BTreeMap<VertexId, i64>,
}

fn encode_source_less_edges_vertices_points(
    records: &mut Vec<u8>,
    target: &CadIr,
    attributes: &AttributeIndex<'_>,
    topology: &NativeGenerationIndex<'_>,
    starts: &NativeRecordPlan<'_>,
    owners: SourceLessOwners<'_>,
) -> Result<(), CodecError> {
    let SourceLessOwners {
        edges: edge_owners,
        free_vertices: free_vertex_owners,
    } = owners;
    let NativeRecordPlan {
        curve: curve_start,
        edge: edge_start,
        vertex: vertex_start,
        point: point_start,
        attribute: attribute_start,
        ..
    } = *starts;
    let geometry = &target.geometry;
    let vertex_ordinals = first_positions(geometry.vertices.iter().map(|vertex| &vertex.id));
    let curve_ordinals = first_positions(geometry.curves.iter().map(|curve| &curve.id));
    let point_ordinals = first_positions(geometry.points.iter().map(|point| &point.id));
    let reversed_curves = reversed_curves(target, topology);
    let edge_positions = first_positions(geometry.edges.iter().map(|edge| &edge.id));
    let mut first_edge_uses = HashMap::new();
    for (ordinal, edge) in geometry.edges.iter().enumerate() {
        if let Some(start) = edge.start() {
            first_edge_uses
                .entry(start)
                .or_insert((ordinal, EndpointSlot::Start));
        }
        if let Some(end) = edge.end() {
            first_edge_uses
                .entry(end)
                .or_insert((ordinal, EndpointSlot::End));
        }
    }
    for (edge_ordinal, edge) in geometry.edges.iter().enumerate() {
        let Some(ends) = &edge.ends else {
            return Err(CodecError::NotImplemented(format!(
                "source-less F3D edge generation does not encode edge {} with no vertex",
                edge.id
            )));
        };
        let start = vertex_ordinals.get(&ends.start).copied();
        let end = vertex_ordinals.get(&ends.end).copied();
        let (Some(start), Some(end)) = (start, end) else {
            return Err(CodecError::malformed(format_args!(
                "edge {} has an unresolved vertex",
                edge.id
            )));
        };
        let curve = edge
            .curve()
            .map(|curve_id| {
                curve_ordinals.get(curve_id).copied().ok_or_else(|| {
                    CodecError::malformed(format_args!("edge references missing curve {curve_id}"))
                })
            })
            .transpose()?;
        let curve_ref =
            curve.map_or(Ok(-1), |ordinal| native_record_index(curve_start, ordinal))?;
        let range = match edge.param_range() {
            Some(range) => range.get(),
            None if ends.start == ends.end && edge.curve().is_some() => {
                return Err(CodecError::NotImplemented(format!(
                    "source-less F3D edge generation requires a parameter range for edge {}",
                    edge.id
                )));
            }
            None => [0.0, 1.0],
        };
        let range = curve.map_or(range, |ordinal| {
            native_edge_range(range, &geometry.curves[ordinal].geometry)
        });
        native_ident(
            records,
            if edge.tolerance.is_some() {
                "tedge"
            } else {
                "edge"
            },
        )?;
        let persistent =
            edge_persistent_attribute_ref(attributes, edge, edge_ordinal, attribute_start)?;
        native_ref(
            records,
            if let Some(reference) = persistent {
                reference
            } else {
                link_chain_attribute_ref(
                    attributes,
                    &cadmpeg_ir::attributes::AttributeTarget::Edge(edge.id.clone()),
                    attribute_start,
                )?
            },
        );
        native_i64(records, -1);
        native_ref(records, -1);
        native_ref(records, native_record_index(vertex_start, start)?);
        native_f64(records, range[0]);
        native_ref(records, native_record_index(vertex_start, end)?);
        native_f64(records, range[1]);
        native_ref(records, edge_owners.get(&edge.id).copied().unwrap_or(-1));
        native_ref(records, curve_ref);
        let (sense, continuity) = edge_record_metadata(topology, edge, &reversed_curves);
        records.push(native_bool(sense == Sense::Reversed));
        native_length_prefixed_string(records, continuity)?;
        native_tolerant_edge_tail(records, topology, edge);
        records.push(0x11);
    }
    for vertex in &geometry.vertices {
        let point = point_ordinals.get(&vertex.point).copied();
        let Some(point) = point else {
            return Err(CodecError::malformed(format_args!(
                "vertex {} has an unresolved carrier",
                vertex.id
            )));
        };
        let ownership = free_vertex_owners.get(&vertex.id).copied();
        native_ident(
            records,
            if vertex.tolerance.is_some()
                || topology.tolerant_vertices.contains_key(vertex.id.as_str())
            {
                "tvertex"
            } else {
                "vertex"
            },
        )?;
        native_ref(
            records,
            link_chain_attribute_ref(
                attributes,
                &cadmpeg_ir::attributes::AttributeTarget::Vertex(vertex.id.clone()),
                attribute_start,
            )?,
        );
        native_i64(records, -1);
        native_ref(records, -1);
        if let Some(wire) = ownership {
            native_ref(records, wire);
            native_i64(records, -1);
        } else {
            let (edge, endpoint_index) = vertex_ownership(
                geometry,
                topology,
                vertex,
                &edge_positions,
                &first_edge_uses,
            )?;
            native_ref(records, native_record_index(edge_start, edge)?);
            native_i64(records, i64::from(endpoint_index.code()));
        }
        native_ref(records, native_record_index(point_start, point)?);
        native_tolerant_vertex_tail(records, topology, vertex);
        records.push(0x11);
    }
    for point in &geometry.points {
        native_ident(records, "point")?;
        native_ref(records, -1);
        native_i64(records, -1);
        native_ref(records, -1);
        native_length_point(
            records,
            [
                point.position().get().x,
                point.position().get().y,
                point.position().get().z,
            ],
        );
        records.push(0x11);
    }
    Ok(())
}

fn vertex_ownership(
    geometry: &cadmpeg_ir::brep::Topology,
    topology: &NativeGenerationIndex<'_>,
    vertex: &cadmpeg_ir::topology::Vertex,
    edge_positions: &HashMap<&cadmpeg_ir::ids::EdgeId, usize>,
    first_edge_uses: &HashMap<&VertexId, (usize, EndpointSlot)>,
) -> Result<(usize, EndpointSlot), CodecError> {
    if let Some(metadata) = topology.vertex_ownerships.get(vertex.id.as_str()) {
        let ordinal = edge_positions
            .get(&metadata.owning_edge)
            .copied()
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "vertex {} references missing owning edge {}",
                    vertex.id, metadata.owning_edge
                ))
            })?;
        let edge = &geometry.edges[ordinal];
        let valid = match metadata.endpoint_index {
            EndpointSlot::Start => edge.start() == Some(&vertex.id),
            EndpointSlot::End => edge.end() == Some(&vertex.id),
        };
        if !valid {
            return Err(CodecError::malformed(format_args!(
                "vertex {} endpoint slot {} conflicts with owning edge {}",
                vertex.id,
                metadata.endpoint_index.code(),
                metadata.owning_edge
            )));
        }
        return Ok((ordinal, metadata.endpoint_index));
    }
    first_edge_uses
        .get(&vertex.id)
        .copied()
        .ok_or_else(|| CodecError::malformed(format_args!("vertex {} has no edge", vertex.id)))
}

fn native_face_sidedness(
    records: &mut Vec<u8>,
    topology: &NativeGenerationIndex<'_>,
    face: &cadmpeg_ir::topology::Face,
    whole_sheet: bool,
) {
    let containment = topology
        .face_sidedness
        .get(face.id.as_str())
        .and_then(|metadata| metadata.containment)
        .or(whole_sheet.then_some(cadmpeg_asm::brep::records::FaceContainment::Out));
    records.push(native_bool(containment.is_some()));
    if let Some(containment) = containment {
        records.push(match containment {
            cadmpeg_asm::brep::records::FaceContainment::In => 0x0a,
            cadmpeg_asm::brep::records::FaceContainment::Out => 0x0b,
        });
    }
}

fn native_face_sense(face: &cadmpeg_ir::topology::Face, surface: &SurfaceGeometry) -> Sense {
    let carrier_flipped = matches!(
        surface.solved(),
        Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Torus(torus))
            if (torus.minor_radius().get() < 0.0) != torus.parameter_frame_reversed()
    );
    normalized_face_sense_to_native(face.sense, carrier_flipped)
}

fn native_wire_side(
    topology: &NativeGenerationIndex<'_>,
    shell: &ShellId,
    edges: &[cadmpeg_ir::ids::EdgeId],
    free_vertex: Option<&VertexId>,
) -> Result<u8, CodecError> {
    let mut matches = topology
        .wires_by_shell
        .get(shell.as_str())
        .into_iter()
        .flatten()
        .copied()
        .filter(|wire| wire.members.edges() == edges && wire.members.free_vertex() == free_vertex);
    let side = match (matches.next(), matches.next()) {
        (None, _) => cadmpeg_asm::brep::records::WireSide::Out,
        (Some(wire), None) => wire.side,
        (Some(_), Some(_)) => {
            return Err(CodecError::NotImplemented(format!(
                "source-less F3D generation has duplicate native wire metadata on shell {shell}"
            )));
        }
    };
    Ok(match side {
        cadmpeg_asm::brep::records::WireSide::In => 0x0a,
        cadmpeg_asm::brep::records::WireSide::Out => 0x0b,
    })
}

fn native_tolerant_vertex_tail(
    records: &mut Vec<u8>,
    topology: &NativeGenerationIndex<'_>,
    vertex: &cadmpeg_ir::topology::Vertex,
) {
    let stored = topology.tolerant_vertices.get(vertex.id.as_str()).copied();
    let tolerance = match (vertex.tolerance, stored.map(|tail| tail.evaluated_slot)) {
        (Some(tolerance), _) => Some(tolerance.get()),
        (None, Some(EvaluatedToleranceSlot::Unset { .. })) => Some(-1.0),
        (
            None,
            Some(EvaluatedToleranceSlot::Absent {} | EvaluatedToleranceSlot::Evaluated { .. }),
        ) => None,
        (None, None) => return,
    };
    // The record stores three f64 tolerance slots: the two leading slots
    // verbatim (default: the -1 unevaluated sentinel) and the evaluated
    // tolerance last, followed by a version-gated trailing integer (0 or 1,
    // retained verbatim and elided when absent in the source; fresh
    // generation writes 0). A negative tolerance is the
    // unevaluated sentinel, stored verbatim; a non-negative tolerance
    // converts from millimetres to centimetres.
    let leading = stored.as_ref().map_or([-1.0; 2], |tail| {
        tail.leading_tolerances
            .map(cadmpeg_ir::scalar::FiniteReal::get)
    });
    let trailing = stored
        .as_ref()
        .map_or(Some(0), |tail| tail.evaluated_slot.trailing());
    for value in leading {
        native_f64(records, value);
    }
    let Some(tolerance) = tolerance else {
        return;
    };
    native_f64(
        records,
        if tolerance < 0.0 {
            tolerance
        } else {
            tolerance / LEN_TO_MM
        },
    );
    if let Some(trailing) = trailing {
        native_i64(records, trailing);
    }
}

fn native_tolerant_edge_tail(
    records: &mut Vec<u8>,
    topology: &NativeGenerationIndex<'_>,
    edge: &cadmpeg_ir::topology::Edge,
) {
    let Some(tolerance) = edge.tolerance else {
        return;
    };
    native_f64(records, tolerance.get() / LEN_TO_MM);
    let (revision, trailing) = topology
        .tolerant_edges
        .get(edge.id.as_str())
        .map_or((23100, Some(0)), |tail| {
            (tail.entity_revision, tail.trailing_field)
        });
    native_i64(records, revision);
    if let Some(trailing) = trailing {
        native_i64(records, trailing);
    }
}

fn edge_record_metadata<'a>(
    topology: &NativeGenerationIndex<'a>,
    edge: &cadmpeg_ir::topology::Edge,
    reversed_curves: &HashSet<&CurveId>,
) -> (Sense, &'a str) {
    let metadata = topology.edge_continuities.get(edge.id.as_str()).copied();
    let sense = match retained_sense(topology, edge) {
        Sense::Reversed
            if edge
                .curve()
                .is_none_or(|curve| reversed_curves.contains(curve)) =>
        {
            Sense::Reversed
        }
        Sense::Reversed | Sense::Forward => Sense::Forward,
    };
    let continuity = metadata.map_or("unknown", |metadata| metadata.continuity.as_str());
    (sense, continuity)
}

fn apply_native_edge_owners(
    target: &CadIr,
    topology: &NativeGenerationIndex<'_>,
    coedge_start: i64,
    owners: &mut BTreeMap<cadmpeg_ir::ids::EdgeId, i64>,
) -> Result<(), CodecError> {
    let edges = target
        .geometry
        .edges
        .iter()
        .map(|edge| &edge.id)
        .collect::<HashSet<_>>();
    let coedge_positions = first_positions(target.geometry.coedges.iter().map(|coedge| &coedge.id));
    for ownership in topology.edge_ownerships {
        if !edges.contains(&ownership.edge) {
            return Err(CodecError::malformed(format_args!(
                "F3D edge ownership {} references missing edge {}",
                ownership.id(),
                ownership.edge
            )));
        }
        let owner = match &ownership.owner_coedge {
            None => -1,
            Some(owner) => {
                if let Some(&ordinal) = coedge_positions.get(owner) {
                    let coedge = &target.geometry.coedges[ordinal];
                    if coedge.edge != ownership.edge {
                        return Err(CodecError::malformed(format_args!(
                            "F3D edge ownership {} selects a coedge of another edge",
                            ownership.id()
                        )));
                    }
                    native_record_index(coedge_start, ordinal)?
                } else if owners.contains_key(&ownership.edge) {
                    continue;
                } else {
                    return Err(CodecError::malformed(format_args!(
                        "F3D edge ownership {} references missing coedge {owner}",
                        ownership.id()
                    )));
                }
            }
        };
        owners.insert(ownership.edge.clone(), owner);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::codec::write::MissingStateForm;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use std::io::Cursor;

    use crate::test_support::smbh_geometry_fixture::{
        synthetic_free_vertex_body_smbh, synthetic_wire_body_smbh,
    };
    use crate::test_support::zip_fixture::f3d_with_smbh;
    use crate::writer::generate::write_new;

    #[test]
    fn source_less_face_on_a_reversed_frame_torus_writes_the_native_sense() {
        use super::native_face_sense;
        use cadmpeg_ir::geometry::analytic::TorusSurface;
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
        use cadmpeg_ir::math::{Point3, Vector3};
        use cadmpeg_ir::topology::Sense;

        let face = cadmpeg_ir::examples::unit_cube()
            .expect("unit cube fixture is admitted")
            .geometry
            .faces[0]
            .clone();
        let face = cadmpeg_ir::topology::Face {
            sense: Sense::Reversed,
            ..face
        };
        for (minor, expected) in [(2.0, Sense::Forward), (-2.0, Sense::Reversed)] {
            let standard = TorusSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                6.0,
                minor,
            )
            .expect("torus");
            let carrier = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
                TorusSurface::with_parameter_frame_reversed(
                    standard.center(),
                    *standard.frame(),
                    standard.major_radius(),
                    standard.minor_radius(),
                    true,
                ),
            ));
            assert_eq!(
                native_face_sense(&face, &carrier),
                expected,
                "minor {minor}"
            );
        }
    }

    #[test]
    fn a_face_from_a_reversed_source_carrier_reads_back_with_its_sense() {
        use crate::test_support::native_fixture::f3d_native_mut;
        use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;

        let decoded = crate::test_support::native_fixture::decode_full(&f3d_with_smbh(
            &synthetic_geometry_smbh(),
        ));
        let (mut target, _, _) = decoded.into_parts();
        target.source = None;
        let face = target.geometry.faces[0].id.clone();
        let sense = target.geometry.faces[0].sense;
        {
            let mut native = f3d_native_mut(&mut target);
            let sidedness = native
                .face_sidedness
                .iter_mut()
                .find(|metadata| metadata.face == face)
                .expect("the face has its sidedness record");
            sidedness.carrier_flipped = true;
            sidedness.native_sense = sense.reversed();
        }
        let mut output = Vec::new();
        write_new(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &target,
            MissingStateForm::GeometryTrue,
            &mut output,
        )
        .expect("the face writes");
        let written = crate::F3dCodec
            .decode(&mut Cursor::new(&output), &DecodeOptions::default())
            .expect("the written file decodes");
        assert_eq!(written.ir().geometry.faces.len(), 1);
        assert_eq!(written.ir().geometry.faces[0].sense, sense);
    }

    #[test]
    fn two_attribute_id_groups_on_face_and_edge_survive_round_trip() {
        use crate::test_support::native_fixture::f3d_native_mut;
        use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
        use cadmpeg_f3d_native::records::sketch_links::PersistentSubentityTag;
        use cadmpeg_ir::attributes::AttributeTarget;

        let decoded = crate::test_support::native_fixture::decode_full(&f3d_with_smbh(
            &synthetic_geometry_smbh(),
        ));
        let (mut target, _, _) = decoded.into_parts();
        target.source = None;
        let face = target.geometry.faces[0].id.clone();
        let edge = target.geometry.edges[0].id.clone();
        {
            let mut native = f3d_native_mut(&mut target);
            native.persistent_subentity_tags.extend([
                PersistentSubentityTag {
                    id: "f3d:brep:persistent-subentity-tag#900:0".into(),
                    target: AttributeTarget::Face(face.clone()),
                    selector: 0,
                    token: cadmpeg_core::nonblank_literal!("100"),
                    token_integer: 100,
                    discriminator: 0,
                    design_references: vec![1],
                    ordinal: 0,
                },
                PersistentSubentityTag {
                    id: "f3d:brep:persistent-subentity-tag#901:0".into(),
                    target: AttributeTarget::Face(face.clone()),
                    selector: 0,
                    token: cadmpeg_core::nonblank_literal!("101"),
                    token_integer: 101,
                    discriminator: 0,
                    design_references: vec![2],
                    ordinal: 0,
                },
                PersistentSubentityTag {
                    id: "f3d:brep:persistent-subentity-tag#902:0".into(),
                    target: AttributeTarget::Edge(edge.clone()),
                    selector: 0,
                    token: cadmpeg_core::nonblank_literal!("200"),
                    token_integer: 200,
                    discriminator: 0,
                    design_references: vec![3],
                    ordinal: 0,
                },
                PersistentSubentityTag {
                    id: "f3d:brep:persistent-subentity-tag#903:0".into(),
                    target: AttributeTarget::Edge(edge.clone()),
                    selector: 0,
                    token: cadmpeg_core::nonblank_literal!("201"),
                    token_integer: 201,
                    discriminator: 0,
                    design_references: vec![4],
                    ordinal: 0,
                },
            ]);
        }
        let mut output = Vec::new();
        write_new(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &target,
            MissingStateForm::GeometryTrue,
            &mut output,
        )
        .expect("two tag attribute groups per face and edge write");
        let written = crate::F3dCodec
            .decode(&mut Cursor::new(&output), &DecodeOptions::default())
            .expect("written file decodes");
        let native = crate::test_support::native_fixture::f3d_native(written.ir());
        let face_groups: std::collections::BTreeSet<&str> = native
            .persistent_subentity_tags
            .iter()
            .filter(|tag| matches!(&tag.target, AttributeTarget::Face(_)))
            .map(PersistentSubentityTag::attribute_id)
            .collect();
        let edge_groups: std::collections::BTreeSet<&str> = native
            .persistent_subentity_tags
            .iter()
            .filter(|tag| matches!(&tag.target, AttributeTarget::Edge(_)))
            .map(PersistentSubentityTag::attribute_id)
            .collect();
        assert_eq!(face_groups.len(), 2, "{face_groups:#?}");
        assert_eq!(edge_groups.len(), 2, "{edge_groups:#?}");
    }

    fn decoded_wire(bytes: &[u8]) -> cadmpeg_ir::CadIr {
        let decoded = crate::F3dCodec
            .decode(
                &mut Cursor::new(f3d_with_smbh(bytes)),
                &DecodeOptions::default(),
            )
            .expect("source wire is admitted");
        let (mut target, _, _) = decoded.into_parts();
        target.source = None;
        target.native = cadmpeg_ir::native::Native::default();
        target
    }

    #[test]
    fn invalid_wire_membership_is_dropped_and_the_rest_written() {
        let target = decoded_wire(&synthetic_free_vertex_body_smbh());
        let mut valid_output = Vec::new();
        write_new(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &target,
            MissingStateForm::GeometryTrue,
            &mut valid_output,
        )
        .expect("unmodified free wire writes");
        assert!(!valid_output.is_empty());

        let mut missing = target.clone();
        missing.geometry.vertices.clear();

        let mut unowned = target.clone();
        let mut extra_vertex = unowned.geometry.vertices[0].clone();
        extra_vertex.id = cadmpeg_ir::ids::VertexId::mint("test:wire:vertex#unowned")
            .expect("test identity is admitted");
        unowned.geometry.vertices.push(extra_vertex);

        let mut duplicated = target;
        duplicated.geometry.shells[0].add_free_vertex(duplicated.geometry.vertices[0].id.clone());

        let mut endpoint = decoded_wire(&synthetic_wire_body_smbh());
        endpoint.geometry.shells[0].add_free_vertex(
            endpoint.geometry.edges[0]
                .ends
                .as_ref()
                .unwrap()
                .start
                .clone(),
        );

        for (target, reason) in [
            (missing, "wire references missing free vertex"),
            (
                unowned,
                "source-less F3D vertices must be edge endpoints or free wire vertices",
            ),
            (duplicated, "belongs to more than one wire"),
            (endpoint, "is both free and an edge endpoint"),
        ] {
            let mut output = Vec::new();
            let generated = write_new(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                &target,
                MissingStateForm::GeometryTrue,
                &mut output,
            )
            .expect("invalid wire ownership still writes");
            crate::F3dCodec
                .decode(&mut Cursor::new(&output), &DecodeOptions::default())
                .expect("the written file decodes");
            assert!(
                generated
                    .losses
                    .iter()
                    .any(|loss| loss.message.contains(reason)),
                "{reason}: {:?}",
                generated.losses
            );
        }
    }
}
