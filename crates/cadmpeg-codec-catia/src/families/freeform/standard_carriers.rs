// SPDX-License-Identifier: Apache-2.0
//! Direct standard-face carrier decoding through the consolidated allocation journal.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationStorage;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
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
use cadmpeg_ir::units::FinitePoint3;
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
use crate::layout::b2_axis_mask_cylinder_header as axis_mask_cyl_hdr;
use crate::layout::b2_unbounded_bitmask_plane_header as unbounded_plane_hdr;
use crate::wire::bytes::{allocation_reference, AllocationReference, AllocationReferenceEncoding};
use crate::wire::records::{ConsolidatedFamily, ConsolidatedRecord, SourceExtent};

use super::rolling_ball_patch::{fit_edge_with_error_seeded, pcurve_seed_knots};
use super::weighted_plane::lift_plane_pcurve;
use super::{consolidated_jet_pcurve, ConsolidatedCarrierChart, RevolutionChart};

const PLANE_BOUNDS_TOLERANCE_MM: f64 = 0.05;
const ZERO_EXTENT_TOLERANCE_MM: f64 = 1.0e-5;
const NONZERO_EXTENT_MIN_MM: f64 = 1.0e-3;
const DIRECTRIX_FIT_TOLERANCE_MM: f64 = 0.0005;
const TERMINAL_SPAN_DOMAIN_TOLERANCE: f64 = 1.0e-6;
const IDENTITY_AFFINE_SCALE_TOLERANCE: f64 = 1.0e-12;
const MIN_REVOLUTION_SPAN_RAD: f64 = 1.0e-9;
const REVOLUTION_FULL_TURN_TOLERANCE_RAD: f64 = 1.0e-6;
const ISO_DOMAIN_TOLERANCE: f64 = 1.0e-9;
// resource-cap: MAX_ALIAS_DEPTH = 2
const MAX_ALIAS_DEPTH: usize = 8;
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
    journal: &AllocationJournal<'_>,
    brep: &[u8],
    surface_records: &[StandardSurfaceRecord],
    (normals, inferred_normals): (&mut HashMap<u32, FiniteVector<3>>, &mut HashSet<u32>),
) -> HashMap<u32, PlaneSurface> {
    let face_carriers = unique_5f_carriers(data, sources, records, journal).carriers;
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

    let mut journal_planes = HashMap::new();
    for (index, record) in surface_records.iter().enumerate() {
        let StandardSurfaceRecord::Analytic(prefix) = record else {
            continue;
        };
        if prefix.kind != AnalyticSurfaceKind::Plane {
            continue;
        }
        let bounds = parsed_bounds[index];
        if let Some(Some((_, carrier))) = face_carriers.get(&u64::from(prefix.target)) {
            if let Some(plane) =
                resolve_b2_plane(data, sources, journal, carrier, &b2_planes, &b2_offsets, 0)
            {
                let axis = *plane.frame().axis().as_raw();
                let bounds_ok = bounds.is_none_or(|b| {
                    let center = Point3::new(
                        b.sphere_center[0].get(),
                        b.sphere_center[1].get(),
                        b.sphere_center[2].get(),
                    );
                    center.vector_from(plane.origin().get()).dot(axis).abs()
                        <= PLANE_BOUNDS_TOLERANCE_MM
                });
                if bounds_ok {
                    journal_planes.insert(prefix.target, plane);
                    if let std::collections::hash_map::Entry::Vacant(entry) =
                        normals.entry(prefix.target)
                    {
                        if let Some(vector) = FiniteVector::new([axis.x, axis.y, axis.z]) {
                            entry.insert(vector);
                            continue;
                        }
                    }
                }
            }
        }
        if normals.contains_key(&prefix.target) {
            continue;
        }
        let Some(bounds) = bounds else {
            continue;
        };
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
    journal_planes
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
    pub journal: &'a AllocationJournal<'a>,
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
        journal,
        a5_carriers,
    } = source;
    if !ir.geometry.surfaces.iter().any(|surface| {
        matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None })
        )
    }) {
        return Ok(0);
    }
    let Unique5fCarriers {
        carriers: face_carriers,
        rejected_tags,
    } = unique_5f_carriers(data, sources, records, journal);
    if face_carriers.is_empty() && rejected_tags.is_empty() {
        return Ok(0);
    }

    let tables = CarrierTables::build(data, sources, records, a5_carriers, refusal);
    let resolver = tables.resolver(ctx, data, sources, journal);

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
        if rejected_tags.contains(&tag) {
            refusal.push_unresolved_5f_carrier(tag);
            continue;
        }
        let Some(carrier_slot) = face_carriers.get(&tag) else {
            continue;
        };
        let Some((face_index, carrier)) = carrier_slot else {
            refusal.push_unresolved_5f_carrier(tag);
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
    if bound > 0 && journal.backward_delta_count() > 0 {
        refusal.push_allocation_backward_delta_inferred(journal.backward_delta_count());
    }
    Ok(bound)
}

fn collect_compact_jets(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> HashMap<usize, crate::wire::records::ConsolidatedPcurve> {
    let mut compact_jets = HashMap::new();
    for family in [ConsolidatedFamily::A, ConsolidatedFamily::B] {
        for jet in crate::wire::records::family_pcurves_from_records(data, records, family) {
            compact_jets.insert(jet.pos, jet);
        }
    }
    for record in records {
        if record.class() == 0x20 && !compact_jets.contains_key(&record.byte_offset()) {
            if let Some(jet) = crate::wire::records::owned_pcurve_from_record(data, record)
                .filter(|jet| jet.tail.starts_with(&[0x07]))
            {
                compact_jets.insert(jet.pos, jet);
            }
        }
    }
    compact_jets
}

pub(super) struct CarrierTables<'a> {
    a5_by_pos: HashMap<usize, &'a NurbsSurface>,
    b2_planes: HashMap<usize, crate::families::b2::records::B2PlaneCarrier>,
    b2_cylinders: HashMap<usize, crate::families::b2::records::B2Cylinder>,
    b2_cones: HashMap<usize, crate::families::b2::records::B2Cone>,
    b2_spheres: HashMap<usize, crate::families::b2::records::B2Sphere>,
    b2_tori: HashMap<usize, crate::families::b2::records::B2Torus>,
    b2_nurbs_curves: HashMap<usize, NurbsCurve>,
    b2_offsets: HashMap<usize, crate::families::b2::records::B2OffsetSupport>,
    compact_jets: HashMap<usize, crate::wire::records::ConsolidatedPcurve>,
}

impl<'a> CarrierTables<'a> {
    pub(super) fn build(
        data: &'a [u8],
        _sources: &'a [Vec<SourceExtent>],
        records: &'a [ConsolidatedRecord],
        a5_carriers: &'a [FreeformSurface],
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Self {
        let a5_by_pos = a5_carriers
            .iter()
            .map(|surface| (surface.pos, &surface.geometry))
            .collect();
        let b2_planes = b2_plane_carriers_from_records(data, records)
            .into_iter()
            .map(|carrier| (carrier.pos, carrier))
            .collect();
        let b2_cylinders = b2_cylinders_from_records(data, records)
            .map(|cylinder| (cylinder.pos, cylinder))
            .collect();
        let mut b2_cones: HashMap<_, _> = b2_cones_from_records(data, records)
            .map(|cone| (cone.pos, cone))
            .collect();
        for (cone, _) in crate::families::b2::records::owned_cone_charts(data, records) {
            b2_cones.entry(cone.pos).or_insert(cone);
        }
        let b2_spheres = b2_spheres_from_records(data, records)
            .map(|sphere| (sphere.pos, sphere))
            .collect();
        let mut b2_tori: HashMap<_, _> = b2_tori_from_records(data, records)
            .map(|torus| (torus.pos, torus))
            .collect();
        for (torus, _) in crate::families::b2::records::owned_torus_charts(data, records) {
            b2_tori.entry(torus.pos).or_insert(torus);
        }
        let b2_nurbs_curves = b2_nurbs_curves_from_records(data, records, refusal)
            .into_iter()
            .map(|curve| (curve.pos, curve.geometry))
            .collect();
        let b2_offsets = b2_offset_supports_from_records(data, records)
            .into_iter()
            .map(|offset| (offset.pos, offset))
            .collect();
        let compact_jets = collect_compact_jets(data, records);
        Self {
            a5_by_pos,
            b2_planes,
            b2_cylinders,
            b2_cones,
            b2_spheres,
            b2_tori,
            b2_nurbs_curves,
            b2_offsets,
            compact_jets,
        }
    }

    pub(super) fn resolver(
        &'a self,
        ctx: &'a DecodeContext<'a>,
        data: &'a [u8],
        sources: &'a [Vec<SourceExtent>],
        journal: &'a AllocationJournal<'a>,
    ) -> CarrierResolver<'a> {
        CarrierResolver {
            ctx,
            data,
            sources,
            journal,
            a5_by_pos: &self.a5_by_pos,
            a5_multi_extent_cache: std::cell::RefCell::new(HashMap::new()),
            b2_planes: &self.b2_planes,
            b2_cylinders: &self.b2_cylinders,
            b2_cones: &self.b2_cones,
            b2_spheres: &self.b2_spheres,
            b2_tori: &self.b2_tori,
            b2_nurbs_curves: &self.b2_nurbs_curves,
            b2_offsets: &self.b2_offsets,
            compact_jets: &self.compact_jets,
        }
    }
}

#[derive(Default)]
pub(super) struct B2RevolutionMap {
    pub(super) by_pos: HashMap<usize, (NurbsSurface, RevolutionChart)>,
    pub(super) by_face_surface: HashMap<SurfaceId, RevolutionChart>,
}

pub(super) fn resolve_b2_revolutions(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    source: JournalCarrierSource<'_>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<B2RevolutionMap, CodecError> {
    let JournalCarrierSource {
        data,
        sources,
        records,
        journal,
        a5_carriers,
    } = source;
    if !records
        .iter()
        .any(|record| record.family() == ConsolidatedFamily::B && record.class() == 0x2d)
    {
        return Ok(B2RevolutionMap::default());
    }
    let tables = CarrierTables::build(data, sources, records, a5_carriers, refusal);
    let resolver = tables.resolver(ctx, data, sources, journal);
    let mut by_pos = HashMap::new();
    for record in records {
        if record.family() != ConsolidatedFamily::B || record.class() != 0x2d {
            continue;
        }
        let Some(carrier_index) = journal.index(record.source_index(), record.source_range().start)
        else {
            continue;
        };
        if let Some(decoded) = resolver.decode_revolution(carrier_index, record, refusal, 0)? {
            by_pos.insert(record.byte_offset(), decoded);
        }
    }
    let mut by_face_surface = HashMap::new();
    let Unique5fCarriers {
        carriers: face_carriers,
        ..
    } = unique_5f_carriers(data, sources, records, journal);
    if !face_carriers.is_empty() {
        for surface in &ir.geometry.surfaces {
            if !matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
            ) {
                continue;
            }
            let Some(tag) = source_carrier_tag(surface.source_object.as_ref()) else {
                continue;
            };
            let Some(Some((face_index, carrier))) = face_carriers.get(&tag) else {
                continue;
            };
            if let Some((_, ConsolidatedCarrierChart::Revolution(chart))) =
                resolver.resolve_surface_and_chart(*face_index, carrier, refusal, 0)?
            {
                by_face_surface.insert(surface.id.clone(), chart);
            }
        }
    }
    Ok(B2RevolutionMap {
        by_pos,
        by_face_surface,
    })
}

pub(super) fn unwrap_surface_alias_record<'a>(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    journal: &AllocationJournal<'a>,
    mut carrier_index: usize,
    mut carrier: &'a ConsolidatedRecord,
    mut depth: usize,
) -> Option<(usize, &'a ConsolidatedRecord, usize)> {
    loop {
        if depth > MAX_ALIAS_DEPTH {
            return None;
        }
        let inner_ref = match (carrier.family(), carrier.class()) {
            (ConsolidatedFamily::B, 0x2e) => {
                let payload = carrier.payload_bytes(data, sources)?;
                let mut at = usize::from(payload.first() == Some(&0x81));
                allocation_reference(&payload, &mut at)?
            }
            (ConsolidatedFamily::B, 0x37 | 0x3b) => {
                let payload = carrier.payload_bytes(data, sources)?;
                if payload.first() != Some(&0x85) {
                    return None;
                }
                let mut at = 1;
                allocation_reference(&payload, &mut at)?
            }
            (ConsolidatedFamily::B, 0x38) => {
                let payload = carrier.payload_bytes(data, sources)?;
                if payload.first() != Some(&0x81) {
                    return None;
                }
                let mut at = 1;
                allocation_reference(&payload, &mut at)?
            }
            _ => return Some((carrier_index, carrier, depth)),
        };
        let inner = resolve_ref(journal, carrier_index, inner_ref)?;
        let next_index = journal.index(inner.source_index(), inner.source_range().start)?;
        carrier = inner;
        carrier_index = next_index;
        depth += 1;
    }
}

pub(super) struct CarrierResolver<'a> {
    ctx: &'a DecodeContext<'a>,
    data: &'a [u8],
    sources: &'a [Vec<SourceExtent>],
    journal: &'a AllocationJournal<'a>,
    a5_by_pos: &'a HashMap<usize, &'a NurbsSurface>,
    a5_multi_extent_cache: std::cell::RefCell<HashMap<usize, Option<NurbsSurface>>>,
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
                self.resolve_journal_surface(carrier_index, inner, refusal, depth + 1)
            }
            (ConsolidatedFamily::B, 0x37 | 0x3b) => {
                let Some(payload) = carrier.payload_bytes(self.data, self.sources) else {
                    return Ok(None);
                };
                if payload.first() != Some(&0x85) {
                    return Ok(None);
                }
                let mut at = 1;
                let Some(inner_ref) = allocation_reference(&payload, &mut at) else {
                    return Ok(None);
                };
                let Some(inner) = resolve_ref(self.journal, carrier_index, inner_ref) else {
                    return Ok(None);
                };
                self.resolve_journal_surface(carrier_index, inner, refusal, depth + 1)
            }
            (ConsolidatedFamily::B, 0x38) => {
                let Some(payload) = carrier.payload_bytes(self.data, self.sources) else {
                    return Ok(None);
                };
                if payload.first() != Some(&0x81) {
                    return Ok(None);
                }
                let mut at = 1;
                let Some(inner_ref) = allocation_reference(&payload, &mut at) else {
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

    #[inline(never)]
    pub(super) fn resolve_surface_and_chart(
        &self,
        _origin_index: usize,
        carrier: &'a ConsolidatedRecord,
        refusal: &mut crate::nurbs::LaneRefusals,
        depth: usize,
    ) -> Result<Option<(SolvedSurfaceGeometry, ConsolidatedCarrierChart<'a>)>, CodecError> {
        let Some(start_index) = self
            .journal
            .index(carrier.source_index(), carrier.source_range().start)
        else {
            return Ok(None);
        };
        let Some((carrier_index, carrier, depth)) = unwrap_surface_alias_record(
            self.data,
            self.sources,
            self.journal,
            start_index,
            carrier,
            depth,
        ) else {
            return Ok(None);
        };
        match (carrier.family(), carrier.class()) {
            (ConsolidatedFamily::A, 0x32) => {
                Ok(
                    decode_rolling_ball_surface(self.data, self.sources, carrier).map(|surf| {
                        (
                            SolvedSurfaceGeometry::Nurbs(surf),
                            ConsolidatedCarrierChart::Identity,
                        )
                    }),
                )
            }
            (ConsolidatedFamily::A, 0x34) => {
                if let Some(surface) = self.a5_by_pos.get(&carrier.byte_offset()) {
                    return Ok(Some((
                        SolvedSurfaceGeometry::Nurbs((*surface).clone()),
                        ConsolidatedCarrierChart::Identity,
                    )));
                }
                let pos = carrier.byte_offset();
                if let Some(cached) = self.a5_multi_extent_cache.borrow().get(&pos) {
                    return Ok(cached.clone().map(|surface| {
                        (
                            SolvedSurfaceGeometry::Nurbs(surface),
                            ConsolidatedCarrierChart::Identity,
                        )
                    }));
                }
                let decoded =
                    match crate::families::a5a8::records::a5_surface_from_record_in_sources(
                        self.data,
                        self.sources,
                        carrier,
                        refusal,
                    )
                    .ok()
                    .flatten()
                    .map(|surface| surface.geometry)
                    {
                        Some(nurbs) => Some(nurbs),
                        None => decode_u32_nurbs_surface(
                            self.ctx,
                            self.data,
                            self.sources,
                            carrier,
                            refusal,
                        )?,
                    };
                self.a5_multi_extent_cache
                    .borrow_mut()
                    .insert(pos, decoded.clone());
                Ok(decoded.map(|surface| {
                    (
                        SolvedSurfaceGeometry::Nurbs(surface),
                        ConsolidatedCarrierChart::Identity,
                    )
                }))
            }
            // The 48-byte `a5 03 39` tail is unsettled; do not bind guide records as surfaces.
            (ConsolidatedFamily::A, 0x39) => Ok(None),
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
            (ConsolidatedFamily::B, 0x28) => {
                let cyl = self
                    .b2_cylinders
                    .get(&carrier.byte_offset())
                    .and_then(|cylinder| match cylinder.surface_geometry() {
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cyl)) => Some(cyl),
                        _ => None,
                    })
                    .or_else(|| {
                        let payload = carrier.payload_bytes(self.data, self.sources)?;
                        decode_axis_mask_cylinder(&payload)
                    });
                Ok(cyl.map(|cyl| {
                    (
                        SolvedSurfaceGeometry::Cylinder(cyl),
                        ConsolidatedCarrierChart::Cylinder {
                            radius: cyl.radius().get(),
                        },
                    )
                }))
            }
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
            (ConsolidatedFamily::B, 0x2d) => Ok(self
                .decode_revolution(carrier_index, carrier, refusal, depth + 1)?
                .map(|(surf, chart)| {
                    (
                        SolvedSurfaceGeometry::Nurbs(surf),
                        ConsolidatedCarrierChart::Revolution(chart),
                    )
                })),
            (ConsolidatedFamily::B, 0x30 | 0x31) => {
                if let Some(payload) = carrier.payload_bytes(self.data, self.sources) {
                    if payload.first() == Some(&0x82) {
                        let mut at = 1;
                        if let Some(target_ref) = allocation_reference(&payload, &mut at) {
                            if let Some(target) =
                                resolve_ref(self.journal, carrier_index, target_ref)
                            {
                                if let Some(solved) = self.resolve_surface_and_chart(
                                    carrier_index,
                                    target,
                                    refusal,
                                    depth + 1,
                                )? {
                                    return Ok(Some(solved));
                                }
                            }
                        }
                    }
                }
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
            (ConsolidatedFamily::B, 0x39) => Ok(carrier
                .payload_bytes(self.data, self.sources)
                .and_then(|payload| {
                    decode_bitmask_plane(&payload)
                        .or_else(|| decode_uncompressed_axis_mask_plane(&payload))
                })
                .map(|plane| {
                    (
                        SolvedSurfaceGeometry::Plane(plane),
                        ConsolidatedCarrierChart::Identity,
                    )
                })),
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

    #[inline(never)]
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
                let Some(parsed) = parse_offset_tail(&payload, at) else {
                    return Ok(None);
                };
                parsed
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

    #[inline(never)]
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
        let mut at = usize::from(payload.first() == Some(&0x81));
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
        if scale.to_bits() != 1.0_f64.to_bits() || offset.to_bits() != 0.0_f64.to_bits() {
            return Ok(None);
        }
        let Some(v_bounds) = IncreasingParameterInterval::new([v_lim0, v_lim1])
            .map(IncreasingParameterInterval::endpoints)
        else {
            return Ok(None);
        };
        let Some(tail) = view.take(view.remaining()) else {
            return Ok(None);
        };
        if !matches!(tail, [0x05, 0x05] | [0x01 | 0x05, 0x29]) {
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
            let Some(range) = (match parse_24_range(dslice) {
                Parsed24Range::Explicit(range) => Some(Some(range)),
                Parsed24Range::Absent => Some(None),
                Parsed24Range::Invalid => None,
            }) else {
                return Ok(None);
            };
            if let Some(r) = range {
                let tol = 64.0
                    * f64::EPSILON
                    * 1.0_f64
                        .max(r[0].abs())
                        .max(r[1].abs())
                        .max(v_bounds[0].abs())
                        .max(v_bounds[1].abs());
                if v_bounds[0] < r[0] - tol || v_bounds[1] > r[1] + tol {
                    return Ok(None);
                }
            }
            let Some(target) = resolve_ref(self.journal, directrix_index, cref) else {
                return Ok(None);
            };
            let Some(target_index) = self
                .journal
                .index(target.source_index(), target.source_range().start)
            else {
                return Ok(None);
            };
            (target, target_index, Some(v_bounds))
        } else {
            (directrix_record, directrix_index, Some(v_bounds))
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

    #[inline(never)]
    fn decode_revolution(
        &self,
        carrier_index: usize,
        carrier: &'a ConsolidatedRecord,
        refusal: &mut crate::nurbs::LaneRefusals,
        depth: usize,
    ) -> Result<Option<(NurbsSurface, RevolutionChart)>, CodecError> {
        let Some(payload) = carrier.payload_bytes(self.data, self.sources) else {
            return Ok(None);
        };
        let mut at = 0;
        let Some(profile_ref) = allocation_reference(&payload, &mut at) else {
            return Ok(None);
        };
        let Some(slice) = payload.get(at..) else {
            return Ok(None);
        };
        let mut view = View::over_retained(slice);
        let (Some(ox), Some(oy), Some(oz)) = (view.f64_le(), view.f64_le(), view.f64_le()) else {
            return Ok(None);
        };
        let origin = Point3::new(ox, oy, oz);
        if !origin.x.is_finite() || !origin.y.is_finite() || !origin.z.is_finite() {
            return Ok(None);
        }
        let (Some(dxx), Some(dxy), Some(dxz)) = (view.f64_le(), view.f64_le(), view.f64_le())
        else {
            return Ok(None);
        };
        let Some(dir_x) = ExactUnitVector3::new([dxx, dxy, dxz]) else {
            return Ok(None);
        };
        let (Some(dyx), Some(dyy), Some(dyz)) = (view.f64_le(), view.f64_le(), view.f64_le())
        else {
            return Ok(None);
        };
        let Some(dir_y) = ExactUnitVector3::new([dyx, dyy, dyz]) else {
            return Ok(None);
        };
        let (Some(ax), Some(ay), Some(az)) = (view.f64_le(), view.f64_le(), view.f64_le()) else {
            return Ok(None);
        };
        let Some(axis) = ExactUnitVector3::new([ax, ay, az]) else {
            return Ok(None);
        };
        if crate::checked::UnitFrame3::right_handed(dir_x, dir_y, axis).is_none() {
            return Ok(None);
        }
        let (Some(ang_lo), Some(ang_hi), Some(prof_lo), Some(prof_hi)) =
            (view.f64_le(), view.f64_le(), view.f64_le(), view.f64_le())
        else {
            return Ok(None);
        };
        let Some(ang_bounds) = IncreasingParameterInterval::new([ang_lo, ang_hi])
            .map(IncreasingParameterInterval::endpoints)
        else {
            return Ok(None);
        };
        let Some(prof_bounds) = IncreasingParameterInterval::new([prof_lo, prof_hi])
            .map(IncreasingParameterInterval::endpoints)
        else {
            return Ok(None);
        };
        // Compact form uses [0x05, 0x05] + 4 f64 + 0x01 + f64 (43 bytes);
        // uncompressed form uses [1u32, 1u32] + 4 f64 + u32 + f64 (52 bytes).
        let (angular_scale, mean_angle) = if view.remaining() == 43 {
            if view.take(2) != Some(&[0x05, 0x05][..]) {
                return Ok(None);
            }
            let (Some(scale), Some(s1), Some(s2), Some(off)) =
                (view.f64_le(), view.f64_le(), view.f64_le(), view.f64_le())
            else {
                return Ok(None);
            };
            if s1.to_bits() != 1.0_f64.to_bits()
                || s2.to_bits() != 1.0_f64.to_bits()
                || off.to_bits() != 0.0_f64.to_bits()
                || view.u8() != Some(0x01)
            {
                return Ok(None);
            }
            let Some(mean) = view.f64_le() else {
                return Ok(None);
            };
            (scale, mean)
        } else if view.remaining() == 52 {
            let (Some(c0), Some(c1)) = (view.u32_le(), view.u32_le()) else {
                return Ok(None);
            };
            if c0 != 1 || c1 != 1 {
                return Ok(None);
            }
            let (Some(scale), Some(s1), Some(s2), Some(off), Some(flag)) = (
                view.f64_le(),
                view.f64_le(),
                view.f64_le(),
                view.f64_le(),
                view.u32_le(),
            ) else {
                return Ok(None);
            };
            if s1.to_bits() != 1.0_f64.to_bits()
                || s2.to_bits() != 1.0_f64.to_bits()
                || off.to_bits() != 0.0_f64.to_bits()
                || flag > 1
            {
                return Ok(None);
            }
            let Some(mean) = view.f64_le() else {
                return Ok(None);
            };
            (scale, mean)
        } else {
            return Ok(None);
        };
        if !angular_scale.is_finite() || angular_scale <= 0.0 || !mean_angle.is_finite() {
            return Ok(None);
        }
        let angle_lo = ang_bounds[0] / angular_scale;
        let angle_hi = ang_bounds[1] / angular_scale;
        let angle_span = angle_hi - angle_lo;
        if !angle_span.is_finite()
            || angle_span <= MIN_REVOLUTION_SPAN_RAD
            || angle_span > std::f64::consts::TAU + REVOLUTION_FULL_TURN_TOLERANCE_RAD
        {
            return Ok(None);
        }
        let Some(profile_record) = resolve_ref(self.journal, carrier_index, profile_ref) else {
            return Ok(None);
        };
        let Some(profile_index) = self.journal.index(
            profile_record.source_index(),
            profile_record.source_range().start,
        ) else {
            return Ok(None);
        };
        let Some((profile, _)) = self.decode_3d_curve(
            profile_index,
            profile_record,
            Some(prof_bounds),
            refusal,
            depth,
        )?
        else {
            return Ok(None);
        };
        Ok(revolve_nurbs_curve_with_chart(
            &profile,
            origin,
            UnitVector3::from(axis),
            [0.0, angle_span],
            ang_bounds,
        ))
    }

    #[inline(never)]
    pub(super) fn decode_3d_curve(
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
                        let range = match parse_24_range(dslice) {
                            Parsed24Range::Explicit(range) => Some(range),
                            Parsed24Range::Absent => None,
                            Parsed24Range::Invalid => return Ok(None),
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
                    Some(0x82) => Ok(None),
                    _ => Ok(None),
                }
            }
            (ConsolidatedFamily::B, 0x0f) => {
                let Some(payload) = record.payload_bytes(self.data, self.sources) else {
                    return Ok(None);
                };
                Ok(decode_b2_spatial_circle_arc(&payload, explicit_range)
                    .map(|curve| (curve, None)))
            }
            (ConsolidatedFamily::A | ConsolidatedFamily::B, 0x16) => {
                let curve = if let Some(cached) = self.b2_nurbs_curves.get(&record.byte_offset()) {
                    Some(cached.clone())
                } else if let Some(compact) =
                    decode_compact_nurbs_curve(self.data, self.sources, record, refusal)
                {
                    Some(compact)
                } else {
                    decode_u32_nurbs_curve(self.ctx, self.data, self.sources, record, refusal)?
                };
                let Some(curve) = curve else {
                    return Ok(None);
                };
                Ok(apply_explicit_range_to_3d_curve(curve, explicit_range))
            }
            (ConsolidatedFamily::A | ConsolidatedFamily::B, 0x21) => {
                let Some(payload) = record.payload_bytes(self.data, self.sources) else {
                    return Ok(None);
                };
                let Some((support_ref, pcurve_nurbs, range)) =
                    decode_u32_bspline_pcurve_payload(&payload)
                        .or_else(|| decode_compact_bspline_pcurve_payload(&payload))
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
                    let support_record = record
                        .payload_bytes(self.data, self.sources)
                        .and_then(|payload| {
                            let mut at = 0;
                            allocation_reference(&payload, &mut at)
                        })
                        .and_then(|sref| resolve_ref(self.journal, curve_index, sref))
                        .or_else(|| {
                            self.journal
                                .resolve_weighted_distance(curve_index, jet.support_id)
                        });
                    let Some(support_record) = support_record else {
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
                    let (jet_chart, lift_chart) =
                        if matches!(support_chart, ConsolidatedCarrierChart::Revolution(_)) {
                            (&ConsolidatedCarrierChart::Identity, &support_chart)
                        } else {
                            (&support_chart, &ConsolidatedCarrierChart::Identity)
                        };
                    let Some(pcurve) = consolidated_jet_pcurve(jet, jet_chart, refusal) else {
                        return Ok(None);
                    };
                    let range = explicit_range.unwrap_or(jet.range.endpoints());
                    Ok(lift_pcurve_with_chart_to_3d(
                        &pcurve,
                        &support_geom,
                        lift_chart,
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
                let Some(payload) = record.payload_bytes(self.data, self.sources) else {
                    return Ok(None);
                };
                let mut at = 0;
                let Some(support_ref) = allocation_reference(&payload, &mut at) else {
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
                if let SolvedSurfaceGeometry::Nurbs(ref surface) = support_geom {
                    let allow_iso = match support_chart {
                        ConsolidatedCarrierChart::Identity => true,
                        ConsolidatedCarrierChart::Revolution(_) => uv0[1] == uv1[1],
                        _ => false,
                    };
                    if allow_iso {
                        let [cu0, cu1] = [support_chart.point(uv0), support_chart.point(uv1)];
                        if let Some(iso) = extract_isoparametric_nurbs_curve(surface, cu0, cu1) {
                            return Ok(Some((iso, None)));
                        }
                    }
                }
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

enum Parsed24Range {
    Explicit([f64; 2]),
    Absent,
    Invalid,
}

fn parse_24_range(dslice: &[u8]) -> Parsed24Range {
    let mut dview = View::over_retained(dslice);
    match dview.u8() {
        Some(0x0f) => {
            if dview.remaining() == 1 {
                if dview.u8() == Some(0x87) {
                    Parsed24Range::Absent
                } else {
                    Parsed24Range::Invalid
                }
            } else if dview.remaining() == 9 {
                if dview.u8() != Some(0x85) {
                    return Parsed24Range::Invalid;
                }
                let Some(hi) = dview.f64_le() else {
                    return Parsed24Range::Invalid;
                };
                match IncreasingParameterInterval::new([0.0, hi]) {
                    Some(interval) => Parsed24Range::Explicit(interval.endpoints()),
                    None => Parsed24Range::Invalid,
                }
            } else {
                if dview.remaining() == 17 && dview.u8() != Some(0x84) {
                    return Parsed24Range::Invalid;
                }
                let (Some(lo), Some(hi)) = (dview.f64_le(), dview.f64_le()) else {
                    return Parsed24Range::Invalid;
                };
                if !dview.is_empty() {
                    return Parsed24Range::Invalid;
                }
                match IncreasingParameterInterval::new([lo, hi]) {
                    Some(interval) => Parsed24Range::Explicit(interval.endpoints()),
                    None => Parsed24Range::Invalid,
                }
            }
        }
        Some(_) => Parsed24Range::Absent,
        None => Parsed24Range::Invalid,
    }
}

fn apply_explicit_range_to_3d_curve(
    curve: NurbsCurve,
    explicit_range: Option<[f64; 2]>,
) -> Option<(NurbsCurve, Option<f64>)> {
    let Some([lo, hi]) = explicit_range else {
        return Some((curve, None));
    };
    let k0 = *curve.knots().first()?;
    let k1 = *curve.knots().last()?;
    let tol = 64.0
        * f64::EPSILON
        * 1.0_f64
            .max(k0.abs())
            .max(k1.abs())
            .max(lo.abs())
            .max(hi.abs());
    if lo < k0 - tol || hi > k1 + tol {
        return None;
    }
    if (lo - k0).abs() <= tol && (hi - k1).abs() <= tol {
        return Some((curve, None));
    }
    let trimmed = fit_edge_with_error_seeded(
        [lo, hi],
        &[],
        |t| {
            let point = eval::decode::curve_point(
                EvaluationAdmission::Standard,
                &CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve.clone())),
                t,
            )
            .ok()?
            .get();
            Some([point.x, point.y, point.z])
        },
        DIRECTRIX_FIT_TOLERANCE_MM,
    )?;
    Some((trimmed, Some(DIRECTRIX_FIT_TOLERANCE_MM)))
}

/// Decode a 112-byte `(Family::B, 0x0f)` spatial circular arc carrier into an
/// exact rational degree-2 `NurbsCurve` over its arc-length interval.
fn decode_b2_spatial_circle_arc(
    payload: &[u8],
    explicit_range: Option<[f64; 2]>,
) -> Option<NurbsCurve> {
    if payload.len() != 14 * std::mem::size_of::<f64>() {
        return None;
    }
    let values = crate::wire::bytes::read_f64_array::<14>(payload, 0)?;
    let center = Point3::new(values[0].get(), values[1].get(), values[2].get());
    let raw = values.map(cadmpeg_ir::scalar::FiniteReal::get);
    if raw[12].to_bits() != 1.0_f64.to_bits() {
        return None;
    }
    let dir_x = UnitVector3::from(ExactUnitVector3::new([raw[3], raw[4], raw[5]])?);
    let dir_y = UnitVector3::from(ExactUnitVector3::new([raw[6], raw[7], raw[8]])?);
    let frame = OrthonormalFrame3::completing(dir_x, dir_y)?;
    let radius = cadmpeg_ir::scalar::PositiveLength::new(raw[9])?.get();
    let stored_range = IncreasingParameterInterval::new([raw[10], raw[11]])?.endpoints();
    let [t0, t1] = explicit_range.unwrap_or(stored_range);
    let [t0, t1] = IncreasingParameterInterval::new([t0, t1])?.endpoints();
    let theta0 = t0 / radius;
    let theta1 = t1 / radius;
    let span = theta1 - theta0;
    if !theta0.is_finite()
        || !theta1.is_finite()
        || !span.is_finite()
        || span <= MIN_REVOLUTION_SPAN_RAD
        || span > std::f64::consts::TAU + REVOLUTION_FULL_TURN_TOLERANCE_RAD
    {
        return None;
    }
    let segments = if span <= std::f64::consts::FRAC_PI_2 {
        1usize
    } else if span <= std::f64::consts::PI {
        2usize
    } else if span <= 1.5 * std::f64::consts::PI {
        3usize
    } else {
        4usize
    };
    let seg_count_f = match segments {
        1 => 1.0,
        2 => 2.0,
        3 => 3.0,
        _ => 4.0,
    };
    let seg_angle = span / seg_count_f;
    let half = 0.5 * seg_angle;
    let cos_half = half.cos();
    if !cos_half.is_finite() || cos_half <= 0.1 {
        return None;
    }
    let inv_cos = 1.0 / cos_half;

    let seg_param = (t1 - t0) / seg_count_f;
    let mut knots = Vec::with_capacity(2 * segments + 4);
    knots.extend_from_slice(&[t0, t0, t0]);
    for seg in 1..segments {
        let seg_f = match seg {
            1 => 1.0,
            2 => 2.0,
            _ => 3.0,
        };
        let knot = t0 + seg_f * seg_param;
        knots.push(knot);
        knots.push(knot);
    }
    knots.extend_from_slice(&[t1, t1, t1]);

    let ux = *frame.reference().as_raw();
    let uy = *frame.binormal().as_raw();
    let count = 2 * segments + 1;
    let mut control_points = Vec::with_capacity(count);
    let mut weights = Vec::with_capacity(count);
    for col in 0..count {
        let half_steps = cadmpeg_core::convert::f64_from_index(col)?;
        let theta = theta0 + half_steps * half;
        let (s, c) = theta.sin_cos();
        let radial = ux.scale(c) + uy.scale(s);
        let is_mid = col % 2 == 1;
        let scale = if is_mid { radius * inv_cos } else { radius };
        control_points.push(center.translated(radial, scale));
        weights.push(if is_mid { cos_half } else { 1.0 });
    }
    NurbsCurve::from_lanes(2, knots, control_points, Some(weights), false).ok()
}

/// Evaluate a 1D homogeneous B-spline curve at parameter `param` via de Boor's algorithm.
fn de_boor_eval_homog(
    degree: usize,
    knots: &[f64],
    poles: &[[f64; 4]],
    param: f64,
) -> Option<[f64; 4]> {
    let pole_count = poles.len();
    if pole_count <= degree
        || knots.len() != pole_count.checked_add(degree)?.checked_add(1)?
        || !param.is_finite()
    {
        return None;
    }
    let dom_lo = knots[degree];
    let dom_hi = knots[pole_count];
    if dom_lo >= dom_hi {
        return None;
    }
    let scale = 1.0_f64.max(dom_lo.abs()).max(dom_hi.abs());
    let tol = ISO_DOMAIN_TOLERANCE * scale;
    if param < dom_lo - tol || param > dom_hi + tol {
        return None;
    }
    let clamped = param.clamp(dom_lo, dom_hi);
    if clamped == dom_lo && knots[0] == dom_lo {
        return Some(poles[0]);
    }
    if clamped == dom_hi && knots[pole_count + degree] == dom_hi {
        return Some(poles[pole_count - 1]);
    }
    let mut span =
        (degree..pole_count).find(|&idx| knots[idx] <= clamped && clamped < knots[idx + 1])?;
    if span < degree {
        span = degree;
    }
    let mut work: Vec<[f64; 4]> = poles[span - degree..=span].to_vec();
    for level in 1..=degree {
        for idx in (level..=degree).rev() {
            let knot_idx = span - degree + idx;
            let denom = knots[knot_idx + degree + 1 - level] - knots[knot_idx];
            let alpha = if denom.abs() > 0.0 {
                (clamped - knots[knot_idx]) / denom
            } else {
                0.0
            };
            let prev = work[idx - 1];
            for (dst, src) in work[idx].iter_mut().zip(prev) {
                *dst = (1.0 - alpha) * src + alpha * *dst;
            }
        }
    }
    Some(work[degree])
}

/// Insert one copy of knot `t` into a clamped homogeneous B-spline curve (Boehm's algorithm).
fn insert_knot_homog(
    degree: usize,
    knots: &mut Vec<f64>,
    poles: &mut Vec<[f64; 4]>,
    t: f64,
) -> Option<()> {
    let n = poles.len();
    if n <= degree || knots.len() != n.checked_add(degree)?.checked_add(1)? {
        return None;
    }
    let k = (degree..n).rfind(|&idx| knots[idx] <= t && t < knots[idx + 1])?;
    let mut new_poles = Vec::with_capacity(n + 1);
    for i in 0..=n {
        if i <= k - degree {
            new_poles.push(poles[i]);
        } else if i <= k {
            let denom = knots[i + degree] - knots[i];
            if denom <= 0.0 || !denom.is_finite() {
                return None;
            }
            let alpha = (t - knots[i]) / denom;
            let mut blended = [0.0_f64; 4];
            for c in 0..4 {
                blended[c] = (1.0 - alpha) * poles[i - 1][c] + alpha * poles[i][c];
            }
            new_poles.push(blended);
        } else {
            new_poles.push(poles[i - 1]);
        }
    }
    knots.insert(k + 1, t);
    *poles = new_poles;
    Some(())
}

/// Exactly trim a clamped homogeneous B-spline curve to `[t_lo, t_hi]` via knot insertion.
fn trim_homog_bspline(
    degree: usize,
    mut knots: Vec<f64>,
    mut poles: Vec<[f64; 4]>,
    t_lo: f64,
    t_hi: f64,
) -> Option<(Vec<f64>, Vec<[f64; 4]>)> {
    let n = poles.len();
    if n <= degree
        || knots.len() != n.checked_add(degree)?.checked_add(1)?
        || !t_lo.is_finite()
        || !t_hi.is_finite()
        || t_lo >= t_hi
    {
        return None;
    }
    let dom_lo = knots[degree];
    let dom_hi = knots[n];
    if knots[0] != dom_lo || knots[n + degree] != dom_hi || dom_lo >= dom_hi {
        return None;
    }
    let scale = 1.0_f64.max(dom_lo.abs()).max(dom_hi.abs());
    let tol = ISO_DOMAIN_TOLERANCE * scale;
    if t_lo < dom_lo - tol || t_hi > dom_hi + tol {
        return None;
    }
    let mut t_lo = if (t_lo - dom_lo).abs() <= tol {
        dom_lo
    } else {
        t_lo
    };
    let mut t_hi = if (t_hi - dom_hi).abs() <= tol {
        dom_hi
    } else {
        t_hi
    };
    if t_lo >= t_hi {
        return None;
    }

    if t_lo > dom_lo {
        if let Some(&existing) = knots.iter().find(|&&k| (k - t_lo).abs() <= tol) {
            t_lo = existing;
        }
        if t_lo > dom_lo {
            let mut mult = knots.iter().filter(|&&k| k == t_lo).count();
            while mult < degree {
                insert_knot_homog(degree, &mut knots, &mut poles, t_lo)?;
                mult += 1;
            }
            let k_first = knots.iter().position(|&k| k == t_lo)?;
            let k_last = knots.iter().rposition(|&k| k == t_lo)?;
            if k_first == 0 || k_first > poles.len() {
                return None;
            }
            let mut new_knots = Vec::with_capacity(
                degree
                    .checked_add(1)?
                    .checked_add(knots.len().checked_sub(k_last + 1)?)?,
            );
            new_knots.extend(std::iter::repeat_n(t_lo, degree + 1));
            new_knots.extend_from_slice(&knots[k_last + 1..]);
            let new_poles = poles[k_first - 1..].to_vec();
            knots = new_knots;
            poles = new_poles;
        }
    }

    let cur_dom_hi = *knots.last()?;
    if t_hi < cur_dom_hi {
        if let Some(&existing) = knots.iter().find(|&&k| (k - t_hi).abs() <= tol) {
            t_hi = existing;
        }
        if t_hi < cur_dom_hi {
            let mut mult = knots.iter().filter(|&&k| k == t_hi).count();
            while mult < degree {
                insert_knot_homog(degree, &mut knots, &mut poles, t_hi)?;
                mult += 1;
            }
            let k_first = knots.iter().position(|&k| k == t_hi)?;
            if k_first <= degree || k_first > poles.len() {
                return None;
            }
            let mut new_knots = knots[..k_first].to_vec();
            new_knots.extend(std::iter::repeat_n(t_hi, degree + 1));
            let new_poles = poles[..k_first].to_vec();
            knots = new_knots;
            poles = new_poles;
        }
    }

    if poles.len() <= degree || knots.len() != poles.len() + degree + 1 {
        return None;
    }
    Some((knots, poles))
}

/// Extract an exact isoparametric `NurbsCurve` along an axis-aligned UV line
/// segment `[uv0, uv1]` on a tensor-product `NurbsSurface`.
fn extract_isoparametric_nurbs_curve(
    surface: &NurbsSurface,
    uv0: [f64; 2],
    uv1: [f64; 2],
) -> Option<NurbsCurve> {
    let constant_u = uv0[0].to_bits() == uv1[0].to_bits() && uv0[1] != uv1[1];
    let constant_v = uv0[1].to_bits() == uv1[1].to_bits() && uv0[0] != uv1[0];
    if !constant_u && !constant_v {
        return None;
    }
    let u_deg = usize::try_from(surface.u_degree()).ok()?;
    let v_deg = usize::try_from(surface.v_degree()).ok()?;
    let u_count = surface.u_count();
    let v_count = surface.v_count();
    let rational = matches!(surface.pole_grid(), NurbsPoleGrid::Rational { .. });

    let homog_at = |u: usize, v: usize| -> Option<[f64; 4]> {
        let pole = surface.pole(u, v)?.get();
        let weight = surface
            .weight(u, v)
            .map_or(1.0, cadmpeg_ir::scalar::NonZeroReal::get);
        Some([pole.x * weight, pole.y * weight, pole.z * weight, weight])
    };

    let (curve_degree, active_knots, raw_poles, start_param, end_param) = if constant_v {
        let v_fixed = uv0[1];
        let v_knots = surface.v_knots().as_slice();
        let mut iso_poles = Vec::with_capacity(u_count);
        for u in 0..u_count {
            let mut row = Vec::with_capacity(v_count);
            for v in 0..v_count {
                row.push(homog_at(u, v)?);
            }
            iso_poles.push(de_boor_eval_homog(v_deg, v_knots, &row, v_fixed)?);
        }
        (
            surface.u_degree(),
            surface.u_knots().as_slice().to_vec(),
            iso_poles,
            uv0[0],
            uv1[0],
        )
    } else {
        let u_fixed = uv0[0];
        let u_knots = surface.u_knots().as_slice();
        let mut iso_poles = Vec::with_capacity(v_count);
        for v in 0..v_count {
            let mut col = Vec::with_capacity(u_count);
            for u in 0..u_count {
                col.push(homog_at(u, v)?);
            }
            iso_poles.push(de_boor_eval_homog(u_deg, u_knots, &col, u_fixed)?);
        }
        (
            surface.v_degree(),
            surface.v_knots().as_slice().to_vec(),
            iso_poles,
            uv0[1],
            uv1[1],
        )
    };

    let curve_deg_usize = usize::try_from(curve_degree).ok()?;
    let (t_lo, t_hi, reversed) = if start_param < end_param {
        (start_param, end_param, false)
    } else {
        (end_param, start_param, true)
    };
    let (trimmed_knots, trimmed_poles) =
        trim_homog_bspline(curve_deg_usize, active_knots, raw_poles, t_lo, t_hi)?;

    let mut points = Vec::with_capacity(trimmed_poles.len());
    let mut weights = rational.then(|| Vec::with_capacity(trimmed_poles.len()));
    for [wx, wy, wz, weight] in trimmed_poles {
        if !weight.is_finite() || weight <= 0.0 {
            return None;
        }
        let px = wx / weight;
        let py = wy / weight;
        let pz = wz / weight;
        if !px.is_finite() || !py.is_finite() || !pz.is_finite() {
            return None;
        }
        points.push(Point3::new(px, py, pz));
        if let Some(ref mut w_lane) = weights {
            w_lane.push(weight);
        }
    }
    let mut curve =
        NurbsCurve::from_lanes(curve_degree, trimmed_knots, points, weights, false).ok()?;
    if reversed {
        curve.reverse_parameterization();
    }
    Some(curve)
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

/// Revolve a 3D `NurbsCurve` around `(origin, axis)` over `[a0, a1]` (radians)
/// to produce an exact rational tensor-product `NurbsSurface` of degree
/// `(curve.degree(), 2)`.
#[cfg(test)]
pub(in crate::families) fn revolve_nurbs_curve(
    curve: &NurbsCurve,
    origin: Point3,
    axis: UnitVector3,
    angles: [f64; 2],
    v_bounds: [f64; 2],
) -> Option<NurbsSurface> {
    revolve_nurbs_curve_with_chart(curve, origin, axis, angles, v_bounds).map(|(surf, _)| surf)
}

pub(super) fn revolve_nurbs_curve_with_chart(
    curve: &NurbsCurve,
    origin: Point3,
    axis: UnitVector3,
    [a0, a1]: [f64; 2],
    [v0, v1]: [f64; 2],
) -> Option<(NurbsSurface, RevolutionChart)> {
    let span = a1 - a0;
    let v_span = v1 - v0;
    if !a0.is_finite()
        || !a1.is_finite()
        || !span.is_finite()
        || !v0.is_finite()
        || !v1.is_finite()
        || !v_span.is_finite()
        || v_span <= 0.0
        || span <= MIN_REVOLUTION_SPAN_RAD
        || span > std::f64::consts::TAU + REVOLUTION_FULL_TURN_TOLERANCE_RAD
    {
        return None;
    }
    let segments = if span <= std::f64::consts::FRAC_PI_2 {
        1usize
    } else if span <= std::f64::consts::PI {
        2usize
    } else if span <= 1.5 * std::f64::consts::PI {
        3usize
    } else {
        4usize
    };
    let seg_count_f = match segments {
        1 => 1.0,
        2 => 2.0,
        3 => 3.0,
        _ => 4.0,
    };
    let seg_angle = span / seg_count_f;
    let seg_v = v_span / seg_count_f;
    let half = 0.5 * seg_angle;
    let cos_half = half.cos();
    if !cos_half.is_finite() || cos_half <= 0.1 {
        return None;
    }
    let inv_cos = 1.0 / cos_half;

    let mut v_knots = Vec::with_capacity(2 * segments + 4);
    v_knots.extend_from_slice(&[v0, v0, v0]);
    for seg in 1..segments {
        let seg_f = match seg {
            1 => 1.0,
            2 => 2.0,
            _ => 3.0,
        };
        let knot = v0 + seg_f * seg_v;
        v_knots.push(knot);
        v_knots.push(knot);
    }
    v_knots.extend_from_slice(&[v1, v1, v1]);

    let axis_vec = *axis.as_raw();
    let cols = 2 * segments + 1;
    let mut rows = Vec::with_capacity(curve.control_points().len());
    for (idx, pole) in curve.control_points().iter().enumerate() {
        let p = pole.get();
        let base_w = curve.weights().map_or(1.0, |weights| weights[idx].get());
        let rel = p.vector_from(origin);
        let axial = axis_vec.scale(rel.dot(axis_vec));
        let radial = rel - axial;
        let perp = axis_vec.cross(radial);
        let mut row = Vec::with_capacity(cols);
        for col in 0..cols {
            let half_steps = cadmpeg_core::convert::f64_from_index(col)?;
            let theta = a0 + half_steps * half;
            let (s, c) = theta.sin_cos();
            let rotated = radial.scale(c) + perp.scale(s);
            let is_mid = col % 2 == 1;
            let disp = if is_mid {
                axial + rotated.scale(inv_cos)
            } else {
                axial + rotated
            };
            let pt = Point3::new(origin.x + disp.x, origin.y + disp.y, origin.z + disp.z);
            let w_val = if is_mid { base_w * cos_half } else { base_w };
            let weight = cadmpeg_ir::scalar::NonZeroReal::new(w_val)?;
            row.push(cadmpeg_ir::geometry::nurbs::WeightedPole3 { point: pt, weight });
        }
        rows.push(row);
    }
    let surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(curve.degree(), curve.knots().clone(), false),
        NurbsSurfaceAxis::new(2, v_knots, false),
        NurbsPoleGrid::Rational { rows },
        false,
    )
    .ok()?;
    Some((
        surface,
        RevolutionChart {
            v0,
            v1,
            span,
            segments,
        },
    ))
}

/// Decode a class-`0x21` 2D B-spline pcurve (`A_21` or `B_21`), supporting both
/// `u32le`-header and compact (`0x1a`, `0x3a`, `0x1e`, `0x3e`) forms.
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
        .or_else(|| decode_compact_bspline_pcurve_payload(&payload))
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

/// Decode a compact-header class-`0x21` 2D B-spline pcurve (`A_21` or `B_21`)
/// storing `<support_ref> <0x1a|0x3a|0x1e|0x3e> [span_count] <chord_len:f64> <degree> <nknots> <marker> <knots> [mults] <2D poles> [tail]`.
fn decode_compact_bspline_pcurve_payload(
    payload: &[u8],
) -> Option<(AllocationReference, PcurveNurbs, [f64; 2])> {
    let mut at = 0;
    let support_ref = allocation_reference(payload, &mut at)?;
    let form = *payload.get(at)?;
    if !matches!(form, 0x1a | 0x3a | 0x1e | 0x3e) {
        return None;
    }
    at += 1;
    let span_count = if matches!(form, 0x1e | 0x3e) {
        1usize
    } else {
        usize::try_from(crate::wire::bytes::compact_int(payload, &mut at)?).ok()?
    };
    let chord_len = crate::wire::bytes::f64_le(payload, at)?.get();
    if !chord_len.is_finite() || chord_len < 0.0 {
        return None;
    }
    at = at.checked_add(8)?;
    let degree = crate::wire::bytes::compact_int(payload, &mut at)?;
    let nknots = usize::try_from(crate::wire::bytes::compact_int(payload, &mut at)?).ok()?;
    if !matches!(degree, 1..=5) || !(2..=MAX_BSPLINE_PCURVE_KNOTS).contains(&nknots) {
        return None;
    }
    let extended = matches!(form, 0x3a | 0x3e);
    if span_count == 0 || span_count >= nknots || (!extended && span_count != nknots - 1) {
        return None;
    }
    let marker = *payload.get(at)?;
    at += 1;
    let implicit_mults = match (extended, marker) {
        (_, 0x0c) => true,
        (_, 0x04) => false,
        (true, 0x08) => {
            let _extra = crate::wire::bytes::compact_int(payload, &mut at)?;
            true
        }
        (true, 0x00) => {
            let _extra = crate::wire::bytes::compact_int(payload, &mut at)?;
            false
        }
        _ => return None,
    };
    let expect_trailing_byte = extended;
    let deg_usize = usize::try_from(degree).ok()?;
    let knot_bytes = nknots.checked_mul(8)?;
    if at.checked_add(knot_bytes)? > payload.len() {
        return None;
    }
    let mut distinct = Vec::with_capacity(nknots);
    for _ in 0..nknots {
        distinct.push(crate::wire::bytes::f64_le(payload, at)?.get());
        at += 8;
    }
    if !cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&distinct) {
        return None;
    }
    let multiplicities: Vec<usize> = if implicit_mults {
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
    } else {
        let mut mults = Vec::with_capacity(nknots);
        for _ in 0..nknots {
            let mult = usize::try_from(crate::wire::bytes::compact_int(payload, &mut at)?).ok()?;
            if mult == 0 || mult > deg_usize + 1 {
                return None;
            }
            mults.push(mult);
        }
        mults
    };
    let total_knots = multiplicities
        .iter()
        .try_fold(0usize, |acc, &m| acc.checked_add(m))?;
    let pole_count = total_knots.checked_sub(deg_usize.checked_add(1)?)?;
    if pole_count <= deg_usize {
        return None;
    }
    let expected_end = at.checked_add(pole_count.checked_mul(16)?)?;
    if expect_trailing_byte {
        if expected_end.checked_add(1)? != payload.len()
            || payload.get(expected_end).is_none_or(|b| b % 4 != 1)
        {
            return None;
        }
    } else if expected_end != payload.len() {
        return None;
    }
    let mut poles = Vec::with_capacity(pole_count);
    for _ in 0..pole_count {
        let u = crate::wire::bytes::f64_le(payload, at)?.get();
        let v = crate::wire::bytes::f64_le(payload, at + 8)?.get();
        poles.push(Point2::new(u, v));
        at += 16;
    }
    let mut knots = Vec::with_capacity(total_knots);
    for (&knot, &mult) in distinct.iter().zip(&multiplicities) {
        knots.extend(std::iter::repeat_n(knot, mult));
    }
    let range = [*distinct.first()?, *distinct.last()?];
    let nurbs = PcurveNurbs::from_lanes(degree, knots, poles, None, false).ok()?;
    Some((support_ref, nurbs, range))
}

/// Decode a class-`0x20` quintic UV jet pcurve (`A_20` or `B_20`), supporting
/// `u32le`-header payloads as well as compact owned jets.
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
    decode_u32_jet_pcurve_payload(&payload, refusal).or_else(|| {
        let jet = crate::wire::records::owned_pcurve_from_record(data, record)
            .filter(|jet| jet.tail.starts_with(&[0x07]))?;
        let mut at = 0;
        let support_ref = allocation_reference(&payload, &mut at)?;
        let pcurve = consolidated_jet_pcurve(&jet, &ConsolidatedCarrierChart::Identity, refusal)?;
        Some((support_ref, pcurve, jet.range.endpoints()))
    })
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
    if view.u8()? != 0x01 || usize::from(view.u16_le()?) != nknots {
        return None;
    }
    let _lane_flag = view.u16_le()?;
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

#[inline(never)]
fn resolve_b2_plane<'a>(
    data: &'a [u8],
    sources: &[Vec<SourceExtent>],
    journal: &AllocationJournal<'a>,
    mut carrier: &'a ConsolidatedRecord,
    b2_planes: &HashMap<usize, crate::families::b2::records::B2PlaneCarrier>,
    b2_offsets: &HashMap<usize, crate::families::b2::records::B2OffsetSupport>,
    mut depth: usize,
) -> Option<PlaneSurface> {
    loop {
        if depth > MAX_ALIAS_DEPTH {
            return None;
        }
        match (carrier.family(), carrier.class()) {
            (ConsolidatedFamily::B, 0x2e) => {
                let carrier_index =
                    journal.index(carrier.source_index(), carrier.source_range().start)?;
                let payload = carrier.payload_bytes(data, sources)?;
                let mut at = usize::from(payload.first() == Some(&0x81));
                let inner_ref = allocation_reference(&payload, &mut at)?;
                carrier = resolve_ref(journal, carrier_index, inner_ref)?;
                depth += 1;
            }
            (ConsolidatedFamily::B, 0x37 | 0x3b) => {
                let carrier_index =
                    journal.index(carrier.source_index(), carrier.source_range().start)?;
                let payload = carrier.payload_bytes(data, sources)?;
                if payload.first() != Some(&0x85) {
                    return None;
                }
                let mut at = 1;
                let inner_ref = allocation_reference(&payload, &mut at)?;
                carrier = resolve_ref(journal, carrier_index, inner_ref)?;
                depth += 1;
            }
            (ConsolidatedFamily::B, 0x38) => {
                let carrier_index =
                    journal.index(carrier.source_index(), carrier.source_range().start)?;
                let payload = carrier.payload_bytes(data, sources)?;
                if payload.first() != Some(&0x81) {
                    return None;
                }
                let mut at = 1;
                let inner_ref = allocation_reference(&payload, &mut at)?;
                carrier = resolve_ref(journal, carrier_index, inner_ref)?;
                depth += 1;
            }
            _ => break,
        }
    }
    match (carrier.family(), carrier.class()) {
        (ConsolidatedFamily::B, 0x27) => {
            decode_b2_plane_in_sources(data, sources, carrier, b2_planes)
        }
        (ConsolidatedFamily::B, 0x30 | 0x31) => {
            let carrier_index =
                journal.index(carrier.source_index(), carrier.source_range().start)?;
            let payload = carrier.payload_bytes(data, sources)?;
            if payload.first() == Some(&0x82) {
                let mut at = 1;
                if let Some(target_ref) = allocation_reference(&payload, &mut at) {
                    if let Some(target) = resolve_ref(journal, carrier_index, target_ref) {
                        if let Some(plane) = resolve_b2_plane(
                            data,
                            sources,
                            journal,
                            target,
                            b2_planes,
                            b2_offsets,
                            depth + 1,
                        ) {
                            return Some(plane);
                        }
                    }
                }
            }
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
                parse_offset_tail(&payload, at)?.0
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
        (ConsolidatedFamily::B, 0x39) => {
            let payload = carrier.payload_bytes(data, sources)?;
            decode_bitmask_plane(&payload).or_else(|| decode_uncompressed_axis_mask_plane(&payload))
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
/// Handles single-span curves of degrees `1..=64`, multi-span curves with
/// implicit multiplicities (`0x0c`) for degrees `1`, `3`, and `5`, and
/// explicit knot multiplicities (`0x04`) for any clamped degree `1..=64`,
/// polynomial (`0x01`) control points, and tails carrying either the full knot
/// domain, zero-origin full span, or terminal-span local domain alongside the
/// identity affine map `[1.0, 0.0]`.
fn decode_compact_nurbs_curve(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    record: &ConsolidatedRecord,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<NurbsCurve> {
    use crate::layout::compact_nurbs_curve_domain_tail as curve_tail;

    if record.class() != 0x16 {
        return None;
    }
    let payload_cow = record.payload_bytes(data, sources)?;
    let payload: &[u8] = &payload_cow;
    let mut at = 0usize;
    let degree = crate::wire::bytes::compact_int(payload, &mut at)?;
    let knot_count = usize::try_from(crate::wire::bytes::compact_int(payload, &mut at)?).ok()?;
    if !(1..=64).contains(&degree) || !(2..=MAX_BSPLINE_PCURVE_KNOTS).contains(&knot_count) {
        return None;
    }
    let marker = *payload.get(at)?;
    if !matches!(marker, 0x0c | 0x04) {
        return None;
    }
    at += 1;
    let deg_usize = usize::try_from(degree).ok()?;
    if knot_count.checked_mul(8)?.checked_add(at)? > payload.len() {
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
    let multiplicities: Vec<usize> = if marker == 0x0c {
        let interior_mult = match degree {
            _ if knot_count == 2 => 1usize,
            1 | 3 => 1usize,
            5 => 3usize,
            _ => return None,
        };
        (0..knot_count)
            .map(|index| {
                if index == 0 || index + 1 == knot_count {
                    deg_usize + 1
                } else {
                    interior_mult
                }
            })
            .collect()
    } else {
        let mut mults = Vec::with_capacity(knot_count);
        for index in 0..knot_count {
            let mult = usize::try_from(crate::wire::bytes::compact_int(payload, &mut at)?).ok()?;
            let valid = if index == 0 || index + 1 == knot_count {
                mult == deg_usize + 1
            } else {
                mult >= 1 && mult <= deg_usize
            };
            if !valid {
                return None;
            }
            mults.push(mult);
        }
        mults
    };
    let total_knots = multiplicities
        .iter()
        .try_fold(0usize, |acc, &m| acc.checked_add(m))?;
    let control_count = total_knots.checked_sub(deg_usize.checked_add(1)?)?;
    if control_count <= deg_usize {
        return None;
    }
    let mode = *payload.get(at)?;
    if mode != 0x01 {
        return None;
    }
    at += 1;
    if control_count.checked_mul(24)?.checked_add(at)? > payload.len() {
        return None;
    }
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
    let tail = payload.get(at..)?;
    if tail.len() != curve_tail::LEN {
        return None;
    }
    let dom0 = crate::wire::bytes::f64_le(tail, curve_tail::DOM0)?.get();
    let dom1 = crate::wire::bytes::f64_le(tail, curve_tail::DOM1)?.get();
    let scale = crate::wire::bytes::f64_le(tail, curve_tail::SCALE)?.get();
    let offset = crate::wire::bytes::f64_le(tail, curve_tail::OFFSET)?.get();
    if scale.to_bits() != 1.0_f64.to_bits()
        || offset.to_bits() != 0.0_f64.to_bits()
        || tail.get(curve_tail::TERMINAL..) != Some(&curve_tail::TERMINAL_VALUE[..])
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
    let mut knots = Vec::with_capacity(total_knots);
    for (&knot, &mult) in distinct.iter().zip(&multiplicities) {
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

/// Decode an uncompressed `u32le`-header class-`0x16` 3D NURBS curve (`A_16` or `B_16`).
fn decode_u32_nurbs_curve(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    record: &ConsolidatedRecord,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<NurbsCurve>, CodecError> {
    if record.class() != 0x16 {
        return Ok(None);
    }
    let Some(payload) = record.payload_bytes(data, sources) else {
        return Ok(None);
    };
    let mut view = View::over_retained(&payload);
    let Some(U32NurbsAxis {
        degree,
        knots,
        pole_count,
        ..
    }) = read_u32_nurbs_axis(ctx, &mut view, false)?
    else {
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
    let Some(pole_bytes) = pole_count.checked_mul(24) else {
        return Ok(None);
    };
    let Some(weight_bytes) = (if rational {
        pole_count.checked_mul(8)
    } else {
        Some(0)
    }) else {
        return Ok(None);
    };
    if pole_bytes
        .checked_add(weight_bytes)
        .and_then(|total| total.checked_add(39))
        .is_none_or(|needed| needed > view.remaining())
    {
        return Ok(None);
    }
    let mut control_points = ctx.alloc_filled(
        pole_count,
        Point3::new(0.0, 0.0, 0.0),
        "CATIA u32le 0x16 NURBS curve poles",
    )?;
    for slot in &mut control_points {
        let (Some(x), Some(y), Some(z)) = (view.f64_le(), view.f64_le(), view.f64_le()) else {
            return Ok(None);
        };
        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
            return Ok(None);
        }
        *slot = Point3::new(x, y, z);
    }
    let weights = if rational {
        let mut raw =
            ctx.alloc_filled(pole_count, 0.0_f64, "CATIA u32le 0x16 NURBS curve weights")?;
        for slot in &mut raw {
            let Some(w) = view.f64_le() else {
                return Ok(None);
            };
            if !w.is_finite() || w <= 0.0 {
                return Ok(None);
            }
            *slot = w;
        }
        Some(raw)
    } else {
        None
    };
    let (Some(start_span), Some(end_span)) = (view.u16_le(), view.u16_le()) else {
        return Ok(None);
    };
    if start_span != 1 || end_span == 0 {
        return Ok(None);
    }
    let (Some(dom0), Some(dom1), Some(scale), Some(offset)) =
        (view.f64_le(), view.f64_le(), view.f64_le(), view.f64_le())
    else {
        return Ok(None);
    };
    if !dom0.is_finite()
        || !dom1.is_finite()
        || scale.to_bits() != 1.0_f64.to_bits()
        || offset.to_bits() != 0.0_f64.to_bits()
    {
        return Ok(None);
    }
    let Some(tail) = view.take(view.remaining()) else {
        return Ok(None);
    };
    if tail.len() < 3 || tail.get(tail.len() - 2..) != Some(&[0xfe, 0xff]) {
        return Ok(None);
    }
    Ok(crate::nurbs::note_refusal(
        NurbsCurve::from_lanes(degree, knots, control_points, weights, false),
        refusal,
        format_args!(
            "u32le 0x16 NURBS curve record at byte {}",
            record.byte_offset()
        ),
    ))
}

/// Decode a consolidated `a5 03 32` rolling-ball fillet surface (compact or
/// `u32le` header) and fit it as a bounded polynomial NURBS patch.
#[inline(never)]
fn decode_rolling_ball_surface(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    record: &ConsolidatedRecord,
) -> Option<NurbsSurface> {
    if record.family() != ConsolidatedFamily::A || record.class() != 0x32 {
        return None;
    }
    let definition = crate::families::a5a8::records::a5_freeform_curves_from_records(
        data,
        std::slice::from_ref(record),
    )
    .into_iter()
    .next()
    .and_then(|jet| jet.definition())
    .or_else(|| {
        let jet = crate::families::a5a8::records::a5_owned_rolling_curves(
            data,
            std::slice::from_ref(record),
        )
        .next()?;
        let first = &jet.sites.first()?.site;
        let radius = first.limit1.distance(first.center.get());
        jet.definition_at_radius(radius).map(|(def, _)| def)
    })
    .or_else(|| {
        let payload = record.payload_bytes(data, sources)?;
        decode_u32_rolling_ball_definition(&payload)
    })?;
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::RollingBallJet(
        ref jet,
    ) = definition
    else {
        return None;
    };
    let u_bounds = [
        jet.stations().first()?.knot.get(),
        jet.stations().last()?.knot.get(),
    ];
    if !u_bounds[0].is_finite() || !u_bounds[1].is_finite() || u_bounds[0] >= u_bounds[1] {
        return None;
    }
    super::owned_patch::surface_fit::rolling(&definition, [u_bounds, [0.0, 1.0]])
        .or_else(|| {
            super::rolling_ball_patch::fit_rectangular_patch(&definition, u_bounds)
                .map(|fit| fit.surface)
        })
        .or_else(|| fit_adaptive_rolling_ball_surface(&definition, u_bounds))
}

/// Adaptive degree-(3, 5) local Bézier cell fitter for high-station-count
/// rolling-ball jets that exceed the fixed cell/station budgets of the
/// primary fitters.
fn fit_adaptive_rolling_ball_surface(
    definition: &cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition,
    u_bounds: [f64; 2],
) -> Option<NurbsSurface> {
    use std::collections::BTreeSet;

    const U_DEG: usize = 3;
    const V_DEG: usize = 5;
    const FIT_ERROR_MM: f64 = 0.0002;
    // resource-cap: MAX_CELLS = 4
    const MAX_CELLS: usize = 16_384;
    // resource-cap: MAX_REFINEMENTS = 4
    const MAX_REFINEMENTS: usize = 12;
    const INITIAL_MAX_U_SPANS: usize = 32;
    const HOLDOUTS: [f64; 3] = [0.2, 0.5, 0.8];

    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::RollingBallJet(jet) =
        definition
    else {
        return None;
    };
    let station_knots: Vec<f64> = jet
        .stations()
        .iter()
        .map(|s| s.knot.get())
        .filter(|&k| k > u_bounds[0] && k < u_bounds[1])
        .collect();

    let mut u_points = Vec::with_capacity(INITIAL_MAX_U_SPANS + 2);
    u_points.push(u_bounds[0]);
    if !station_knots.is_empty() {
        let step = station_knots.len().div_ceil(INITIAL_MAX_U_SPANS).max(1);
        for &k in station_knots.iter().step_by(step) {
            if u_points.last() != Some(&k) {
                u_points.push(k);
            }
        }
    }
    if u_points.last() != Some(&u_bounds[1]) {
        u_points.push(u_bounds[1]);
    }
    let mut v_points = vec![0.0_f64, 1.0_f64];

    let eval_pt = |u: f64, v: f64| -> Option<Point3> {
        eval::rolling_ball_jet_point(definition, u, v)
            .ok()
            .map(cadmpeg_ir::units::FinitePoint3::get)
    };
    let param = |[a, b]: [f64; 2], f: f64| -> f64 {
        if f == 0.0 {
            a
        } else if f == 1.0 {
            b
        } else {
            (b - a).mul_add(f, a)
        }
    };
    let cubic_row = |[a, b, c, d]: [Point3; 4]| -> [Point3; 4] {
        let bc = |a: f64, b: f64, c: f64, d: f64| {
            let r1 = 27.0 * (b - a) - (d - a);
            let r2 = 27.0 * (c - a) - 8.0 * (d - a);
            [a + (2.0 * r1 - r2) / 18.0, a + (2.0 * r2 - r1) / 18.0]
        };
        let [x1, x2] = bc(a.x, b.x, c.x, d.x);
        let [y1, y2] = bc(a.y, b.y, c.y, d.y);
        let [z1, z2] = bc(a.z, b.z, c.z, d.z);
        [a, Point3::new(x1, y1, z1), Point3::new(x2, y2, z2), d]
    };
    let quintic_row = |p: [Point3; 6]| -> [Point3; 6] {
        // Exact inverse of the degree-5 Bernstein matrix at t = i/5 (i = 0..=5).
        const INV: [[f64; 6]; 4] = [
            [-77.0 / 60.0, 5.0, -5.0, 10.0 / 3.0, -5.0 / 4.0, 1.0 / 5.0],
            [
                269.0 / 240.0,
                -145.0 / 24.0,
                295.0 / 24.0,
                -115.0 / 12.0,
                185.0 / 48.0,
                -77.0 / 120.0,
            ],
            [
                -77.0 / 120.0,
                185.0 / 48.0,
                -115.0 / 12.0,
                295.0 / 24.0,
                -145.0 / 24.0,
                269.0 / 240.0,
            ],
            [1.0 / 5.0, -5.0 / 4.0, 10.0 / 3.0, -5.0, 5.0, -77.0 / 60.0],
        ];
        let blend = |weights: [f64; 6]| -> Point3 {
            let mut x = 0.0;
            let mut y = 0.0;
            let mut z = 0.0;
            for (pt, w) in p.iter().zip(weights) {
                x += w * pt.x;
                y += w * pt.y;
                z += w * pt.z;
            }
            Point3::new(x, y, z)
        };
        [
            p[0],
            blend(INV[0]),
            blend(INV[1]),
            blend(INV[2]),
            blend(INV[3]),
            p[5],
        ]
    };
    let lerp = |a: Point3, b: Point3, t: f64| a.translated(b.vector_from(a), t);
    let eval_cubic = |[a, b, c, d]: [Point3; 4], t: f64| -> Point3 {
        let [ab, bc, cd] = [lerp(a, b, t), lerp(b, c, t), lerp(c, d, t)];
        lerp(lerp(ab, bc, t), lerp(bc, cd, t), t)
    };
    let eval_quintic = |mut q: [Point3; 6], t: f64| -> Point3 {
        for r in 1..=5 {
            for i in 0..=(5 - r) {
                q[i] = lerp(q[i], q[i + 1], t);
            }
        }
        q[0]
    };
    let eval_cell = |poles: &[[Point3; 6]; 4], s: f64, t: f64| -> Point3 {
        eval_cubic(poles.map(|row| eval_quintic(row, t)), s)
    };
    let build_cell = |u: [f64; 2], v: [f64; 2]| -> Option<[[Point3; 6]; 4]> {
        const U_SITES: [f64; 4] = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];
        const V_SITES: [f64; 6] = [0.0, 0.2, 0.4, 0.6, 0.8, 1.0];
        let mut grid = [[Point3::new(0.0, 0.0, 0.0); 6]; 4];
        for (row, f) in grid.iter_mut().zip(U_SITES) {
            for (sample, g) in row.iter_mut().zip(V_SITES) {
                *sample = eval_pt(param(u, f), param(v, g))?;
            }
            *row = quintic_row(*row);
        }
        for j in 0..6 {
            let col = cubic_row(grid.map(|row| row[j]));
            for (row, pole) in grid.iter_mut().zip(col) {
                row[j] = pole;
            }
        }
        Some(grid)
    };
    let split_knot_for_u = |u0: f64, u1: f64| -> Option<f64> {
        let mid = u0.midpoint(u1);
        let lo = station_knots.partition_point(|&k| k <= u0);
        let hi = station_knots.partition_point(|&k| k < u1);
        let chosen = if lo < hi {
            *station_knots[lo..hi]
                .iter()
                .min_by(|a, b| (**a - mid).abs().total_cmp(&(**b - mid).abs()))?
        } else {
            mid
        };
        (chosen > u0 && chosen < u1).then_some(chosen)
    };
    let build_axis = |points: &[f64], deg: usize| -> Option<NurbsSurfaceAxis> {
        let mut knots = Vec::with_capacity(points.len().checked_mul(deg)?.checked_add(2)?);
        for (i, &t) in points.iter().enumerate() {
            let mult = deg + usize::from(i == 0 || i + 1 == points.len());
            knots.extend(std::iter::repeat_n(t, mult));
        }
        Some(NurbsSurfaceAxis::new(
            u32::try_from(deg).ok()?,
            knots,
            false,
        ))
    };

    for _ in 0..=MAX_REFINEMENTS {
        let cells = u_points
            .len()
            .checked_sub(1)?
            .checked_mul(v_points.len().checked_sub(1)?)?;
        if cells == 0 || cells > MAX_CELLS {
            return None;
        }
        let mut u_splits = BTreeSet::new();
        let mut v_splits = BTreeSet::new();
        let mut rows = Vec::new();
        for (i, u_span) in u_points.windows(2).enumerate() {
            let u = [u_span[0], u_span[1]];
            let mut strip: [Vec<Point3>; U_DEG + 1] = std::array::from_fn(|_| Vec::new());
            let station_mid_s = split_knot_for_u(u[0], u[1])
                .map(|k| (k - u[0]) / (u[1] - u[0]))
                .filter(|&s| s > 0.0 && s < 1.0);
            for (j, v_span) in v_points.windows(2).enumerate() {
                let v = [v_span[0], v_span[1]];
                let poles = build_cell(u, v)?;
                let holds = |s: f64, t: f64| -> Option<bool> {
                    Some(
                        eval_pt(param(u, s), param(v, t))?.distance(eval_cell(&poles, s, t))
                            <= FIT_ERROR_MM,
                    )
                };
                let mut split_u = false;
                let mut split_v = false;
                for t in HOLDOUTS {
                    split_u |= !holds(t, 0.0)? || !holds(t, 1.0)?;
                    split_v |= !holds(0.0, t)? || !holds(1.0, t)?;
                }
                if !split_u {
                    if let Some(s_mid) = station_mid_s {
                        split_u |=
                            !holds(s_mid, 0.0)? || !holds(s_mid, 0.5)? || !holds(s_mid, 1.0)?;
                    }
                }
                if !split_u && !split_v {
                    for s in HOLDOUTS {
                        for t in HOLDOUTS {
                            if !holds(s, t)? {
                                split_u = true;
                                split_v = true;
                            }
                        }
                    }
                }
                if split_u {
                    u_splits.insert(i);
                }
                if split_v {
                    v_splits.insert(j);
                }
                for (row, segment) in strip.iter_mut().zip(poles) {
                    row.extend(segment.into_iter().skip(usize::from(j != 0)));
                }
            }
            rows.extend(strip.into_iter().skip(usize::from(i != 0)));
        }
        if u_splits.is_empty() && v_splits.is_empty() {
            return NurbsSurface::new(
                build_axis(&u_points, U_DEG)?,
                build_axis(&v_points, V_DEG)?,
                NurbsPoleGrid::Polynomial { rows },
                false,
            )
            .ok();
        }
        if !u_splits.is_empty() {
            let mut next_u = Vec::with_capacity(u_points.len() + u_splits.len());
            for (i, span) in u_points.windows(2).enumerate() {
                next_u.push(span[0]);
                if u_splits.contains(&i) {
                    next_u.push(split_knot_for_u(span[0], span[1])?);
                }
            }
            next_u.push(*u_points.last()?);
            u_points = next_u;
        }
        if !v_splits.is_empty() {
            let mut next_v = Vec::with_capacity(v_points.len() + v_splits.len());
            for (j, span) in v_points.windows(2).enumerate() {
                next_v.push(span[0]);
                if v_splits.contains(&j) {
                    let mid = span[0].midpoint(span[1]);
                    if mid <= span[0] || mid >= span[1] {
                        return None;
                    }
                    next_v.push(mid);
                }
            }
            next_v.push(*v_points.last()?);
            v_points = next_v;
        }
    }
    None
}

fn decode_u32_rolling_ball_definition(
    payload: &[u8],
) -> Option<cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition> {
    let mut view = View::over_retained(payload);
    let count = usize::try_from(view.u32_le()?).ok()?;
    let degree = view.u32_le()?;
    let count_repeat = usize::try_from(view.u32_le()?).ok()?;
    if count < 2 || count != count_repeat || degree != 5 || count > MAX_BSPLINE_PCURVE_KNOTS {
        return None;
    }
    match view.u8()? {
        0x04 => {}
        0x00 => {
            let _flag = view.u32_le()?;
        }
        _ => return None,
    }
    let mut knots = Vec::with_capacity(count);
    let mut prev: Option<f64> = None;
    for _ in 0..count {
        let knot = cadmpeg_ir::scalar::FiniteReal::new(view.f64_le()?)?;
        if prev.is_some_and(|p| knot.get() <= p) {
            return None;
        }
        prev = Some(knot.get());
        knots.push(knot);
    }
    if view.u8()? != 0x01 {
        return None;
    }
    let block_bytes = count.checked_mul(80)?;
    if block_bytes.checked_mul(3)? > view.remaining() {
        return None;
    }
    let mut read_block = || -> Option<Vec<[cadmpeg_ir::scalar::FiniteReal; 10]>> {
        let mut rows = Vec::with_capacity(count);
        for _ in 0..count {
            let mut row = [cadmpeg_ir::scalar::FiniteReal::ZERO; 10];
            for slot in &mut row {
                *slot = cadmpeg_ir::scalar::FiniteReal::new(view.f64_le()?)?;
            }
            rows.push(row);
        }
        Some(rows)
    };
    let positions = read_block()?;
    let first_derivs = read_block()?;
    let second_derivs = read_block()?;
    let mut stations = Vec::with_capacity(count);
    for i in 0..count {
        let site = crate::families::a5a8::records::rolling_ball_site(positions[i], true)?;
        stations.push(cadmpeg_ir::geometry::blends::RollingBallJetStation {
            knot: knots[i],
            multiplicity: 6,
            site: crate::families::a5a8::records::rolling_ball_jet_site(
                &site,
                first_derivs[i],
                second_derivs[i],
            ),
        });
    }
    cadmpeg_ir::geometry::blends::RollingBallJetStations::from_parts(5, stations)
        .ok()
        .map(cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::RollingBallJet)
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

/// Parse the scalar tail of a `B_30` or `B_31` offset carrier after its leading
/// `base_ref`:
/// - `B_31` compact form: `<distance:f64> <u0:f64> <v0:f64> <u1:f64> <v1:f64>` (40 bytes)
/// - `B_30` two-ref form: `<aux_ref:allocation_reference> <distance:f64> <0x01|0x15> <u0:f64> <u1:f64> <v0:f64> <v1:f64>`
///   (or 41 bytes directly when both leading refs were already consumed).
fn parse_offset_tail(payload: &[u8], at: usize) -> Option<(f64, [f64; 2], [f64; 2])> {
    let tail = payload.get(at..)?;
    if tail.len() == 40 {
        let mut view = View::over_retained(tail);
        let distance = view.f64_le()?;
        let u0 = view.f64_le()?;
        let v0 = view.f64_le()?;
        let u1 = view.f64_le()?;
        let v1 = view.f64_le()?;
        if !distance.is_finite() || !view.is_empty() {
            return None;
        }
        let u_bounds = IncreasingParameterInterval::new([u0, u1])?.endpoints();
        let v_bounds = IncreasingParameterInterval::new([v0, v1])?.endpoints();
        return Some((distance, u_bounds, v_bounds));
    }
    let body = if tail.len() == 41 {
        tail
    } else {
        let mut aux_at = at;
        let _aux_ref = allocation_reference(payload, &mut aux_at)?;
        payload.get(aux_at..)?
    };
    let mut view = View::over_retained(body);
    if view.remaining() != 41 {
        return None;
    }
    let distance = view.f64_le()?;
    let tag = view.u8()?;
    if !matches!(tag, 0x01 | 0x15) || !distance.is_finite() {
        return None;
    }
    let u0 = view.f64_le()?;
    let u1 = view.f64_le()?;
    let v0 = view.f64_le()?;
    let v1 = view.f64_le()?;
    if !view.is_empty() {
        return None;
    }
    let u_bounds = IncreasingParameterInterval::new([u0, u1])?.endpoints();
    let v_bounds = IncreasingParameterInterval::new([v0, v1])?.endpoints();
    Some((distance, u_bounds, v_bounds))
}

/// Decode a consolidated `b2 03 28` cylinder carrier storing a 24-byte `f64le`
/// origin, a 6-bit zero-component axis mask for `(ref_x, ref_y)`, the non-zero
/// `f64le` frame components, `radius`, `u_range`, `v_range`, and either `0x07`
/// (standard) or `0x03 <range_origin:f64le>`.
fn decode_axis_mask_cylinder(
    bytes: &[u8],
) -> Option<cadmpeg_ir::geometry::analytic::CylinderSurface> {
    if bytes.len() < 66 {
        return None;
    }
    let mask = bytes[axis_mask_cyl_hdr::ZERO_MASK];
    if (mask & 0xc0) != 0 {
        return None;
    }
    let zero_mask = mask & 0x3f;
    let stored_components = 6usize.checked_sub(usize::try_from(zero_mask.count_ones()).ok()?)?;
    let body_end = axis_mask_cyl_hdr::LEN
        .checked_add(stored_components.checked_mul(8)?)?
        .checked_add(40)?;
    let tail_len = bytes.len().checked_sub(body_end)?;
    if !matches!(tail_len, 1 | 9) {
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
    let radius_raw = view.f64_le()?;
    let u0 = view.f64_le()?;
    let u1 = view.f64_le()?;
    let v0 = view.f64_le()?;
    let v1 = view.f64_le()?;
    let tail_tag = view.u8()?;
    match (tail_len, tail_tag) {
        (1, 0x07) => {}
        (9, 0x03) => {
            if !view.f64_le()?.is_finite() {
                return None;
            }
        }
        _ => return None,
    }
    if !view.is_empty() {
        return None;
    }
    let radius = cadmpeg_ir::scalar::PositiveLength::new(radius_raw)?;
    IncreasingParameterInterval::new([u0, u1])?;
    IncreasingParameterInterval::new([v0, v1])?;
    if !crate::families::b2::records::circle_range_is_within_full_turn(radius_raw, [u0, u1]) {
        return None;
    }
    let u = UnitVector3::new(Vector3::new(components[0], components[1], components[2]))?;
    let v = UnitVector3::new(Vector3::new(components[3], components[4], components[5]))?;
    Some(cadmpeg_ir::geometry::analytic::CylinderSurface::new(
        origin,
        OrthonormalFrame3::completing(u, v)?,
        radius,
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
    let Some(U32NurbsAxis {
        degree: u_degree,
        knots: u_knots,
        pole_count: u_count,
        degree4_span: u_degree4,
    }) = read_u32_nurbs_axis(ctx, &mut view, true)?
    else {
        return Ok(None);
    };
    let Some(U32NurbsAxis {
        degree: v_degree,
        knots: v_knots,
        pole_count: v_count,
        degree4_span: v_degree4,
    }) = read_u32_nurbs_axis(ctx, &mut view, true)?
    else {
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
    if (parameters[4] - 1.0).abs() > IDENTITY_AFFINE_SCALE_TOLERANCE
        || parameters[5] != 0.0
        || (parameters[6] - 1.0).abs() > IDENTITY_AFFINE_SCALE_TOLERANCE
        || parameters[7] != 0.0
    {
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
    if surface.is_some() && (u_degree4 || v_degree4) {
        refusal.push_nurbs_degree4_interior_inferred(record.byte_offset());
    }
    if surface.is_some() && parameters[..4] != full_limits {
        refusal.push_surface_parameters_not_transferred(record.byte_offset(), parameters);
    }
    Ok(surface)
}

struct U32NurbsAxis {
    degree: u32,
    knots: Vec<f64>,
    pole_count: usize,
    degree4_span: bool,
}

fn read_u32_nurbs_axis(
    ctx: &DecodeContext<'_>,
    view: &mut View<'_>,
    degree4_c2: bool,
) -> Result<Option<U32NurbsAxis>, CodecError> {
    let (Some(degree), Some(distinct_u32)) = (view.u32_le(), view.u32_le()) else {
        return Ok(None);
    };
    let Ok(distinct_count) = usize::try_from(distinct_u32) else {
        return Ok(None);
    };
    let Ok(deg_usize) = usize::try_from(degree) else {
        return Ok(None);
    };
    let Some(knot_order) = deg_usize.checked_add(1) else {
        return Ok(None);
    };
    let Some(max_knots) = crate::MAX_NURBS_SURFACE_CONTROL_POINTS.checked_add(knot_order) else {
        return Ok(None);
    };
    if !(1..=64).contains(&degree)
        || distinct_count < 2
        || distinct_count > max_knots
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
    let mut distinct =
        ctx.alloc_filled(distinct_count, 0.0_f64, "CATIA u32le NURBS distinct knots")?;
    for slot in &mut distinct {
        let Some(knot) = view.f64_le() else {
            return Ok(None);
        };
        if !knot.is_finite() {
            return Ok(None);
        }
        *slot = knot;
    }
    if !cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&distinct) {
        return Ok(None);
    }
    let mut degree4_span = false;
    let multiplicities: Vec<usize> = match view.u8() {
        Some(0x01) => {
            let interior = match degree {
                _ if distinct_count == 2 => 1usize,
                1..=3 => 1usize,
                4 if degree4_c2 => {
                    degree4_span = true;
                    2usize
                }
                5 => 3usize,
                _ => return Ok(None),
            };
            let mut mults =
                ctx.alloc_filled(distinct_count, interior, "CATIA u32le NURBS multiplicities")?;
            mults[0] = knot_order;
            mults[distinct_count - 1] = knot_order;
            mults
        }
        Some(0x00) => {
            if distinct_count
                .checked_mul(4)
                .is_none_or(|needed| needed > view.remaining())
            {
                return Ok(None);
            }
            let mut mults =
                ctx.alloc_filled(distinct_count, 0usize, "CATIA u32le NURBS multiplicities")?;
            for slot in &mut mults {
                let Some(mult_u32) = view.u32_le() else {
                    return Ok(None);
                };
                let Ok(mult) = usize::try_from(mult_u32) else {
                    return Ok(None);
                };
                if mult == 0 || mult > knot_order {
                    return Ok(None);
                }
                *slot = mult;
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
    let Some(pole_count) = total_knots.checked_sub(knot_order) else {
        return Ok(None);
    };
    if pole_count <= deg_usize || pole_count > crate::MAX_NURBS_SURFACE_CONTROL_POINTS {
        return Ok(None);
    }
    if total_knots > max_knots {
        return Ok(None);
    }
    let mut knots = ctx.alloc_filled(total_knots, 0.0_f64, "CATIA u32le A_34 NURBS axis knots")?;
    let mut offset = 0usize;
    for (&knot, &mult) in distinct.iter().zip(&multiplicities) {
        knots[offset..offset + mult].fill(knot);
        offset += mult;
    }
    Ok(Some(U32NurbsAxis {
        degree,
        knots,
        pole_count,
        degree4_span,
    }))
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
    decode_bitmask_plane_with_bounds(bytes).map(|(plane, _)| plane)
}

pub(in crate::families::freeform) fn decode_bitmask_plane_with_bounds(
    bytes: &[u8],
) -> Option<(PlaneSurface, Option<[[f64; 2]; 2]>)> {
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
    let bounds = if has_bounds {
        let u0 = view.f64_le()?;
        let u1 = view.f64_le()?;
        let v0 = view.f64_le()?;
        let v1 = view.f64_le()?;
        let u_iv = IncreasingParameterInterval::new([u0, u1])?.endpoints();
        let v_iv = IncreasingParameterInterval::new([v0, v1])?.endpoints();
        Some([u_iv, v_iv])
    } else {
        None
    };
    if !view.is_empty() {
        return None;
    }
    Some((
        PlaneSurface::new(origin, OrthonormalFrame3::completing(u, v)?),
        bounds,
    ))
}

struct Unique5fCarriers<'a> {
    carriers: HashMap<u64, Option<(usize, &'a ConsolidatedRecord)>>,
    rejected_tags: HashSet<u64>,
}

fn is_journal_surface_carrier(record: &ConsolidatedRecord) -> bool {
    matches!(
        (record.family(), record.class()),
        (ConsolidatedFamily::A, 0x32 | 0x34)
            | (
                ConsolidatedFamily::B,
                0x27 | 0x28
                    | 0x29
                    | 0x2a
                    | 0x2b
                    | 0x2c
                    | 0x2d
                    | 0x2e
                    | 0x30
                    | 0x31
                    | 0x37
                    | 0x38
                    | 0x39
                    | 0x3b
            )
    )
}

fn unwrap_oriented_a34_carrier<'a>(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    journal: &AllocationJournal<'a>,
    carrier: &'a ConsolidatedRecord,
) -> Option<&'a ConsolidatedRecord> {
    let mut record = carrier;
    for _ in 0..6 {
        match (record.family(), record.class()) {
            (ConsolidatedFamily::A, 0x34) => return Some(record),
            (ConsolidatedFamily::B, 0x2e | 0x37 | 0x38) => {
                let payload = record.payload_bytes(data, sources)?;
                let mut at = usize::from(
                    payload.first() == Some(&0x81)
                        || (record.class() == 0x37 && payload.first() == Some(&0x85)),
                );
                if record.class() == 0x38 && payload.first() != Some(&0x81) {
                    return None;
                }
                let inner_ref = allocation_reference(&payload, &mut at)?;
                let inner_index =
                    journal.index(record.source_index(), record.source_range().start)?;
                record = resolve_ref(journal, inner_index, inner_ref)?;
            }
            _ => return None,
        }
    }
    None
}

fn validate_oriented_5f_carrier<'a>(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    journal: &AllocationJournal<'a>,
    face_index: usize,
    payload: &[u8],
) -> Option<&'a ConsolidatedRecord> {
    if payload.first() != Some(&0x82) {
        return None;
    }
    let mut at = 1;
    let carrier_ref = allocation_reference(payload, &mut at)?;
    if !matches!(payload.get(at), Some(0x03 | 0x05)) {
        return None;
    }
    let mut view = View::over_retained(payload.get(at + 1..)?);
    let sense = view.i16_le()?;
    if !matches!(sense, 1 | -1) || !view.is_empty() {
        return None;
    }
    let carrier = resolve_ref(journal, face_index, carrier_ref)?;
    unwrap_oriented_a34_carrier(data, sources, journal, carrier)
}

fn validate_counted_5f_carrier<'a>(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    journal: &AllocationJournal<'a>,
    face_index: usize,
    payload: &[u8],
) -> Option<&'a ConsolidatedRecord> {
    let count = usize::from(payload.first()?.checked_sub(0x80)?);
    if count < 2 {
        return None;
    }
    let mut at = 1;
    let carrier_ref = allocation_reference(payload, &mut at)?;
    let mut owner_refs = Vec::with_capacity(count - 1);
    for _ in 1..count {
        owner_refs.push(allocation_reference(payload, &mut at)?);
    }
    if !matches!(payload.get(at..), Some([0x03 | 0x05])) {
        return None;
    }
    let carrier = resolve_ref(journal, face_index, carrier_ref)?;
    if !is_journal_surface_carrier(carrier) {
        return None;
    }
    let mut seen_owners = HashSet::with_capacity(owner_refs.len());
    for owner_ref in owner_refs {
        let owner_record = resolve_ref(journal, face_index, owner_ref)?;
        if owner_record.family() != ConsolidatedFamily::B || owner_record.class() != 0x62 {
            return None;
        }
        let owner_index = journal.index(
            owner_record.source_index(),
            owner_record.source_range().start,
        )?;
        if !seen_owners.insert(owner_index) {
            return None;
        }
        let owner_payload = owner_record.payload_bytes(data, sources)?;
        let owner_refs = crate::families::b2::records::b2_counted_owner_payload(&owner_payload)?;
        if owner_refs.len() < 5 || owner_refs.len().is_multiple_of(2) {
            return None;
        }
        let support_slot = owner_refs.len() - 1;
        let final_ref = AllocationReference {
            value: owner_refs[support_slot].0,
            encoding: owner_refs[support_slot].1,
        };
        if resolve_ref(journal, owner_index, final_ref) != Some(carrier) {
            return None;
        }
        for &(rep_val, rep_enc) in owner_refs[..support_slot].iter().step_by(2) {
            let rep_ref = AllocationReference {
                value: rep_val,
                encoding: rep_enc,
            };
            let rep = resolve_ref(journal, owner_index, rep_ref)?;
            if !matches!(
                (rep.family(), rep.class()),
                (ConsolidatedFamily::A, 0x20 | 0x21)
                    | (ConsolidatedFamily::B, 0x18 | 0x19 | 0x20 | 0x21)
            ) {
                return None;
            }
            let rep_index = journal.index(rep.source_index(), rep.source_range().start)?;
            let rep_payload = rep.payload_bytes(data, sources)?;
            let mut rep_at = 0;
            let rep_support_ref = allocation_reference(&rep_payload, &mut rep_at)?;
            if resolve_ref(journal, rep_index, rep_support_ref) != Some(carrier) {
                return None;
            }
        }
        for &(edge_val, edge_enc) in owner_refs[1..support_slot].iter().step_by(2) {
            let edge_ref = AllocationReference {
                value: edge_val,
                encoding: edge_enc,
            };
            let edge = resolve_ref(journal, owner_index, edge_ref)?;
            if edge.family() != ConsolidatedFamily::B || edge.class() != 0x5e {
                return None;
            }
        }
    }
    Some(carrier)
}

fn unique_5f_carriers<'a>(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    records: &'a [ConsolidatedRecord],
    journal: &AllocationJournal<'a>,
) -> Unique5fCarriers<'a> {
    let mut carriers = HashMap::<u64, Option<(usize, &'a ConsolidatedRecord)>>::new();
    let mut rejected_tags = HashSet::<u64>::new();
    for (face_index, record) in records.iter().enumerate() {
        if record.family() != ConsolidatedFamily::B || record.class() != 0x5f {
            continue;
        }
        let Some(face_tag) = journal.absolute_address(face_index) else {
            continue;
        };
        if crate::families::b2::records::b2_face_nodes_5f_from_records(
            data,
            std::slice::from_ref(record),
        )
        .next()
        .is_some()
        {
            rejected_tags.insert(face_tag);
            continue;
        }
        let Some(payload) = record.payload_bytes(data, sources) else {
            rejected_tags.insert(face_tag);
            continue;
        };
        let Some(carrier) = validate_counted_5f_carrier(
            data, sources, journal, face_index, &payload,
        )
        .or_else(|| validate_oriented_5f_carrier(data, sources, journal, face_index, &payload)) else {
            rejected_tags.insert(face_tag);
            continue;
        };
        carriers
            .entry(face_tag)
            .and_modify(|slot| *slot = None)
            .or_insert(Some((face_index, carrier)));
    }
    Unique5fCarriers {
        carriers,
        rejected_tags,
    }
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
        let empty_journal = AllocationJournal::with_sources(&[], &[], &[]);
        recover_missing_plane_normals(
            &[],
            &[],
            &[],
            &empty_journal,
            &brep,
            &surface_records,
            (&mut normals, &mut inferred),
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
    fn u32_a34_degree4_multispan_uses_interior_two_and_charges_a_loss() {
        fn frame(v_knots: &[f64], v_poles: usize, explicit: Option<&[u32]>) -> Vec<u8> {
            let mut payload = Vec::new();
            payload.extend_from_slice(&5_u32.to_le_bytes());
            payload.extend_from_slice(&2_u32.to_le_bytes());
            payload.push(0x04);
            for knot in [0.0_f64, 10.0] {
                payload.extend_from_slice(&knot.to_le_bytes());
            }
            payload.push(0x01);
            payload.extend_from_slice(&4_u32.to_le_bytes());
            payload.extend_from_slice(
                &u32::try_from(v_knots.len())
                    .expect("knot count")
                    .to_le_bytes(),
            );
            payload.push(0x04);
            for knot in v_knots {
                payload.extend_from_slice(&knot.to_le_bytes());
            }
            if let Some(multiplicities) = explicit {
                payload.push(0x00);
                for multiplicity in multiplicities {
                    payload.extend_from_slice(&multiplicity.to_le_bytes());
                }
            } else {
                payload.push(0x01);
            }
            payload.extend_from_slice(&[0x00, 0x00]);
            for index in 0..6 * v_poles {
                let u = f64::from(u32::try_from(index / v_poles).expect("u index"));
                let v = f64::from(u32::try_from(index % v_poles).expect("v index"));
                for value in [u, v, 0.0] {
                    payload.extend_from_slice(&value.to_le_bytes());
                }
            }
            for span in [1_u16, 1, 1, 2] {
                payload.extend_from_slice(&span.to_le_bytes());
            }
            let v_max = *v_knots.last().expect("v knots");
            for value in [0.0_f64, 10.0, 0.0, v_max, 1.0, 0.0, 1.0, 0.0] {
                payload.extend_from_slice(&value.to_le_bytes());
            }
            payload.extend_from_slice(&[0x00; 76]);
            payload.extend_from_slice(&[0xfe, 0xff, 0xfe, 0xff]);
            let mut record = vec![0xa5, 0x03, 0x34];
            record.extend_from_slice(
                &u32::try_from(payload.len())
                    .expect("payload length fits in u32")
                    .to_le_bytes(),
            );
            record.push(0x05);
            record.extend_from_slice(&payload);
            record
        }

        fn decode(bytes: &[u8]) -> (Option<NurbsSurface>, crate::nurbs::LaneRefusals) {
            let records = crate::wire::records::consolidated_records(bytes);
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let policy = cadmpeg_core::decode::DecodePolicy::service();
            let (ctx, _) =
                cadmpeg_core::decode::DecodeContext::from_root_bytes(bytes, &arena, &policy)
                    .expect("test context");
            let mut refusal = crate::nurbs::LaneRefusals::new();
            let surface =
                super::decode_u32_nurbs_surface(&ctx, bytes, &[], &records[0], &mut refusal)
                    .expect("no resource error");
            (surface, refusal)
        }

        let (surface, mut refusal) = decode(&frame(&[0.0, 1.0, 3.0], 7, None));
        let surface = surface.expect("degree-4 multi-span surface");
        assert_eq!(surface.u_degree(), 5);
        assert_eq!(surface.v_degree(), 4);
        assert_eq!((surface.u_count(), surface.v_count()), (6, 7));
        assert_eq!(
            surface.v_knots().as_slice(),
            &[0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 3.0, 3.0, 3.0, 3.0, 3.0]
        );
        let code = crate::loss::CatiaLossCode::GeometryNurbsDegree4InteriorInferred
            .note("")
            .code;
        let notes = refusal.take_notes();
        assert!(notes.iter().any(|note| note.code == code));
        assert_eq!(notes.len(), 1);

        let (single, mut single_refusal) = decode(&frame(&[0.0, 3.0], 5, None));
        let single = single.expect("single-span degree-4 surface");
        assert_eq!(single.v_count(), 5);
        assert!(single_refusal.take_notes().is_empty());

        let (clamped, mut clamped_refusal) = decode(&frame(&[0.0, 1.0, 3.0], 6, None));
        assert!(clamped.is_none());
        assert!(clamped_refusal.take_notes().is_empty());

        let (explicit, mut explicit_refusal) =
            decode(&frame(&[0.0, 1.0, 3.0], 7, Some(&[5, 2, 5])));
        let explicit = explicit.expect("explicit degree-4 multiplicities");
        assert_eq!(explicit.v_count(), 7);
        assert!(explicit_refusal.take_notes().is_empty());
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

    #[test]
    fn u32_bspline_pcurve_supports_0x00_knot_marker_and_explicit_multiplicities() {
        const TOL: f64 = 1.0e-12;
        let mut payload = vec![0x05, 0x00, 0x00];
        payload.extend_from_slice(&3_u32.to_le_bytes()); // degree 3
        payload.extend_from_slice(&3_u32.to_le_bytes()); // 3 distinct knots
        payload.push(0x00);
        payload.extend_from_slice(&3_u32.to_le_bytes()); // flag/count u32le
        for knot in [0.0_f64, 1.0, 2.0] {
            payload.extend_from_slice(&knot.to_le_bytes());
        }
        payload.push(0x00); // explicit multiplicities [4, 2, 4] -> 10 - 4 = 6 poles
        for mult in [4_u32, 2, 4] {
            payload.extend_from_slice(&mult.to_le_bytes());
        }
        for i in 0..6 {
            payload.extend_from_slice(&(f64::from(i)).to_le_bytes());
            payload.extend_from_slice(&(f64::from(i) * 0.5).to_le_bytes());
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
        let (support_ref, nurbs, range) =
            super::decode_u32_bspline_pcurve_payload(&payload).expect("0x21 explicit mults");
        assert_eq!(records.len(), 1);
        assert_eq!(support_ref.value, 1);
        assert_eq!(nurbs.degree(), 3);
        assert_eq!(nurbs.control_points().len(), 6);
        assert!((range[0] - 0.0).abs() < TOL);
        assert!((range[1] - 2.0).abs() < TOL);
    }

    #[test]
    fn unproven_0x25_dual_carrier_0x82_is_refused() {
        let mut dpl = vec![0x82, 0x05, 0x05, 0x0a, 0x05, 0x00];
        for v in [0.0_f64, 1.0, 0.01, 0.0, 1.0] {
            dpl.extend_from_slice(&v.to_le_bytes());
        }
        let mut stream = vec![0xb2, 0x03, 0x25, u8::try_from(dpl.len()).unwrap(), 0x05];
        stream.extend_from_slice(&dpl);
        let records = crate::wire::records::consolidated_records(&stream);
        let journal = AllocationJournal::new(&records);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&stream, &arena, &policy)
                .expect("test context");
        let empty_a5 = HashMap::new();
        let empty_planes = HashMap::new();
        let empty_cyl = HashMap::new();
        let empty_cone = HashMap::new();
        let empty_sph = HashMap::new();
        let empty_tor = HashMap::new();
        let empty_curves = HashMap::new();
        let empty_offsets = HashMap::new();
        let empty_jets = HashMap::new();
        let resolver = CarrierResolver {
            ctx: &ctx,
            data: &stream,
            sources: &[],
            journal: &journal,
            a5_by_pos: &empty_a5,
            a5_multi_extent_cache: std::cell::RefCell::new(HashMap::new()),
            b2_planes: &empty_planes,
            b2_cylinders: &empty_cyl,
            b2_cones: &empty_cone,
            b2_spheres: &empty_sph,
            b2_tori: &empty_tor,
            b2_nurbs_curves: &empty_curves,
            b2_offsets: &empty_offsets,
            compact_jets: &empty_jets,
        };
        let mut refusal = crate::nurbs::LaneRefusals::new();
        assert!(resolver
            .decode_3d_curve(0, &records[0], None, &mut refusal, 0)
            .expect("no resource error")
            .is_none());
    }

    #[test]
    fn revolve_nurbs_curve_produces_exact_rational_quarter_and_full_turns() {
        use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
        const TOL: f64 = 1.0e-9;
        let line = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(5.0, 0.0, 0.0), Point3::new(5.0, 0.0, 10.0)],
            None,
            false,
        )
        .expect("line profile");
        let quarter = super::revolve_nurbs_curve(
            &line,
            Point3::new(0.0, 0.0, 0.0),
            UnitVector3::Z_AXIS,
            [0.0, std::f64::consts::FRAC_PI_2],
            [0.0, std::f64::consts::FRAC_PI_2],
        )
        .expect("quarter revolution");
        assert_eq!(quarter.v_degree(), 2);
        assert_eq!(quarter.v_count(), 3);
        let mid = eval::decode::nurbs_surface_point(
            EvaluationAdmission::Standard,
            &quarter,
            0.5,
            std::f64::consts::FRAC_PI_4,
        )
        .expect("midpoint")
        .get();
        let expected_xy = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
        assert!((mid.x - expected_xy).abs() < TOL);
        assert!((mid.y - expected_xy).abs() < TOL);
        assert!((mid.z - 5.0).abs() < TOL);

        // Preserve non-zero stored angular lower bound and scale in V knots while revolving [0, span].
        let shifted = super::revolve_nurbs_curve(
            &line,
            Point3::new(0.0, 0.0, 0.0),
            UnitVector3::Z_AXIS,
            [0.0, std::f64::consts::FRAC_PI_2],
            [1.0, 1.0 + std::f64::consts::PI],
        )
        .expect("shifted revolution");
        assert_eq!(shifted.v_knots().first().copied(), Some(1.0));
        assert_eq!(
            shifted.v_knots().last().copied(),
            Some(1.0 + std::f64::consts::PI)
        );
        let at_start =
            eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, &shifted, 0.5, 1.0)
                .expect("start point")
                .get();
        assert!((at_start.x - 5.0).abs() < TOL && at_start.y.abs() < TOL);
    }

    #[test]
    fn decode_axis_mask_cylinder_and_offset_tails() {
        const TOL: f64 = 1.0e-12;
        // Axis-mask cylinder: mask 0x2e (stored bits 0, 4 => u=(1,0,0), v=(0,1,0), axis=+Z)
        let mut cyl = Vec::new();
        for v in [10.0_f64, 20.0, 30.0] {
            cyl.extend_from_slice(&v.to_le_bytes());
        }
        cyl.push(0x2e);
        for v in [
            1.0_f64,
            1.0,
            5.0,
            0.0,
            std::f64::consts::TAU * 5.0,
            -2.0,
            2.0,
        ] {
            cyl.extend_from_slice(&v.to_le_bytes());
        }
        cyl.push(0x07);
        let decoded = super::decode_axis_mask_cylinder(&cyl).expect("axis-mask cylinder");
        assert!((decoded.radius().get() - 5.0).abs() < TOL);
        assert!((decoded.frame().axis().as_raw().z - 1.0).abs() < TOL);

        // Two-ref B_30 offset tail: aux_ref=0x05, dist=-2.5, tag=0x15, u=[0,10], v=[-5,5]
        let mut off = vec![0x09, 0x05];
        off.extend_from_slice(&(-2.5_f64).to_le_bytes());
        off.push(0x15);
        for v in [0.0_f64, 10.0, -5.0, 5.0] {
            off.extend_from_slice(&v.to_le_bytes());
        }
        let (dist, u, v) = super::parse_offset_tail(&off, 1).expect("two-ref offset tail");
        assert!((dist + 2.5).abs() < TOL);
        assert!((u[0] - 0.0).abs() < TOL && (u[1] - 10.0).abs() < TOL);
        assert!((v[0] + 5.0).abs() < TOL && (v[1] - 5.0).abs() < TOL);
    }

    #[test]
    fn decode_compact_bspline_pcurve_handles_1a_and_3a_explicit_multiplicities() {
        // 0x1a form: 1 span, degree 1, 2 knots, 2 poles
        let mut p1a = vec![0x05, 0x1a, 0x05];
        p1a.extend_from_slice(&1.0_f64.to_le_bytes());
        p1a.extend_from_slice(&[0x05, 0x09, 0x0c]);
        for v in [0.0_f64, 1.0, 0.0, 0.0, 1.0, 2.0] {
            p1a.extend_from_slice(&v.to_le_bytes());
        }
        let (sref, nurbs, range) =
            super::decode_compact_bspline_pcurve_payload(&p1a).expect("0x1a pcurve");
        assert_eq!(sref.value, 1);
        assert_eq!(nurbs.degree(), 1);
        assert_eq!(nurbs.control_points().len(), 2);
        assert!((range[1] - 1.0).abs() < 1.0e-12);

        // 0x3a form with explicit multiplicities (0x04): 3 knots, mults [2, 1, 2] -> 3 poles
        let mut p3a = vec![0x05, 0x3a, 0x05];
        p3a.extend_from_slice(&2.0_f64.to_le_bytes());
        p3a.extend_from_slice(&[0x05, 0x0d, 0x04]);
        for k in [0.0_f64, 1.0, 2.0] {
            p3a.extend_from_slice(&k.to_le_bytes());
        }
        // Explicit compact-int multiplicities: 2 (0x09), 1 (0x05), 2 (0x09)
        p3a.extend_from_slice(&[0x09, 0x05, 0x09]);
        for v in [0.0_f64, 0.0, 1.0, 1.0, 2.0, 0.0] {
            p3a.extend_from_slice(&v.to_le_bytes());
        }
        p3a.push(0x01); // trailing flag
        let (_, nurbs3a, range3a) =
            super::decode_compact_bspline_pcurve_payload(&p3a).expect("0x3a explicit pcurve");
        assert_eq!(nurbs3a.degree(), 1);
        assert_eq!(nurbs3a.control_points().len(), 3);
        assert!((range3a[1] - 2.0).abs() < 1.0e-12);

        // 0x1a form with explicit multiplicities (0x04): degree 5, 4 knots, mults [6, 2, 3, 6] -> 11 poles
        let mut p1a_explicit = vec![0x05, 0x1a, 0x0d];
        p1a_explicit.extend_from_slice(&3.0_f64.to_le_bytes());
        p1a_explicit.extend_from_slice(&[0x15, 0x11, 0x04]);
        for k in [0.0_f64, 1.0, 2.0, 3.0] {
            p1a_explicit.extend_from_slice(&k.to_le_bytes());
        }
        // Multiplicities [6, 2, 3, 6] encoded as compact_uint (4n+1): 0x19, 0x09, 0x0d, 0x19
        p1a_explicit.extend_from_slice(&[0x19, 0x09, 0x0d, 0x19]);
        for i in 0..11 {
            p1a_explicit.extend_from_slice(&(f64::from(i)).to_le_bytes());
            p1a_explicit.extend_from_slice(&(f64::from(i) * 0.25).to_le_bytes());
        }
        let (_, nurbs1a_exp, range1a_exp) =
            super::decode_compact_bspline_pcurve_payload(&p1a_explicit)
                .expect("0x1a explicit pcurve");
        assert_eq!(nurbs1a_exp.degree(), 5);
        assert_eq!(nurbs1a_exp.control_points().len(), 11);
        assert_eq!(nurbs1a_exp.knots().len(), 17);
        assert!((range1a_exp[1] - 3.0).abs() < 1.0e-12);

        // 0x1e single-span cubic pcurve (no explicit span_count byte)
        let mut p1e = vec![0x05, 0x1e];
        p1e.extend_from_slice(&2.0_f64.to_le_bytes());
        p1e.extend_from_slice(&[0x0d, 0x09, 0x0c]);
        for k in [0.0_f64, 2.0] {
            p1e.extend_from_slice(&k.to_le_bytes());
        }
        for i in 0..4 {
            p1e.extend_from_slice(&(f64::from(i)).to_le_bytes());
            p1e.extend_from_slice(&(f64::from(i) * 0.5).to_le_bytes());
        }
        let (_, nurbs1e, range1e) =
            super::decode_compact_bspline_pcurve_payload(&p1e).expect("0x1e cubic pcurve");
        assert_eq!(nurbs1e.degree(), 3);
        assert_eq!(nurbs1e.control_points().len(), 4);
        assert!((range1e[1] - 2.0).abs() < 1.0e-12);

        // 0x1e single-span degree-2 and degree-4 pcurves decode; non-extended 0x1e rejects >2 knots.
        for deg in [2u32, 4u32] {
            let mut p1e_deg = vec![0x05, 0x1e];
            p1e_deg.extend_from_slice(&1.0_f64.to_le_bytes());
            p1e_deg.extend_from_slice(&[u8::try_from(deg * 4 + 1).expect("deg"), 0x09, 0x0c]);
            for k in [0.0_f64, 1.0] {
                p1e_deg.extend_from_slice(&k.to_le_bytes());
            }
            for i in 0..=deg {
                p1e_deg.extend_from_slice(&f64::from(i).to_le_bytes());
                p1e_deg.extend_from_slice(&0.5_f64.to_le_bytes());
            }
            let (_, nurbs_deg, _) = super::decode_compact_bspline_pcurve_payload(&p1e_deg)
                .expect("0x1e single-span degree 2/4");
            assert_eq!(nurbs_deg.degree(), deg);
            assert_eq!(
                nurbs_deg.control_points().len(),
                usize::try_from(deg + 1).expect("poles")
            );
        }
        let mut p1e_three_knots = vec![0x05, 0x1e];
        p1e_three_knots.extend_from_slice(&2.0_f64.to_le_bytes());
        p1e_three_knots.extend_from_slice(&[0x0d, 0x0d, 0x0c]);
        for k in [0.0_f64, 1.0, 2.0] {
            p1e_three_knots.extend_from_slice(&k.to_le_bytes());
        }
        for i in 0..5 {
            p1e_three_knots.extend_from_slice(&f64::from(i).to_le_bytes());
            p1e_three_knots.extend_from_slice(&0.0_f64.to_le_bytes());
        }
        assert!(super::decode_compact_bspline_pcurve_payload(&p1e_three_knots).is_none());
    }

    #[test]
    fn compact_0x16_explicit_multiplicities_and_owned_0x20_jets() {
        // Degree-5 A_16 with marker 0x04, 4 knots [10, 20, 35, 43], mults [6, 2, 3, 6] -> 11 poles
        let mut payload = vec![0x15, 0x11, 0x04];
        for k in [10.0_f64, 20.0, 35.0, 43.0] {
            payload.extend_from_slice(&k.to_le_bytes());
        }
        payload.extend_from_slice(&[0x19, 0x09, 0x0d, 0x19]);
        payload.push(0x01);
        for i in 0..11 {
            payload.extend_from_slice(&(f64::from(i) * 2.0).to_le_bytes());
            payload.extend_from_slice(&(f64::from(i)).to_le_bytes());
            payload.extend_from_slice(&0.0_f64.to_le_bytes());
        }
        payload.extend_from_slice(&[0x05, 0x0d]);
        for v in [0.0_f64, 8.0, 1.0, 0.0] {
            payload.extend_from_slice(&v.to_le_bytes());
        }
        payload.extend_from_slice(&[0x00, 0x07]);
        let mut frame = vec![0xa5, 0x03, 0x16];
        frame.extend_from_slice(
            &u32::try_from(payload.len())
                .expect("payload fits u32")
                .to_le_bytes(),
        );
        frame.push(0x05);
        frame.extend_from_slice(&payload);
        let records = crate::wire::records::consolidated_records(&frame);
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let curve = super::decode_compact_nurbs_curve(&frame, &[], &records[0], &mut refusal)
            .expect("decoded explicit-multiplicity A_16 curve");
        assert_eq!(curve.degree(), 5);
        assert_eq!(curve.control_points().len(), 11);
        assert_eq!(curve.knots().len(), 17);
        assert!(refusal.take_notes().is_empty());

        // Owned A_20 jet with 4-byte [0x07, 0x01, 0x01, 0x00] trailer
        let mut owned_jet = crate::test_support::test_a5a8::a5_pcurve_stream();
        owned_jet.extend([0x01, 0x01, 0x00]);
        let length = u32::try_from(owned_jet.len() - 8).expect("small frame");
        owned_jet[3..7].copy_from_slice(&length.to_le_bytes());
        let jet_records = crate::wire::records::consolidated_records(&owned_jet);
        let collected = super::collect_compact_jets(&owned_jet, &jet_records);
        assert_eq!(collected.len(), 1);
        let jet = collected.get(&0).expect("owned A_20 jet collected");
        assert_eq!(jet.tail, vec![0x07, 0x01, 0x01, 0x00]);

        // Wide owned A_20 jet with 260 sites (0x0104), extrap 0x08 0x11, and recorded
        // `owned_pcurve_wide_channel_header` (`14 <K:u16le>` = `[0x14, 0x04, 0x01]`).
        let count = 260usize;
        let mut wide_pl = vec![0x05, 0x15, 0x08, 0x04, 0x01, 0x08, 0x11];
        for i in 0..count {
            let knot = f64::from(u32::try_from(i).expect("index fits u32"));
            wide_pl.extend_from_slice(&knot.to_le_bytes());
        }
        let header_offset = wide_pl.len();
        wide_pl.extend_from_slice(&[0x14, 0x04, 0x01]);
        // u, v, du, dv lanes
        for lane in 0..4 {
            for i in 0..count {
                let val = if lane == 0 {
                    f64::from(u32::try_from(i).expect("index fits u32"))
                } else if lane == 2 {
                    1.0
                } else {
                    0.0
                };
                wide_pl.extend_from_slice(&val.to_le_bytes());
            }
        }
        wide_pl.push(0x05);
        // ddu, ddv lanes
        for _ in 0..(2 * count) {
            wide_pl.extend_from_slice(&0.0_f64.to_le_bytes());
        }
        wide_pl.extend_from_slice(&0.0_f64.to_le_bytes());
        wide_pl.extend_from_slice(&259.0_f64.to_le_bytes());
        wide_pl.extend_from_slice(&[0x07, 0x01, 0x01, 0x00]);
        let mut wide_frame = vec![0xa5, 0x03, 0x20];
        wide_frame.extend_from_slice(
            &u32::try_from(wide_pl.len())
                .expect("payload fits u32")
                .to_le_bytes(),
        );
        wide_frame.push(0x05);
        wide_frame.extend_from_slice(&wide_pl);
        let wide_records = crate::wire::records::consolidated_records(&wide_frame);
        let wide_collected = super::collect_compact_jets(&wide_frame, &wide_records);
        let wide_jet = wide_collected.get(&0).expect("wide extrap A_20 collected");
        assert_eq!(wide_jet.sites.len(), count);
        assert_eq!(wide_jet.extrapolation_sites, 4);
        assert_eq!(wide_jet.tail, vec![0x07, 0x01, 0x01, 0x00]);

        // Mismatched wide channel header `[0x14, 0x04, 0x11]` (`K = 0x1104 != 260`) is refused.
        let mut mismatched_frame = wide_frame.clone();
        mismatched_frame[8 + header_offset + 2] = 0x11;
        let mismatched_records = crate::wire::records::consolidated_records(&mismatched_frame);
        assert!(super::collect_compact_jets(&mismatched_frame, &mismatched_records).is_empty());
    }

    fn b2_frame(class: u8, token: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![
            0xb2,
            0x03,
            class,
            u8::try_from(payload.len()).unwrap(),
            token,
        ];
        out.extend_from_slice(payload);
        out
    }

    fn a5_frame(class: u8, token: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0xa5, 0x03, class];
        out.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
        out.push(token);
        out.extend_from_slice(payload);
        out
    }

    fn u32_bilinear_patch() -> Vec<u8> {
        let mut payload = Vec::new();
        for _ in 0..2 {
            payload.extend_from_slice(&1_u32.to_le_bytes());
            payload.extend_from_slice(&2_u32.to_le_bytes());
            payload.push(0x04);
            payload.extend_from_slice(&0.0_f64.to_le_bytes());
            payload.extend_from_slice(&1.0_f64.to_le_bytes());
            payload.push(0x01);
        }
        payload.extend_from_slice(&0_u16.to_le_bytes());
        for point in [
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
        ] {
            for value in point {
                payload.extend_from_slice(&f64::to_le_bytes(value));
            }
        }
        let mut tail = vec![0_u8; 152];
        tail[0..2].copy_from_slice(&1_u16.to_le_bytes());
        tail[2..4].copy_from_slice(&1_u16.to_le_bytes());
        tail[4..6].copy_from_slice(&1_u16.to_le_bytes());
        tail[6..8].copy_from_slice(&1_u16.to_le_bytes());
        for (index, value) in [0.0_f64, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0]
            .into_iter()
            .enumerate()
        {
            tail[8 + index * 8..16 + index * 8].copy_from_slice(&value.to_le_bytes());
        }
        tail[148..152].copy_from_slice(&[0xfe, 0xff, 0xfe, 0xff]);
        payload.extend_from_slice(&tail);
        payload
    }

    fn uv_line_payload(support_ref: u8) -> Vec<u8> {
        let mut out = vec![support_ref, 0x00, 0x00];
        for v in [0.0_f64, 0.0, 1.0, 0.0, 0.0, 1.0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    #[test]
    fn bind_journal_standard_surfaces_skips_compact_5f_nodes_and_requires_owner_closure() {
        use cadmpeg_ir::document::CadIr;
        use cadmpeg_ir::geometry::{Surface, SurfaceGeometry};
        use cadmpeg_ir::ids::SurfaceId;

        // 1) Compact 3-dialect face node `82 05 03 05` (and `82 04 5d 03 05`):
        //    plane at addr 1 (0x05), face at addr 2 (0x05) with payload `82 05 03 05`.
        let stream = [
            b2_frame(0x27, 0x05, &[0x08, 0xef, 0x1d]),
            b2_frame(0x5f, 0x05, &[0x82, 0x05, 0x03, 0x05]),
        ]
        .concat();
        let records = crate::wire::records::consolidated_records(&stream);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&stream, &arena, &policy)
                .expect("context");
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(Surface {
            id: SurfaceId::mint("catia:test:surf#0").expect("id"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: Some(
                crate::assemble::cgm_source_key("carrier", format_args!("{:06x}", 2)).expect("key"),
            ),
        });
        let mut annotations = AnnotationBuilder::new();
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let j1 = AllocationJournal::with_sources(&stream, &[], &records);
        let bound = bind_journal_standard_surfaces(
            &ctx,
            &mut ir,
            &mut annotations,
            JournalCarrierSource {
                data: &stream,
                sources: &[],
                records: &records,
                journal: &j1,
                a5_carriers: &[],
            },
            &mut refusal,
        )
        .expect("no resource error");
        assert_eq!(bound, 0);
        assert!(matches!(
            ir.geometry.surfaces[0].geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None })
        ));
        let notes = refusal.take_notes();
        assert!(notes.iter().any(|n| n.code
            == crate::loss::CatiaLossCode::GeometryUnresolvedCarriers
                .note("")
                .code));

        // 2) `82 04 5d 03 05` is also skipped cleanly as a compact face node.
        let mut padded = vec![b2_frame(0x27, 0x05, &[0x08, 0xef, 0x1d])]; // addr 1
        for _ in 0..0x5c {
            padded.push(b2_frame(0x18, 0x05, &[0x05, 0x01]));
        }
        padded.push(b2_frame(0x5f, 0x05, &[0x82, 0x04, 0x5d, 0x03, 0x05])); // addr 0x5e
        let padded_stream = padded.concat();
        let padded_records = crate::wire::records::consolidated_records(&padded_stream);
        let (ctx2, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&padded_stream, &arena, &policy)
                .expect("context");
        let mut ir2 = CadIr::empty();
        ir2.geometry.surfaces.push(Surface {
            id: SurfaceId::mint("catia:test:surf#1").expect("id"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: Some(
                crate::assemble::cgm_source_key("carrier", format_args!("{:06x}", 0x5e))
                    .expect("key"),
            ),
        });
        let mut annotations2 = AnnotationBuilder::new();
        let mut refusal2 = crate::nurbs::LaneRefusals::new();
        let j2 = AllocationJournal::with_sources(&padded_stream, &[], &padded_records);
        let bound2 = bind_journal_standard_surfaces(
            &ctx2,
            &mut ir2,
            &mut annotations2,
            JournalCarrierSource {
                data: &padded_stream,
                sources: &[],
                records: &padded_records,
                journal: &j2,
                a5_carriers: &[],
            },
            &mut refusal2,
        )
        .expect("no resource error");
        assert_eq!(bound2, 0);
        assert!(matches!(
            ir2.geometry.surfaces[0].geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None })
        ));
        assert!(refusal2.take_notes().iter().any(|n| n.code
            == crate::loss::CatiaLossCode::GeometryUnresolvedCarriers
                .note("")
                .code));

        // 3) Valid counted 0x5f (`0x83` with 2 distinct B:0x62 owners) + backward header delta (`0x03`):
        //    [0] addr 2 (tok 0x09): b2 03 27 plane
        //    [1] addr 6 (tok 0x11): b2 03 18 dummy
        //    [2] addr 5 (tok 0x03, delta -1): b2 03 18 rep -> dist to addr 2 = 3 (0x0d)
        //    [3] addr 7 (tok 0x09): b2 03 5e edge
        //    [4] addr 8 (tok 0x05): b2 03 5f face (carrier dist 6 = 0x19, owners 0x03/0x07, term 0x05)
        //    [5] addr 9 (tok 0x05): b2 03 62 owner0 (rep dist 4=0x11, edge dist 2=0x09, carrier dist 7=0x1d)
        //    [6] addr 10 (tok 0x05): b2 03 62 owner1 (rep dist 5=0x15, edge dist 3=0x0d, carrier dist 8=0x21)
        let valid_stream = [
            b2_frame(0x27, 0x09, &[0x08, 0xef, 0x1d]),
            b2_frame(0x18, 0x11, &[0x05, 0x01]),
            b2_frame(0x18, 0x03, &uv_line_payload(0x0d)),
            b2_frame(0x5e, 0x09, &[0x03, 0x03, 0x03, 0x03, 0x03, 0x21]),
            b2_frame(0x5f, 0x05, &[0x83, 0x19, 0x03, 0x07, 0x05]),
            b2_frame(0x62, 0x05, &[0x85, 0x11, 0x09, 0x11, 0x09, 0x1d, 0x01]),
            b2_frame(0x62, 0x05, &[0x85, 0x15, 0x0d, 0x15, 0x0d, 0x21, 0x01]),
        ]
        .concat();
        let valid_records = crate::wire::records::consolidated_records(&valid_stream);
        let (ctx3, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&valid_stream, &arena, &policy)
                .expect("context");
        let mut ir3 = CadIr::empty();
        ir3.geometry.surfaces.push(Surface {
            id: SurfaceId::mint("catia:test:surf#2").expect("id"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: Some(
                crate::assemble::cgm_source_key("carrier", format_args!("{:06x}", 8)).expect("key"),
            ),
        });
        let mut annotations3 = AnnotationBuilder::new();
        let mut refusal3 = crate::nurbs::LaneRefusals::new();
        let j3 = AllocationJournal::with_sources(&valid_stream, &[], &valid_records);
        let bound3 = bind_journal_standard_surfaces(
            &ctx3,
            &mut ir3,
            &mut annotations3,
            JournalCarrierSource {
                data: &valid_stream,
                sources: &[],
                records: &valid_records,
                journal: &j3,
                a5_carriers: &[],
            },
            &mut refusal3,
        )
        .expect("no resource error");
        assert_eq!(bound3, 1);
        assert!(matches!(
            ir3.geometry.surfaces[0].geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
        ));
        let notes3 = refusal3.take_notes();
        assert!(notes3.iter().any(|n| {
            n.code
                == crate::loss::CatiaLossCode::SourceAllocationBackwardDeltaInferred
                    .note("")
                    .code
        }));
    }

    #[test]
    fn bind_journal_standard_surfaces_transfers_oriented_5f_class34_carriers() {
        use cadmpeg_ir::document::CadIr;
        use cadmpeg_ir::geometry::{Surface, SurfaceGeometry};
        use cadmpeg_ir::ids::SurfaceId;

        let stream = [
            a5_frame(0x34, 0x05, &u32_bilinear_patch()),
            b2_frame(0x5f, 0x05, &[0x82, 0x05, 0x03, 0x01, 0x00]),
        ]
        .concat();
        let records = crate::wire::records::consolidated_records(&stream);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&stream, &arena, &policy)
                .expect("context");
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(Surface {
            id: SurfaceId::mint("catia:test:surf#oriented").expect("id"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: Some(
                crate::assemble::cgm_source_key("carrier", format_args!("{:06x}", 2)).expect("key"),
            ),
        });
        let mut annotations = AnnotationBuilder::new();
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let journal = AllocationJournal::with_sources(&stream, &[], &records);
        let bound = bind_journal_standard_surfaces(
            &ctx,
            &mut ir,
            &mut annotations,
            JournalCarrierSource {
                data: &stream,
                sources: &[],
                records: &records,
                journal: &journal,
                a5_carriers: &[],
            },
            &mut refusal,
        )
        .expect("no resource error");
        assert_eq!(bound, 1);
        assert!(matches!(
            ir.geometry.surfaces[0].geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
        ));

        let plane_stream = [
            b2_frame(0x27, 0x05, &[0x08, 0xef, 0x1d]),
            b2_frame(0x5f, 0x05, &[0x82, 0x05, 0x03, 0x01, 0x00]),
        ]
        .concat();
        let plane_records = crate::wire::records::consolidated_records(&plane_stream);
        let (ctx_plane, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&plane_stream, &arena, &policy)
                .expect("context");
        let mut ir_plane = CadIr::empty();
        ir_plane.geometry.surfaces.push(Surface {
            id: SurfaceId::mint("catia:test:surf#oriented-plane").expect("id"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: Some(
                crate::assemble::cgm_source_key("carrier", format_args!("{:06x}", 2)).expect("key"),
            ),
        });
        let mut annotations_plane = AnnotationBuilder::new();
        let mut refusal_plane = crate::nurbs::LaneRefusals::new();
        let journal_plane = AllocationJournal::with_sources(&plane_stream, &[], &plane_records);
        let bound_plane = bind_journal_standard_surfaces(
            &ctx_plane,
            &mut ir_plane,
            &mut annotations_plane,
            JournalCarrierSource {
                data: &plane_stream,
                sources: &[],
                records: &plane_records,
                journal: &journal_plane,
                a5_carriers: &[],
            },
            &mut refusal_plane,
        )
        .expect("no resource error");
        assert_eq!(bound_plane, 0);
        assert!(matches!(
            ir_plane.geometry.surfaces[0].geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None })
        ));
    }

    #[test]
    fn a5_03_39_guide_record_returns_none_until_tail_is_settled() {
        let mut payload = Vec::new();
        // K=2, degree=5, K=2, marker 0x0c, knots [0, 1], 3*(2*6) f64s, 48-byte tail
        payload.extend_from_slice(&[0x09, 0x15, 0x09, 0x0c]);
        for k in [0.0_f64, 1.0] {
            payload.extend_from_slice(&k.to_le_bytes());
        }
        payload.push(0x01);
        for _ in 0..18 {
            payload.extend_from_slice(&0.0_f64.to_le_bytes());
            payload.extend_from_slice(&0.0_f64.to_le_bytes());
        }
        payload.extend_from_slice(&[0u8; 48]);
        let mut frame = vec![0xa5, 0x03, 0x39];
        frame.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
        frame.push(0x05);
        frame.extend_from_slice(&payload);
        let records = crate::wire::records::consolidated_records(&frame);
        let journal = AllocationJournal::new(&records);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&frame, &arena, &policy)
                .expect("ctx");
        let empty_a5 = HashMap::new();
        let empty_planes = HashMap::new();
        let empty_cyl = HashMap::new();
        let empty_cone = HashMap::new();
        let empty_sph = HashMap::new();
        let empty_tor = HashMap::new();
        let empty_curves = HashMap::new();
        let empty_offsets = HashMap::new();
        let empty_jets = HashMap::new();
        let resolver = CarrierResolver {
            ctx: &ctx,
            data: &frame,
            sources: &[],
            journal: &journal,
            a5_by_pos: &empty_a5,
            a5_multi_extent_cache: std::cell::RefCell::new(HashMap::new()),
            b2_planes: &empty_planes,
            b2_cylinders: &empty_cyl,
            b2_cones: &empty_cone,
            b2_spheres: &empty_sph,
            b2_tori: &empty_tor,
            b2_nurbs_curves: &empty_curves,
            b2_offsets: &empty_offsets,
            compact_jets: &empty_jets,
        };
        let mut refusal = crate::nurbs::LaneRefusals::new();
        assert!(resolver
            .resolve_surface_and_chart(0, &records[0], &mut refusal, 0)
            .expect("no error")
            .is_none());
    }

    #[test]
    fn b2_03_2c_extrusion_skips_0x81_lead_applies_v_bounds_and_rejects_unstated_controls() {
        use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};

        // [0] addr 1: b2 03 16 degree-1 line from (0,0,0) to (10,0,0) over [0, 10]
        let mut curve_pl = vec![0x05, 0x09, 0x0c];
        for k in [0.0_f64, 10.0] {
            curve_pl.extend_from_slice(&k.to_le_bytes());
        }
        curve_pl.push(0x01);
        for v in [0.0_f64, 0.0, 0.0, 10.0, 0.0, 0.0] {
            curve_pl.extend_from_slice(&v.to_le_bytes());
        }
        curve_pl.extend_from_slice(&[0x05, 0x05]);
        for v in [0.0_f64, 10.0, 1.0, 0.0] {
            curve_pl.extend_from_slice(&v.to_le_bytes());
        }
        curve_pl.extend_from_slice(&[0x00, 0x07]);

        let make_extrusion = |lead_81: bool, v0: f64, v1: f64, tail: &[u8]| -> Vec<u8> {
            let mut pl = Vec::new();
            if lead_81 {
                pl.push(0x81);
            }
            pl.push(0x05); // backward 1 -> curve
            for v in [0.0_f64, 0.0, 1.0, 0.0, 5.0, 1.0, 0.0, v0, v1] {
                pl.extend_from_slice(&v.to_le_bytes());
            }
            pl.extend_from_slice(tail);
            [b2_frame(0x16, 0x05, &curve_pl), b2_frame(0x2c, 0x05, &pl)].concat()
        };

        let stream = make_extrusion(true, 2.0, 6.0, &[0x05, 0x05]);
        let records = crate::wire::records::consolidated_records(&stream);
        let journal = AllocationJournal::new(&records);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&stream, &arena, &policy)
                .expect("ctx");
        let empty_a5 = HashMap::new();
        let empty_planes = HashMap::new();
        let empty_cyl = HashMap::new();
        let empty_cone = HashMap::new();
        let empty_sph = HashMap::new();
        let empty_tor = HashMap::new();
        let empty_curves = HashMap::new();
        let empty_offsets = HashMap::new();
        let empty_jets = HashMap::new();
        let resolver = CarrierResolver {
            ctx: &ctx,
            data: &stream,
            sources: &[],
            journal: &journal,
            a5_by_pos: &empty_a5,
            a5_multi_extent_cache: std::cell::RefCell::new(HashMap::new()),
            b2_planes: &empty_planes,
            b2_cylinders: &empty_cyl,
            b2_cones: &empty_cone,
            b2_spheres: &empty_sph,
            b2_tori: &empty_tor,
            b2_nurbs_curves: &empty_curves,
            b2_offsets: &empty_offsets,
            compact_jets: &empty_jets,
        };
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let Some(ResolvedJournalSurface::Extrusion {
            directrix_range,
            solved,
            ..
        }) = resolver
            .decode_extrusion(1, &records[1], &mut refusal, 0)
            .expect("no error")
        else {
            panic!("expected extrusion");
        };
        assert_eq!(directrix_range, Some([2.0, 6.0]));
        let p_start =
            eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, &solved, 2.0, 0.0)
                .expect("start point")
                .get();
        let p_end =
            eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, &solved, 6.0, 5.0)
                .expect("end point")
                .get();
        assert!((p_start.x - 2.0).abs() < 1.0e-3);
        assert!((p_end.x - 6.0).abs() < 1.0e-3 && (p_end.z - 5.0).abs() < 1.0e-3);

        // Scaled control `05 11`, descending V `[6.0, 2.0]`, and unstated 8-byte tail are rejected.
        for bad_stream in [
            make_extrusion(true, 2.0, 6.0, &[0x05, 0x11]),
            make_extrusion(true, 6.0, 2.0, &[0x05, 0x05]),
            make_extrusion(true, 2.0, 6.0, &[0u8; 8]),
        ] {
            let bad_records = crate::wire::records::consolidated_records(&bad_stream);
            let bad_journal = AllocationJournal::new(&bad_records);
            let (bad_ctx, _) =
                cadmpeg_core::decode::DecodeContext::from_root_bytes(&bad_stream, &arena, &policy)
                    .expect("ctx");
            let bad_resolver = CarrierResolver {
                ctx: &bad_ctx,
                data: &bad_stream,
                sources: &[],
                journal: &bad_journal,
                a5_by_pos: &empty_a5,
                a5_multi_extent_cache: std::cell::RefCell::new(HashMap::new()),
                b2_planes: &empty_planes,
                b2_cylinders: &empty_cyl,
                b2_cones: &empty_cone,
                b2_spheres: &empty_sph,
                b2_tori: &empty_tor,
                b2_nurbs_curves: &empty_curves,
                b2_offsets: &empty_offsets,
                compact_jets: &empty_jets,
            };
            assert!(bad_resolver
                .decode_extrusion(1, &bad_records[1], &mut refusal, 0)
                .expect("no error")
                .is_none());
        }
    }

    #[test]
    fn axis_mask_cylinder_directrix_carries_radius_chart_and_u32_curve_bounds_knots() {
        use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};

        // [0] addr 1: axis-mask cylinder radius=10.0
        let mut cyl = Vec::new();
        for v in [0.0_f64, 0.0, 0.0] {
            cyl.extend_from_slice(&v.to_le_bytes());
        }
        cyl.push(0x2e);
        for v in [
            1.0_f64,
            1.0,
            10.0,
            0.0,
            std::f64::consts::TAU * 10.0,
            -5.0,
            5.0,
        ] {
            cyl.extend_from_slice(&v.to_le_bytes());
        }
        cyl.push(0x07);

        // [1] addr 2: b2 03 21 pcurve on cylinder (support_ref=0x05 -> backward 1) from (0,0) to (10,0)
        let mut pcurve = vec![0x05, 0x00, 0x00];
        pcurve.extend_from_slice(&1_u32.to_le_bytes());
        pcurve.extend_from_slice(&2_u32.to_le_bytes());
        pcurve.push(0x04);
        for k in [0.0_f64, 1.0] {
            pcurve.extend_from_slice(&k.to_le_bytes());
        }
        pcurve.push(0x01);
        for v in [0.0_f64, 0.0, 10.0, 0.0] {
            pcurve.extend_from_slice(&v.to_le_bytes());
        }

        let stream = [b2_frame(0x28, 0x05, &cyl), b2_frame(0x21, 0x05, &pcurve)].concat();
        let records = crate::wire::records::consolidated_records(&stream);
        let journal = AllocationJournal::new(&records);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&stream, &arena, &policy)
                .expect("ctx");
        let empty_a5 = HashMap::new();
        let empty_planes = HashMap::new();
        let empty_cyl = HashMap::new();
        let empty_cone = HashMap::new();
        let empty_sph = HashMap::new();
        let empty_tor = HashMap::new();
        let empty_curves = HashMap::new();
        let empty_offsets = HashMap::new();
        let empty_jets = HashMap::new();
        let resolver = CarrierResolver {
            ctx: &ctx,
            data: &stream,
            sources: &[],
            journal: &journal,
            a5_by_pos: &empty_a5,
            a5_multi_extent_cache: std::cell::RefCell::new(HashMap::new()),
            b2_planes: &empty_planes,
            b2_cylinders: &empty_cyl,
            b2_cones: &empty_cone,
            b2_spheres: &empty_sph,
            b2_tori: &empty_tor,
            b2_nurbs_curves: &empty_curves,
            b2_offsets: &empty_offsets,
            compact_jets: &empty_jets,
        };
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let (lifted, _) = resolver
            .decode_3d_curve(1, &records[1], None, &mut refusal, 0)
            .expect("no error")
            .expect("lifted axis-mask cylinder directrix");
        let p_end = eval::decode::curve_point(
            EvaluationAdmission::Standard,
            &CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(lifted)),
            1.0,
        )
        .expect("endpoint")
        .get();
        assert!((p_end.x - 10.0 * 1.0_f64.cos()).abs() < 1.0e-3);
        assert!((p_end.y - 10.0 * 1.0_f64.sin()).abs() < 1.0e-3);

        // Oversized distinct knot count on u32le 0x16 returns Ok(None) without allocating.
        let mut oversized = Vec::new();
        oversized.extend_from_slice(&64_u32.to_le_bytes());
        oversized.extend_from_slice(&2_000_000_u32.to_le_bytes());
        let mut bad_frame = vec![0xa5, 0x03, 0x16];
        bad_frame.extend_from_slice(&u32::try_from(oversized.len()).unwrap().to_le_bytes());
        bad_frame.push(0x05);
        bad_frame.extend_from_slice(&oversized);
        let bad_records = crate::wire::records::consolidated_records(&bad_frame);
        assert!(super::decode_u32_nurbs_curve(
            &ctx,
            &bad_frame,
            &[],
            &bad_records[0],
            &mut refusal
        )
        .expect("no resource error")
        .is_none());
    }

    #[test]
    fn extract_isoparametric_nurbs_curve_matches_bicubic_rational_patch_exactly() {
        use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
        use cadmpeg_ir::geometry::nurbs::{
            NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis, WeightedPole3,
        };
        use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
        use cadmpeg_ir::scalar::NonZeroReal;

        const TOL: f64 = 1.0e-11;
        // 4x4 bicubic rational Bezier patch on [0, 10] x [-6, 6]
        let u_knots = vec![0.0, 0.0, 0.0, 0.0, 10.0, 10.0, 10.0, 10.0];
        let v_knots = vec![-6.0, -6.0, -6.0, -6.0, 6.0, 6.0, 6.0, 6.0];
        let mut rows = Vec::new();
        for i in 0..4 {
            let mut row = Vec::new();
            let u_val = f64::from(i) * (10.0 / 3.0);
            for j in 0..4 {
                let v_val = -6.0 + f64::from(j) * 4.0;
                let z = 0.05 * u_val * u_val - 0.1 * v_val * v_val + 0.02 * u_val * v_val;
                let w = 1.0 + 0.15 * f64::from((i + j) % 3);
                row.push(WeightedPole3 {
                    point: Point3::new(u_val, v_val, z),
                    weight: NonZeroReal::new(w).expect("positive weight"),
                });
            }
            rows.push(row);
        }
        let surface = NurbsSurface::new(
            NurbsSurfaceAxis::new(3, u_knots, false),
            NurbsSurfaceAxis::new(3, v_knots, false),
            NurbsPoleGrid::Rational { rows },
            false,
        )
        .expect("bicubic rational patch");

        // Constant-v trimmed isoparametric curve: v = -2.5, u in [2.0, 8.5]
        let iso_u = super::extract_isoparametric_nurbs_curve(&surface, [2.0, -2.5], [8.5, -2.5])
            .expect("trimmed u iso-curve");
        assert_eq!(iso_u.degree(), 3);
        let iso_u_geom = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(iso_u));
        for step in 0..=8 {
            let u = 2.0 + (8.5 - 2.0) * (f64::from(step) / 8.0);
            let p_curve = eval::decode::curve_point(EvaluationAdmission::Standard, &iso_u_geom, u)
                .expect("iso u point")
                .get();
            let p_surf =
                eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, &surface, u, -2.5)
                    .expect("surface point")
                    .get();
            assert!(
                p_curve.distance(p_surf) < TOL,
                "constant-v iso mismatch at u={u}: {}",
                p_curve.distance(p_surf)
            );
        }

        // Constant-u trimmed isoparametric curve: u = 6.0, v in [-4.0, 3.0]
        let iso_v = super::extract_isoparametric_nurbs_curve(&surface, [6.0, -4.0], [6.0, 3.0])
            .expect("trimmed v iso-curve");
        assert_eq!(iso_v.degree(), 3);
        let iso_v_geom = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(iso_v));
        for step in 0..=8 {
            let v = -4.0 + 7.0 * (f64::from(step) / 8.0);
            let p_curve = eval::decode::curve_point(EvaluationAdmission::Standard, &iso_v_geom, v)
                .expect("iso v point")
                .get();
            let p_surf =
                eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, &surface, 6.0, v)
                    .expect("surface point")
                    .get();
            assert!(
                p_curve.distance(p_surf) < TOL,
                "constant-u iso mismatch at v={v}: {}",
                p_curve.distance(p_surf)
            );
        }
    }

    #[test]
    fn decode_b2_spatial_circle_arc_and_revolve_into_hemisphere() {
        use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
        use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

        const TOL: f64 = 1.0e-11;
        let radius = 6.0_f64;
        let center = Point3::new(10.0, -4.0, 2.0);
        // Semicircle in XZ plane from +Z through +X to -Z (arc-length [0, pi*R])
        let mut payload = Vec::with_capacity(112);
        for v in [
            center.x,
            center.y,
            center.z,
            0.0,
            0.0,
            1.0,
            1.0,
            0.0,
            0.0,
            radius,
            0.0,
            std::f64::consts::PI * radius,
            1.0,
            -std::f64::consts::FRAC_PI_2 * radius,
        ] {
            payload.extend_from_slice(&v.to_le_bytes());
        }
        let arc = super::decode_b2_spatial_circle_arc(&payload, None).expect("decoded B_0f arc");
        assert_eq!(arc.degree(), 2);
        assert_eq!(arc.control_points().len(), 5);

        let arc_geom = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(arc.clone()));
        let mid_arc = eval::decode::curve_point(
            EvaluationAdmission::Standard,
            &arc_geom,
            std::f64::consts::FRAC_PI_2 * radius,
        )
        .expect("arc midpoint")
        .get();
        assert!(mid_arc.distance(Point3::new(center.x + radius, center.y, center.z)) < TOL);

        let hemi = super::revolve_nurbs_curve(
            &arc,
            center,
            UnitVector3::Z_AXIS,
            [std::f64::consts::PI, std::f64::consts::TAU],
            [std::f64::consts::PI, std::f64::consts::TAU],
        )
        .expect("revolved hemisphere");
        let apex = eval::decode::nurbs_surface_point(
            EvaluationAdmission::Standard,
            &hemi,
            std::f64::consts::FRAC_PI_2 * radius,
            1.5 * std::f64::consts::PI,
        )
        .expect("hemisphere apex")
        .get();
        assert!(apex.distance(Point3::new(center.x, center.y - radius, center.z)) < TOL);
    }

    #[test]
    fn fit_adaptive_rolling_ball_surface_handles_high_station_count() {
        use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
        use cadmpeg_ir::geometry::blends::{
            RollingBallJetDerivative, RollingBallJetSite, RollingBallJetStation,
            RollingBallJetStations,
        };
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        use cadmpeg_ir::scalar::FiniteReal;
        use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

        // 120 stations (> MAX_NATIVE_FIT_STATIONS=64) along a winding spine with R=5, theta=1.6 rad
        let count = 120usize;
        let radius = 5.0_f64;
        let theta = 1.6_f64;
        let half = 0.5 * theta;
        let mut stations = Vec::with_capacity(count);
        for idx in 0..count {
            let u_param = f64::from(u32::try_from(idx).expect("idx")) * 2.5;
            let freq = 0.02_f64;
            let sin_val = (freq * u_param).sin();
            let cos_val = (freq * u_param).cos();
            let y_pos = 10.0 * sin_val;
            let dy = 10.0 * freq * cos_val;
            let ddy = -10.0 * freq * freq * sin_val;
            let center = Point3::new(u_param, y_pos, radius);
            let l1 = Point3::new(
                u_param,
                y_pos - radius * half.sin(),
                radius * (1.0 - half.cos()),
            );
            let l2 = Point3::new(
                u_param,
                y_pos + radius * half.sin(),
                radius * (1.0 - half.cos()),
            );
            let d1 = FiniteVector3::from_components(
                FiniteReal::new(1.0).expect("1"),
                FiniteReal::new(dy).expect("dy"),
                FiniteReal::ZERO,
            );
            let d2 = FiniteVector3::from_components(
                FiniteReal::ZERO,
                FiniteReal::new(ddy).expect("ddy"),
                FiniteReal::ZERO,
            );
            stations.push(RollingBallJetStation {
                knot: FiniteReal::new(u_param).expect("knot"),
                multiplicity: 6,
                site: RollingBallJetSite {
                    first_limit: FinitePoint3::new(l1).expect("l1"),
                    second_limit: FinitePoint3::new(l2).expect("l2"),
                    center: FinitePoint3::new(center).expect("center"),
                    angle: FiniteReal::new(theta).expect("theta"),
                    first_derivative: RollingBallJetDerivative {
                        first_limit: d1,
                        second_limit: d1,
                        center: d1,
                        angle: FiniteReal::ZERO,
                    },
                    second_derivative: RollingBallJetDerivative {
                        first_limit: d2,
                        second_limit: d2,
                        center: d2,
                        angle: FiniteReal::ZERO,
                    },
                },
            });
        }
        let u_hi = stations.last().expect("last").knot.get();
        let def = ProceduralSurfaceDefinition::RollingBallJet(
            RollingBallJetStations::from_parts(5, stations).expect("valid rolling-ball stations"),
        );
        let fitted = super::fit_adaptive_rolling_ball_surface(&def, [0.0, u_hi])
            .expect("adaptive rolling-ball surface");
        assert_eq!(fitted.u_degree(), 3);
        assert_eq!(fitted.v_degree(), 5);
        for ui in 0..=20 {
            let u = u_hi * (f64::from(ui) / 20.0);
            for vi in 0..=10 {
                let v = f64::from(vi) / 10.0;
                let exact = eval::rolling_ball_jet_point(&def, u, v)
                    .expect("exact point")
                    .get();
                let approx =
                    eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, &fitted, u, v)
                        .expect("fitted point")
                        .get();
                assert!(
                    exact.distance(approx) <= 0.0005,
                    "fit error at u={u}, v={v}: {}",
                    exact.distance(approx)
                );
            }
        }
    }
}
