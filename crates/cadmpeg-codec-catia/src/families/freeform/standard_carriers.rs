// SPDX-License-Identifier: Apache-2.0
//! Direct standard-face carrier decoding through the consolidated allocation journal.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, ResourceLimit, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationStorage;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::legacy_cache::{FitTolerance, LegacyCache};
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    ExtrusionSurfaceConstruction, OffsetSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, RecordBounds, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{FiniteVector, OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::AnnotationBuilder;

use crate::analytic::charts::CylinderChart;
use crate::analytic::ChartMap;
use crate::checked::ExactUnitVector3;
use crate::families::a5a8::records::{
    a39_guide_and_limits, rolling_ball_site, A5GuideCurve, FreeformSurface, GuideLimits,
    EPS_OWNED_ROLLING_BALL,
};
use crate::families::b2::records::{
    b2_cone_geometry, b2_cones_from_records, b2_sphere_geometry, b2_spheres_from_records,
    b2_tori_from_records, b2_torus_geometry,
};
use crate::families::chamfer::{ChamferParameters, ChamferResultKind};
use crate::families::chart_curve::ChartCurve;
use crate::families::consolidated::allocation::AllocationJournal;
use crate::families::consolidated::owner_closure::{counted_face_references, surface_carrier};
use crate::families::consolidated::plane_record::plane_record;
use crate::families::knot_lane::{
    limit_ordinals, surface_limits_resolve, HeaderWidth, KnotLane, SplineAxis,
};
use crate::families::offset_record::{OffsetRecord, OffsetScalars};
use crate::families::spline_record::{space_spline_from_record, ChartSpline};
use crate::families::standard::records::{
    standard_face_bounds, AnalyticSurfaceKind, StandardSurfaceRecord,
};
use crate::nurbs::DOMAIN_TOLERANCE;
use crate::wire::bytes::{allocation_reference, compact_int, f64_le, AllocationReference};
use crate::wire::records::{ConsolidatedFamily, ConsolidatedRecord, SourceExtent};

use super::rolling_ball_patch::{fit_profile, pcurve_seed_knots};
use super::weighted_plane::lift_plane_pcurve;
use super::{consolidated_jet_pcurve, ConsolidatedCarrierChart};

mod loop_chart;

use loop_chart::{extended, LoopChart};

const PLANE_BOUNDS_TOLERANCE_MM: f64 = 0.05;
const ZERO_EXTENT_TOLERANCE_MM: f64 = 1.0e-5;
const NONZERO_EXTENT_MIN_MM: f64 = 1.0e-3;
const DIRECTRIX_FIT_TOLERANCE_MM: f64 = 0.0005;
const MIN_REVOLUTION_SPAN_RAD: f64 = 1.0e-9;
const REVOLUTION_FULL_TURN_TOLERANCE_RAD: f64 = 1.0e-6;
// resource-cap: MAX_ALIAS_DEPTH = 2
const MAX_ALIAS_DEPTH: usize = 8;
// resource-cap: MAX_JET_KNOTS = 2
const MAX_JET_KNOTS: usize = 4096;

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
    journal: &AllocationJournal<'_>,
    face_carriers: &Unique5fCarriers<'_>,
    (brep, surface_records): (&[u8], &[StandardSurfaceRecord]),
    (normals, inferred_normals): (&mut HashMap<u32, FiniteVector<3>>, &mut HashSet<u32>),
    refusal: &mut crate::nurbs::LaneRefusals,
) -> HashMap<u32, PlaneSurface> {
    let mut all_bounds_min = [f64::INFINITY; 3];
    let mut all_bounds_max = [f64::NEG_INFINITY; 3];
    let mut parsed_bounds = Vec::new();
    // discarded-value: best-effort preallocation; pushes below preserve behavior
    let _ = parsed_bounds.try_reserve_exact(surface_records.len());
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
        if let Some(Some((_, carrier))) = face_carriers.carriers.get(&u64::from(prefix.target)) {
            if let Some(plane) = resolve_b2_plane(data, sources, journal, carrier, 0, refusal) {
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
    Offset(OffsetSurface),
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

struct OffsetSurface {
    source_pos: usize,
    base_pos: usize,
    base_tag: Option<u64>,
    base_geom: SolvedSurfaceGeometry,
    distance: f64,
    solved: SolvedSurfaceGeometry,
    fit_tolerance: Option<f64>,
}

#[derive(Clone, Copy)]
pub(in crate::families) struct JournalCarrierSource<'a> {
    pub data: &'a [u8],
    pub sources: &'a [Vec<SourceExtent>],
    pub records: &'a [ConsolidatedRecord],
    pub journal: &'a AllocationJournal<'a>,
    pub face_carriers: &'a Unique5fCarriers<'a>,
    pub a5_carriers: &'a [FreeformSurface],
    pub tables: &'a FileCarrierTables,
}

/// Bind unresolved standard freeform faces directly from their `b2 03 5f`
/// allocation-journal carriers (`a5 03 34` NURBS, `a5 03 32` rolling-ball
/// jets, `b2 03 2c` extrusions, `b2 03 30`/`31` offsets, and consolidated
/// analytics).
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
        face_carriers,
        a5_carriers,
        tables,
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
    } = face_carriers;
    if face_carriers.is_empty() && rejected_tags.is_empty() {
        return Ok(0);
    }

    let a5_by_pos = a5_by_pos(a5_carriers);
    let resolver = tables
        .get(data, records)
        .resolver(ctx, data, sources, journal, &a5_by_pos);

    let mut support_surfaces = HashMap::<usize, Vec<(SolvedSurfaceGeometry, SurfaceId)>>::new();
    let mut new_surfaces = Vec::<Surface>::new();
    let mut admitted_offsets = HashSet::<usize>::new();
    let mut bound: usize = 0;

    for surface in &mut ir.geometry.surfaces {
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
        let chart = records
            .get(*face_index)
            .and_then(|face| LoopChart::of_face(data, sources, journal, *face_index, face));
        resolver.bound_offsets.borrow_mut().clear();
        let mut resolved = resolver.resolve_journal_surface(carrier, chart.as_ref(), refusal, 0)?;
        if resolved.is_none() && chart.is_some() {
            resolver.bound_offsets.borrow_mut().clear();
            resolved = resolver.resolve_journal_surface(carrier, None, refusal, 0)?;
        }
        let Some(resolved) = resolved else {
            continue;
        };
        match resolved {
            ResolvedJournalSurface::Solved(geometry) => {
                surface.geometry = SurfaceGeometry::Solved(geometry);
                annotations.derived(&surface.id, "geometry")?;
            }
            ResolvedJournalSurface::Offset(OffsetSurface {
                source_pos,
                base_pos,
                base_tag,
                base_geom,
                distance,
                solved,
                fit_tolerance,
            }) => {
                let Some(distance_real) = FiniteReal::new(distance) else {
                    continue;
                };
                let supports = support_surfaces.entry(base_pos).or_default();
                let support_id = if let Some((_, existing)) =
                    supports.iter().find(|(geometry, _)| *geometry == base_geom)
                {
                    existing.clone()
                } else {
                    let id = if supports.is_empty() {
                        crate::resource::compose_index_id(
                            &cadmpeg_ir::identity_namespace!(
                                "catia",
                                "standard",
                                "journal-offset-support"
                            ),
                            base_pos,
                            SurfaceId::mint,
                        )?
                    } else {
                        crate::resource::compose_index_id(
                            &cadmpeg_ir::identity_namespace!(
                                "catia",
                                "standard",
                                "journal-offset-support-extent"
                            ),
                            new_surfaces.len(),
                            SurfaceId::mint,
                        )?
                    };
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
                        source_object: base_tag.and_then(|t| {
                            crate::assemble::cgm_source_key("carrier", format_args!("{t:06x}")).ok()
                        }),
                        ..Surface::new(id.clone(), SurfaceGeometry::Solved(base_geom.clone()))
                    });
                    supports.push((base_geom, id.clone()));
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
                let procedural = ProceduralSurface::new(construction, definition, None);
                surface.geometry = SurfaceGeometry::Solved(solved);
                surface.attach(&procedural).map_err(CodecError::malformed)?;
                ir.geometry.procedural_surfaces.push(procedural);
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
                    source_object: directrix_tag.and_then(|t| {
                        crate::assemble::cgm_source_key("carrier", format_args!("{t:06x}")).ok()
                    }),
                    ..Curve::new(
                        directrix_id.clone(),
                        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(directrix)),
                    )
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
                if let Some(error) = fit_tolerance {
                    refusal.push_directrix_curve_fitted(
                        "extrusion directrix curve",
                        "offset",
                        u64_from_index(source_pos),
                        error,
                        "surface",
                    );
                }
                let cache = fit_tolerance
                    .and_then(|tol| FitTolerance::try_new(tol).ok())
                    .map(LegacyCache::new);
                let definition =
                    ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
                        directrix_id,
                        directrix_range.and_then(IncreasingParameterInterval::new),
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
                let procedural = ProceduralSurface::new(construction, definition, record_bounds);
                surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(solved));
                surface.attach(&procedural).map_err(CodecError::malformed)?;
                ir.geometry.procedural_surfaces.push(procedural);
                annotations.derived(&surface.id, "geometry")?;
            }
        }
        admitted_offsets.extend(resolver.bound_offsets.borrow().iter().copied());
        bound = bound
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("bound standard surface count overflow"))?;
    }
    refusal.remove_offset_supports_unbound(&admitted_offsets);
    ir.geometry.surfaces.extend(new_surfaces);
    Ok(bound)
}

pub(super) fn pcurves_by_pos(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> HashMap<usize, crate::wire::records::ConsolidatedPcurve> {
    [ConsolidatedFamily::A, ConsolidatedFamily::B]
        .into_iter()
        .flat_map(|family| crate::wire::records::family_pcurves_from_records(data, records, family))
        .map(|jet| (jet.pos, jet))
        .collect()
}

fn collect_compact_jets(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> HashMap<usize, crate::wire::records::ConsolidatedPcurve> {
    let mut compact_jets = pcurves_by_pos(data, records);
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

fn a5_by_pos(carriers: &[FreeformSurface]) -> HashMap<usize, &NurbsSurface> {
    carriers
        .iter()
        .map(|surface| (surface.pos, &surface.geometry))
        .collect()
}

#[derive(Default)]
pub(in crate::families) struct FileCarrierTables(std::cell::OnceCell<CarrierTables>);

impl FileCarrierTables {
    pub(super) fn get(&self, data: &[u8], records: &[ConsolidatedRecord]) -> &CarrierTables {
        self.0.get_or_init(|| CarrierTables::build(data, records))
    }
}

pub(super) struct CarrierTables {
    b2_cones: HashMap<usize, crate::analytic::charts::ConeChart>,
    b2_spheres: HashMap<usize, crate::analytic::charts::SphereChart>,
    b2_tori: HashMap<usize, crate::analytic::charts::TorusChart>,
    compact_jets: HashMap<usize, crate::wire::records::ConsolidatedPcurve>,
}

impl CarrierTables {
    pub(super) fn build(data: &[u8], records: &[ConsolidatedRecord]) -> Self {
        let b2_cones = b2_cones_from_records(data, records)
            .map(|cone| (cone.pos, cone))
            .collect();
        let b2_spheres = b2_spheres_from_records(data, records)
            .map(|sphere| (sphere.pos, sphere))
            .collect();
        let b2_tori: HashMap<_, _> = b2_tori_from_records(data, records)
            .map(|torus| (torus.pos, torus))
            .collect();
        let compact_jets = collect_compact_jets(data, records);
        Self {
            b2_cones,
            b2_spheres,
            b2_tori,
            compact_jets,
        }
    }

    pub(super) fn stated<'a>(
        &'a self,
        ctx: &'a DecodeContext<'a>,
        data: &'a [u8],
        sources: &'a [Vec<SourceExtent>],
        a5_by_pos: &'a HashMap<usize, &'a NurbsSurface>,
    ) -> StatedCarriers<'a> {
        StatedCarriers {
            ctx,
            data,
            sources,
            a5_by_pos,
            decoded_a5: std::cell::RefCell::new(HashMap::new()),
            tables: self,
        }
    }

    pub(super) fn resolver<'a>(
        &'a self,
        ctx: &'a DecodeContext<'a>,
        data: &'a [u8],
        sources: &'a [Vec<SourceExtent>],
        journal: &'a AllocationJournal<'a>,
        a5_by_pos: &'a HashMap<usize, &'a NurbsSurface>,
    ) -> CarrierResolver<'a> {
        CarrierResolver {
            ctx,
            data,
            sources,
            journal,
            stated: self.stated(ctx, data, sources, a5_by_pos),
            bound_offsets: std::cell::RefCell::new(Vec::new()),
            compact_jets: &self.compact_jets,
        }
    }
}

#[derive(Default)]
pub(super) struct B2RevolutionMap {
    pub(super) by_pos: HashMap<usize, (SolvedSurfaceGeometry, RationalArc)>,
    /// The offset of the class-`2d` record of each surface, and the turn of
    /// the surface.
    pub(super) by_face_surface: HashMap<SurfaceId, (usize, RationalArc)>,
}

fn turn_over(turn: RationalArc, surface: &NurbsSurface) -> Option<RationalArc> {
    let knots = surface.v_knots().as_slice();
    let domain = [*knots.first()?, *knots.last()?];
    let [[first, last], [start, end]] = [turn.range(), turn.domain()];
    let angles = domain.map(|v| first + (v - start) * ((last - first) / (end - start)));
    RationalArc::circular(angles, domain)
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
        face_carriers,
        a5_carriers,
        tables,
    } = source;
    if !records
        .iter()
        .any(|record| record.family() == ConsolidatedFamily::B && record.class() == 0x2d)
    {
        return Ok(B2RevolutionMap::default());
    }
    let a5_by_pos = a5_by_pos(a5_carriers);
    let resolver = tables
        .get(data, records)
        .resolver(ctx, data, sources, journal, &a5_by_pos);
    let mut by_pos = HashMap::new();
    for record in records {
        if record.family() != ConsolidatedFamily::B || record.class() != 0x2d {
            continue;
        }
        let Some(carrier_index) = journal.index(record.source_index(), record.source_range().start)
        else {
            continue;
        };
        if let Some(decoded) =
            resolver.decode_revolution(carrier_index, record, None, refusal, 0)?
        {
            by_pos.insert(
                record.byte_offset(),
                (SolvedSurfaceGeometry::Nurbs(decoded.0), decoded.1),
            );
        }
    }
    let mut by_face_surface = HashMap::new();
    let face_carriers = &face_carriers.carriers;
    if !face_carriers.is_empty() {
        for surface in &ir.geometry.surfaces {
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(geometry)) = &surface.geometry
            else {
                continue;
            };
            let Some(tag) = source_carrier_tag(surface.source_object.as_ref()) else {
                continue;
            };
            let Some(Some((face_index, carrier))) = face_carriers.get(&tag) else {
                continue;
            };
            let revolution = resolver
                .revolution_record(*face_index, carrier, refusal)
                .and_then(|record| {
                    let pos = record.byte_offset();
                    let (_, turn) = by_pos.get(&pos)?;
                    Some((pos, turn_over(*turn, geometry)?))
                });
            if let Some(revolution) = revolution {
                by_face_surface.insert(surface.id.clone(), revolution);
            }
        }
    }
    Ok(B2RevolutionMap {
        by_pos,
        by_face_surface,
    })
}

pub(in crate::families::freeform) const CHART_TOLERANCE: f64 = 1.0e-9;
pub(in crate::families::freeform) const SPHERE_BRIDGE_RADIUS_RELATIVE_TOLERANCE: f64 = 1.0e-5;

pub(in crate::families::freeform) fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= CHART_TOLERANCE
}

pub(in crate::families::freeform) struct WrapperLookup<'a> {
    pub(super) data: &'a [u8],
    pub(super) sources: &'a [Vec<SourceExtent>],
    pub(super) resolve: &'a dyn Fn(AllocationReference) -> Option<&'a ConsolidatedRecord>,
    /// Returns the immediately preceding record when `reference` is backward
    /// distance 1 and physically contiguous with the wrapper record.
    pub(super) prev_contiguous: &'a dyn Fn(AllocationReference) -> Option<&'a ConsolidatedRecord>,
    /// Whether the contiguous `0x37` `0x88` branch accepts a mapped `A:0x32`
    /// carrier without the `+2` extended sheet trailer.
    pub(super) allow_unextended_mapped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::families::freeform) enum SurfaceWrapper {
    /// Class `0x2e` support alias (`<ref>`) forwarding to another record.
    Alias(AllocationReference),
    /// Class `0x37` `0x87` extended rolling-ball carrier wrapper.
    ExtendedRolling(AllocationReference),
    /// Class `0x37` `0x88` mapped or reference-closed rolling-ball wrapper.
    MappedRolling {
        target: AllocationReference,
        referenced: bool,
    },
    /// Class `0x37` `0x88` spherical wrapper naming a `B:2a` carrier.
    MappedSphere(AllocationReference),
    /// Class `0x37` `0x85` rolling-ball carrier bridge with construction radius.
    RollingBridge {
        target: AllocationReference,
        radius: f64,
    },
    /// Class `0x37` `0x85` analytic bridge with verified target class and radius.
    AnalyticBridge {
        target: AllocationReference,
        class: u8,
        radius: f64,
    },
    /// Class `0x38` `0x82` ruled bridge naming guide and verified profile references.
    RuledBridge {
        guide: AllocationReference,
        profile: AllocationReference,
    },
    /// Class `0x38` `0x81` analytic carrier bridge with verified target class.
    AnalyticClass {
        target: AllocationReference,
        class: u8,
    },
    /// Class `0x3b` `0x85` chamfer bridge with verified target, surface, and curve classes.
    ChamferBridge {
        target: AllocationReference,
        surfaces: [AllocationReference; 2],
        curves: [AllocationReference; 2],
        class: u8,
    },
    /// Counted wrapper whose framing, tail, or target records do not match a
    /// documented grammar; follows the first reference under
    /// `GeometrySurfaceWrapperAssumed`.
    UnverifiedFirstRef {
        target: AllocationReference,
        class: u8,
    },
}

impl SurfaceWrapper {
    pub(in crate::families::freeform) fn first_ref(self) -> AllocationReference {
        match self {
            Self::Alias(target)
            | Self::ExtendedRolling(target)
            | Self::MappedRolling { target, .. }
            | Self::MappedSphere(target)
            | Self::RollingBridge { target, .. }
            | Self::AnalyticBridge { target, .. }
            | Self::AnalyticClass { target, .. }
            | Self::ChamferBridge { target, .. }
            | Self::UnverifiedFirstRef { target, .. } => target,
            Self::RuledBridge { guide, .. } => guide,
        }
    }
}

pub(in crate::families::freeform) fn bridge_radius(
    bytes: &[u8],
    sheet: bool,
) -> Option<(AllocationReference, f64)> {
    if bytes.first()? != &0x85 {
        return None;
    }
    let mut at = 1;
    let carrier = allocation_reference(bytes, &mut at)?;
    for _ in 0..4 {
        allocation_reference(bytes, &mut at)?;
    }
    let mut tail = View::over_retained(bytes.get(at..)?);
    if tail.remaining() == 28 {
        if tail.u16_le()? != 4 || tail.u16_le()? != 1 {
            return None;
        }
        let radius = tail.f64_le()?;
        let s1 = tail.i16_le()?;
        let s2 = tail.i16_le()?;
        let zero = tail.take(8)?;
        let order = tail.u16_le()?;
        let closure = tail.u16_le()?;
        if !matches!(s1, -1 | 1)
            || !matches!(s2, -1 | 1)
            || zero != [0; 8]
            || !matches!(order, 0 | 1)
            || closure != 1
            || !tail.is_empty()
            || !radius.is_finite()
            || radius <= 0.0
        {
            return None;
        }
        return Some((carrier, radius));
    }
    if bytes.get(at)? != &0x11 {
        return None;
    }
    at = at.checked_add(1)?;
    let (radius, controls, terminal) =
        crate::families::b2::records::read_count5_owner_chart_tail(bytes, &mut at)?;
    let valid_controls = if sheet {
        matches!(
            (controls, terminal),
            ([0x01, 0x03], [0x01, 0x09]) | ([0x01 | 0x03 | 0x05, 0x03 | 0x05], [0x01, 0x05])
        )
    } else {
        controls == [0x03, 0x05] && terminal == [0x01, 0x05]
    };
    if at != bytes.len() || !valid_controls {
        return None;
    }
    Some((carrier, radius.get()))
}

fn ruled_bridge(bytes: &[u8]) -> Option<[AllocationReference; 2]> {
    if bytes.first() != Some(&0x82) {
        return None;
    }
    let mut at = 1;
    let guide = allocation_reference(bytes, &mut at)?;
    let profile = allocation_reference(bytes, &mut at)?;
    let mut view = View::over_retained(bytes.get(at..)?);
    if view.take(3)? != [0x05, 0x01, 0x01] || !view.f64_le()?.is_finite() {
        return None;
    }
    UnitVector3::new(Vector3::new(view.f64_le()?, view.f64_le()?, view.f64_le()?))?;
    let mut range = || IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?]);
    range()?;
    range()?;
    (view.remaining() == 0).then_some([guide, profile])
}

fn carrier_bridge(bytes: &[u8]) -> Option<(AllocationReference, u8)> {
    if bytes.first() != Some(&0x81) {
        return None;
    }
    let mut at = 1;
    let carrier = allocation_reference(bytes, &mut at)?;
    let mut view = View::over_retained(bytes.get(at..)?);
    let control = view.take(3)?;
    if matches!(control, [0x05, 0x01 | 0x05, 0x09]) && view.is_empty() {
        return Some((carrier, 0x29));
    }
    if !matches!(control, [0x05, 0x01 | 0x05, 0x05]) || !near(view.f64_le()?, 1.0) {
        return None;
    }
    IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?])?;
    let u = view.f64_le()?;
    let v = view.f64_le()?;
    if !(u.is_finite() && near(v, 1.0) || near(u.hypot(v), 1.0)) {
        return None;
    }
    IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?])?;
    view.is_empty().then_some((carrier, 0x27))
}

fn analytic_bridge(bytes: &[u8]) -> Option<(AllocationReference, u8, f64)> {
    if bytes.first()? != &0x85 {
        return None;
    }
    let mut at = 1;
    let carrier = allocation_reference(bytes, &mut at)?;
    for _ in 0..4 {
        allocation_reference(bytes, &mut at)?;
    }
    let tail = bytes.get(at..)?;
    if tail.len() == 28 {
        let mut view = View::over_retained(tail);
        let class = match view.u16_le()? {
            1 => 0x28,
            2 => 0x2b,
            3 => 0x2a,
            _ => return None,
        };
        if view.u16_le()? != 1 {
            return None;
        }
        let radius = cadmpeg_ir::scalar::PositiveLength::new(view.f64_le()?)?;
        let s1 = view.i16_le()?;
        let s2 = view.i16_le()?;
        let zero = view.take(8)?;
        let order = view.u16_le()?;
        let closure = view.u16_le()?;
        if !matches!(s1, -1 | 1)
            || !matches!(s2, -1 | 1)
            || zero != [0; 8]
            || !matches!(order, 0 | 1)
            || !(closure == 1 || (class == 0x2a && closure == 4))
            || !view.is_empty()
        {
            return None;
        }
        return Some((carrier, class, radius.get()));
    }
    let mut view = View::over_retained(tail);
    let class = match view.u8()? {
        0x05 => 0x28,
        0x09 => 0x2b,
        0x0d => 0x2a,
        _ => return None,
    };
    if view.u8()? != 0x05 {
        return None;
    }
    let radius = cadmpeg_ir::scalar::PositiveLength::new(view.f64_le()?)?;
    if !matches!(
        (class, view.take(2)?),
        (0x28, [0x01, 0x03 | 0x05]) | (_, [0x03 | 0x05, 0x03 | 0x05])
    ) || view.take(8)? != [0; 8]
        || !matches!(
            (class, view.take(2)?),
            (0x2a, [0x05, 0x81 | 0x09] | [0x01, 0x11 | 0x81]) | (0x28 | 0x2b, [0x01 | 0x05, 0x05])
        )
        || view.remaining() != 0
    {
        return None;
    }
    Some((carrier, class, radius.get()))
}

fn chamfer_bridge(
    bytes: &[u8],
) -> Option<(
    AllocationReference,
    [AllocationReference; 2],
    [AllocationReference; 2],
    u8,
)> {
    if bytes.first()? != &0x85 {
        return None;
    }
    let mut at = 1;
    let target = allocation_reference(bytes, &mut at)?;
    let surfaces = [
        allocation_reference(bytes, &mut at)?,
        allocation_reference(bytes, &mut at)?,
    ];
    let curves = [
        allocation_reference(bytes, &mut at)?,
        allocation_reference(bytes, &mut at)?,
    ];
    let tail_bytes = bytes.get(at..)?;
    let class = if tail_bytes.len() == 29 {
        let mut tail = View::over_retained(tail_bytes);
        let class = match tail.u16_le()? {
            1 => 0x29,
            2 => 0x27,
            _ => return None,
        };
        if !matches!(tail.u16_le()?, 0 | 1)
            || tail.u8()? != 1
            || !matches!(tail.i16_le()?, -1 | 1)
            || !matches!(tail.i16_le()?, -1 | 1)
            || tail.u32_le()? != 4
        {
            return None;
        }
        let _a = FiniteReal::new(tail.f64_le()?)?;
        let _b = FiniteReal::new(tail.f64_le()?)?;
        if !tail.is_empty() {
            return None;
        }
        class
    } else {
        let mut tail = View::over_retained(tail_bytes);
        let controls = tail.take(6)?.try_into().ok()?;
        let scalars = [
            FiniteReal::new(tail.f64_le()?)?,
            FiniteReal::new(tail.f64_le()?)?,
        ];
        if !tail.is_empty() {
            return None;
        }
        match ChamferParameters::decode(controls, scalars)?.result_kind {
            ChamferResultKind::Cone => 0x29,
            ChamferResultKind::Plane => 0x27,
            ChamferResultKind::Ruled => return None,
        }
    };
    Some((target, surfaces, curves, class))
}

fn unverified_first_ref(class: u8, bytes: &[u8]) -> Option<SurfaceWrapper> {
    if !matches!(bytes.first(), Some(0x81..=0x88)) {
        return None;
    }
    let mut at = 1;
    let target = allocation_reference(bytes, &mut at)?;
    Some(SurfaceWrapper::UnverifiedFirstRef { target, class })
}

fn extended_a32(
    lookup: &WrapperLookup<'_>,
    record: &ConsolidatedRecord,
    require_chart_end: bool,
) -> Option<crate::families::a5a8::records::A5FreeformCurve> {
    let jet = crate::families::a5a8::records::a5_rolling_curve_from_record_in_sources(
        lookup.data,
        lookup.sources,
        record,
        true,
        None,
    )?;
    let extended = jet.extended_v_end?;
    (!require_chart_end || extended == jet.chart_v_end).then_some(jet)
}

fn extended_rolling_bridge(bytes: &[u8], lookup: &WrapperLookup<'_>) -> Option<SurfaceWrapper> {
    if bytes.first() != Some(&0x87) {
        return None;
    }
    let mut at = 1;
    let target = allocation_reference(bytes, &mut at)?;
    let carrier = (lookup.resolve)(target)?;
    extended_a32(lookup, carrier, false)?;
    for classes in [
        &[0x2e, 0x38][..],
        &[0x27, 0x30],
        &[0x18, 0x20],
        &[0x18, 0x20],
        &[0x2e, 0x37, 0x38],
        &[0x18, 0x20],
    ] {
        let reference = allocation_reference(bytes, &mut at)?;
        let record = (lookup.resolve)(reference)?;
        if record.family() != ConsolidatedFamily::B || !classes.contains(&record.class()) {
            return None;
        }
    }
    matches!(
        bytes.get(at..)?,
        [
            0x11,
            0x0d,
            3 | 5,
            3 | 5,
            3 | 5,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            1,
            5
        ]
    )
    .then_some(SurfaceWrapper::ExtendedRolling(target))
}

fn mapped_prev_a32(
    lookup: &WrapperLookup<'_>,
    record: &ConsolidatedRecord,
) -> Option<crate::families::a5a8::records::A5FreeformCurve> {
    let jet = crate::families::a5a8::records::a5_rolling_curve_from_record_in_sources(
        lookup.data,
        lookup.sources,
        record,
        true,
        None,
    )?;
    let valid = match jet.extended_v_end {
        Some(extended) => extended == jet.chart_v_end,
        None => lookup.allow_unextended_mapped && jet.has_scalar_map,
    };
    valid.then_some(jet)
}

fn mapped_rolling_bridge(bytes: &[u8], lookup: &WrapperLookup<'_>) -> Option<SurfaceWrapper> {
    if bytes.first() != Some(&0x88) {
        return None;
    }
    let mut at = 1;
    let target = allocation_reference(bytes, &mut at)?;
    let after_first = at;
    if let Some(carrier) = (lookup.prev_contiguous)(target) {
        if (carrier.family(), carrier.class()) == (ConsolidatedFamily::A, 0x32) {
            let mut rest_ok = true;
            for _ in 0..7 {
                if allocation_reference(bytes, &mut at).is_none() {
                    rest_ok = false;
                    break;
                }
            }
            if rest_ok {
                if let Some(
                    [0x11, 0x09, 3, 3, zero @ .., 1, 5] | [0x11, 0x09, 5, 5, zero @ .., 1, 5],
                ) = bytes.get(at..)
                {
                    if zero == [0; 8] && mapped_prev_a32(lookup, carrier).is_some() {
                        return Some(SurfaceWrapper::MappedRolling {
                            target,
                            referenced: false,
                        });
                    }
                }
            }
        }
    }
    let carrier = (lookup.resolve)(target)?;
    if (carrier.family(), carrier.class()) == (ConsolidatedFamily::A, 0x32) {
        let mut at = after_first;
        let mut refs_ok = true;
        for (families, classes) in [
            (&[ConsolidatedFamily::B][..], &[0x30, 0x37][..]),
            (&[ConsolidatedFamily::A], &[0x34]),
            (&[ConsolidatedFamily::A, ConsolidatedFamily::B], &[0x20]),
            (&[ConsolidatedFamily::A, ConsolidatedFamily::B], &[0x20]),
            (&[ConsolidatedFamily::A], &[0x15]),
            (&[ConsolidatedFamily::B], &[0x48]),
            (&[ConsolidatedFamily::A], &[0x48]),
        ] {
            let Some(reference) = allocation_reference(bytes, &mut at) else {
                refs_ok = false;
                break;
            };
            let Some(record) = (lookup.resolve)(reference) else {
                refs_ok = false;
                break;
            };
            if !families.contains(&record.family()) || !classes.contains(&record.class()) {
                refs_ok = false;
                break;
            }
        }
        if refs_ok {
            if let Some([0x11, 0x09, 3 | 5, 3 | 5, zero @ .., 1, 5]) = bytes.get(at..) {
                if zero == [0; 8] && extended_a32(lookup, carrier, true).is_some() {
                    return Some(SurfaceWrapper::MappedRolling {
                        target,
                        referenced: true,
                    });
                }
            }
        }
    }
    if (carrier.family(), carrier.class()) == (ConsolidatedFamily::B, 0x2a) {
        let mut at = after_first;
        for _ in 0..7 {
            allocation_reference(bytes, &mut at)?;
        }
        let [0x0d, 0x09, 3 | 5, 3 | 5, zero @ .., 5, 9] = bytes.get(at..)? else {
            return None;
        };
        if zero == [0; 8] {
            return Some(SurfaceWrapper::MappedSphere(target));
        }
    }
    None
}

fn analytic_radius_matches(
    lookup: &WrapperLookup<'_>,
    record: &ConsolidatedRecord,
    class: u8,
    radius: f64,
) -> bool {
    let Some(payload) = record.payload_bytes(lookup.data, lookup.sources) else {
        return false;
    };
    let pos = record.byte_offset();
    match class {
        0x28 => CylinderChart::read(&payload)
            .is_some_and(|cyl| near(cyl.surface.radius().get(), radius)),
        0x2a => crate::analytic::charts::SphereChart::read(pos, &payload).is_some_and(|sphere| {
            let expected = sphere.construction_radius.get();
            (expected - radius).abs()
                <= SPHERE_BRIDGE_RADIUS_RELATIVE_TOLERANCE * expected.abs().max(radius.abs())
        }),
        0x2b => crate::analytic::charts::TorusChart::read(pos, &payload)
            .is_some_and(|torus| near(torus.minor_radius.get(), radius)),
        _ => false,
    }
}

pub(in crate::families::freeform) fn parse_surface_wrapper(
    class: u8,
    bytes: &[u8],
    lookup: &WrapperLookup<'_>,
) -> Option<SurfaceWrapper> {
    match class {
        0x2e => {
            let lead_81 = bytes.first() == Some(&0x81);
            let mut at = usize::from(lead_81);
            let target = allocation_reference(bytes, &mut at)?;
            if !lead_81 && at == bytes.len() {
                Some(SurfaceWrapper::Alias(target))
            } else {
                Some(SurfaceWrapper::UnverifiedFirstRef { target, class })
            }
        }
        0x37 => {
            if bytes.first() == Some(&0x87) {
                return extended_rolling_bridge(bytes, lookup)
                    .or_else(|| unverified_first_ref(class, bytes));
            }
            if bytes.first() == Some(&0x88) {
                return mapped_rolling_bridge(bytes, lookup)
                    .or_else(|| unverified_first_ref(class, bytes));
            }
            if let Some((target, radius)) = bridge_radius(bytes, true) {
                if (lookup.resolve)(target)
                    .is_some_and(|r| (r.family(), r.class()) == (ConsolidatedFamily::A, 0x32))
                {
                    return Some(SurfaceWrapper::RollingBridge { target, radius });
                }
            }
            if let Some((target, target_class, radius)) = analytic_bridge(bytes) {
                if (lookup.resolve)(target).is_some_and(|r| {
                    r.family() == ConsolidatedFamily::B
                        && r.class() == target_class
                        && analytic_radius_matches(lookup, r, target_class, radius)
                }) {
                    return Some(SurfaceWrapper::AnalyticBridge {
                        target,
                        class: target_class,
                        radius,
                    });
                }
            }
            unverified_first_ref(class, bytes)
        }
        0x38 => {
            if let Some([guide, profile]) = ruled_bridge(bytes) {
                let guide_ok = (lookup.resolve)(guide).is_some();
                let profile_ok = (lookup.resolve)(profile).is_some_and(|r| {
                    matches!(
                        (r.family(), r.class()),
                        (ConsolidatedFamily::A | ConsolidatedFamily::B, 0x20)
                            | (ConsolidatedFamily::B, 0x18 | 0x1a)
                    )
                });
                if guide_ok && profile_ok {
                    return Some(SurfaceWrapper::RuledBridge { guide, profile });
                }
            }
            if let Some((target, target_class)) = carrier_bridge(bytes) {
                if (lookup.resolve)(target).is_some_and(|r| {
                    (r.family(), r.class()) == (ConsolidatedFamily::B, target_class)
                }) {
                    return Some(SurfaceWrapper::AnalyticClass {
                        target,
                        class: target_class,
                    });
                }
            }
            unverified_first_ref(class, bytes)
        }
        0x3b => {
            if let Some((target, surfaces, curves, target_class)) = chamfer_bridge(bytes) {
                let target_ok = (lookup.resolve)(target).is_some_and(|r| {
                    (r.family(), r.class()) == (ConsolidatedFamily::B, target_class)
                });
                let surfaces_ok = surfaces.iter().all(|&reference| {
                    (lookup.resolve)(reference).is_some_and(|r| {
                        matches!(r.class(), 0x27 | 0x28 | 0x29 | 0x30 | 0x38)
                            || (r.family(), r.class()) == (ConsolidatedFamily::B, 0x2e)
                    })
                });
                let curves_ok = curves.iter().all(|&reference| {
                    (lookup.resolve)(reference)
                        .is_some_and(|r| matches!(r.class(), 0x18 | 0x19 | 0x20 | 0x21))
                });
                if target_ok && surfaces_ok && curves_ok {
                    return Some(SurfaceWrapper::ChamferBridge {
                        target,
                        surfaces,
                        curves,
                        class: target_class,
                    });
                }
            }
            unverified_first_ref(class, bytes)
        }
        _ => None,
    }
}

pub(super) fn unwrap_surface_alias_record<'a>(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    journal: &AllocationJournal<'a>,
    mut carrier_index: usize,
    mut carrier: &'a ConsolidatedRecord,
    mut depth: usize,
    mut refusal: Option<&mut crate::nurbs::LaneRefusals>,
) -> Option<(usize, &'a ConsolidatedRecord, usize)> {
    loop {
        if depth > MAX_ALIAS_DEPTH {
            return None;
        }
        let inner_ref = match (carrier.family(), carrier.class()) {
            (ConsolidatedFamily::B, 0x2e | 0x37 | 0x38 | 0x3b) => {
                let payload = carrier.payload_bytes(data, sources)?;
                let resolve = |reference| journal.resolve_reference(carrier_index, reference);
                let prev_contiguous = |reference| journal.prev_contiguous(carrier_index, reference);
                let lookup = WrapperLookup {
                    data,
                    sources,
                    resolve: &resolve,
                    prev_contiguous: &prev_contiguous,
                    allow_unextended_mapped: true,
                };
                let wrapper = parse_surface_wrapper(carrier.class(), &payload, &lookup)?;
                if let SurfaceWrapper::UnverifiedFirstRef { class, .. } = wrapper {
                    if let Some(refusal) = refusal.as_deref_mut() {
                        refusal.push_surface_wrapper_assumed(carrier.byte_offset(), class);
                    }
                }
                wrapper.first_ref()
            }
            _ => return Some((carrier_index, carrier, depth)),
        };
        let inner = journal.resolve_reference(carrier_index, inner_ref)?;
        let next_index = journal.index(inner.source_index(), inner.source_range().start)?;
        carrier = inner;
        carrier_index = next_index;
        depth = depth.checked_add(1)?;
    }
}

struct ResolvedOffset<'a> {
    result: Option<&'a ConsolidatedRecord>,
    support: Option<&'a ConsolidatedRecord>,
    scalars: Option<OffsetScalars>,
}

impl<'a> ResolvedOffset<'a> {
    /// Read the class-`30` or class-`31` `record` at the journal `index`.
    fn read(
        data: &[u8],
        sources: &[Vec<SourceExtent>],
        journal: &AllocationJournal<'a>,
        index: usize,
        record: &ConsolidatedRecord,
    ) -> Option<Self> {
        let offset = OffsetRecord::read(record.class(), &record.payload_bytes(data, sources)?)?;
        let support = journal.resolve_reference(index, offset.support);
        let stated_class = offset.scalars.and_then(|scalars| scalars.result_class);
        let result = offset
            .result
            .and_then(|reference| journal.resolve_reference(index, reference))
            .filter(|record| {
                support.is_none_or(|support| !std::ptr::eq(support, *record))
                    && stated_class.is_none_or(|class| class == (record.family(), record.class()))
            });
        Some(Self {
            result,
            support,
            scalars: offset.scalars,
        })
    }
}

/// The surfaces whose record states them without a reference to another carrier.
pub(super) struct StatedCarriers<'a> {
    ctx: &'a DecodeContext<'a>,
    data: &'a [u8],
    sources: &'a [Vec<SourceExtent>],
    a5_by_pos: &'a HashMap<usize, &'a NurbsSurface>,
    decoded_a5: std::cell::RefCell<HashMap<usize, Option<NurbsSurface>>>,
    tables: &'a CarrierTables,
}

impl StatedCarriers<'_> {
    pub(super) fn resolve(
        &self,
        carrier: &ConsolidatedRecord,
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Result<Option<(SolvedSurfaceGeometry, ConsolidatedCarrierChart)>, CodecError> {
        match (carrier.family(), carrier.class()) {
            (ConsolidatedFamily::A, 0x34) => {
                if let Some(surface) = self.a5_by_pos.get(&carrier.byte_offset()) {
                    return Ok(Some((
                        SolvedSurfaceGeometry::Nurbs((*surface).clone()),
                        ConsolidatedCarrierChart::Identity,
                    )));
                }
                let pos = carrier.byte_offset();
                if let Some(cached) = self.decoded_a5.borrow().get(&pos) {
                    return Ok(cached.clone().map(|surface| {
                        (
                            SolvedSurfaceGeometry::Nurbs(surface),
                            ConsolidatedCarrierChart::Identity,
                        )
                    }));
                }
                let decoded =
                    match crate::families::a5a8::records::a5_surface_from_record_in_sources(
                        self.ctx,
                        self.data,
                        self.sources,
                        carrier,
                        refusal,
                    )?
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
                self.decoded_a5.borrow_mut().insert(pos, decoded.clone());
                Ok(decoded.map(|surface| {
                    (
                        SolvedSurfaceGeometry::Nurbs(surface),
                        ConsolidatedCarrierChart::Identity,
                    )
                }))
            }
            (ConsolidatedFamily::B, 0x27 | 0x39) => Ok(carrier
                .payload_bytes_charged(self.ctx, self.data, self.sources, "catia_carrier_payload")?
                .and_then(|payload| plane_record(&payload))
                .map(|(plane, _)| {
                    (
                        SolvedSurfaceGeometry::Plane(plane),
                        ConsolidatedCarrierChart::Identity,
                    )
                })),
            (ConsolidatedFamily::B, 0x28) => Ok(carrier
                .payload_bytes_charged(self.ctx, self.data, self.sources, "catia_carrier_payload")?
                .and_then(|payload| CylinderChart::read(&payload))
                .map(|cylinder| {
                    (
                        SolvedSurfaceGeometry::Cylinder(cylinder.surface),
                        ConsolidatedCarrierChart::Scaled(cylinder.chart),
                    )
                })),
            (ConsolidatedFamily::B, 0x29) => Ok(self
                .tables
                .b2_cones
                .get(&carrier.byte_offset())
                .and_then(|cone| match b2_cone_geometry(cone) {
                    SurfaceGeometry::Solved(solved) => {
                        Some((solved, ConsolidatedCarrierChart::Scaled(cone.chart())))
                    }
                    SurfaceGeometry::Procedural { .. } => None,
                })),
            (ConsolidatedFamily::B, 0x2a) => Ok(self
                .tables
                .b2_spheres
                .get(&carrier.byte_offset())
                .and_then(|sphere| match b2_sphere_geometry(sphere) {
                    SurfaceGeometry::Solved(solved) => {
                        Some((solved, ConsolidatedCarrierChart::Scaled(sphere.chart())))
                    }
                    SurfaceGeometry::Procedural { .. } => None,
                })),
            (ConsolidatedFamily::B, 0x2b) => Ok(self
                .tables
                .b2_tori
                .get(&carrier.byte_offset())
                .and_then(|torus| match b2_torus_geometry(torus) {
                    SurfaceGeometry::Solved(solved) => {
                        Some((solved, ConsolidatedCarrierChart::Scaled(torus.chart())))
                    }
                    SurfaceGeometry::Procedural { .. } => None,
                })),
            _ => Ok(None),
        }
    }
}

type SweptProfile<'a> = (usize, &'a ConsolidatedRecord, Option<[f64; 2]>);

pub(super) struct CarrierResolver<'a> {
    ctx: &'a DecodeContext<'a>,
    data: &'a [u8],
    sources: &'a [Vec<SourceExtent>],
    journal: &'a AllocationJournal<'a>,
    stated: StatedCarriers<'a>,
    bound_offsets: std::cell::RefCell<Vec<usize>>,
    compact_jets: &'a HashMap<usize, crate::wire::records::ConsolidatedPcurve>,
}

impl<'a> CarrierResolver<'a> {
    fn record_bound_offset(
        &self,
        carrier: &ConsolidatedRecord,
        result: Option<&ConsolidatedRecord>,
    ) {
        let mut offsets = self.bound_offsets.borrow_mut();
        offsets.push(carrier.byte_offset());
        if let Some(result) = result {
            offsets.push(result.byte_offset());
        }
    }

    fn resolved_offset(
        &self,
        index: usize,
        record: &ConsolidatedRecord,
    ) -> Option<ResolvedOffset<'a>> {
        ResolvedOffset::read(self.data, self.sources, self.journal, index, record)
    }

    /// The class-`2d` record whose chart a carrier keeps, through the aliases
    /// of it and the construction uses that name it as their result.
    fn revolution_record(
        &self,
        origin_index: usize,
        carrier: &'a ConsolidatedRecord,
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Option<&'a ConsolidatedRecord> {
        let mut depth = 0;
        let mut index = origin_index;
        let mut record = carrier;
        loop {
            index = self
                .journal
                .index(record.source_index(), record.source_range().start)
                .unwrap_or(index);
            (index, record, depth) = unwrap_surface_alias_record(
                self.data,
                self.sources,
                self.journal,
                index,
                record,
                depth,
                Some(refusal),
            )?;
            match (record.family(), record.class()) {
                (ConsolidatedFamily::B, 0x2d) => return Some(record),
                (ConsolidatedFamily::B, 0x30 | 0x31) => {
                    record = self.resolved_offset(index, record)?.result?;
                    depth = depth.checked_add(1)?;
                }
                _ => return None,
            }
        }
    }

    fn resolve_journal_surface(
        &self,
        carrier: &'a ConsolidatedRecord,
        chart: Option<&LoopChart>,
        refusal: &mut crate::nurbs::LaneRefusals,
        depth: usize,
    ) -> Result<Option<ResolvedJournalSurface>, CodecError> {
        if depth > MAX_ALIAS_DEPTH {
            return Ok(None);
        }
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
            Some(refusal),
        ) else {
            return Ok(None);
        };
        let Some(next_depth) = depth.checked_add(1) else {
            return Ok(None);
        };
        match (carrier.family(), carrier.class()) {
            (ConsolidatedFamily::B, 0x2c) => {
                self.decode_extrusion(carrier_index, carrier, chart, refusal, next_depth)
            }
            (ConsolidatedFamily::B, 0x2d) => Ok(self
                .decode_revolution(carrier_index, carrier, chart, refusal, next_depth)?
                .map(|(surface, _)| {
                    ResolvedJournalSurface::Solved(SolvedSurfaceGeometry::Nurbs(surface))
                })),
            (ConsolidatedFamily::B, 0x3d) => Ok(self
                .decode_surface_copy(carrier_index, carrier, chart, refusal, depth)?
                .map(|(moved, _)| ResolvedJournalSurface::Solved(moved))),
            (ConsolidatedFamily::B, 0x40) => self.decode_ruled(carrier, chart),
            (ConsolidatedFamily::A, 0x39) => Ok(self.decode_guide(carrier, chart).map(|surface| {
                ResolvedJournalSurface::Solved(SolvedSurfaceGeometry::Nurbs(surface))
            })),
            (ConsolidatedFamily::B, 0x30 | 0x31) => {
                let Some(offset) = self.resolved_offset(carrier_index, carrier) else {
                    return Ok(None);
                };
                let mark = self.bound_offsets.borrow().len();
                if let Some(result) = offset.result {
                    let resolved =
                        self.resolve_journal_surface(result, chart, refusal, next_depth)?;
                    if resolved.is_some() {
                        self.record_bound_offset(carrier, Some(result));
                        return Ok(resolved);
                    }
                    self.bound_offsets.borrow_mut().truncate(mark);
                }
                let decoded = self
                    .decode_offset(carrier, &offset, chart, refusal, next_depth)?
                    .map(|(surface, _)| ResolvedJournalSurface::Offset(surface));
                if decoded.is_some() {
                    self.record_bound_offset(carrier, offset.result);
                } else {
                    self.bound_offsets.borrow_mut().truncate(mark);
                }
                Ok(decoded)
            }
            _ => Ok(self
                .resolve_surface_and_chart(carrier, chart, refusal, depth)?
                .map(|(geometry, _)| ResolvedJournalSurface::Solved(geometry))),
        }
    }

    #[inline(never)]
    pub(super) fn resolve_surface_and_chart(
        &self,
        carrier: &'a ConsolidatedRecord,
        chart: Option<&LoopChart>,
        refusal: &mut crate::nurbs::LaneRefusals,
        depth: usize,
    ) -> Result<Option<(SolvedSurfaceGeometry, ConsolidatedCarrierChart)>, CodecError> {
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
            Some(refusal),
        ) else {
            return Ok(None);
        };
        let Some(next_depth) = depth.checked_add(1) else {
            return Ok(None);
        };
        match (carrier.family(), carrier.class()) {
            (ConsolidatedFamily::A, 0x32) => {
                Ok(
                    decode_rolling_ball_surface(self.data, self.sources, carrier, refusal).map(
                        |(surface, arc_length)| {
                            (
                                SolvedSurfaceGeometry::Nurbs(surface),
                                ConsolidatedCarrierChart::RollingBall(ChartMap::arc_lengths(
                                    1.0,
                                    [1.0, arc_length],
                                )),
                            )
                        },
                    ),
                )
            }
            (ConsolidatedFamily::A, 0x39) => Ok(self.decode_guide(carrier, chart).map(|surface| {
                (
                    SolvedSurfaceGeometry::Nurbs(surface),
                    ConsolidatedCarrierChart::Identity,
                )
            })),
            (ConsolidatedFamily::A, 0x34) | (ConsolidatedFamily::B, 0x27..=0x2b | 0x39) => {
                self.stated.resolve(carrier, refusal)
            }
            (ConsolidatedFamily::B, 0x2c) => {
                let Some(ResolvedJournalSurface::Extrusion { solved, .. }) =
                    self.decode_extrusion(carrier_index, carrier, chart, refusal, next_depth)?
                else {
                    return Ok(None);
                };
                Ok(Some((
                    SolvedSurfaceGeometry::Nurbs(solved),
                    ConsolidatedCarrierChart::Identity,
                )))
            }
            (ConsolidatedFamily::B, 0x2d) => Ok(self
                .decode_revolution(carrier_index, carrier, chart, refusal, next_depth)?
                .map(|(surf, chart)| {
                    (
                        SolvedSurfaceGeometry::Nurbs(surf),
                        ConsolidatedCarrierChart::Revolution(chart),
                    )
                })),
            (ConsolidatedFamily::B, 0x30 | 0x31) => {
                let Some(offset) = self.resolved_offset(carrier_index, carrier) else {
                    return Ok(None);
                };
                let mark = self.bound_offsets.borrow().len();
                if let Some(result) = offset.result {
                    let resolved =
                        self.resolve_surface_and_chart(result, chart, refusal, next_depth)?;
                    if resolved.is_some() {
                        self.record_bound_offset(carrier, Some(result));
                        return Ok(resolved);
                    }
                    self.bound_offsets.borrow_mut().truncate(mark);
                }
                let decoded = self
                    .decode_offset(carrier, &offset, chart, refusal, next_depth)?
                    .map(|(surface, chart)| (surface.solved, chart));
                if decoded.is_some() {
                    self.record_bound_offset(carrier, offset.result);
                } else {
                    self.bound_offsets.borrow_mut().truncate(mark);
                }
                Ok(decoded)
            }
            (ConsolidatedFamily::B, 0x3d) => {
                self.decode_surface_copy(carrier_index, carrier, chart, refusal, depth)
            }
            (ConsolidatedFamily::B, 0x40) => {
                Ok(self
                    .decode_ruled(carrier, chart)?
                    .and_then(|resolved| match resolved {
                        ResolvedJournalSurface::Solved(geometry) => {
                            Some((geometry, ConsolidatedCarrierChart::Identity))
                        }
                        _ => None,
                    }))
            }
            _ => Ok(None),
        }
    }

    fn decode_surface_copy(
        &self,
        carrier_index: usize,
        carrier: &'a ConsolidatedRecord,
        chart: Option<&LoopChart>,
        refusal: &mut crate::nurbs::LaneRefusals,
        depth: usize,
    ) -> Result<Option<(SolvedSurfaceGeometry, ConsolidatedCarrierChart)>, CodecError> {
        let Some(payload) = carrier.payload_bytes_charged(
            self.ctx,
            self.data,
            self.sources,
            "catia_carrier_payload",
        )?
        else {
            return Ok(None);
        };
        let mut at = 0;
        let Some(base_ref) = allocation_reference(&payload, &mut at) else {
            return Ok(None);
        };
        let Some(map) = payload.get(at..).and_then(|bytes| {
            crate::families::b5::graph::surface_copy::CopyTail::read_rigid_3d(bytes, |b, pos| {
                let value = View::u32_le_at(b, *pos)?;
                *pos = pos.checked_add(std::mem::size_of::<u32>())?;
                Some(value)
            })
        }) else {
            return Ok(None);
        };
        let Some(base_record) = self.journal.resolve_reference(carrier_index, base_ref) else {
            return Ok(None);
        };
        if base_record.byte_offset() == carrier.byte_offset() {
            return Ok(None);
        }
        let Some(next_depth) = depth.checked_add(1) else {
            return Ok(None);
        };
        let Some((base_geom, base_chart)) =
            self.resolve_surface_and_chart(base_record, chart, refusal, next_depth)?
        else {
            return Ok(None);
        };
        let position = carrier.byte_offset();
        let moved = match base_geom {
            SolvedSurfaceGeometry::Nurbs(mut nurbs) => nurbs
                .try_map_control_points(|_, point| map.apply_point(point.get()).ok_or(()))
                .ok()
                .map(|()| SolvedSurfaceGeometry::Nurbs(nurbs)),
            _ => None,
        };
        let Some(moved) = moved else {
            refusal.push_surface_copy_unresolved(position);
            return Ok(None);
        };
        refusal.push_surface_copy_assumed(position);
        Ok(Some((moved, base_chart)))
    }

    #[inline(never)]
    fn decode_offset(
        &self,
        carrier: &ConsolidatedRecord,
        &ResolvedOffset {
            support, scalars, ..
        }: &ResolvedOffset<'a>,
        chart: Option<&LoopChart>,
        refusal: &mut crate::nurbs::LaneRefusals,
        depth: usize,
    ) -> Result<Option<(OffsetSurface, ConsolidatedCarrierChart)>, CodecError> {
        let (Some(base_record), Some(scalars)) = (support, scalars) else {
            return Ok(None);
        };
        let distance = scalars.distance.get();
        let [u_range, v_range] = scalars.bounds();
        let base_index = self
            .journal
            .index(base_record.source_index(), base_record.source_range().start);
        let window = LoopChart::with_window(chart, [u_range, v_range]);
        let Some((base_geom, base_chart)) =
            self.resolve_surface_and_chart(base_record, Some(&window), refusal, depth)?
        else {
            return Ok(None);
        };
        let base_tag = base_index.and_then(|idx| self.journal.absolute_address(idx));
        let (solved, fit_tolerance, chart) = match &base_geom {
            SolvedSurfaceGeometry::Nurbs(base_nurbs) => {
                let swept = base_index
                    .and_then(|index| {
                        // Already unwrapped with `Some(refusal)` by `resolve_surface_and_chart` above in `decode_offset`.
                        unwrap_surface_alias_record(
                            self.data,
                            self.sources,
                            self.journal,
                            index,
                            base_record,
                            0,
                            None,
                        )
                    })
                    .is_some_and(|(_, record, _)| {
                        record.family() == ConsolidatedFamily::B
                            && matches!(record.class(), 0x2c | 0x2d)
                    });
                let Some(limits) = offset_limits(
                    base_nurbs,
                    &base_chart,
                    [u_range, v_range],
                    chart.filter(|_| swept),
                ) else {
                    return Ok(None);
                };
                let rolled = if matches!(base_chart, ConsolidatedCarrierChart::RollingBall(_)) {
                    self.offset_rolling_ball(base_record, base_nurbs, distance, limits)
                } else {
                    None
                };
                let Some(fitted) = rolled.or_else(|| {
                    super::owned_patch::surface_fit::offset(base_nurbs, distance, limits)
                }) else {
                    return Ok(None);
                };
                (
                    SolvedSurfaceGeometry::Nurbs(fitted),
                    Some(super::owned_patch::surface_fit::FIT_ERROR_MM),
                    base_chart,
                )
            }
            other => {
                let offset = match other.analytic_offset(distance) {
                    Some(offset) => offset,
                    None if matches!(other, SolvedSurfaceGeometry::Cone(_)) => {
                        SolvedSurfaceGeometry::Unknown { record: None }
                    }
                    None => return Ok(None),
                };
                (offset, None, base_chart)
            }
        };
        Ok(Some((
            OffsetSurface {
                source_pos: carrier.byte_offset(),
                base_pos: base_record.byte_offset(),
                base_tag,
                base_geom,
                distance,
                solved,
                fit_tolerance,
            },
            chart,
        )))
    }

    /// Offset the class-`32` carrier that `base` names along its section radii.
    #[inline(never)]
    fn offset_rolling_ball(
        &self,
        base: &'a ConsolidatedRecord,
        fitted: &NurbsSurface,
        distance: f64,
        limits: [[f64; 2]; 2],
    ) -> Option<NurbsSurface> {
        let index = self
            .journal
            .index(base.source_index(), base.source_range().start)?;
        // Already unwrapped with `Some(refusal)` by `resolve_surface_and_chart` in `decode_offset`.
        let (_, base, _) = unwrap_surface_alias_record(
            self.data,
            self.sources,
            self.journal,
            index,
            base,
            0,
            None,
        )?;
        let (ball, _) = RollingBall::read(self.data, self.sources, base)?;
        if ball.variable_radius {
            return None;
        }
        super::owned_patch::surface_fit::rolling_offset(&ball.definition, fitted, distance, limits)
    }

    #[inline(never)]
    fn decode_extrusion(
        &self,
        carrier_index: usize,
        carrier: &'a ConsolidatedRecord,
        chart: Option<&LoopChart>,
        refusal: &mut crate::nurbs::LaneRefusals,
        depth: usize,
    ) -> Result<Option<ResolvedJournalSurface>, CodecError> {
        let Some(payload) = carrier.payload_bytes_charged(
            self.ctx,
            self.data,
            self.sources,
            "catia_carrier_payload",
        )?
        else {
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
        let u_bounds = extended(chart, 1, u_bounds, None);
        let (Some(scale), Some(offset), Some(v_lim0), Some(v_lim1)) =
            (view.f64_le(), view.f64_le(), view.f64_le(), view.f64_le())
        else {
            return Ok(None);
        };
        if scale.to_bits() != 1.0_f64.to_bits() || offset.to_bits() != 0.0_f64.to_bits() {
            return Ok(None);
        }
        let Some(ordinals) = view.take(view.remaining()).and_then(limit_ordinals) else {
            return Ok(None);
        };
        let Some((curve_index, curve_record, v_range)) = self.swept_profile(
            carrier_index,
            directrix_ref,
            (ordinals, [v_lim0, v_lim1]),
            chart,
            refusal,
        )?
        else {
            return Ok(None);
        };

        let Some((curve_3d, fit_tolerance)) =
            self.decode_3d_curve(curve_index, curve_record, v_range, refusal, depth)?
        else {
            return Ok(None);
        };
        let Ok(solved) = NurbsSurface::extruded(&curve_3d, *direction.as_raw(), u_bounds) else {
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

    /// Resolve the curve that a swept surface names, and the part of it that
    /// the surface sweeps. The limits count from the knots of the curve. A
    /// curve without knots has one span with a zero origin, and keeps the whole
    /// range of a class-`24` wrapper: faces outside the limits can share the
    /// surface. The part extends to the loops of the face. The wrapper range
    /// applies when the limits do not resolve. A class-`25` sampled map names
    /// two curves with the same points, and its target gives the parameter.
    fn swept_profile(
        &self,
        carrier_index: usize,
        profile: AllocationReference,
        (ordinals, offsets): ([u32; 2], [f64; 2]),
        chart: Option<&LoopChart>,
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Result<Option<SweptProfile<'a>>, CodecError> {
        let resolve = |origin, reference| {
            let record = self.journal.resolve_reference(origin, reference)?;
            let index = self
                .journal
                .index(record.source_index(), record.source_range().start)?;
            Some((index, record))
        };
        let Some((mut index, mut record)) = resolve(carrier_index, profile) else {
            return Ok(None);
        };
        let mut wrapped = false;
        let mut stated = None;
        let mut sampled = None;
        for _ in 0..MAX_ALIAS_DEPTH {
            if !matches!(record.class(), 0x24 | 0x25) {
                break;
            }
            let Some(payload) = record.payload_bytes_charged(
                self.ctx,
                self.data,
                self.sources,
                "catia_carrier_payload",
            )?
            else {
                return Ok(None);
            };
            let mut at = 1;
            let Some(target) = allocation_reference(&payload, &mut at) else {
                return Ok(None);
            };
            match (payload.first(), record.class()) {
                (Some(0x81), _) => {
                    let Some(rest) = payload.get(at..) else {
                        return Ok(None);
                    };
                    match parse_24_range(rest) {
                        Parsed24Range::Explicit(range) => stated = stated.or(Some(range)),
                        Parsed24Range::Absent => {}
                        Parsed24Range::Invalid => return Ok(None),
                    }
                    wrapped = true;
                }
                (Some(0x82), 0x25) => {
                    if crate::families::consolidated::records::class25::parse(&payload).is_none() {
                        return Ok(None);
                    }
                    sampled = Some(record.byte_offset());
                }
                _ => return Ok(None),
            }
            let Some((next_index, next_record)) = resolve(index, target) else {
                return Ok(None);
            };
            (index, record) = (next_index, next_record);
        }
        let lane = match (self.compact_jets.get(&record.byte_offset()), record.class()) {
            (Some(jet), _) => {
                let Ok(first_active) = usize::try_from(jet.extrapolation_sites) else {
                    return Ok(None);
                };
                Some(KnotLane {
                    knots: jet.sites.iter().map(|site| site.knot.get()).collect(),
                    first_active,
                })
            }
            (None, class @ (0x16 | 0x20 | 0x21)) => record
                .payload_bytes_charged(self.ctx, self.data, self.sources, "catia_carrier_payload")?
                .and_then(|payload| KnotLane::read_curve(&payload, class)),
            _ => None,
        };
        let limits = match &lane {
            Some(lane) => lane
                .limits(ordinals, offsets)
                .map(|limits| extended(chart, 0, limits, Some(lane))),
            None if ordinals == [1, 1] => IncreasingParameterInterval::new(offsets).map(|limits| {
                let [lower, upper] = limits.endpoints();
                let limits = stated.map_or([lower, upper], |[start, end]: [f64; 2]| {
                    [lower.min(start), upper.max(end)]
                });
                extended(chart, 0, limits, None)
            }),
            None => None,
        };
        let range = limits.or(stated);
        if range.is_none() && !wrapped {
            return Ok(None);
        }
        if let Some(map) = sampled {
            refusal.push_sampled_map_profile(map);
        }
        Ok(Some((index, record, range)))
    }

    #[inline(never)]
    fn decode_ruled(
        &self,
        carrier: &'a ConsolidatedRecord,
        chart: Option<&LoopChart>,
    ) -> Result<Option<ResolvedJournalSurface>, CodecError> {
        let Some(payload) = carrier.payload_bytes_charged(
            self.ctx,
            self.data,
            self.sources,
            "catia_carrier_payload",
        )?
        else {
            return Ok(None);
        };
        if payload.first() != Some(&0x82) {
            return Ok(None);
        }
        let mut at = 1;
        let Some(guide_ref) = allocation_reference(&payload, &mut at) else {
            return Ok(None);
        };
        let Some(profile_ref) = allocation_reference(&payload, &mut at) else {
            return Ok(None);
        };
        let Some(carrier_index) = self
            .journal
            .index(carrier.source_index(), carrier.source_range().start)
        else {
            return Ok(None);
        };
        let Some(guide_record) = self.journal.resolve_reference(carrier_index, guide_ref) else {
            return Ok(None);
        };
        if self
            .journal
            .resolve_reference(carrier_index, profile_ref)
            .is_none()
        {
            return Ok(None);
        }
        if payload
            .get(at..)
            .and_then(ruled_rulings_are_valid)
            .is_none()
        {
            return Ok(None);
        }
        Ok(self
            .decode_guide(guide_record, chart)
            .map(|solved| ResolvedJournalSurface::Solved(SolvedSurfaceGeometry::Nurbs(solved))))
    }

    /// The ruled surface of a class-`39` guide jet.
    fn decode_guide(
        &self,
        guide: &'a ConsolidatedRecord,
        chart: Option<&LoopChart>,
    ) -> Option<NurbsSurface> {
        let (guide, mut limits) = a39_guide_and_limits(self.data, self.sources, guide)?;
        limits.v = extended(chart, 1, limits.v, None);
        guide_surface(&guide, limits)
    }

    #[inline(never)]
    fn decode_revolution(
        &self,
        carrier_index: usize,
        carrier: &'a ConsolidatedRecord,
        chart: Option<&LoopChart>,
        refusal: &mut crate::nurbs::LaneRefusals,
        depth: usize,
    ) -> Result<Option<(NurbsSurface, RationalArc)>, CodecError> {
        let Some(payload) = carrier.payload_bytes_charged(
            self.ctx,
            self.data,
            self.sources,
            "catia_carrier_payload",
        )?
        else {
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
        // Two ordinals of the profile limits come before four scalars, a flag,
        // and the mean angle. The flag has the width of a compact or `u32le` value.
        let wide = view.remaining() == 52;
        let ordinals = if wide {
            view.take(8)
        } else {
            let Some(length) = view.remaining().checked_sub(41) else {
                return Ok(None);
            };
            view.take(length)
        };
        let Some(ordinals) = ordinals.and_then(limit_ordinals) else {
            return Ok(None);
        };
        let (Some(angular_scale), Some(s1), Some(s2), Some(off)) =
            (view.f64_le(), view.f64_le(), view.f64_le(), view.f64_le())
        else {
            return Ok(None);
        };
        let flag_is_valid = if wide {
            view.u32_le().is_some_and(|flag| flag <= 1)
        } else {
            view.u8() == Some(0x01)
        };
        if s1.to_bits() != 1.0_f64.to_bits()
            || s2.to_bits() != 1.0_f64.to_bits()
            || off.to_bits() != 0.0_f64.to_bits()
            || !flag_is_valid
        {
            return Ok(None);
        }
        let Some(mean_angle) = view.f64_le() else {
            return Ok(None);
        };
        if !angular_scale.is_finite() || angular_scale <= 0.0 || !mean_angle.is_finite() {
            return Ok(None);
        }
        let admitted = |[lower, upper]: &[f64; 2]| {
            let span = (upper - lower) / angular_scale;
            span > MIN_REVOLUTION_SPAN_RAD
                && span <= std::f64::consts::TAU + REVOLUTION_FULL_TURN_TOLERANCE_RAD
        };
        if !admitted(&ang_bounds) {
            return Ok(None);
        }
        let ang_bounds = std::iter::once(extended(chart, 1, ang_bounds, None))
            .chain(chart.and_then(|chart| chart.range(1, None)))
            .find(admitted)
            .unwrap_or(ang_bounds);
        let Some((profile_index, profile_record, prof_bounds)) = self.swept_profile(
            carrier_index,
            profile_ref,
            (ordinals, [prof_lo, prof_hi]),
            chart,
            refusal,
        )?
        else {
            return Ok(None);
        };
        let Some((profile, fit_tolerance)) =
            self.decode_3d_curve(profile_index, profile_record, prof_bounds, refusal, depth)?
        else {
            return Ok(None);
        };
        let turn = RationalArc::circular(ang_bounds.map(|bound| bound / angular_scale), ang_bounds);
        let surface = turn.and_then(|turn| {
            let surface =
                NurbsSurface::revolved(&profile, origin, UnitVector3::from(axis), turn, false);
            Some((surface.ok()?, turn))
        });
        if surface.is_some() {
            if let Some(error) = fit_tolerance {
                refusal.push_directrix_curve_fitted(
                    "revolution profile curve",
                    "offset",
                    u64_from_index(carrier.byte_offset()),
                    error,
                    "surface",
                );
            }
        }
        Ok(surface)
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
        let Some(next_depth) = depth.checked_add(1) else {
            return Ok(None);
        };
        match (record.family(), record.class()) {
            (ConsolidatedFamily::A | ConsolidatedFamily::B, 0x24 | 0x25) => {
                let Some(dpl) = record.payload_bytes_charged(
                    self.ctx,
                    self.data,
                    self.sources,
                    "catia_carrier_payload",
                )?
                else {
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
                        let Some(target) = self.journal.resolve_reference(curve_index, cref) else {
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
                            next_depth,
                        )
                    }
                    Some(0x82) => Ok(None),
                    _ => Ok(None),
                }
            }
            (ConsolidatedFamily::B, 0x0f) => {
                let Some(payload) = record.payload_bytes_charged(
                    self.ctx,
                    self.data,
                    self.sources,
                    "catia_carrier_payload",
                )?
                else {
                    return Ok(None);
                };
                Ok(decode_b2_spatial_circle_arc(&payload, explicit_range)
                    .map(|curve| (curve, None)))
            }
            (ConsolidatedFamily::A | ConsolidatedFamily::B, 0x16) => {
                let Some(spline) =
                    space_spline_from_record(self.data, self.sources, record, refusal)
                else {
                    return Ok(None);
                };
                Ok(
                    apply_explicit_range_to_3d_curve(spline.nurbs, explicit_range)
                        .map(|curve| (curve, None)),
                )
            }
            (ConsolidatedFamily::A | ConsolidatedFamily::B, 0x21) => {
                let Some(payload) = record.payload_bytes_charged(
                    self.ctx,
                    self.data,
                    self.sources,
                    "catia_carrier_payload",
                )?
                else {
                    return Ok(None);
                };
                let Some(ChartSpline {
                    support,
                    nurbs,
                    range,
                    terminal_inferred,
                    inferred_degree,
                }) = ChartSpline::read(&payload)
                else {
                    return Ok(None);
                };
                if inferred_degree.is_some() {
                    refusal.push_nurbs_interiors_inferred(
                        record.byte_offset(),
                        [inferred_degree, None],
                    );
                }
                let Some(support_record) = self.journal.resolve_reference(curve_index, support)
                else {
                    return Ok(None);
                };
                let Some((support_geom, support_chart)) =
                    self.resolve_surface_and_chart(support_record, None, refusal, next_depth)?
                else {
                    return Ok(None);
                };
                let lifted = lift_pcurve_to_3d(
                    self.ctx,
                    &PcurveGeometry::Nurbs { nurbs },
                    &support_geom,
                    &support_chart,
                    explicit_range.unwrap_or(range),
                    refusal,
                )?;
                if terminal_inferred && lifted.is_some() {
                    refusal.push_pcurve_terminal_reading(record.byte_offset(), 2);
                }
                Ok(lifted)
            }
            (ConsolidatedFamily::A | ConsolidatedFamily::B, 0x20) => {
                if let Some(jet) = self.compact_jets.get(&record.byte_offset()) {
                    let support_record = record
                        .payload_bytes_charged(
                            self.ctx,
                            self.data,
                            self.sources,
                            "catia_carrier_payload",
                        )?
                        .and_then(|payload| {
                            let mut at = 0;
                            allocation_reference(&payload, &mut at)
                        })
                        .and_then(|sref| self.journal.resolve_reference(curve_index, sref))
                        .or_else(|| {
                            self.journal
                                .resolve_weighted_distance(curve_index, jet.support_id)
                        });
                    let Some(support_record) = support_record else {
                        return Ok(None);
                    };
                    let Some((support_geom, support_chart)) =
                        self.resolve_surface_and_chart(support_record, None, refusal, next_depth)?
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
                    lift_pcurve_to_3d(
                        self.ctx,
                        &pcurve,
                        &support_geom,
                        lift_chart,
                        explicit_range.unwrap_or(jet.range.endpoints()),
                        refusal,
                    )
                } else {
                    let Some(payload) = record.payload_bytes_charged(
                        self.ctx,
                        self.data,
                        self.sources,
                        "catia_carrier_payload",
                    )?
                    else {
                        return Ok(None);
                    };
                    let Some((support_ref, pcurve, range)) =
                        decode_u32_jet_pcurve_payload(&payload, refusal)
                    else {
                        return Ok(None);
                    };
                    let Some(support_record) =
                        self.journal.resolve_reference(curve_index, support_ref)
                    else {
                        return Ok(None);
                    };
                    let Some((support_geom, support_chart)) =
                        self.resolve_surface_and_chart(support_record, None, refusal, next_depth)?
                    else {
                        return Ok(None);
                    };
                    lift_pcurve_to_3d(
                        self.ctx,
                        &pcurve,
                        &support_geom,
                        &support_chart,
                        explicit_range.unwrap_or(range),
                        refusal,
                    )
                }
            }
            (ConsolidatedFamily::B, 0x19) => {
                let Some(payload) = record.payload_bytes_charged(
                    self.ctx,
                    self.data,
                    self.sources,
                    "catia_carrier_payload",
                )?
                else {
                    return Ok(None);
                };
                let mut at = 0;
                let (Some(support_ref), Some(circle)) = (
                    allocation_reference(&payload, &mut at),
                    payload.get(at..).and_then(ChartCurve::addressed_circle),
                ) else {
                    return Ok(None);
                };
                let Some(support_record) = self.journal.resolve_reference(curve_index, support_ref)
                else {
                    return Ok(None);
                };
                let Some((support_geom, support_chart)) =
                    self.resolve_surface_and_chart(support_record, None, refusal, next_depth)?
                else {
                    return Ok(None);
                };
                lift_chart_curve_to_3d(
                    self.ctx,
                    explicit_range.unwrap_or(circle.range),
                    &[],
                    |s| Ok(Some(circle.point(s))),
                    &support_geom,
                    &support_chart,
                )
            }
            (ConsolidatedFamily::B, 0x18) => {
                let Some(payload) = record.payload_bytes_charged(
                    self.ctx,
                    self.data,
                    self.sources,
                    "catia_carrier_payload",
                )?
                else {
                    return Ok(None);
                };
                let mut at = 0;
                let Some(support_ref) = allocation_reference(&payload, &mut at) else {
                    return Ok(None);
                };
                let Some(support_record) = self.journal.resolve_reference(curve_index, support_ref)
                else {
                    return Ok(None);
                };
                let Some((support_geom, support_chart)) =
                    self.resolve_surface_and_chart(support_record, None, refusal, next_depth)?
                else {
                    return Ok(None);
                };
                let Some(line) = payload
                    .get(at..)
                    .and_then(ChartCurve::addressed_line)
                    .filter(|line| line.range[0] != line.range[1])
                else {
                    return Ok(None);
                };
                let range = explicit_range.unwrap_or(line.range);
                let (line, range) = line.increasing(range);
                if let crate::families::chart_curve::ChartShape::Line { origin, direction } =
                    line.shape
                {
                    if let Ok(pcurve) = cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                        cadmpeg_ir::math::Point2::from(origin),
                        cadmpeg_ir::math::Point2::from(direction),
                    ) {
                        return lift_pcurve_to_3d(
                            self.ctx,
                            &PcurveGeometry::Line(pcurve),
                            &support_geom,
                            &support_chart,
                            range,
                            refusal,
                        );
                    }
                }
                lift_chart_curve_to_3d(
                    self.ctx,
                    range,
                    &[],
                    |t| Ok(Some(line.point(t))),
                    &support_geom,
                    &support_chart,
                )
            }
            _ => Ok(None),
        }
    }
}

/// The surface of a class-`40` record over its class-`39` guide. `tail` is the
/// payload after the two references.
pub(in crate::families) fn ruled_carrier(
    guide: &A5GuideCurve,
    limits: GuideLimits,
    tail: &[u8],
) -> Option<NurbsSurface> {
    ruled_rulings_are_valid(tail)?;
    guide_surface(guide, limits)
}

/// The ruled surface of a class-`39` guide jet over the whole guide interval.
pub(in crate::families) fn guide_surface(
    guide: &A5GuideCurve,
    limits: GuideLimits,
) -> Option<NurbsSurface> {
    let [first, second] = guide_curves(guide)?;
    surface_between([&first, &second], limits.guides, limits.v)
}

/// The two curves of a class-`39` guide jet, on one knot vector.
pub(super) fn guide_curves(guide: &A5GuideCurve) -> Option<[NurbsCurve; 2]> {
    let (knots, poles) = guide.bspline()?;
    let order = usize::try_from(guide.degree).ok()?.checked_add(1)?;
    let joint = |index: usize| index != 0 && index.is_multiple_of(order);
    let last = knots.len().checked_sub(order)?;
    let knots: Vec<_> = knots
        .iter()
        .enumerate()
        .filter(|(index, _)| *index >= last || !joint(*index))
        .map(|(_, knot)| *knot)
        .collect();
    let curve = |lane: usize| {
        let poles = poles.iter().enumerate();
        let poles = poles
            .filter(|(index, _)| !joint(*index))
            .map(|(_, pole)| {
                let pole = pole.get();
                Some(Point3::new(
                    *pole.get(lane)?,
                    *pole.get(lane.checked_add(1)?)?,
                    *pole.get(lane.checked_add(2)?)?,
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        NurbsCurve::from_lanes(guide.degree, knots.clone(), poles, None, false).ok()
    };
    Some([curve(0)?, curve(3)?])
}

/// The surface that runs in a straight line from the first of two curves on
/// one knot vector, at `stations[0]`, to the second at `stations[1]`, over
/// `v`. It is linear in the two curves, so its poles are exact.
pub(super) fn surface_between(
    [first, second]: [&NurbsCurve; 2],
    stations: [f64; 2],
    v: [f64; 2],
) -> Option<NurbsSurface> {
    let weights = v.map(|v| (v - stations[0]) / (stations[1] - stations[0]));
    let rows = first
        .control_points()
        .into_iter()
        .zip(second.control_points())
        .map(|(p, q)| {
            let (p, q) = (p.get(), q.get());
            let rail = q.vector_from(p);
            weights.map(|weight| p.translated(rail, weight)).to_vec()
        })
        .collect();
    NurbsSurface::new(
        NurbsSurfaceAxis::new(first.degree(), first.knots().clone(), false),
        NurbsSurfaceAxis::new(1, vec![v[0], v[0], v[1], v[1]], false),
        NurbsPoleGrid::Polynomial { rows },
        false,
    )
    .ok()
}

/// Check the control lanes that follow the two references of a class-`40`
/// record: four scalars, then the counted rulings at the lower and at the
/// upper guide limit. A ruling is a point and a unit direction.
fn ruled_rulings_are_valid(bytes: &[u8]) -> Option<()> {
    let compact = match bytes.first()? {
        0x05 => true,
        0x01 if bytes.get(1) == Some(&0x00) => false,
        _ => return None,
    };
    let mut at = if compact { 1 } else { 2 };
    let finite = |at: &mut usize| {
        let value = f64_le(bytes, *at)?.get();
        *at = at.checked_add(8)?;
        Some(value)
    };
    for _ in 0..4 {
        finite(&mut at)?;
    }
    for _ in 0..2 {
        let count = if compact {
            compact_int(bytes, &mut at)?
        } else {
            let count = u32::from(View::u16_le_at(bytes, at)?);
            at = at.checked_add(2)?;
            count
        };
        for _ in 0..count {
            for _ in 0..3 {
                finite(&mut at)?;
            }
            UnitVector3::new(Vector3::new(
                finite(&mut at)?,
                finite(&mut at)?,
                finite(&mut at)?,
            ))?;
        }
    }
    (at == bytes.len()).then_some(())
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
) -> Option<NurbsCurve> {
    match explicit_range {
        None => Some(curve),
        Some(range) => curve.restricted(range, DOMAIN_TOLERANCE).ok(),
    }
}

/// Decode a 112-byte `(Family::B, 0x0f)` spatial circular arc carrier into an
/// exact rational degree-2 `NurbsCurve` over its arc-length interval.
fn decode_b2_spatial_circle_arc(
    payload: &[u8],
    explicit_range: Option<[f64; 2]>,
) -> Option<NurbsCurve> {
    if payload.len() != 14_usize * 8_usize {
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
    let x = frame.reference().as_raw().scale(radius);
    let y = frame.binormal().as_raw().scale(radius);
    crate::nurbs::bounded_arc([theta0, theta1], [t0, t1])?
        .curve(center, x, y)
        .ok()
}

pub(super) fn lift_pcurve_to_3d(
    ctx: &DecodeContext<'_>,
    pcurve: &PcurveGeometry,
    surface: &SolvedSurfaceGeometry,
    chart: &ConsolidatedCarrierChart,
    range: [f64; 2],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<(NurbsCurve, Option<f64>)>, CodecError> {
    if let (SolvedSurfaceGeometry::Nurbs(surface), ConsolidatedCarrierChart::Identity) =
        (surface, chart)
    {
        if let Some(curve) = crate::nurbs::straight_pcurve_ends(pcurve, range)
            .and_then(|ends| crate::nurbs::exact_isocurve(surface, ends, range))
        {
            return Ok(Some((curve, None)));
        }
    }
    if let (SolvedSurfaceGeometry::Plane(plane), ConsolidatedCarrierChart::Identity) =
        (surface, chart)
    {
        let trimmed = lift_plane_pcurve(pcurve, plane, refusal)
            .and_then(|exact| apply_explicit_range_to_3d_curve(exact, Some(range)));
        if let Some(trimmed) = trimmed {
            return Ok(Some((trimmed, None)));
        }
    }
    if let Some(surface_iso) = analytic_isoline_spec(pcurve, surface, chart, range) {
        if let cadmpeg_ir::geometry::isoline::Isoline::Line {
            origin,
            direction,
            speed,
        } = surface_iso.isoline
        {
            let at = |t: f64| origin.translated(*direction.as_raw(), speed * t);
            if let Ok(curve) = NurbsCurve::from_lanes(
                1,
                vec![range[0], range[0], range[1], range[1]],
                vec![at(surface_iso.varying[0]), at(surface_iso.varying[1])],
                None,
                false,
            ) {
                return Ok(Some((curve, None)));
            }
        }
    }
    lift_chart_curve_to_3d(
        ctx,
        range,
        pcurve_seed_knots(pcurve),
        |t| {
            let uv = eval::finite_or_refusal(eval::decode::pcurve_uv(ctx, pcurve, t))?;
            Ok(uv.map(|uv| [uv.get().u, uv.get().v]))
        },
        surface,
        chart,
    )
}

pub(super) struct AnalyticIsoline {
    axis: cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis,
    fixed: f64,
    varying: [f64; 2],
    isoline: cadmpeg_ir::geometry::isoline::Isoline,
}

impl AnalyticIsoline {
    pub(super) fn into_curve_and_pcurve(
        self,
        reversed_sense: bool,
    ) -> Option<(SolvedCurveGeometry, [f64; 2], PcurveGeometry)> {
        let varying = if reversed_sense {
            [self.varying[1], self.varying[0]]
        } else {
            self.varying
        };
        let cadmpeg_ir::geometry::isoline::Isoline::Conic {
            center,
            mut frame,
            semiaxes,
        } = self.isoline
        else {
            return None;
        };
        let decreasing = varying[0] > varying[1];
        if decreasing {
            frame.reverse_axis();
        }
        let curve = cadmpeg_ir::geometry::isoline::Isoline::Conic {
            center,
            frame,
            semiaxes,
        }
        .curve(0.0)?;
        let [phi0, phi1] = if decreasing {
            [-varying[0], -varying[1]]
        } else {
            varying
        };
        let range = [curve.parameter(phi0), curve.parameter(phi1)];
        let [start, end] = IncreasingParameterInterval::new(range)?.endpoints();
        let shift = curve.parameter(0.0);
        let (origin, direction) = {
            let varying_origin = if decreasing { shift } else { -shift };
            let varying_dir = if decreasing { -1.0 } else { 1.0 };
            match self.axis {
                cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::U => (
                    cadmpeg_ir::math::Point2::new(self.fixed, varying_origin),
                    cadmpeg_ir::math::Point2::new(0.0, varying_dir),
                ),
                cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::V => (
                    cadmpeg_ir::math::Point2::new(varying_origin, self.fixed),
                    cadmpeg_ir::math::Point2::new(varying_dir, 0.0),
                ),
            }
        };
        let pcurve = cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(origin, direction).ok()?;
        Some((curve.geometry, [start, end], PcurveGeometry::Line(pcurve)))
    }
}

pub(super) fn exact_analytic_conic_isoline(
    pcurve: &PcurveGeometry,
    surface: &SolvedSurfaceGeometry,
    chart: &ConsolidatedCarrierChart,
    range: [f64; 2],
) -> Option<AnalyticIsoline> {
    let spec = analytic_isoline_spec(pcurve, surface, chart, range)?;
    matches!(
        spec.isoline,
        cadmpeg_ir::geometry::isoline::Isoline::Conic { .. }
    )
    .then_some(spec)
}

fn analytic_isoline_spec(
    pcurve: &PcurveGeometry,
    surface: &SolvedSurfaceGeometry,
    chart: &ConsolidatedCarrierChart,
    range: [f64; 2],
) -> Option<AnalyticIsoline> {
    let raw_ends = crate::nurbs::straight_pcurve_ends(pcurve, range)?;
    let ends = raw_ends.map(|uv| chart.point(uv));
    let (axis, fixed, varying) = if ends[0][0] == ends[1][0] && ends[0][1] != ends[1][1] {
        (
            cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::U,
            ends[0][0],
            [ends[0][1], ends[1][1]],
        )
    } else if ends[0][1] == ends[1][1] && ends[0][0] != ends[1][0] {
        (
            cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::V,
            ends[0][1],
            [ends[0][0], ends[1][0]],
        )
    } else {
        return None;
    };
    let isoline = cadmpeg_ir::geometry::isoline::Isoline::of(surface, axis, fixed)?;
    let is_identity = matches!(chart, ConsolidatedCarrierChart::Identity);
    let is_line = matches!(isoline, cadmpeg_ir::geometry::isoline::Isoline::Line { .. });
    if !is_line && !is_identity {
        return None;
    }
    Some(AnalyticIsoline {
        axis,
        fixed,
        varying,
        isoline,
    })
}

fn lift_chart_curve_to_3d(
    ctx: &DecodeContext<'_>,
    range: [f64; 2],
    seeds: &[f64],
    curve: impl Fn(f64) -> Result<Option<[f64; 2]>, ResourceLimit>,
    surface: &SolvedSurfaceGeometry,
    chart: &ConsolidatedCarrierChart,
) -> Result<Option<(NurbsCurve, Option<f64>)>, CodecError> {
    let fitted = fit_profile(
        range,
        seeds,
        |t| {
            let Some(uv) = curve(t)? else {
                return Ok::<_, ResourceLimit>(None);
            };
            let [u, v] = chart.point(uv);
            let point = eval::finite_or_refusal(eval::decode::surface_point(ctx, surface, u, v))?;
            Ok(point.map(|point| point.get().into()))
        },
        DIRECTRIX_FIT_TOLERANCE_MM,
    )?;
    Ok(fitted.map(|(curve, max_err_mm)| (curve, Some(max_err_mm))))
}

fn offset_limits(
    base: &NurbsSurface,
    base_chart: &ConsolidatedCarrierChart,
    limits: [[f64; 2]; 2],
    loops: Option<&LoopChart>,
) -> Option<[[f64; 2]; 2]> {
    let [u, v] = [0, 1].map(|axis| extended(loops, axis, limits[axis], None));
    let [u0, v0] = base_chart.point([u[0], v[0]]);
    let [u1, v1] = base_chart.point([u[1], v[1]]);
    let mapped = [[u0, u1], [v0, v1]];
    if matches!(base_chart, ConsolidatedCarrierChart::RollingBall(_)) {
        return Some(mapped);
    }
    let domains = [base.u_knots(), base.v_knots()]
        .map(|knots| Some([*knots.as_slice().first()?, *knots.as_slice().last()?]));
    let limit = |axis: usize| {
        let [first, last] = domains[axis]?;
        if loops.is_some_and(|loops| !loops.counts_from_the_first_knot(axis)) {
            return Some([first, last]);
        }
        let [lower, upper] = mapped[axis].map(|limit| limit.clamp(first, last));
        (lower < upper).then_some([lower, upper])
    };
    Some([limit(0)?, limit(1)?])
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
    if degree != 5 || !(2..=MAX_JET_KNOTS).contains(&nknots) {
        return None;
    }
    match view.u8()? {
        0x04 => {}
        0x00 => {
            let _flag = view.u32_le()?;
        }
        _ => return None,
    }
    let knot_cap = view.counted(u64_from_index(nknots), 8)?.get();
    let mut knots = Vec::new();
    knots.try_reserve_exact(knot_cap).ok()?;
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
    let lane_cap = view.counted(u64_from_index(nknots), 48)?.get();
    let mut l0 = Vec::new();
    l0.try_reserve_exact(lane_cap).ok()?;
    let mut l1 = Vec::new();
    l1.try_reserve_exact(lane_cap).ok()?;
    let mut l2 = Vec::new();
    l2.try_reserve_exact(lane_cap).ok()?;
    let mut l3 = Vec::new();
    l3.try_reserve_exact(lane_cap).ok()?;
    let mut l4 = Vec::new();
    l4.try_reserve_exact(lane_cap).ok()?;
    let mut l5 = Vec::new();
    l5.try_reserve_exact(lane_cap).ok()?;
    let mut lanes = [l0, l1, l2, l3, l4, l5];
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

#[inline(never)]
fn resolve_b2_plane<'a>(
    data: &'a [u8],
    sources: &[Vec<SourceExtent>],
    journal: &AllocationJournal<'a>,
    carrier: &'a ConsolidatedRecord,
    depth: usize,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<PlaneSurface> {
    let index = journal.index(carrier.source_index(), carrier.source_range().start)?;
    let (index, carrier, depth) =
        unwrap_surface_alias_record(data, sources, journal, index, carrier, depth, Some(refusal))?;
    let mut plane = |record| {
        resolve_b2_plane(
            data,
            sources,
            journal,
            record,
            depth.checked_add(1)?,
            refusal,
        )
    };
    match (carrier.family(), carrier.class()) {
        (ConsolidatedFamily::B, 0x27 | 0x39) => {
            plane_record(&carrier.payload_bytes(data, sources)?).map(|(plane, _)| plane)
        }
        (ConsolidatedFamily::B, 0x30 | 0x31) => {
            let offset = ResolvedOffset::read(data, sources, journal, index, carrier)?;
            if let Some(found) = offset.result.and_then(&mut plane) {
                return Some(found);
            }
            let distance = offset.scalars?.distance.get();
            let support = plane(offset.support?)?;
            let axis = *support.frame().axis().as_raw();
            let origin = support.origin().get().translated(axis, distance);
            Some(PlaneSurface::new(
                FinitePoint3::new(origin)?,
                *support.frame(),
            ))
        }
        _ => None,
    }
}

/// A consolidated `a5 03 32` rolling-ball fillet (compact or `u32le` header).
struct RollingBall {
    definition: cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition,
    variable_radius: bool,
    arc_length: f64,
}

impl RollingBall {
    fn read(
        data: &[u8],
        sources: &[Vec<SourceExtent>],
        record: &ConsolidatedRecord,
    ) -> Option<(Self, bool)> {
        if record.family() != ConsolidatedFamily::A || record.class() != 0x32 {
            return None;
        }
        let (sites, arc_length, tail_flag_inferred) =
            crate::families::a5a8::records::a5_rolling_curve_from_record_in_sources(
                data, sources, record, false, None,
            )
            .or_else(|| {
                crate::families::a5a8::records::a5_rolling_curve_from_record_in_sources(
                    data, sources, record, true, None,
                )
                .filter(|jet| {
                    jet.extended_v_end.is_none() || jet.extended_v_end == Some(jet.chart_v_end)
                })
            })
            .map(|jet| (jet.sites, jet.chart_v_end, jet.tail_flag_inferred))
            .or_else(|| {
                u32_rolling_ball_sites(&record.payload_bytes(data, sources)?)
                    .map(|(sites, arc_length)| (sites, arc_length, false))
            })?;
        let first = &sites.first()?.site;
        let radius = first.limit1.distance(first.center.get());
        let constant_radius =
            crate::families::a5a8::records::rolling_jet_at_radius(sites.clone(), radius);
        Some((
            Self {
                variable_radius: constant_radius.is_none(),
                definition: match constant_radius {
                    Some((definition, _)) => definition,
                    None => crate::families::a5a8::records::rolling_jet(&sites)?,
                },
                arc_length,
            },
            tail_flag_inferred,
        ))
    }
}

/// Decode a consolidated `a5 03 32` rolling-ball fillet surface and fit it as a
/// bounded polynomial NURBS patch over `0..=1` in V. Also return the stored V at
/// the second rail.
#[inline(never)]
fn decode_rolling_ball_surface(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    record: &ConsolidatedRecord,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<(NurbsSurface, f64)> {
    let (
        RollingBall {
            definition,
            variable_radius,
            arc_length,
        },
        tail_flag_inferred,
    ) = RollingBall::read(data, sources, record)?;
    if tail_flag_inferred {
        refusal.push_rolling_tail_flag_inferred(record.byte_offset());
    }
    Some((rolling_ball_form(&definition, variable_radius)?, arc_length))
}

pub(super) fn rolling_ball_form(
    definition: &ProceduralSurfaceDefinition,
    variable_radius: bool,
) -> Option<NurbsSurface> {
    let ProceduralSurfaceDefinition::RollingBallJet(jet) = definition else {
        return None;
    };
    let u_bounds = [
        jet.stations().first()?.knot.get(),
        jet.stations().last()?.knot.get(),
    ];
    if !u_bounds[0].is_finite() || !u_bounds[1].is_finite() || u_bounds[0] >= u_bounds[1] {
        return None;
    }
    super::owned_patch::surface_fit::rolling(definition, variable_radius, [u_bounds, [0.0, 1.0]])
}

/// Read the sites of a `u32le` rolling-ball jet, and the stored V at the second
/// rail: the scalar after the current U and V limits.
fn u32_rolling_ball_sites(
    payload: &[u8],
) -> Option<(Vec<crate::families::a5a8::records::A5FreeformJet>, f64)> {
    let mut view = View::over_retained(payload);
    let count = usize::try_from(view.u32_le()?).ok()?;
    let degree = view.u32_le()?;
    let count_repeat = usize::try_from(view.u32_le()?).ok()?;
    if count < 2 || count != count_repeat || degree != 5 || count > MAX_JET_KNOTS {
        return None;
    }
    match view.u8()? {
        0x04 => {}
        0x00 => {
            let _flag = view.u32_le()?;
        }
        _ => return None,
    }
    let knot_cap = view.counted(u64_from_index(count), 8)?.get();
    let mut knots = Vec::new();
    knots.try_reserve_exact(knot_cap).ok()?;
    for _ in 0..count {
        knots.push(cadmpeg_ir::scalar::FiniteReal::new(view.f64_le()?)?);
    }
    match view.u8()? {
        0x01 => {
            let values: Vec<f64> = knots.iter().map(|knot| knot.get()).collect();
            if !cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&values) {
                return None;
            }
        }
        0x00 => {
            let mult_cap = view.counted(u64_from_index(count), 4)?.get();
            let mut multiplicities = Vec::new();
            multiplicities.try_reserve_exact(mult_cap).ok()?;
            for _ in 0..count {
                multiplicities.push(view.u32_le()?);
            }
            if !crate::nurbs::is_quintic_jet(
                knots.iter().map(|knot| knot.get()),
                &multiplicities,
                false,
                &[1, 3],
            ) {
                return None;
            }
        }
        _ => return None,
    }
    let block_bytes = count.checked_mul(80)?;
    if block_bytes.checked_mul(3)? > view.remaining() {
        return None;
    }
    let mut read_block = || -> Option<Vec<[cadmpeg_ir::scalar::FiniteReal; 10]>> {
        let mut rows = Vec::new();
        rows.try_reserve_exact(count).ok()?;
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
    view.take(32)?;
    let arc_length = cadmpeg_ir::scalar::PositiveLength::new(view.f64_le()?)?.get();
    let sites = (0..count)
        .map(|i| {
            Some(crate::families::a5a8::records::A5FreeformJet {
                knot: knots[i],
                site: rolling_ball_site(positions[i], [EPS_OWNED_ROLLING_BALL; 2])?,
                first_derivatives: first_derivs[i],
                second_derivatives: second_derivs[i],
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some((sites, arc_length))
}

/// The surface of a class-`0x34` record with an uncompressed `u32le` header.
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
    let Some(payload) =
        record.payload_bytes_charged(ctx, data, sources, "catia_carrier_payload")?
    else {
        return Ok(None);
    };
    u32_nurbs_surface(ctx, &payload, record.byte_offset(), refusal)
}

/// Decode the payload of an uncompressed `u32le`-header class-`0x34` NURBS
/// surface (`A_34`).
///
/// Each axis carries `(degree: u32le, distinct_count: u32le)`, a knot marker
/// (`0x04`, or `0x00` + `u32le` flag), strictly increasing `f64le` knots, and
/// a multiplicity mode (`0x01` standard, or `0x00` explicit `u32le` vector).
/// Follows with `[mode: u16le]` (`0` polynomial, `1` rational with inline
/// `f64le` weights), `u_count * v_count` poles, and a `>= 152`-byte tail
/// carrying the knot ordinals `[u_lo, u_hi, v_lo, v_hi]` (`u16le`) of the chart
/// limits, the 8-scalar chart block with identity affine map
/// `[1.0, 0.0, 1.0, 0.0]`, and one terminal per axis: `fe ff` for an open axis,
/// `00 00` for a closed axis.
pub(super) fn u32_nurbs_surface(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    source_offset: usize,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<NurbsSurface>, CodecError> {
    let mut view = View::over_retained(payload);
    let (Some(u_axis), Some(v_axis)) = (
        SplineAxis::read(&mut view, HeaderWidth::U32),
        SplineAxis::read(&mut view, HeaderWidth::U32),
    ) else {
        return Ok(None);
    };
    let (u_count, v_count) = (u_axis.pole_count, v_axis.pole_count);
    let inferred_degrees = [u_axis.inferred_degree, v_axis.inferred_degree];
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
    let Some(raw_points) =
        crate::nurbs::read_surface_poles(ctx, &mut view, poles, "CATIA u32le A_34 NURBS poles")?
    else {
        return Ok(None);
    };
    let raw_weights = if rational {
        let Some(weights) = crate::nurbs::read_surface_weights(
            ctx,
            &mut view,
            poles,
            "CATIA u32le A_34 NURBS weights",
        )?
        else {
            return Ok(None);
        };
        if let Some((index, &weight)) = weights
            .iter()
            .enumerate()
            .find(|(_, weight)| !weight.is_finite() || **weight <= 0.0)
        {
            crate::nurbs::note_refusal::<()>(
                Err(cadmpeg_ir::geometry::nurbs::NurbsError::UnusableWeight {
                    field: "u32le A_34 surface weights".to_owned(),
                    index,
                    weight,
                }),
                refusal,
                format_args!("u32le A_34 NURBS surface record at byte {source_offset}"),
            );
            return Ok(None);
        }
        Some(weights)
    } else {
        None
    };
    let Some(tail) = view.take(view.remaining()) else {
        return Ok(None);
    };
    let closure = |bytes: &[u8]| matches!(bytes, [0xfe, 0xff] | [0x00, 0x00]);
    let Some(tail_end_start) = tail.len().checked_sub(4).filter(|_| tail.len() >= 152) else {
        return Ok(None);
    };
    let Some(tail_end) = tail.get(tail_end_start..) else {
        return Ok(None);
    };
    if !tail_end.chunks(2).all(closure) {
        return Ok(None);
    }
    let u_periodic = tail_end[..2] == [0x00, 0x00];
    let v_periodic = tail_end[2..] == [0x00, 0x00];
    let mut tail_view = View::over_retained(tail);
    let (Some(u_lo), Some(u_hi), Some(v_lo), Some(v_hi)) = (
        tail_view.u16_le(),
        tail_view.u16_le(),
        tail_view.u16_le(),
        tail_view.u16_le(),
    ) else {
        return Ok(None);
    };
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
    let limits_resolve = surface_limits_resolve(
        [&u_axis.lane, &v_axis.lane],
        [u_lo, u_hi, v_lo, v_hi].map(u32::from),
        &parameters,
    );
    let surface = crate::nurbs::assemble_nurbs_surface(
        [
            NurbsSurfaceAxis::new(u_axis.degree, u_axis.knots, u_periodic),
            NurbsSurfaceAxis::new(v_axis.degree, v_axis.knots, v_periodic),
        ],
        v_count,
        (
            raw_points,
            raw_weights.map(crate::nurbs::SurfaceWeights::Raw),
        ),
        "u32le A_34 surface",
        refusal,
        &format_args!("u32le A_34 NURBS surface record at byte {source_offset}"),
        None,
    )?;
    if surface.is_some() {
        refusal.push_nurbs_interiors_inferred(source_offset, inferred_degrees);
    }
    if surface.is_some() && !limits_resolve {
        refusal.push_surface_parameters_not_transferred(source_offset, parameters);
    }
    Ok(surface)
}

/// The surface that each class-`5f` face node of one journal names, by the
/// address of the node.
pub(in crate::families) struct Unique5fCarriers<'a> {
    carriers: HashMap<u64, Option<(usize, &'a ConsolidatedRecord)>>,
    rejected_tags: HashSet<u64>,
}

/// The surface that a face node names. Each loop of the node is a class-`62`
/// record whose last reference names the same surface.
fn face_node_carrier<'a>(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    journal: &AllocationJournal<'a>,
    face_index: usize,
    payload: &[u8],
) -> Option<&'a ConsolidatedRecord> {
    let references = counted_face_references(payload)?;
    let carrier = journal
        .resolve_reference(face_index, references.carrier)
        .filter(|record| surface_carrier(record))?;
    let mut at = references.owner_lane.start;
    while at < references.owner_lane.end {
        let owner =
            journal.resolve_reference(face_index, allocation_reference(payload, &mut at)?)?;
        if owner.class() != 0x62 {
            return None;
        }
        let owner_payload = owner.payload_bytes(data, sources)?;
        let Some(&(value, encoding)) =
            crate::families::b2::records::b2_counted_owner_payload(&owner_payload)
                .as_deref()
                .and_then(<[_]>::last)
        else {
            continue;
        };
        let owner_index = journal.index(owner.source_index(), owner.source_range().start)?;
        if journal.resolve_reference(owner_index, AllocationReference { value, encoding })
            != Some(carrier)
        {
            return None;
        }
    }
    Some(carrier)
}

pub(in crate::families) fn unique_5f_carriers<'a>(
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
        let Some(carrier) = record
            .payload_bytes(data, sources)
            .and_then(|payload| face_node_carrier(data, sources, journal, face_index, &payload))
        else {
            rejected_tags.insert(face_tag);
            continue;
        };
        cadmpeg_core::decode::insert_unique(&mut carriers, face_tag, (face_index, carrier));
    }
    Unique5fCarriers {
        carriers,
        rejected_tags,
    }
}

fn source_carrier_tag(source: Option<&cadmpeg_ir::SourceObjectAssociation>) -> Option<u64> {
    let source = source?;
    u64::from_str_radix(source.object_id.as_str().strip_prefix("cgm-carrier:")?, 16).ok()
}

#[cfg(test)]
mod tests;
