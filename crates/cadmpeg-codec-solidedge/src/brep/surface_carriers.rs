// SPDX-License-Identifier: Apache-2.0
//! Construction surface carriers and their dependency boundary.

use super::{curve_id, ptr, resolved_surface, surface_id, Emitted, MM_PER_METRE};
use crate::geometry::{self, Nodes};
use crate::loss::SolidEdgeLossCode;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{BlendSurfacePayload, OffsetSurfaceConstruction};
use cadmpeg_ir::geometry::ProceduralSurface;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, FaceId, SurfaceId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::unknown::part::dropped_with;
use cadmpeg_ir::CadIr;
use cadmpeg_parasolid::records::node_type as kind;
use cadmpeg_parasolid::records::primary::Node;
use std::collections::{BTreeMap, BTreeSet};

/// Offset links followed from a surface to the spun surface it offsets.
// resource-cap: MAX_OFFSET_LINKS = 2
const MAX_OFFSET_LINKS: usize = 8;
/// The two radii of a constant-radius blend differ by at most this, in metres.
const EPS_EQUAL_RADII: f64 = 1.0e-9;

#[derive(Clone, Copy)]
pub(super) struct CarrierSource<'a, 'b> {
    pub nodes: &'a Nodes<'b>,
    pub stream: u32,
}

fn construction_inputs(
    definition: &ProceduralSurfaceDefinition,
) -> (Vec<SurfaceId>, Option<CurveId>) {
    match definition {
        ProceduralSurfaceDefinition::LinearSweep(sweep) => {
            (Vec::new(), Some(sweep.directrix().clone()))
        }
        ProceduralSurfaceDefinition::AxisRevolution(revolution) => {
            (Vec::new(), Some(revolution.directrix().clone()))
        }
        ProceduralSurfaceDefinition::Offset(offset) => (vec![offset.support().clone()], None),
        ProceduralSurfaceDefinition::Blend(blend) => (
            blend
                .supports()
                .iter()
                .flatten()
                .map(|support| support.surface.clone())
                .collect(),
            blend.spine().clone(),
        ),
        _ => (Vec::new(), None),
    }
}

/// Drops the surface of each face of `dropped`, and each solved surface of
/// `supports`, that no stated face uses and no stated construction names. Its
/// construction leaves with it, and so do the surfaces and the curve of that
/// construction where nothing else uses them. A procedural support stays,
/// because its own construction carries it. An intersection curve that is
/// stated without its construction names no support.
pub(super) fn drop_unused_surfaces(
    nodes: &Nodes<'_>,
    ir: &mut CadIr,
    stream: u32,
    supports: &BTreeSet<u32>,
    dropped: Vec<(FaceId, u32)>,
    losses: &mut Vec<LossNote>,
) {
    if supports.is_empty() && dropped.is_empty() {
        return;
    }
    let constructions: BTreeMap<_, _> = ir
        .geometry
        .procedural_surfaces
        .iter()
        .map(|procedural| (&procedural.id, procedural.definition()))
        .collect();
    let inputs: BTreeMap<SurfaceId, (Vec<SurfaceId>, Option<CurveId>)> = ir
        .geometry
        .surfaces
        .iter()
        .filter_map(|surface| {
            let definition = constructions.get(surface.geometry.procedural_construction()?)?;
            Some((surface.id.clone(), construction_inputs(definition)))
        })
        .collect();
    let mut pending: Vec<SurfaceId> = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.surface.clone())
        .collect();
    for procedural in &ir.geometry.procedural_curves {
        if let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition() {
            pending.extend(
                context
                    .sides()
                    .iter()
                    .filter_map(|side| side.surface.clone()),
            );
        }
    }
    let mut named = BTreeSet::new();
    while let Some(surface) = pending.pop() {
        if let Some((surfaces, _)) = inputs.get(&surface) {
            if !named.contains(&surface) {
                pending.extend(surfaces.iter().cloned());
            }
        }
        named.insert(surface);
    }
    let mut unused: Vec<(Option<FaceId>, SurfaceId, bool)> = supports
        .iter()
        .map(|index| (None, resolved_surface(nodes, stream, *index), true))
        .chain(
            dropped
                .into_iter()
                .map(|(face, index)| (Some(face), resolved_surface(nodes, stream, index), false)),
        )
        .collect();
    let mut remaining = ir
        .geometry
        .surfaces
        .iter()
        .enumerate()
        .map(|(i, row)| (row.id.clone(), i))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut edge_curves: Option<BTreeSet<CurveId>> = None;
    while let Some((face, surface, support)) = unused.pop() {
        if named.contains(&surface) {
            continue;
        }
        let Some(&slot) = remaining.get(&surface) else {
            continue;
        };
        if support
            && ir.geometry.surfaces[slot]
                .geometry
                .procedural_construction()
                .is_some()
        {
            continue;
        }
        remaining.remove(&surface);
        let record = &ir.geometry.surfaces[slot];
        losses.push(match face {
            Some(face) => dropped_with(&surface, &face),
            None => SolidEdgeLossCode::IntersectionSupportDropped.note(format!(
                "surface {} supports only intersection curves that are stated without their construction",
                surface.as_str()
            )),
        });
        let Some(construction) = record.geometry.procedural_construction() else {
            continue;
        };
        ir.geometry
            .procedural_surfaces
            .retain(|procedural| &procedural.id != construction);
        losses.push(dropped_with(construction, &surface));
        let Some((surfaces, curve)) = inputs.get(&surface) else {
            continue;
        };
        unused.extend(surfaces.iter().map(|input| (None, input.clone(), false)));
        let Some(curve) = curve else {
            continue;
        };
        let curves_used = edge_curves.get_or_insert_with(|| {
            ir.geometry
                .edges
                .iter()
                .filter_map(|edge| edge.carrier.curve().cloned())
                .collect()
        });
        let used = curves_used.contains(curve)
            || ir.geometry.procedural_surfaces.iter().any(|procedural| {
                construction_inputs(procedural.definition()).1.as_ref() == Some(curve)
            });
        if !used {
            ir.geometry.curves.retain(|record| &record.id != curve);
            losses.push(dropped_with(curve, &surface));
        }
    }
    ir.geometry
        .surfaces
        .retain(|row| remaining.contains_key(&row.id));
}

pub(super) fn construction_surface(
    ctx: &DecodeContext<'_>,
    source: CarrierSource<'_, '_>,
    ir: &mut CadIr,
    emitted: &mut Emitted,
    index: u32,
    depth: usize,
    losses: &mut Vec<LossNote>,
) -> Result<bool, CodecError> {
    let lengths = (
        ir.geometry.surfaces.len(),
        ir.geometry.curves.len(),
        ir.geometry.procedural_surfaces.len(),
        ir.geometry.procedural_curves.len(),
    );
    let loss_count = losses.len();
    let result = construction_surface_inner(ctx, source, ir, emitted, index, depth, losses);
    if !matches!(result, Ok(true)) {
        losses.truncate(loss_count);
        ir.geometry.surfaces.truncate(lengths.0);
        ir.geometry.curves.truncate(lengths.1);
        ir.geometry.procedural_surfaces.truncate(lengths.2);
        ir.geometry.procedural_curves.truncate(lengths.3);
        emitted.curves.retain(|_, slot| *slot < lengths.1);
        emitted.surfaces.retain(|_, slot| *slot < lengths.0);
        emitted.surface_count = emitted.surface_count.min(lengths.0);
    }
    result
}

/// The spine parameters at which a construction is evaluated for admission:
/// the middle stored point, then the middle of the domain. A spine stored as a
/// coarse chart departs from the exact spine between its points.
fn spine_stations(spine: &Curve) -> Option<[f64; 2]> {
    let Some(SolvedCurveGeometry::Nurbs(nurbs)) = spine.geometry.solved() else {
        return spine.parameter_range.map(|range| {
            let middle = 0.5 * range.lower() + 0.5 * range.upper();
            [middle, middle]
        });
    };
    let knots = nurbs.knots().as_slice();
    let degree = usize::try_from(nurbs.degree()).ok()?;
    let last = nurbs.pole_count();
    Some([
        knots[degree + (last - degree) / 2],
        0.5 * knots[degree] + 0.5 * knots[last],
    ])
}

fn construction_surface_inner(
    ctx: &DecodeContext<'_>,
    source: CarrierSource<'_, '_>,
    ir: &mut CadIr,
    emitted: &mut Emitted,
    index: u32,
    depth: usize,
    losses: &mut Vec<LossNote>,
) -> Result<bool, CodecError> {
    let CarrierSource { nodes, stream } = source;
    let owner = resolved_surface(nodes, stream, index);
    if let Some(surface) = emitted.surface(ir, &owner) {
        return Ok(!matches!(
            surface.geometry.solved(),
            Some(SolvedSurfaceGeometry::Unknown { .. })
        ));
    }
    if depth >= 32 {
        return Ok(false);
    }
    let Some(node) = nodes.get(&index).copied() else {
        return Ok(false);
    };
    let dependency = |index, ir: &mut CadIr, emitted: &mut Emitted, losses: &mut Vec<LossNote>| {
        construction_surface(ctx, source, ir, emitted, index, depth + 1, losses)
    };
    if node.kind() == kind::SPUN_SURF {
        spun_surface(source, ir, emitted, index, node, losses)?;
        return Ok(ir.geometry.surfaces.last().is_some_and(|surface| {
            !matches!(
                surface.geometry.solved(),
                Some(SolvedSurfaceGeometry::Unknown { .. })
            )
        }));
    }
    if node.kind() == kind::SWEPT_SURF {
        super::swept_surface(source, ir, emitted, index, node, losses)?;
        return Ok(ir.geometry.surfaces.last().is_some_and(|surface| {
            !matches!(
                surface.geometry.solved(),
                Some(SolvedSurfaceGeometry::Unknown { .. })
            )
        }));
    }
    let definition = match node.kind() {
        kind::BLEND_BOUND => {
            let Some(blend) = node.pointer("blend") else {
                return Ok(false);
            };
            return dependency(blend, ir, emitted, losses);
        }
        kind::BLEND_SURF => {
            let (Some(supports), Some(spine), Some(radii)) = (
                node.pointer_array::<2>("surface"),
                node.pointer("spine"),
                node.real_array::<2>("range"),
            ) else {
                return Ok(false);
            };
            let subtype = node.char("blend_type");
            let canal = radii.iter().all(|r| *r == 0.0);
            if !matches!(subtype, Some(b'R' | b'E'))
                || radii.iter().any(|r| !r.is_finite())
                || (!canal && radii.contains(&0.0))
                || (canal && subtype != Some(b'R'))
                || (radii[0].abs() - radii[1].abs()).abs() > EPS_EQUAL_RADII
            {
                return Ok(false);
            }
            for support in supports {
                if !dependency(support, ir, emitted, losses)? {
                    return Ok(false);
                }
            }
            let spine_id = curve_id(stream, spine);
            if !emitted.curves.contains_key(&spine_id) {
                let Some(source) = nodes.get(&spine).copied() else {
                    return Ok(false);
                };
                let source = geometry::trim_basis(nodes, source);
                let mut projected = geometry::curve(nodes, source);
                if projected.is_none() && source.kind() == kind::INTERSECTION {
                    projected = crate::intersection::nurbs_isoline(ctx, nodes, source)?;
                    if projected.is_none() {
                        match crate::chart::project(ctx, nodes, source) {
                            Ok(chart) => {
                                projected = Some(CurveGeometry::Solved(
                                    SolvedCurveGeometry::Nurbs(chart.curve),
                                ));
                            }
                            Err(crate::chart::ChartError::Refusal(error)) => return Err(error),
                            Err(crate::chart::ChartError::Data(_)) => {}
                        }
                    }
                }
                let Some(geometry) = projected else {
                    return Ok(false);
                };
                emitted.push_curve(
                    ir,
                    Curve {
                        id: spine_id.clone(),
                        geometry,
                        parameter_range: None,
                        source_object: None,
                    },
                );
            }
            let Some(thumbs) = node.real_array::<2>("thumb_weight") else {
                return Ok(false);
            };
            let offsets = std::array::from_fn::<_, 2, _>(|side| {
                cadmpeg_parasolid::xt::carrier::blend::stated_support_offset(
                    radii[side],
                    thumbs[side],
                    nodes
                        .get(&supports[side])
                        .is_some_and(|n| n.char("sense") == Some(b'-')),
                )
            });
            let [Some(first), Some(second)] = offsets else {
                return Ok(false);
            };
            let offsets = [first, second];
            let Some(radius) = cadmpeg_ir::scalar::Length::new(radii[0] * MM_PER_METRE) else {
                return Ok(false);
            };
            let Ok(payload) = BlendSurfacePayload::try_new(
                std::array::from_fn(|side| {
                    Some(cadmpeg_parasolid::xt::carrier::blend::support_from_offset(
                        resolved_surface(nodes, stream, supports[side]),
                        offsets[side],
                    ))
                }),
                Some(spine_id),
                BlendRadiusLaw::Constant {
                    signed_radius: radius,
                },
                BlendCrossSection::Circular,
                None,
            ) else {
                return Ok(false);
            };
            if node.char("blend_type") == Some(b'E') {
                losses.push(
                    SolidEdgeLossCode::SurfaceBlendSubtypeAssumed.note(
                        "BLEND_SURF subtype E uses the shared constant circular canal reading",
                    ),
                );
            }
            ProceduralSurfaceDefinition::Blend(payload)
        }
        kind::OFFSET_SURF => {
            let (Some(support), Some(distance)) = (node.pointer("surface"), node.real("offset"))
            else {
                return Ok(false);
            };
            if !dependency(support, ir, emitted, losses)? {
                return Ok(false);
            }
            let b_surface = nodes
                .get(&support)
                .and_then(|support| offset_terminal(nodes, *support))
                .filter(|terminal| terminal.kind() == kind::B_SURFACE);
            let support = resolved_surface(nodes, stream, support);
            let factor = match b_surface {
                Some(terminal) if terminal.char("sense") == Some(b'-') => -1.0,
                Some(_) => 1.0,
                None => cadmpeg_parasolid::xt::carrier::offset::offset_distance_factor(
                    ir,
                    &support,
                    node.char("sense") == Some(b'-'),
                ),
            };
            let Some(distance) =
                cadmpeg_ir::scalar::FiniteReal::new(distance * MM_PER_METRE * factor)
            else {
                return Ok(false);
            };
            ProceduralSurfaceDefinition::Offset(
                OffsetSurfaceConstruction::neutral(support, distance)
                    .with_linear_support_extension(true),
            )
        }
        _ => {
            let Some(geometry) = geometry::surface(nodes, node) else {
                return Ok(false);
            };
            ir.geometry.surfaces.push(Surface {
                id: owner,
                geometry,
                source_object: None,
            });
            return Ok(true);
        }
    };
    let construction = cadmpeg_ir::ids::ProceduralSurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "brep", "surface-construction"),
        (u64::from(stream) << 32) | u64::from(index),
    );
    ir.geometry.surfaces.push(Surface {
        id: owner.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
        source_object: None,
    });
    let admitted = cadmpeg_ir::document::procedural::ProceduralAdmission::new(&ir.geometry)
        .add_surface(
            &mut ir.geometry,
            &owner,
            ProceduralSurface::new(construction.clone(), definition, None),
        )?;
    let stations = node
        .pointer("spine")
        .and_then(|spine| emitted.curve(ir, &curve_id(stream, spine)))
        .and_then(spine_stations)
        .unwrap_or([0.0, 0.0]);
    let canal = node.kind() == kind::BLEND_SURF
        && node
            .real_array::<2>("range")
            .is_some_and(|radii| radii.iter().all(|radius| *radius == 0.0));
    let mut evaluated = canal && admitted.is_ok();
    if admitted.is_ok() && !canal {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        for station in stations {
            evaluated =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::model_surface_point_by_id(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
                    &index,
                    &owner,
                    station,
                    0.5,
                ))?
                .is_some();
            if evaluated {
                break;
            }
        }
    }
    if !evaluated {
        ir.geometry.surfaces.pop();
        ir.geometry
            .procedural_surfaces
            .retain(|p| p.id != construction);
    }
    Ok(evaluated)
}

/// Whether `surface` is a spun surface or a chain of offsets over one. Its
/// model parameters transpose the serialized parameters, which reverses the
/// model normal.
pub(super) fn spun_lineage(nodes: &Nodes<'_>, surface: Node<'_>) -> bool {
    offset_terminal(nodes, surface).is_some_and(|terminal| terminal.kind() == kind::SPUN_SURF)
}

/// The first surface along the `OFFSET_SURF` support chain from `surface`
/// that is not an `OFFSET_SURF`.
fn offset_terminal<'a>(nodes: &Nodes<'a>, surface: Node<'a>) -> Option<Node<'a>> {
    let mut node = surface;
    for _ in 0..=MAX_OFFSET_LINKS {
        if node.kind() != kind::OFFSET_SURF {
            return Some(node);
        }
        node = *node
            .pointer("surface")
            .and_then(|index| nodes.get(&index))?;
    }
    None
}

pub(super) fn spun_surface(
    source: CarrierSource<'_, '_>,
    ir: &mut CadIr,
    emitted: &mut Emitted,
    index: u32,
    node: Node<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let CarrierSource { nodes, stream } = source;
    let read = || {
        let profile = ptr(node, "profile")?;
        let base = node.vector("base")?;
        let axis = node.vector("axis")?;
        let origin = FinitePoint3::new(Point3::new(
            base[0] * MM_PER_METRE,
            base[1] * MM_PER_METRE,
            base[2] * MM_PER_METRE,
        ))?;
        let axis = cadmpeg_ir::units::SumSquaresUnitVector3::new(cadmpeg_ir::math::Vector3::new(
            axis[0], axis[1], axis[2],
        ))?;
        let direction = cadmpeg_ir::units::UnitVector3::new(*axis.as_raw())?;
        let id = curve_id(stream, profile);
        let pending = if let Some(curve) = emitted.curve(ir, &id) {
            if matches!(
                curve.geometry.solved(),
                Some(SolvedCurveGeometry::Unknown { .. })
            ) {
                return None;
            }
            None
        } else {
            Some(Curve {
                id: id.clone(),
                geometry: geometry::curve(nodes, *nodes.get(&profile)?)?,
                parameter_range: None,
                source_object: None,
            })
        };
        Some((id, pending, origin, direction))
    };
    let owner = surface_id(stream, index);
    let Some((profile, pending, origin, direction)) = read() else {
        losses.push(
            SolidEdgeLossCode::SurfaceSpunUnsupported
                .note("SPUN_SURF profile or axis does not read; its carrier is unknown"),
        );
        ir.geometry.surfaces.push(Surface {
            id: owner,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: None,
        });
        return Ok(());
    };
    let pushed = pending.is_some();
    if let Some(curve) = pending {
        emitted.push_curve(ir, curve);
    }
    let construction = cadmpeg_ir::ids::ProceduralSurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "brep", "surface-construction"),
        (u64::from(stream) << 32) | u64::from(index),
    );
    ir.geometry.surfaces.push(Surface {
        id: owner.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
        source_object: None,
    });
    let definition =
        cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction::from_parts(
            profile.clone(),
            origin,
            direction,
        );
    let admitted = cadmpeg_ir::document::procedural::ProceduralAdmission::new(&ir.geometry)
        .add_surface(
            &mut ir.geometry,
            &owner,
            cadmpeg_ir::geometry::ProceduralSurface::new(
                construction,
                ProceduralSurfaceDefinition::AxisRevolution(definition),
                None,
            ),
        )?;
    if let Err(error) = admitted {
        ir.geometry.surfaces.pop();
        if pushed {
            ir.geometry.curves.pop();
            emitted.curves.remove(&profile);
        }
        losses.push(
            SolidEdgeLossCode::SurfaceSpunUnsupported
                .note(format!("SPUN_SURF construction is not admitted: {error}")),
        );
        ir.geometry.surfaces.push(Surface {
            id: owner,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: None,
        });
    } else {
        losses.push(SolidEdgeLossCode::SurfaceSpunDirectionAssumed.note(
            "SPUN_SURF uses the profile curve parameter direction and positive right-hand rotation about the stated axis; the bytes do not settle these parameter directions",
        ));
        if !spun_full_revolution(node) {
            losses.push(SolidEdgeLossCode::SurfaceSpunLimitsAssumed.note(
                "SPUN_SURF states revolution limits; the partial revolution transfers as the full revolution about its profile",
            ));
        }
    }
    Ok(())
}

/// Whether the `start`, `end`, `start_param` and `end_param` limits of a
/// `SPUN_SURF` are null, which selects a full revolution. A vector limit is
/// null when its first component holds the null real.
fn spun_full_revolution(node: Node<'_>) -> bool {
    let null = cadmpeg_parasolid::xt::driver::MISSING_TOLERANCE.to_bits();
    ["start", "end"].iter().all(|name| {
        node.vector(name)
            .is_some_and(|limit| limit[0].to_bits() == null)
    }) && ["start_param", "end_param"]
        .iter()
        .all(|name| node.is_null(name) == Some(true))
}

#[cfg(test)]
mod tests;
