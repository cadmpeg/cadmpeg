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
use crate::families::b2::records::{
    b2_cone_geometry, b2_cones_from_records, b2_cylinders_from_records, b2_sphere_geometry,
    b2_spheres_from_records, b2_torus_charts, b2_torus_geometry,
};
use crate::families::consolidated::allocation::AllocationJournal;
use crate::families::consolidated::edge_identity::{endpoint_address, source_tag};
use crate::families::consolidated::owner_closure::OwnerClosureIndex;
use crate::wire::records::{family_pcurves_from_records, ConsolidatedFamily, ConsolidatedRecord};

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

fn directed_range(
    ctx: &DecodeContext<'_>,
    geometry: &PcurveGeometry,
    surface: &SurfaceGeometry,
    range: [f64; 2],
    endpoints: [(Point3, f64); 2],
    sense: Sense,
) -> Result<Option<DirectedParameterRange>, CodecError> {
    let mut lifted = [None; 2];
    for (at, parameter) in range.into_iter().enumerate() {
        let Some(uv) =
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::pcurve_uv(ctx, geometry, parameter),
            )?)?
        else {
            return Ok(None);
        };
        lifted[at] = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::surface_point(ctx, surface, uv.get().u, uv.get().v),
        )?)?
        .map(cadmpeg_ir::scalar::FinitePoint3::get);
    }
    let [Some(first), Some(second)] = lifted else {
        return Ok(None);
    };
    let meets =
        |image, (stored, tolerance): (Point3, f64)| endpoint_matches(image, stored, tolerance);
    let [start, end] = endpoints;
    let Some(along_edge) = EndOrder::of(
        meets(first, start) && meets(second, end),
        meets(first, end) && meets(second, start),
    )
    .and_then(EndOrder::sense) else {
        return Ok(None);
    };
    let mut directed = range;
    if along_edge != sense {
        directed.reverse();
    }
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
    sources: &[Vec<crate::wire::records::SourceExtent>],
    records: &[ConsolidatedRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<AttachResult, CodecError> {
    let journal = AllocationJournal::with_sources(data, sources, records);
    let owners = OwnerClosureIndex::new(data, records, &journal);
    attach_in_sources_with_journal(
        ir,
        annotations,
        &OwnerPcurvesSource {
            data,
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
                let one = std::slice::from_ref(carrier);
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
                        carrier.payload_bytes(data, &[]).and_then(|payload| {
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
                    let Some((expected_geometry, chart)) = (match carrier.class() {
                        0x28 => b2_cylinders_from_records(data, one).next().map(|cylinder| {
                            (
                                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                                    cylinder.carrier.surface,
                                )),
                                cylinder.carrier.chart,
                            )
                        }),
                        0x29 => b2_cones_from_records(data, one)
                            .next()
                            .map(|cone| (b2_cone_geometry(&cone), cone.chart())),
                        0x2a => b2_spheres_from_records(data, one)
                            .next()
                            .map(|sphere| (b2_sphere_geometry(&sphere), sphere.chart())),
                        0x2b => b2_torus_charts(data, one)
                            .next()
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
                let Some(jet) = family_pcurves_from_records(
                    data,
                    std::slice::from_ref(representation),
                    ConsolidatedFamily::A,
                )
                .into_iter()
                .next() else {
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

                let Some(directed) = directed_range(
                    ctx,
                    &geometry,
                    &surface.geometry,
                    range,
                    endpoints,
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
