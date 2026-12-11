// SPDX-License-Identifier: Apache-2.0
//! Carrier-kind names for writer refusal messages.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};

/// The leading identifier of a `Debug` rendering, which is the variant name of
/// an enum value.
fn variant_name(debug: &str) -> &str {
    let end = debug
        .find(|character: char| !(character.is_alphanumeric() || character == '_'))
        .unwrap_or(debug.len());
    &debug[..end]
}

/// The kind name of one solved surface carrier, with the basis chain of a
/// placed carrier.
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

/// The kind name of one solved curve carrier, with the basis chain of a placed
/// carrier.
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

/// The construction kind of one procedural surface.
pub(super) fn procedural_surface_kind(
    ir: &CadIr,
    construction: &cadmpeg_ir::ids::ProceduralSurfaceId,
) -> String {
    ir.geometry
        .procedural_surfaces
        .iter()
        .find(|procedural| &procedural.id == construction)
        .map_or_else(
            || "unresolved".to_owned(),
            |procedural| variant_name(&format!("{:?}", procedural.definition())).to_owned(),
        )
}

/// The construction kind of one procedural curve.
pub(super) fn procedural_curve_kind(
    ir: &CadIr,
    construction: &cadmpeg_ir::ids::ProceduralCurveId,
) -> String {
    ir.geometry
        .procedural_curves
        .iter()
        .find(|procedural| &procedural.id == construction)
        .map_or_else(
            || "unresolved".to_owned(),
            |procedural| variant_name(&format!("{:?}", procedural.definition())).to_owned(),
        )
}

/// The kind name of one surface carrier: the solved kind, or the procedural
/// construction kind and the kind of its solved cache.
pub(super) fn surface_kind(ir: &CadIr, geometry: &SurfaceGeometry) -> String {
    match geometry {
        SurfaceGeometry::Solved(solved) => solved_surface_kind(solved),
        SurfaceGeometry::Procedural {
            construction,
            cache,
        } => format!(
            "procedural {} with {}",
            procedural_surface_kind(ir, construction),
            cache.as_ref().map_or_else(
                || "no solved cache".to_owned(),
                |cache| format!("a {} cache", solved_surface_kind(cache))
            )
        ),
    }
}

/// The kind name of one curve carrier: the solved kind, or the procedural
/// construction kind and the kind of its solved cache.
pub(super) fn curve_kind(ir: &CadIr, geometry: &CurveGeometry) -> String {
    match geometry {
        CurveGeometry::Solved(solved) => solved_curve_kind(solved),
        CurveGeometry::Procedural {
            construction,
            cache,
        } => format!(
            "procedural {} with {}",
            procedural_curve_kind(ir, construction),
            cache.as_ref().map_or_else(
                || "no solved cache".to_owned(),
                |cache| format!("a {} cache", solved_curve_kind(cache))
            )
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
