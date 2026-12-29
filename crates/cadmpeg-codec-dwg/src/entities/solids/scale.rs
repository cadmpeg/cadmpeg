// SPDX-License-Identifier: Apache-2.0
//! Unit scaling for ACIS/ASM B-rep graphs decoded from `AutoCAD` `.dwg`.
//!
//! `cadmpeg-asm` converts declared-unit SAT text streams to centimetres and
//! then applies its uniform `10.0` cm-to-mm factor during B-rep emission.
//! Binary SAB streams inside `.dwg` store coordinates directly in drawing
//! units (recording millimetres per unit in `header.scale`), so emitting them
//! straight through `cadmpeg-asm` yields lengths scaled by `10.0 / mm_per_unit`.
//! Unitless SAT streams similarly keep raw drawing units until scaled here.
//!
//! All carrier scaling reuses `cadmpeg-ir`'s own admission-checked scaling
//! primitives (`scaled_owned`, `scaled_coordinates_owned`,
//! `PcurveMetadata::scale_chart`, `scale_cache_fit_tolerance`,
//! `HelixCurveConstruction::try_scale_lengths`, `scaled_translation`).

use std::collections::{HashMap, HashSet};

use cadmpeg_asm::brep::AsmBrep;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::blends::BlendRadiusLaw;
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, PcurveId, SurfaceId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{
    DirectionAboveEpsilon, FiniteReal, FiniteVector3, ParameterInterval, PositiveLength,
    PositiveReal,
};
use cadmpeg_ir::topology::LoopBoundary;

/// Tolerance for treating a resolved unit scale factor as identity.
const IDENTITY_SCALE_TOL: f64 = 1.0e-12;

/// Outcome of scaling an [`AsmBrep`] graph into millimetres.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScaleOutcome {
    /// No scaling required (`factor == 1.0`).
    Identity,
    /// All supported lengths were scaled accurately.
    Scaled,
    /// At least one field, procedural carrier, or pcurve could not be scaled safely.
    Partial,
    /// Scale factor itself was invalid or non-finite; coordinates stayed unscaled.
    Refused,
}

/// Scales every length-bearing field of `brep` by `factor` (in-place).
pub(crate) fn scale_asm_brep(
    ctx: &DecodeContext<'_>,
    brep: &mut AsmBrep,
    factor: f64,
) -> Result<ScaleOutcome, CodecError> {
    if (factor - 1.0).abs() <= IDENTITY_SCALE_TOL {
        return Ok(ScaleOutcome::Identity);
    }
    let Some(scale) = PositiveReal::new(factor) else {
        return Ok(ScaleOutcome::Refused);
    };

    let mut partial = false;

    // Classify curves and surfaces before mutating them so edge/use-curve
    // parameter ranges and pcurves know their underlying chart kind.
    let mut line_curves = HashSet::new();
    for curve in &brep.curves {
        if is_line_curve_geometry(ctx, &curve.geometry)? {
            line_curves.insert(curve.id.clone());
        }
    }
    let surface_scales = collect_surface_parameter_scales(ctx, brep, &line_curves, scale)?;
    let pcurve_scales = collect_pcurve_scales(brep, &surface_scales, &mut partial);

    for point in &mut brep.points {
        if let Some(scaled) = point.position().scaled(scale) {
            point.set_position(scaled);
        } else {
            partial = true;
        }
    }

    for vertex in &mut brep.vertices {
        if let Some(tol) = vertex.tolerance {
            if let Some(scaled) = PositiveLength::new(tol.get() * factor) {
                vertex.tolerance = Some(scaled);
            } else {
                partial = true;
            }
        }
    }

    for face in &mut brep.faces {
        if let Some(tol) = face.tolerance {
            if let Some(scaled) = PositiveLength::new(tol.get() * factor) {
                face.tolerance = Some(scaled);
            } else {
                partial = true;
            }
        }
    }

    for edge in &mut brep.edges {
        if let Some(tol) = edge.tolerance {
            if let Some(scaled) = PositiveLength::new(tol.get() * factor) {
                edge.tolerance = Some(scaled);
            } else {
                partial = true;
            }
        }
        // `cadmpeg-asm` scales straight-line edge parameter ranges by `LEN_TO_MM` (`10.0`).
        if let Some(cid) = edge.curve() {
            if line_curves.contains(cid) {
                if let Some(range) = edge.param_range() {
                    let [a, b] = range.get();
                    if let Ok(interval) = ParameterInterval::new([a * factor, b * factor]) {
                        edge.set_param_range(Some(interval));
                    } else {
                        partial = true;
                    }
                }
            }
        }
    }

    for coedge in &mut brep.coedges {
        if let Some(ref mut use_curve) = coedge.use_curve {
            if line_curves.contains(&use_curve.curve) {
                let [lo, hi] = use_curve.parameter_range.endpoints();
                let (Some(new_lo), Some(new_hi)) =
                    (FiniteReal::new(lo * factor), FiniteReal::new(hi * factor))
                else {
                    partial = true;
                    continue;
                };
                if let Ok(interval) =
                    ParameterInterval::from_finite_endpoints([new_lo, new_hi].into())
                {
                    use_curve.parameter_range = interval;
                } else {
                    partial = true;
                }
            }
        }
    }

    for body in &mut brep.bodies {
        if let Some(xf) = body.transform.take() {
            if let Some(scaled) = xf.scaled_translation(scale) {
                body.transform = Some(scaled);
            } else {
                body.transform = Some(xf);
                partial = true;
            }
        }
    }

    for surface in &mut brep.surfaces {
        let geom = std::mem::replace(
            &mut surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        );
        surface.geometry = match geom {
            SurfaceGeometry::Solved(solved) => match solved.scaled_owned(ctx, scale)? {
                Ok(s) => SurfaceGeometry::Solved(s),
                Err(_) => {
                    partial = true;
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None })
                }
            },
            SurfaceGeometry::Procedural {
                construction,
                cache,
            } => {
                let new_cache = match cache {
                    Some(c) => match c.scaled_owned(ctx, scale)? {
                        Ok(s) => Some(s),
                        Err(_) => {
                            partial = true;
                            None
                        }
                    },
                    None => None,
                };
                SurfaceGeometry::Procedural {
                    construction,
                    cache: new_cache,
                }
            }
        };
    }

    for curve in &mut brep.curves {
        let geom = std::mem::replace(
            &mut curve.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        );
        curve.geometry = match geom {
            CurveGeometry::Solved(solved) => match solved.scaled_owned(ctx, scale)? {
                Ok(s) => CurveGeometry::Solved(s),
                Err(_) => {
                    partial = true;
                    CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None })
                }
            },
            CurveGeometry::Procedural {
                construction,
                cache,
            } => {
                let new_cache = match cache {
                    Some(c) => match c.scaled_owned(ctx, scale)? {
                        Ok(s) => Some(s),
                        Err(_) => {
                            partial = true;
                            None
                        }
                    },
                    None => None,
                };
                CurveGeometry::Procedural {
                    construction,
                    cache: new_cache,
                }
            }
        };
    }

    for pcurve in &mut brep.pcurves {
        let Some(&scales) = pcurve_scales.get(&pcurve.id) else {
            partial = true;
            continue;
        };
        if scales != [1.0, 1.0] {
            if !can_scale_pcurve_geometry(&pcurve.geometry, scales) {
                partial = true;
                continue;
            }
            if !scale_pcurve_geometry_in_place(ctx, &mut pcurve.geometry, scales)? {
                partial = true;
            }
        }
        if pcurve.metadata.scale_chart(scales).is_err() {
            partial = true;
        }
    }

    for (_sid, procedural) in &mut brep.procedural_surfaces {
        if procedural.scale_cache_fit_tolerance(scale).is_err() {
            partial = true;
        }
        scale_procedural_surface(ctx, procedural, scale, &mut partial)?;
    }

    for (_cid, procedural) in &mut brep.procedural_curves {
        if procedural.scale_cache_fit_tolerance(scale).is_err() {
            partial = true;
        }
        scale_procedural_curve(
            ctx,
            procedural,
            scale,
            &surface_scales,
            &line_curves,
            &mut partial,
        )?;
    }

    for tail in &mut brep.tolerant_vertex_tails {
        for slot in &mut tail.leading_tolerances {
            let v = slot.get();
            if v > 0.0 {
                if let Some(scaled) = FiniteReal::new(v * factor) {
                    *slot = scaled;
                } else {
                    partial = true;
                }
            }
        }
    }

    Ok(if partial {
        ScaleOutcome::Partial
    } else {
        ScaleOutcome::Scaled
    })
}

fn is_line_curve_geometry(
    ctx: &DecodeContext<'_>,
    geom: &CurveGeometry,
) -> Result<bool, CodecError> {
    match geom {
        CurveGeometry::Solved(solved) => is_solved_line(ctx, solved),
        CurveGeometry::Procedural { cache: Some(c), .. } => is_solved_line(ctx, c),
        CurveGeometry::Procedural { cache: None, .. } => Ok(false),
    }
}

fn is_solved_line(
    ctx: &DecodeContext<'_>,
    solved: &SolvedCurveGeometry,
) -> Result<bool, CodecError> {
    match solved {
        SolvedCurveGeometry::Line(_) => Ok(true),
        SolvedCurveGeometry::Transformed(placed) => {
            let _depth = ctx.enter_nested("dwg curve parameter scale nesting")?;
            is_solved_line(ctx, placed.basis())
        }
        _ => Ok(false),
    }
}

/// Parameter scales `[u_scale, v_scale]` for each analytic or freeform surface.
///
/// - `Plane`: both `u` and `v` are lengths -> `[s, s]`.
/// - `Cylinder` and `Cone`: `u` is angle, `v` is axial length -> `[1, s]`.
/// - `Sphere` and `Torus`: both `u` and `v` are angles -> `[1, 1]`.
/// - `Nurbs` and `Polygonal`: dimensionless parameters -> `[1, 1]`.
/// - `Transformed`: inherits its basis surface's parameter scales.
/// - `Unknown`: `None` (cannot scale pcurves on an unknown parameterization).
fn solved_surface_parameter_scales(
    ctx: &DecodeContext<'_>,
    solved: &SolvedSurfaceGeometry,
    factor: f64,
) -> Result<Option<[f64; 2]>, CodecError> {
    Ok(match solved {
        SolvedSurfaceGeometry::Plane(_) => Some([factor, factor]),
        SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_) => Some([1.0, factor]),
        SolvedSurfaceGeometry::Sphere(_)
        | SolvedSurfaceGeometry::Torus(_)
        | SolvedSurfaceGeometry::Nurbs(_)
        | SolvedSurfaceGeometry::Polygonal(_) => Some([1.0, 1.0]),
        SolvedSurfaceGeometry::Transformed(placed) => {
            let _depth = ctx.enter_nested("dwg surface parameter scale nesting")?;
            solved_surface_parameter_scales(ctx, placed.basis(), factor)?
        }
        SolvedSurfaceGeometry::Unknown { .. } => None,
    })
}

fn collect_surface_parameter_scales(
    ctx: &DecodeContext<'_>,
    brep: &AsmBrep,
    line_curves: &HashSet<CurveId>,
    scale: PositiveReal,
) -> Result<HashMap<SurfaceId, [f64; 2]>, CodecError> {
    let factor = scale.get();
    let proc_defs: HashMap<&cadmpeg_ir::ids::ProceduralSurfaceId, &ProceduralSurfaceDefinition> =
        brep.procedural_surfaces
            .iter()
            .map(|(_, ps)| (&ps.id, ps.definition()))
            .collect();
    let surface_by_id: HashMap<&SurfaceId, &SurfaceGeometry> =
        brep.surfaces.iter().map(|s| (&s.id, &s.geometry)).collect();

    let mut resolved = HashMap::with_capacity(brep.surfaces.len());
    for surface in &brep.surfaces {
        if let Some(scales) = resolve_surface_scales(
            ctx,
            &surface.geometry,
            &surface_by_id,
            &proc_defs,
            line_curves,
            factor,
        )? {
            resolved.insert(surface.id.clone(), scales);
        }
    }
    Ok(resolved)
}

fn resolve_surface_scales(
    ctx: &DecodeContext<'_>,
    geometry: &SurfaceGeometry,
    surface_by_id: &HashMap<&SurfaceId, &SurfaceGeometry>,
    proc_defs: &HashMap<&cadmpeg_ir::ids::ProceduralSurfaceId, &ProceduralSurfaceDefinition>,
    line_curves: &HashSet<CurveId>,
    factor: f64,
) -> Result<Option<[f64; 2]>, CodecError> {
    match geometry {
        SurfaceGeometry::Solved(solved) => solved_surface_parameter_scales(ctx, solved, factor),
        SurfaceGeometry::Procedural {
            construction,
            cache,
        } => {
            if let Some(solved) = cache {
                return solved_surface_parameter_scales(ctx, solved, factor);
            }
            let Some(def) = proc_defs.get(construction) else {
                return Ok(None);
            };
            let directrix_scale = |id: &CurveId| {
                if line_curves.contains(id) {
                    factor
                } else {
                    1.0
                }
            };
            let support = match def {
                // Sweep direction vectors scale with `factor`, so only the directrix parameter scales.
                ProceduralSurfaceDefinition::Extrusion(p) => {
                    return Ok(Some([directrix_scale(p.directrix()), 1.0]));
                }
                ProceduralSurfaceDefinition::LinearSweep(p) => {
                    return Ok(Some([directrix_scale(p.directrix()), 1.0]));
                }
                ProceduralSurfaceDefinition::AxisRevolution(p) => {
                    return Ok(Some([1.0, directrix_scale(p.directrix())]));
                }
                ProceduralSurfaceDefinition::Revolution(p) => {
                    let s = directrix_scale(p.directrix());
                    return Ok(Some(if *p.transposed() { [1.0, s] } else { [s, 1.0] }));
                }
                ProceduralSurfaceDefinition::Offset(p) => p.support(),
                ProceduralSurfaceDefinition::ParallelOffset(p) => p.support(),
                ProceduralSurfaceDefinition::Subset(p) => p.support(),
                ProceduralSurfaceDefinition::SubSurface(p) => p.support(),
                ProceduralSurfaceDefinition::CurveBounded { support, .. } => support,
                ProceduralSurfaceDefinition::Replica { source, .. } => source,
                _ => return Ok(None),
            };
            let _depth = ctx.enter_nested("dwg surface parameter scale nesting")?;
            let Some(support_geom) = surface_by_id.get(support) else {
                return Ok(None);
            };
            resolve_surface_scales(
                ctx,
                support_geom,
                surface_by_id,
                proc_defs,
                line_curves,
                factor,
            )
        }
    }
}

fn collect_pcurve_scales(
    brep: &AsmBrep,
    surface_scales: &HashMap<SurfaceId, [f64; 2]>,
    partial: &mut bool,
) -> HashMap<PcurveId, [f64; 2]> {
    let face_scales: HashMap<_, Option<[f64; 2]>> = brep
        .faces
        .iter()
        .map(|f| (&f.id, surface_scales.get(&f.surface).copied()))
        .collect();
    let loop_scales: HashMap<_, Option<[f64; 2]>> = brep
        .loops
        .iter()
        .map(|l| (&l.id, face_scales.get(&l.face).copied().flatten()))
        .collect();

    let mut out: HashMap<PcurveId, Option<[f64; 2]>> = HashMap::new();
    let mut record = |id: &PcurveId, scales: Option<[f64; 2]>| {
        out.entry(id.clone())
            .and_modify(|prev| {
                if *prev != scales {
                    *prev = None;
                }
            })
            .or_insert(scales);
    };

    for loop_ in &brep.loops {
        if let LoopBoundary::Vertex { pcurves, .. } = &loop_.boundary {
            let scales = face_scales.get(&loop_.face).copied().flatten();
            for use_ in pcurves {
                record(&use_.pcurve, scales);
            }
        }
    }
    for coedge in &brep.coedges {
        let scales = loop_scales.get(&coedge.owner_loop).copied().flatten();
        for use_ in &coedge.pcurves {
            record(&use_.pcurve, scales);
        }
    }

    let mut resolved = HashMap::with_capacity(out.len());
    for (id, maybe_scales) in out {
        if let Some(scales) = maybe_scales {
            resolved.insert(id, scales);
        } else {
            *partial = true;
        }
    }
    resolved
}

fn has_polar_pcurve_basis(geom: &PcurveGeometry) -> bool {
    match geom {
        PcurveGeometry::PolarHarmonic(_)
        | PcurveGeometry::PolarNurbs { .. }
        | PcurveGeometry::SphericalGreatCircle(_) => true,
        PcurveGeometry::Trimmed(trimmed) => has_polar_pcurve_basis(trimmed.basis()),
        PcurveGeometry::Transformed(placed) => has_polar_pcurve_basis(placed.basis()),
        _ => false,
    }
}

fn can_scale_pcurve_geometry(geom: &PcurveGeometry, scales: [f64; 2]) -> bool {
    let [u_scale, v_scale] = scales;
    let isotropic = u_scale == v_scale;
    match geom {
        PcurveGeometry::Offset(_) => isotropic,
        PcurveGeometry::PolarHarmonic(_) | PcurveGeometry::PolarNurbs { .. } => {
            u_scale == 1.0 && v_scale.is_finite()
        }
        PcurveGeometry::SphericalGreatCircle(_) => isotropic && u_scale == 1.0,
        PcurveGeometry::Trimmed(trimmed) => can_scale_pcurve_geometry(trimmed.basis(), scales),
        PcurveGeometry::Transformed(placed) => {
            u_scale != 0.0
                && u_scale.is_finite()
                && v_scale != 0.0
                && v_scale.is_finite()
                && (has_polar_pcurve_basis(placed.basis())
                    || can_scale_pcurve_geometry(placed.basis(), scales))
        }
        _ => true,
    }
}

fn scale_pcurve_geometry_in_place(
    ctx: &DecodeContext<'_>,
    slot: &mut PcurveGeometry,
    scales: [f64; 2],
) -> Result<bool, CodecError> {
    let placeholder = PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            cadmpeg_ir::math::Point2::new(0.0, 0.0),
            cadmpeg_ir::math::Point2::new(1.0, 0.0),
        )
        .map_err(CodecError::malformed)?,
    );
    let owned = std::mem::replace(slot, placeholder);
    match owned.scaled_coordinates_owned(ctx, scales)? {
        Ok(scaled) => {
            *slot = scaled;
            Ok(true)
        }
        Err(_) => Ok(false),
    }
}

fn scale_procedural_surface(
    ctx: &DecodeContext<'_>,
    procedural: &mut cadmpeg_ir::geometry::ProceduralSurface,
    scale: PositiveReal,
    partial: &mut bool,
) -> Result<(), CodecError> {
    let factor = scale.get();
    let mut resource_err = None;
    procedural.edit_definition(|definition| match definition {
        ProceduralSurfaceDefinition::Exact(_)
        | ProceduralSurfaceDefinition::SubSurface(_)
        | ProceduralSurfaceDefinition::Subset(_)
        | ProceduralSurfaceDefinition::CurveBounded { .. }
        | ProceduralSurfaceDefinition::Ruled { .. }
        | ProceduralSurfaceDefinition::DegenerateTorus { .. } => {}
        ProceduralSurfaceDefinition::Extrusion(payload) => {
            let Some(dir) = FiniteVector3::new(payload.direction().scale(factor)) else {
                *partial = true;
                return;
            };
            let pos = match payload.native_position() {
                Some(p) => match p.scaled(scale) {
                    Some(scaled) => Some(scaled),
                    None => {
                        *partial = true;
                        return;
                    }
                },
                None => None,
            };
            payload.set_direction(dir);
            payload.set_native_position(pos);
        }
        ProceduralSurfaceDefinition::LinearSweep(payload) => {
            let d = payload.direction().get();
            let Some(dir) =
                DirectionAboveEpsilon::new(Vector3::new(d.x * factor, d.y * factor, d.z * factor))
            else {
                *partial = true;
                return;
            };
            payload.set_direction(dir);
        }
        ProceduralSurfaceDefinition::Revolution(payload) => {
            let Some(origin) = payload.axis_origin().scaled(scale) else {
                *partial = true;
                return;
            };
            payload.set_axis_origin(origin);
        }
        ProceduralSurfaceDefinition::AxisRevolution(payload) => {
            let Some(origin) = payload.axis_origin().scaled(scale) else {
                *partial = true;
                return;
            };
            payload.set_axis_origin(origin);
        }
        ProceduralSurfaceDefinition::Sum(payload) => {
            let Some(bp) = FiniteVector3::new(payload.basepoint().scale(factor)) else {
                *partial = true;
                return;
            };
            payload.set_basepoint(bp);
        }
        ProceduralSurfaceDefinition::Offset(payload) => {
            let Some(dist) = FiniteReal::new(payload.distance().get() * factor) else {
                *partial = true;
                return;
            };
            payload.set_distance(dist);
        }
        ProceduralSurfaceDefinition::ParallelOffset(payload) => {
            let Some(dist) = FiniteReal::new(payload.distance().get() * factor) else {
                *partial = true;
                return;
            };
            payload.set_distance(dist);
        }
        ProceduralSurfaceDefinition::Blend(payload) => {
            let scaled_radius = match payload.radius().clone() {
                BlendRadiusLaw::Constant { signed_radius } => {
                    BlendRadiusLaw::constant(signed_radius.get() * factor).ok()
                }
                BlendRadiusLaw::Linear { start, end } => {
                    BlendRadiusLaw::linear(start.get() * factor, end.get() * factor).ok()
                }
                BlendRadiusLaw::Law { curve } => {
                    match SolvedCurveGeometry::Nurbs(curve).scaled_owned(ctx, scale) {
                        Ok(Ok(SolvedCurveGeometry::Nurbs(scaled))) => {
                            Some(BlendRadiusLaw::Law { curve: scaled })
                        }
                        Ok(_) => None,
                        Err(err) => {
                            resource_err = Some(err);
                            return;
                        }
                    }
                }
            };
            if let Some(radius) = scaled_radius {
                payload.set_radius(radius);
            } else {
                *partial = true;
            }
            // `RollingBallConstruction` carries offsets and trailing parameters
            // without a public mutator on `BlendSurfacePayload`.
            if payload.native().is_some() {
                *partial = true;
            }
        }
        ProceduralSurfaceDefinition::Replica { transform, .. } => {
            let t = transform.translation().get();
            if t.x != 0.0 || t.y != 0.0 || t.z != 0.0 {
                *partial = true;
            }
        }
        _ => {
            *partial = true;
        }
    });
    if let Some(err) = resource_err {
        return Err(err);
    }
    Ok(())
}

fn scale_procedural_curve(
    ctx: &DecodeContext<'_>,
    procedural: &mut cadmpeg_ir::geometry::ProceduralCurve,
    scale: PositiveReal,
    surface_scales: &HashMap<SurfaceId, [f64; 2]>,
    line_curves: &HashSet<CurveId>,
    partial: &mut bool,
) -> Result<(), CodecError> {
    let mut resource_err = None;
    let mut check = |res: Result<(), CodecError>| {
        if let Err(err) = res {
            resource_err = Some(err);
        }
    };
    procedural.edit_definition(|definition| match definition {
        ProceduralCurveDefinition::Exact { .. }
        | ProceduralCurveDefinition::Compound(_)
        | ProceduralCurveDefinition::BlendSpine { .. } => {}
        ProceduralCurveDefinition::Intersection { context, .. } => {
            check(scale_support_context(ctx, context, surface_scales, partial));
        }
        ProceduralCurveDefinition::SurfaceCurve { family, .. } => {
            let context = match family {
                SurfaceCurveFamily::Blend { context, .. }
                | SurfaceCurveFamily::SurfaceConstrained { context, .. }
                | SurfaceCurveFamily::Parametric { context, .. }
                | SurfaceCurveFamily::Skin { context, .. } => context,
            };
            check(scale_support_context(ctx, context, surface_scales, partial));
        }
        ProceduralCurveDefinition::Helix(helix) => {
            if helix.try_scale_lengths(scale.get()).is_err() {
                *partial = true;
            }
        }
        ProceduralCurveDefinition::Law { context, .. } => {
            check(scale_support_context(ctx, context, surface_scales, partial));
            *partial = true;
        }
        ProceduralCurveDefinition::Subset(subset) => {
            if line_curves.contains(subset.source()) {
                *partial = true;
            }
        }
        ProceduralCurveDefinition::Replica { transform, .. } => {
            let t = transform.translation().get();
            if t.x != 0.0 || t.y != 0.0 || t.z != 0.0 {
                *partial = true;
            }
        }
        ProceduralCurveDefinition::ThreeSurfaceIntersection(p) => {
            if context_needs_pcurve_scaling(p.context(), surface_scales)
                || side_needs_pcurve_scaling(p.third(), surface_scales)
            {
                *partial = true;
            }
        }
        ProceduralCurveDefinition::Silhouette(p) => {
            if context_needs_pcurve_scaling(p.context(), surface_scales) {
                *partial = true;
            }
        }
        ProceduralCurveDefinition::Spring(p) => {
            if context_needs_pcurve_scaling(p.support_context(), surface_scales) {
                *partial = true;
            }
        }
        ProceduralCurveDefinition::Projection(p) => {
            if context_needs_pcurve_scaling(p.context(), surface_scales) {
                *partial = true;
            }
        }
        ProceduralCurveDefinition::SurfaceOffset(_)
        | ProceduralCurveDefinition::Deformable(_)
        | ProceduralCurveDefinition::Offset(_)
        | ProceduralCurveDefinition::SpatialOffset(_)
        | ProceduralCurveDefinition::TwoSidedOffset(_)
        | ProceduralCurveDefinition::VectorOffset(_)
        | ProceduralCurveDefinition::TolerantIntersection { .. }
        | ProceduralCurveDefinition::Unknown { .. } => {
            *partial = true;
        }
    });
    if let Some(err) = resource_err {
        return Err(err);
    }
    Ok(())
}

fn side_needs_pcurve_scaling(
    side: &IntcurveSupportSide,
    surface_scales: &HashMap<SurfaceId, [f64; 2]>,
) -> bool {
    if side.pcurve.is_none() {
        return false;
    }
    match side.surface.as_ref().and_then(|s| surface_scales.get(s)) {
        Some(&scales) => scales != [1.0, 1.0],
        None => true,
    }
}

fn context_needs_pcurve_scaling(
    context: &IntcurveSupportContext,
    surface_scales: &HashMap<SurfaceId, [f64; 2]>,
) -> bool {
    context
        .sides()
        .iter()
        .any(|side| side_needs_pcurve_scaling(side, surface_scales))
}

fn scale_support_context(
    ctx: &DecodeContext<'_>,
    context: &mut IntcurveSupportContext,
    surface_scales: &HashMap<SurfaceId, [f64; 2]>,
    partial: &mut bool,
) -> Result<(), CodecError> {
    if !context_needs_pcurve_scaling(context, surface_scales) {
        return Ok(());
    }
    let mut new_sides = context.sides().clone();
    let mut changed = false;
    for side in &mut new_sides {
        let Some(ref mut sp) = side.pcurve else {
            continue;
        };
        let Some(&scales) = side.surface.as_ref().and_then(|s| surface_scales.get(s)) else {
            *partial = true;
            continue;
        };
        if scales == [1.0, 1.0] {
            continue;
        }
        if !can_scale_pcurve_geometry(&sp.geometry, scales) {
            *partial = true;
            continue;
        }
        if scale_pcurve_geometry_in_place(ctx, &mut sp.geometry, scales)? {
            changed = true;
        } else {
            *partial = true;
        }
    }
    if changed {
        let rebuilt = match context.discontinuities() {
            Some(disc) => IntcurveSupportContext::from_parts(
                new_sides,
                context.parameter_range(),
                disc.clone(),
            ),
            None => IntcurveSupportContext::without_discontinuities(
                new_sides,
                context.parameter_range().endpoints(),
            ),
        };
        if let Ok(next) = rebuilt {
            *context = next;
        } else {
            *partial = true;
        }
    }
    Ok(())
}
