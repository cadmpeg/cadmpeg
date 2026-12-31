// SPDX-License-Identifier: Apache-2.0
//! Class-`0xd2` extrusion, class-`0xd3` revolution, and class-`0xd7` offset
//! surface carriers, and the profile records they name.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::EllipseCurve;
use cadmpeg_ir::geometry::nurbs::{KnotVector, NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    AxisRevolutionSurfaceConstruction, LinearSweepSurfaceConstruction, OffsetSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, UnitVector3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};

use super::conics::{plane_conic, E5Arc};
use super::expand_knots;
use super::graph::{parse_pcurve_payload, E5Pcurve, E5PcurveKind};
use super::records::{e5_planes, e5_records, read_nurbs_axis, turn_axis, E5Procedure, E5Surface};
use crate::families::freeform::rolling_ball_patch::{fit_profile, PROFILE_FIT_TOLERANCE_MM};
use crate::nurbs::{exact_isocurve, LaneRefusals};
use crate::wire::bytes::{f64_le, f64_point, f64_vector, read_f64_array};

const FACE_CLASS: u8 = 0x00;
const ELLIPSE_CURVE_CLASS: u8 = 0x66;
const PARALLEL_CURVE_CLASS: u8 = 0x6e;
const EXTRUSION_CLASS: u8 = 0xd2;
const REVOLUTION_CLASS: u8 = 0xd3;
const OFFSET_SURFACE_CLASS: u8 = 0xd7;
const NORMAL_ALIGNMENT_TOLERANCE: f64 = 1.0e-9;

struct Profile {
    geometry: CurveGeometry,
    scale: FiniteReal,
}

struct Profiles<'a> {
    records: HashMap<u32, (u8, &'a [u8])>,
    planes: HashMap<u32, E5Surface>,
    surfaces: HashMap<u32, E5Surface>,
    allow_ellipse_profile: bool,
    waiting_on: Cell<Option<u32>>,
    limit: RefCell<Option<CodecError>>,
}

pub(in crate::families) fn e5_swept_surfaces(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    refusal: &mut LaneRefusals,
) -> Result<Vec<E5Surface>, CodecError> {
    let mut surfaces = Vec::new();
    append_e5_swept_surfaces_inner(ctx, data, &mut surfaces, refusal, true)?;
    Ok(surfaces)
}

pub(super) fn append_e5_swept_surfaces(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    surfaces: &mut Vec<E5Surface>,
    refusal: &mut LaneRefusals,
) -> Result<(), CodecError> {
    append_e5_swept_surfaces_inner(ctx, data, surfaces, refusal, false)
}

fn append_e5_swept_surfaces_inner(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    surfaces: &mut Vec<E5Surface>,
    refusal: &mut LaneRefusals,
    allow_ellipse_profile: bool,
) -> Result<(), CodecError> {
    let swept = |class: u8| matches!(class, EXTRUSION_CLASS | REVOLUTION_CLASS);
    let (mut has_swept, mut has_face) = (false, false);
    for record in e5_records(data) {
        has_swept |= swept(record.class);
        has_face |= record.class == FACE_CLASS;
    }
    if !has_swept || !has_face {
        return Ok(());
    }
    let mut profiles = Profiles {
        records: e5_records(data)
            .filter_map(|record| {
                let (id, payload) = record.read(data)?;
                Some((id, (record.class, payload)))
            })
            .collect(),
        planes: e5_planes(data)
            .iter()
            .filter_map(|plane| Some((plane.record_id, plane.surface()?)))
            .collect(),
        surfaces: surfaces
            .iter()
            .map(|surface| (surface.record_id, surface.clone()))
            .collect(),
        allow_ellipse_profile,
        waiting_on: Cell::new(None),
        limit: RefCell::new(None),
    };
    let mut queue = VecDeque::new();
    let mut pending_ids = std::collections::HashSet::new();
    for record in e5_records(data).filter(|record| swept(record.class)) {
        if let Some((id, _)) = record.read(data) {
            pending_ids.insert(id);
        }
        queue.push_back(record);
    }
    let mut waiting: HashMap<u32, Vec<_>> = HashMap::new();
    while let Some(record) = queue.pop_front() {
        let Some((id, payload)) = record.read(data) else {
            continue;
        };
        let directrix = crate::resource::compose_u32_id(
            &cadmpeg_ir::identity_namespace!("catia", "e5", "directrix"),
            id,
            CurveId::mint,
        )?;
        profiles.waiting_on.set(None);
        let built = if record.class == EXTRUSION_CLASS {
            extrusion(
                ctx,
                id,
                record.pos,
                payload,
                &profiles,
                directrix.clone(),
                refusal,
            )?
        } else {
            revolution(ctx, payload, &profiles, directrix.clone(), refusal).map(
                |(definition, curve, uv_scale)| Swept {
                    definition,
                    directrix: Some((directrix.clone(), curve)),
                    uv_scale,
                    offset_base: None,
                },
            )
        };
        if let Some(error) = profiles.limit.borrow_mut().take() {
            return Err(error);
        }
        let Some(built) = built else {
            if let Some(dependency) = profiles
                .waiting_on
                .get()
                .filter(|dep| *dep != id && pending_ids.contains(dep))
            {
                waiting.entry(dependency).or_default().push(record);
            }
            continue;
        };
        let construction = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "e5", "procedural-surf"),
            surfaces.len(),
            ProceduralSurfaceId::mint,
        )?;
        let surface = E5Surface {
            pos: record.pos,
            record_id: id,
            geometry: SurfaceGeometry::Procedural {
                construction,
                cache: None,
            },
            uv_scale: built.uv_scale,
            assumed_form: false,
            procedure: Some(E5Procedure {
                definition: built.definition,
                directrix: built.directrix,
                offset_base: built.offset_base,
            }),
        };
        pending_ids.remove(&id);
        profiles.surfaces.insert(id, surface.clone());
        surfaces.push(surface);
        if let Some(unblocked) = waiting.remove(&id) {
            queue.extend(unblocked);
        }
    }
    Ok(())
}

/// Append the class-`0xd7` offset carriers of `data` whose base surface is an
/// already-decoded NURBS carrier in `surfaces`.
pub(super) fn append_e5_offset_surfaces(
    data: &[u8],
    surfaces: &mut Vec<E5Surface>,
) -> Result<(), CodecError> {
    use crate::layout::e5_offset_surface_tail as tail;
    let mut has_offset = false;
    let mut has_face = false;
    for record in e5_records(data) {
        has_offset |= record.class == OFFSET_SURFACE_CLASS;
        has_face |= record.class == FACE_CLASS;
    }
    if !has_offset || !has_face {
        return Ok(());
    }
    let nurbs_by_id: HashMap<u32, usize> = surfaces
        .iter()
        .enumerate()
        .filter_map(|(index, surface)| {
            matches!(
                surface.geometry.solved(),
                Some(SolvedSurfaceGeometry::Nurbs(_))
            )
            .then_some((surface.record_id, index))
        })
        .collect();
    for record in e5_records(data).filter(|record| record.class == OFFSET_SURFACE_CLASS) {
        let Some((id, payload)) = record.read(data) else {
            continue;
        };
        let Some((base_ref, bytes)) = single_reference(payload) else {
            continue;
        };
        if bytes.len() != tail::LEN {
            continue;
        }
        let (Some(distance), Some(u_lo), Some(v_lo), Some(u_hi), Some(v_hi)) = (
            f64_le(bytes, tail::DISTANCE),
            f64_le(bytes, tail::U_LO),
            f64_le(bytes, tail::V_LO),
            f64_le(bytes, tail::U_HI),
            f64_le(bytes, tail::V_HI),
        ) else {
            continue;
        };
        if u_lo.get() >= u_hi.get() || v_lo.get() >= v_hi.get() {
            continue;
        }
        let Some(&base_index) = nurbs_by_id.get(&base_ref) else {
            continue;
        };
        let base_surface = surfaces[base_index].clone();
        let support_id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "e5", "surf"),
            base_index,
            SurfaceId::mint,
        )?;
        let construction = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "e5", "procedural-surf"),
            surfaces.len(),
            ProceduralSurfaceId::mint,
        )?;
        surfaces.push(E5Surface {
            pos: record.pos,
            record_id: id,
            geometry: SurfaceGeometry::Procedural {
                construction,
                cache: None,
            },
            uv_scale: [FiniteReal::ONE; 2],
            assumed_form: false,
            procedure: Some(E5Procedure {
                definition: ProceduralSurfaceDefinition::Offset(
                    OffsetSurfaceConstruction::neutral(support_id, distance),
                ),
                directrix: None,
                offset_base: Some((None, Box::new(base_surface))),
            }),
        });
    }
    Ok(())
}

struct Swept {
    definition: ProceduralSurfaceDefinition,
    directrix: Option<(CurveId, CurveGeometry)>,
    uv_scale: [FiniteReal; 2],
    offset_base: Option<(Option<SurfaceId>, Box<E5Surface>)>,
}

fn single_reference(payload: &[u8]) -> Option<(u32, &[u8])> {
    let (references, end) = crate::wire::tokens::counted_refs(payload)?;
    let [reference] = references.as_slice() else {
        return None;
    };
    Some((*reference, payload.get(end..)?))
}

fn extrusion(
    ctx: &DecodeContext<'_>,
    id: u32,
    pos: usize,
    payload: &[u8],
    profiles: &Profiles<'_>,
    directrix: CurveId,
    refusal: &mut LaneRefusals,
) -> Result<Option<Swept>, CodecError> {
    use crate::layout::e5_extrusion_surface_tail as tail;
    let Some((profile_ref, bytes)) = single_reference(payload) else {
        return Ok(None);
    };
    if bytes.len() != tail::LEN
        || f64_le(bytes, tail::ONE).map(FiniteReal::get) != Some(tail::ONE_VALUE)
        || f64_le(bytes, tail::ZERO).map(FiniteReal::get) != Some(tail::ZERO_VALUE)
    {
        return Ok(None);
    }
    let Some(direction) =
        f64_vector(bytes, tail::DIRECTION).and_then(|vector| UnitVector3::new(vector.get()))
    else {
        return Ok(None);
    };
    if let Some((base_ref, offset)) = profiles.parallel_curve(profile_ref, direction) {
        let Some(profile) = profiles.resolve_base(ctx, base_ref, true, refusal) else {
            return Ok(None);
        };
        let signed = if profile.scale.get() < 0.0 {
            -offset
        } else {
            offset
        };
        let Ok(sweep) =
            LinearSweepSurfaceConstruction::try_new(directrix.clone(), *direction.as_raw())
        else {
            return Ok(None);
        };
        if signed == 0.0 {
            return Ok(Some(Swept {
                definition: ProceduralSurfaceDefinition::LinearSweep(sweep),
                directrix: Some((directrix, profile.geometry)),
                uv_scale: [profile.scale, FiniteReal::ONE],
                offset_base: None,
            }));
        }
        let Some(distance) = FiniteReal::new(signed) else {
            return Ok(None);
        };
        let base_id = crate::resource::compose_u32_id(
            &cadmpeg_ir::identity_namespace!("catia", "e5", "offset-base"),
            id,
            SurfaceId::mint,
        )?;
        let base_construction = crate::resource::compose_u32_id(
            &cadmpeg_ir::identity_namespace!("catia", "e5", "offset-base-proc"),
            id,
            ProceduralSurfaceId::mint,
        )?;
        let base_surface = E5Surface {
            pos,
            record_id: id,
            geometry: SurfaceGeometry::Procedural {
                construction: base_construction,
                cache: None,
            },
            uv_scale: [profile.scale, FiniteReal::ONE],
            assumed_form: false,
            procedure: Some(E5Procedure {
                definition: ProceduralSurfaceDefinition::LinearSweep(sweep),
                directrix: Some((directrix, profile.geometry)),
                offset_base: None,
            }),
        };
        return Ok(Some(Swept {
            definition: ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                base_id.clone(),
                distance,
            )),
            directrix: None,
            uv_scale: [profile.scale, FiniteReal::ONE],
            offset_base: Some((Some(base_id), Box::new(base_surface))),
        }));
    }
    let Some(profile) = profiles.resolve_base(ctx, profile_ref, true, refusal) else {
        return Ok(None);
    };
    let Ok(construction) =
        LinearSweepSurfaceConstruction::try_new(directrix.clone(), *direction.as_raw())
    else {
        return Ok(None);
    };
    Ok(Some(Swept {
        definition: ProceduralSurfaceDefinition::LinearSweep(construction),
        directrix: Some((directrix, profile.geometry)),
        uv_scale: [profile.scale, FiniteReal::ONE],
        offset_base: None,
    }))
}

fn revolution(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    profiles: &Profiles<'_>,
    directrix: CurveId,
    refusal: &mut LaneRefusals,
) -> Option<(ProceduralSurfaceDefinition, CurveGeometry, [FiniteReal; 2])> {
    use crate::layout::e5_revolution_surface_tail as tail;
    let (profile, bytes) = single_reference(payload)?;
    if bytes.len() != tail::LEN
        || read_f64_array::<2>(bytes, tail::ONES)?.map(FiniteReal::get) != [1.0; 2]
        || f64_le(bytes, tail::ZERO)?.get() != tail::ZERO_VALUE
    {
        return None;
    }
    let origin = f64_point(bytes, tail::ORIGIN)?;
    let [frame_u, frame_v, axis] = [tail::FRAME_U, tail::FRAME_V, tail::AXIS]
        .map(|at| f64_vector(bytes, at).map(FiniteVector3::get));
    let axis = turn_axis(frame_u?, frame_v?, axis?)?;
    let scale = PositiveReal::new(f64_le(bytes, tail::ANGLE_SCALE)?.get())?;
    let profile = profiles.resolve_base(ctx, profile, false, refusal)?;
    Some((
        ProceduralSurfaceDefinition::AxisRevolution(AxisRevolutionSurfaceConstruction::from_parts(
            directrix, origin, axis,
        )),
        profile.geometry,
        [profile.scale, FiniteReal::new(1.0 / scale.get())?],
    ))
}

impl Profiles<'_> {
    /// Parse a class-`0x6e` parallel offset curve whose normal aligns with the
    /// extrusion direction.
    fn parallel_curve(&self, id: u32, direction: UnitVector3) -> Option<(u32, f64)> {
        use crate::layout::e5_parallel_curve_tail as tail;
        let &(class, payload) = self.records.get(&id)?;
        if class != PARALLEL_CURVE_CLASS {
            return None;
        }
        let (base_ref, bytes) = single_reference(payload)?;
        if bytes.len() != tail::LEN || View::u32_le_at(bytes, tail::WORD)? != tail::WORD_VALUE {
            return None;
        }
        read_f64_array::<2>(bytes, tail::SOURCE_RANGE)?;
        let offset = f64_le(bytes, tail::OFFSET)?.get();
        let normal = UnitVector3::new(f64_vector(bytes, tail::NORMAL)?.get())?;
        let range = read_f64_array::<2>(bytes, tail::PARAMETER_RANGE)?;
        if range[0].get() >= range[1].get()
            || normal.as_raw().dot(*direction.as_raw()) < 1.0 - NORMAL_ALIGNMENT_TOLERANCE
        {
            return None;
        }
        Some((base_ref, offset))
    }

    fn resolve_base(
        &self,
        ctx: &DecodeContext<'_>,
        id: u32,
        allow_surface_profile: bool,
        refusal: &mut LaneRefusals,
    ) -> Option<Profile> {
        let &(class, payload) = self.records.get(&id)?;
        let (class, payload) = if matches!(class, 0xbf..=0xc1) {
            let support = super::support::parse_edge_support(class, payload)?;
            *self.records.get(support.pcurves().first()?)?
        } else {
            (class, payload)
        };
        let native = |curve: NurbsCurve| Profile {
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            scale: FiniteReal::ONE,
        };
        match class {
            ELLIPSE_CURVE_CLASS if self.allow_ellipse_profile => {
                ellipse_curve(payload).map(|geometry| Profile {
                    geometry: CurveGeometry::Solved(geometry),
                    scale: FiniteReal::ONE,
                })
            }
            0x78 => jet_curve(payload, refusal).map(native),
            0x82 => nurbs_curve(payload, refusal).map(native),
            0x96 => allow_surface_profile.then(|| {
                self.surface_profile(
                    ctx,
                    &parse_pcurve_payload(class, payload, Some(refusal))?,
                    refusal,
                )
            })?,
            0x97 | 0x98 | 0xa0 | 0xaa => {
                let pcurve = parse_pcurve_payload(class, payload, Some(refusal))?;
                self.plane_profile(&pcurve, refusal).or_else(|| {
                    allow_surface_profile.then(|| self.surface_profile(ctx, &pcurve, refusal))?
                })
            }
            _ => None,
        }
    }

    fn plane_profile(&self, pcurve: &E5Pcurve, refusal: &mut LaneRefusals) -> Option<Profile> {
        let surface = self.planes.get(&pcurve.surface)?;
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
            return None;
        };
        if let E5PcurveKind::Circle { arcs, .. } | E5PcurveKind::Ellipse { arcs, .. } = &pcurve.kind
        {
            if *arcs != [1; 2] {
                return None;
            }
        }
        if let Some(arc) = E5Arc::of(pcurve, surface) {
            let (geometry, phase) = plane_conic(plane, arc.ellipse_columns()?)?;
            return (phase == 0.0).then_some(Profile {
                geometry,
                scale: FiniteReal::new(arc.angle(1.0))?,
            });
        }
        let PcurveGeometry::Nurbs { nurbs } =
            super::decode::e5_spline_pcurve(pcurve, surface, refusal)?
        else {
            return None;
        };
        let curve = crate::nurbs::lift_plane_nurbs(
            plane,
            &nurbs,
            refusal,
            format_args!(
                "e5 boundary curve lifted from the pcurve on surface record {}",
                surface.record_id
            ),
        )?;
        Some(Profile {
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            scale: FiniteReal::ONE,
        })
    }

    fn surface_profile(
        &self,
        ctx: &DecodeContext<'_>,
        pcurve: &E5Pcurve,
        refusal: &mut LaneRefusals,
    ) -> Option<Profile> {
        let mut carrier = pcurve.surface;
        if let Some(&(0xd4, payload)) = self.records.get(&carrier) {
            let (target, tail) = single_reference(payload)?;
            if !tail.is_empty()
                || self
                    .records
                    .get(&target)
                    .is_none_or(|&(class, _)| class != 0xe7)
            {
                return None;
            }
            carrier = target;
        }
        if !self
            .records
            .get(&carrier)
            .is_some_and(|&(class, _)| matches!(class, 0xe7 | 0xd2))
        {
            return None;
        }
        let Some(surface) = self.surfaces.get(&carrier) else {
            self.waiting_on.set(Some(carrier));
            return None;
        };
        let [lo, hi] = pcurve.native_range();
        if !lo.is_finite() || !hi.is_finite() || lo >= hi {
            return None;
        }
        if let Some(curve) = isoline(ctx, pcurve, surface) {
            return Some(Profile {
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                scale: FiniteReal::ONE,
            });
        }
        let lift = |parameter| {
            super::decode::e5_lift_pcurve_at(ctx, pcurve, surface, parameter)
                .map(|point| point.map(<[f64; 3]>::from))
        };
        let seeds: Vec<f64> = match &pcurve.kind {
            E5PcurveKind::Jet { sites, .. } => sites.iter().map(|s| s.knot.get()).collect(),
            E5PcurveKind::Nurbs { knots, .. } => knots.iter().map(|k| k.get()).collect(),
            _ => Vec::new(),
        };
        let (curve, error) = match fit_profile([lo, hi], &seeds, lift, PROFILE_FIT_TOLERANCE_MM) {
            Ok(fitted) => fitted?,
            Err(limit) => {
                self.limit.replace(Some(limit));
                return None;
            }
        };
        refusal.push_directrix_curve_fitted(
            "sweep profile",
            "surface record",
            u64::from(pcurve.surface),
            error,
            "surface",
        );
        Some(Profile {
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            scale: FiniteReal::ONE,
        })
    }
}

/// The exact curve of a straight pcurve along one parameter of a spline
/// surface.
fn isoline(ctx: &DecodeContext<'_>, pcurve: &E5Pcurve, surface: &E5Surface) -> Option<NurbsCurve> {
    let straight = match &pcurve.kind {
        E5PcurveKind::Line { .. } => true,
        E5PcurveKind::Nurbs {
            degree: 1,
            control_points,
            weights: None,
            ..
        } => control_points.len() == 2,
        _ => false,
    };
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(spline)) = &surface.geometry else {
        return None;
    };
    let range = pcurve.native_range();
    let end = |parameter| {
        let uv = super::decode::e5_pcurve_native_uv(ctx, pcurve, parameter).ok()??;
        Some(surface.neutral_uv(uv.get()).into())
    };
    straight.then(|| exact_isocurve(spline, [end(range[0])?, end(range[1])?], range))?
}

/// Read a class-`0x78` curve: knots, then the position, first-derivative, and
/// second-derivative lanes of a degree-5 curve in model space.
fn jet_curve(payload: &[u8], refusal: &mut LaneRefusals) -> Option<NurbsCurve> {
    const DEGREE: u32 = 5;
    let mut view = View::over_retained(payload);
    if view.u8()? != 0x80 {
        return None;
    }
    let axis = read_nurbs_axis(&mut view)?;
    let count = axis.knots.len();
    if axis.degree != DEGREE
        || axis.word != 0
        || !crate::nurbs::is_quintic_jet(
            axis.knots.iter().copied(),
            &axis.multiplicities,
            false,
            &[3],
        )
    {
        return None;
    }
    if view.u16_le()? != 3 {
        return None;
    }
    let points = component_lanes(&mut view, count)?;
    let first = component_lanes(&mut view, count)?;
    if view.u16_le()? != 1 {
        return None;
    }
    let second = component_lanes(&mut view, count)?;
    let range = [view.f64_le()?, view.f64_le()?];
    if !view.is_empty() || range != [*axis.knots.first()?, *axis.knots.last()?] {
        return None;
    }
    let (knots, controls) =
        crate::nurbs::quintic_jet_bspline(DEGREE, &axis.knots, &points, &first, &second)?;
    let points = controls
        .into_iter()
        .map(|control| Point3::new(control[0], control[1], control[2]))
        .collect::<Vec<_>>();
    crate::nurbs::note_refusal(
        KnotVector::new(knots).and_then(|knots| {
            NurbsCurve::new(DEGREE, knots, NurbsPoles3::Polynomial { points }, false)
        }),
        refusal,
        "e5 quintic-jet curve record",
    )
}

fn component_lanes(view: &mut View<'_>, count: usize) -> Option<Vec<[f64; 3]>> {
    let mut lanes = [const { Vec::new() }; 3];
    for lane in &mut lanes {
        for _ in 0..count {
            lane.push(view.f64_le().filter(|value| value.is_finite())?);
        }
    }
    let [x, y, z] = lanes;
    Some(
        x.into_iter()
            .zip(y)
            .zip(z)
            .map(|((x, y), z)| [x, y, z])
            .collect(),
    )
}

/// Read a class-`0x82` B-spline curve in model space. Its stored knots, poles,
/// and weights are used as they stand.
fn nurbs_curve(payload: &[u8], refusal: &mut LaneRefusals) -> Option<NurbsCurve> {
    const RECORD: &str = "e5 NURBS curve record";
    let mut view = View::over_retained(payload);
    if view.u8()? != 0x80 {
        return None;
    }
    let axis = read_nurbs_axis(&mut view)?;
    let (knots, count) = expand_knots(
        axis.degree,
        &axis.knots,
        &axis.multiplicities,
        |total, _| total <= payload.len(),
    )?;
    let rational = match view.u16_le()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let mut points = Vec::new();
    for _ in 0..count {
        points.push(FinitePoint3::new(Point3::new(
            view.f64_le()?,
            view.f64_le()?,
            view.f64_le()?,
        ))?);
    }
    let weights = if rational {
        let mut weights = Vec::new();
        for _ in 0..count {
            weights.push(PositiveReal::new(view.f64_le()?)?.get());
        }
        Some(weights)
    } else {
        None
    };
    super::limit_program::CurveLimits::read(&mut view)?;
    crate::nurbs::note_refusal(
        NurbsPoles3::from_lanes(points, weights).and_then(|poles| {
            KnotVector::new(knots)
                .and_then(|knots| NurbsCurve::new(axis.degree, knots, poles, false))
        }),
        refusal,
        RECORD,
    )
}

/// Read a class-`0x66` ellipse curve in model space.
fn ellipse_curve(payload: &[u8]) -> Option<SolvedCurveGeometry> {
    const ELLIPSE_PAYLOAD_LEN: usize = 1 + 15 * 8;
    const ORTHOGONAL_DOT_TOL: f64 = 1.0e-6;
    if payload.len() != ELLIPSE_PAYLOAD_LEN || payload.first() != Some(&0x80) {
        return None;
    }
    let values = read_f64_array::<15>(payload, 1)?.map(FiniteReal::get);
    let center = Point3::new(values[0], values[1], values[2]);
    let u_axis = UnitVector3::new(cadmpeg_ir::math::Vector3::new(
        values[3], values[4], values[5],
    ))?;
    let v_axis = UnitVector3::new(cadmpeg_ir::math::Vector3::new(
        values[6], values[7], values[8],
    ))?;
    if u_axis.as_raw().dot(*v_axis.as_raw()).abs() > ORTHOGONAL_DOT_TOL {
        return None;
    }
    let (r_u, r_v) = (values[9], values[10]);
    if r_u <= 0.0 || r_v <= 0.0 || values[11] >= values[12] || values[13] != 1.0 {
        return None;
    }
    let (major, minor, major_radius, minor_radius) = if r_u >= r_v {
        (*u_axis.as_raw(), *v_axis.as_raw(), r_u, r_v)
    } else {
        (*v_axis.as_raw(), *u_axis.as_raw(), r_v, r_u)
    };
    let normal = UnitVector3::new(major.cross(minor))?;
    EllipseCurve::try_new(center, *normal.as_raw(), major, major_radius, minor_radius)
        .ok()
        .map(SolvedCurveGeometry::Ellipse)
}

#[cfg(test)]
mod tests;
