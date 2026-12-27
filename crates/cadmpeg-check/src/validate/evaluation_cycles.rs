// SPDX-License-Identifier: Apache-2.0
//! Cross-record curve and surface dependencies used by model evaluation.

use cadmpeg_core::graph::keyed_cycles;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

fn curve_dependencies(definition: &ProceduralCurveDefinition) -> Vec<&str> {
    match definition {
        ProceduralCurveDefinition::Replica { source, .. } => vec![source.as_str()],
        ProceduralCurveDefinition::Subset(payload) => {
            vec![payload.source().as_str()]
        }
        ProceduralCurveDefinition::TolerantIntersection {
            construction,
            parameterization: Some(_),
            ..
        } => construction
            .supports()
            .iter()
            .map(cadmpeg_ir::ids::SurfaceId::as_str)
            .collect::<Vec<_>>(),
        _ => definition
            .plane_offset()
            .map(|offset| offset.source.as_str())
            .into_iter()
            .collect(),
    }
}

fn surface_dependencies(definition: &ProceduralSurfaceDefinition) -> Vec<&str> {
    match definition {
        ProceduralSurfaceDefinition::AxisRevolution(payload) => {
            vec![payload.directrix().as_str()]
        }
        ProceduralSurfaceDefinition::Extrusion(payload) => {
            vec![payload.directrix().as_str()]
        }
        ProceduralSurfaceDefinition::LinearSweep(payload) => {
            vec![payload.directrix().as_str()]
        }
        ProceduralSurfaceDefinition::Revolution(payload) => {
            vec![payload.directrix().as_str()]
        }
        ProceduralSurfaceDefinition::Ruled { first, second, .. } => {
            vec![first.as_str(), second.as_str()]
        }
        ProceduralSurfaceDefinition::Sum(payload) => {
            vec![payload.first().as_str(), payload.second().as_str()]
        }
        ProceduralSurfaceDefinition::Sweep(payload) if payload.native().is_some() => {
            vec![payload.profile().as_str(), payload.spine().as_str()]
        }
        ProceduralSurfaceDefinition::Blend(payload) => {
            if let Some(native) = payload.native() {
                native
                    .sides
                    .iter()
                    .filter_map(|side| {
                        side.surface
                            .as_ref()
                            .map(|support| support.surface.as_str())
                    })
                    .chain(std::iter::once(native.slice.as_str()))
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            }
        }
        ProceduralSurfaceDefinition::VariableBlend(payload) => payload
            .construction()
            .sides
            .iter()
            .filter_map(|side| {
                side.surface
                    .as_ref()
                    .map(|support| support.surface.as_str())
            })
            .collect::<Vec<_>>(),
        ProceduralSurfaceDefinition::CurveBounded { support, .. } => {
            vec![support.as_str()]
        }
        ProceduralSurfaceDefinition::Replica { source, .. } => {
            vec![source.as_str()]
        }
        ProceduralSurfaceDefinition::Subset(payload) => {
            vec![payload.support().as_str()]
        }
        ProceduralSurfaceDefinition::ParallelOffset(payload) => {
            vec![payload.support().as_str()]
        }
        ProceduralSurfaceDefinition::Offset(payload) => {
            vec![payload.support().as_str()]
        }
        _ => Vec::new(),
    }
}

pub(super) fn check_evaluation_cycles<'ir>(
    ir: &'ir CadIr,
    index: &ModelIndex<'ir>,
    findings: &mut Vec<Finding>,
) {
    let curves = ir.geometry.curves.iter().filter_map(|curve| {
        let id = curve.id.as_str();
        let procedural = index.procedural_curves_for_curve(id, StandardIndex)?;
        Some((id, curve_dependencies(procedural.first()?.definition())))
    });
    let surfaces = ir.geometry.surfaces.iter().filter_map(|surface| {
        let id = surface.id.as_str();
        let procedural = index.procedural_surface_for_surface(id, StandardIndex)?;
        Some((id, surface_dependencies(procedural.definition())))
    });
    let dependent = curves.chain(surfaces).filter(|(_, on)| !on.is_empty());
    for cycle in keyed_cycles(dependent).sets {
        findings.push(Finding {
            related: cycle[1..].iter().map(|&id| id.to_owned()).collect(),
            entity: Some(cycle[0].to_owned()),
            ..Finding::new(
                Check::ReferentialIntegrity,
                cadmpeg_ir::rule_name!("evaluation_cycles.malformed-curve-surface-reference-cycle"),
                Severity::Error,
                format!(
                    "malformed curve/surface reference cycle: {}",
                    cycle.join(", ")
                ),
            )
        });
    }
}

#[cfg(test)]
mod tests;
