// SPDX-License-Identifier: Apache-2.0
//! Construction surface carriers and their dependency boundary.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{curve_id, ptr, resolved_surface, surface_id, Emitted};
use crate::carrier;
use crate::carrier::Nodes;
use crate::loss::SolidEdgeLossCode;
use crate::units::MM_PER_M;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::swept::{walk_offset_lineage, OffsetStep, MAX_OFFSET_DEPTH};
use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{BlendSurfacePayload, OffsetSurfaceConstruction};
use cadmpeg_ir::geometry::ProceduralSurface;
use cadmpeg_ir::geometry::{
    Curve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{FaceId, Identity, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::queries::carrier_use::{drop_unused_carriers, Carrier};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::dropped_with;
use cadmpeg_ir::CadIr;
use cadmpeg_parasolid::records::node_type as kind;
use cadmpeg_parasolid::records::primary::Node;
use cadmpeg_parasolid::xt::topology;
use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;

// resource-cap: MAX_OFFSET_LINEAGE_STEPS = 2
const MAX_OFFSET_LINEAGE_STEPS: usize = MAX_OFFSET_DEPTH + 1;
const EPS_EQUAL_RADII: f64 = 1.0e-9;

pub(super) fn admit_procedural_surface(
    ir: &mut CadIr,
    stream: u32,
    index: u32,
    owner: &SurfaceId,
    definition: ProceduralSurfaceDefinition,
) -> Result<
    (
        ProceduralSurfaceId,
        Result<(), cadmpeg_ir::brep::ProceduralCarrierError>,
    ),
    CodecError,
> {
    let construction = ProceduralSurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "brep", "surface-construction"),
        (u64::from(stream) << 32) | u64::from(index),
    );
    ir.geometry.surfaces.push(Surface::new(
        owner.clone(),
        SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
    ));
    let admitted = cadmpeg_ir::brep::procedural::ProceduralIndex::new(&ir.geometry).add(
        &mut ir.geometry,
        owner,
        ProceduralSurface::new(construction.clone(), definition, None),
    )?;
    Ok((construction, admitted))
}

/// The lengths of the arenas and of the losses before a carrier is stated.
pub(super) struct Checkpoint {
    surfaces: usize,
    curves: usize,
    procedural_surfaces: usize,
    constructions: usize,
    losses: usize,
}

impl Checkpoint {
    pub(super) fn of(ir: &CadIr, emitted: &Emitted, losses: &[LossNote]) -> Self {
        Self {
            surfaces: ir.geometry.surfaces.len(),
            curves: ir.geometry.curves.len(),
            procedural_surfaces: ir.geometry.procedural_surfaces.len(),
            constructions: emitted.constructions.len(),
            losses: losses.len(),
        }
    }

    /// Removes each carrier and loss that was stated after the checkpoint.
    pub(super) fn restore(
        &self,
        ir: &mut CadIr,
        emitted: &mut Emitted,
        losses: &mut Vec<LossNote>,
    ) {
        for curve in ir.geometry.curves.drain(self.curves..) {
            emitted.curves.remove(&curve.id);
            emitted.fit_tolerances.remove(&curve.id);
            emitted.departures.remove(&curve.id);
        }
        for surface in ir.geometry.surfaces.drain(self.surfaces..) {
            emitted.surfaces.remove(&surface.id);
        }
        emitted.surface_count = emitted.surface_count.min(self.surfaces);
        ir.geometry
            .procedural_surfaces
            .truncate(self.procedural_surfaces);
        emitted.constructions.truncate(self.constructions);
        losses.truncate(self.losses);
    }
}

#[derive(Clone, Copy)]
pub(super) struct CarrierSource<'a, 'b> {
    pub nodes: &'a Nodes<'b>,
    pub stream: u32,
}

pub(super) fn drop_unused_surfaces(
    ctx: &DecodeContext<'_>,
    nodes: &Nodes<'_>,
    ir: &mut CadIr,
    stream: u32,
    supports: &BTreeSet<u32>,
    dropped: Vec<(FaceId, u32)>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if supports.is_empty() && dropped.is_empty() {
        return Ok(());
    }
    let supports: BTreeSet<SurfaceId> = supports
        .iter()
        .map(|index| resolved_surface(nodes, stream, *index))
        .collect();
    let faces: BTreeMap<Identity, FaceId> = dropped
        .into_iter()
        .map(|(face, index)| (resolved_surface(nodes, stream, index).into(), face))
        .collect();
    let removed = drop_unused_carriers(ctx, ir, &[], |carrier| match carrier {
        Carrier::Surface(surface) => {
            faces.contains_key(surface.id.as_ref())
                || (supports.contains(&surface.id)
                    && surface.geometry.procedural_construction().is_none())
        }
        Carrier::Curve(_) | Carrier::ProceduralSurface(_) | Carrier::ProceduralCurve(_) => false,
    })?;
    losses.extend(removed.into_iter().map(|carrier| {
        if let Some(freed_by) = carrier.freed_by {
            dropped_with(carrier.id, freed_by)
        } else if let Some(face) = faces.get(&carrier.id) {
            dropped_with(carrier.id, face)
        } else {
            SolidEdgeLossCode::IntersectionSupportDropped.note(format!(
                "surface {} supports only intersection curves that are stated without their construction",
                carrier.id
            ))
        }
    }));
    Ok(())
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
    let before = Checkpoint::of(ir, emitted, losses);
    let result = construction_surface_inner(ctx, source, ir, emitted, index, depth, losses);
    if !matches!(result, Ok(true)) {
        before.restore(ir, emitted, losses);
    }
    result
}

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
    let mid_offset = last.checked_sub(degree)?.checked_div(2)?;
    let mid_index = degree.checked_add(mid_offset)?;
    let start = *knots.get(degree)?;
    let end = *knots.get(last)?;
    Some([*knots.get(mid_index)?, 0.5 * start + 0.5 * end])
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
    if depth >= MAX_OFFSET_DEPTH {
        return Ok(false);
    }
    let next_depth = depth
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("surface carrier depth overflow"))?;
    let Some(node) = nodes.get(&index).copied() else {
        return Ok(false);
    };
    let dependency = |index, ir: &mut CadIr, emitted: &mut Emitted, losses: &mut Vec<LossNote>| {
        construction_surface(ctx, source, ir, emitted, index, next_depth, losses)
    };
    if matches!(node.kind(), kind::SPUN_SURF | kind::SWEPT_SURF) {
        if node.kind() == kind::SPUN_SURF {
            spun_surface(ctx, source, ir, emitted, index, node, losses)?;
        } else {
            super::swept_surface(ctx, source, ir, emitted, index, node, losses)?;
        }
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
            if super::emit_curve(ctx, source, ir, emitted, spine, losses)?.is_err() {
                return Ok(false);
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
            let Some(radius) = cadmpeg_ir::scalar::Length::new(offsets[0] * MM_PER_M) else {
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
            let rolls_on_edge = supports.iter().any(|support| {
                nodes.get(support).is_some_and(|node| {
                    node.kind() == kind::BLEND_SURF
                        && node.real_array::<2>("range") == Some([0.0; 2])
                })
            });
            if subtype != Some(b'R') && !rolls_on_edge {
                losses.push(SolidEdgeLossCode::SurfaceBlendSubtypeAssumed.note(
                    "no support of a BLEND_SURF of subtype E is the zero-radius canal of an edge; the surface uses the shared constant circular canal reading",
                ));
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
                None => {
                    emitted.place_surfaces(ir);
                    cadmpeg_parasolid::xt::carrier::offset::offset_distance_factor(
                        &support,
                        node.char("sense") == Some(b'-'),
                        &|id| {
                            emitted
                                .surface_construction(ir, id)
                                .map(ProceduralSurface::definition)
                        },
                        &|id| {
                            emitted
                                .stated_surface(ir, id)
                                .map(|surface| &surface.geometry)
                        },
                    )
                }
            };
            let Some(distance) = cadmpeg_ir::scalar::FiniteReal::new(distance * MM_PER_M * factor)
            else {
                return Ok(false);
            };
            ProceduralSurfaceDefinition::Offset(
                OffsetSurfaceConstruction::neutral(support, distance)
                    .with_linear_support_extension(true),
            )
        }
        _ => {
            let Some(geometry) = carrier::surface(nodes, node) else {
                return Ok(false);
            };
            ir.geometry.surfaces.push(Surface::new(owner, geometry));
            return Ok(true);
        }
    };
    let (construction, admitted) = admit_procedural_surface(ir, stream, index, &owner, definition)?;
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

pub(super) fn spun_lineage(nodes: &Nodes<'_>, surface: Node<'_>) -> bool {
    offset_terminal(nodes, surface).is_some_and(|terminal| terminal.kind() == kind::SPUN_SURF)
}

fn offset_terminal<'a>(nodes: &Nodes<'a>, surface: Node<'a>) -> Option<Node<'a>> {
    let Ok(base) = walk_offset_lineage(&surface, MAX_OFFSET_LINEAGE_STEPS, |node| {
        if node.kind() != kind::OFFSET_SURF {
            return Ok::<_, Infallible>(OffsetStep::Base(*node));
        }
        let support = node.pointer("surface").and_then(|index| nodes.get(&index));
        Ok(
            support.map_or(OffsetStep::Stop, |support| OffsetStep::Offset {
                support,
                distance: 0.0,
            }),
        )
    });
    base.map(|(terminal, _)| terminal)
}

pub(super) fn spun_surface(
    ctx: &DecodeContext<'_>,
    source: CarrierSource<'_, '_>,
    ir: &mut CadIr,
    emitted: &mut Emitted,
    index: u32,
    node: Node<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let owner = surface_id(source.stream, index);
    let before = Checkpoint::of(ir, emitted, losses);
    let construction = (|| {
        let profile = ptr(node, "profile")?;
        let definition = topology::spun_construction(
            curve_id(source.stream, profile),
            node.vector("base")?,
            node.vector("axis")?,
        )?;
        Some((profile, definition))
    })();
    let stated = match construction {
        Some((profile, definition))
            if super::emit_curve(ctx, source, ir, emitted, profile, losses)?.is_ok() =>
        {
            admit_procedural_surface(
                ir,
                source.stream,
                index,
                &owner,
                ProceduralSurfaceDefinition::AxisRevolution(definition),
            )?
            .1
            .map_err(|error| format!("SPUN_SURF construction is not admitted: {error}"))
        }
        _ => Err("SPUN_SURF profile or axis does not read; its carrier is unknown".to_owned()),
    };
    if let Err(reason) = stated {
        before.restore(ir, emitted, losses);
        losses.push(SolidEdgeLossCode::SurfaceSpunUnsupported.note(reason));
        ir.geometry.surfaces.push(Surface::new(
            owner,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        ));
    } else if !states_full_revolution(node) {
        losses.push(SolidEdgeLossCode::SurfaceSpunLimitsAssumed.note(
            "SPUN_SURF states revolution limits; the partial revolution transfers as the full revolution about its profile",
        ));
    }
    Ok(())
}

/// Whether the limits of a `SPUN_SURF` node select a full revolution.
fn states_full_revolution(node: Node<'_>) -> bool {
    let limits = || {
        Some([
            node.vector("start")?[0],
            node.vector("end")?[0],
            node.real("start_param")?,
            node.real("end_param")?,
        ])
    };
    limits().is_some_and(topology::is_full_revolution)
}

#[cfg(test)]
mod tests;
