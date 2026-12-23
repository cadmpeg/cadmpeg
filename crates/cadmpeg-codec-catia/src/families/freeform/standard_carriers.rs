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
use crate::families::a5a8::records::{
    a39_guide_and_limits, A5GuideCurve, FreeformSurface, GuideLimits,
};
use crate::families::b2::records::{
    b2_cone_geometry, b2_cones_from_records, b2_cylinders_from_records,
    b2_nurbs_curves_from_records, b2_offset_supports_from_records, b2_plane_carriers_from_records,
    b2_plane_geometry, b2_sphere_geometry, b2_spheres_from_records, b2_tori_from_records,
    b2_torus_geometry,
};
use crate::families::chart_curve::ChartCurve;
use crate::families::consolidated::allocation::AllocationJournal;
use crate::families::consolidated::owner_closure::{counted_face_references, surface_carrier};
use crate::families::knot_lane::{limit_ordinals, KnotLane};
use crate::families::standard::records::{
    standard_face_bounds, AnalyticSurfaceKind, StandardSurfaceRecord,
};
use crate::layout::b2_axis_mask_cylinder_header as axis_mask_cyl_hdr;
use crate::layout::b2_unbounded_bitmask_plane_header as unbounded_plane_hdr;
use crate::wire::bytes::{allocation_reference, AllocationReference};
use crate::wire::records::{ConsolidatedFamily, ConsolidatedRecord, SourceExtent};

use super::rolling_ball_patch::{fit_edge_with_error_seeded, pcurve_seed_knots};
use super::weighted_plane::lift_plane_pcurve;
use super::{consolidated_jet_pcurve, ConsolidatedCarrierChart, RevolutionChart};

mod loop_chart;

use loop_chart::{extended, LoopChart};

const PLANE_BOUNDS_TOLERANCE_MM: f64 = 0.05;
const ZERO_EXTENT_TOLERANCE_MM: f64 = 1.0e-5;
const NONZERO_EXTENT_MIN_MM: f64 = 1.0e-3;
const DIRECTRIX_FIT_TOLERANCE_MM: f64 = 0.0005;
/// Largest result kind of a class-`30` offset: a class-`2c` extrusion.
const LAST_OFFSET_RESULT_KIND: u16 = 8;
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
    face_carriers: &Unique5fCarriers<'_>,
    (brep, surface_records): (&[u8], &[StandardSurfaceRecord]),
    (normals, inferred_normals): (&mut HashMap<u32, FiniteVector<3>>, &mut HashSet<u32>),
) -> HashMap<u32, PlaneSurface> {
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
        if let Some(Some((_, carrier))) = face_carriers.carriers.get(&u64::from(prefix.target)) {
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
        .get(data, records, refusal)
        .resolver(ctx, data, sources, journal, &a5_by_pos);

    let mut support_surfaces = HashMap::<usize, Vec<(SolvedSurfaceGeometry, SurfaceId)>>::new();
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
        let chart = records
            .get(*face_index)
            .and_then(|face| LoopChart::of_face(data, sources, journal, *face_index, face));
        let mut resolved = resolver.resolve_journal_surface(carrier, chart.as_ref(), refusal, 0)?;
        if resolved.is_none() && chart.is_some() {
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
                // One record gives a support of a different extent to each face
                // whose loops leave its limits.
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
                        id: id.clone(),
                        geometry: SurfaceGeometry::Solved(base_geom.clone()),
                        source_object: base_tag.and_then(|t| {
                            crate::assemble::cgm_source_key("carrier", format_args!("{t:06x}")).ok()
                        }),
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

fn a5_by_pos(carriers: &[FreeformSurface]) -> HashMap<usize, &NurbsSurface> {
    carriers
        .iter()
        .map(|surface| (surface.pos, &surface.geometry))
        .collect()
}

/// The carrier tables of the consolidated records of one file, built at the
/// first use, with what the build refused.
#[derive(Default)]
pub(in crate::families) struct FileCarrierTables(
    std::cell::OnceCell<(CarrierTables, crate::nurbs::LaneRefusals)>,
);

impl FileCarrierTables {
    fn get(
        &self,
        data: &[u8],
        records: &[ConsolidatedRecord],
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> &CarrierTables {
        let (tables, refused) = self.0.get_or_init(|| {
            let mut refused = crate::nurbs::LaneRefusals::new();
            let tables = CarrierTables::build(data, records, &mut refused);
            (tables, refused)
        });
        refusal.repeat(refused);
        tables
    }
}

pub(super) struct CarrierTables {
    b2_planes: HashMap<usize, crate::families::b2::records::B2PlaneCarrier>,
    b2_cylinders: HashMap<usize, crate::families::b2::records::B2Cylinder>,
    b2_cones: HashMap<usize, crate::families::b2::records::B2Cone>,
    b2_spheres: HashMap<usize, crate::families::b2::records::B2Sphere>,
    b2_tori: HashMap<usize, crate::families::b2::records::B2Torus>,
    b2_nurbs_curves: HashMap<usize, NurbsCurve>,
    b2_offsets: HashMap<usize, crate::families::b2::records::B2OffsetSupport>,
    compact_jets: HashMap<usize, crate::wire::records::ConsolidatedPcurve>,
}

impl CarrierTables {
    pub(super) fn build(
        data: &[u8],
        records: &[ConsolidatedRecord],
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Self {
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
            a5_by_pos,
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
    /// The offset of the class-`2d` record of each surface, and the chart of
    /// the surface.
    pub(super) by_face_surface: HashMap<SurfaceId, (usize, RevolutionChart)>,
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
        .get(data, records, refusal)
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
            by_pos.insert(record.byte_offset(), decoded);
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
                .revolution_record(*face_index, carrier)
                .and_then(|record| {
                    let pos = record.byte_offset();
                    let (_, chart) = by_pos.get(&pos)?;
                    Some((pos, chart.over(geometry)?))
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
            // The first byte counts the references. The first reference names the surface.
            (ConsolidatedFamily::B, 0x37 | 0x38 | 0x3b) => {
                let payload = carrier.payload_bytes(data, sources)?;
                if !matches!(payload.first(), Some(0x81..=0x88)) {
                    return None;
                }
                let mut at = 1;
                allocation_reference(&payload, &mut at)?
            }
            _ => return Some((carrier_index, carrier, depth)),
        };
        let inner = journal.resolve_reference(carrier_index, inner_ref)?;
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
    /// The class-`2d` record whose chart a carrier keeps, through the aliases
    /// and counted offset records that name it.
    fn revolution_record(
        &self,
        origin_index: usize,
        carrier: &'a ConsolidatedRecord,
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
            )?;
            match (record.family(), record.class()) {
                (ConsolidatedFamily::B, 0x2d) => return Some(record),
                (ConsolidatedFamily::B, 0x30 | 0x31) => {
                    let payload = record.payload_bytes(self.data, self.sources)?;
                    if payload.first() != Some(&0x82) {
                        return None;
                    }
                    let target = allocation_reference(&payload, &mut 1)?;
                    record = self.journal.resolve_reference(index, target)?;
                    depth += 1;
                }
                _ => return None,
            }
        }
    }

    /// Resolve the surface of a face. `chart` is the rectangle of the loops of
    /// the face; a linear or swept chart extends to it.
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
        ) else {
            return Ok(None);
        };
        match (carrier.family(), carrier.class()) {
            (ConsolidatedFamily::B, 0x2c) => {
                self.decode_extrusion(carrier_index, carrier, chart, refusal, depth + 1)
            }
            (ConsolidatedFamily::B, 0x2d) => Ok(self
                .decode_revolution(carrier_index, carrier, chart, refusal, depth + 1)?
                .map(|(surface, _)| {
                    ResolvedJournalSurface::Solved(SolvedSurfaceGeometry::Nurbs(surface))
                })),
            (ConsolidatedFamily::B, 0x40) => Ok(self.decode_ruled(carrier, chart)),
            (ConsolidatedFamily::A, 0x39) => Ok(self.decode_guide(carrier, chart).map(|surface| {
                ResolvedJournalSurface::Solved(SolvedSurfaceGeometry::Nurbs(surface))
            })),
            (ConsolidatedFamily::B, 0x30 | 0x31) => {
                self.decode_offset(carrier_index, carrier, chart, refusal, depth + 1)
            }
            _ => Ok(self
                .resolve_surface_and_chart(carrier, chart, refusal, depth)?
                .map(|(geometry, _)| ResolvedJournalSurface::Solved(geometry))),
        }
    }

    /// Resolve a surface and the map from its stored chart. A linear or swept
    /// chart extends to `chart`.
    #[inline(never)]
    pub(super) fn resolve_surface_and_chart(
        &self,
        carrier: &'a ConsolidatedRecord,
        chart: Option<&LoopChart>,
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
                    decode_rolling_ball_surface(self.data, self.sources, carrier, refusal).map(
                        |(surface, arc_length)| {
                            (
                                SolvedSurfaceGeometry::Nurbs(surface),
                                ConsolidatedCarrierChart::RollingBall { arc_length },
                            )
                        },
                    ),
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
            (ConsolidatedFamily::A, 0x39) => Ok(self.decode_guide(carrier, chart).map(|surface| {
                (
                    SolvedSurfaceGeometry::Nurbs(surface),
                    ConsolidatedCarrierChart::Identity,
                )
            })),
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
                    self.decode_extrusion(carrier_index, carrier, chart, refusal, depth + 1)?
                else {
                    return Ok(None);
                };
                Ok(Some((
                    SolvedSurfaceGeometry::Nurbs(solved),
                    ConsolidatedCarrierChart::Identity,
                )))
            }
            (ConsolidatedFamily::B, 0x2d) => Ok(self
                .decode_revolution(carrier_index, carrier, chart, refusal, depth + 1)?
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
                                self.journal.resolve_reference(carrier_index, target_ref)
                            {
                                if let Some(solved) = self.resolve_surface_and_chart(
                                    target,
                                    chart,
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
                    self.decode_offset(carrier_index, carrier, chart, refusal, depth + 1)?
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
            (ConsolidatedFamily::B, 0x40) => {
                Ok(self
                    .decode_ruled(carrier, chart)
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

    #[inline(never)]
    fn decode_offset(
        &self,
        carrier_index: usize,
        carrier: &'a ConsolidatedRecord,
        chart: Option<&LoopChart>,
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
            let support_record = self.journal.resolve_reference(carrier_index, support_ref);
            if let Some(result_record) = self.journal.resolve_reference(carrier_index, result_ref) {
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
                        ) | (ConsolidatedFamily::A, 0x32 | 0x34)
                    )
                {
                    let result =
                        self.resolve_journal_surface(result_record, chart, refusal, depth)?;
                    if result.is_some() {
                        return Ok(result);
                    }
                }
            }
            support_ref
        } else {
            let Some(base) = allocation_reference(&payload, &mut at) else {
                return Ok(None);
            };
            base
        };
        let Some(base_record) = self.journal.resolve_reference(carrier_index, base_ref) else {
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
        let (solved, fit_tolerance) = match &base_geom {
            SolvedSurfaceGeometry::Nurbs(base_nurbs) => {
                let swept = base_index
                    .and_then(|index| {
                        unwrap_surface_alias_record(
                            self.data,
                            self.sources,
                            self.journal,
                            index,
                            base_record,
                            0,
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
                // A fit has small tangent breaks, and an offset of the fit
                // opens a gap at each of them.
                let rolled = if matches!(base_chart, ConsolidatedCarrierChart::RollingBall { .. }) {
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
        let (_, base, _) =
            unwrap_surface_alias_record(self.data, self.sources, self.journal, index, base, 0)?;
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
        ) else {
            return Ok(None);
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
    ) -> Option<(usize, &'a ConsolidatedRecord, Option<[f64; 2]>)> {
        let resolve = |origin, reference| {
            let record = self.journal.resolve_reference(origin, reference)?;
            let index = self
                .journal
                .index(record.source_index(), record.source_range().start)?;
            Some((index, record))
        };
        let (mut index, mut record) = resolve(carrier_index, profile)?;
        let mut wrapped = false;
        let mut stated = None;
        let mut sampled = None;
        for _ in 0..MAX_ALIAS_DEPTH {
            if !matches!(record.class(), 0x24 | 0x25) {
                break;
            }
            let payload = record.payload_bytes(self.data, self.sources)?;
            let mut at = 1;
            let target = allocation_reference(&payload, &mut at)?;
            match (payload.first()?, record.class()) {
                (0x81, _) => {
                    match parse_24_range(payload.get(at..)?) {
                        Parsed24Range::Explicit(range) => stated = stated.or(Some(range)),
                        Parsed24Range::Absent => {}
                        Parsed24Range::Invalid => return None,
                    }
                    wrapped = true;
                }
                (0x82, 0x25) => {
                    match record.family() {
                        ConsolidatedFamily::A => {
                            crate::families::consolidated::records::class25::parse_a(&payload)
                        }
                        ConsolidatedFamily::B => {
                            crate::families::consolidated::records::class25::parse(&payload)
                        }
                    }?;
                    sampled = Some(record.byte_offset());
                }
                _ => return None,
            }
            (index, record) = resolve(index, target)?;
        }
        let lane = match (self.compact_jets.get(&record.byte_offset()), record.class()) {
            (Some(jet), _) => Some(KnotLane {
                knots: jet.sites.iter().map(|site| site.knot.get()).collect(),
                first_active: usize::try_from(jet.extrapolation_sites).ok()?,
            }),
            (None, class @ (0x16 | 0x20 | 0x21)) => Some(KnotLane::read_curve(
                &record.payload_bytes(self.data, self.sources)?,
                class,
            )?),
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
            return None;
        }
        if let Some(map) = sampled {
            refusal.push_sampled_map_profile(map);
        }
        Some((index, record, range))
    }

    #[inline(never)]
    fn decode_ruled(
        &self,
        carrier: &'a ConsolidatedRecord,
        chart: Option<&LoopChart>,
    ) -> Option<ResolvedJournalSurface> {
        let payload = carrier.payload_bytes(self.data, self.sources)?;
        if payload.first() != Some(&0x82) {
            return None;
        }
        let mut at = 1;
        let guide_ref = allocation_reference(&payload, &mut at)?;
        let profile_ref = allocation_reference(&payload, &mut at)?;
        let carrier_index = self
            .journal
            .index(carrier.source_index(), carrier.source_range().start)?;
        let guide_record = self.journal.resolve_reference(carrier_index, guide_ref)?;
        self.journal.resolve_reference(carrier_index, profile_ref)?;
        ruled_rulings_are_valid(payload.get(at..)?)?;
        let solved = self.decode_guide(guide_record, chart)?;
        Some(ResolvedJournalSurface::Solved(
            SolvedSurfaceGeometry::Nurbs(solved),
        ))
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
        // The loops of a face can use another turn than the stored range.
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
        ) else {
            return Ok(None);
        };
        let Some((profile, _)) =
            self.decode_3d_curve(profile_index, profile_record, prof_bounds, refusal, depth)?
        else {
            return Ok(None);
        };
        Ok(revolve_nurbs_curve_with_chart(
            &profile,
            origin,
            UnitVector3::from(axis),
            ang_bounds.map(|bound| bound / angular_scale),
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
                let Some(support_record) = self.journal.resolve_reference(curve_index, support_ref)
                else {
                    return Ok(None);
                };
                let Some((support_geom, support_chart)) =
                    self.resolve_surface_and_chart(support_record, None, refusal, depth + 1)?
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
                        .and_then(|sref| self.journal.resolve_reference(curve_index, sref))
                        .or_else(|| {
                            self.journal
                                .resolve_weighted_distance(curve_index, jet.support_id)
                        });
                    let Some(support_record) = support_record else {
                        return Ok(None);
                    };
                    let Some((support_geom, support_chart)) =
                        self.resolve_surface_and_chart(support_record, None, refusal, depth + 1)?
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
                    let Some(support_record) =
                        self.journal.resolve_reference(curve_index, support_ref)
                    else {
                        return Ok(None);
                    };
                    let Some((support_geom, support_chart)) =
                        self.resolve_surface_and_chart(support_record, None, refusal, depth + 1)?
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
            (ConsolidatedFamily::B, 0x19) => {
                let Some(payload) = record.payload_bytes(self.data, self.sources) else {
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
                    self.resolve_surface_and_chart(support_record, None, refusal, depth + 1)?
                else {
                    return Ok(None);
                };
                Ok(lift_chart_curve_to_3d(
                    explicit_range.unwrap_or(circle.range),
                    &[],
                    |s| Some(circle.point(s)),
                    &support_geom,
                    &support_chart,
                ))
            }
            (ConsolidatedFamily::B, 0x18) => {
                let Some(payload) = record.payload_bytes(self.data, self.sources) else {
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
                    self.resolve_surface_and_chart(support_record, None, refusal, depth + 1)?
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
                let ends = range.map(|t| line.point(t));
                if let SolvedSurfaceGeometry::Nurbs(ref surface) = support_geom {
                    let allow_iso = match support_chart {
                        ConsolidatedCarrierChart::Identity => true,
                        ConsolidatedCarrierChart::Revolution(_) => ends[0][1] == ends[1][1],
                        _ => false,
                    };
                    if allow_iso {
                        let [start, end] = ends.map(|end| support_chart.point(end));
                        if let Some(iso) = extract_isoparametric_nurbs_curve(surface, start, end) {
                            return Ok(Some((iso, None)));
                        }
                    }
                }
                Ok(lift_chart_curve_to_3d(
                    range,
                    &[],
                    |t| Some(line.point(t)),
                    &support_geom,
                    &support_chart,
                ))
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
///
/// The surface is linear in the two guide curves, so its poles are exact.
pub(in crate::families) fn guide_surface(
    guide: &A5GuideCurve,
    limits: GuideLimits,
) -> Option<NurbsSurface> {
    let (knots, poles) = guide.bspline()?;
    // Adjacent guide spans share the pole at their joint.
    let order = usize::try_from(guide.degree).ok()? + 1;
    let joint = |index: usize| index != 0 && index.is_multiple_of(order);
    let last = knots.len().checked_sub(order)?;
    let knots: Vec<_> = knots
        .iter()
        .enumerate()
        .filter(|(index, _)| *index >= last || !joint(*index))
        .map(|(_, knot)| *knot)
        .collect();
    let [first, second] = limits.guides;
    let v = limits.v;
    let weights = v.map(|v| (v - first) / (second - first));
    let rows = poles
        .iter()
        .enumerate()
        .filter(|(index, _)| !joint(*index))
        .map(|(_, pole)| {
            let [px, py, pz, qx, qy, qz] = pole.get();
            let (p, q) = (Point3::new(px, py, pz), Point3::new(qx, qy, qz));
            weights
                .iter()
                .map(|weight| p.translated(q.vector_from(p), *weight))
                .collect()
        })
        .collect();
    NurbsSurface::new(
        NurbsSurfaceAxis::new(guide.degree, knots, false),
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
        let value = crate::wire::bytes::f64_le(bytes, *at)?.get();
        *at += 8;
        Some(value)
    };
    for _ in 0..4 {
        finite(&mut at)?;
    }
    for _ in 0..2 {
        let count = if compact {
            crate::wire::bytes::compact_int(bytes, &mut at)?
        } else {
            let count = u32::from(View::u16_le_at(bytes, at)?);
            at += 2;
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
    if let Some(exact) = trim_nurbs_curve(&curve, [lo, hi]) {
        return Some((exact, None));
    }
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
    let trimmed = fit_edge_with_error_seeded(
        [lo, hi],
        &[],
        |t| {
            let point = eval::decode::curve_point(EvaluationAdmission::Standard, &geometry, t)
                .ok()?
                .get();
            Some([point.x, point.y, point.z])
        },
        DIRECTRIX_FIT_TOLERANCE_MM,
    )?;
    Some((trimmed, Some(DIRECTRIX_FIT_TOLERANCE_MM)))
}

/// The exact part of a clamped curve over `range`.
fn trim_nurbs_curve(curve: &NurbsCurve, [lo, hi]: [f64; 2]) -> Option<NurbsCurve> {
    let weights = curve.weights();
    let poles = curve
        .control_points()
        .iter()
        .enumerate()
        .map(|(index, point)| {
            let weight = weights.as_ref().map_or(1.0, |weights| weights[index].get());
            let point = point.get();
            [point.x * weight, point.y * weight, point.z * weight, weight]
        })
        .collect();
    let (knots, poles) = trim_homog_bspline(
        usize::try_from(curve.degree()).ok()?,
        curve.knots().as_slice().to_vec(),
        poles,
        lo,
        hi,
    )?;
    nurbs_curve_from_homogeneous(curve.degree(), knots, poles, weights.is_some())
}

/// The curve of homogeneous poles with positive weights.
fn nurbs_curve_from_homogeneous(
    degree: u32,
    knots: Vec<f64>,
    poles: Vec<[f64; 4]>,
    rational: bool,
) -> Option<NurbsCurve> {
    let mut points = Vec::with_capacity(poles.len());
    let mut weights = rational.then(|| Vec::with_capacity(poles.len()));
    for [wx, wy, wz, weight] in poles {
        if !weight.is_finite() || weight <= 0.0 {
            return None;
        }
        let point = Point3::new(wx / weight, wy / weight, wz / weight);
        if !point.is_finite() {
            return None;
        }
        points.push(point);
        if let Some(weights) = &mut weights {
            weights.push(weight);
        }
    }
    NurbsCurve::from_lanes(degree, knots, points, weights, false).ok()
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
            let k_last = knots.iter().rposition(|&k| k == t_lo)?;
            let pole_start = k_last.checked_sub(degree)?;
            if pole_start >= poles.len() {
                return None;
            }
            let mut new_knots = Vec::with_capacity(
                degree
                    .checked_add(1)?
                    .checked_add(knots.len().checked_sub(k_last + 1)?)?,
            );
            new_knots.extend(std::iter::repeat_n(t_lo, degree + 1));
            new_knots.extend_from_slice(&knots[k_last + 1..]);
            let new_poles = poles[pole_start..].to_vec();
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

    let mut curve =
        nurbs_curve_from_homogeneous(curve_degree, trimmed_knots, trimmed_poles, rational)?;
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
            let trimmed = lift_plane_pcurve(pcurve, plane, refusal)
                .and_then(|exact| apply_explicit_range_to_3d_curve(exact, Some(range)));
            if trimmed.is_some() {
                return trimmed;
            }
        }
    }
    lift_chart_curve_to_3d(
        range,
        pcurve_seed_knots(pcurve),
        |t| {
            let uv = eval::decode::pcurve_uv(EvaluationAdmission::Standard, pcurve, t)
                .ok()?
                .get();
            Some([uv.u, uv.v])
        },
        surface,
        chart,
    )
}

/// Fit the model-space image of a curve in the chart of `surface`.
fn lift_chart_curve_to_3d(
    range: [f64; 2],
    seeds: &[f64],
    curve: impl Fn(f64) -> Option<[f64; 2]>,
    surface: &SolvedSurfaceGeometry,
    chart: &ConsolidatedCarrierChart<'_>,
) -> Option<(NurbsCurve, Option<f64>)> {
    let fitted = fit_edge_with_error_seeded(
        range,
        seeds,
        |t| {
            let [cu, cv] = chart.point(curve(t)?);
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

/// The part of `base` that an offset evaluates: the stored `limits` in the
/// parameters of `base`, extended to the loops of a face over a swept surface.
/// The part ends with `base`, except across the section of a rolling ball.
fn offset_limits(
    base: &NurbsSurface,
    base_chart: &ConsolidatedCarrierChart<'_>,
    limits: [[f64; 2]; 2],
    loops: Option<&LoopChart>,
) -> Option<[[f64; 2]; 2]> {
    let [u, v] = [0, 1].map(|axis| extended(loops, axis, limits[axis], None));
    let [u0, v0] = base_chart.point([u[0], v[0]]);
    let [u1, v1] = base_chart.point([u[1], v[1]]);
    let mapped = [[u0, u1], [v0, v1]];
    if matches!(base_chart, ConsolidatedCarrierChart::RollingBall { .. }) {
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
/// storing `<support_ref> <0x1a|0x3a|0x7a|0x1e|0x3e|0x7e> [span_count] <chord_len:f64> <degree> <nknots> <marker> <knots> [mults] <2D poles> [tail]`.
fn decode_compact_bspline_pcurve_payload(
    payload: &[u8],
) -> Option<(AllocationReference, PcurveNurbs, [f64; 2])> {
    let mut at = 0;
    let support_ref = allocation_reference(payload, &mut at)?;
    let form = *payload.get(at)?;
    if !matches!(form, 0x1a | 0x3a | 0x7a | 0x1e | 0x3e | 0x7e) {
        return None;
    }
    at += 1;
    let span_count = if form & 0x04 != 0 {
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
    let extended = form & 0x20 != 0;
    let trailing = usize::from(extended) + usize::from(form & 0x40 != 0);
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
    if expected_end.checked_add(trailing)? != payload.len()
        || payload[expected_end..].iter().any(|byte| byte % 4 != 1)
    {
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
                carrier = journal.resolve_reference(carrier_index, inner_ref)?;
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
                carrier = journal.resolve_reference(carrier_index, inner_ref)?;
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
                carrier = journal.resolve_reference(carrier_index, inner_ref)?;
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
                    if let Some(target) = journal.resolve_reference(carrier_index, target_ref) {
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
                let support_record = journal.resolve_reference(carrier_index, support_ref);
                if let Some(result_record) = journal.resolve_reference(carrier_index, result_ref) {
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
            let base = journal.resolve_reference(carrier_index, base_ref)?;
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
            decode_masked_plane(&payload)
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
    decode_masked_plane(&record.payload_bytes(data, sources)?)
}

/// The plane of a class-`0x27` payload that elides zero components by mask.
pub(in crate::families) fn decode_masked_plane(payload: &[u8]) -> Option<PlaneSurface> {
    decode_bitmask_plane(payload).or_else(|| decode_uncompressed_axis_mask_plane(payload))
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

/// A consolidated `a5 03 32` rolling-ball fillet (compact or `u32le` header).
struct RollingBall {
    definition: cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition,
    variable_radius: bool,
    /// Stored V at the second rail.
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
            crate::families::a5a8::records::a5_freeform_curves_from_records(
                data,
                std::slice::from_ref(record),
            )
            .into_iter()
            .next()
            .or_else(|| {
                crate::families::a5a8::records::a5_owned_rolling_curves(
                    data,
                    std::slice::from_ref(record),
                )
                .next()
            })
            .or_else(|| {
                crate::families::a5a8::records::a5_extended_rolling_curve(data, record)
                    .filter(|jet| jet.extended_v_end == Some(jet.chart_v_end))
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

/// Fit a rolling-ball jet over its stations and over `0..=1` in V.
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
    let fitted = super::owned_patch::surface_fit::rolling(
        definition,
        variable_radius,
        [u_bounds, [0.0, 1.0]],
    );
    if variable_radius {
        return fitted;
    }
    fitted
        .or_else(|| {
            super::rolling_ball_patch::fit_rectangular_patch(definition, u_bounds)
                .map(|fit| fit.surface)
        })
        .or_else(|| fit_adaptive_rolling_ball_surface(definition, u_bounds))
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

/// Read the sites of a `u32le` rolling-ball jet, and the stored V at the second
/// rail: the scalar after the current U and V limits.
fn u32_rolling_ball_sites(
    payload: &[u8],
) -> Option<(Vec<crate::families::a5a8::records::A5FreeformJet>, f64)> {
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
    match view.u8()? {
        0x01 => {}
        0x00 => {
            let mut multiplicities = Vec::with_capacity(count);
            for _ in 0..count {
                multiplicities.push(view.u32_le()?);
            }
            if multiplicities[0] != 6
                || multiplicities[count - 1] != 6
                || multiplicities[1..count - 1]
                    .iter()
                    .any(|&multiplicity| multiplicity != 1 && multiplicity != 3)
            {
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
    view.take(32)?;
    let arc_length = cadmpeg_ir::scalar::PositiveLength::new(view.f64_le()?)?.get();
    let sites = (0..count)
        .map(|i| {
            Some(crate::families::a5a8::records::A5FreeformJet {
                knot: knots[i],
                site: crate::families::a5a8::records::rolling_ball_site(positions[i], true)?,
                first_derivatives: first_derivs[i],
                second_derivatives: second_derivs[i],
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some((sites, arc_length))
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

/// Parse the scalar tail of a `B_30` or `B_31` offset carrier after its
/// references:
/// - `B_31` compact form: `<distance:f64> <u0:f64> <v0:f64> <u1:f64> <v1:f64>` (40 bytes)
/// - `B_30` form: `<distance:f64> <result kind> <u0:f64> <u1:f64> <v0:f64> <v1:f64>`.
///   The result kind is a compact integer in 41 bytes and a `u16le` in 42 bytes.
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
    let mut view = View::over_retained(tail);
    let wide = match view.remaining() {
        41 => false,
        42 => true,
        _ => return None,
    };
    let distance = view.f64_le()?;
    let kind = if wide {
        view.u16_le()?
    } else {
        let coded = view.u8()?;
        if coded % 4 != 1 {
            return None;
        }
        u16::from(coded / 4)
    };
    if kind > LAST_OFFSET_RESULT_KIND || !distance.is_finite() {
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
/// carrying the knot ordinals `[u_lo, u_hi, v_lo, v_hi]` (`u16le`) of the chart
/// limits, the 8-scalar chart block with identity affine map
/// `[1.0, 0.0, 1.0, 0.0]`, and one terminal per axis: `fe ff` for an open axis,
/// `00 00` for a closed axis.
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
        lane: u_lane,
        pole_count: u_count,
        degree4_span: u_degree4,
    }) = read_u32_nurbs_axis(ctx, &mut view, true)?
    else {
        return Ok(None);
    };
    let Some(U32NurbsAxis {
        degree: v_degree,
        knots: v_knots,
        lane: v_lane,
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
    let closure = |bytes: &[u8]| matches!(bytes, [0xfe, 0xff] | [0x00, 0x00]);
    if tail.len() < 152 || !tail[tail.len() - 4..].chunks(2).all(closure) {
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
    let identity_affine = (parameters[4] - 1.0).abs() <= IDENTITY_AFFINE_SCALE_TOLERANCE
        && parameters[5] == 0.0
        && (parameters[6] - 1.0).abs() <= IDENTITY_AFFINE_SCALE_TOLERANCE
        && parameters[7] == 0.0;
    let spans_all_knots = |lane: &KnotLane, ordinals: [u16; 2], offsets: [f64; 2]| {
        lane.limits(ordinals.map(u32::from), offsets)
            .is_some_and(|limits| lane.spans(limits))
    };
    let full_limits = spans_all_knots(&u_lane, [u_lo, u_hi], [parameters[0], parameters[1]])
        && spans_all_knots(&v_lane, [v_lo, v_hi], [parameters[2], parameters[3]]);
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
    if surface.is_some() && !(full_limits && identity_affine) {
        refusal.push_surface_parameters_not_transferred(record.byte_offset(), parameters);
    }
    Ok(surface)
}

struct U32NurbsAxis {
    degree: u32,
    knots: Vec<f64>,
    lane: KnotLane,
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
    let first_active = match view.u8() {
        Some(0x04) => Some(0),
        Some(0x00) => view.u32_le().and_then(|first| usize::try_from(first).ok()),
        _ => None,
    };
    let Some(first_active) = first_active else {
        return Ok(None);
    };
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
        lane: KnotLane {
            knots: distinct,
            first_active,
        },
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

fn source_carrier_tag(source: Option<&cadmpeg_ir::SourceObjectAssociation>) -> Option<u64> {
    let source = source?;
    u64::from_str_radix(source.object_id.as_str().strip_prefix("cgm-carrier:")?, 16).ok()
}

#[cfg(test)]
mod tests;
