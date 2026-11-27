// SPDX-License-Identifier: Apache-2.0
//! Direct standard-face carrier decoding through the consolidated allocation journal.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationStorage;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::legacy_cache::{FitTolerance, LegacyCache};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    ExtrusionSurfaceConstruction, OffsetSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, RecordBounds, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::{FiniteVector, OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::AnnotationBuilder;

use crate::checked::ExactUnitVector3;
use crate::families::a5a8::records::FreeformSurface;
use crate::families::b2::records::{
    b2_cone_geometry, b2_cones_from_records, b2_cylinders_from_records,
    b2_nurbs_curves_from_records, b2_offset_supports_from_records,
    b2_parameter_points_from_records, b2_plane_carriers_from_records, b2_plane_geometry,
    b2_sphere_geometry, b2_spheres_from_records, b2_tori_from_records, b2_torus_geometry,
};
use crate::families::consolidated::allocation::AllocationJournal;
use crate::families::standard::records::{
    standard_face_bounds, AnalyticSurfaceKind, StandardSurfaceRecord,
};
use crate::layout::b2_unbounded_bitmask_plane_header as unbounded_plane_hdr;
use crate::wire::bytes::{allocation_reference, AllocationReference, AllocationReferenceEncoding};
use crate::wire::records::{ConsolidatedFamily, ConsolidatedRecord, SourceExtent};

use super::rolling_ball_patch::{fit_edge_with_error_seeded, pcurve_seed_knots};
use super::weighted_plane::lift_plane_pcurve;
use super::{consolidated_jet_pcurve, ConsolidatedCarrierChart};

const PLANE_BOUNDS_TOLERANCE_MM: f64 = 0.05;
const ZERO_EXTENT_TOLERANCE_MM: f64 = 1.0e-5;
const NONZERO_EXTENT_MIN_MM: f64 = 1.0e-3;
const DIRECTRIX_FIT_TOLERANCE_MM: f64 = 0.0005;
const TERMINAL_SPAN_DOMAIN_TOLERANCE: f64 = 1.0e-6;
// resource-cap: MAX_ALIAS_DEPTH = 4
const MAX_ALIAS_DEPTH: usize = 3;
// resource-cap: MAX_BSPLINE_PCURVE_KNOTS = 2
const MAX_BSPLINE_PCURVE_KNOTS: usize = 4096;

/// Recover missing plane normals for standard `00 33 32` plane faces whose
/// trim packets omit explicit `0x08` normal frames.
///
/// Prefers the consolidated `b2 03 27` carrier directly addressed by the face's
/// `b2 03 5f` allocation-journal node (verified against the face's bounds
/// center), and falls back to strictly axis-aligned zero-thickness bounds when
/// no consolidated carrier exists. Targets resolved via the zero-thickness AABB
/// heuristic are recorded in `inferred_normals` so callers mark them derived and
/// report a loss.
#[inline(never)]
pub(in crate::families) fn recover_missing_plane_normals(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    records: &[ConsolidatedRecord],
    brep: &[u8],
    surface_records: &[StandardSurfaceRecord],
    normals: &mut HashMap<u32, FiniteVector<3>>,
    inferred_normals: &mut HashSet<u32>,
) {
    let journal = AllocationJournal::with_sources(data, sources, records);
    let face_carriers = unique_5f_carriers(data, sources, records, &journal);
    let b2_planes: HashMap<_, _> = b2_plane_carriers_from_records(data, records)
        .into_iter()
        .map(|carrier| (carrier.pos, carrier))
        .collect();
    let b2_offsets: HashMap<_, _> = b2_offset_supports_from_records(data, records)
        .into_iter()
        .map(|offset| (offset.pos, offset))
        .collect();

    let mut all_bounds_min = [f64::INFINITY; 3];
    let mut all_bounds_max = [f64::NEG_INFINITY; 3];
    let mut parsed_bounds = Vec::with_capacity(surface_records.len());
    for record in surface_records {
        let bounds = standard_face_bounds(brep, record);
        if let Some(b) = bounds {
            for axis in 0..3 {
                let c = b.aabb_center[axis].get();
                let h = b.aabb_half_extents[axis].get();
                all_bounds_min[axis] = all_bounds_min[axis].min(c - h);
                all_bounds_max[axis] = all_bounds_max[axis].max(c + h);
            }
        }
        parsed_bounds.push(bounds);
    }
    let part_center = [
        0.5 * (all_bounds_min[0] + all_bounds_max[0]),
        0.5 * (all_bounds_min[1] + all_bounds_max[1]),
        0.5 * (all_bounds_min[2] + all_bounds_max[2]),
    ];

    for (index, record) in surface_records.iter().enumerate() {
        let StandardSurfaceRecord::Analytic(prefix) = record else {
            continue;
        };
        if prefix.kind != AnalyticSurfaceKind::Plane || normals.contains_key(&prefix.target) {
            continue;
        }
        let Some(bounds) = parsed_bounds[index] else {
            continue;
        };
        let center = Point3::new(
            bounds.sphere_center[0].get(),
            bounds.sphere_center[1].get(),
            bounds.sphere_center[2].get(),
        );
        if let Some(Some((_, carrier))) = face_carriers.get(&u64::from(prefix.target)) {
            if let Some(plane) =
                resolve_b2_plane(data, sources, &journal, carrier, &b2_planes, &b2_offsets, 0)
            {
                let axis = *plane.frame().axis().as_raw();
                let offset = center.vector_from(plane.origin().get()).dot(axis).abs();
                if offset <= PLANE_BOUNDS_TOLERANCE_MM {
                    if let Some(vector) = FiniteVector::new([axis.x, axis.y, axis.z]) {
                        normals.insert(prefix.target, vector);
                        continue;
                    }
                }
            }
        }
        let extents = bounds
            .aabb_half_extents
            .map(cadmpeg_ir::scalar::NonNegativeLength::get);
        let zero_axes: Vec<usize> = (0..3)
            .filter(|&axis| extents[axis] <= ZERO_EXTENT_TOLERANCE_MM)
            .collect();
        if zero_axes.len() == 1 {
            let axis = zero_axes[0];
            let other_valid = (0..3)
                .filter(|&other| other != axis)
                .all(|other| extents[other] >= NONZERO_EXTENT_MIN_MM);
            if other_valid && part_center[axis].is_finite() {
                let sign = if bounds.aabb_center[axis].get() < part_center[axis] {
                    -1.0
                } else {
                    1.0
                };
                let mut normal = [0.0; 3];
                normal[axis] = sign;
                if let Some(vector) = FiniteVector::new(normal) {
                    normals.insert(prefix.target, vector);
                    inferred_normals.insert(prefix.target);
                }
            }
        }
    }
}

enum ResolvedJournalSurface {
    Solved(SolvedSurfaceGeometry),
    Offset {
        source_pos: usize,
        base_pos: usize,
        base_tag: Option<u64>,
        base_geom: SolvedSurfaceGeometry,
        distance: f64,
        solved: SolvedSurfaceGeometry,
        fit_tolerance: Option<f64>,
    },
    Extrusion {
        source_pos: usize,
        directrix_pos: usize,
        directrix_tag: Option<u64>,
        directrix: NurbsCurve,
        directrix_range: Option<[f64; 2]>,
        direction: UnitVector3,
        u_bounds: [f64; 2],
        solved: NurbsSurface,
        fit_tolerance: Option<f64>,
    },
}

#[derive(Clone, Copy)]
pub(in crate::families) struct JournalCarrierSource<'a> {
    pub data: &'a [u8],
    pub sources: &'a [Vec<SourceExtent>],
    pub records: &'a [ConsolidatedRecord],
    pub a5_carriers: &'a [FreeformSurface],
}

/// Bind unresolved standard freeform faces directly from their `b2 03 5f`
/// allocation-journal carriers (`a5 03 34` NURBS, `b2 03 2c` extrusions,
/// `b2 03 30`/`31` offsets, and consolidated analytics).
#[inline(never)]
pub(in crate::families) fn bind_journal_standard_surfaces(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl AnnotationStorage>,
    source: JournalCarrierSource<'_>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<usize, CodecError> {
    let JournalCarrierSource {
        data,
        sources,
        records,
        a5_carriers,
    } = source;
    let journal = AllocationJournal::with_sources(data, sources, records);
    let face_carriers = unique_5f_carriers(data, sources, records, &journal);
    if face_carriers.is_empty() {
        return Ok(0);
    }

    let a5_by_pos: HashMap<usize, &NurbsSurface> = a5_carriers
        .iter()
        .map(|surface| (surface.pos, &surface.geometry))
        .collect();
    let b2_planes: HashMap<_, _> = b2_plane_carriers_from_records(data, records)
        .into_iter()
        .map(|carrier| (carrier.pos, carrier))
        .collect();
    let b2_cylinders: HashMap<_, _> = b2_cylinders_from_records(data, records)
        .map(|cylinder| (cylinder.pos, cylinder))
        .collect();
    let b2_cones: HashMap<_, _> = b2_cones_from_records(data, records)
        .map(|cone| (cone.pos, cone))
        .collect();
    let b2_spheres: HashMap<_, _> = b2_spheres_from_records(data, records)
        .map(|sphere| (sphere.pos, sphere))
        .collect();
    let b2_tori: HashMap<_, _> = b2_tori_from_records(data, records)
        .map(|torus| (torus.pos, torus))
        .collect();
    let b2_nurbs_curves: HashMap<_, _> = b2_nurbs_curves_from_records(data, records, refusal)
        .into_iter()
        .map(|curve| (curve.pos, curve.geometry))
        .collect();
    let b2_offsets: HashMap<_, _> = b2_offset_supports_from_records(data, records)
        .into_iter()
        .map(|offset| (offset.pos, offset))
        .collect();
    let mut compact_jets = HashMap::new();
    for family in [ConsolidatedFamily::A, ConsolidatedFamily::B] {
        for jet in crate::wire::records::family_pcurves_from_records(data, records, family) {
            compact_jets.insert(jet.pos, jet);
        }
    }

    let resolver = CarrierResolver {
        ctx,
        data,
        sources,
        journal: &journal,
        a5_by_pos: &a5_by_pos,
        b2_planes: &b2_planes,
        b2_cylinders: &b2_cylinders,
        b2_cones: &b2_cones,
        b2_spheres: &b2_spheres,
        b2_tori: &b2_tori,
        b2_nurbs_curves: &b2_nurbs_curves,
        b2_offsets: &b2_offsets,
        compact_jets: &compact_jets,
    };

    let mut support_surfaces = HashMap::<usize, SurfaceId>::new();
    let mut new_surfaces = Vec::<Surface>::new();
    let mut bound = 0usize;

    for surface in &mut ir.geometry.surfaces {
        // Only bind freeform standard faces (`record: None`). Analytic unknown
        // faces carry `record: Some(...)` and are accounted separately.
        if !matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None })
        ) {
            continue;
        }
        let Some(tag) = source_carrier_tag(surface.source_object.as_ref()) else {
            continue;
        };
        let Some(Some((face_index, carrier))) = face_carriers.get(&tag) else {
            continue;
        };
        let Some(resolved) = resolver.resolve_journal_surface(*face_index, carrier, refusal, 0)?
        else {
            continue;
        };
        match resolved {
            ResolvedJournalSurface::Solved(geometry) => {
                surface.geometry = SurfaceGeometry::Solved(geometry);
                annotations.derived(&surface.id, "geometry")?;
            }
            ResolvedJournalSurface::Offset {
                source_pos,
                base_pos,
                base_tag,
                base_geom,
                distance,
                solved,
                fit_tolerance,
            } => {
                let Some(distance_real) = FiniteReal::new(distance) else {
                    continue;
                };
                let support_id = if let Some(existing) = support_surfaces.get(&base_pos) {
                    existing.clone()
                } else {
                    let id = crate::resource::compose_index_id(
                        &cadmpeg_ir::identity_namespace!(
                            "catia",
                            "standard",
                            "journal-offset-support"
                        ),
                        base_pos,
                        SurfaceId::mint,
                    )?;
                    crate::assemble::annotate(
                        annotations,
                        &id,
                        "consolidated_b2_03",
                        u64_from_index(base_pos),
                        "journal_offset_support",
                        cadmpeg_ir::Exactness::ByteExact,
                    )?;
                    ctx.charge_entities(1, "admit CATIA journal offset support")?;
                    new_surfaces.push(Surface {
                        id: id.clone(),
                        geometry: SurfaceGeometry::Solved(base_geom),
                        source_object: base_tag.and_then(|t| {
                            crate::assemble::cgm_source_key("carrier", format_args!("{t:06x}")).ok()
                        }),
                    });
                    support_surfaces.insert(base_pos, id.clone());
                    id
                };
                let construction = crate::resource::compose_index_id(
                    &cadmpeg_ir::identity_namespace!(
                        "catia",
                        "standard",
                        "journal-procedural-surf"
                    ),
                    ir.geometry.procedural_surfaces.len(),
                    ProceduralSurfaceId::mint,
                )?;
                let cache = fit_tolerance
                    .and_then(|tol| FitTolerance::try_new(tol).ok())
                    .map(LegacyCache::new);
                let mut definition = ProceduralSurfaceDefinition::Offset(
                    OffsetSurfaceConstruction::neutral(support_id, distance_real),
                );
                definition
                    .set_legacy_cache(cache)
                    .map_err(|err| CodecError::malformed(err.to_string()))?;
                crate::assemble::annotate(
                    annotations,
                    &construction,
                    "consolidated_b2_03_30",
                    u64_from_index(source_pos),
                    "journal_offset_surface",
                    cadmpeg_ir::Exactness::Derived,
                )?;
                ctx.charge_entities(1, "admit CATIA journal procedural offset")?;
                ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
                    construction.clone(),
                    definition,
                    None,
                ));
                surface.geometry = SurfaceGeometry::Procedural {
                    construction,
                    cache: Some(solved),
                };
                annotations.derived(&surface.id, "geometry")?;
            }
            ResolvedJournalSurface::Extrusion {
                source_pos,
                directrix_pos,
                directrix_tag,
                directrix,
                directrix_range,
                direction,
                u_bounds,
                solved,
                fit_tolerance,
            } => {
                let directrix_id = crate::resource::compose_index_id(
                    &cadmpeg_ir::identity_namespace!(
                        "catia",
                        "standard",
                        "journal-extrusion-directrix"
                    ),
                    ir.geometry.curves.len(),
                    CurveId::mint,
                )?;
                crate::assemble::annotate(
                    annotations,
                    &directrix_id,
                    "consolidated_b2_03",
                    u64_from_index(directrix_pos),
                    "journal_extrusion_directrix",
                    if fit_tolerance.is_some() {
                        cadmpeg_ir::Exactness::Derived
                    } else {
                        cadmpeg_ir::Exactness::ByteExact
                    },
                )?;
                let curve_knots = [
                    *directrix.knots().first().unwrap_or(&0.0),
                    *directrix.knots().last().unwrap_or(&1.0),
                ];
                ctx.charge_entities(1, "admit CATIA journal extrusion directrix")?;
                ir.geometry.curves.push(Curve {
                    parameter_range: None,
                    id: directrix_id.clone(),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(directrix)),
                    source_object: directrix_tag.and_then(|t| {
                        crate::assemble::cgm_source_key("carrier", format_args!("{t:06x}")).ok()
                    }),
                });
                let construction = crate::resource::compose_index_id(
                    &cadmpeg_ir::identity_namespace!(
                        "catia",
                        "standard",
                        "journal-procedural-surf"
                    ),
                    ir.geometry.procedural_surfaces.len(),
                    ProceduralSurfaceId::mint,
                )?;
                let cache = fit_tolerance
                    .and_then(|tol| FitTolerance::try_new(tol).ok())
                    .map(LegacyCache::new);
                let definition =
                    ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
                        directrix_id,
                        directrix_range.and_then(FiniteVector::new),
                        direction.into(),
                        None,
                        cache,
                    ));
                let record_bounds = IncreasingParameterInterval::new(curve_knots)
                    .zip(IncreasingParameterInterval::new(u_bounds))
                    .map(|(u, v)| {
                        let [u0, u1] = u.finite_endpoints();
                        let [v0, v1] = v.finite_endpoints();
                        RecordBounds::from_finite([u0, u1, v0, v1])
                    });
                crate::assemble::annotate(
                    annotations,
                    &construction,
                    "consolidated_b2_03_2c",
                    u64_from_index(source_pos),
                    "journal_extrusion_surface",
                    if fit_tolerance.is_some() {
                        cadmpeg_ir::Exactness::Derived
                    } else {
                        cadmpeg_ir::Exactness::ByteExact
                    },
                )?;
                ctx.charge_entities(1, "admit CATIA journal procedural extrusion")?;
                ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
                    construction.clone(),
                    definition,
                    record_bounds,
                ));
                surface.geometry = SurfaceGeometry::Procedural {
                    construction,
                    cache: Some(SolvedSurfaceGeometry::Nurbs(solved)),
                };
                annotations.derived(&surface.id, "geometry")?;
            }
        }
        bound += 1;
    }
    ir.geometry.surfaces.extend(new_surfaces);
    Ok(bound)
}

struct CarrierResolver<'a> {
    ctx: &'a DecodeContext<'a>,
    data: &'a [u8],
    sources: &'a [Vec<SourceExtent>],
    journal: &'a AllocationJournal<'a>,
    a5_by_pos: &'a HashMap<usize, &'a NurbsSurface>,
    b2_planes: &'a HashMap<usize, crate::families::b2::records::B2PlaneCarrier>,
    b2_cylinders: &'a HashMap<usize, crate::families::b2::records::B2Cylinder>,
    b2_cones: &'a HashMap<usize, crate::families::b2::records::B2Cone>,
    b2_spheres: &'a HashMap<usize, crate::families::b2::records::B2Sphere>,
    b2_tori: &'a HashMap<usize, crate::families::b2::records::B2Torus>,
    b2_nurbs_curves: &'a HashMap<usize, NurbsCurve>,
    b2_offsets: &'a HashMap<usize, crate::families::b2::records::B2OffsetSupport>,
    compact_jets: &'a HashMap<usize, crate::wire::records::ConsolidatedPcurve>,
}

impl<'a> CarrierResolver<'a> {
    fn resolve_journal_surface(
        &self,
        origin_index: usize,
        carrier: &'a ConsolidatedRecord,
        refusal: &mut crate::nurbs::LaneRefusals,
        depth: usize,
    ) -> Result<Option<ResolvedJournalSurface>, CodecError> {
        if depth > MAX_ALIAS_DEPTH {
            return Ok(None);
        }
        let Some(carrier_index) = self
            .journal
            .index(carrier.source_index(), carrier.source_range().start)
        else {
            return Ok(None);
        };
        match (carrier.family(), carrier.class()) {
            (ConsolidatedFamily::B, 0x2c) => {
                self.decode_extrusion(carrier_index, carrier, refusal, depth + 1)
            }
            (ConsolidatedFamily::B, 0x2e) => {
                let Some(payload) = carrier.payload().and_then(|range| self.data.get(range)) else {
                    return Ok(None);
                };
                let mut at = usize::from(payload.first() == Some(&0x81));
                let Some(inner_ref) = allocation_reference(payload, &mut at) else {
                    return Ok(None);
                };
                let Some(inner) = resolve_ref(self.journal, carrier_index, inner_ref) else {
                    return Ok(None);
                };
                self.resolve_journal_surface(carrier_index, inner, refusal, depth + 1)
            }
            (ConsolidatedFamily::B, 0x30 | 0x31) => {
                self.decode_offset(carrier_index, carrier, refusal, depth + 1)
            }
            _ => Ok(self
                .resolve_surface_and_chart(origin_index, carrier, refusal, depth)?
                .map(|(geometry, _)| ResolvedJournalSurface::Solved(geometry))),
        }
    }

    fn resolve_surface_and_chart(
        &self,
        _origin_index: usize,
        carrier: &'a ConsolidatedRecord,
        refusal: &mut crate::nurbs::LaneRefusals,
        depth: usize,
    ) -> Result<Option<(SolvedSurfaceGeometry, ConsolidatedCarrierChart<'a>)>, CodecError> {
        if depth > MAX_ALIAS_DEPTH {
            return Ok(None);
        }
        let Some(carrier_index) = self
            .journal
            .index(carrier.source_index(), carrier.source_range().start)
        else {
            return Ok(None);
        };
        match (carrier.family(), carrier.class()) {
            (ConsolidatedFamily::A, 0x34) => {
                if let Some(surface) = self.a5_by_pos.get(&carrier.byte_offset()) {
                    return Ok(Some((
                        SolvedSurfaceGeometry::Nurbs((*surface).clone()),
                        ConsolidatedCarrierChart::Identity,
                    )));
                }
                if let Some(surface) =
                    crate::families::a5a8::records::a5_owned_surface_from_record_in_sources(
                        self.data,
                        self.sources,
                        carrier,
                        refusal,
                    )
                    .ok()
                    .flatten()
                {
                    return Ok(Some((
                        SolvedSurfaceGeometry::Nurbs(surface.geometry),
                        ConsolidatedCarrierChart::Identity,
                    )));
                }
                Ok(
                    decode_u32_nurbs_surface(self.ctx, self.data, self.sources, carrier, refusal)?
                        .map(|surface| {
                            (
                                SolvedSurfaceGeometry::Nurbs(surface),
                                ConsolidatedCarrierChart::Identity,
                            )
                        }),
                )
            }
            (ConsolidatedFamily::B, 0x27) => {
                Ok(
                    decode_b2_plane_in_sources(self.data, self.sources, carrier, self.b2_planes)
                        .map(|plane| {
                            (
                                SolvedSurfaceGeometry::Plane(plane),
                                ConsolidatedCarrierChart::Identity,
                            )
                        }),
                )
            }
            (ConsolidatedFamily::B, 0x28) => Ok(self
                .b2_cylinders
                .get(&carrier.byte_offset())
                .and_then(|cylinder| match cylinder.surface_geometry() {
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cyl)) => Some((
                        SolvedSurfaceGeometry::Cylinder(cyl),
                        ConsolidatedCarrierChart::Cylinder {
                            radius: cyl.radius().get(),
                        },
                    )),
                    _ => None,
                })),
            (ConsolidatedFamily::B, 0x29) => Ok(self
                .b2_cones
                .get(&carrier.byte_offset())
                .and_then(|cone| match b2_cone_geometry(cone) {
                    SurfaceGeometry::Solved(solved) => {
                        Some((solved, ConsolidatedCarrierChart::Cone { cone }))
                    }
                    SurfaceGeometry::Procedural { .. } => None,
                })),
            (ConsolidatedFamily::B, 0x2a) => Ok(self
                .b2_spheres
                .get(&carrier.byte_offset())
                .and_then(|sphere| match b2_sphere_geometry(sphere) {
                    SurfaceGeometry::Solved(solved) => Some((
                        solved,
                        ConsolidatedCarrierChart::Sphere {
                            radius: sphere.radius.get(),
                        },
                    )),
                    SurfaceGeometry::Procedural { .. } => None,
                })),
            (ConsolidatedFamily::B, 0x2b) => Ok(self.b2_tori.get(&carrier.byte_offset()).and_then(
                |torus| match b2_torus_geometry(torus) {
                    SurfaceGeometry::Solved(solved) => {
                        Some((solved, ConsolidatedCarrierChart::Torus { torus }))
                    }
                    SurfaceGeometry::Procedural { .. } => None,
                },
            )),
            (ConsolidatedFamily::B, 0x2c) => {
                let Some(ResolvedJournalSurface::Extrusion { solved, .. }) =
                    self.decode_extrusion(carrier_index, carrier, refusal, depth + 1)?
                else {
                    return Ok(None);
                };
                Ok(Some((
                    SolvedSurfaceGeometry::Nurbs(solved),
                    ConsolidatedCarrierChart::Identity,
                )))
            }
            (ConsolidatedFamily::B, 0x2e) => {
                let Some(payload) = carrier.payload_bytes(self.data, self.sources) else {
                    return Ok(None);
                };
                let mut at = usize::from(payload.first() == Some(&0x81));
                let Some(inner_ref) = allocation_reference(&payload, &mut at) else {
                    return Ok(None);
                };
                let Some(inner) = resolve_ref(self.journal, carrier_index, inner_ref) else {
                    return Ok(None);
                };
                self.resolve_surface_and_chart(carrier_index, inner, refusal, depth + 1)
            }
            (ConsolidatedFamily::B, 0x30 | 0x31) => {
                let Some(resolved) =
                    self.decode_offset(carrier_index, carrier, refusal, depth + 1)?
                else {
                    return Ok(None);
                };
                let geom = match resolved {
                    ResolvedJournalSurface::Solved(geometry)
                    | ResolvedJournalSurface::Offset {
                        solved: geometry, ..
                    } => geometry,
                    ResolvedJournalSurface::Extrusion { solved, .. } => {
                        SolvedSurfaceGeometry::Nurbs(solved)
                    }
                };
                Ok(Some((geom, ConsolidatedCarrierChart::Identity)))
            }
            _ => Ok(None),
        }
    }

    fn resolve_surface(
        &self,
        origin_index: usize,
        carrier: &'a ConsolidatedRecord,
        refusal: &mut crate::nurbs::LaneRefusals,
        depth: usize,
    ) -> Result<Option<SolvedSurfaceGeometry>, CodecError> {
        Ok(self
            .resolve_surface_and_chart(origin_index, carrier, refusal, depth)?
            .map(|(geom, _)| geom))
    }

    fn decode_offset(
        &self,
        carrier_index: usize,
        carrier: &'a ConsolidatedRecord,
        refusal: &mut crate::nurbs::LaneRefusals,
        depth: usize,
    ) -> Result<Option<ResolvedJournalSurface>, CodecError> {
        let Some(payload) = carrier.payload_bytes(self.data, self.sources) else {
            return Ok(None);
        };
        let mut at = 0;
        let base_ref = if carrier.class() == 0x30 {
            let Some(result_ref) = allocation_reference(&payload, &mut at) else {
                return Ok(None);
            };
            let Some(support_ref) = allocation_reference(&payload, &mut at) else {
                return Ok(None);
            };
            let support_record = resolve_ref(self.journal, carrier_index, support_ref);
            if let Some(result_record) = resolve_ref(self.journal, carrier_index, result_ref) {
                let distinct_from_support = support_record.is_none_or(|s| {
                    (result_record.source_index(), result_record.byte_offset())
                        != (s.source_index(), s.byte_offset())
                });
                if distinct_from_support
                    && matches!(
                        (result_record.family(), result_record.class()),
                        (
                            ConsolidatedFamily::B,
                            0x27 | 0x28 | 0x29 | 0x2a | 0x2b | 0x2c | 0x31
                        ) | (ConsolidatedFamily::A, 0x34)
                    )
                {
                    return self.resolve_journal_surface(
                        carrier_index,
                        result_record,
                        refusal,
                        depth,
                    );
                }
            }
            support_ref
        } else {
            let Some(base) = allocation_reference(&payload, &mut at) else {
                return Ok(None);
            };
            base
        };
        let Some(base_record) = resolve_ref(self.journal, carrier_index, base_ref) else {
            return Ok(None);
        };
        let (distance, u_range, v_range) =
            if let Some(parsed) = self.b2_offsets.get(&carrier.byte_offset()) {
                (
                    parsed.distance.get(),
                    parsed.u_range.endpoints(),
                    parsed.v_range.endpoints(),
                )
            } else {
                let Some(slice) = payload.get(at..) else {
                    return Ok(None);
                };
                let mut view = View::over_retained(slice);
                let Some(distance) = view.f64_le() else {
                    return Ok(None);
                };
                if carrier.class() == 0x30 {
                    if view.u8() != Some(0x01) {
                        return Ok(None);
                    }
                    let (Some(u0), Some(u1), Some(v0), Some(v1)) =
                        (view.f64_le(), view.f64_le(), view.f64_le(), view.f64_le())
                    else {
                        return Ok(None);
                    };
                    if !distance.is_finite() || !view.is_empty() {
                        return Ok(None);
                    }
                    let (Some(u_bounds), Some(v_bounds)) = (
                        IncreasingParameterInterval::new([u0, u1]),
                        IncreasingParameterInterval::new([v0, v1]),
                    ) else {
                        return Ok(None);
                    };
                    (distance, u_bounds.endpoints(), v_bounds.endpoints())
                } else {
                    let (Some(u0), Some(v0), Some(u1), Some(v1)) =
                        (view.f64_le(), view.f64_le(), view.f64_le(), view.f64_le())
                    else {
                        return Ok(None);
                    };
                    if !distance.is_finite() || !view.is_empty() {
                        return Ok(None);
                    }
                    let (Some(u_bounds), Some(v_bounds)) = (
                        IncreasingParameterInterval::new([u0, u1]),
                        IncreasingParameterInterval::new([v0, v1]),
                    ) else {
                        return Ok(None);
                    };
                    (distance, u_bounds.endpoints(), v_bounds.endpoints())
                }
            };
        let Some(base_geom) = self.resolve_surface(carrier_index, base_record, refusal, depth)?
        else {
            return Ok(None);
        };
        let base_index = self
            .journal
            .index(base_record.source_index(), base_record.source_range().start);
        let base_tag = base_index.and_then(|idx| self.journal.absolute_address(idx));
        let (solved, fit_tolerance) = match &base_geom {
            SolvedSurfaceGeometry::Nurbs(base_nurbs) => {
                let Some(fitted) = super::owned_patch::surface_fit::offset(
                    base_nurbs,
                    distance,
                    [u_range, v_range],
                ) else {
                    return Ok(None);
                };
                (
                    SolvedSurfaceGeometry::Nurbs(fitted),
                    Some(super::owned_patch::surface_fit::FIT_ERROR_MM),
                )
            }
            other => {
                let Some(shifted) = offset_analytic_surface(other, distance) else {
                    return Ok(None);
                };
                (shifted, None)
            }
        };
        Ok(Some(ResolvedJournalSurface::Offset {
            source_pos: carrier.byte_offset(),
            base_pos: base_record.byte_offset(),
            base_tag,
            base_geom,
            distance,
            solved,
            fit_tolerance,
        }))
    }

    fn decode_extrusion(
        &self,
        carrier_index: usize,
        carrier: &'a ConsolidatedRecord,
        refusal: &mut crate::nurbs::LaneRefusals,
        depth: usize,
    ) -> Result<Option<ResolvedJournalSurface>, CodecError> {
        let Some(payload) = carrier.payload_bytes(self.data, self.sources) else {
            return Ok(None);
        };
        let mut at = 0;
        let Some(directrix_ref) = allocation_reference(&payload, &mut at) else {
            return Ok(None);
        };
        let Some(slice) = payload.get(at..) else {
            return Ok(None);
        };
        let mut view = View::over_retained(slice);
        let (Some(dx), Some(dy), Some(dz)) = (view.f64_le(), view.f64_le(), view.f64_le()) else {
            return Ok(None);
        };
        let Some(direction) = ExactUnitVector3::new([dx, dy, dz]) else {
            return Ok(None);
        };
        let direction = UnitVector3::from(direction);
        let (Some(u0), Some(u1)) = (view.f64_le(), view.f64_le()) else {
            return Ok(None);
        };
        let Some(u_bounds) =
            IncreasingParameterInterval::new([u0, u1]).map(IncreasingParameterInterval::endpoints)
        else {
            return Ok(None);
        };
        let (Some(scale), Some(offset), Some(v_lim0), Some(v_lim1)) =
            (view.f64_le(), view.f64_le(), view.f64_le(), view.f64_le())
        else {
            return Ok(None);
        };
        if scale.to_bits() != 1.0_f64.to_bits()
            || offset.to_bits() != 0.0_f64.to_bits()
            || !v_lim0.is_finite()
            || !v_lim1.is_finite()
        {
            return Ok(None);
        }
        let Some(tail) = view.take(view.remaining()) else {
            return Ok(None);
        };
        let tail_valid = match tail.len() {
            2 => tail.iter().all(|byte| *byte % 4 == 1),
            8 => true,
            _ => false,
        };
        if !tail_valid {
            return Ok(None);
        }
        let Some(directrix_record) = resolve_ref(self.journal, carrier_index, directrix_ref) else {
            return Ok(None);
        };
        let Some(directrix_index) = self.journal.index(
            directrix_record.source_index(),
            directrix_record.source_range().start,
        ) else {
            return Ok(None);
        };
        let (curve_record, curve_index, v_range) = if directrix_record.family()
            == ConsolidatedFamily::B
            && directrix_record.class() == 0x24
        {
            let Some(dpl) = directrix_record.payload_bytes(self.data, self.sources) else {
                return Ok(None);
            };
            if dpl.first() != Some(&0x81) {
                return Ok(None);
            }
            let mut dat = 1;
            let Some(cref) = allocation_reference(&dpl, &mut dat) else {
                return Ok(None);
            };
            let Some(dslice) = dpl.get(dat..) else {
                return Ok(None);
            };
            let mut dview = View::over_retained(dslice);
            let range = match dview.u8() {
                Some(0x0f) => {
                    let (Some(lo), Some(hi)) = (dview.f64_le(), dview.f64_le()) else {
                        return Ok(None);
                    };
                    if !dview.is_empty() {
                        return Ok(None);
                    }
                    let Some(interval) = IncreasingParameterInterval::new([lo, hi]) else {
                        return Ok(None);
                    };
                    Some(interval.endpoints())
                }
                Some(_) => None,
                None => return Ok(None),
            };
            let Some(target) = resolve_ref(self.journal, directrix_index, cref) else {
                return Ok(None);
            };
            let Some(target_index) = self
                .journal
                .index(target.source_index(), target.source_range().start)
            else {
                return Ok(None);
            };
            (target, target_index, range)
        } else {
            (directrix_record, directrix_index, None)
        };

        let Some((curve_3d, fit_tolerance)) =
            self.decode_3d_curve(curve_index, curve_record, v_range, refusal, depth)?
        else {
            return Ok(None);
        };
        let Some(solved) = extrude_nurbs_curve(&curve_3d, direction, u_bounds) else {
            return Ok(None);
        };
        let directrix_tag = self.journal.absolute_address(curve_index);
        Ok(Some(ResolvedJournalSurface::Extrusion {
            source_pos: carrier.byte_offset(),
            directrix_pos: curve_record.byte_offset(),
            directrix_tag,
            directrix: curve_3d,
            directrix_range: v_range,
            direction,
            u_bounds,
            solved,
            fit_tolerance,
        }))
    }

    fn decode_3d_curve(
        &self,
        curve_index: usize,
        record: &'a ConsolidatedRecord,
        explicit_range: Option<[f64; 2]>,
        refusal: &mut crate::nurbs::LaneRefusals,
        depth: usize,
    ) -> Result<Option<(NurbsCurve, Option<f64>)>, CodecError> {
        if depth > MAX_ALIAS_DEPTH {
            return Ok(None);
        }
        match (record.family(), record.class()) {
            (ConsolidatedFamily::A | ConsolidatedFamily::B, 0x24 | 0x25) => {
                let Some(dpl) = record.payload_bytes(self.data, self.sources) else {
                    return Ok(None);
                };
                match dpl.first().copied() {
                    Some(0x81) => {
                        let mut dat = 1;
                        let Some(cref) = allocation_reference(&dpl, &mut dat) else {
                            return Ok(None);
                        };
                        let Some(dslice) = dpl.get(dat..) else {
                            return Ok(None);
                        };
                        let mut dview = View::over_retained(dslice);
                        let range = match dview.u8() {
                            Some(0x0f) => {
                                let (Some(lo), Some(hi)) = (dview.f64_le(), dview.f64_le()) else {
                                    return Ok(None);
                                };
                                if !dview.is_empty() {
                                    return Ok(None);
                                }
                                let Some(interval) = IncreasingParameterInterval::new([lo, hi])
                                else {
                                    return Ok(None);
                                };
                                Some(interval.endpoints())
                            }
                            Some(_) => None,
                            None => return Ok(None),
                        };
                        let Some(target) = resolve_ref(self.journal, curve_index, cref) else {
                            return Ok(None);
                        };
                        let Some(target_index) = self
                            .journal
                            .index(target.source_index(), target.source_range().start)
                        else {
                            return Ok(None);
                        };
                        self.decode_3d_curve(
                            target_index,
                            target,
                            explicit_range.or(range),
                            refusal,
                            depth + 1,
                        )
                    }
                    Some(0x82) => {
                        const DUAL_ENDPOINT_TOL_MM: f64 = 0.05;
                        let mut dat = 1;
                        let Some(ref1) = allocation_reference(&dpl, &mut dat) else {
                            return Ok(None);
                        };
                        let Some(ref2) = allocation_reference(&dpl, &mut dat) else {
                            return Ok(None);
                        };
                        let Some(dslice) = dpl.get(dat..) else {
                            return Ok(None);
                        };
                        let mut dview = View::over_retained(dslice);
                        if dview.take(3) != Some(&[0x0a, 0x05, 0x00][..]) {
                            return Ok(None);
                        }
                        let (Some(r1_lo), Some(r1_hi), Some(_gap), Some(r2_lo), Some(r2_hi)) = (
                            dview.f64_le(),
                            dview.f64_le(),
                            dview.f64_le(),
                            dview.f64_le(),
                            dview.f64_le(),
                        ) else {
                            return Ok(None);
                        };
                        let (Some(r1), Some(r2)) = (
                            IncreasingParameterInterval::new([r1_lo, r1_hi]),
                            IncreasingParameterInterval::new([r2_lo, r2_hi]),
                        ) else {
                            return Ok(None);
                        };
                        let range1 = r1.endpoints();
                        let range2 = r2.endpoints();
                        let Some(t1) = resolve_ref(self.journal, curve_index, ref1) else {
                            return Ok(None);
                        };
                        let Some(t1_idx) = self
                            .journal
                            .index(t1.source_index(), t1.source_range().start)
                        else {
                            return Ok(None);
                        };
                        let Some(t2) = resolve_ref(self.journal, curve_index, ref2) else {
                            return Ok(None);
                        };
                        let Some(t2_idx) = self
                            .journal
                            .index(t2.source_index(), t2.source_range().start)
                        else {
                            return Ok(None);
                        };
                        let Some((c1, tol1)) =
                            self.decode_3d_curve(t1_idx, t1, Some(range1), refusal, depth + 1)?
                        else {
                            return Ok(None);
                        };
                        let Some((c2, _)) =
                            self.decode_3d_curve(t2_idx, t2, Some(range2), refusal, depth + 1)?
                        else {
                            return Ok(None);
                        };
                        // Cross-check both dual-carrier representations agree at their endpoints.
                        let eval_end = |curve: &NurbsCurve, t: f64| -> Option<Point3> {
                            let cg = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve.clone()));
                            eval::decode::curve_point(EvaluationAdmission::Standard, &cg, t)
                                .ok()
                                .map(cadmpeg_ir::features::geometry::FinitePoint3::get)
                        };
                        let (Some(p1a), Some(p1b), Some(p2a), Some(p2b)) = (
                            eval_end(&c1, range1[0]),
                            eval_end(&c1, range1[1]),
                            eval_end(&c2, range2[0]),
                            eval_end(&c2, range2[1]),
                        ) else {
                            return Ok(None);
                        };
                        let same_dir = p1a.distance(p2a) <= DUAL_ENDPOINT_TOL_MM
                            && p1b.distance(p2b) <= DUAL_ENDPOINT_TOL_MM;
                        let opp_dir = p1a.distance(p2b) <= DUAL_ENDPOINT_TOL_MM
                            && p1b.distance(p2a) <= DUAL_ENDPOINT_TOL_MM;
                        Ok((same_dir || opp_dir).then_some((c1, tol1)))
                    }
                    _ => Ok(None),
                }
            }
            (ConsolidatedFamily::A | ConsolidatedFamily::B, 0x16) => Ok(self
                .b2_nurbs_curves
                .get(&record.byte_offset())
                .cloned()
                .or_else(|| decode_compact_nurbs_curve(self.data, self.sources, record, refusal))
                .map(|curve| (curve, None))),
            (ConsolidatedFamily::A | ConsolidatedFamily::B, 0x21) => {
                let Some(payload) = record.payload_bytes(self.data, self.sources) else {
                    return Ok(None);
                };
                let Some((support_ref, pcurve_nurbs, range)) =
                    decode_u32_bspline_pcurve_payload(&payload)
                else {
                    return Ok(None);
                };
                let Some(support_record) = resolve_ref(self.journal, curve_index, support_ref)
                else {
                    return Ok(None);
                };
                let Some((support_geom, support_chart)) = self.resolve_surface_and_chart(
                    curve_index,
                    support_record,
                    refusal,
                    depth + 1,
                )?
                else {
                    return Ok(None);
                };
                let range = explicit_range.unwrap_or(range);
                Ok(lift_pcurve_with_chart_to_3d(
                    &PcurveGeometry::Nurbs {
                        nurbs: pcurve_nurbs,
                    },
                    &support_geom,
                    &support_chart,
                    range,
                    refusal,
                ))
            }
            (ConsolidatedFamily::A | ConsolidatedFamily::B, 0x20) => {
                if let Some(jet) = self.compact_jets.get(&record.byte_offset()) {
                    let Some(support_record) = self
                        .journal
                        .resolve_weighted_distance(curve_index, jet.support_id)
                    else {
                        return Ok(None);
                    };
                    let Some((support_geom, support_chart)) = self.resolve_surface_and_chart(
                        curve_index,
                        support_record,
                        refusal,
                        depth + 1,
                    )?
                    else {
                        return Ok(None);
                    };
                    let Some(pcurve) = consolidated_jet_pcurve(jet, &support_chart, refusal) else {
                        return Ok(None);
                    };
                    let range = explicit_range.unwrap_or(jet.range.endpoints());
                    Ok(lift_pcurve_with_chart_to_3d(
                        &pcurve,
                        &support_geom,
                        &ConsolidatedCarrierChart::Identity,
                        range,
                        refusal,
                    ))
                } else {
                    let Some(payload) = record.payload_bytes(self.data, self.sources) else {
                        return Ok(None);
                    };
                    let Some((support_ref, pcurve, range)) =
                        decode_u32_jet_pcurve_payload(&payload, refusal)
                    else {
                        return Ok(None);
                    };
                    let Some(support_record) = resolve_ref(self.journal, curve_index, support_ref)
                    else {
                        return Ok(None);
                    };
                    let Some((support_geom, support_chart)) = self.resolve_surface_and_chart(
                        curve_index,
                        support_record,
                        refusal,
                        depth + 1,
                    )?
                    else {
                        return Ok(None);
                    };
                    let range = explicit_range.unwrap_or(range);
                    Ok(lift_pcurve_with_chart_to_3d(
                        &pcurve,
                        &support_geom,
                        &support_chart,
                        range,
                        refusal,
                    ))
                }
            }
            (ConsolidatedFamily::B, 0x18) => {
                let Some(payload) = record.payload().and_then(|range| self.data.get(range)) else {
                    return Ok(None);
                };
                let mut at = 0;
                let Some(support_ref) = allocation_reference(payload, &mut at) else {
                    return Ok(None);
                };
                let Some(support_record) = resolve_ref(self.journal, curve_index, support_ref)
                else {
                    return Ok(None);
                };
                let Some((support_geom, support_chart)) = self.resolve_surface_and_chart(
                    curve_index,
                    support_record,
                    refusal,
                    depth + 1,
                )?
                else {
                    return Ok(None);
                };
                let Some(param_pt) =
                    b2_parameter_points_from_records(self.data, std::slice::from_ref(record))
                        .next()
                else {
                    return Ok(None);
                };
                let Some([uv0, uv1]) = param_pt.axis_line() else {
                    return Ok(None);
                };
                let Ok(line) = cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                    Point2::new(uv0[0], uv0[1]),
                    Point2::new(uv1[0] - uv0[0], uv1[1] - uv0[1]),
                ) else {
                    return Ok(None);
                };
                Ok(lift_pcurve_with_chart_to_3d(
                    &PcurveGeometry::Line(line),
                    &support_geom,
                    &support_chart,
                    [0.0, 1.0],
                    refusal,
                ))
            }
            _ => Ok(None),
        }
    }
}

/// Lift any 2D `PcurveGeometry` through a solved 3D surface into a 3D `NurbsCurve`.
pub(in crate::families) fn lift_pcurve_to_3d(
    pcurve: &PcurveGeometry,
    surface: &SolvedSurfaceGeometry,
    range: [f64; 2],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<NurbsCurve> {
    lift_pcurve_with_chart_to_3d(
        pcurve,
        surface,
        &ConsolidatedCarrierChart::Identity,
        range,
        refusal,
    )
    .map(|(curve, _)| curve)
}

fn lift_pcurve_with_chart_to_3d(
    pcurve: &PcurveGeometry,
    surface: &SolvedSurfaceGeometry,
    chart: &ConsolidatedCarrierChart<'_>,
    range: [f64; 2],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<(NurbsCurve, Option<f64>)> {
    if matches!(
        (surface, chart),
        (
            SolvedSurfaceGeometry::Plane(_),
            ConsolidatedCarrierChart::Identity
        )
    ) {
        if let SolvedSurfaceGeometry::Plane(plane) = surface {
            if let Some(exact) = lift_plane_pcurve(pcurve, plane, refusal) {
                return Some((exact, None));
            }
        }
    }
    let fitted = fit_edge_with_error_seeded(
        range,
        pcurve_seed_knots(pcurve),
        |t| {
            let uv = eval::decode::pcurve_uv(EvaluationAdmission::Standard, pcurve, t)
                .ok()?
                .get();
            let [cu, cv] = chart.point([uv.u, uv.v]);
            let point =
                eval::decode::surface_point_solved(EvaluationAdmission::Standard, surface, cu, cv)
                    .ok()?
                    .get();
            Some([point.x, point.y, point.z])
        },
        DIRECTRIX_FIT_TOLERANCE_MM,
    )?;
    Some((fitted, Some(DIRECTRIX_FIT_TOLERANCE_MM)))
}

/// Extrude a 3D `NurbsCurve` along a unit direction over `[u_min, u_max]` to
/// produce an exact tensor-product `NurbsSurface` of degree `(curve.degree(), 1)`.
pub(in crate::families) fn extrude_nurbs_curve(
    curve: &NurbsCurve,
    direction: UnitVector3,
    [u_lo, u_hi]: [f64; 2],
) -> Option<NurbsSurface> {
    if !u_lo.is_finite() || !u_hi.is_finite() || u_lo >= u_hi {
        return None;
    }
    let axis = *direction.as_raw();
    let rows: Vec<Vec<Point3>> = curve
        .control_points()
        .iter()
        .map(|point| {
            let p = point.get();
            vec![p.translated(axis, u_lo), p.translated(axis, u_hi)]
        })
        .collect();
    let grid = if let Some(weights) = curve.weights() {
        let weighted_rows: Vec<Vec<cadmpeg_ir::geometry::nurbs::WeightedPole3>> = rows
            .into_iter()
            .zip(weights.iter().copied())
            .map(|(row, weight)| {
                row.into_iter()
                    .map(|point| cadmpeg_ir::geometry::nurbs::WeightedPole3 { point, weight })
                    .collect()
            })
            .collect();
        NurbsPoleGrid::Rational {
            rows: weighted_rows,
        }
    } else {
        NurbsPoleGrid::Polynomial { rows }
    };
    NurbsSurface::new(
        NurbsSurfaceAxis::new(curve.degree(), curve.knots().clone(), false),
        NurbsSurfaceAxis::new(1, vec![u_lo, u_lo, u_hi, u_hi], false),
        grid,
        false,
    )
    .ok()
}

/// Decode a `u32le`-header class-`0x21` 2D B-spline pcurve (`A_21` or `B_21`).
pub(super) fn decode_u32_bspline_pcurve_in_sources(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    record: &ConsolidatedRecord,
) -> Option<(AllocationReference, PcurveNurbs, [f64; 2])> {
    if record.class() != 0x21 {
        return None;
    }
    let payload = record.payload_bytes(data, sources)?;
    decode_u32_bspline_pcurve_payload(&payload)
}

fn decode_u32_bspline_pcurve_payload(
    payload: &[u8],
) -> Option<(AllocationReference, PcurveNurbs, [f64; 2])> {
    let mut at = 0;
    let support_ref = allocation_reference(payload, &mut at)?;
    let mut view = View::over_retained(payload.get(at..)?);
    if view.take(2)? != [0x00, 0x00] {
        return None;
    }
    let degree = view.u32_le()?;
    let nknots = usize::try_from(view.u32_le()?).ok()?;
    if !matches!(degree, 1 | 3 | 5) || !(2..=MAX_BSPLINE_PCURVE_KNOTS).contains(&nknots) {
        return None;
    }
    match view.u8()? {
        0x04 => {}
        0x00 => {
            let _flag = view.u32_le()?;
        }
        _ => return None,
    }
    let mut distinct = Vec::with_capacity(nknots);
    for _ in 0..nknots {
        distinct.push(view.f64_le()?);
    }
    if !cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&distinct) {
        return None;
    }
    let deg_usize = usize::try_from(degree).ok()?;
    let multiplicities: Vec<usize> = match view.u8()? {
        0x01 => {
            let interior_mult = match degree {
                _ if nknots == 2 => 1usize,
                5 => 3usize,
                1..=3 => 1usize,
                _ => return None,
            };
            (0..nknots)
                .map(|index| {
                    if index == 0 || index + 1 == nknots {
                        deg_usize + 1
                    } else {
                        interior_mult
                    }
                })
                .collect()
        }
        0x00 => {
            if nknots.checked_mul(4)? > view.remaining() {
                return None;
            }
            let mut mults = Vec::with_capacity(nknots);
            for _ in 0..nknots {
                let mult = usize::try_from(view.u32_le()?).ok()?;
                if mult == 0 || mult > deg_usize + 1 {
                    return None;
                }
                mults.push(mult);
            }
            mults
        }
        _ => return None,
    };
    let total_knots = multiplicities
        .iter()
        .try_fold(0usize, |acc, &m| acc.checked_add(m))?;
    let pole_count = total_knots.checked_sub(deg_usize.checked_add(1)?)?;
    if pole_count <= deg_usize || pole_count.checked_mul(16)? > view.remaining() {
        return None;
    }
    let mut poles = Vec::with_capacity(pole_count);
    for _ in 0..pole_count {
        let u = view.f64_le()?;
        let v = view.f64_le()?;
        if !u.is_finite() || !v.is_finite() {
            return None;
        }
        poles.push(Point2::new(u, v));
    }
    let mut knots = Vec::with_capacity(total_knots);
    for (&knot, &mult) in distinct.iter().zip(&multiplicities) {
        knots.extend(std::iter::repeat_n(knot, mult));
    }
    let range = [*distinct.first()?, *distinct.last()?];
    let nurbs = PcurveNurbs::from_lanes(degree, knots, poles, None, false).ok()?;
    Some((support_ref, nurbs, range))
}

/// Decode a `u32le`-header class-`0x20` quintic UV jet pcurve (`A_20` or `B_20`).
pub(super) fn decode_u32_jet_pcurve_in_sources(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    record: &ConsolidatedRecord,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<(AllocationReference, PcurveGeometry, [f64; 2])> {
    if record.class() != 0x20 {
        return None;
    }
    let payload = record.payload_bytes(data, sources)?;
    decode_u32_jet_pcurve_payload(&payload, refusal)
}

fn decode_u32_jet_pcurve_payload(
    payload: &[u8],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<(AllocationReference, PcurveGeometry, [f64; 2])> {
    let mut at = 0;
    let support_ref = allocation_reference(payload, &mut at)?;
    let mut view = View::over_retained(payload.get(at..)?);
    let degree = view.u32_le()?;
    let nknots = usize::try_from(view.u32_le()?).ok()?;
    if degree != 5 || !(2..=MAX_BSPLINE_PCURVE_KNOTS).contains(&nknots) {
        return None;
    }
    match view.u8()? {
        0x04 => {}
        0x00 => {
            let _flag = view.u32_le()?;
        }
        _ => return None,
    }
    let mut knots = Vec::with_capacity(nknots);
    for _ in 0..nknots {
        knots.push(cadmpeg_ir::scalar::FiniteReal::new(view.f64_le()?)?);
    }
    let raw_knots: Vec<f64> = knots.iter().map(|k| k.get()).collect();
    if !cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&raw_knots) {
        return None;
    }
    if view.u8()? != 0x01 || usize::try_from(view.u32_le()?).ok()? != nknots {
        return None;
    }
    let mut lanes = [
        Vec::with_capacity(nknots),
        Vec::with_capacity(nknots),
        Vec::with_capacity(nknots),
        Vec::with_capacity(nknots),
        Vec::with_capacity(nknots),
        Vec::with_capacity(nknots),
    ];
    for lane in &mut lanes[..4] {
        for _ in 0..nknots {
            lane.push(cadmpeg_ir::scalar::FiniteReal::new(view.f64_le()?)?);
        }
    }
    if [view.u8()?, view.u8()?] != [0x01, 0x00] {
        return None;
    }
    for lane in &mut lanes[4..] {
        for _ in 0..nknots {
            lane.push(cadmpeg_ir::scalar::FiniteReal::new(view.f64_le()?)?);
        }
    }
    let range = if view.remaining() == 18 {
        let t0 = view.f64_le()?;
        let t1 = view.f64_le()?;
        if [view.u8()?, view.u8()?] != [0xfe, 0xff] {
            return None;
        }
        IncreasingParameterInterval::new([t0, t1])?.endpoints()
    } else if view.is_empty() {
        [*raw_knots.first()?, *raw_knots.last()?]
    } else {
        return None;
    };
    let [u, v, du, dv, d2u, d2v] = lanes;
    let points: Vec<[f64; 2]> = u
        .into_iter()
        .zip(v)
        .map(|(x, y)| [x.get(), y.get()])
        .collect();
    let first: Vec<[f64; 2]> = du
        .into_iter()
        .zip(dv)
        .map(|(x, y)| [x.get(), y.get()])
        .collect();
    let second: Vec<[f64; 2]> = d2u
        .into_iter()
        .zip(d2v)
        .map(|(x, y)| [x.get(), y.get()])
        .collect();
    let pcurve = crate::assemble::quintic_jet_pcurve(
        5,
        &raw_knots,
        &points,
        (&first, &second),
        refusal,
        "u32le consolidated quintic UV jet",
    )?;
    Some((support_ref, pcurve, range))
}

/// Offset an analytic surface along its unit normal by signed `distance`.
pub(in crate::families) fn offset_analytic_surface(
    base: &SolvedSurfaceGeometry,
    distance: f64,
) -> Option<SolvedSurfaceGeometry> {
    if !distance.is_finite() {
        return None;
    }
    match base {
        SolvedSurfaceGeometry::Plane(plane) => {
            let axis = *plane.frame().axis().as_raw();
            let origin = FinitePoint3::new(plane.origin().get().translated(axis, distance))?;
            Some(SolvedSurfaceGeometry::Plane(PlaneSurface::new(
                origin,
                *plane.frame(),
            )))
        }
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            let radius =
                cadmpeg_ir::scalar::PositiveLength::new(cylinder.radius().get() + distance)?;
            Some(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::new(
                    cylinder.origin(),
                    *cylinder.frame(),
                    radius,
                ),
            ))
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            if sphere.radius().get() <= 0.0 {
                return None;
            }
            let radius = cadmpeg_ir::scalar::PositiveLength::new(sphere.radius().get() + distance)?;
            Some(SolvedSurfaceGeometry::Sphere(
                cadmpeg_ir::geometry::analytic::SphereSurface::new(
                    sphere.center(),
                    *sphere.frame(),
                    cadmpeg_ir::scalar::NonZeroLength::from(radius),
                ),
            ))
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            if torus.minor_radius().get() <= 0.0 {
                return None;
            }
            let minor =
                cadmpeg_ir::scalar::PositiveLength::new(torus.minor_radius().get() + distance)?;
            Some(SolvedSurfaceGeometry::Torus(
                cadmpeg_ir::geometry::analytic::TorusSurface::new(
                    torus.center(),
                    *torus.frame(),
                    torus.major_radius(),
                    cadmpeg_ir::scalar::NonZeroLength::from(minor),
                ),
            ))
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            const CONE_OFFSET_EXACT_TOLERANCE: f64 = 1.0e-12;
            if (cone.ratio().get() - 1.0).abs() > CONE_OFFSET_EXACT_TOLERANCE {
                return None;
            }
            let sin_half = cone.half_angle().get().sin();
            if !sin_half.is_finite() || sin_half.abs() <= CONE_OFFSET_EXACT_TOLERANCE {
                return None;
            }
            let shift = -distance / sin_half;
            let axis = *cone.frame().axis().as_raw();
            let origin = FinitePoint3::new(cone.origin().get().translated(axis, shift))?;
            Some(SolvedSurfaceGeometry::Cone(
                cadmpeg_ir::geometry::analytic::ConeSurface::new(
                    origin,
                    *cone.frame(),
                    cone.radius(),
                    cone.ratio(),
                    cone.half_angle(),
                ),
            ))
        }
        _ => None,
    }
}

fn resolve_b2_plane<'a>(
    data: &'a [u8],
    sources: &[Vec<SourceExtent>],
    journal: &AllocationJournal<'a>,
    carrier: &'a ConsolidatedRecord,
    b2_planes: &HashMap<usize, crate::families::b2::records::B2PlaneCarrier>,
    b2_offsets: &HashMap<usize, crate::families::b2::records::B2OffsetSupport>,
    depth: usize,
) -> Option<PlaneSurface> {
    if depth > MAX_ALIAS_DEPTH {
        return None;
    }
    match (carrier.family(), carrier.class()) {
        (ConsolidatedFamily::B, 0x27) => {
            decode_b2_plane_in_sources(data, sources, carrier, b2_planes)
        }
        (ConsolidatedFamily::B, 0x2e) => {
            let carrier_index =
                journal.index(carrier.source_index(), carrier.source_range().start)?;
            let payload = carrier.payload_bytes(data, sources)?;
            let mut at = usize::from(payload.first() == Some(&0x81));
            let inner_ref = allocation_reference(&payload, &mut at)?;
            let inner = resolve_ref(journal, carrier_index, inner_ref)?;
            resolve_b2_plane(
                data,
                sources,
                journal,
                inner,
                b2_planes,
                b2_offsets,
                depth + 1,
            )
        }
        (ConsolidatedFamily::B, 0x30 | 0x31) => {
            let carrier_index =
                journal.index(carrier.source_index(), carrier.source_range().start)?;
            let payload = carrier.payload_bytes(data, sources)?;
            let mut at = 0;
            let base_ref = if carrier.class() == 0x30 {
                let result_ref = allocation_reference(&payload, &mut at)?;
                let support_ref = allocation_reference(&payload, &mut at)?;
                let support_record = resolve_ref(journal, carrier_index, support_ref);
                if let Some(result_record) = resolve_ref(journal, carrier_index, result_ref) {
                    let distinct_from_support = support_record.is_none_or(|s| {
                        (result_record.source_index(), result_record.byte_offset())
                            != (s.source_index(), s.byte_offset())
                    });
                    if distinct_from_support
                        && matches!(
                            (result_record.family(), result_record.class()),
                            (ConsolidatedFamily::B, 0x27 | 0x31)
                        )
                    {
                        return resolve_b2_plane(
                            data,
                            sources,
                            journal,
                            result_record,
                            b2_planes,
                            b2_offsets,
                            depth + 1,
                        );
                    }
                }
                support_ref
            } else {
                allocation_reference(&payload, &mut at)?
            };
            let base = resolve_ref(journal, carrier_index, base_ref)?;
            let distance = if let Some(parsed) = b2_offsets.get(&carrier.byte_offset()) {
                parsed.distance.get()
            } else {
                let mut view = View::over_retained(payload.get(at..)?);
                let d = view.f64_le()?;
                if carrier.class() == 0x30 {
                    if view.u8()? != 0x01 {
                        return None;
                    }
                    let u0 = view.f64_le()?;
                    let u1 = view.f64_le()?;
                    let v0 = view.f64_le()?;
                    let v1 = view.f64_le()?;
                    if !d.is_finite() || !view.is_empty() {
                        return None;
                    }
                    IncreasingParameterInterval::new([u0, u1])?;
                    IncreasingParameterInterval::new([v0, v1])?;
                    d
                } else {
                    let u0 = view.f64_le()?;
                    let v0 = view.f64_le()?;
                    let u1 = view.f64_le()?;
                    let v1 = view.f64_le()?;
                    if !d.is_finite() || !view.is_empty() {
                        return None;
                    }
                    IncreasingParameterInterval::new([u0, u1])?;
                    IncreasingParameterInterval::new([v0, v1])?;
                    d
                }
            };
            let plane = resolve_b2_plane(
                data,
                sources,
                journal,
                base,
                b2_planes,
                b2_offsets,
                depth + 1,
            )?;
            let axis = *plane.frame().axis().as_raw();
            let origin = FinitePoint3::new(plane.origin().get().translated(axis, distance))?;
            Some(PlaneSurface::new(origin, *plane.frame()))
        }
        _ => None,
    }
}

pub(super) fn decode_b2_plane_in_sources(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    record: &ConsolidatedRecord,
    b2_planes: &HashMap<usize, crate::families::b2::records::B2PlaneCarrier>,
) -> Option<PlaneSurface> {
    if record.family() != ConsolidatedFamily::B || record.class() != 0x27 {
        return None;
    }
    if let Some(carrier) = b2_planes.get(&record.byte_offset()) {
        if let Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane))) =
            b2_plane_geometry(carrier)
        {
            return Some(plane);
        }
    }
    if let Some(plane) =
        crate::families::consolidated::packed_plane::packed_plane(View::over_retained(data), record)
    {
        return Some(plane);
    }
    let bytes = record.payload_bytes(data, sources)?;
    decode_bitmask_plane(&bytes).or_else(|| decode_uncompressed_axis_mask_plane(&bytes))
}

/// Decode a compact-header class-`0x16` 3D NURBS curve (`A_16` or `B_16`).
///
/// Handles single-span curves of degrees `1..=64` and multi-span curves of
/// degrees `1`, `3`, and `5` (with interior knot multiplicity `3` for degree 5
/// and `1` for degrees `1` and `3`), polynomial (`0x01`) or rational weights,
/// and tails carrying either the full knot domain, zero-origin full span, or
/// terminal-span local domain alongside the identity affine map `[1.0, 0.0]`.
fn decode_compact_nurbs_curve(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    record: &ConsolidatedRecord,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<NurbsCurve> {
    if record.class() != 0x16 {
        return None;
    }
    let payload_cow = record.payload_bytes(data, sources)?;
    let payload: &[u8] = &payload_cow;
    let mut at = 0usize;
    let degree = crate::wire::bytes::compact_int(payload, &mut at)?;
    let knot_count = usize::try_from(crate::wire::bytes::compact_int(payload, &mut at)?).ok()?;
    if !(1..=64).contains(&degree) || knot_count < 2 || payload.get(at) != Some(&0x0c) {
        return None;
    }
    at += 1;
    let interior_mult = match degree {
        _ if knot_count == 2 => 1usize,
        1 | 3 => 1usize,
        5 => 3usize,
        _ => return None,
    };
    let deg_usize = usize::try_from(degree).ok()?;
    let control_count = deg_usize
        .checked_add(1)?
        .checked_add(interior_mult.checked_mul(knot_count.checked_sub(2)?)?)?;
    if knot_count
        .checked_mul(8)?
        .checked_add(control_count.checked_mul(24)?)?
        .checked_add(at)?
        > payload.len()
    {
        return None;
    }
    let mut distinct = Vec::with_capacity(knot_count);
    for _ in 0..knot_count {
        distinct.push(crate::wire::bytes::f64_le(payload, at)?.get());
        at += 8;
    }
    if !cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&distinct) {
        return None;
    }
    let mode = *payload.get(at)?;
    if mode != 0x01 {
        return None;
    }
    at += 1;
    let mut control_points = Vec::with_capacity(control_count);
    for _ in 0..control_count {
        control_points.push(crate::wire::bytes::f64_point(payload, at)?.get());
        at += 24;
    }
    let start_span = crate::wire::bytes::compact_int(payload, &mut at)?;
    let end_span = crate::wire::bytes::compact_int(payload, &mut at)?;
    let span_count = u32::try_from(knot_count.checked_sub(1)?).ok()?;
    if start_span != 1 || end_span != span_count {
        return None;
    }
    let dom0 = crate::wire::bytes::f64_le(payload, at)?.get();
    let dom1 = crate::wire::bytes::f64_le(payload, at.checked_add(8)?)?.get();
    let scale = crate::wire::bytes::f64_le(payload, at.checked_add(16)?)?.get();
    let offset = crate::wire::bytes::f64_le(payload, at.checked_add(24)?)?.get();
    at = at.checked_add(32)?;
    if scale.to_bits() != 1.0_f64.to_bits()
        || offset.to_bits() != 0.0_f64.to_bits()
        || payload.get(at..) != Some(&[0x00, 0x07])
    {
        return None;
    }
    let k_first = distinct[0];
    let k_last = distinct[knot_count - 1];
    let k_prev = distinct[knot_count - 2];
    let last_span = k_last - k_prev;
    let k_scale = 1.0_f64.max(k_last.abs()).max(k_prev.abs());
    let domain_ok = (dom0.to_bits() == k_first.to_bits() && dom1.to_bits() == k_last.to_bits())
        || (dom0.to_bits() == 0.0_f64.to_bits() && dom1.to_bits() == k_last.to_bits())
        || (dom0.to_bits() == 0.0_f64.to_bits()
            && (dom1 - last_span).abs() <= TERMINAL_SPAN_DOMAIN_TOLERANCE * k_scale);
    if !domain_ok {
        return None;
    }
    let mut knots = Vec::with_capacity(control_count + deg_usize + 1);
    for (index, &knot) in distinct.iter().enumerate() {
        let mult = if index == 0 || index + 1 == knot_count {
            deg_usize + 1
        } else {
            interior_mult
        };
        knots.extend(std::iter::repeat_n(knot, mult));
    }
    crate::nurbs::note_refusal(
        NurbsCurve::from_lanes(degree, knots, control_points, None, false),
        refusal,
        format_args!(
            "compact 0x16 NURBS curve record at byte {}",
            record.byte_offset()
        ),
    )
}

/// Decode an uncompressed `b2 03 27` plane carrier storing a 24-byte `f64le`
/// origin, a 1-byte axis bitmask (`0xc0 | zero_mask` unbounded, or `0x40 |
/// zero_mask` followed by 4 trailing `f64le` UV bounds), and only the non-zero
/// `f64le` axis components (`ux, uy, uz, vx, vy, vz` in bits `0..6`).
fn decode_uncompressed_axis_mask_plane(bytes: &[u8]) -> Option<PlaneSurface> {
    if bytes.len() < 25 {
        return None;
    }
    let mask = bytes[24];
    let has_bounds = match mask & 0xc0 {
        0xc0 => false,
        0x40 => true,
        _ => return None,
    };
    let zero_mask = mask & 0x3f;
    let stored_components = 6usize.checked_sub(usize::try_from(zero_mask.count_ones()).ok()?)?;
    let bounds_bytes = if has_bounds { 32usize } else { 0usize };
    let expected_len = 25usize
        .checked_add(stored_components.checked_mul(8)?)?
        .checked_add(bounds_bytes)?;
    if bytes.len() != expected_len {
        return None;
    }
    let mut view = View::over_retained(bytes);
    let origin = FinitePoint3::new(Point3::new(view.f64_le()?, view.f64_le()?, view.f64_le()?))?;
    let _mask = view.u8()?;
    let mut components = [0.0_f64; 6];
    for (bit, slot) in components.iter_mut().enumerate() {
        if (zero_mask & (1u8 << bit)) == 0 {
            let value = view.f64_le()?;
            if !value.is_finite() {
                return None;
            }
            *slot = value;
        }
    }
    if has_bounds {
        for _ in 0..4 {
            if !view.f64_le()?.is_finite() {
                return None;
            }
        }
    }
    if !view.is_empty() {
        return None;
    }
    let u = UnitVector3::new(Vector3::new(components[0], components[1], components[2]))?;
    let v = UnitVector3::new(Vector3::new(components[3], components[4], components[5]))?;
    Some(PlaneSurface::new(
        origin,
        OrthonormalFrame3::completing(u, v)?,
    ))
}

/// Decode an uncompressed `u32le`-header class-`0x34` NURBS surface (`A_34`).
///
/// Each axis carries `(degree: u32le, distinct_count: u32le)`, a knot marker
/// (`0x04`, or `0x00` + `u32le` flag), strictly increasing `f64le` knots, and
/// a multiplicity mode (`0x01` standard, or `0x00` explicit `u32le` vector).
/// Follows with `[mode: u16le]` (`0` polynomial, `1` rational with inline
/// `f64le` weights), `u_count * v_count` poles, and a `>= 152`-byte tail
/// carrying `[u_lo, u_hi, v_lo, v_hi]` (`u16le`), the 8-scalar chart block with
/// identity affine map `[1.0, 0.0, 1.0, 0.0]`, and terminal `fe ff fe ff`.
pub(super) fn decode_u32_nurbs_surface(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    record: &ConsolidatedRecord,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<NurbsSurface>, CodecError> {
    if record.family() != ConsolidatedFamily::A || record.class() != 0x34 {
        return Ok(None);
    }
    let Some(payload) = record.payload_bytes(data, sources) else {
        return Ok(None);
    };
    let mut view = View::over_retained(&payload);
    let Some((u_degree, u_knots, u_count)) = read_u32_nurbs_axis(ctx, &mut view)? else {
        return Ok(None);
    };
    let Some((v_degree, v_knots, v_count)) = read_u32_nurbs_axis(ctx, &mut view)? else {
        return Ok(None);
    };
    let (Some(m0), Some(m1)) = (view.u8(), view.u8()) else {
        return Ok(None);
    };
    let rational = match [m0, m1] {
        [0x00, 0x00] => false,
        [0x01, 0x00] => true,
        _ => return Ok(None),
    };
    let Some(poles) = crate::nurbs_surface_control_count(u_count, v_count) else {
        return Ok(None);
    };
    let Some(pole_bytes) = poles.checked_mul(24) else {
        return Ok(None);
    };
    let Some(weight_bytes) = (if rational {
        poles.checked_mul(8)
    } else {
        Some(0)
    }) else {
        return Ok(None);
    };
    if pole_bytes
        .checked_add(weight_bytes)
        .and_then(|total| total.checked_add(152))
        .is_none_or(|needed| needed > view.remaining())
    {
        return Ok(None);
    }
    let mut raw_points = ctx.alloc_filled(
        poles,
        Point3::new(0.0, 0.0, 0.0),
        "CATIA u32le A_34 NURBS poles",
    )?;
    for slot in &mut raw_points {
        let (Some(x), Some(y), Some(z)) = (view.f64_le(), view.f64_le(), view.f64_le()) else {
            return Ok(None);
        };
        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
            return Ok(None);
        }
        *slot = Point3::new(x, y, z);
    }
    let raw_weights = if rational {
        let mut weights = ctx.alloc_filled(poles, 0.0_f64, "CATIA u32le A_34 NURBS weights")?;
        for slot in &mut weights {
            let Some(weight) = view.f64_le() else {
                return Ok(None);
            };
            if !weight.is_finite() || weight <= 0.0 {
                return Ok(None);
            }
            *slot = weight;
        }
        Some(weights)
    } else {
        None
    };
    let Some(tail) = view.take(view.remaining()) else {
        return Ok(None);
    };
    if tail.len() < 152 || tail.get(tail.len() - 4..) != Some(&[0xfe, 0xff, 0xfe, 0xff]) {
        return Ok(None);
    }
    let mut tail_view = View::over_retained(tail);
    let (Some(u_lo), Some(u_hi), Some(v_lo), Some(v_hi)) = (
        tail_view.u16_le(),
        tail_view.u16_le(),
        tail_view.u16_le(),
        tail_view.u16_le(),
    ) else {
        return Ok(None);
    };
    if u_lo != 1 || v_lo != 1 || u_hi == 0 || v_hi == 0 {
        return Ok(None);
    }
    let mut parameters = [0.0_f64; 8];
    for slot in &mut parameters {
        let Some(value) = tail_view.f64_le() else {
            return Ok(None);
        };
        if !value.is_finite() {
            return Ok(None);
        }
        *slot = value;
    }
    if parameters[4..] != [1.0, 0.0, 1.0, 0.0] {
        return Ok(None);
    }
    let (Some(&u_min), Some(&u_max), Some(&v_min), Some(&v_max)) = (
        u_knots.first(),
        u_knots.last(),
        v_knots.first(),
        v_knots.last(),
    ) else {
        return Ok(None);
    };
    let full_limits = [u_min, u_max, v_min, v_max];
    let grid = if let Some(weights) = raw_weights {
        let mut rows = Vec::with_capacity(u_count);
        for u in 0..u_count {
            let mut row = Vec::with_capacity(v_count);
            for v in 0..v_count {
                let idx = u * v_count + v;
                let Some(weight) = cadmpeg_ir::scalar::NonZeroReal::new(weights[idx]) else {
                    return Ok(None);
                };
                row.push(cadmpeg_ir::geometry::nurbs::WeightedPole3 {
                    point: raw_points[idx],
                    weight,
                });
            }
            rows.push(row);
        }
        NurbsPoleGrid::Rational { rows }
    } else {
        let mut rows = Vec::with_capacity(u_count);
        for u in 0..u_count {
            let start = u * v_count;
            rows.push(raw_points[start..start + v_count].to_vec());
        }
        NurbsPoleGrid::Polynomial { rows }
    };
    let surface = crate::nurbs::note_refusal(
        NurbsSurface::new(
            NurbsSurfaceAxis::new(u_degree, u_knots, false),
            NurbsSurfaceAxis::new(v_degree, v_knots, false),
            grid,
            false,
        ),
        refusal,
        format_args!(
            "u32le A_34 NURBS surface record at byte {}",
            record.byte_offset()
        ),
    );
    if surface.is_some() && parameters[..4] != full_limits {
        refusal.push_surface_parameters_not_transferred(record.byte_offset(), parameters);
    }
    Ok(surface)
}

fn read_u32_nurbs_axis(
    ctx: &DecodeContext<'_>,
    view: &mut View<'_>,
) -> Result<Option<(u32, Vec<f64>, usize)>, CodecError> {
    let (Some(degree), Some(distinct_u32)) = (view.u32_le(), view.u32_le()) else {
        return Ok(None);
    };
    let Ok(distinct_count) = usize::try_from(distinct_u32) else {
        return Ok(None);
    };
    if !(1..=64).contains(&degree)
        || distinct_count < 2
        || distinct_count
            .checked_mul(8)
            .is_none_or(|needed| needed > view.remaining())
    {
        return Ok(None);
    }
    match view.u8() {
        Some(0x04) => {}
        Some(0x00) => {
            if view.u32_le().is_none() {
                return Ok(None);
            }
        }
        _ => return Ok(None),
    }
    let mut distinct = Vec::with_capacity(distinct_count);
    for _ in 0..distinct_count {
        let Some(knot) = view.f64_le() else {
            return Ok(None);
        };
        if !knot.is_finite() {
            return Ok(None);
        }
        distinct.push(knot);
    }
    if !cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&distinct) {
        return Ok(None);
    }
    let Ok(deg_usize) = usize::try_from(degree) else {
        return Ok(None);
    };
    let multiplicities: Vec<usize> = match view.u8() {
        Some(0x01) => {
            let interior = match degree {
                _ if distinct_count == 2 => 1usize,
                1..=3 => 1usize,
                5 => 3usize,
                _ => return Ok(None),
            };
            (0..distinct_count)
                .map(|index| {
                    if index == 0 || index + 1 == distinct_count {
                        deg_usize + 1
                    } else {
                        interior
                    }
                })
                .collect()
        }
        Some(0x00) => {
            if distinct_count
                .checked_mul(4)
                .is_none_or(|needed| needed > view.remaining())
            {
                return Ok(None);
            }
            let mut mults = Vec::with_capacity(distinct_count);
            for _ in 0..distinct_count {
                let Some(mult_u32) = view.u32_le() else {
                    return Ok(None);
                };
                let Ok(mult) = usize::try_from(mult_u32) else {
                    return Ok(None);
                };
                if mult == 0 || mult > deg_usize + 1 {
                    return Ok(None);
                }
                mults.push(mult);
            }
            mults
        }
        _ => return Ok(None),
    };
    let Some(total_knots) = multiplicities
        .iter()
        .try_fold(0usize, |acc, &m| acc.checked_add(m))
    else {
        return Ok(None);
    };
    let Some(knot_order) = deg_usize.checked_add(1) else {
        return Ok(None);
    };
    let Some(pole_count) = total_knots.checked_sub(knot_order) else {
        return Ok(None);
    };
    if pole_count <= deg_usize || pole_count > crate::MAX_NURBS_SURFACE_CONTROL_POINTS {
        return Ok(None);
    }
    let Some(max_knots) = crate::MAX_NURBS_SURFACE_CONTROL_POINTS.checked_add(knot_order) else {
        return Ok(None);
    };
    if total_knots > max_knots {
        return Ok(None);
    }
    let mut knots = ctx.alloc_filled(total_knots, 0.0_f64, "CATIA u32le A_34 NURBS axis knots")?;
    let mut offset = 0usize;
    for (&knot, &mult) in distinct.iter().zip(&multiplicities) {
        knots[offset..offset + mult].fill(knot);
        offset += mult;
    }
    Ok(Some((degree, knots, pole_count)))
}

/// General bitmask decoder for `b2 03 27` plane payloads.
///
/// Bounded planes use `(layout & 0x8f) == 0x84` with `mask`:
/// - `mask & 0x07`: omitted zero coordinates of origin `(x, y, z)`
/// - `mask & 0x78`: U-axis zero-component mask (`0x10/0x20/0x40`) + unit flag (`0x08`)
/// - `(layout & 0x70) | ((mask & 0x80) >> 4)`: V-axis zero-component mask + unit flag
///
/// Unbounded planes use `layout == 0x08`, `mask`, and `frame` where
/// `(frame - 0x18) << 4` supplies the V-axis zero-component mask.
fn decode_bitmask_plane(bytes: &[u8]) -> Option<PlaneSurface> {
    let mut view = View::over_retained(bytes);
    let layout = view.u8()?;
    let mask = view.u8()?;
    let (origin_zero_mask, u_mask, v_mask, has_bounds) =
        if layout == unbounded_plane_hdr::LAYOUT_VALUE {
            let frame = view.u8()?;
            let v_omitted_nibble = frame.checked_sub(0x18)?;
            if v_omitted_nibble > 7 {
                return None;
            }
            let v_mask = (v_omitted_nibble << 4) | ((mask & 0x80) >> 4);
            (mask & 0x07, mask & 0x78, v_mask, false)
        } else if (layout & 0x8f) == 0x84 {
            let v_mask = (layout & 0x70) | ((mask & 0x80) >> 4);
            (mask & 0x07, mask & 0x78, v_mask, true)
        } else {
            return None;
        };

    let mut read_origin_component = |bit: u8| -> Option<f64> {
        if origin_zero_mask & bit != 0 {
            Some(0.0)
        } else {
            view.f64_le()
        }
    };
    let origin = FinitePoint3::new(Point3::new(
        read_origin_component(0x01)?,
        read_origin_component(0x02)?,
        read_origin_component(0x04)?,
    ))?;

    let mut read_axis = |axis_mask: u8| -> Option<UnitVector3> {
        let omitted = axis_mask & 0x70;
        let unit_component = axis_mask & 0x08 != 0;
        if unit_component && omitted.count_ones() != 2 {
            return None;
        }
        let mut comp = |bit: u8| -> Option<f64> {
            if omitted & bit != 0 {
                Some(0.0)
            } else if unit_component {
                Some(1.0)
            } else {
                view.f64_le()
            }
        };
        UnitVector3::new(Vector3::new(comp(0x10)?, comp(0x20)?, comp(0x40)?))
    };

    let u = read_axis(u_mask)?;
    let v = read_axis(v_mask)?;
    if has_bounds {
        let u0 = view.f64_le()?;
        let u1 = view.f64_le()?;
        let v0 = view.f64_le()?;
        let v1 = view.f64_le()?;
        IncreasingParameterInterval::new([u0, u1])?;
        IncreasingParameterInterval::new([v0, v1])?;
    }
    if !view.is_empty() {
        return None;
    }
    Some(PlaneSurface::new(
        origin,
        OrthonormalFrame3::completing(u, v)?,
    ))
}

fn unique_5f_carriers<'a>(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    records: &'a [ConsolidatedRecord],
    journal: &AllocationJournal<'a>,
) -> HashMap<u64, Option<(usize, &'a ConsolidatedRecord)>> {
    let mut map = HashMap::<u64, Option<(usize, &'a ConsolidatedRecord)>>::new();
    for (face_index, record) in records.iter().enumerate() {
        if record.family() != ConsolidatedFamily::B || record.class() != 0x5f {
            continue;
        }
        let Some(face_tag) = journal.absolute_address(face_index) else {
            continue;
        };
        let Some(payload) = record.payload_bytes(data, sources) else {
            continue;
        };
        let Some(count) = payload.first().and_then(|byte| byte.checked_sub(0x80)) else {
            continue;
        };
        if count < 2 {
            continue;
        }
        let mut at = 1;
        let Some(carrier_ref) = allocation_reference(&payload, &mut at) else {
            continue;
        };
        let Some(carrier) = resolve_ref(journal, face_index, carrier_ref) else {
            continue;
        };
        map.entry(face_tag)
            .and_modify(|slot| *slot = None)
            .or_insert(Some((face_index, carrier)));
    }
    map
}

pub(in crate::families) fn resolve_ref<'a>(
    journal: &AllocationJournal<'a>,
    origin: usize,
    reference: AllocationReference,
) -> Option<&'a ConsolidatedRecord> {
    match reference.encoding {
        AllocationReferenceEncoding::BackwardDistance | AllocationReferenceEncoding::WidthCoded => {
            journal.resolve_weighted_distance(origin, reference.value)
        }
        AllocationReferenceEncoding::OwnedChild => {
            journal.resolve_owned_child(origin, reference.value)
        }
        AllocationReferenceEncoding::TaggedU8
        | AllocationReferenceEncoding::TaggedU16
        | AllocationReferenceEncoding::TaggedU24 => journal.resolve_address(
            origin,
            journal
                .address(origin)?
                .checked_add(u64::from(reference.value))?
                .checked_add(1)?,
        ),
        AllocationReferenceEncoding::Selector2 => None,
    }
}

fn source_carrier_tag(source: Option<&cadmpeg_ir::SourceObjectAssociation>) -> Option<u64> {
    let source = source?;
    u64::from_str_radix(source.object_id.as_str().strip_prefix("cgm-carrier:")?, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::geometry::analytic::CylinderSurface;

    #[test]
    fn bitmask_plane_decodes_canonical_and_omitted_origin_layouts() {
        const TEST_TOLERANCE: f64 = 1.0e-12;
        let xy = decode_bitmask_plane(&[0x08, 0xef, 0x1d]).expect("canonical XY plane");
        assert!((xy.origin().get().distance(Point3::new(0.0, 0.0, 0.0))) < TEST_TOLERANCE);
        assert!((xy.frame().axis().as_raw().z - 1.0).abs() < TEST_TOLERANCE);

        let yz = decode_bitmask_plane(&[0x08, 0xdf, 0x1b]).expect("canonical YZ plane");
        assert!((yz.frame().axis().as_raw().x - 1.0).abs() < TEST_TOLERANCE);

        let mut bounded = vec![0xe4, 0x31];
        for value in [10.0_f64, 20.0, 1.0, 1.0, -5.0, 5.0, -10.0, 10.0] {
            bounded.extend_from_slice(&value.to_le_bytes());
        }
        let plane = decode_bitmask_plane(&bounded).expect("bounded omitted-x plane");
        assert!((plane.origin().get().x).abs() < TEST_TOLERANCE);
        assert!((plane.origin().get().y - 10.0).abs() < TEST_TOLERANCE);
        assert!((plane.origin().get().z - 20.0).abs() < TEST_TOLERANCE);
        assert!((plane.frame().axis().as_raw().y - 1.0).abs() < TEST_TOLERANCE);
    }

    #[test]
    fn extrude_nurbs_curve_produces_exact_tensor_surface() {
        let curve = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0)],
            None,
            false,
        )
        .expect("line nurbs");
        let surface =
            extrude_nurbs_curve(&curve, UnitVector3::Z_AXIS, [0.0, 5.0]).expect("extruded surface");
        assert_eq!(surface.u_degree(), 1);
        assert_eq!(surface.v_degree(), 1);
        assert_eq!(surface.u_count(), 2);
        assert_eq!(surface.v_count(), 2);
    }

    #[test]
    fn decode_u32_bspline_pcurve_reads_quintic_two_knot_segment() {
        const TEST_TOLERANCE: f64 = 1.0e-12;
        let mut payload = vec![0x05, 0x00, 0x00];
        payload.extend_from_slice(&5_u32.to_le_bytes());
        payload.extend_from_slice(&2_u32.to_le_bytes());
        payload.push(0x04);
        for knot in [0.0_f64, 2.0_f64] {
            payload.extend_from_slice(&knot.to_le_bytes());
        }
        payload.push(0x01);
        for i in 0..6 {
            payload.extend_from_slice(&(f64::from(i)).to_le_bytes());
            payload.extend_from_slice(&(f64::from(i) * 2.0).to_le_bytes());
        }
        let mut frame = vec![
            0xb2,
            0x03,
            0x21,
            u8::try_from(payload.len()).expect("payload length fits in u8"),
            0x05,
        ];
        frame.extend_from_slice(&payload);
        let records = crate::wire::records::consolidated_records(&frame);
        assert_eq!(records.len(), 1);
        let (support_ref, nurbs, range) =
            super::decode_u32_bspline_pcurve_in_sources(&frame, &[], &records[0])
                .expect("decoded 0x21 pcurve");
        assert_eq!(support_ref.value, 1);
        assert_eq!(nurbs.degree(), 5);
        assert_eq!(nurbs.control_points().len(), 6);
        assert!((range[0] - 0.0).abs() < TEST_TOLERANCE);
        assert!((range[1] - 2.0).abs() < TEST_TOLERANCE);
    }

    #[test]
    fn b2_30_skips_05_result_lead_and_avoids_double_offset_via_0x31_cache() {
        // Build contiguous journal:
        // [0] addr 1: b2 03 27 unbounded XY plane (08 ef 1d)
        // [1] addr 2: b2 03 31 offset cache of addr 1 (backward dist 1 -> 0x05) with d=5.0
        // [2] addr 3: b2 03 30 offset wrapper: result=0x05 (unresolved or addr+1), support=backward 2 (0x09)
        // Test 1: result=0x05 is unresolved -> falls back to support=0x09 (addr 1), applies d=5.0 ONCE (z=5.0).
        let mut stream_no_cache = vec![0xb2, 0x03, 0x27, 3, 0x05, 0x08, 0xef, 0x1d];
        let mut p30 = vec![0x05, 0x05]; // result=0x05 (unresolved), support=0x05 (backward 1 -> addr 1)
        p30.extend_from_slice(&5.0_f64.to_le_bytes());
        p30.push(0x01);
        for v in [0.0_f64, 1.0, 0.0, 1.0] {
            p30.extend_from_slice(&v.to_le_bytes());
        }
        stream_no_cache.extend([0xb2, 0x03, 0x30, u8::try_from(p30.len()).unwrap(), 0x05]);
        stream_no_cache.extend_from_slice(&p30);
        let recs1 = crate::wire::records::consolidated_records(&stream_no_cache);
        let journal1 = AllocationJournal::new(&recs1);
        let b2_planes1: HashMap<_, _> = b2_plane_carriers_from_records(&stream_no_cache, &recs1)
            .into_iter()
            .map(|c| (c.pos, c))
            .collect();
        let b2_offsets1: HashMap<_, _> = b2_offset_supports_from_records(&stream_no_cache, &recs1)
            .into_iter()
            .map(|o| (o.pos, o))
            .collect();
        let plane1 = resolve_b2_plane(
            &stream_no_cache,
            &[],
            &journal1,
            &recs1[1],
            &b2_planes1,
            &b2_offsets1,
            0,
        )
        .expect("b2 03 30 resolves plane skipping 0x05");
        assert!((plane1.origin().get().z - 5.0).abs() < 1.0e-9);

        // Test 2: b2 03 30 followed by b2 03 31 cache (result=0x03 -> addr 3) must NOT double-offset to 10.0.
        let mut stream_with_cache = vec![0xb2, 0x03, 0x27, 3, 0x05, 0x08, 0xef, 0x1d];
        let mut p30_with_cache = vec![0x03, 0x05]; // result=0x03 (owned child 0 -> addr 3), support=0x05 (addr 1)
        p30_with_cache.extend_from_slice(&5.0_f64.to_le_bytes());
        p30_with_cache.push(0x01);
        for v in [0.0_f64, 1.0, 0.0, 1.0] {
            p30_with_cache.extend_from_slice(&v.to_le_bytes());
        }
        stream_with_cache.extend([
            0xb2,
            0x03,
            0x30,
            u8::try_from(p30_with_cache.len()).unwrap(),
            0x05,
        ]);
        stream_with_cache.extend_from_slice(&p30_with_cache);
        let mut p31 = vec![0x09]; // base=backward 2 (addr 1)
        p31.extend_from_slice(&5.0_f64.to_le_bytes());
        for v in [0.0_f64, 0.0, 1.0, 1.0] {
            p31.extend_from_slice(&v.to_le_bytes());
        }
        stream_with_cache.extend([0xb2, 0x03, 0x31, u8::try_from(p31.len()).unwrap(), 0x05]);
        stream_with_cache.extend_from_slice(&p31);
        let recs2 = crate::wire::records::consolidated_records(&stream_with_cache);
        let journal2 = AllocationJournal::new(&recs2);
        let b2_planes2: HashMap<_, _> = b2_plane_carriers_from_records(&stream_with_cache, &recs2)
            .into_iter()
            .map(|c| (c.pos, c))
            .collect();
        let b2_offsets2: HashMap<_, _> =
            b2_offset_supports_from_records(&stream_with_cache, &recs2)
                .into_iter()
                .map(|o| (o.pos, o))
                .collect();
        let plane2 = resolve_b2_plane(
            &stream_with_cache,
            &[],
            &journal2,
            &recs2[1],
            &b2_planes2,
            &b2_offsets2,
            0,
        )
        .expect("b2 03 30 with 0x31 cache");
        assert!((plane2.origin().get().z - 5.0).abs() < 1.0e-9);
    }

    #[test]
    fn analytic_cylinder_directrix_recharts_arc_length_u_by_radius() {
        let radius = 10.0;
        let cyl = CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("cylinder");
        // Native arc-length U goes from 0 to 10 (= 1.0 radian on R=10) at V=0.
        let pcurve = PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)],
                None,
                false,
            )
            .expect("line pcurve"),
        };
        let mut refusal = crate::nurbs::LaneRefusals::default();
        let (lifted, tol) = lift_pcurve_with_chart_to_3d(
            &pcurve,
            &SolvedSurfaceGeometry::Cylinder(cyl),
            &ConsolidatedCarrierChart::Cylinder { radius },
            [0.0, 1.0],
            &mut refusal,
        )
        .expect("lifted cylinder directrix");
        assert!(tol.is_some());
        let p_end = eval::decode::curve_point(
            EvaluationAdmission::Standard,
            &CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(lifted)),
            1.0,
        )
        .expect("end point")
        .get();
        // 1.0 radian on R=10 is (10*cos(1), 10*sin(1), 0)
        assert!((p_end.x - 10.0 * 1.0_f64.cos()).abs() < 1.0e-3);
        assert!((p_end.y - 10.0 * 1.0_f64.sin()).abs() < 1.0e-3);
    }

    #[test]
    fn recover_missing_plane_normals_marks_zero_thickness_fallback_inferred() {
        let mut brep = Vec::new();
        // One 00 33 32 plane record with target=7 at +14, 10 f32 bounds, sign=+1:
        // tag=7 (3B), 0x00, 0x00, len=0x0002 (2B BE), 00 33 32 (3B) -> marker_pos=5, +3 = 8: 10 f32s + 1B sign
        let mut rec = vec![7, 0, 0, 0, 2, 0x00, 0x33, 0x32];
        // Wait: standard_face_bounds reads marker + 3 for plane; let's verify with StandardSurfaceRecord::Analytic directly
        // by crafting bounds for a pocket floor at z=5 (part center z=5 -> sign +1):
        for v in [0.0_f32, 0.0, 5.0, 2.0, 2.0, 0.0, 0.0, 0.0, 5.0, 3.0] {
            rec.extend_from_slice(&v.to_le_bytes());
        }
        rec.push(0x01);
        brep.extend_from_slice(&rec);
        let surface_records = [StandardSurfaceRecord::Analytic(
            crate::families::standard::records::SurfacePrefix {
                pos: 5,
                target: 7,
                kind: AnalyticSurfaceKind::Plane,
            },
        )];
        let mut normals = HashMap::new();
        let mut inferred = HashSet::new();
        recover_missing_plane_normals(
            &[],
            &[],
            &[],
            &brep,
            &surface_records,
            &mut normals,
            &mut inferred,
        );
        assert!(normals.contains_key(&7));
        assert!(inferred.contains(&7));
    }

    #[test]
    fn offset_analytic_surface_shifts_along_exact_unit_normal() {
        use cadmpeg_ir::geometry::analytic::{
            ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface,
        };
        use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
        use cadmpeg_ir::math::Vector3;

        const TOL: f64 = 1.0e-9;
        let dist = 2.5;
        let origin = Point3::new(1.0, -2.0, 3.0);
        let z = Vector3::new(0.0, 0.0, 1.0);
        let x = Vector3::new(1.0, 0.0, 0.0);

        let plane =
            SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(origin, z, x).expect("plane"));
        let Some(SolvedSurfaceGeometry::Plane(off_plane)) =
            super::offset_analytic_surface(&plane, dist)
        else {
            panic!("plane offset");
        };
        assert!((off_plane.origin().get().z - (origin.z + dist)).abs() < TOL);

        let cyl = SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(origin, z, x, 10.0).expect("cylinder"),
        );
        let Some(SolvedSurfaceGeometry::Cylinder(off_cyl)) =
            super::offset_analytic_surface(&cyl, dist)
        else {
            panic!("cylinder offset");
        };
        assert!((off_cyl.radius().get() - 12.5).abs() < TOL);

        let sph = SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(origin, z, x, 10.0).expect("sphere"),
        );
        let Some(SolvedSurfaceGeometry::Sphere(off_sph)) =
            super::offset_analytic_surface(&sph, -dist)
        else {
            panic!("sphere offset");
        };
        assert!((off_sph.radius().get() - 7.5).abs() < TOL);

        let tor = SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(origin, z, x, 20.0, 5.0).expect("torus"),
        );
        let Some(SolvedSurfaceGeometry::Torus(off_tor)) =
            super::offset_analytic_surface(&tor, dist)
        else {
            panic!("torus offset");
        };
        assert!((off_tor.major_radius().get() - 20.0).abs() < TOL);
        assert!((off_tor.minor_radius().get() - 7.5).abs() < TOL);

        let half = std::f64::consts::FRAC_PI_6;
        let cone = SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(origin, z, x, 4.0, 1.0, half).expect("cone"),
        );
        let Some(SolvedSurfaceGeometry::Cone(off_cone)) =
            super::offset_analytic_surface(&cone, dist)
        else {
            panic!("cone offset");
        };
        assert!((off_cone.origin().get().z - (origin.z - dist / half.sin())).abs() < TOL);

        let ell_cone = SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(origin, z, x, 4.0, 1.5, half).expect("elliptical cone"),
        );
        assert!(super::offset_analytic_surface(&ell_cone, dist).is_none());
    }

    #[test]
    fn compact_0x16_decodes_shifted_single_span_and_multispan_polynomial_curves() {
        // Single-span degree-5 B_16 curve with shifted knots [10.0, 25.0] and terminal-span tail [0.0, 15.0].
        let mut payload = vec![0x15, 0x09, 0x0c];
        for k in [10.0_f64, 25.0] {
            payload.extend_from_slice(&k.to_le_bytes());
        }
        payload.push(0x01);
        for i in 0..6 {
            payload.extend_from_slice(&(f64::from(i) * 3.0).to_le_bytes());
            payload.extend_from_slice(&0.0_f64.to_le_bytes());
            payload.extend_from_slice(&5.0_f64.to_le_bytes());
        }
        payload.extend_from_slice(&[0x05, 0x05]);
        for v in [0.0_f64, 15.0, 1.0, 0.0] {
            payload.extend_from_slice(&v.to_le_bytes());
        }
        payload.extend_from_slice(&[0x00, 0x07]);
        let mut frame = vec![
            0xb2,
            0x03,
            0x16,
            u8::try_from(payload.len()).expect("payload length fits in u8"),
            0x05,
        ];
        frame.extend_from_slice(&payload);
        let records = crate::wire::records::consolidated_records(&frame);
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let curve = super::decode_compact_nurbs_curve(&frame, &[], &records[0], &mut refusal)
            .expect("decoded shifted B_16 curve");
        assert_eq!(curve.degree(), 5);
        assert_eq!(curve.control_points().len(), 6);
        assert!(refusal.take_notes().is_empty());

        // Multi-span degree-5 A_16 curve with 4 knots [0, 10, 20, 22] and terminal-span tail [0.0, 2.0].
        let mut a_payload = vec![0x15, 0x11, 0x0c];
        for k in [0.0_f64, 10.0, 20.0, 22.0] {
            a_payload.extend_from_slice(&k.to_le_bytes());
        }
        a_payload.push(0x01);
        for i in 0..12 {
            a_payload.extend_from_slice(&(f64::from(i)).to_le_bytes());
            a_payload.extend_from_slice(&(f64::from(i) * 0.5).to_le_bytes());
            a_payload.extend_from_slice(&0.0_f64.to_le_bytes());
        }
        a_payload.extend_from_slice(&[0x05, 0x0d]);
        for v in [0.0_f64, 2.0, 1.0, 0.0] {
            a_payload.extend_from_slice(&v.to_le_bytes());
        }
        a_payload.extend_from_slice(&[0x00, 0x07]);
        let mut a_frame = vec![0xa5, 0x03, 0x16];
        a_frame.extend_from_slice(
            &u32::try_from(a_payload.len())
                .expect("payload length fits in u32")
                .to_le_bytes(),
        );
        a_frame.push(0x05);
        a_frame.extend_from_slice(&a_payload);
        let a_records = crate::wire::records::consolidated_records(&a_frame);
        let a_curve = super::decode_compact_nurbs_curve(&a_frame, &[], &a_records[0], &mut refusal)
            .expect("decoded multi-span A_16 curve");
        assert_eq!(a_curve.degree(), 5);
        assert_eq!(a_curve.control_points().len(), 12);
        assert!(refusal.take_notes().is_empty());
    }

    #[test]
    fn uncompressed_axis_mask_plane_decodes_full_and_elided_zero_axes() {
        const TOL: f64 = 1.0e-12;
        // Full 73-byte plane (mask 0xc0): u=(1,0,0), v=(0,1,0) -> normal +Z.
        let mut full = Vec::new();
        for v in [10.0_f64, 20.0, 30.0] {
            full.extend_from_slice(&v.to_le_bytes());
        }
        full.push(0xc0);
        for v in [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0] {
            full.extend_from_slice(&v.to_le_bytes());
        }
        let plane = super::decode_uncompressed_axis_mask_plane(&full).expect("73-byte plane");
        assert!(plane.origin().get().distance(Point3::new(10.0, 20.0, 30.0)) < TOL);
        assert!((plane.frame().axis().as_raw().z - 1.0).abs() < TOL);

        // Elided 49-byte plane (mask 0xf1: ux, vy, vz omitted): u=(0, 0.6, -0.8), v=(-1, 0, 0).
        let mut elided = Vec::new();
        for v in [1.0_f64, 2.0, 3.0] {
            elided.extend_from_slice(&v.to_le_bytes());
        }
        elided.push(0xf1);
        for v in [0.6_f64, -0.8, -1.0] {
            elided.extend_from_slice(&v.to_le_bytes());
        }
        let plane2 = super::decode_uncompressed_axis_mask_plane(&elided).expect("49-byte plane");
        let n = plane2.frame().axis().as_raw();
        assert!(n.x.abs() < TOL);
        assert!((n.y - 0.8).abs() < TOL);
        assert!((n.z - 0.6).abs() < TOL);

        // Bounded 105-byte plane (mask 0x40: all 6 axis components + 4 UV bounds).
        let mut bounded = full.clone();
        bounded[24] = 0x40;
        for b in [0.0_f64, 100.0, 0.0, 50.0] {
            bounded.extend_from_slice(&b.to_le_bytes());
        }
        assert_eq!(bounded.len(), 105);
        let plane3 = super::decode_uncompressed_axis_mask_plane(&bounded).expect("105-byte plane");
        assert!(
            plane3
                .origin()
                .get()
                .distance(Point3::new(10.0, 20.0, 30.0))
                < TOL
        );
        assert!((plane3.frame().axis().as_raw().z - 1.0).abs() < TOL);
    }

    #[test]
    fn u32_a34_decodes_polynomial_rational_and_explicit_multiplicity_surfaces() {
        // Build a degree (1, 1) rational 2x2 u32le A_34 surface with explicit V multiplicities.
        let mut payload = Vec::new();
        // U axis: deg=1, distinct=2, marker=0x04, knots=[0.0, 10.0], mult_mode=0x01
        payload.extend_from_slice(&1_u32.to_le_bytes());
        payload.extend_from_slice(&2_u32.to_le_bytes());
        payload.push(0x04);
        for k in [0.0_f64, 10.0] {
            payload.extend_from_slice(&k.to_le_bytes());
        }
        payload.push(0x01);
        // V axis: deg=1, distinct=2, marker=0x00 + flag 2, knots=[0.0, 5.0], mult_mode=0x00, mults=[2, 2]
        payload.extend_from_slice(&1_u32.to_le_bytes());
        payload.extend_from_slice(&2_u32.to_le_bytes());
        payload.push(0x00);
        payload.extend_from_slice(&2_u32.to_le_bytes());
        for k in [0.0_f64, 5.0] {
            payload.extend_from_slice(&k.to_le_bytes());
        }
        payload.push(0x00);
        payload.extend_from_slice(&2_u32.to_le_bytes());
        payload.extend_from_slice(&2_u32.to_le_bytes());
        // Mode: rational [1, 0]
        payload.extend_from_slice(&[0x01, 0x00]);
        for p in [
            [0.0_f64, 0.0, 0.0],
            [0.0, 5.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 5.0, 1.0],
        ] {
            for c in p {
                payload.extend_from_slice(&c.to_le_bytes());
            }
        }
        for w in [1.0_f64, 1.0, 1.0, 1.0] {
            payload.extend_from_slice(&w.to_le_bytes());
        }
        // 152-byte tail: [1,1,1,1] u16 + [0,10,0,5,1,0,1,0] f64 + 76 zero bytes + fe ff fe ff
        for h in [1_u16, 1, 1, 1] {
            payload.extend_from_slice(&h.to_le_bytes());
        }
        for v in [0.0_f64, 10.0, 0.0, 5.0, 1.0, 0.0, 1.0, 0.0] {
            payload.extend_from_slice(&v.to_le_bytes());
        }
        payload.extend_from_slice(&[0x00; 76]);
        payload.extend_from_slice(&[0xfe, 0xff, 0xfe, 0xff]);

        let mut frame = vec![0xa5, 0x03, 0x34];
        frame.extend_from_slice(
            &u32::try_from(payload.len())
                .expect("payload length fits in u32")
                .to_le_bytes(),
        );
        frame.push(0x05);
        frame.extend_from_slice(&payload);
        let records = crate::wire::records::consolidated_records(&frame);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&frame, &arena, &policy)
                .expect("test context");
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let surf = super::decode_u32_nurbs_surface(&ctx, &frame, &[], &records[0], &mut refusal)
            .expect("no resource error")
            .expect("decoded u32le A_34 surface");
        assert_eq!(surf.u_degree(), 1);
        assert_eq!(surf.v_degree(), 1);
        assert_eq!(surf.u_count(), 2);
        assert_eq!(surf.v_count(), 2);
        assert!(refusal.take_notes().is_empty());

        // Sub-domain parameters [2, 8, 0, 5] on [0, 10] x [0, 5] knots keep the surface and emit loss.
        let sub_start = payload.len() - 152 + 8;
        let mut sub_payload = payload.clone();
        for (idx, val) in [2.0_f64, 8.0, 0.0, 5.0].into_iter().enumerate() {
            sub_payload[sub_start + idx * 8..sub_start + (idx + 1) * 8]
                .copy_from_slice(&val.to_le_bytes());
        }
        let mut sub_frame = vec![0xa5, 0x03, 0x34];
        sub_frame.extend_from_slice(
            &u32::try_from(sub_payload.len())
                .expect("payload length fits in u32")
                .to_le_bytes(),
        );
        sub_frame.push(0x05);
        sub_frame.extend_from_slice(&sub_payload);
        let sub_records = crate::wire::records::consolidated_records(&sub_frame);
        let mut sub_refusal = crate::nurbs::LaneRefusals::new();
        let sub_surf = super::decode_u32_nurbs_surface(
            &ctx,
            &sub_frame,
            &[],
            &sub_records[0],
            &mut sub_refusal,
        )
        .expect("no resource error")
        .expect("sub-domain u32le A_34 surface is retained");
        assert_eq!(sub_surf.u_degree(), 1);
        let expected_code = crate::loss::CatiaLossCode::GeometrySurfaceParametersNotTransferred
            .note("")
            .code;
        assert!(
            sub_refusal
                .take_notes()
                .iter()
                .any(|note| note.code == expected_code),
            "sub-domain parameters [2, 8, 0, 5] must charge surface-parameters-not-transferred"
        );
    }

    #[test]
    fn resolve_ref_owned_child_resolves_ordinal_when_header_token_is_not_0x05() {
        // Record 0 has address 1. Record 1 uses header_token 0x09 (increment 2 -> address 3).
        let bytes = [
            0xb2, 0x03, 0x5f, 0x01, 0x05, 0x00, // Record 0: addr 1
            0xb2, 0x03, 0x27, 0x01, 0x09,
            0x00, // Record 1: addr 3 (owned child ordinal 0 of Record 0)
        ];
        let records = crate::wire::records::consolidated_records(&bytes);
        assert_eq!(records.len(), 2);
        let journal = AllocationJournal::new(&records);
        assert_eq!(journal.address(0), Some(1));
        assert_eq!(journal.address(1), Some(3));
        let owned_ref = AllocationReference {
            value: 0,
            encoding: AllocationReferenceEncoding::OwnedChild,
        };
        let resolved = super::resolve_ref(&journal, 0, owned_ref)
            .expect("OwnedChild(0) resolves ordinal child across non-0x05 header_token");
        assert_eq!(resolved.class(), 0x27);
        assert_eq!(resolved.byte_offset(), 6);
    }

    #[test]
    fn u32_jet_pcurve_decodes_quintic_lanes_with_second_derivative_marker() {
        const TOL: f64 = 1.0e-12;
        let mut payload = vec![0x05]; // support_ref = BackwardDistance(1)
        payload.extend_from_slice(&5_u32.to_le_bytes());
        payload.extend_from_slice(&2_u32.to_le_bytes());
        payload.push(0x04);
        for k in [0.0_f64, 10.0] {
            payload.extend_from_slice(&k.to_le_bytes());
        }
        payload.push(0x01);
        payload.extend_from_slice(&2_u32.to_le_bytes());
        // 4 lanes: u, v, du, dv
        for v in [0.0_f64, 10.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0] {
            payload.extend_from_slice(&v.to_le_bytes());
        }
        // Second-derivative flag [0x01, 0x00] + 2 lanes: d2u, d2v
        payload.extend_from_slice(&[0x01, 0x00]);
        for v in [0.0_f64, 0.0, 0.0, 0.0] {
            payload.extend_from_slice(&v.to_le_bytes());
        }
        // Active range [0.0, 10.0] + fe ff
        for v in [0.0_f64, 10.0] {
            payload.extend_from_slice(&v.to_le_bytes());
        }
        payload.extend_from_slice(&[0xfe, 0xff]);
        let mut frame = vec![
            0xb2,
            0x03,
            0x20,
            u8::try_from(payload.len()).expect("payload length fits in u8"),
            0x05,
        ];
        frame.extend_from_slice(&payload);
        let records = crate::wire::records::consolidated_records(&frame);
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let (support_ref, _pcurve, range) =
            super::decode_u32_jet_pcurve_in_sources(&frame, &[], &records[0], &mut refusal)
                .expect("decoded u32le 0x20 quintic jet pcurve");
        assert_eq!(support_ref.value, 1);
        assert!((range[0] - 0.0).abs() < TOL);
        assert!((range[1] - 10.0).abs() < TOL);
        assert!(refusal.take_notes().is_empty());
    }
}
