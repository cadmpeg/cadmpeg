//! The 3D carrier of an edge that states only a parameter curve on a face.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::approximation::lift_nurbs_on_plane;
use cadmpeg_ir::eval::decode::{pcurve_uv, surface_point};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::eval::{model_surface_point_by_id, rolling_ball_jet_point, surface_isocurve};
use cadmpeg_ir::geometry::nurbs::{nurbs_pcurve_parameter_domain, SurfaceParameterAxis};
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3};

/// Relative spread within which poles share a surface parameter.
const CONSTANT_POLE_TOLERANCE: f64 = 1.0e-9;

/// How one face states the edge in its parameters.
pub(crate) enum Lifted {
    /// An exact curve, and its range in the direction of the parameter curve.
    Solved {
        geometry: SolvedCurveGeometry,
        range: [f64; 2],
    },
    /// The curve on the surface, over the domain of the parameter curve.
    OnSurface { range: [f64; 2] },
}

/// The support of a face.
pub(crate) enum Support<'a> {
    Surface(&'a SurfaceGeometry),
    Jet(&'a ProceduralSurfaceDefinition),
    /// A surface that its construction states, evaluated through the model.
    Model {
        index: &'a ModelIndex<'a>,
        surface: SurfaceId,
    },
}

impl Support<'_> {
    /// The point of the support at the carrier parameters `uv`.
    pub(crate) fn point(
        &self,
        ctx: &DecodeContext<'_>,
        uv: Point2,
    ) -> Result<Option<Point3>, CodecError> {
        let point = match self {
            Self::Surface(surface) => finite_or_refusal(surface_point(ctx, surface, uv.u, uv.v))?,
            Self::Jet(jet) => finite_or_refusal(rolling_ball_jet_point(jet, uv.u, uv.v))?,
            Self::Model { index, surface } => finite_or_refusal(model_surface_point_by_id(
                ctx.into(),
                index,
                surface,
                uv.u,
                uv.v,
            ))?,
        };
        Ok(point.map(cadmpeg_ir::scalar::FinitePoint3::get))
    }
}

/// The knot domain of `nurbs`.
pub(crate) fn pcurve_domain(nurbs: &PcurveNurbs) -> Option<[f64; 2]> {
    nurbs_pcurve_parameter_domain(nurbs.degree(), nurbs.knots(), nurbs.pole_rows().count())
        .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
}

/// The surface parameter that every pole of `nurbs` shares, when one does.
fn constant_axis(nurbs: &PcurveNurbs) -> Option<(SurfaceParameterAxis, f64)> {
    let flat = nurbs.lift(|uv| Point3::new(uv.u, uv.v, 0.0)).ok()?;
    let poles = flat.pole_rows();
    let first = poles.point_at(0)?.get();
    let same = |a: f64, b: f64| (a - b).abs() <= CONSTANT_POLE_TOLERANCE * a.abs().max(1.0);
    let mut u = true;
    let mut v = true;
    for index in 1..poles.count() {
        let pole = poles.point_at(index)?.get();
        u &= same(first.x, pole.x);
        v &= same(first.y, pole.y);
    }
    match (u, v) {
        (true, false) => Some((SurfaceParameterAxis::U, first.x)),
        (false, true) => Some((SurfaceParameterAxis::V, first.y)),
        _ => None,
    }
}

fn isoline(
    ctx: &DecodeContext<'_>,
    surface: &SolvedSurfaceGeometry,
    nurbs: &PcurveNurbs,
    ends: [Point2; 2],
) -> Result<Option<Lifted>, CodecError> {
    let Some((axis, at)) = constant_axis(nurbs) else {
        return Ok(None);
    };
    let along = ends.map(|uv| match axis {
        SurfaceParameterAxis::U => uv.v,
        SurfaceParameterAxis::V => uv.u,
    });
    let Some(curve) = surface_isocurve(ctx, surface, axis, at, along[0])? else {
        return Ok(None);
    };
    let range = along.map(|t| curve.parameter(t));
    Ok(Some(Lifted::Solved {
        geometry: curve.geometry,
        range,
    }))
}

/// The points of the face at the two ends of `pcurve`.
pub(crate) fn end_points(
    ctx: &DecodeContext<'_>,
    support: &Support<'_>,
    pcurve: &PcurveGeometry,
    domain: [f64; 2],
) -> Result<Option<[Point3; 2]>, CodecError> {
    let point = |t: f64| -> Result<Option<Point3>, CodecError> {
        let Some(uv) = finite_or_refusal(pcurve_uv(ctx, pcurve, t))? else {
            return Ok(None);
        };
        support.point(ctx, uv.get())
    };
    Ok(point(domain[0])?
        .zip(point(domain[1])?)
        .map(|(start, end)| [start, end]))
}

/// The most exact carrier that `support` and `pcurve` give.
pub(crate) fn lift(
    ctx: &DecodeContext<'_>,
    support: &Support<'_>,
    pcurve: &PcurveGeometry,
) -> Result<Option<Lifted>, CodecError> {
    let PcurveGeometry::Nurbs { nurbs } = pcurve else {
        return Ok(None);
    };
    let Some(domain) = pcurve_domain(nurbs) else {
        return Ok(None);
    };
    if let Support::Surface(surface) = support {
        let Some(surface) = surface.solved() else {
            return Ok(None);
        };
        let ends = [
            pcurve_uv(ctx, pcurve, domain[0]),
            pcurve_uv(ctx, pcurve, domain[1]),
        ];
        // On a plane only a segment is its own isoline: a longer parameter
        // curve can leave the range of its ends.
        let segment = nurbs.degree() == 1 && nurbs.pole_rows().count() == 2;
        if let [Ok(start), Ok(end)] = ends {
            if segment || !matches!(surface, SolvedSurfaceGeometry::Plane(_)) {
                if let Some(found) = isoline(ctx, surface, nurbs, [start.get(), end.get()])? {
                    return Ok(Some(found));
                }
            }
        }
        if let SolvedSurfaceGeometry::Plane(plane) = surface {
            if let Some(curve) = lift_nurbs_on_plane(nurbs, plane, domain) {
                return Ok(Some(Lifted::Solved {
                    geometry: SolvedCurveGeometry::Nurbs(curve),
                    range: domain,
                }));
            }
        }
    }
    Ok(Some(Lifted::OnSurface { range: domain }))
}
