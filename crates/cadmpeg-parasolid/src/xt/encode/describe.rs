// SPDX-License-Identifier: Apache-2.0
//! Carrier-kind names for writer refusal messages.

use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::index::records::TopologyRecords;

pub(super) fn solved_surface_kind(geometry: &SolvedSurfaceGeometry) -> String {
    match geometry {
        SolvedSurfaceGeometry::Plane(_) => "plane".to_owned(),
        SolvedSurfaceGeometry::Cylinder(_) => "cylinder".to_owned(),
        SolvedSurfaceGeometry::Cone(_) => "cone".to_owned(),
        SolvedSurfaceGeometry::Sphere(_) => "sphere".to_owned(),
        SolvedSurfaceGeometry::Torus(_) => "torus".to_owned(),
        SolvedSurfaceGeometry::Nurbs(_) => "NURBS".to_owned(),
        SolvedSurfaceGeometry::Polygonal(_) => "polygonal".to_owned(),
        SolvedSurfaceGeometry::Transformed(placed) => {
            format!("transformed {}", solved_surface_kind(placed.basis()))
        }
        SolvedSurfaceGeometry::Unknown { .. } => "opaque".to_owned(),
    }
}

pub(super) fn solved_curve_kind(geometry: &SolvedCurveGeometry) -> String {
    match geometry {
        SolvedCurveGeometry::Line(_) => "line".to_owned(),
        SolvedCurveGeometry::Circle(_) => "circle".to_owned(),
        SolvedCurveGeometry::Ellipse(_) => "ellipse".to_owned(),
        SolvedCurveGeometry::Parabola(_) => "parabola".to_owned(),
        SolvedCurveGeometry::Hyperbola(_) => "hyperbola".to_owned(),
        SolvedCurveGeometry::Degenerate(_) => "degenerate".to_owned(),
        SolvedCurveGeometry::Composite { .. } => "composite".to_owned(),
        SolvedCurveGeometry::Nurbs(_) => "NURBS".to_owned(),
        SolvedCurveGeometry::Polyline(_) => "polyline".to_owned(),
        SolvedCurveGeometry::Transformed(placed) => {
            format!("transformed {}", solved_curve_kind(placed.basis()))
        }
        SolvedCurveGeometry::Unknown { .. } => "opaque".to_owned(),
    }
}

fn procedural_surface_name(definition: &ProceduralSurfaceDefinition) -> &'static str {
    match definition {
        ProceduralSurfaceDefinition::Exact(_) => "exact",
        ProceduralSurfaceDefinition::Compound(_) => "compound",
        ProceduralSurfaceDefinition::SubSurface(_) => "sub-surface",
        ProceduralSurfaceDefinition::Taper(_) => "taper",
        ProceduralSurfaceDefinition::Loft(_) => "loft",
        ProceduralSurfaceDefinition::CompoundLoft(_) => "compound loft",
        ProceduralSurfaceDefinition::RevisionCompoundLoft { .. } => "revision compound loft",
        ProceduralSurfaceDefinition::ScaledCompoundLoft(_) => "scaled compound loft",
        ProceduralSurfaceDefinition::Skin(_) => "skin",
        ProceduralSurfaceDefinition::RevisionSkin { .. } => "revision skin",
        ProceduralSurfaceDefinition::Law(_) => "law",
        ProceduralSurfaceDefinition::Net(_) => "net",
        ProceduralSurfaceDefinition::G2Blend(_) => "G2 blend",
        ProceduralSurfaceDefinition::RevisionG2Blend { .. } => "revision G2 blend",
        ProceduralSurfaceDefinition::VariableBlend(_) => "variable blend",
        ProceduralSurfaceDefinition::VertexBlend(_) => "vertex blend",
        ProceduralSurfaceDefinition::Extrusion(_) => "extrusion",
        ProceduralSurfaceDefinition::LinearSweep(_) => "linear sweep",
        ProceduralSurfaceDefinition::Revolution(_) => "revolution",
        ProceduralSurfaceDefinition::AxisRevolution(_) => "axis revolution",
        ProceduralSurfaceDefinition::Sum(_) => "sum",
        ProceduralSurfaceDefinition::Sweep(_) => "sweep",
        ProceduralSurfaceDefinition::TSpline { .. } => "T-spline",
        ProceduralSurfaceDefinition::Helix { .. } => "helix",
        ProceduralSurfaceDefinition::Deformable(_) => "deformable",
        ProceduralSurfaceDefinition::Offset(_) => "offset",
        ProceduralSurfaceDefinition::Subset(_) => "subset",
        ProceduralSurfaceDefinition::Replica { .. } => "replica",
        ProceduralSurfaceDefinition::ParallelOffset(_) => "parallel offset",
        ProceduralSurfaceDefinition::DegenerateTorus { .. } => "degenerate torus",
        ProceduralSurfaceDefinition::CurveBounded { .. } => "curve-bounded",
        ProceduralSurfaceDefinition::Ruled { .. } => "ruled",
        ProceduralSurfaceDefinition::Blend(_) => "blend",
        ProceduralSurfaceDefinition::RollingBallJet(_) => "rolling-ball jet",
        ProceduralSurfaceDefinition::Unknown { .. } => "unknown",
    }
}

fn procedural_curve_name(definition: &ProceduralCurveDefinition) -> &'static str {
    match definition {
        ProceduralCurveDefinition::Exact { .. } => "exact",
        ProceduralCurveDefinition::Law { .. } => "law",
        ProceduralCurveDefinition::Compound(_) => "compound",
        ProceduralCurveDefinition::Helix(_) => "helix",
        ProceduralCurveDefinition::Intersection { .. } => "intersection",
        ProceduralCurveDefinition::TolerantIntersection { .. } => "tolerant intersection",
        ProceduralCurveDefinition::ThreeSurfaceIntersection(_) => "three-surface intersection",
        ProceduralCurveDefinition::SurfaceCurve { .. } => "surface curve",
        ProceduralCurveDefinition::Silhouette(_) => "silhouette",
        ProceduralCurveDefinition::SurfaceOffset(_) => "surface offset",
        ProceduralCurveDefinition::Spring(_) => "spring",
        ProceduralCurveDefinition::Deformable(_) => "deformable",
        ProceduralCurveDefinition::Projection(_) => "projection",
        ProceduralCurveDefinition::Offset(_) => "offset",
        ProceduralCurveDefinition::SpatialOffset(_) => "spatial offset",
        ProceduralCurveDefinition::TwoSidedOffset(_) => "two-sided offset",
        ProceduralCurveDefinition::VectorOffset(_) => "vector offset",
        ProceduralCurveDefinition::Subset(_) => "subset",
        ProceduralCurveDefinition::Replica { .. } => "replica",
        ProceduralCurveDefinition::BlendSpine { .. } => "blend spine",
        ProceduralCurveDefinition::Unknown { .. } => "unknown",
    }
}

fn procedural_kind<T>(item: Option<&T>, name: fn(&T) -> &'static str) -> &'static str {
    item.map_or("unresolved", name)
}

fn format_procedural_kind<S>(
    procedural: &str,
    cache: Option<&S>,
    solved_kind: fn(&S) -> String,
) -> String {
    format!(
        "procedural {procedural} with {}",
        cache.map_or_else(
            || "no solved cache".to_owned(),
            |cache| format!("a {} cache", solved_kind(cache)),
        )
    )
}

pub(super) fn procedural_surface_kind(
    records: &TopologyRecords<'_>,
    construction: &cadmpeg_ir::ids::ProceduralSurfaceId,
) -> &'static str {
    procedural_kind(records.procedural_surfaces(construction.as_str()), |p| {
        procedural_surface_name(p.definition())
    })
}

pub(super) fn procedural_curve_kind(
    records: &TopologyRecords<'_>,
    construction: &cadmpeg_ir::ids::ProceduralCurveId,
) -> &'static str {
    procedural_kind(records.procedural_curves(construction.as_str()), |p| {
        procedural_curve_name(p.definition())
    })
}

pub(super) fn surface_kind(records: &TopologyRecords<'_>, geometry: &SurfaceGeometry) -> String {
    match geometry {
        SurfaceGeometry::Solved(solved) => solved_surface_kind(solved),
        SurfaceGeometry::Procedural {
            construction,
            cache,
        } => format_procedural_kind(
            procedural_surface_kind(records, construction),
            cache.as_ref(),
            solved_surface_kind,
        ),
    }
}

pub(super) fn curve_kind(records: &TopologyRecords<'_>, geometry: &CurveGeometry) -> String {
    match geometry {
        CurveGeometry::Solved(solved) => solved_curve_kind(solved),
        CurveGeometry::Procedural {
            construction,
            cache,
        } => format_procedural_kind(
            procedural_curve_kind(records, construction),
            cache.as_ref(),
            solved_curve_kind,
        ),
    }
}

/// The kind name of one parameter-space curve carrier.
pub fn pcurve_kind(geometry: &PcurveGeometry) -> &'static str {
    match geometry {
        PcurveGeometry::Line(_) => "line",
        PcurveGeometry::PolarHarmonic(_) => "polar harmonic",
        PcurveGeometry::PolarNurbs { .. } => "polar NURBS",
        PcurveGeometry::SphericalGreatCircle(_) => "spherical great circle",
        PcurveGeometry::Circle(_) => "circle",
        PcurveGeometry::Ellipse(_) => "ellipse",
        PcurveGeometry::Harmonic(_) => "harmonic",
        PcurveGeometry::Parabola(_) => "parabola",
        PcurveGeometry::Hyperbola(_) => "hyperbola",
        PcurveGeometry::Hyperbolic(_) => "hyperbolic",
        PcurveGeometry::Nurbs { .. } => "NURBS",
        PcurveGeometry::Transformed(_) => "transformed",
        PcurveGeometry::Trimmed(_) => "trimmed",
        PcurveGeometry::Offset(_) => "offset",
    }
}

#[cfg(test)]
mod tests {
    use super::{curve_kind, surface_kind};
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::{
        CurveGeometry, ProceduralCurve, ProceduralSurface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{ProceduralCurveId, ProceduralSurfaceId};
    use cadmpeg_ir::index::records::TopologyRecords;

    #[test]
    fn procedural_kind_labels_are_stable_prose_not_debug_names() {
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("example cube");
        let surf_id = ProceduralSurfaceId::mint("test:model:ps#0").expect("id");
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            surf_id.clone(),
            ProceduralSurfaceDefinition::DegenerateTorus { select_outer: true },
            None,
        ));
        let curve_id = ProceduralCurveId::mint("test:model:pc#0").expect("id");
        ir.geometry.procedural_curves.push(ProceduralCurve::new(
            curve_id.clone(),
            ProceduralCurveDefinition::Exact { cache: None },
        ));
        let records = TopologyRecords::new(&ir.geometry);
        assert_eq!(
            surface_kind(
                &records,
                &SurfaceGeometry::Procedural {
                    construction: surf_id,
                    cache: None,
                },
            ),
            "procedural degenerate torus with no solved cache"
        );
        assert_eq!(
            curve_kind(
                &records,
                &CurveGeometry::Procedural {
                    construction: curve_id,
                    cache: None,
                },
            ),
            "procedural exact with no solved cache"
        );
    }
}
