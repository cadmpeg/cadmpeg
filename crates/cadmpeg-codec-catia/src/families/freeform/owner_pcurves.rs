// SPDX-License-Identifier: Apache-2.0
//! Native spherical UV jets selected by complete source owner occurrences.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationStorage;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::end_order::EndOrder;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbsPoles};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::topology::{Coedge, PcurveUse, Sense, Vertex};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use super::weighted_edges::FileEdgeTables;
use crate::admission::FamilyEntityAdmission;
use crate::analytic::charts::{ConeChart, CylinderChart, SphereChart, TorusChart};
use crate::families::b2::records::{b2_cone_geometry, b2_sphere_geometry, b2_torus_geometry};
use crate::families::consolidated::allocation::AllocationJournal;
use crate::families::consolidated::edge_identity::{endpoint_address, source_tag};
use crate::families::consolidated::owner_closure::OwnerClosureIndex;
use crate::wire::records::{
    family_pcurve_from_record_in_sources, ConsolidatedFamily, ConsolidatedRecord, SourceExtent,
};

const OPERATION: &str = "transfer source-owned spherical pcurves";
const STREAM: &str = "consolidated_a20";
const TAG: &str = "source_owned_sphere_jet";

#[derive(Default)]
pub(in crate::families) struct AttachResult {
    pub(in crate::families) pcurves: usize,
    pub(in crate::families) unresolved_source_uses: usize,
    pub(in crate::families) unresolved_identity_collisions: usize,
    pub(in crate::families) unresolved_existing_uses: usize,
}

#[derive(Clone)]
struct Plan {
    coedge: usize,
    pcurve: Pcurve,
    directed: DirectedParameterRange,
    source_offset: u64,
    use_slots: Vec<PcurveUse>,
    replaced_pcurve: Option<PcurveId>,
}

/// Whether `coedge` already carries pcurve use(s) whose coedge `pcurves` field
/// and referenced pcurve entity/`geometry` fields are all byte-exact (the
/// implicit sparse default when absent from `annotations.exactness()`).
fn already_exact(coedge: &Coedge, annotations: &cadmpeg_ir::Annotations) -> bool {
    let coedge_exact = annotations
        .exactness()
        .get(coedge.id.as_str())
        .is_none_or(|note| {
            note.fields()
                .get("pcurves")
                .copied()
                .unwrap_or_else(|| note.entity())
                == Exactness::ByteExact
        });
    !coedge.pcurves.is_empty()
        && coedge_exact
        && coedge.pcurves.iter().all(|usage| {
            annotations
                .exactness()
                .get(usage.pcurve.as_str())
                .is_none_or(|note| {
                    note.entity() == Exactness::ByteExact
                        && note
                            .fields()
                            .get("geometry")
                            .copied()
                            .unwrap_or(Exactness::ByteExact)
                            == Exactness::ByteExact
                })
        })
}

fn replaceable(coedge: &Coedge, annotations: &cadmpeg_ir::Annotations) -> bool {
    coedge.pcurves.len() <= 1
        && (coedge.pcurves.is_empty()
            || annotations
                .exactness()
                .get(coedge.id.as_str())
                .is_some_and(|note| {
                    note.fields().get("pcurves").copied() == Some(Exactness::Derived)
                }))
        && coedge.pcurves.iter().all(|usage| {
            usage.isoparametric.is_none()
                && !annotations.provenance.contains_key(usage.pcurve.as_str())
                && annotations
                    .exactness()
                    .get(usage.pcurve.as_str())
                    .is_some_and(|note| {
                        note.entity() == Exactness::Derived
                            && note.fields().get("geometry").copied() == Some(Exactness::Derived)
                    })
        })
}

pub(super) fn endpoint_matches(point: Point3, stored: Point3, tolerance: f64) -> bool {
    if point.distance(stored) <= tolerance {
        return true;
    }
    let mut outside = [0.0; 3];
    for (distance, (actual, expected)) in outside.iter_mut().zip([
        (point.x, stored.x),
        (point.y, stored.y),
        (point.z, stored.z),
    ]) {
        let Some(rounded) = cadmpeg_core::convert::f32_from_f64(expected) else {
            return false;
        };
        if f64::from(rounded) != expected {
            return false;
        }
        let lower = f64::from(rounded.next_down()).midpoint(expected);
        let upper = f64::from(rounded.next_up()).midpoint(expected);
        if !lower.is_finite() || !upper.is_finite() {
            return false;
        }
        *distance = (lower - actual).max(actual - upper).max(0.0);
    }
    outside[0].hypot(outside[1]).hypot(outside[2]) <= tolerance
}

fn lifted_point(
    ctx: &DecodeContext<'_>,
    geometry: &PcurveGeometry,
    surface: &SurfaceGeometry,
    parameter: f64,
) -> Result<Option<Point3>, CodecError> {
    let Some(uv) = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
        cadmpeg_ir::eval::decode::pcurve_uv(ctx, geometry, parameter),
    )?)?
    else {
        return Ok(None);
    };
    Ok(
        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::surface_point(ctx, surface, uv.get().u, uv.get().v),
        )?)?
        .map(cadmpeg_ir::scalar::FinitePoint3::get),
    )
}

fn edge_curve_point(
    ctx: &DecodeContext<'_>,
    curve: &cadmpeg_ir::geometry::CurveGeometry,
    parameter: f64,
) -> Result<Option<Point3>, CodecError> {
    Ok(
        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::curve_point(ctx, curve, parameter),
        )?)?
        .map(cadmpeg_ir::scalar::FinitePoint3::get),
    )
}

fn golden_minimize(
    mut lo: f64,
    mut hi: f64,
    mut distance: impl FnMut(f64) -> Result<Option<f64>, CodecError>,
) -> Result<Option<(f64, f64)>, CodecError> {
    const INV_PHI: f64 = 0.618_033_988_749_894_9;
    const GOLDEN_PARAM_REL_TOL: f64 = 1.0e-12;
    let mut c = hi - INV_PHI * (hi - lo);
    let mut d = lo + INV_PHI * (hi - lo);
    let (Some(mut fc), Some(mut fd)) = (distance(c)?, distance(d)?) else {
        return Ok(None);
    };
    for _ in 0..60 {
        if (hi - lo) <= GOLDEN_PARAM_REL_TOL * lo.abs().max(hi.abs()).max(1.0) {
            break;
        }
        if fc <= fd {
            hi = d;
            d = c;
            fd = fc;
            c = hi - INV_PHI * (hi - lo);
            let Some(next) = distance(c)? else {
                return Ok(None);
            };
            fc = next;
        } else {
            lo = c;
            c = d;
            fc = fd;
            d = lo + INV_PHI * (hi - lo);
            let Some(next) = distance(d)? else {
                return Ok(None);
            };
            fd = next;
        }
    }
    let mid = lo.midpoint(hi);
    let Some(fm) = distance(mid)? else {
        return Ok(None);
    };
    Ok(Some((mid, fm)))
}

fn locate_unique_parameter(
    ctx: &DecodeContext<'_>,
    geometry: &PcurveGeometry,
    surface: &SurfaceGeometry,
    range: [f64; 2],
    target: Point3,
    tolerance: f64,
) -> Result<Option<f64>, CodecError> {
    const SAMPLES: usize = 128;
    const UNIQUE_PARAM_MERGE_REL_GAP: f64 = 1.0e-7;
    let [lo, hi] = range;
    if !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return Ok(None);
    }
    let span = hi - lo;
    let samples = u32::try_from(SAMPLES).map_err(|_| CodecError::malformed("sample count"))?;
    let mut distances = Vec::with_capacity(SAMPLES + 1);
    let mut params = Vec::with_capacity(SAMPLES + 1);
    for i in 0..=SAMPLES {
        let frac = f64::from(u32::try_from(i).map_err(|_| CodecError::malformed("sample index"))?)
            / f64::from(samples);
        let t = lo + span * frac;
        let Some(point) = lifted_point(ctx, geometry, surface, t)? else {
            return Ok(None);
        };
        params.push(t);
        distances.push(point.distance(target));
    }
    let mut brackets = Vec::new();
    if distances[0] <= distances[1] {
        brackets.push((params[0], params[1]));
    }
    for (d, p) in distances.windows(3).zip(params.windows(3)) {
        if d[1] <= d[0] && d[1] <= d[2] {
            brackets.push((p[0], p[2]));
        }
    }
    if distances[SAMPLES] <= distances[SAMPLES - 1] {
        brackets.push((params[SAMPLES - 1], params[SAMPLES]));
    }
    let merge_gap = UNIQUE_PARAM_MERGE_REL_GAP * span.max(1.0);
    let mut matches: Vec<f64> = Vec::new();
    for (a, b) in brackets {
        let Some((t_star, _)) = golden_minimize(a, b, |t| {
            Ok(lifted_point(ctx, geometry, surface, t)?.map(|p| p.distance(target)))
        })?
        else {
            continue;
        };
        let Some(point) = lifted_point(ctx, geometry, surface, t_star)? else {
            continue;
        };
        if endpoint_matches(point, target, tolerance)
            && matches.iter().all(|prev| (prev - t_star).abs() > merge_gap)
        {
            matches.push(t_star);
        }
    }
    Ok(matches
        .as_slice()
        .first()
        .copied()
        .filter(|_| matches.len() == 1))
}

fn subrange_matches_edge_curve(
    ctx: &DecodeContext<'_>,
    geometry: &PcurveGeometry,
    surface: &SurfaceGeometry,
    subrange: [f64; 2],
    edge_curve: (&cadmpeg_ir::geometry::CurveGeometry, [f64; 2]),
    tolerance: f64,
) -> Result<bool, CodecError> {
    const INTERIOR_STATIONS: usize = 5;
    const CURVE_SAMPLES: usize = 32;
    let (curve, [c_lo, c_hi]) = edge_curve;
    if !(c_lo.is_finite() && c_hi.is_finite() && c_lo < c_hi) {
        return Ok(false);
    }
    let c_span = c_hi - c_lo;
    let c_samples =
        u32::try_from(CURVE_SAMPLES).map_err(|_| CodecError::malformed("curve sample count"))?;
    for step in 1..=INTERIOR_STATIONS {
        let frac = f64::from(u32::try_from(step).map_err(|_| CodecError::malformed("station"))?)
            / f64::from(
                u32::try_from(INTERIOR_STATIONS + 1)
                    .map_err(|_| CodecError::malformed("station count"))?,
            );
        let t = subrange[0] + (subrange[1] - subrange[0]) * frac;
        let Some(lifted) = lifted_point(ctx, geometry, surface, t)? else {
            return Ok(false);
        };
        // Fast path: check corresponding fraction on the edge's 3D curve first.
        let s_est = c_lo + c_span * frac;
        if edge_curve_point(ctx, curve, s_est)?
            .is_some_and(|on_curve| lifted.distance(on_curve) <= tolerance)
        {
            continue;
        }
        // General check: locate nearest point on the edge's 3D curve within tolerance.
        let mut best_i = 0;
        let mut best_d = f64::INFINITY;
        for i in 0..=CURVE_SAMPLES {
            let cf = f64::from(u32::try_from(i).map_err(|_| CodecError::malformed("curve idx"))?)
                / f64::from(c_samples);
            let s = c_lo + c_span * cf;
            let Some(on_curve) = edge_curve_point(ctx, curve, s)? else {
                return Ok(false);
            };
            let d = lifted.distance(on_curve);
            if d < best_d {
                best_d = d;
                best_i = i;
            }
        }
        let (a_i, b_i) = if best_i == 0 {
            (0, 1)
        } else {
            (
                best_i
                    .checked_sub(1)
                    .ok_or_else(|| CodecError::malformed("bracket"))?,
                best_i
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("bracket"))?
                    .min(CURVE_SAMPLES),
            )
        };
        let a = c_lo
            + c_span * f64::from(u32::try_from(a_i).map_err(|_| CodecError::malformed("bracket"))?)
                / f64::from(c_samples);
        let b = c_lo
            + c_span * f64::from(u32::try_from(b_i).map_err(|_| CodecError::malformed("bracket"))?)
                / f64::from(c_samples);
        let Some((_, min_d)) = golden_minimize(a, b, |s| {
            Ok(edge_curve_point(ctx, curve, s)?.map(|p| lifted.distance(p)))
        })?
        else {
            return Ok(false);
        };
        if min_d > tolerance {
            return Ok(false);
        }
    }
    Ok(true)
}

fn directed_range(
    ctx: &DecodeContext<'_>,
    geometry: &PcurveGeometry,
    surface: &SurfaceGeometry,
    range: [f64; 2],
    endpoints: [(Point3, f64); 2],
    edge_curve: Option<(&cadmpeg_ir::geometry::CurveGeometry, [f64; 2])>,
    sense: Sense,
) -> Result<Option<DirectedParameterRange>, CodecError> {
    let mut lifted = [None; 2];
    for (at, parameter) in range.into_iter().enumerate() {
        lifted[at] = lifted_point(ctx, geometry, surface, parameter)?;
    }
    let [Some(first), Some(second)] = lifted else {
        return Ok(None);
    };
    let meets =
        |image, (stored, tolerance): (Point3, f64)| endpoint_matches(image, stored, tolerance);
    let [start, end] = endpoints;
    if let Some(along_edge) = EndOrder::of(
        meets(first, start) && meets(second, end),
        meets(first, end) && meets(second, start),
    )
    .and_then(EndOrder::sense)
    {
        let mut directed = range;
        if along_edge != sense {
            directed.reverse();
        }
        return Ok(Some(
            DirectedParameterRange::new(directed).map_err(CodecError::malformed)?,
        ));
    }
    // Untrimmed jet fallback: locate unique interior parameters matching both
    // edge vertices and confirm interior agreement against the edge's 3D curve.
    let (Some(curve), Some(t_start), Some(t_end)) = (
        edge_curve,
        locate_unique_parameter(ctx, geometry, surface, range, start.0, start.1)?,
        locate_unique_parameter(ctx, geometry, surface, range, end.0, end.1)?,
    ) else {
        return Ok(None);
    };
    let interior_tol = start.1.max(end.1);
    if t_start == t_end
        || !subrange_matches_edge_curve(
            ctx,
            geometry,
            surface,
            [t_start, t_end],
            curve,
            interior_tol,
        )?
    {
        return Ok(None);
    }
    let directed = if sense == Sense::Forward {
        [t_start, t_end]
    } else {
        [t_end, t_start]
    };
    Ok(Some(
        DirectedParameterRange::new(directed).map_err(CodecError::malformed)?,
    ))
}

fn vertex_point(index: &ModelIndex<'_>, vertex: &Vertex, linear: f64) -> Option<(Point3, f64)> {
    let point = index
        .points(vertex.point.as_str(), StandardIndex)?
        .position()
        .get();
    let tolerance = vertex.tolerance.map_or(linear, |t| t.get().max(linear));
    Some((point, tolerance))
}

fn retained_size(
    plan: &Plan,
    annotations: &cadmpeg_ir::Annotations,
    coedge: &Coedge,
) -> Result<usize, CodecError> {
    let PcurveGeometry::Nurbs { nurbs } = &plan.pcurve.geometry else {
        return Err(CodecError::malformed(
            "source jet lost its NURBS representation",
        ));
    };
    let mut bytes = std::mem::size_of::<Pcurve>();
    let mut add = |count: usize, width: usize| -> Result<(), CodecError> {
        bytes = count
            .checked_mul(width)
            .and_then(|n| bytes.checked_add(n))
            .ok_or_else(|| CodecError::malformed("source pcurve retention exceeds its lane"))?;
        Ok(())
    };
    let id_length = plan.pcurve.id.as_str().len();
    add(4, id_length)?;
    add(nurbs.knots().as_slice().len(), std::mem::size_of::<f64>())?;
    match nurbs.pole_rows() {
        PcurveNurbsPoles::Polynomial { points } => add(
            points.len(),
            std::mem::size_of::<cadmpeg_ir::scalar::FinitePoint2>(),
        )?,
        PcurveNurbsPoles::Rational { points } => add(
            points.len(),
            std::mem::size_of::<
                cadmpeg_ir::geometry::pcurve::WeightedPole2<cadmpeg_ir::scalar::FinitePoint2>,
            >(),
        )?,
    }
    add(
        1,
        std::mem::size_of::<(String, cadmpeg_ir::AnnotationProvenance)>(),
    )?;
    let stream_entry_bytes = std::mem::size_of::<usize>()
        .checked_mul(2)
        .and_then(|pair| pair.checked_add(std::mem::size_of::<cadmpeg_ir::StreamName>()))
        .and_then(|n| n.checked_add("catia:".len()))
        .and_then(|n| n.checked_add(STREAM.len()))
        .and_then(|n| n.checked_add(TAG.len()))
        .ok_or_else(|| CodecError::malformed("source pcurve retention exceeds its lane"))?;
    add(1, stream_entry_bytes)?;
    add(
        1,
        std::mem::size_of::<(String, cadmpeg_ir::annotations::ExactnessNote)>(),
    )?;
    let geometry_field_bytes =
        std::mem::size_of::<(cadmpeg_ir::annotations::FieldName, Exactness)>()
            .checked_add("geometry".len())
            .ok_or_else(|| CodecError::malformed("source pcurve retention exceeds its lane"))?;
    add(1, geometry_field_bytes)?;
    if coedge.pcurves.is_empty() {
        add(1, std::mem::size_of::<PcurveUse>())?;
    }
    let old = annotations.exactness().get(coedge.id.as_str());
    if old.is_none() {
        let entity_note_bytes = coedge
            .id
            .as_str()
            .len()
            .checked_add(std::mem::size_of::<(
                String,
                cadmpeg_ir::annotations::ExactnessNote,
            )>())
            .ok_or_else(|| CodecError::malformed("source pcurve retention exceeds its lane"))?;
        add(1, entity_note_bytes)?;
    }
    if old.is_none_or(|note| !note.fields().contains_key("pcurves")) {
        let pcurves_field_bytes =
            std::mem::size_of::<(cadmpeg_ir::annotations::FieldName, Exactness)>()
                .checked_add("pcurves".len())
                .ok_or_else(|| CodecError::malformed("source pcurve retention exceeds its lane"))?;
        add(1, pcurves_field_bytes)?;
    }
    Ok(bytes)
}

#[cfg(test)]
pub(in crate::families) fn attach(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl AnnotationStorage>,
    data: &[u8],
    records: &[ConsolidatedRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<AttachResult, CodecError> {
    attach_in_sources(ir, annotations, data, &[], records, refusal, admission)
}

pub(in crate::families) struct OwnerPcurvesSource<'a> {
    pub(in crate::families) data: &'a [u8],
    pub(in crate::families) sources: &'a [Vec<SourceExtent>],
    pub(in crate::families) records: &'a [ConsolidatedRecord],
    pub(in crate::families) journal: &'a AllocationJournal<'a>,
    pub(in crate::families) owners: &'a OwnerClosureIndex,
    pub(in crate::families) edge_tables: &'a FileEdgeTables,
}

#[cfg(test)]
pub(in crate::families) fn attach_in_sources(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl AnnotationStorage>,
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    records: &[ConsolidatedRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<AttachResult, CodecError> {
    let journal = AllocationJournal::with_sources(data, sources, records);
    let owners = OwnerClosureIndex::with_sources(data, sources, records, &journal);
    attach_in_sources_with_journal(
        ir,
        annotations,
        &OwnerPcurvesSource {
            data,
            sources,
            records,
            journal: &journal,
            owners: &owners,
            edge_tables: &FileEdgeTables::default(),
        },
        refusal,
        admission,
    )
}

pub(in crate::families) fn attach_in_sources_with_journal(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl AnnotationStorage>,
    source: &OwnerPcurvesSource<'_>,
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<AttachResult, CodecError> {
    let OwnerPcurvesSource {
        data,
        sources,
        records,
        journal,
        owners,
        edge_tables,
    } = *source;
    let mut result = AttachResult::default();
    if ir.geometry.coedges.is_empty()
        || !records
            .iter()
            .any(|r| r.family() == ConsolidatedFamily::A && r.class() == 0x20)
    {
        return Ok(result);
    }
    let ctx = admission.context();
    let nodes = edge_tables.nodes(data, records, journal);
    let mut coedges = ctx.alloc_filled(
        ir.geometry.coedges.len(),
        (0, &ir.geometry.coedges[0]),
        OPERATION,
    )?;
    for (slot, value) in coedges
        .iter_mut()
        .zip(ir.geometry.coedges.iter().enumerate())
    {
        *slot = value;
    }
    coedges.sort_unstable_by(|a, b| a.1.edge.cmp(&b.1.edge));
    let mut plans = ctx.alloc_filled(ir.geometry.coedges.len(), None, OPERATION)?;
    let mut used: usize = 0;
    {
        let mut planned_ids = std::collections::HashSet::new();
        let once_used = cadmpeg_core::decode::unique_keys(
            ir.geometry
                .coedges
                .iter()
                .flat_map(|coedge| &coedge.pcurves)
                .map(|usage| usage.pcurve.as_str()),
        );
        let model = ModelIndex::new_model_only(ir);
        for edge in &ir.geometry.edges {
            let Some(curve) = edge
                .curve()
                .and_then(|id| model.curves(id.as_str(), StandardIndex))
            else {
                continue;
            };
            let Some(tag) = source_tag(curve.source_object.as_ref(), "edge-support") else {
                continue;
            };
            let Some(Some((node_index, node))) = nodes.full.get(&tag) else {
                continue;
            };
            let Some(start) = edge
                .start()
                .and_then(|start| model.vertices(start.as_str(), StandardIndex))
            else {
                continue;
            };
            let Some(end) = edge
                .end()
                .and_then(|end| model.vertices(end.as_str(), StandardIndex))
            else {
                continue;
            };
            let (Some(a), Some(b), Some(start_tag), Some(end_tag)) = (
                endpoint_address(
                    journal,
                    *node_index,
                    node.start_vertex_ref,
                    node.reference_encodings[1],
                ),
                endpoint_address(
                    journal,
                    *node_index,
                    node.end_vertex_ref,
                    node.reference_encodings[2],
                ),
                model
                    .points(start.point.as_str(), StandardIndex)
                    .and_then(|p| source_tag(p.source_object.as_ref(), "vertex")),
                model
                    .points(end.point.as_str(), StandardIndex)
                    .and_then(|p| source_tag(p.source_object.as_ref(), "vertex")),
            ) else {
                continue;
            };

            if !((a == start_tag && b == end_tag) || (a == end_tag && b == start_tag)) {
                continue;
            }
            let first = coedges.partition_point(|(_, c)| c.edge < edge.id);
            let last = coedges.partition_point(|(_, c)| c.edge <= edge.id);

            let Ok(sides) = <&[(usize, &Coedge); 2]>::try_from(&coedges[first..last]) else {
                continue;
            };
            let side_surfaces = sides.map(|(_, coedge)| {
                let owner = model.loops(coedge.owner_loop.as_str(), StandardIndex)?;
                let face = model.faces(owner.face.as_str(), StandardIndex)?;
                model.surfaces(face.surface.as_str(), StandardIndex)
            });
            let [Some(first_surface), Some(second_surface)] = side_surfaces else {
                continue;
            };
            let (Some(first_tag), Some(second_tag)) = (
                source_tag(first_surface.source_object.as_ref(), "carrier"),
                source_tag(second_surface.source_object.as_ref(), "carrier"),
            ) else {
                continue;
            };

            let Some(occurrences) = owners.edge_occurrences(*node_index, [first_tag, second_tag])
            else {
                continue;
            };

            let (Some(first_point), Some(second_point)) = (
                vertex_point(&model, start, ir.tolerances.linear.get()),
                vertex_point(&model, end, ir.tolerances.linear.get()),
            ) else {
                continue;
            };
            for occurrence in occurrences {
                let side = usize::from(occurrence.face_tag == second_tag);
                let (coedge_index, coedge) = sides[side];
                let Some(representation) = journal.record(occurrence.representation_index) else {
                    continue;
                };

                if representation.family() != ConsolidatedFamily::A
                    || representation.class() != 0x20
                {
                    continue;
                }
                let Some(carrier) = journal.record(occurrence.carrier_index) else {
                    continue;
                };
                if carrier.family() != ConsolidatedFamily::B
                    || !matches!(carrier.class(), 0x27..=0x2b)
                {
                    continue;
                }
                if already_exact(coedge, annotations.annotations()) {
                    continue;
                }
                let surface = if side == 0 {
                    first_surface
                } else {
                    second_surface
                };
                let chart = if carrier.class() == 0x27 {
                    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(face_plane)) =
                        &surface.geometry
                    else {
                        result.unresolved_source_uses = result
                            .unresolved_source_uses
                            .checked_add(1)
                            .ok_or_else(|| {
                                CodecError::malformed("unresolved source use overflow")
                            })?;
                        continue;
                    };
                    let Some((source_plane, _)) =
                        carrier.payload_bytes(data, sources).and_then(|payload| {
                            crate::families::consolidated::plane_record::plane_record(&payload)
                        })
                    else {
                        result.unresolved_source_uses = result
                            .unresolved_source_uses
                            .checked_add(1)
                            .ok_or_else(|| {
                                CodecError::malformed("unresolved source use overflow")
                            })?;
                        continue;
                    };
                    let Some(chart) = super::plane_rigid_chart(&source_plane, face_plane) else {
                        result.unresolved_source_uses = result
                            .unresolved_source_uses
                            .checked_add(1)
                            .ok_or_else(|| {
                                CodecError::malformed("unresolved source use overflow")
                            })?;
                        continue;
                    };
                    chart
                } else {
                    let Some(payload) = carrier.payload_bytes(data, sources) else {
                        result.unresolved_source_uses = result
                            .unresolved_source_uses
                            .checked_add(1)
                            .ok_or_else(|| {
                                CodecError::malformed("unresolved source use overflow")
                            })?;
                        continue;
                    };
                    let carrier_pos = carrier.byte_offset();
                    let Some((expected_geometry, chart)) = (match carrier.class() {
                        0x28 => CylinderChart::read(&payload).map(|cylinder| {
                            (
                                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                                    cylinder.surface,
                                )),
                                cylinder.chart,
                            )
                        }),
                        0x29 => ConeChart::read(carrier_pos, &payload, |surface| surface)
                            .filter(|cone| cone.slant_shift == cadmpeg_ir::scalar::FiniteReal::ZERO)
                            .map(|cone| (b2_cone_geometry(&cone), cone.chart())),
                        0x2a => SphereChart::read(carrier_pos, &payload)
                            .map(|sphere| (b2_sphere_geometry(&sphere), sphere.chart())),
                        0x2b => TorusChart::read(carrier_pos, &payload)
                            .map(|torus| (b2_torus_geometry(&torus), torus.chart())),
                        _ => None,
                    }) else {
                        result.unresolved_source_uses = result
                            .unresolved_source_uses
                            .checked_add(1)
                            .ok_or_else(|| {
                                CodecError::malformed("unresolved source use overflow")
                            })?;
                        continue;
                    };

                    if surface.geometry != expected_geometry {
                        result.unresolved_source_uses = result
                            .unresolved_source_uses
                            .checked_add(1)
                            .ok_or_else(|| {
                                CodecError::malformed("unresolved source use overflow")
                            })?;
                        continue;
                    }
                    super::ConsolidatedCarrierChart::Scaled(chart)
                };
                let Some(jet) = family_pcurve_from_record_in_sources(
                    data,
                    sources,
                    representation,
                    ConsolidatedFamily::A,
                ) else {
                    result.unresolved_source_uses = result
                        .unresolved_source_uses
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("unresolved source use overflow"))?;
                    continue;
                };
                let Some(geometry) = super::consolidated_jet_pcurve(&jet, &chart, refusal) else {
                    result.unresolved_source_uses = result
                        .unresolved_source_uses
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("unresolved source use overflow"))?;
                    continue;
                };
                let range = jet.range.endpoints();
                let Some(fit) = source_map::fit_tolerance(
                    data,
                    sources,
                    journal,
                    *node_index,
                    node,
                    source_map::Selection {
                        representations: occurrences.map(|owner| owner.representation_index),
                        selected: occurrence.representation_index,
                        range,
                    },
                ) else {
                    result.unresolved_source_uses = result
                        .unresolved_source_uses
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("unresolved source use overflow"))?;
                    continue;
                };
                let endpoints = [first_point, second_point]
                    .map(|(point, tolerance)| (point, tolerance + fit.get()));
                if endpoints
                    .iter()
                    .any(|(_, tolerance)| !tolerance.is_finite())
                {
                    result.unresolved_source_uses = result
                        .unresolved_source_uses
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("unresolved source use overflow"))?;
                    continue;
                }

                let edge_curve = edge
                    .carrier
                    .param_range()
                    .map(|param_range| (&curve.geometry, param_range.get()));
                let Some(directed) = directed_range(
                    ctx,
                    &geometry,
                    &surface.geometry,
                    range,
                    endpoints,
                    edge_curve,
                    coedge.sense,
                )?
                else {
                    result.unresolved_source_uses = result
                        .unresolved_source_uses
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("unresolved source use overflow"))?;
                    continue;
                };

                let id = PcurveId::mint(format!(
                    "catia:consolidated:owner-pcurve#{}:{}:{}",
                    representation.source_index(),
                    representation.source_range().start,
                    occurrence.owner_index
                ))
                .map_err(CodecError::malformed)?;
                let pcurve = Pcurve {
                    id: id.clone(),
                    geometry,
                    metadata: PcurveMetadata::general(
                        None,
                        cadmpeg_ir::scalar::FiniteVector::new(range),
                        (fit.get() > 0.0).then_some(fit),
                    ),
                };
                if matches!(coedge.pcurves.as_slice(), [usage]
                    if usage.pcurve == id && usage.isoparametric.is_none()
                    && usage.parameter_range == Some(directed))
                    && model.pcurves(id.as_str(), StandardIndex) == Some(&pcurve)
                {
                    continue;
                }
                if model.contains(id.as_str(), StandardIndex)
                    || annotations
                        .annotations()
                        .provenance
                        .contains_key(id.as_str())
                    || annotations
                        .annotations()
                        .exactness()
                        .contains_key(id.as_str())
                    || planned_ids.contains(id.as_str())
                {
                    result.unresolved_identity_collisions = result
                        .unresolved_identity_collisions
                        .checked_add(1)
                        .ok_or_else(|| {
                            CodecError::malformed("unresolved identity collision overflow")
                        })?;
                    continue;
                }

                if !replaceable(coedge, annotations.annotations()) {
                    result.unresolved_existing_uses = result
                        .unresolved_existing_uses
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("unresolved existing use overflow"))?;
                    continue;
                }
                let replaced_pcurve = coedge.pcurves.first().map(|usage| usage.pcurve.clone());
                if replaced_pcurve
                    .as_ref()
                    .is_some_and(|replaced| !once_used.contains(replaced.as_str()))
                {
                    result.unresolved_existing_uses = result
                        .unresolved_existing_uses
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("unresolved existing use overflow"))?;
                    continue;
                }
                planned_ids.insert(id.as_str().to_owned());
                let use_slots = if coedge.pcurves.is_empty() {
                    ctx.alloc_filled(
                        1,
                        PcurveUse {
                            parameter_range: Some(directed),
                            ..PcurveUse::new(id)
                        },
                        OPERATION,
                    )?
                } else {
                    Vec::new()
                };
                plans[used] = Some(Plan {
                    coedge: coedge_index,
                    pcurve,
                    directed,
                    source_offset: u64_from_index(representation.byte_offset()),
                    use_slots,
                    replaced_pcurve,
                });
                used = used
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("planned pcurve count overflow"))?;
            }
        }
    }
    for plan in plans.iter().take(used).flatten() {
        ctx.retain_bytes(
            u64_from_index(retained_size(
                plan,
                annotations.annotations(),
                &ir.geometry.coedges[plan.coedge],
            )?),
            OPERATION,
        )?;
    }
    for _ in 0..used {
        admission.charge()?;
    }
    let replaced_pcurves: BTreeSet<_> = plans
        .iter()
        .take(used)
        .flatten()
        .filter_map(|plan| plan.replaced_pcurve.clone())
        .collect();
    if !replaced_pcurves.is_empty() {
        ir.geometry
            .pcurves
            .retain(|pcurve| !replaced_pcurves.contains(&pcurve.id));
        for replaced_pcurve in &replaced_pcurves {
            annotations.remove_entity(replaced_pcurve.as_str());
        }
    }
    for plan in plans.into_iter().take(used).flatten() {
        crate::assemble::annotate(
            annotations,
            &plan.pcurve.id,
            STREAM,
            plan.source_offset,
            TAG,
            Exactness::Derived,
        )?;
        annotations.derived(&plan.pcurve.id, "geometry")?;
        let coedge = &mut ir.geometry.coedges[plan.coedge];
        if coedge.pcurves.is_empty() {
            coedge.pcurves = plan.use_slots;
        } else {
            coedge.pcurves[0] = PcurveUse {
                parameter_range: Some(plan.directed),
                ..PcurveUse::new(plan.pcurve.id.clone())
            };
        }
        annotations.derived(&coedge.id, "pcurves")?;
        ir.geometry.pcurves.push(plan.pcurve);
    }
    result.pcurves = used;
    Ok(result)
}

mod source_map;

#[cfg(test)]
mod tests;
