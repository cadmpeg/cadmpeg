// SPDX-License-Identifier: Apache-2.0
//! Emit decoded carriers, pcurves, and topology entities into the [`AsmBrep`]
//! graph, one pass per entity kind.

use super::count_kind;
use super::records::{
    BodyNativeKey, EdgeContinuity, EdgeOwnership, EndpointSlot, EvaluatedToleranceSlot,
    FaceContainment, FaceNativeKey, FaceSidedness, TolerantCoedgeExtension,
    TolerantCoedgeParameters, TolerantEdgeTail, TolerantVertexTail, TransformHints,
    VertexOwnership,
};
use crate::ids::{brep_id, brep_key, IdFormat};
use crate::nurbs;
use crate::nurbs::proc_curve::{
    EmbeddedDeformableData, EmbeddedLawCurve, EmbeddedLawCurveLayout, EmbeddedProjection,
    EmbeddedSilhouette, EmbeddedSpring, EmbeddedSpringLayout, EmbeddedSpringPcurve,
    EmbeddedSpringSupport, EmbeddedSurfaceOffset, EmbeddedSurfaceOffsetLayout,
    ProceduralCurveConstruction,
};
use crate::nurbs::proc_surface::{
    ClassicLoftProfileData, DecodedProceduralSurfaceDefinition, EmbeddedCompoundLoft,
    EmbeddedCompoundLoftDirection, EmbeddedCompoundLoftScale, EmbeddedCompoundLoftTail,
    EmbeddedDeformableSurface, EmbeddedDeformableSurfaceData, EmbeddedDeformableSurfaceLayout,
    EmbeddedG2Blend, EmbeddedG2FirstShape, EmbeddedG2Side, EmbeddedLawExpression,
    EmbeddedLawFormula, EmbeddedLawSurface, EmbeddedLoft, EmbeddedLoftLayout, EmbeddedLoftPath,
    EmbeddedLoftPathLayout, EmbeddedLoftProfileMember, EmbeddedLoftSectionEntry,
    EmbeddedNetSurface, EmbeddedOffsetLayout, EmbeddedRevisionCompoundLoft,
    EmbeddedRevisionG2Blend, EmbeddedRevisionSkin, EmbeddedRevisionSkinEntry, EmbeddedRollingBall,
    EmbeddedScaledCompoundLoft, EmbeddedScaledCompoundLoftBranch, EmbeddedScaledCompoundLoftShape,
    EmbeddedSkinSurface, EmbeddedSkinSurfaceLayout, EmbeddedSweepSurface,
    EmbeddedSweepSurfaceLayout, EmbeddedVariableBlend, EmbeddedVertexBlend,
    EmbeddedVertexBlendBoundaryGeometry, LegacySweepLayout, LoftProfileData,
    ProceduralSurfaceCache, SweepLawOrFormula,
};
use crate::nurbs::reader::LEN_TO_MM;
use crate::sab::{Record, Token};
use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::geometry::blends::{
    BlendCrossSection, BlendRadiusLaw, BlendSupport, RollingBallConstruction,
    RollingBallRadiusSelector, RollingBallSide, RollingBallSideExtension, RollingBallSupportCurve,
    RollingBallSupportSurface, RollingBallThirdSide, VertexBlendBoundary,
    VertexBlendBoundaryGeometry, VertexBlendConstruction,
};
use cadmpeg_ir::geometry::lofts::LoftPathCurve;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{
    Pcurve, PcurveGeometry, PcurveInlineForm, PcurveMetadata, PcurveNurbs,
};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::variable_blends::VariableBlendConstruction;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralCurveId,
    ProceduralSurfaceId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::topology::{Body, Coedge, Edge, Face, Loop, Point, Region, Sense, Shell, Vertex};
use cadmpeg_ir::unknown::UnknownRecord;

const SAVED_EDGE_BODY_ORIGIN: cadmpeg_ir::ids::IdentityComponent =
    cadmpeg_ir::identity_component!("saved-edge-body");

/// Return whether a body ID has the saved free-edge emitter origin.
#[must_use]
pub fn is_saved_free_edge_body(id: &BodyId) -> bool {
    id.as_str()
        .rsplit_once(':')
        .and_then(|(_, tail)| tail.split_once('#'))
        .is_some_and(|(origin, _)| origin == SAVED_EDGE_BODY_ORIGIN.as_str())
}

#[cfg(test)]
#[derive(Clone, Copy)]
pub(super) struct CurveSenseRefs<'a> {
    pub(super) reversed_curve_refs: &'a FastSet<i64>,
    pub(super) forward_curve_refs: &'a FastSet<i64>,
}

#[derive(Clone, Copy)]
pub(super) struct CoedgeDecodeInputs<'a> {
    pub(super) token_table: &'a nurbs::toks::SubtypeTable,
    pub(super) save_format_major: Option<u32>,
}

fn into_support_sides<S, P>(
    surfaces: [S; 2],
    pcurves: [P; 2],
) -> [cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide; 2]
where
    Option<SurfaceId>: From<S>,
    Option<cadmpeg_ir::geometry::procedural_curves::SupportPcurve>: From<P>,
{
    let [first_surface, second_surface] = surfaces;
    let [first_pcurve, second_pcurve] = pcurves;
    [
        cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide {
            surface: first_surface.into(),
            pcurve: first_pcurve.into(),
        },
        cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide {
            surface: second_surface.into(),
            pcurve: second_pcurve.into(),
        },
    ]
}

fn append_source_id<T>(
    sources: &mut Vec<(i64, T)>,
    record_index: i64,
    id: &str,
) -> Result<(), cadmpeg_core::CodecError>
where
    T: TryFrom<String, Error = cadmpeg_ir::ids::IdentityError>,
{
    sources.push((
        record_index,
        T::try_from(id.to_owned()).map_err(cadmpeg_core::CodecError::malformed)?,
    ));
    Ok(())
}

fn map_law_formula(
    formula: EmbeddedLawFormula,
    mut map: impl FnMut(
        usize,
        EmbeddedLawExpression,
    )
        -> Result<cadmpeg_ir::geometry::laws::LawExpression, cadmpeg_core::CodecError>,
) -> Result<cadmpeg_ir::geometry::laws::LawFormula, cadmpeg_core::CodecError> {
    match formula {
        EmbeddedLawFormula::Null => Ok(cadmpeg_ir::geometry::laws::LawFormula::Null {}),
        EmbeddedLawFormula::Named { name, variables } => {
            let mut mapped = Vec::new();
            for (index, expression) in variables.into_iter().enumerate() {
                mapped.push(map(index, expression)?);
            }
            Ok(cadmpeg_ir::geometry::laws::LawFormula::Named {
                name,
                variables: mapped,
            })
        }
    }
}

use super::attributes::{
    attribute_chain_color_carrier, attribute_chain_name_with, attribute_owner, collect_attributes,
    collect_attributes_with, decode_transform, source_attribute_inner, unknown_record_id,
};
use super::dense::{
    IdCache, ReachableBits, RecordKind, RecordTableView, VisitedMarks, FLAG_EMPTY_HEAD,
    FLAG_ENDS_WITH_ATTRIB, FLAG_IS_DELIMITER, NONE_POS, R_COEDGE, R_CURVE, R_CURVE_FORWARD_USE,
    R_CURVE_REVERSED_USE, R_EDGE, R_EMITTED_ATTR, R_EMITTED_BODY, R_EMITTED_ENTITY,
    R_EMITTED_PROC_CURVE, R_EMITTED_PROC_SURF, R_EMITTED_SHELL, R_EMITTED_UNKNOWN, R_FACE,
    R_INWARD_NORMAL, R_KEPT_TRANSFORM, R_LOOP, R_PCURVE, R_PCURVE_INTCURVE, R_POINT, R_RANGED_EDGE,
    R_SURFACE, R_UNDECODED_CARRIER, R_UNKNOWN_SURFACE, R_VERTEX,
};
use super::geometry::{
    coedge_pcurve_ref, collect_carrier, double_at, pcurve_inline_tail_flags, pcurve_uv_offset,
    record_reversed, reverse_curve_geometry, scale_point, straight_parameter_scale,
    tolerant_coedge_extension, vertex_point_ref, ExtensionTail,
};
use super::topology::{
    loop_chain_dense_ro, region_chain_dense, ring_coedges_dense, ring_coedges_dense_ro,
    shell_chain_dense, shell_faces_dense, subshell_ancestor_shells_dense,
};
use super::{id, inherited_attribute_target, AsmBrep, Carriers, Reachable, WireShellTopology};
use super::{FastMap, FastSet};
const EPS_EMIT_EMIT_EDGES_E9: f64 = 1.0e-9;
/// Largest distance, relative to the knot magnitude and at least absolute,
/// by which a tolerant-coedge interval end may fall outside the knot domain
/// of its embedded curve and still name that domain end.
const EPS_TOLERANT_COEDGE_KNOT_END: f64 = 1.0e-12;

/// A copy of `entity`'s attribute-chain name, retained against the session.
/// Many entities may share one name record, so each copy is charged.
fn retained_attribute_name_dense(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    entity: &Record,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
) -> Result<Option<String>, cadmpeg_core::CodecError> {
    attribute_chain_name_with(entity, records.len(), |index| {
        view.pos_of(index).map(|p| records[p].as_ref())
    })
    .map(|name| {
        ctx.retain_bytes(
            cadmpeg_core::decode::u64_from_index(name.len()),
            "ASM attribute name",
        )?;
        Ok(name.to_owned())
    })
    .transpose()
}

#[cfg(test)]
fn emit_carrier_surface(
    out: &mut AsmBrep,
    r: &Record,
    i: i64,
    carriers: &mut Carriers,
    reach: &Reachable,
    format: IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    let _ = emit_carrier_surface_dense(
        out,
        r,
        i,
        <SurfaceId>::from(id(format, i)),
        carriers,
        &reach.cached_unknown_procedural_surfaces,
        format,
    )?;
    Ok(())
}

/// Emit a kept surface carrier and, when present, its procedural-surface
/// construction and nested support carriers. Returns `(out_surface_idx, emitted_proc_surf)`.
fn emit_carrier_surface_dense(
    out: &mut AsmBrep,
    r: &Record,
    i: i64,
    surface_id: SurfaceId,
    carriers: &mut Carriers,
    cached_unknown_procedural_surfaces: &FastMap<i64, Option<f64>>,
    format: IdFormat,
) -> Result<(Option<u32>, bool), cadmpeg_core::CodecError> {
    let Carriers {
        surface_geo,
        procedural_surface_defs,
        procedural_support_sources,
        procedural_curve_child_sources,
        ..
    } = &mut *carriers;
    // A record index appears at most once in `records`; a duplicate
    // would have consumed the entry already, so skip rather than panic.
    let Some(geometry) = surface_geo.remove(&i) else {
        return Ok((None, false));
    };
    let out_idx = u32::try_from(out.surfaces.len()).ok();
    out.surfaces.push(Surface {
        id: surface_id.clone(),
        geometry,
        source_object: None,
    });
    let mut emitted_proc = false;
    if let Some(procedural) = procedural_surface_defs.remove(&i) {
        let support_start = out.surfaces.len();
        let curve_start = out.curves.len();
        let (definition, cache) = procedural.into_parts();
        let definition = match definition {
            DecodedProceduralSurfaceDefinition::Deformable(embedded) => {
                emit_deformable_surface(out, i, embedded, format)?
            }
            DecodedProceduralSurfaceDefinition::Helix(construction) => {
                ProceduralSurfaceDefinition::Helix { construction }
            }
            DecodedProceduralSurfaceDefinition::TSpline(construction) => {
                use crate::nurbs::proc_surface::EmbeddedTSplineSubtransform;
                use cadmpeg_core::CodecError;
                use cadmpeg_ir::geometry::tsplines::{
                    InlineTSplineSubtransform, SubtypeTableIndex, TSplineSubtransform,
                    TSplineSurfaceConstruction,
                };

                let subtransform = match construction.subtransform {
                    EmbeddedTSplineSubtransform::Inline {
                        program,
                        separator,
                        values,
                    } => TSplineSubtransform::Inline(
                        InlineTSplineSubtransform::try_new(program, separator, values)
                            .map_err(CodecError::malformed)?,
                    ),
                    EmbeddedTSplineSubtransform::Reference { index, resolved } => {
                        TSplineSubtransform::Resolved {
                            index: SubtypeTableIndex::try_new(index)
                                .map_err(CodecError::malformed)?,
                            transform: Box::new(resolved.ok_or_else(|| {
                                CodecError::malformed("T-spline subtransform is unresolved")
                            })?),
                        }
                    }
                };
                ProceduralSurfaceDefinition::TSpline {
                    construction: Box::new(
                        TSplineSurfaceConstruction::try_new(
                            construction.parameter_ranges,
                            construction.type_code,
                            subtransform,
                            construction.trailing_value,
                            construction.discontinuities,
                            construction.discontinuity_flag,
                            cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(
                                construction.revision_form,
                            ),
                        )
                        .map_err(CodecError::malformed)?,
                    ),
                }
            }
            DecodedProceduralSurfaceDefinition::Exact {
                parameter_ranges,
                asm,
            } => ProceduralSurfaceDefinition::Exact(
                cadmpeg_ir::geometry::surface_payloads::ExactSurfacePayload::try_new(
                    parameter_ranges,
                    Some(asm),
                )
                .map_err(cadmpeg_core::CodecError::malformed)?,
            ),
            DecodedProceduralSurfaceDefinition::Compound { components } => {
                let component_ids = components
                    .into_iter()
                    .enumerate()
                    .map(|(component, item)| -> Result<_, cadmpeg_core::CodecError> {
                        Ok({
                            let id = brep_id!(
                                format,
                                SurfaceId,
                                "procedural_surface",
                                brep_key!(i, ":component", component)
                            );
                            out.surfaces.push(Surface {
                                id: id.clone(),
                                geometry: item.component,
                                source_object: None,
                            });
                            cadmpeg_ir::geometry::procedural_curves::CompoundComponent {
                                parameter: item.parameter,
                                component: id,
                            }
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                ProceduralSurfaceDefinition::Compound(
                    cadmpeg_ir::geometry::surface_payloads::CompoundSurfacePayload::try_new(
                        component_ids,
                        None,
                    )
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                )
            }
            DecodedProceduralSurfaceDefinition::SubSurface {
                support,
                parameter_ranges,
            } => {
                let support_id = brep_id!(
                    format,
                    SurfaceId,
                    "procedural_surface",
                    brep_key!(i, ":sub_surface:support")
                );
                out.surfaces.push(Surface {
                    id: support_id.clone(),
                    geometry: support,
                    source_object: None,
                });
                ProceduralSurfaceDefinition::SubSurface(
                    cadmpeg_ir::geometry::surface_payloads::SubSurfaceConstruction::try_new(
                        support_id,
                        parameter_ranges,
                    )
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                )
            }
            DecodedProceduralSurfaceDefinition::Taper {
                support,
                reference,
                pcurve,
                parameter,
                taper,
                revision_form,
            } => {
                let support_id = brep_id!(
                    format,
                    SurfaceId,
                    "procedural_surface",
                    brep_key!(i, ":support")
                );
                out.surfaces.push(Surface {
                    id: support_id.clone(),
                    geometry: support,
                    source_object: None,
                });
                let reference_id = brep_id!(
                    format,
                    CurveId,
                    "procedural_surface",
                    brep_key!(i, ":reference")
                );
                out.curves.push(Curve {
                    parameter_range: None,
                    id: reference_id.clone(),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(reference)),
                    source_object: None,
                });
                let pcurve = pcurve.map(|nurbs| PcurveGeometry::Nurbs { nurbs });
                ProceduralSurfaceDefinition::Taper(
                    cadmpeg_ir::geometry::surface_payloads::TaperSurfaceConstruction::try_new(
                        support_id,
                        reference_id,
                        pcurve,
                        parameter,
                        taper,
                        cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(revision_form),
                    )
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                )
            }
            DecodedProceduralSurfaceDefinition::Loft(embedded) => {
                emit_loft_surface(out, i, embedded, format)?
            }
            DecodedProceduralSurfaceDefinition::CompoundLoft(embedded) => {
                emit_compound_loft_surface(out, i, *embedded, format)?
            }
            DecodedProceduralSurfaceDefinition::ScaledCompoundLoft(embedded) => {
                emit_scaled_compound_loft_surface(out, i, embedded, format)?
            }
            DecodedProceduralSurfaceDefinition::Law(embedded) => {
                emit_law_surface(out, i, embedded, format)?
            }
            DecodedProceduralSurfaceDefinition::Skin(embedded) => {
                emit_skin_surface(out, i, embedded, format)?
            }
            DecodedProceduralSurfaceDefinition::RevisionSkin(embedded) => {
                emit_revision_skin(out, i, embedded, format)
            }
            DecodedProceduralSurfaceDefinition::Net(embedded) => {
                emit_net_surface(out, i, embedded, format)?
            }
            DecodedProceduralSurfaceDefinition::Sweep(embedded) => {
                emit_sweep_surface(out, i, embedded, format)?
            }
            DecodedProceduralSurfaceDefinition::G2Blend(embedded) => {
                emit_g2_blend_surface(out, i, embedded, format)?
            }
            DecodedProceduralSurfaceDefinition::Ruled { first, second } => {
                let first_id = brep_id!(
                    format,
                    CurveId,
                    "procedural_surface",
                    brep_key!(i, ":profile0")
                );
                let second_id = brep_id!(
                    format,
                    CurveId,
                    "procedural_surface",
                    brep_key!(i, ":profile1")
                );
                out.curves.push(Curve {
                    parameter_range: None,
                    id: first_id.clone(),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(first)),
                    source_object: None,
                });
                out.curves.push(Curve {
                    parameter_range: None,
                    id: second_id.clone(),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(second)),
                    source_object: None,
                });
                ProceduralSurfaceDefinition::Ruled {
                    first: first_id,
                    second: second_id,
                    cache: None,
                }
            }
            DecodedProceduralSurfaceDefinition::Sum {
                first,
                second,
                basepoint,
                revision_form,
            } => {
                let first_id = brep_id!(
                    format,
                    CurveId,
                    "procedural_surface",
                    brep_key!(i, ":curve0")
                );
                let second_id = brep_id!(
                    format,
                    CurveId,
                    "procedural_surface",
                    brep_key!(i, ":curve1")
                );
                out.curves.push(Curve {
                    parameter_range: None,
                    id: first_id.clone(),
                    geometry: first,
                    source_object: None,
                });
                out.curves.push(Curve {
                    parameter_range: None,
                    id: second_id.clone(),
                    geometry: second,
                    source_object: None,
                });
                ProceduralSurfaceDefinition::Sum(
                    cadmpeg_ir::geometry::surface_payloads::SumSurfaceConstruction::try_new(
                        first_id,
                        second_id,
                        basepoint,
                        cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(revision_form),
                    )
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                )
            }
            DecodedProceduralSurfaceDefinition::Revolution {
                directrix,
                axis_origin,
                axis_direction,
                angular_interval,
                parameter_interval,
                revision_form,
            } => {
                let directrix_id = brep_id!(
                    format,
                    CurveId,
                    "procedural_surface",
                    brep_key!(i, ":directrix")
                );
                out.curves.push(Curve {
                    parameter_range: None,
                    id: directrix_id.clone(),
                    geometry: directrix,
                    source_object: None,
                });
                ProceduralSurfaceDefinition::Revolution(
                    cadmpeg_ir::units::FinitePoint3::new(axis_origin)
                    .ok_or(cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
                        "revolution axis_origin and axis_direction must be finite, with unit axis_direction",
                    ))
                    .and_then(|origin| {
                        cadmpeg_ir::geometry::surface_payloads::RevolutionSurfaceConstruction::try_new(
                            directrix_id,
                            (origin, axis_direction),
                            angular_interval,
                            None,
                            Some(parameter_interval),
                            false,
                            cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(revision_form),
                        )
                    })
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                )
            }
            DecodedProceduralSurfaceDefinition::Offset {
                support,
                distance,
                layout,
            } => {
                let support_id = brep_id!(
                    format,
                    SurfaceId,
                    "procedural_surface",
                    brep_key!(i, ":support")
                );
                out.surfaces.push(Surface {
                    id: support_id.clone(),
                    geometry: support,
                    source_object: None,
                });
                let asm = match layout {
                    EmbeddedOffsetLayout::Legacy {
                        u_sense,
                        v_sense,
                        extension,
                    } => cadmpeg_ir::geometry::OffsetAsm::Legacy {
                        u_sense,
                        v_sense,
                        flags: extension,
                        cache: None,
                    },
                    EmbeddedOffsetLayout::Revision(form) => {
                        cadmpeg_ir::geometry::OffsetAsm::Revision { form }
                    }
                };
                ProceduralSurfaceDefinition::Offset(
                    cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::try_new(
                        support_id, distance, asm,
                    )
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                )
            }
            DecodedProceduralSurfaceDefinition::Extrusion {
                directrix,
                parameter_interval,
                direction,
                native_position,
                revision_form,
            } => {
                let directrix_id = brep_id!(
                    format,
                    CurveId,
                    "procedural_surface",
                    brep_key!(i, ":directrix")
                );
                out.curves.push(Curve {
                    parameter_range: None,
                    id: directrix_id.clone(),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(directrix)),
                    source_object: None,
                });
                ProceduralSurfaceDefinition::Extrusion(
                    cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                        directrix_id,
                        Some(parameter_interval),
                        direction,
                        Some(native_position),
                        cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(revision_form),
                    )
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                )
            }
            DecodedProceduralSurfaceDefinition::VariableBlend(construction) => {
                emit_variable_blend_surface(out, i, construction, format)?
            }
            DecodedProceduralSurfaceDefinition::RevisionCompoundLoft(construction) => {
                emit_revision_compound_loft_surface(out, i, construction, format)?
            }
            DecodedProceduralSurfaceDefinition::RevisionG2Blend(construction) => {
                emit_revision_g2_blend_surface(out, i, construction, format)?
            }
            DecodedProceduralSurfaceDefinition::VertexBlend(construction) => {
                emit_vertex_blend_surface(out, i, *construction, format)?
            }
            DecodedProceduralSurfaceDefinition::Blend {
                supports,
                spine,
                radius_offsets,
                cross_section,
                native,
            } => emit_blend_surface(
                out,
                i,
                BlendSurfaceParts {
                    supports,
                    spine,
                    radius_offsets,
                    cross_section,
                    native,
                },
                format,
            )?,
        };
        for surface in &out.surfaces[support_start..] {
            append_source_id(procedural_support_sources, i, surface.id.as_str())?;
        }
        for curve in &out.curves[curve_start..] {
            append_source_id(procedural_curve_child_sources, i, curve.id.as_str())?;
        }
        let cache_fit_tolerance = match cache {
            ProceduralSurfaceCache::Legacy(tolerance) => tolerance,
            ProceduralSurfaceCache::Revision => None,
        };
        let mut definition = definition;
        if let Some(tolerance) = cache_fit_tolerance {
            definition
                .set_legacy_cache(Some(
                    cadmpeg_ir::geometry::legacy_cache::LegacyCache::try_new(tolerance)
                        .map_err(cadmpeg_core::CodecError::malformed)?,
                ))
                .map_err(cadmpeg_core::CodecError::malformed)?;
        }
        let surface = ProceduralSurface::new(
            brep_id!(format, ProceduralSurfaceId, "procedural_surface", i),
            definition,
            nurbs::proc_curve::record_trailing_surface_bounds(&r.tokens)
                .map(cadmpeg_ir::geometry::RecordBounds::try_from)
                .transpose()
                .map_err(cadmpeg_core::CodecError::malformed)?,
        );
        out.procedural_surfaces.push((surface_id, surface));
        emitted_proc = true;
    } else if let Some(fit) = cached_unknown_procedural_surfaces.get(&i) {
        let cache = fit.and_then(|tolerance| {
            cadmpeg_ir::geometry::legacy_cache::LegacyCache::try_new(tolerance).ok()
        });
        out.procedural_surfaces.push((
            surface_id,
            ProceduralSurface::new(
                brep_id!(format, ProceduralSurfaceId, "procedural_surface", i),
                ProceduralSurfaceDefinition::Unknown {
                    record: Some(unknown_record_id(r, format)?),
                    cache,
                },
                None,
            ),
        ));
        emitted_proc = true;
    }

    Ok((out_idx, emitted_proc))
}

/// Emit a kept 3D curve carrier (with its `:reversed` clone when shared) and
/// any procedural-curve construction and nested support carriers.
fn emit_deformable_surface(
    out: &mut AsmBrep,
    i: i64,
    embedded: Box<EmbeddedDeformableSurface>,
    format: IdFormat,
) -> Result<ProceduralSurfaceDefinition, cadmpeg_core::CodecError> {
    let embedded = *embedded;
    let support = brep_id!(
        format,
        SurfaceId,
        "procedural_surface",
        brep_key!(i, ":deformable:support")
    );
    let (revision_form, discontinuities, discontinuity_flag) = match embedded.layout {
        EmbeddedDeformableSurfaceLayout::Legacy {
            discontinuities,
            discontinuity_flag,
        } => (None, discontinuities, discontinuity_flag),
        EmbeddedDeformableSurfaceLayout::Revision(form) => {
            let discontinuities =
                crate::nurbs::proc_surface::copy_revision_discontinuities(&form.discontinuities);
            let flag = form.tail_flag;
            (Some(*form), discontinuities, flag)
        }
    };
    out.surfaces.push(Surface {
        id: support.clone(),
        geometry: embedded.support,
        source_object: None,
    });
    let data = match embedded.data {
        EmbeddedDeformableSurfaceData::Resolved(data) => data,
        EmbeddedDeformableSurfaceData::SurfaceCurve {
            surface,
            native_id,
            flag,
            first_parameter,
            selector,
            second_parameter,
            curve,
            vectors,
            frame_parameter,
            flags,
            parameter_triples,
        } => {
            let secondary_surface = brep_id!(
                format,
                SurfaceId,
                "procedural_surface",
                brep_key!(i, ":deformable:secondary")
            );
            out.surfaces.push(Surface {
                id: secondary_surface.clone(),
                geometry: surface,
                source_object: None,
            });
            let curve_id = brep_id!(
                format,
                CurveId,
                "procedural_surface",
                brep_key!(i, ":deformable:curve")
            );
            out.curves.push(Curve {
                parameter_range: None,
                id: curve_id.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                source_object: None,
            });
            cadmpeg_ir::geometry::deformable_surfaces::DeformableSurfaceData::SurfaceCurve {
                surface: secondary_surface,
                native_id,
                flag,
                first_parameter,
                selector,
                second_parameter,
                curve: curve_id,
                vectors,
                frame_parameter,
                flags,
                parameter_triples,
            }
        }
        EmbeddedDeformableSurfaceData::Full {
            leading_vectors,
            leading_parameter,
            leading_flags,
            selector,
            surface,
            native_id,
            flag,
            first_parameter,
            version_value,
            second_parameter,
            curve,
            frames,
            trailing_value,
        } => {
            let secondary_surface = brep_id!(
                format,
                SurfaceId,
                "procedural_surface",
                brep_key!(i, ":deformable:secondary")
            );
            out.surfaces.push(Surface {
                id: secondary_surface.clone(),
                geometry: surface,
                source_object: None,
            });
            let curve_id = brep_id!(
                format,
                CurveId,
                "procedural_surface",
                brep_key!(i, ":deformable:curve")
            );
            out.curves.push(Curve {
                parameter_range: None,
                id: curve_id.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                source_object: None,
            });
            cadmpeg_ir::geometry::deformable_surfaces::DeformableSurfaceData::Full {
                leading_vectors,
                leading_parameter,
                leading_flags,
                selector,
                surface: secondary_surface,
                native_id,
                flag,
                first_parameter,
                version_value,
                second_parameter,
                curve: curve_id,
                frames,
                trailing_value,
            }
        }
    };
    Ok(ProceduralSurfaceDefinition::Deformable(
        cadmpeg_ir::geometry::surface_payloads::DeformableSurfacePayload::try_new(Box::new(
            cadmpeg_ir::geometry::deformable_surfaces::DeformableSurfaceConstruction {
                support,
                data,
                cache: cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(revision_form),
                discontinuities,
                discontinuity_flag,
            },
        ))
        .map_err(cadmpeg_core::CodecError::malformed)?,
    ))
}

fn emit_classic_loft_data(
    out: &mut AsmBrep,
    data: ClassicLoftProfileData,
    support_id: SurfaceId,
) -> (i64, cadmpeg_ir::geometry::lofts::ClassicLoftProfileData) {
    out.surfaces.push(Surface {
        id: support_id.clone(),
        geometry: data.surface,
        source_object: None,
    });
    (
        data.type_code,
        cadmpeg_ir::geometry::lofts::ClassicLoftProfileData {
            surface: support_id,
            pcurve: data.pcurve.map(|nurbs| PcurveGeometry::Nurbs { nurbs }),
            first_flag: data.first_flag,
            asm_extension: data.asm_extension,
            subdata: data.subdata,
            direction: data.direction,
        },
    )
}

fn emit_loft_member_form(
    out: &mut AsmBrep,
    data: LoftProfileData,
    support_id: SurfaceId,
) -> cadmpeg_ir::geometry::lofts::LoftMemberForm {
    match data {
        LoftProfileData::Classic(data) => {
            let (type_code, data) = emit_classic_loft_data(out, data, support_id);
            cadmpeg_ir::geometry::lofts::LoftMemberForm::Support {
                type_code,
                surface: Some(data.surface),
                support_bounds: [None; 4],
                pcurve: data.pcurve,
                first_flag: data.first_flag,
                asm_extension: Some(data.asm_extension),
                subdata: data.subdata,
                direction: data.direction,
            }
        }
        LoftProfileData::RevisionSupport {
            endpoints: _,
            type_code,
            surface,
            support_bounds,
            pcurve,
            first_flag,
            asm_extension,
            subdata,
            direction,
        } => {
            let surface = surface.map(|geometry| {
                out.surfaces.push(Surface {
                    id: support_id.clone(),
                    geometry,
                    source_object: None,
                });
                support_id.clone()
            });
            cadmpeg_ir::geometry::lofts::LoftMemberForm::Support {
                type_code: type_code.get(),
                surface,
                support_bounds,
                pcurve: pcurve.map(|nurbs| PcurveGeometry::Nurbs { nurbs }),
                first_flag,
                asm_extension,
                subdata,
                direction,
            }
        }
        LoftProfileData::RevisionPcurvePair {
            endpoints: _,
            pcurve,
            secondary_pcurve,
            asm_extension,
            subdata,
            direction,
        } => cadmpeg_ir::geometry::lofts::LoftMemberForm::PcurvePair {
            pcurve: pcurve.map(|nurbs| PcurveGeometry::Nurbs { nurbs }),
            secondary_pcurve: secondary_pcurve.map(|nurbs| PcurveGeometry::Nurbs { nurbs }),
            asm_extension,
            subdata,
            direction,
        },
    }
}

fn emit_loft_path_curve(
    out: &mut AsmBrep,
    layout: EmbeddedLoftPathLayout,
    id: CurveId,
) -> Option<LoftPathCurve> {
    let (geometry, endpoints) = match layout {
        EmbeddedLoftPathLayout::Legacy(curve) => (curve, None),
        EmbeddedLoftPathLayout::Revision(curve) => {
            let curve = curve?;
            (curve.geometry, Some(curve.endpoints))
        }
    };
    out.curves.push(Curve {
        parameter_range: None,
        id: id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(geometry)),
        source_object: None,
    });
    Some(LoftPathCurve { id, endpoints })
}

fn emit_loft_surface(
    out: &mut AsmBrep,
    i: i64,
    embedded: EmbeddedLoft,
    format: IdFormat,
) -> Result<ProceduralSurfaceDefinition, cadmpeg_core::CodecError> {
    let mut map_section =
        |section_index: usize,
         entries: Vec<EmbeddedLoftSectionEntry>|
         -> Result<cadmpeg_ir::geometry::lofts::LoftSection, cadmpeg_core::CodecError> {
            let entries =
                entries
                    .into_iter()
                    .enumerate()
                    .map(|(entry_index, entry)| {
                        let profile = entry
                            .profile
                            .into_iter()
                            .enumerate()
                            .map(
                                |(member_index, member)| -> Result<_, cadmpeg_core::CodecError> {
                                    Ok({
                                        let curve = brep_id!(
                                            format,
                                            CurveId,
                                            "procedural_surface",
                                            brep_key!(
                                                i,
                                                ":loft:",
                                                section_index,
                                                ":",
                                                entry_index,
                                                ":profile:",
                                                member_index
                                            )
                                        );
                                        let endpoints = member.data.endpoints();
                                        let form = emit_loft_member_form(
                                            out,
                                            member.data,
                                            brep_id!(
                                                format,
                                                SurfaceId,
                                                "procedural_surface",
                                                brep_key!(
                                                    i,
                                                    ":loft:",
                                                    section_index,
                                                    ":",
                                                    entry_index,
                                                    ":support:",
                                                    member_index
                                                )
                                            ),
                                        );
                                        out.curves.push(Curve {
                                            parameter_range: None,
                                            id: curve.clone(),
                                            geometry: CurveGeometry::Solved(
                                                SolvedCurveGeometry::Nurbs(member.curve),
                                            ),
                                            source_object: None,
                                        });
                                        cadmpeg_ir::geometry::lofts::LoftProfileMember {
                                            profile: LoftPathCurve {
                                                id: curve,
                                                endpoints,
                                            },
                                            form,
                                        }
                                    })
                                },
                            )
                            .collect::<Result<Vec<_>, _>>()?;
                        let path_curve = emit_loft_path_curve(
                            out,
                            entry.path.layout,
                            brep_id!(
                                format,
                                CurveId,
                                "procedural_surface",
                                brep_key!(i, ":loft:", section_index, ":", entry_index, ":path")
                            ),
                        );
                        let auxiliaries = entry.path.auxiliaries.into_iter().enumerate().map(
                            |(auxiliary_index, geometry)| -> Result<_, cadmpeg_core::CodecError> {
                                Ok({
                                    let id = brep_id!(
                                        format,
                                        CurveId,
                                        "procedural_surface",
                                        brep_key!(
                                            i,
                                            ":loft:",
                                            section_index,
                                            ":",
                                            entry_index,
                                            ":auxiliary:",
                                            auxiliary_index
                                        )
                                    );
                                    out.curves.push(Curve {
                                            parameter_range: None,
                                            id: id.clone(),
                                            geometry: CurveGeometry::Solved(
                                                SolvedCurveGeometry::Nurbs(geometry)
                                            ),
                                            source_object: None,
                                        });
                                    id
                                })
                            },
                        ).collect::<Result<Vec<_>, _>>()?;
                        Ok::<_, cadmpeg_core::CodecError>(
                            cadmpeg_ir::geometry::lofts::LoftSectionEntry {
                                parameter: entry.parameter,
                                profile,
                                path: cadmpeg_ir::geometry::lofts::LoftPath {
                                    path: path_curve,
                                    auxiliaries,
                                    flag: entry.path.flag,
                                },
                            },
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()?;
            Ok(cadmpeg_ir::geometry::lofts::LoftSection { entries })
        };
    let [first, second] = embedded.sections;
    let sections = [map_section(0, first)?, map_section(1, second)?];
    Ok(match embedded.layout {
        EmbeddedLoftLayout::Legacy {
            ranges,
            closures,
            singularities,
            mode,
            bridge,
        } => ProceduralSurfaceDefinition::Loft(
            cadmpeg_ir::geometry::surface_payloads::LoftSurfacePayload::try_new(
                sections,
                cadmpeg_ir::geometry::surface_payloads::LoftLayout::Legacy {
                    ranges,
                    closures,
                    singularities,
                    mode,
                    bridge,
                    cache: None,
                },
            )
            .map_err(cadmpeg_core::CodecError::malformed)?,
        ),
        EmbeddedLoftLayout::Revision(form, closures) => ProceduralSurfaceDefinition::Loft(
            cadmpeg_ir::geometry::surface_payloads::LoftSurfacePayload::try_new(
                sections,
                cadmpeg_ir::geometry::surface_payloads::LoftLayout::Revision { closures, form },
            )
            .map_err(cadmpeg_core::CodecError::malformed)?,
        ),
    })
}

fn emit_compound_loft_surface(
    out: &mut AsmBrep,
    i: i64,
    embedded: EmbeddedCompoundLoft,
    format: IdFormat,
) -> Result<ProceduralSurfaceDefinition, cadmpeg_core::CodecError> {
    let map_scale = |out: &mut AsmBrep,
                     name: cadmpeg_ir::ids::IdentityKey,
                     scale: EmbeddedCompoundLoftScale|
     -> Result<
        cadmpeg_ir::geometry::lofts::CompoundLoftScale,
        cadmpeg_core::CodecError,
    > {
        let members = scale
            .members
            .into_iter()
            .enumerate()
            .map(
                |(member_index, member)| -> Result<_, cadmpeg_core::CodecError> {
                    Ok({
                        let curve = {
                            {
                                Ok::<_, cadmpeg_core::CodecError>(brep_id!(
                                    format,
                                    CurveId,
                                    "procedural_surface",
                                    brep_key!(
                                        i,
                                        ":cloft:",
                                        name.clone(),
                                        ":member:",
                                        member_index,
                                        ":curve"
                                    )
                                ))
                            }
                        }?;
                        out.curves.push(Curve {
                            parameter_range: None,
                            id: curve.clone(),
                            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                                member.curve,
                            )),
                            source_object: None,
                        });
                        let (type_code, data) = emit_classic_loft_data(out, member.data, {
                            {
                                Ok::<_, cadmpeg_core::CodecError>(brep_id!(
                                    format,
                                    SurfaceId,
                                    "procedural_surface",
                                    brep_key!(
                                        i,
                                        ":cloft:",
                                        name.clone(),
                                        ":member:",
                                        member_index,
                                        ":surface"
                                    )
                                ))
                            }
                        }?);
                        cadmpeg_ir::geometry::lofts::CompoundLoftScaleMember {
                            type_code,
                            curve,
                            data,
                        }
                    })
                },
            )
            .collect::<Result<Vec<_>, _>>()?;
        let path = {
            {
                Ok::<_, cadmpeg_core::CodecError>(brep_id!(
                    format,
                    CurveId,
                    "procedural_surface",
                    brep_key!(i, ":cloft:", name.clone(), ":path")
                ))
            }
        }?;
        out.curves.push(Curve {
            parameter_range: None,
            id: path.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(scale.path)),
            source_object: None,
        });
        let auxiliaries = scale
            .auxiliaries
            .into_iter()
            .enumerate()
            .map(|(index, geometry)| -> Result<_, cadmpeg_core::CodecError> {
                Ok({
                    let id = {
                        {
                            Ok::<_, cadmpeg_core::CodecError>(brep_id!(
                                format,
                                CurveId,
                                "procedural_surface",
                                brep_key!(i, ":cloft:", name.clone(), ":auxiliary:", index)
                            ))
                        }
                    }?;
                    out.curves.push(Curve {
                        parameter_range: None,
                        id: id.clone(),
                        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(geometry)),
                        source_object: None,
                    });
                    id
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(cadmpeg_ir::geometry::lofts::CompoundLoftScale {
            members,
            path,
            auxiliaries,
            tail: scale.tail,
        })
    };
    let mut scale_index = 0;
    let scales = (*embedded.scales).map(|scale| {
        let name = brep_key!("scale", scale_index);
        scale_index += 1;
        scale
            .map(|scale| map_scale(&mut *out, name, scale))
            .transpose()
    });
    let [first, second, third, fourth] = scales;
    let scales = [first?, second?, third?, fourth?];
    let fifth_scale = embedded
        .fifth_scale
        .map(|scale| map_scale(&mut *out, cadmpeg_ir::identity_key!("fifth"), *scale).map(Box::new))
        .transpose()?;
    let tail = match embedded.tail {
        EmbeddedCompoundLoftTail::Six {
            flags,
            scale,
            selector,
            direction,
            parameter_range,
            curve,
        } => {
            let curve_id = brep_id!(
                format,
                CurveId,
                "procedural_surface",
                brep_key!(i, ":cloft:tail6:curve")
            );
            out.curves.push(Curve {
                parameter_range: None,
                id: curve_id.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                source_object: None,
            });
            cadmpeg_ir::geometry::lofts::CompoundLoftTail::Six {
                flags,
                scale: Box::new(map_scale(
                    &mut *out,
                    cadmpeg_ir::identity_key!("tail6"),
                    *scale,
                )?),
                selector,
                direction,
                parameter_range,
                curve: curve_id,
            }
        }
        EmbeddedCompoundLoftTail::Seven {
            first_flag,
            first_scale,
            second_flag,
            second_scale,
            selector,
            direction,
            trailing_flags,
        } => cadmpeg_ir::geometry::lofts::CompoundLoftTail::Seven {
            first_flag,
            first_scale: first_scale
                .map(|scale| {
                    map_scale(&mut *out, cadmpeg_ir::identity_key!("tail7:first"), *scale)
                        .map(Box::new)
                })
                .transpose()?,
            second_flag,
            second_scale: Box::new(map_scale(
                &mut *out,
                cadmpeg_ir::identity_key!("tail7:second"),
                *second_scale,
            )?),
            selector,
            direction,
            trailing_flags,
        },
        EmbeddedCompoundLoftTail::Zero {
            flags,
            direction,
            trailing_flags,
        } => {
            let direction = match direction {
                EmbeddedCompoundLoftDirection::Vector(value) => {
                    cadmpeg_ir::geometry::lofts::CompoundLoftDirection::Vector { value }
                }
                EmbeddedCompoundLoftDirection::Curve { selector, curve } => {
                    let id = brep_id!(
                        format,
                        CurveId,
                        "procedural_surface",
                        brep_key!(i, ":cloft:tail0:direction")
                    );
                    out.curves.push(Curve {
                        parameter_range: None,
                        id: id.clone(),
                        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                        source_object: None,
                    });
                    cadmpeg_ir::geometry::lofts::CompoundLoftDirection::Curve {
                        curve: id,
                        selector,
                    }
                }
            };
            cadmpeg_ir::geometry::lofts::CompoundLoftTail::Zero {
                flags,
                direction,
                trailing_flags,
            }
        }
    };
    Ok(ProceduralSurfaceDefinition::CompoundLoft(
        cadmpeg_ir::geometry::surface_payloads::CompoundLoftSurfacePayload::try_new(
            cadmpeg_ir::geometry::lofts::CompoundLoftConstruction {
                scales: cadmpeg_ir::geometry::lofts::CompoundLoftScales::try_from_slots(
                    scales.into_iter().chain([fifth_scale.map(|scale| *scale)]),
                )
                .map_err(cadmpeg_core::CodecError::malformed)?,
                flags: embedded.flags,
                tail,
            },
            None,
        )
        .map_err(cadmpeg_core::CodecError::malformed)?,
    ))
}

fn emit_scaled_compound_loft_surface(
    out: &mut AsmBrep,
    i: i64,
    embedded: Box<EmbeddedScaledCompoundLoft>,
    format: IdFormat,
) -> Result<ProceduralSurfaceDefinition, cadmpeg_core::CodecError> {
    let embedded = *embedded;
    let map_scale = |out: &mut AsmBrep,
                     name: cadmpeg_ir::ids::IdentityKey,
                     scale: EmbeddedCompoundLoftScale|
     -> Result<
        cadmpeg_ir::geometry::lofts::CompoundLoftScale,
        cadmpeg_core::CodecError,
    > {
        let members = scale
            .members
            .into_iter()
            .enumerate()
            .map(
                |(member_index, member)| -> Result<_, cadmpeg_core::CodecError> {
                    Ok({
                        let curve = {
                            {
                                Ok::<_, cadmpeg_core::CodecError>(brep_id!(
                                    format,
                                    CurveId,
                                    "procedural_surface",
                                    brep_key!(
                                        i,
                                        ":scaled_cloft:",
                                        name.clone(),
                                        ":member:",
                                        member_index,
                                        ":curve"
                                    )
                                ))
                            }
                        }?;
                        out.curves.push(Curve {
                            parameter_range: None,
                            id: curve.clone(),
                            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                                member.curve,
                            )),
                            source_object: None,
                        });
                        let (type_code, data) = emit_classic_loft_data(out, member.data, {
                            {
                                Ok::<_, cadmpeg_core::CodecError>(brep_id!(
                                    format,
                                    SurfaceId,
                                    "procedural_surface",
                                    brep_key!(
                                        i,
                                        ":scaled_cloft:",
                                        name.clone(),
                                        ":member:",
                                        member_index,
                                        ":surface"
                                    )
                                ))
                            }
                        }?);
                        cadmpeg_ir::geometry::lofts::CompoundLoftScaleMember {
                            type_code,
                            curve,
                            data,
                        }
                    })
                },
            )
            .collect::<Result<Vec<_>, _>>()?;
        let path = {
            {
                Ok::<_, cadmpeg_core::CodecError>(brep_id!(
                    format,
                    CurveId,
                    "procedural_surface",
                    brep_key!(i, ":scaled_cloft:", name.clone(), ":path")
                ))
            }
        }?;
        out.curves.push(Curve {
            parameter_range: None,
            id: path.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(scale.path)),
            source_object: None,
        });
        let auxiliaries = scale
            .auxiliaries
            .into_iter()
            .enumerate()
            .map(|(index, geometry)| -> Result<_, cadmpeg_core::CodecError> {
                Ok({
                    let id = {
                        {
                            Ok::<_, cadmpeg_core::CodecError>(brep_id!(
                                format,
                                CurveId,
                                "procedural_surface",
                                brep_key!(i, ":scaled_cloft:", name.clone(), ":auxiliary:", index)
                            ))
                        }
                    }?;
                    out.curves.push(Curve {
                        parameter_range: None,
                        id: id.clone(),
                        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(geometry)),
                        source_object: None,
                    });
                    id
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(cadmpeg_ir::geometry::lofts::CompoundLoftScale {
            members,
            path,
            auxiliaries,
            tail: scale.tail,
        })
    };
    let mut scale_index = 0;
    let scales = (*embedded.scales).map(|scale| {
        let name = brep_key!("scale", scale_index);
        scale_index += 1;
        scale
            .map(|scale| map_scale(&mut *out, name, scale))
            .transpose()
    });
    let [first, second, third] = scales;
    let scales = [first?, second?, third?];
    let map_direction = |out: &mut AsmBrep,
                         name: cadmpeg_ir::ids::IdentityKey,
                         direction|
     -> Result<
        cadmpeg_ir::geometry::lofts::CompoundLoftDirection,
        cadmpeg_core::CodecError,
    > {
        Ok(match direction {
            EmbeddedCompoundLoftDirection::Vector(value) => {
                cadmpeg_ir::geometry::lofts::CompoundLoftDirection::Vector { value }
            }
            EmbeddedCompoundLoftDirection::Curve { selector, curve } => {
                let id = brep_id!(
                    format,
                    CurveId,
                    "procedural_surface",
                    brep_key!(i, ":scaled_cloft:", name)
                );
                out.curves.push(Curve {
                    parameter_range: None,
                    id: id.clone(),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                    source_object: None,
                });
                cadmpeg_ir::geometry::lofts::CompoundLoftDirection::Curve {
                    curve: id,
                    selector,
                }
            }
        })
    };
    let branch = match embedded.branch {
        EmbeddedScaledCompoundLoftBranch::ExtendedVector {
            first_scale,
            second_scale,
            selector,
            direction,
        } => cadmpeg_ir::geometry::lofts::ScaledCompoundLoftBranch::ExtendedVector {
            first_scale: first_scale
                .map(|scale| {
                    map_scale(&mut *out, cadmpeg_ir::identity_key!("branch:first"), *scale)
                        .map(Box::new)
                })
                .transpose()?,
            second_scale: Box::new(map_scale(
                &mut *out,
                cadmpeg_ir::identity_key!("branch:second"),
                *second_scale,
            )?),
            selector,
            direction,
        },
        EmbeddedScaledCompoundLoftBranch::ExtendedCurve {
            scale,
            flag,
            singularity,
            curve,
        } => {
            let id = brep_id!(
                format,
                CurveId,
                "procedural_surface",
                brep_key!(i, ":scaled_cloft:branch:curve")
            );
            out.curves.push(Curve {
                parameter_range: None,
                id: id.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                source_object: None,
            });
            cadmpeg_ir::geometry::lofts::ScaledCompoundLoftBranch::ExtendedCurve {
                scale: scale
                    .map(|scale| {
                        map_scale(&mut *out, cadmpeg_ir::identity_key!("branch"), *scale)
                            .map(Box::new)
                    })
                    .transpose()?,
                flag,
                singularity,
                curve: id,
            }
        }
        EmbeddedScaledCompoundLoftBranch::Direct { flag, direction } => {
            cadmpeg_ir::geometry::lofts::ScaledCompoundLoftBranch::Direct {
                flag,
                direction: map_direction(
                    &mut *out,
                    cadmpeg_ir::identity_key!("branch:direction"),
                    direction,
                )?,
            }
        }
    };
    let tail_curve = brep_id!(
        format,
        CurveId,
        "procedural_surface",
        brep_key!(i, ":scaled_cloft:tail:curve")
    );
    out.curves.push(Curve {
        parameter_range: None,
        id: tail_curve.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(embedded.tail_curve)),
        source_object: None,
    });
    let shape = match embedded.shape {
        EmbeddedScaledCompoundLoftShape::Full => {
            cadmpeg_ir::geometry::lofts::ScaledCompoundLoftShape::Full {}
        }
        EmbeddedScaledCompoundLoftShape::None {
            parameter_ranges,
            parameters,
        } => cadmpeg_ir::geometry::lofts::ScaledCompoundLoftShape::None {
            parameter_ranges,
            parameters,
        },
    };
    Ok(ProceduralSurfaceDefinition::ScaledCompoundLoft(
        cadmpeg_ir::geometry::surface_payloads::ScaledCompoundLoftSurfacePayload::try_new(
            Box::new(
                cadmpeg_ir::geometry::lofts::ScaledCompoundLoftConstruction {
                    singularity: embedded.singularity,
                    shape,
                    discontinuities: embedded.discontinuities,
                    discontinuity_flag: embedded.discontinuity_flag,
                    scales: cadmpeg_ir::geometry::lofts::CompoundLoftScales::try_from_slots(scales)
                        .map_err(cadmpeg_core::CodecError::malformed)?,
                    flags: embedded.flags,
                    selector: embedded.selector,
                    branch,
                    trailing_flags: embedded.trailing_flags,
                    tail_kind: embedded.tail_kind,
                    tail_directions: embedded.tail_directions,
                    tail_singularity: embedded.tail_singularity,
                    tail_curve,
                },
            ),
            None,
        )
        .map_err(cadmpeg_core::CodecError::malformed)?,
    ))
}

#[derive(Clone, Copy)]
enum LawExpressionScope<'a> {
    Surface(&'a cadmpeg_ir::ids::IdentityKey),
    Curve(&'a cadmpeg_ir::ids::IdentityKey),
}

fn map_law_expression(
    out: &mut AsmBrep,
    format: IdFormat,
    scope: LawExpressionScope<'_>,
    path: cadmpeg_ir::ids::IdentityKey,
    expression: EmbeddedLawExpression,
) -> Result<cadmpeg_ir::geometry::laws::LawExpression, cadmpeg_core::CodecError> {
    Ok(match expression {
        EmbeddedLawExpression::Null => cadmpeg_ir::geometry::laws::LawExpression::Null {},
        EmbeddedLawExpression::Text(value) => {
            cadmpeg_ir::geometry::laws::LawExpression::Text { value }
        }
        EmbeddedLawExpression::Integer(value) => {
            cadmpeg_ir::geometry::laws::LawExpression::Integer { value }
        }
        EmbeddedLawExpression::Double(value) => {
            cadmpeg_ir::geometry::laws::LawExpression::Double { value }
        }
        EmbeddedLawExpression::Point(value) => {
            cadmpeg_ir::geometry::laws::LawExpression::Point { value }
        }
        EmbeddedLawExpression::Vector(value) => {
            cadmpeg_ir::geometry::laws::LawExpression::Vector { value }
        }
        EmbeddedLawExpression::Transform { scalars, enums } => {
            cadmpeg_ir::geometry::laws::LawExpression::Transform { scalars, enums }
        }
        EmbeddedLawExpression::TransformVec {
            vectors,
            scale,
            flags,
        } => cadmpeg_ir::geometry::laws::LawExpression::TransformVec {
            vectors,
            scale,
            flags,
        },
        EmbeddedLawExpression::Edge {
            curve,
            endpoints,
            parameters,
        } => {
            // `prefix` ends on the `law` component and `path` starts a new
            // one, so the two are joined by a colon. `then` concatenates, and
            // using it here read `law` and `primary` as the single component
            // `lawprimary`, which two different component pairs can spell.
            let id = {
                {
                    Ok::<_, cadmpeg_core::CodecError>(match scope {
                        LawExpressionScope::Surface(prefix) => brep_id!(
                            format,
                            CurveId,
                            "procedural_surface",
                            prefix
                                .clone()
                                .colon(path)
                                .then(cadmpeg_ir::identity_key!(":edge"))
                        ),
                        LawExpressionScope::Curve(prefix) => {
                            brep_id!(
                                format,
                                CurveId,
                                "procedural_curve",
                                prefix.clone().colon(path)
                            )
                        }
                    })
                }
            }?;
            out.curves.push(Curve {
                parameter_range: None,
                id: id.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                source_object: None,
            });
            cadmpeg_ir::geometry::laws::LawExpression::Edge {
                curve: LoftPathCurve { id, endpoints },
                parameters,
            }
        }
        EmbeddedLawExpression::Spline {
            native_id,
            knots,
            controls,
            point,
        } => cadmpeg_ir::geometry::laws::LawExpression::Spline {
            native_id,
            knots,
            controls,
            point,
        },
        EmbeddedLawExpression::Algebraic { operator, operands } => {
            let mut mapped = Vec::new();
            for (index, operand) in operands.into_iter().enumerate() {
                mapped.push({
                    let path_copy = path.clone();
                    map_law_expression(
                        out,
                        format,
                        scope,
                        brep_key!(path_copy, ":", index),
                        operand,
                    )
                }?);
            }
            cadmpeg_ir::geometry::laws::LawExpression::Algebraic {
                operator,
                operands: mapped,
            }
        }
    })
}

fn emit_law_surface(
    out: &mut AsmBrep,
    i: i64,
    embedded: Box<EmbeddedLawSurface>,
    format: IdFormat,
) -> Result<ProceduralSurfaceDefinition, cadmpeg_core::CodecError> {
    let prefix = brep_key!(i, ":law");
    let scope = LawExpressionScope::Surface(&prefix);
    let map_formula =
        |out: &mut AsmBrep, path: cadmpeg_ir::ids::IdentityKey, formula: EmbeddedLawFormula| {
            map_law_formula(formula, |index, expression| {
                let path_copy = path.clone();
                map_law_expression(
                    out,
                    format,
                    scope,
                    brep_key!(path_copy, ":", index),
                    expression,
                )
            })
        };
    let embedded = *embedded;
    let primary = map_formula(
        &mut *out,
        cadmpeg_ir::identity_key!("primary"),
        embedded.primary,
    )?;
    let additional = embedded
        .additional
        .into_iter()
        .enumerate()
        .map(|(index, formula)| map_formula(&mut *out, brep_key!("additional:", index), formula))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ProceduralSurfaceDefinition::Law(
        cadmpeg_ir::geometry::surface_payloads::LawSurfacePayload::try_new(Box::new(
            cadmpeg_ir::geometry::laws::LawSurfaceConstruction {
                parameter_ranges: embedded.parameter_ranges,
                primary,
                additional,
                tail: embedded.tail,
                discontinuities: embedded.discontinuities,
            },
        ))
        .map_err(cadmpeg_core::CodecError::malformed)?,
    ))
}

fn emit_skin_surface(
    out: &mut AsmBrep,
    i: i64,
    embedded: Box<EmbeddedSkinSurface>,
    format: IdFormat,
) -> Result<ProceduralSurfaceDefinition, cadmpeg_core::CodecError> {
    let prefix = brep_key!(i, ":skin:law");
    let scope = LawExpressionScope::Surface(&prefix);
    let embedded = *embedded;
    let layout = match embedded.layout {
        EmbeddedSkinSurfaceLayout::Compact {
            inner_count,
            curve,
            subdata,
            first_tail,
            secondary_curve,
            second_tail,
        } => {
            let curve_id = brep_id!(
                format,
                CurveId,
                "procedural_surface",
                brep_key!(i, ":skin:curve")
            );
            out.curves.push(Curve {
                parameter_range: None,
                id: curve_id.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                source_object: None,
            });
            let secondary_id = brep_id!(
                format,
                CurveId,
                "procedural_surface",
                brep_key!(i, ":skin:secondary")
            );
            out.curves.push(Curve {
                parameter_range: None,
                id: secondary_id.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(secondary_curve)),
                source_object: None,
            });
            cadmpeg_ir::geometry::skin_surfaces::SkinSurfaceLayout::Compact {
                inner_count,
                curve: curve_id,
                subdata,
                first_tail,
                secondary_curve: secondary_id,
                second_tail,
            }
        }
        EmbeddedSkinSurfaceLayout::Profiles {
            profiles,
            path,
            tail,
        } => {
            let profiles = profiles
                .into_iter()
                .enumerate()
                .map(|(index, profile)| -> Result<_, cadmpeg_core::CodecError> {
                    Ok({
                        let curve = brep_id!(
                            format,
                            CurveId,
                            "procedural_surface",
                            brep_key!(i, ":skin:profile:", index, ":curve")
                        );
                        out.curves.push(Curve {
                            parameter_range: None,
                            id: curve.clone(),
                            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                                profile.curve,
                            )),
                            source_object: None,
                        });
                        let (type_code, data) = emit_classic_loft_data(
                            out,
                            profile.data,
                            brep_id!(
                                format,
                                SurfaceId,
                                "procedural_surface",
                                brep_key!(i, ":skin:profile:", index, ":surface")
                            ),
                        );
                        cadmpeg_ir::geometry::skin_surfaces::SkinSurfaceProfile {
                            type_code,
                            curve,
                            data,
                        }
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            let path_id = brep_id!(
                format,
                CurveId,
                "procedural_surface",
                brep_key!(i, ":skin:path")
            );
            out.curves.push(Curve {
                parameter_range: None,
                id: path_id.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(path)),
                source_object: None,
            });
            cadmpeg_ir::geometry::skin_surfaces::SkinSurfaceLayout::Profiles {
                profiles,
                path: path_id,
                tail,
            }
        }
    };
    let parameter_curve = brep_id!(
        format,
        CurveId,
        "procedural_surface",
        brep_key!(i, ":skin:parameter_curve")
    );
    out.curves.push(Curve {
        parameter_range: None,
        id: parameter_curve.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(embedded.parameter_curve)),
        source_object: None,
    });
    let formula = map_law_formula(embedded.formula, |variable_index, variable| {
        map_law_expression(&mut *out, format, scope, variable_index.into(), variable)
    })?;
    Ok(ProceduralSurfaceDefinition::Skin(
        cadmpeg_ir::geometry::surface_payloads::SkinSurfacePayload::try_new(
            Box::new(
                cadmpeg_ir::geometry::skin_surfaces::SkinSurfaceConstruction {
                    surface_boolean: embedded.surface_boolean,
                    surface_normal: embedded.surface_normal,
                    surface_direction: embedded.surface_direction,
                    count: embedded.count,
                    parameter: embedded.parameter,
                    layout,
                    direction: embedded.direction,
                    trailing_parameter: embedded.trailing_parameter,
                    formula,
                    parameter_curve,
                    discontinuities: embedded.discontinuities,
                    discontinuity_flag: embedded.discontinuity_flag,
                },
            ),
            None,
        )
        .map_err(cadmpeg_core::CodecError::malformed)?,
    ))
}

fn emit_revision_skin(
    out: &mut AsmBrep,
    i: i64,
    embedded: Box<EmbeddedRevisionSkin>,
    format: IdFormat,
) -> ProceduralSurfaceDefinition {
    let embedded = *embedded;
    let entries = embedded
        .entries
        .into_iter()
        .enumerate()
        .map(|(entry_index, entry)| emit_revision_skin_entry(out, i, format, entry_index, entry))
        .collect();
    ProceduralSurfaceDefinition::RevisionSkin {
        construction: Box::new(
            cadmpeg_ir::geometry::skin_surfaces::RevisionSkinConstruction {
                revision: embedded.revision,
                flags: embedded.flags,
                entries,
                closing: embedded.closing,
                cache: embedded.cache,
                discontinuities: embedded.discontinuities,
                tail_flag: embedded.tail_flag,
            },
        ),
    }
}

fn emit_revision_skin_entry(
    out: &mut AsmBrep,
    i: i64,
    format: IdFormat,
    entry_index: usize,
    entry: EmbeddedRevisionSkinEntry,
) -> cadmpeg_ir::geometry::skin_surfaces::RevisionSkinEntry {
    let mut members = Vec::new();
    for (member_index, member) in entry.members.into_iter().enumerate() {
        let curve = brep_id!(
            format,
            CurveId,
            "procedural_surface",
            brep_key!(i, ":rskin:", entry_index, ":member:", member_index)
        );
        out.curves.push(Curve {
            parameter_range: None,
            id: curve.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(member.curve)),
            source_object: None,
        });
        members.push(cadmpeg_ir::geometry::skin_surfaces::RevisionSkinMember {
            type_code: member.type_code,
            curve,
            endpoints: member.endpoints,
            first_flag: member.first_flag,
            asm_extension: member.asm_extension,
            subdata: member.subdata,
            vector: member.vector,
        });
    }
    let path = entry.path.map(|curve| {
        let id = brep_id!(
            format,
            CurveId,
            "procedural_surface",
            brep_key!(i, ":rskin:", entry_index, ":path")
        );
        out.curves.push(Curve {
            parameter_range: None,
            id: id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            source_object: None,
        });
        id
    });
    let mut auxiliaries = Vec::new();
    for (aux_index, curve) in entry.auxiliaries.into_iter().enumerate() {
        let id = brep_id!(
            format,
            CurveId,
            "procedural_surface",
            brep_key!(i, ":rskin:", entry_index, ":aux:", aux_index)
        );
        out.curves.push(Curve {
            parameter_range: None,
            id: id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            source_object: None,
        });
        auxiliaries.push(id);
    }
    cadmpeg_ir::geometry::skin_surfaces::RevisionSkinEntry {
        scalars: entry.scalars,
        members,
        path,
        path_endpoints: entry.path_endpoints,
        auxiliaries,
        flag: entry.flag,
        vector: entry.vector,
        scalar: entry.scalar,
    }
}

fn emit_net_surface(
    out: &mut AsmBrep,
    i: i64,
    embedded: Box<EmbeddedNetSurface>,
    format: IdFormat,
) -> Result<ProceduralSurfaceDefinition, cadmpeg_core::CodecError> {
    let prefix = brep_key!(i, ":net:law");
    let scope = LawExpressionScope::Surface(&prefix);
    let embedded = *embedded;
    let mut map_section = |section_index: usize,
                           entries: Vec<EmbeddedLoftSectionEntry>|
     -> Result<
        cadmpeg_ir::geometry::lofts::LoftSection,
        cadmpeg_core::CodecError,
    > {
        let entries = entries
            .into_iter()
            .enumerate()
            .map(|(entry_index, entry)| {
                let profile = entry
                    .profile
                    .into_iter()
                    .enumerate()
                    .map(
                        |(member_index, member)| -> Result<_, cadmpeg_core::CodecError> {
                            Ok({
                                let curve = brep_id!(
                                    format,
                                    CurveId,
                                    "procedural_surface",
                                    brep_key!(
                                        i,
                                        ":net:",
                                        section_index,
                                        ":",
                                        entry_index,
                                        ":member:",
                                        member_index,
                                        ":curve"
                                    )
                                );
                                let endpoints = member.data.endpoints();
                                let form = emit_loft_member_form(
                                    out,
                                    member.data,
                                    brep_id!(
                                        format,
                                        SurfaceId,
                                        "procedural_surface",
                                        brep_key!(
                                            i,
                                            ":net:",
                                            section_index,
                                            ":",
                                            entry_index,
                                            ":member:",
                                            member_index,
                                            ":surface"
                                        )
                                    ),
                                );
                                out.curves.push(Curve {
                                    parameter_range: None,
                                    id: curve.clone(),
                                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                                        member.curve,
                                    )),
                                    source_object: None,
                                });
                                cadmpeg_ir::geometry::lofts::LoftProfileMember {
                                    profile: LoftPathCurve {
                                        id: curve,
                                        endpoints,
                                    },
                                    form,
                                }
                            })
                        },
                    )
                    .collect::<Result<Vec<_>, _>>()?;
                let path = emit_loft_path_curve(
                    out,
                    entry.path.layout,
                    brep_id!(
                        format,
                        CurveId,
                        "procedural_surface",
                        brep_key!(i, ":net:", section_index, ":", entry_index, ":path")
                    ),
                );
                let auxiliaries = entry
                    .path
                    .auxiliaries
                    .into_iter()
                    .enumerate()
                    .map(|(index, geometry)| -> Result<_, cadmpeg_core::CodecError> {
                        Ok({
                            let id = brep_id!(
                                format,
                                CurveId,
                                "procedural_surface",
                                brep_key!(
                                    i,
                                    ":net:",
                                    section_index,
                                    ":",
                                    entry_index,
                                    ":auxiliary:",
                                    index
                                )
                            );
                            out.curves.push(Curve {
                                parameter_range: None,
                                id: id.clone(),
                                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                                    geometry,
                                )),
                                source_object: None,
                            });
                            id
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok::<_, cadmpeg_core::CodecError>(cadmpeg_ir::geometry::lofts::LoftSectionEntry {
                    parameter: entry.parameter,
                    profile,
                    path: cadmpeg_ir::geometry::lofts::LoftPath {
                        path,
                        auxiliaries,
                        flag: entry.path.flag,
                    },
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(cadmpeg_ir::geometry::lofts::LoftSection { entries })
    };
    let [first, second] = *embedded.sections;
    let sections = Box::new([map_section(0, first)?, map_section(1, second)?]);
    let [first_formula, second_formula, third_formula, fourth_formula] = *embedded.formulas;
    let mut map_formula = |formula_index, formula| {
        map_law_formula(formula, |index, variable| {
            map_law_expression(
                &mut *out,
                format,
                scope,
                brep_key!(formula_index, ":", index),
                variable,
            )
        })
    };
    let formulas = [
        map_formula(0, first_formula)?,
        map_formula(1, second_formula)?,
        map_formula(2, third_formula)?,
        map_formula(3, fourth_formula)?,
    ];
    Ok(ProceduralSurfaceDefinition::Net(
        cadmpeg_ir::geometry::surface_payloads::NetSurfacePayload::try_new(
            Box::new(
                cadmpeg_ir::geometry::skin_surfaces::NetSurfaceConstruction {
                    sections,
                    frame_parameters: embedded.frame_parameters,
                    flag: embedded.flag,
                    directions: embedded.directions,
                    formulas: Box::new(formulas),
                    discontinuities: embedded.discontinuities,
                    discontinuity_flag: embedded.discontinuity_flag,
                },
            ),
            None,
        )
        .map_err(cadmpeg_core::CodecError::malformed)?,
    ))
}

fn emit_sweep_surface(
    out: &mut AsmBrep,
    i: i64,
    embedded: Box<EmbeddedSweepSurface>,
    format: IdFormat,
) -> Result<ProceduralSurfaceDefinition, cadmpeg_core::CodecError> {
    let prefix = brep_key!(i, ":sweep:law");
    let scope = LawExpressionScope::Surface(&prefix);
    let embedded = *embedded;
    let (primary_kind, revision_form, layout) = match embedded.layout {
        EmbeddedSweepSurfaceLayout::Legacy {
            primary_kind,
            layout,
        } => (primary_kind, None, layout),
        EmbeddedSweepSurfaceLayout::Revision {
            form,
            profile,
            tail,
        } => (
            0,
            Some(form),
            LegacySweepLayout::Sweep {
                profile,
                tail: crate::nurbs::proc_surface::SweepTail::LawOrFormula(tail),
            },
        ),
    };
    let (profile_geometry, spine_geometry, layout) = match layout {
        LegacySweepLayout::ProfileFirst {
            profile,
            spine,
            secondary_kind,
            directions,
            origin,
            parameters,
            formulas,
        } => {
            let [first_formula, second_formula, third_formula] = *formulas;
            let mut map_formula = |formula_index, formula| {
                map_law_formula(formula, |index, variable| {
                    map_law_expression(
                        &mut *out,
                        format,
                        scope,
                        brep_key!(formula_index, ":", index),
                        variable,
                    )
                })
            };
            let formulas = [
                map_formula(0, first_formula)?,
                map_formula(1, second_formula)?,
                map_formula(2, third_formula)?,
            ];
            (
                *profile,
                *spine,
                cadmpeg_ir::geometry::sweep_surfaces::SweepSurfaceLayout::ProfileFirst {
                    secondary_kind,
                    directions,
                    origin,
                    parameters,
                    formulas: Box::new(formulas),
                },
            )
        }
        LegacySweepLayout::Sweep { profile, tail } => {
            let crate::nurbs::proc_surface::SweepProfile {
                profile,
                mode,
                profile_range,
                profile_frame,
                origin,
                directions,
                path,
                path_range,
                path_parameter,
            } = *profile;
            let layout = match tail {
                crate::nurbs::proc_surface::SweepTail::LawOrFormula(
                    SweepLawOrFormula::Formula {
                        trajectory_flag,
                        formula_flag,
                        formula,
                        trailing_flag,
                    },
                ) => {
                    let formula = map_law_formula(formula, |index, variable| {
                        map_law_expression(
                            &mut *out,
                            format,
                            scope,
                            brep_key!("explicit:", index),
                            variable,
                        )
                    })?;
                    cadmpeg_ir::geometry::sweep_surfaces::SweepSurfaceLayout::ExplicitFormula {
                        mode,
                        profile_range,
                        profile_frame,
                        origin,
                        directions,
                        trajectory_flag,
                        path_range,
                        path_parameter,
                        formula_flag,
                        formula,
                        trailing_flag,
                    }
                }
                crate::nurbs::proc_surface::SweepTail::Guide {
                    trajectory_flag,
                    guide_flags,
                    guide_curve,
                    guide_range,
                    guide_modes,
                    guide_parameters,
                    trailing_flags,
                } => {
                    let guide_curve_id = brep_id!(
                        format,
                        CurveId,
                        "procedural_surface",
                        brep_key!(i, ":sweep:guide")
                    );
                    out.curves.push(Curve {
                        parameter_range: None,
                        id: guide_curve_id.clone(),
                        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(guide_curve)),
                        source_object: None,
                    });
                    cadmpeg_ir::geometry::sweep_surfaces::SweepSurfaceLayout::ExplicitGuide {
                        mode,
                        profile_range,
                        profile_frame,
                        origin,
                        directions,
                        trajectory_flag,
                        path_range,
                        path_parameter,
                        guide_flags,
                        guide_curve: guide_curve_id,
                        guide_range,
                        guide_modes,
                        guide_parameters,
                        trailing_flags,
                    }
                }
                crate::nurbs::proc_surface::SweepTail::Surface {
                    trajectory_flag,
                    singularity,
                    support_surface,
                    auxiliary_curve,
                    support_flag,
                    legacy_flag,
                } => {
                    let support_surface_id = brep_id!(
                        format,
                        SurfaceId,
                        "procedural_surface",
                        brep_key!(i, ":sweep:support")
                    );
                    out.surfaces.push(Surface {
                        id: support_surface_id.clone(),
                        geometry: support_surface,
                        source_object: None,
                    });
                    let auxiliary_curve = auxiliary_curve
                        .map(|geometry| -> Result<_, cadmpeg_core::CodecError> {
                            Ok({
                                let id = brep_id!(
                                    format,
                                    CurveId,
                                    "procedural_surface",
                                    brep_key!(i, ":sweep:auxiliary")
                                );
                                out.curves.push(Curve {
                                    parameter_range: None,
                                    id: id.clone(),
                                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                                        geometry,
                                    )),
                                    source_object: None,
                                });
                                id
                            })
                        })
                        .transpose()?;
                    cadmpeg_ir::geometry::sweep_surfaces::SweepSurfaceLayout::ExplicitSurface {
                        mode,
                        profile_range,
                        profile_frame,
                        origin,
                        directions,
                        trajectory_flag,
                        path_range,
                        path_parameter,
                        singularity,
                        support_surface: support_surface_id,
                        auxiliary_curve,
                        support_flag,
                        legacy_flag,
                    }
                }
                crate::nurbs::proc_surface::SweepTail::LawOrFormula(SweepLawOrFormula::Law {
                    first_law,
                    first_mode,
                    first_range,
                    law_direction,
                    path_mode,
                    path_flag,
                    second_law_flag,
                    second_law,
                    formula_mode,
                    formula,
                    trailing_flag,
                }) => {
                    let first_law = map_law_expression(
                        &mut *out,
                        format,
                        scope,
                        cadmpeg_ir::identity_key!("law:first"),
                        *first_law,
                    )?;
                    let second_law = map_law_expression(
                        &mut *out,
                        format,
                        scope,
                        cadmpeg_ir::identity_key!("law:second"),
                        *second_law,
                    )?;
                    let formula = map_law_formula(formula, |index, variable| {
                        map_law_expression(
                            &mut *out,
                            format,
                            scope,
                            brep_key!("law:formula:", index),
                            variable,
                        )
                    })?;
                    cadmpeg_ir::geometry::sweep_surfaces::SweepSurfaceLayout::LawDriven {
                        mode,
                        profile_range,
                        profile_frame,
                        origin,
                        directions,
                        first_law: Box::new(first_law),
                        first_mode,
                        first_range,
                        law_direction,
                        path_mode,
                        path_flag,
                        path_range,
                        path_parameter,
                        second_law_flag,
                        second_law: Box::new(second_law),
                        formula_mode,
                        formula,
                        trailing_flag,
                    }
                }
            };
            (profile, path, layout)
        }
    };
    let profile = brep_id!(
        format,
        CurveId,
        "procedural_surface",
        brep_key!(i, ":sweep:profile")
    );
    out.curves.push(Curve {
        parameter_range: None,
        id: profile.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(profile_geometry)),
        source_object: None,
    });
    let spine = brep_id!(
        format,
        CurveId,
        "procedural_surface",
        brep_key!(i, ":sweep:spine")
    );
    out.curves.push(Curve {
        parameter_range: None,
        id: spine.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(spine_geometry)),
        source_object: None,
    });
    Ok(ProceduralSurfaceDefinition::Sweep(
        cadmpeg_ir::geometry::surface_payloads::SweepSurfacePayload::try_new(
            profile,
            spine,
            Some(Box::new(
                cadmpeg_ir::geometry::sweep_surfaces::SweepSurfaceConstruction {
                    primary_kind,
                    cache: cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(
                        revision_form,
                    ),
                    layout,
                    discontinuities: embedded.discontinuities,
                    discontinuity_flag: embedded.discontinuity_flag,
                },
            )),
        )
        .map_err(cadmpeg_core::CodecError::malformed)?,
    ))
}

fn emit_g2_blend_surface(
    out: &mut AsmBrep,
    i: i64,
    embedded: Box<EmbeddedG2Blend>,
    format: IdFormat,
) -> Result<ProceduralSurfaceDefinition, cadmpeg_core::CodecError> {
    let embedded = *embedded;
    let mut add_side =
        |name: cadmpeg_ir::ids::IdentityKey,
         side: EmbeddedG2Side|
         -> Result<cadmpeg_ir::geometry::blends::G2BlendSide, cadmpeg_core::CodecError> {
            let surface = {
                {
                    Ok::<_, cadmpeg_core::CodecError>(brep_id!(
                        format,
                        SurfaceId,
                        "procedural_surface",
                        brep_key!(i, ":g2:", name.clone(), ":surface")
                    ))
                }
            }?;
            out.surfaces.push(Surface {
                id: surface.clone(),
                geometry: side.surface,
                source_object: None,
            });
            let curve = brep_id!(
                format,
                CurveId,
                "procedural_surface",
                brep_key!(i, ":g2:", name, ":curve")
            );
            out.curves.push(Curve {
                parameter_range: None,
                id: curve.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(side.curve)),
                source_object: None,
            });
            let pcurves = side
                .pcurves
                .map(|pcurve| pcurve.map(|nurbs| PcurveGeometry::Nurbs { nurbs }));
            Ok(cadmpeg_ir::geometry::blends::G2BlendSide {
                label: side.label,
                surface,
                curve,
                pcurves,
                direction: side.direction,
            })
        };
    let first = add_side(cadmpeg_ir::identity_key!("first"), embedded.first)?;
    let second = add_side(cadmpeg_ir::identity_key!("second"), embedded.second)?;
    let first_shape = match embedded.first_shape {
        EmbeddedG2FirstShape::Full(support) => {
            let support = support
                .map(
                    |(geometry, tolerance)| -> Result<_, cadmpeg_core::CodecError> {
                        Ok({
                            let id = brep_id!(
                                format,
                                SurfaceId,
                                "procedural_surface",
                                brep_key!(i, ":g2:first_exact")
                            );
                            out.surfaces.push(Surface {
                                id: id.clone(),
                                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                                    geometry,
                                )),
                                source_object: None,
                            });
                            cadmpeg_ir::geometry::blends::G2BlendFullSupport {
                                surface: id,
                                tolerance,
                            }
                        })
                    },
                )
                .transpose()?;
            cadmpeg_ir::geometry::blends::G2BlendFirstShape::Full { support }
        }
        EmbeddedG2FirstShape::None {
            coefficients,
            tolerance,
            extension,
            pcurve,
        } => cadmpeg_ir::geometry::blends::G2BlendFirstShape::None {
            coefficients,
            tolerance,
            extension,
            pcurve: pcurve.map(|nurbs| PcurveGeometry::Nurbs { nurbs }),
        },
    };
    let second_exact_surface = brep_id!(
        format,
        SurfaceId,
        "procedural_surface",
        brep_key!(i, ":g2:second_exact")
    );
    out.surfaces.push(Surface {
        id: second_exact_surface.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            embedded.second_exact_surface,
        )),
        source_object: None,
    });
    let center_curve = brep_id!(
        format,
        CurveId,
        "procedural_surface",
        brep_key!(i, ":g2:center")
    );
    out.curves.push(Curve {
        parameter_range: None,
        id: center_curve.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(embedded.center_curve)),
        source_object: None,
    });
    Ok(ProceduralSurfaceDefinition::G2Blend(
        cadmpeg_ir::geometry::surface_payloads::G2BlendSurfacePayload::try_new(
            Box::new(cadmpeg_ir::geometry::blends::G2BlendConstruction {
                first,
                singularity: embedded.singularity,
                first_shape,
                second,
                second_exact_surface,
                center_curve,
                center_parameters: embedded.center_parameters,
                center_flag: embedded.center_flag,
                parameter_ranges: embedded.parameter_ranges,
                trailing_parameters: embedded.trailing_parameters,
                discontinuities: embedded.discontinuities,
            }),
            None,
        )
        .map_err(cadmpeg_core::CodecError::malformed)?,
    ))
}

fn emit_rolling_ball_side(
    out: &mut AsmBrep,
    format: IdFormat,
    prefix: cadmpeg_ir::ids::IdentityKey,
    side: RollingBallSide<SurfaceGeometry, CurveGeometry, PcurveNurbs>,
) -> Result<RollingBallSide, cadmpeg_core::CodecError> {
    let surface = side
        .surface
        .map(|support| -> Result<_, cadmpeg_core::CodecError> {
            let id = {
                {
                    Ok::<_, cadmpeg_core::CodecError>(brep_id!(
                        format,
                        SurfaceId,
                        "procedural_surface",
                        prefix.clone().then(cadmpeg_ir::identity_key!(":surface"))
                    ))
                }
            }?;
            out.surfaces.push(Surface {
                id: id.clone(),
                geometry: support.surface,
                source_object: None,
            });
            Ok(RollingBallSupportSurface {
                surface: id,
                parameter_ranges: support.parameter_ranges,
            })
        })
        .transpose()?;
    let curve = side
        .curve
        .map(|support| -> Result<_, cadmpeg_core::CodecError> {
            let id = brep_id!(
                format,
                CurveId,
                "procedural_surface",
                prefix.then(cadmpeg_ir::identity_key!(":curve"))
            );
            out.curves.push(Curve {
                parameter_range: None,
                id: id.clone(),
                geometry: support.curve,
                source_object: None,
            });
            Ok(RollingBallSupportCurve {
                curve: id,
                parameter_range: support.parameter_range,
            })
        })
        .transpose()?;
    Ok(RollingBallSide {
        support_kind: side.support_kind,
        surface,
        curve,
        pcurve: side.pcurve.map(|nurbs| PcurveGeometry::Nurbs { nurbs }),
        location: side.location,
        secondary_pcurve: side
            .secondary_pcurve
            .map(|nurbs| PcurveGeometry::Nurbs { nurbs }),
        extension: side.extension.map(|extension| RollingBallSideExtension {
            value: extension.value,
            pcurve: extension
                .pcurve
                .map(|nurbs| PcurveGeometry::Nurbs { nurbs }),
        }),
    })
}

fn emit_variable_blend_surface(
    out: &mut AsmBrep,
    i: i64,
    construction: Box<EmbeddedVariableBlend>,
    format: IdFormat,
) -> Result<ProceduralSurfaceDefinition, cadmpeg_core::CodecError> {
    let [first_side, second_side] = *construction.sides;
    let sides = [
        {
            let prefix = brep_key!(i, ":variable_side0");
            emit_rolling_ball_side(out, format, prefix, first_side)?
        },
        {
            let prefix = brep_key!(i, ":variable_side1");
            emit_rolling_ball_side(out, format, prefix, second_side)?
        },
    ];
    let mut add_curve = |suffix: cadmpeg_ir::ids::IdentityKey,
                         geometry: CurveGeometry|
     -> Result<CurveId, cadmpeg_core::CodecError> {
        let id = brep_id!(
            format,
            CurveId,
            "procedural_surface",
            brep_key!(i, ":variable_", suffix)
        );
        out.curves.push(Curve {
            parameter_range: None,
            id: id.clone(),
            geometry,
            source_object: None,
        });
        Ok(id)
    };
    let slice = add_curve(cadmpeg_ir::identity_key!("slice"), construction.slice)?;
    let secondary_curve = construction
        .secondary_curve
        .map(|support| -> Result<_, cadmpeg_core::CodecError> {
            Ok(RollingBallSupportCurve {
                curve: add_curve(cadmpeg_ir::identity_key!("secondary"), support.curve)?,
                parameter_range: support.parameter_range,
            })
        })
        .transpose()?;
    let post_curve = construction
        .post_curve
        .map(|curve| {
            add_curve(
                cadmpeg_ir::identity_key!("post"),
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            )
        })
        .transpose()?;
    Ok(ProceduralSurfaceDefinition::VariableBlend(
        cadmpeg_ir::geometry::surface_payloads::VariableBlendSurfacePayload::try_new(Box::new(
            VariableBlendConstruction {
                subtype: construction.subtype,
                revision: construction.revision,
                sides,
                slice,
                slice_range: construction.slice_range,
                offsets: construction.offsets,
                radii: construction.radii,
                cross_section: construction.cross_section,
                u_range: construction.u_range,
                v_lower: construction.v_lower,
                shape_parameter: construction.shape_parameter,
                shape_length: construction.shape_length,
                shape_tail: construction.shape_tail,
                cache: construction.cache,
                discontinuities: construction.discontinuities,
                tail_flag: construction.tail_flag,
                tail_extensions: construction.tail_extensions,
                secondary_curve,
                convexity: construction.convexity,
                render_mode: construction.render_mode,
                post_range: construction.post_range,
                post_curve,
                post_pcurve: construction
                    .post_pcurve
                    .map(|nurbs| PcurveGeometry::Nurbs { nurbs }),
            },
        ))
        .map_err(cadmpeg_core::CodecError::malformed)?,
    ))
}

fn emit_revision_compound_loft_surface(
    out: &mut AsmBrep,
    i: i64,
    construction: Box<EmbeddedRevisionCompoundLoft>,
    format: IdFormat,
) -> Result<ProceduralSurfaceDefinition, cadmpeg_core::CodecError> {
    let convert_profile = |scope: cadmpeg_ir::ids::IdentityKey,
                           profile: Vec<EmbeddedLoftProfileMember>,
                           out: &mut AsmBrep|
     -> Result<
        Vec<cadmpeg_ir::geometry::lofts::LoftProfileMember>,
        cadmpeg_core::CodecError,
    > {
        profile
            .into_iter()
            .enumerate()
            .map(
                |(member_index, member)| -> Result<_, cadmpeg_core::CodecError> {
                    Ok({
                        let curve = {
                            {
                                Ok::<_, cadmpeg_core::CodecError>(brep_id!(
                                    format,
                                    CurveId,
                                    "procedural_surface",
                                    brep_key!(scope.clone(), ":profile:", member_index)
                                ))
                            }
                        }?;
                        out.curves.push(Curve {
                            parameter_range: None,
                            id: curve.clone(),
                            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                                member.curve,
                            )),
                            source_object: None,
                        });
                        cadmpeg_ir::geometry::lofts::LoftProfileMember {
                            profile: LoftPathCurve {
                                id: curve,
                                endpoints: member.data.endpoints(),
                            },
                            form: emit_loft_member_form(out, member.data, {
                                {
                                    Ok::<_, cadmpeg_core::CodecError>(brep_id!(
                                        format,
                                        SurfaceId,
                                        "procedural_surface",
                                        brep_key!(scope.clone(), ":support:", member_index)
                                    ))
                                }
                            }?),
                        }
                    })
                },
            )
            .collect::<Result<Vec<_>, _>>()
    };
    let convert_path = |scope: cadmpeg_ir::ids::IdentityKey,
                        path: EmbeddedLoftPath,
                        out: &mut AsmBrep|
     -> Result<
        cadmpeg_ir::geometry::lofts::LoftPath,
        cadmpeg_core::CodecError,
    > {
        let curve = emit_loft_path_curve(out, path.layout, {
            {
                Ok::<_, cadmpeg_core::CodecError>(brep_id!(
                    format,
                    CurveId,
                    "procedural_surface",
                    brep_key!(scope.clone(), ":path")
                ))
            }
        }?);
        let auxiliaries = path
            .auxiliaries
            .into_iter()
            .enumerate()
            .map(
                |(auxiliary_index, geometry)| -> Result<_, cadmpeg_core::CodecError> {
                    Ok({
                        let id = {
                            {
                                Ok::<_, cadmpeg_core::CodecError>(brep_id!(
                                    format,
                                    CurveId,
                                    "procedural_surface",
                                    brep_key!(scope.clone(), ":auxiliary:", auxiliary_index)
                                ))
                            }
                        }?;
                        out.curves.push(Curve {
                            parameter_range: None,
                            id: id.clone(),
                            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(geometry)),
                            source_object: None,
                        });
                        id
                    })
                },
            )
            .collect::<Result<Vec<_>, _>>()?;
        Ok(cadmpeg_ir::geometry::lofts::LoftPath {
            path: curve,
            auxiliaries,
            flag: path.flag,
        })
    };
    let base = brep_key!(i, ":cloft:base");
    let base_copy = base.clone();
    let base_profile = convert_profile(base_copy, construction.base_profile, &mut *out)?;
    let base_path = convert_path(base, construction.base_path, &mut *out)?;
    let entries: Vec<_> = construction
        .entries
        .into_iter()
        .enumerate()
        .map(|(entry_index, entry)| {
            let scope = brep_key!(i, ":cloft:", entry_index);
            let profile_scope = scope.clone();
            Ok::<_, cadmpeg_core::CodecError>(cadmpeg_ir::geometry::lofts::LoftSectionEntry {
                parameter: entry.parameter,
                profile: convert_profile(profile_scope, entry.profile, &mut *out)?,
                path: convert_path(scope, entry.path, &mut *out)?,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let direction = match construction.direction {
        EmbeddedCompoundLoftDirection::Vector(value) => {
            cadmpeg_ir::geometry::lofts::CompoundLoftDirection::Vector { value }
        }
        EmbeddedCompoundLoftDirection::Curve { selector, curve } => {
            let id = brep_id!(
                format,
                CurveId,
                "procedural_surface",
                brep_key!(i, ":cloft:direction")
            );
            out.curves.push(Curve {
                parameter_range: None,
                id: id.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                source_object: None,
            });
            cadmpeg_ir::geometry::lofts::CompoundLoftDirection::Curve {
                curve: id,
                selector,
            }
        }
    };
    let tail = match construction.tail {
        cadmpeg_ir::geometry::revision_forms::RevisionCompoundLoftTail::Unbounded {} => {
            cadmpeg_ir::geometry::revision_forms::RevisionCompoundLoftTail::Unbounded {}
        }
        cadmpeg_ir::geometry::revision_forms::RevisionCompoundLoftTail::LowerBound { lower } => {
            cadmpeg_ir::geometry::revision_forms::RevisionCompoundLoftTail::LowerBound { lower }
        }
        cadmpeg_ir::geometry::revision_forms::RevisionCompoundLoftTail::UpperBound { upper } => {
            cadmpeg_ir::geometry::revision_forms::RevisionCompoundLoftTail::UpperBound { upper }
        }
        cadmpeg_ir::geometry::revision_forms::RevisionCompoundLoftTail::Curve {
            interval,
            curve,
        } => {
            let id = brep_id!(
                format,
                CurveId,
                "procedural_surface",
                brep_key!(i, ":cloft:trailing")
            );
            out.curves.push(Curve {
                parameter_range: None,
                id: id.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                source_object: None,
            });
            cadmpeg_ir::geometry::revision_forms::RevisionCompoundLoftTail::Curve {
                interval,
                curve: id,
            }
        }
    };
    Ok(ProceduralSurfaceDefinition::RevisionCompoundLoft {
        construction: Box::new(
            cadmpeg_ir::geometry::revision_forms::RevisionCompoundLoftConstruction::admit(
                cadmpeg_ir::geometry::revision_forms::RevisionCompoundLoftConstructionWire {
                    revision: construction.revision,
                    cache: construction.cache,
                    discontinuities: construction.discontinuities,
                    tail_flag: construction.tail_flag,
                    base_profile,
                    base_path,
                    entries,
                    flags: construction.flags,
                    kind_flags: construction.kind_flags,
                    direction,
                    tail,
                },
            )
            .map_err(cadmpeg_core::CodecError::malformed)?,
        ),
    })
}

fn emit_revision_g2_blend_surface(
    out: &mut AsmBrep,
    i: i64,
    construction: Box<EmbeddedRevisionG2Blend>,
    format: IdFormat,
) -> Result<ProceduralSurfaceDefinition, cadmpeg_core::CodecError> {
    let [first_side, second_side] = *construction.sides;
    let sides = [
        {
            let prefix = brep_key!(i, ":g2_side0");
            emit_rolling_ball_side(out, format, prefix, first_side)?
        },
        {
            let prefix = brep_key!(i, ":g2_side1");
            emit_rolling_ball_side(out, format, prefix, second_side)?
        },
    ];
    let center_id = brep_id!(
        format,
        CurveId,
        "procedural_surface",
        brep_key!(i, ":g2_center")
    );
    out.curves.push(Curve {
        parameter_range: None,
        id: center_id.clone(),
        geometry: construction.center,
        source_object: None,
    });
    Ok(ProceduralSurfaceDefinition::RevisionG2Blend {
        construction: Box::new(
            cadmpeg_ir::geometry::revision_forms::RevisionG2BlendConstruction::admit(
                cadmpeg_ir::geometry::revision_forms::RevisionG2BlendConstructionWire {
                    revision: construction.revision,
                    leading_parameters: construction.leading_parameters,
                    sides: Box::new(sides),
                    center: center_id,
                    center_range: construction.center_range,
                    radii: construction.radii,
                    radius_selector: construction.radius_selector,
                    u_range: construction.u_range,
                    v_range: construction.v_range,
                    shape_prefix: construction.shape_prefix,
                    shape_parameter: construction.shape_parameter,
                    shape_length: construction.shape_length,
                    shape_tail: construction.shape_tail,
                    cache: construction.cache,
                    discontinuities: construction.discontinuities,
                    tail_flag: construction.tail_flag,
                    tail_extensions: construction.tail_extensions,
                },
            )
            .map_err(cadmpeg_core::CodecError::malformed)?,
        ),
    })
}

fn emit_vertex_blend_surface(
    out: &mut AsmBrep,
    i: i64,
    construction: EmbeddedVertexBlend,
    format: IdFormat,
) -> Result<ProceduralSurfaceDefinition, cadmpeg_core::CodecError> {
    let mut boundaries = Vec::new();
    for (boundary_index, boundary) in construction.boundaries.into_iter().enumerate() {
        let prefix = brep_key!(i, ":vertex_boundary", boundary_index);
        let geometry = match boundary.geometry {
            EmbeddedVertexBlendBoundaryGeometry::Circle {
                curve,
                curve_endpoints,
                twists,
                parameters,
                sense,
            } => {
                let id = {
                    {
                        Ok::<_, cadmpeg_core::CodecError>(brep_id!(
                            format,
                            CurveId,
                            "procedural_surface",
                            prefix.clone().then(cadmpeg_ir::identity_key!(":curve"))
                        ))
                    }
                }?;
                out.curves.push(Curve {
                    parameter_range: None,
                    id: id.clone(),
                    geometry: curve,
                    source_object: None,
                });
                VertexBlendBoundaryGeometry::Circle {
                    curve: id,
                    curve_endpoints,
                    twists,
                    parameters,
                    sense,
                }
            }
            EmbeddedVertexBlendBoundaryGeometry::Degenerate { location, normals } => {
                VertexBlendBoundaryGeometry::Degenerate { location, normals }
            }
            EmbeddedVertexBlendBoundaryGeometry::Pcurve {
                surface,
                support_bounds,
                pcurve,
                sense,
                fit_tolerance,
            } => {
                let id = {
                    {
                        Ok::<_, cadmpeg_core::CodecError>(brep_id!(
                            format,
                            SurfaceId,
                            "procedural_surface",
                            prefix.clone().then(cadmpeg_ir::identity_key!(":surface"))
                        ))
                    }
                }?;
                out.surfaces.push(Surface {
                    id: id.clone(),
                    geometry: surface,
                    source_object: None,
                });
                VertexBlendBoundaryGeometry::Pcurve {
                    surface: id,
                    support_bounds,
                    pcurve: pcurve.map(|nurbs| PcurveGeometry::Nurbs { nurbs }),
                    sense,
                    fit_tolerance,
                }
            }
            EmbeddedVertexBlendBoundaryGeometry::Plane {
                normal,
                parameters,
                curve,
                curve_endpoints,
            } => {
                let id = brep_id!(
                    format,
                    CurveId,
                    "procedural_surface",
                    prefix.then(cadmpeg_ir::identity_key!(":curve"))
                );
                out.curves.push(Curve {
                    parameter_range: None,
                    id: id.clone(),
                    geometry: curve,
                    source_object: None,
                });
                VertexBlendBoundaryGeometry::Plane {
                    normal,
                    parameters,
                    curve: id,
                    curve_endpoints,
                }
            }
        };
        boundaries.push(VertexBlendBoundary {
            boundary_type: boundary.boundary_type,
            magic: boundary.magic,
            u_smoothing: boundary.u_smoothing,
            v_smoothing: boundary.v_smoothing,
            fullness: boundary.fullness,
            geometry,
        });
    }
    Ok(ProceduralSurfaceDefinition::VertexBlend(
        cadmpeg_ir::geometry::surface_payloads::VertexBlendSurfacePayload::try_new(
            VertexBlendConstruction {
                revision: construction.revision,
                boundaries,
                grid_size: construction.grid_size,
                fit_tolerance: construction.fit_tolerance,
            },
        )
        .map_err(cadmpeg_core::CodecError::malformed)?,
    ))
}

struct BlendSurfaceParts {
    supports: Box<[Option<SurfaceGeometry>; 2]>,
    spine: Option<NurbsCurve>,
    radius_offsets: [f64; 2],
    cross_section: BlendCrossSection,
    native: Option<Box<EmbeddedRollingBall>>,
}

fn emit_blend_surface(
    out: &mut AsmBrep,
    i: i64,
    parts: BlendSurfaceParts,
    format: IdFormat,
) -> Result<ProceduralSurfaceDefinition, cadmpeg_core::CodecError> {
    let BlendSurfaceParts {
        supports,
        spine,
        radius_offsets,
        cross_section,
        native,
    } = parts;
    let mut resolved_supports = [None, None];
    for (side, support) in supports.into_iter().enumerate() {
        if let Some(support) = support {
            let support_id = brep_id!(
                format,
                SurfaceId,
                "procedural_surface",
                brep_key!(i, ":support", side)
            );
            out.surfaces.push(Surface {
                id: support_id.clone(),
                geometry: support,
                source_object: None,
            });
            resolved_supports[side] = Some(BlendSupport {
                surface: support_id,
                reversed: false,
            });
        }
    }
    let spine = spine
        .map(|spine| -> Result<_, cadmpeg_core::CodecError> {
            Ok({
                let spine_id = brep_id!(
                    format,
                    CurveId,
                    "procedural_surface",
                    brep_key!(i, ":spine")
                );
                out.curves.push(Curve {
                    parameter_range: None,
                    id: spine_id.clone(),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(spine)),
                    source_object: None,
                });
                spine_id
            })
        })
        .transpose()?;
    let native = native
        .map(|native| -> Result<_, cadmpeg_core::CodecError> {
            Ok({
                let [first_native, second_native] = *native.sides;
                let resolved_sides = [
                    {
                        let prefix = brep_key!(i, ":native_side0");
                        emit_rolling_ball_side(out, format, prefix, first_native)?
                    },
                    {
                        let prefix = brep_key!(i, ":native_side1");
                        emit_rolling_ball_side(out, format, prefix, second_native)?
                    },
                ];
                for (side_index, side) in resolved_sides.iter().enumerate() {
                    if resolved_supports[side_index].is_none() {
                        resolved_supports[side_index] =
                            side.surface.as_ref().map(|support| BlendSupport {
                                surface: support.surface.clone(),
                                reversed: false,
                            });
                    }
                }
                let slice = brep_id!(
                    format,
                    CurveId,
                    "procedural_surface",
                    brep_key!(i, ":native_slice")
                );
                out.curves.push(Curve {
                    parameter_range: None,
                    id: slice.clone(),
                    geometry: native.slice,
                    source_object: None,
                });
                let third = native
                    .third
                    .map(|side| -> Result<_, cadmpeg_core::CodecError> {
                        Ok({
                            let prefix = brep_key!(i, ":native_third");
                            let surface = {
                                {
                                    Ok::<_, cadmpeg_core::CodecError>(brep_id!(
                                        format,
                                        SurfaceId,
                                        "procedural_surface",
                                        prefix.clone().then(cadmpeg_ir::identity_key!(":surface"))
                                    ))
                                }
                            }?;
                            out.surfaces.push(Surface {
                                id: surface.clone(),
                                geometry: side.surface,
                                source_object: None,
                            });
                            let curve = brep_id!(
                                format,
                                CurveId,
                                "procedural_surface",
                                prefix.then(cadmpeg_ir::identity_key!(":curve"))
                            );
                            out.curves.push(Curve {
                                parameter_range: None,
                                id: curve.clone(),
                                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                                    side.curve,
                                )),
                                source_object: None,
                            });
                            Box::new(RollingBallThirdSide {
                                label: side.label,
                                surface,
                                curve,
                                pcurve: side.pcurve.map(|nurbs| PcurveGeometry::Nurbs { nurbs }),
                                direction: side.direction,
                                secondary_pcurve: side
                                    .secondary_pcurve
                                    .map(|nurbs| PcurveGeometry::Nurbs { nurbs }),
                                extension: side.extension,
                                tertiary_pcurve: side
                                    .tertiary_pcurve
                                    .map(|nurbs| PcurveGeometry::Nurbs { nurbs }),
                                flag: side.flag,
                            })
                        })
                    })
                    .transpose()?;
                Box::new(RollingBallConstruction {
                    revision: native.revision,
                    sides: resolved_sides,
                    slice,
                    slice_range: native.slice_range,
                    offsets: native.offsets,
                    radius_selector: match native.radius_selector {
                        None => RollingBallRadiusSelector::None {},
                        Some(value) => RollingBallRadiusSelector::Value { value },
                    },
                    u_range: native.u_range,
                    v_range: native.v_range,
                    shape_prefix: native.shape_prefix,
                    parameters: native.parameters,
                    tail: native.tail,
                    cache: native.cache,
                    discontinuities: native.discontinuities,
                    tail_flag: native.tail_flag,
                    third,
                    tail_extensions: native.tail_extensions,
                })
            })
        })
        .transpose()?;
    if resolved_supports
        .iter()
        .filter(|support| support.is_some())
        .count()
        == 1
        && native.is_none()
    {
        out.stats.partial_procedural_supports += 1;
    }
    Ok(ProceduralSurfaceDefinition::Blend(
        blend_radius_law(radius_offsets)
            .and_then(|radius| {
                cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload::try_new(
                    resolved_supports,
                    spine,
                    radius,
                    cross_section,
                    cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(native),
                )
            })
            .map_err(cadmpeg_core::CodecError::malformed)?,
    ))
}

/// The radius law two signed offsets state: constant when they are equal,
/// linear from the first to the second otherwise.
fn blend_radius_law(
    offsets: [f64; 2],
) -> Result<BlendRadiusLaw, cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError> {
    if offsets[0] == offsets[1] {
        BlendRadiusLaw::constant(offsets[0])
    } else {
        BlendRadiusLaw::linear(offsets[0], offsets[1])
    }
}

enum CarrierCurveError {
    Invalid(&'static str),
    Resource(cadmpeg_core::CodecError),
}

impl From<&'static str> for CarrierCurveError {
    fn from(cause: &'static str) -> Self {
        Self::Invalid(cause)
    }
}

impl From<cadmpeg_core::CodecError> for CarrierCurveError {
    fn from(error: cadmpeg_core::CodecError) -> Self {
        Self::Resource(error)
    }
}

#[cfg(test)]
fn emit_carrier_curve(
    out: &mut AsmBrep,
    i: i64,
    carriers: &mut Carriers,
    reversed_curve_refs: &FastSet<i64>,
    forward_curve_refs: &FastSet<i64>,
    format: IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    let _ = emit_carrier_curve_dense(
        out,
        i,
        <CurveId>::from(id(format, i)),
        carriers,
        reversed_curve_refs.contains(&i),
        forward_curve_refs.contains(&i),
        format,
    )?;
    Ok(())
}

fn emit_carrier_curve_dense(
    out: &mut AsmBrep,
    i: i64,
    curve_id: CurveId,
    carriers: &mut Carriers,
    has_reversed_use: bool,
    has_forward_use: bool,
    format: IdFormat,
) -> Result<(Option<u32>, bool), cadmpeg_core::CodecError> {
    use cadmpeg_ir::geometry::curve_payloads::{
        DeformableCurveConstruction, TwoSidedOffsetCurveConstruction, VectorOffsetCurveConstruction,
    };

    let Carriers {
        curve_geo,
        procedural_curve_defs,
        ..
    } = &mut *carriers;
    let Some(mut geometry) = curve_geo.remove(&i) else {
        return Ok((None, false));
    };
    if has_reversed_use {
        if has_forward_use {
            let mut reversed = geometry.clone();
            reverse_curve_geometry(&mut reversed);
            out.curves.push(Curve {
                parameter_range: None,
                id: brep_id!(format, CurveId, "entity", brep_key!(i, ":reversed")),
                geometry: reversed,
                source_object: None,
            });
        } else {
            reverse_curve_geometry(&mut geometry);
        }
    }
    let out_idx = u32::try_from(out.curves.len()).ok();
    out.curves.push(Curve {
        parameter_range: None,
        id: curve_id.clone(),
        geometry,
        source_object: None,
    });
    let surface_start = out.surfaces.len();
    let curve_start = out.curves.len();
    let mut helix_axis_assumed = false;
    let procedural = match procedural_curve_defs.remove(&i) {
        Some(super::ProceduralCurveSource::Cached {
            construction,
            cache_fit_tolerance,
            parsed_domain: solved_domain,
            reversed: record_reversed,
        }) => {
            // The cache runs against the stored parameter once for a reversed
            // record and once more for an edge use that reverses it.
            let edge_reversed = has_reversed_use && !has_forward_use;
            let cache_reversed = record_reversed != edge_reversed;
            let definition = (|| -> Result<_, CarrierCurveError> {
                Ok(match *construction {
                    ProceduralCurveConstruction::VectorOffset((
                        source,
                        parameter_range,
                        offset,
                        roles,
                    )) => {
                        let source_id =
                            brep_id!(format, CurveId, "procedural_curve", brep_key!(i, ":source"));
                        out.curves.push(Curve {
                            parameter_range: None,
                            id: source_id.clone(),
                            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(source)),
                            source_object: None,
                        });
                        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::VectorOffset(
                            VectorOffsetCurveConstruction::try_new(
                                source_id,
                                parameter_range,
                                offset,
                                roles,
                                None,
                            )
                            .map_err(|_| "vector-offset fields are not finite and ordered")?,
                        )
                    }
                    ProceduralCurveConstruction::Subset((source, parameter_range)) => {
                        let source_id =
                            brep_id!(format, CurveId, "procedural_curve", brep_key!(i, ":source"));
                        out.curves.push(Curve {
                            parameter_range: None,
                            id: source_id.clone(),
                            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(source)),
                            source_object: None,
                        });
                        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Subset(
                            cadmpeg_ir::geometry::curve_payloads::SubsetCurveConstruction::try_new(
                                source_id,
                                parameter_range,
                                !cache_reversed,
                                None,
                            )
                            .map_err(|_| "subset-curve range is not finite and ordered")?,
                        )
                    }
                    ProceduralCurveConstruction::TwoSidedOffset(embedded) => {
                        let [first, second] = embedded.surfaces;
                        let mut emit_support = |side, geometry| -> Result<_, CarrierCurveError> {
                            let Some(geometry) = geometry else {
                                return Ok(None);
                            };
                            let id = brep_id!(
                                format,
                                SurfaceId,
                                "procedural_curve",
                                brep_key!(i, ":support", side)
                            );
                            out.surfaces.push(Surface {
                                id: id.clone(),
                                geometry,
                                source_object: None,
                            });
                            Ok(Some(id))
                        };
                        let surfaces = [emit_support(0, first)?, emit_support(1, second)?];
                        let pcurves = embedded.pcurves.map(|pcurve| {
                            pcurve.map(|nurbs| {
                                cadmpeg_ir::geometry::procedural_curves::SupportPcurve::from(PcurveGeometry::Nurbs {
                                    nurbs,
                                })
                            })
                        });
                        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::TwoSidedOffset(
                            TwoSidedOffsetCurveConstruction::try_new(
                                cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
                                    into_support_sides(surfaces, pcurves),
                                    embedded.parameter_range,
                                    embedded.discontinuities,
                                )?,
                                embedded.discontinuity_flag,
                                embedded.offsets,
                                None,
                            )
                            .map_err(|_| "two-sided offset fields are not finite and ordered")?,
                        )
                    }
                    ProceduralCurveConstruction::Intersection(embedded, discontinuity_flag) => {
                        let [first, second] = embedded.surfaces;
                        let mut emit_support =
                            |side,
                             slot: crate::nurbs::proc_curve::SupportSlot|
                             -> Result<_, CarrierCurveError> {
                                let Some(geometry) = slot.into_surface() else {
                                    return Ok(None);
                                };
                                let id = brep_id!(
                                    format,
                                    SurfaceId,
                                    "procedural_curve",
                                    brep_key!(i, ":support", side)
                                );
                                out.surfaces.push(Surface {
                                    id: id.clone(),
                                    geometry,
                                    source_object: None,
                                });
                                Ok(Some(id))
                            };
                        let surfaces = [emit_support(0, first)?, emit_support(1, second)?];
                        let pcurves = embedded.pcurves.map(|pcurve| {
                            pcurve.map(|nurbs| {
                                cadmpeg_ir::geometry::procedural_curves::SupportPcurve::from(PcurveGeometry::Nurbs {
                                    nurbs,
                                })
                            })
                        });
                        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Intersection {
                            context: cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
                                into_support_sides(surfaces, pcurves),
                                embedded.parameter_range,
                                embedded.discontinuities,
                            )?,
                            asm: Some(cadmpeg_ir::geometry::procedural_curves::IntersectionAsm {
                                discontinuity_flag,
                            }),
                            cache: None,
                        }
                    }
                    ProceduralCurveConstruction::ThreeSurface(embedded) => {
                        let [first, second, third] = embedded.surfaces;
                        let mut emit_support = |side, geometry| -> Result<_, CarrierCurveError> {
                            let id = brep_id!(
                                format,
                                SurfaceId,
                                "procedural_curve",
                                brep_key!(i, ":support", side)
                            );
                            out.surfaces.push(Surface {
                                id: id.clone(),
                                geometry,
                                source_object: None,
                            });
                            Ok(id)
                        };
                        let surface_ids = [
                            emit_support(0, first)?,
                            emit_support(1, second)?,
                            emit_support(2, third)?,
                        ];
                        let pcurves = embedded.pcurves.map(|nurbs| {
                            cadmpeg_ir::geometry::procedural_curves::SupportPcurve::from(PcurveGeometry::Nurbs {
                                nurbs,
                            })
                        });
                        let [first_surface, second_surface, third_surface] = surface_ids;
                        let [first_pcurve, second_pcurve, third_pcurve] = pcurves;
                        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::ThreeSurfaceIntersection(cadmpeg_ir::geometry::curve_payloads::ThreeSurfaceIntersectionCurvePayload::try_new(cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
                                into_support_sides(
                                    [first_surface, second_surface],
                                    [first_pcurve, second_pcurve],
                                ),
                                embedded.parameter_range,
                                embedded.discontinuities,
                            )?, embedded.selector, cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide {
                                surface: Some(third_surface),
                                pcurve: Some(third_pcurve),
                            }).map_err(|_| "three-surface intersection context is not finite and ordered")?)
                    }
                    ProceduralCurveConstruction::SurfaceCurve(family) => {
                        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::SurfaceCurve {
                            family: emit_surface_curve_family(
                                out,
                                i,
                                format,
                                family,
                                solved_domain,
                            )?,

                            fit_tolerance: None,}
                    }
                    ProceduralCurveConstruction::Silhouette(embedded) => {
                        emit_silhouette_curve(out, i, embedded, format)?
                    }
                    ProceduralCurveConstruction::SurfaceOffset(embedded) => {
                        emit_surface_offset_curve(out, i, embedded, format, solved_domain)?
                    }
                    ProceduralCurveConstruction::Spring(embedded) => {
                        emit_spring_curve(out, i, embedded, format, solved_domain)?
                    }
                    ProceduralCurveConstruction::Deformable(embedded) => {
                        let (context, form) = embedded.context.into_intersection(
                            solved_domain.ok_or("missing procedural curve cache domain")?,
                        );
                        let [first, second] = context.surfaces;
                        let mut emit_support =
                            |side,
                             slot: crate::nurbs::proc_curve::SupportSlot|
                             -> Result<_, CarrierCurveError> {
                                let Some(geometry) = slot.into_surface() else {
                                    return Ok(None);
                                };
                                let id = brep_id!(
                                    format,
                                    SurfaceId,
                                    "procedural_curve",
                                    brep_key!(i, ":deformable_support", side)
                                );
                                out.surfaces.push(Surface {
                                    id: id.clone(),
                                    geometry,
                                    source_object: None,
                                });
                                Ok(Some(id))
                            };
                        let support_ids = [emit_support(0, first)?, emit_support(1, second)?];
                        let pcurves = context.pcurves.map(|pcurve| {
                            pcurve.map(|nurbs| {
                                cadmpeg_ir::geometry::procedural_curves::SupportPcurve::from(PcurveGeometry::Nurbs {
                                    nurbs,
                                })
                            })
                        });
                        let source = match embedded.source {
                        crate::nurbs::proc_curve::EmbeddedDeformableSource::Curve(geometry) => {
                            let curve = brep_id!(
                                format,
                                CurveId,
                                "procedural_curve",
                                brep_key!(i, ":deformable_source")
                            );
                            out.curves.push(Curve {
                                parameter_range: None,
                                id: curve.clone(),
                                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(geometry)),
                                source_object: None,
                            });
                            cadmpeg_ir::geometry::procedural_curves::DeformableCurveSource::Curve { curve }
                        }
                        crate::nurbs::proc_curve::EmbeddedDeformableSource::NativeReference {
                            flag,
                            index,
                        } => cadmpeg_ir::geometry::procedural_curves::DeformableCurveSource::NativeReference {
                            flag,
                            index,
                        },
                    };
                        let data = match embedded.data {
                            EmbeddedDeformableData::VectorField {
                                vectors,
                                parameter_pairs,
                            } => cadmpeg_ir::geometry::procedural_curves::DeformableCurveData::VectorField {
                                vectors,
                                parameter_pairs,
                            },
                            EmbeddedDeformableData::Mode3 {
                                leading_vectors,
                                leading_parameter,
                                leading_flags,
                                trailing_point,
                                trailing_vectors,
                                frame_parameter,
                                frame_flags,
                                parameters,
                                trailing_flags,
                                trailing_parameter,
                                trailing_value,
                            } => cadmpeg_ir::geometry::procedural_curves::DeformableCurveData::Mode3 {
                                leading_vectors,
                                leading_parameter,
                                leading_flags,
                                trailing_point,
                                trailing_vectors,
                                frame_parameter,
                                frame_flags,
                                parameters,
                                trailing_flags,
                                trailing_parameter,
                                trailing_value,
                            },
                        };
                        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Deformable(
                            DeformableCurveConstruction::try_new(
                                cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
                                    into_support_sides(support_ids, pcurves),
                                    context.parameter_range,
                                    context.discontinuities,
                                )?,
                                form,
                                source,
                                embedded.source_parameter_range,
                                data,
                            )
                            .map_err(|_| "deformable curve payload is not finite")?,
                        )
                    }
                    ProceduralCurveConstruction::Projection(embedded) => {
                        emit_projection_curve(out, i, embedded, format)?
                    }
                    ProceduralCurveConstruction::Law(embedded) => {
                        emit_law_curve(out, i, embedded, format, solved_domain)?
                    }
                    ProceduralCurveConstruction::Compound(
                        crate::nurbs::proc_curve::CompoundDefinition {
                            parameters,
                            components,
                        },
                    ) => {
                        let components = components
                            .into_iter()
                            .enumerate()
                            .map(
                                |(component, curve)| -> Result<_, cadmpeg_core::CodecError> {
                                    Ok({
                                        let id = brep_id!(
                                            format,
                                            CurveId,
                                            "procedural_curve",
                                            brep_key!(i, ":component:", component)
                                        );
                                        out.curves.push(Curve {
                                            parameter_range: None,
                                            id: id.clone(),
                                            geometry: CurveGeometry::Solved(
                                                SolvedCurveGeometry::Nurbs(curve.component),
                                            ),
                                            source_object: None,
                                        });
                                        cadmpeg_ir::geometry::procedural_curves::CompoundComponent {
                                            parameter: curve.parameter,
                                            component: id,
                                        }
                                    })
                                },
                            )
                            .collect::<Result<Vec<_>, _>>()?;
                        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Compound(
                            cadmpeg_ir::geometry::procedural_curves::CompoundCurveConstruction::try_new(
                                parameters, components, None,
                            )?,
                        )
                    }
                    ProceduralCurveConstruction::Exact => {
                        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Exact { cache: None }
                    }
                    ProceduralCurveConstruction::Helix(helix) => {
                        helix_axis_assumed = helix.stores_zero_axis();
                        helix.into_definition()?
                    }
                    ProceduralCurveConstruction::Unknown(native_kind) => {
                        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Unknown {
                            native_kind: Some(native_kind),
                            record: None,
                            cache: None,
                        }
                    }
                })
            })();
            definition.and_then(|mut definition| {
                // The pcurves follow each reversal of the cache.
                if cache_reversed {
                    let _unreversed = definition.reverse_support_contexts();
                }
                // A construction that owns a revision-gated cache form states
                // the tolerance inside it; the native legacy value is that same
                // tolerance and is not written a second time.
                if !definition.owns_revision_cache() {
                    if let Some(tolerance) = cache_fit_tolerance {
                        let cache =
                            cadmpeg_ir::geometry::legacy_cache::LegacyCache::try_new(tolerance)
                                .map_err(|_| "invalid procedural curve cache tolerance")?;
                        definition
                            .set_legacy_cache(cache)
                            .map_err(|_| "invalid procedural curve cache tolerance")?;
                    }
                }
                Ok(ProceduralCurve::new(
                    brep_id!(format, ProceduralCurveId, "procedural_curve", i),
                    definition,
                ))
            })
        }
        Some(super::ProceduralCurveSource::Cacheless(definition)) => Ok(ProceduralCurve::new(
            brep_id!(format, ProceduralCurveId, "procedural_curve", i),
            *definition,
        )),
        None => return Ok((out_idx, false)),
    };
    let mut emitted_proc = false;
    match procedural {
        Ok(procedural) => {
            out.stats.helix_axes_assumed += usize::from(helix_axis_assumed);
            out.procedural_curves.push((curve_id, procedural));
            emitted_proc = true;
        }
        Err(CarrierCurveError::Resource(error)) => return Err(error),
        Err(CarrierCurveError::Invalid(cause)) => {
            out.surfaces.truncate(surface_start);
            out.curves.truncate(curve_start);
            count_kind(&mut out.stats.procedural_curve_kinds, cause);
        }
    }
    Ok((out_idx, emitted_proc))
}

fn emit_surface_curve_layout<F>(
    out: &mut AsmBrep,
    i: i64,
    format: IdFormat,
    layout: crate::nurbs::proc_curve::EmbeddedSurfaceCurveLayout<F>,
    solved_domain: Option<[f64; 2]>,
) -> Result<
    (
        cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext,
        Option<cadmpeg_ir::geometry::surface_curves::SurfaceCurveCacheFirst<F>>,
    ),
    CarrierCurveError,
> {
    use crate::nurbs::proc_curve::EmbeddedSurfaceCurveLayout;
    let (embedded, tail) = match layout {
        EmbeddedSurfaceCurveLayout::ContextFirst(context) => (context, None),
        EmbeddedSurfaceCurveLayout::CacheFirst { context, flags } => {
            let (context, form) = context
                .into_intersection(solved_domain.ok_or("missing procedural curve cache domain")?);
            let curve_tail = cadmpeg_ir::geometry::surface_curves::SurfaceCurveTail::try_new(
                form.extension,
                form.revision,
                form.cache,
                form.support_bounds,
                form.solved_range,
            )?;
            (
                context,
                Some(
                    cadmpeg_ir::geometry::surface_curves::SurfaceCurveCacheFirst {
                        form: curve_tail,
                        flags,
                    },
                ),
            )
        }
    };
    let [first, second] = embedded.surfaces;
    let mut emit_support =
        |side, slot: crate::nurbs::proc_curve::SupportSlot| -> Result<_, CarrierCurveError> {
            let Some(geometry) = slot.into_surface() else {
                return Ok(None);
            };
            let id = brep_id!(
                format,
                SurfaceId,
                "procedural_curve",
                brep_key!(i, ":support", side)
            );
            out.surfaces.push(Surface {
                id: id.clone(),
                geometry,
                source_object: None,
            });
            Ok(Some(id))
        };
    let surfaces = [emit_support(0, first)?, emit_support(1, second)?];
    let pcurves = embedded.pcurves.map(|pcurve| {
        pcurve.map(|nurbs| {
            cadmpeg_ir::geometry::procedural_curves::SupportPcurve::from(PcurveGeometry::Nurbs {
                nurbs,
            })
        })
    });
    let context = cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
        into_support_sides(surfaces, pcurves),
        embedded.parameter_range,
        embedded.discontinuities,
    )?;
    Ok((context, tail))
}

fn emit_surface_curve_family(
    out: &mut AsmBrep,
    i: i64,
    format: IdFormat,
    family: crate::nurbs::proc_curve::EmbeddedSurfaceCurve,
    solved_domain: Option<[f64; 2]>,
) -> Result<cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily, CarrierCurveError> {
    use crate::nurbs::proc_curve::EmbeddedSurfaceCurve;
    Ok(match family {
        EmbeddedSurfaceCurve::Blend(layout) => {
            let (context, tail) = emit_surface_curve_layout(out, i, format, layout, solved_domain)?;
            cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily::Blend { context, tail }
        }
        EmbeddedSurfaceCurve::SurfaceConstrained(layout) => {
            let (context, tail) = emit_surface_curve_layout(out, i, format, layout, solved_domain)?;
            cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily::SurfaceConstrained {
                context,
                tail,
            }
        }
        EmbeddedSurfaceCurve::Parametric(layout) => {
            let (context, tail) = emit_surface_curve_layout(out, i, format, layout, solved_domain)?;
            cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily::Parametric { context, tail }
        }
        EmbeddedSurfaceCurve::Skin(layout) => {
            let (context, tail) = emit_surface_curve_layout(out, i, format, layout, solved_domain)?;
            cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily::Skin { context, tail }
        }
    })
}

fn emit_silhouette_curve(
    out: &mut AsmBrep,
    i: i64,
    embedded: EmbeddedSilhouette,
    format: IdFormat,
) -> Result<cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition, CarrierCurveError> {
    let [first, second] = embedded.surfaces;
    let mut emit_support = |side, geometry| -> Result<_, CarrierCurveError> {
        let id = brep_id!(
            format,
            SurfaceId,
            "procedural_curve",
            brep_key!(i, ":support", side)
        );
        out.surfaces.push(Surface {
            id: id.clone(),
            geometry,
            source_object: None,
        });
        Ok(Some(id))
    };
    let support_ids = [emit_support(0, first)?, emit_support(1, second)?];
    let pcurves = embedded.pcurves.map(|pcurve| {
        Some(
            cadmpeg_ir::geometry::procedural_curves::SupportPcurve::from(PcurveGeometry::Nurbs {
                nurbs: pcurve,
            }),
        )
    });
    let cast_surface = brep_id!(
        format,
        SurfaceId,
        "procedural_curve",
        brep_key!(i, ":cast_surface")
    );
    out.surfaces.push(Surface {
        id: cast_surface.clone(),
        geometry: embedded.cast_surface,
        source_object: None,
    });
    Ok(
        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Silhouette(
            cadmpeg_ir::geometry::curve_payloads::SilhouetteCurveConstruction::from_unit_direction(
                cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
                    into_support_sides(support_ids, pcurves),
                    embedded.parameter_range,
                    embedded.discontinuities,
                )?,
                embedded.silhouette,
                cast_surface,
                embedded.light_direction,
            ),
        ),
    )
}

fn emit_surface_offset_curve(
    out: &mut AsmBrep,
    i: i64,
    embedded: EmbeddedSurfaceOffset,
    format: IdFormat,
    solved_domain: Option<[f64; 2]>,
) -> Result<cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition, CarrierCurveError> {
    let (context, discontinuity_flag, base_endpoints, cache_first) = match embedded.layout {
        EmbeddedSurfaceOffsetLayout::ContextFirst {
            context,
            discontinuity_flag,
        } => (*context, discontinuity_flag, [None; 2], None),
        EmbeddedSurfaceOffsetLayout::CacheFirst {
            context,
            base_endpoints,
        } => {
            let (context, form) = context
                .into_intersection(solved_domain.ok_or("missing procedural curve cache domain")?);
            (context, false, base_endpoints, Some(form))
        }
    };
    let [first, second] = context.surfaces;
    let mut emit_support =
        |side, slot: crate::nurbs::proc_curve::SupportSlot| -> Result<_, CarrierCurveError> {
            let Some(geometry) = slot.into_surface() else {
                return Ok(None);
            };
            let id = brep_id!(
                format,
                SurfaceId,
                "procedural_curve",
                brep_key!(i, ":support", side)
            );
            out.surfaces.push(Surface {
                id: id.clone(),
                geometry,
                source_object: None,
            });
            Ok(Some(id))
        };
    let support_ids = [emit_support(0, first)?, emit_support(1, second)?];
    let pcurves = context.pcurves.map(|pcurve| {
        pcurve.map(|nurbs| {
            cadmpeg_ir::geometry::procedural_curves::SupportPcurve::from(PcurveGeometry::Nurbs {
                nurbs,
            })
        })
    });
    let base = brep_id!(format, CurveId, "procedural_curve", brep_key!(i, ":base"));
    out.curves.push(Curve {
        parameter_range: None,
        id: base.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(embedded.base)),
        source_object: None,
    });
    Ok(
        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::SurfaceOffset(
            cadmpeg_ir::geometry::curve_payloads::SurfaceOffsetCurveConstruction::try_new(
                cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
                    into_support_sides(support_ids, pcurves),
                    context.parameter_range,
                    context.discontinuities,
                )?,
                discontinuity_flag,
                [embedded.base_u_range, embedded.base_v_range],
                (base, embedded.base_range, base_endpoints),
                cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(cache_first),
                embedded.distance,
                [embedded.shift, embedded.scale],
            )
            .map_err(|_| "surface-offset fields are not finite and ordered")?,
        ),
    )
}

fn emit_spring_surface(
    out: &mut AsmBrep,
    i: i64,
    format: IdFormat,
    side: usize,
    geometry: SurfaceGeometry,
) -> SurfaceId {
    let id = brep_id!(
        format,
        SurfaceId,
        "procedural_curve",
        brep_key!(i, ":support", side)
    );
    out.surfaces.push(Surface {
        id: id.clone(),
        geometry,
        source_object: None,
    });
    id
}

fn emit_spring_support(
    out: &mut AsmBrep,
    i: i64,
    format: IdFormat,
    side: usize,
    support: EmbeddedSpringSupport,
) -> cadmpeg_ir::geometry::surface_curves::SpringSupport {
    match support {
        EmbeddedSpringSupport::Surface(geometry) => {
            cadmpeg_ir::geometry::surface_curves::SpringSupport::Surface(emit_spring_surface(
                out, i, format, side, geometry,
            ))
        }
        EmbeddedSpringSupport::Ranges(ranges) => {
            cadmpeg_ir::geometry::surface_curves::SpringSupport::Ranges(ranges)
        }
    }
}

fn emit_spring_curve(
    out: &mut AsmBrep,
    i: i64,
    embedded: EmbeddedSpring,
    format: IdFormat,
    solved_domain: Option<[f64; 2]>,
) -> Result<cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition, CarrierCurveError> {
    let emit_pcurve = |nurbs| PcurveGeometry::Nurbs { nurbs };
    let layout = match embedded.layout {
        EmbeddedSpringLayout::ContextFirst {
            supports,
            first_pcurve,
            second_pcurve,
            parameter_range,
            discontinuities,
            discontinuity_flag,
        } => {
            let [first_support, second_support] = *supports;
            cadmpeg_ir::geometry::surface_curves::SpringLayout::ContextFirst {
                supports: [
                    emit_spring_support(out, i, format, 0, first_support),
                    emit_spring_support(out, i, format, 1, second_support),
                ],
                first_pcurve: Box::new(match *first_pcurve {
                    EmbeddedSpringPcurve::Pcurve(pcurve) => {
                        cadmpeg_ir::geometry::surface_curves::SpringPcurve::Pcurve(emit_pcurve(
                            pcurve,
                        ))
                    }
                    EmbeddedSpringPcurve::Range(range) => {
                        cadmpeg_ir::geometry::surface_curves::SpringPcurve::Range(range)
                    }
                }),
                second_pcurve: second_pcurve.map(emit_pcurve),
                parameter_range,
                discontinuities,
                discontinuity_flag,
                cache: None,
            }
        }
        EmbeddedSpringLayout::CacheFirst { context } => {
            let (context, form) = (*context)
                .into_intersection(solved_domain.ok_or("missing procedural curve cache domain")?);
            let [first_surface, second_surface] = context
                .surfaces
                .map(crate::nurbs::proc_curve::SupportSlot::into_surface);
            let [first_pcurve, second_pcurve] = context.pcurves;
            cadmpeg_ir::geometry::surface_curves::SpringLayout::CacheFirst {
                context:
                    cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
                        [
                            cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide {
                                surface: first_surface
                                    .map(|surface| emit_spring_surface(out, i, format, 0, surface)),
                                pcurve: first_pcurve.map(emit_pcurve).map(Into::into),
                            },
                            cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide {
                                surface: second_surface
                                    .map(|surface| emit_spring_surface(out, i, format, 1, surface)),
                                pcurve: second_pcurve.map(emit_pcurve).map(Into::into),
                            },
                        ],
                        context.parameter_range,
                        context.discontinuities,
                    )?,
                form,
            }
        }
    };
    Ok(
        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Spring(
            cadmpeg_ir::geometry::curve_payloads::SpringCurvePayload::try_new(
                layout,
                embedded.direction,
            )
            .map_err(|_| "spring context, null-support ranges, or cache-first form are invalid")?,
        ),
    )
}

fn emit_projection_curve(
    out: &mut AsmBrep,
    i: i64,
    embedded: EmbeddedProjection,
    format: IdFormat,
) -> Result<cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition, CarrierCurveError> {
    let [first, second] = embedded.surfaces;
    let mut emit_support = |side, geometry| -> Result<_, CarrierCurveError> {
        let id = brep_id!(
            format,
            SurfaceId,
            "procedural_curve",
            brep_key!(i, ":support", side)
        );
        out.surfaces.push(Surface {
            id: id.clone(),
            geometry,
            source_object: None,
        });
        Ok(Some(id))
    };
    let surfaces = [emit_support(0, first)?, emit_support(1, second)?];
    let pcurves = embedded.pcurves.map(|pcurve| {
        Some(
            cadmpeg_ir::geometry::procedural_curves::SupportPcurve::from(PcurveGeometry::Nurbs {
                nurbs: pcurve,
            }),
        )
    });
    let source = brep_id!(format, CurveId, "procedural_curve", brep_key!(i, ":source"));
    out.curves.push(Curve {
        parameter_range: None,
        id: source.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(embedded.source)),
        source_object: None,
    });
    Ok(
        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Projection(
            cadmpeg_ir::geometry::curve_payloads::ProjectionCurvePayload::try_new(
                cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
                    into_support_sides(surfaces, pcurves),
                    embedded.parameter_range,
                    embedded.discontinuities,
                )?,
                embedded.discontinuity_flag,
                source,
                embedded.tail,
            )
            .map_err(|_| "projection fields are not finite and ordered")?,
        ),
    )
}

fn emit_law_curve(
    out: &mut AsmBrep,
    i: i64,
    embedded: EmbeddedLawCurve,
    format: IdFormat,
    solved_domain: Option<[f64; 2]>,
) -> Result<cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition, CarrierCurveError> {
    let prefix = brep_key!(i, ":law");
    let scope = LawExpressionScope::Curve(&prefix);
    let (parameter_range, version) = match embedded.layout {
        EmbeddedLawCurveLayout::Legacy(range) => (range, None),
        EmbeddedLawCurveLayout::Version {
            stamp,
            post_enum,
            parameter_range,
        } => {
            let domain = solved_domain.ok_or("missing procedural curve cache domain")?;
            (
                std::array::from_fn(|index| parameter_range[index].unwrap_or(domain[index])),
                Some(
                    cadmpeg_ir::geometry::intersection_curves::LawCurveVersionForm::try_new(
                        stamp,
                        post_enum,
                        parameter_range,
                    )?,
                ),
            )
        }
    };
    let [first, second] = embedded.surfaces;
    let mut emit_support =
        |side, slot: crate::nurbs::proc_curve::SupportSlot| -> Result<_, CarrierCurveError> {
            let Some(geometry) = slot.into_surface() else {
                return Ok(None);
            };
            let id = brep_id!(
                format,
                SurfaceId,
                "procedural_curve",
                brep_key!(i, ":support", side)
            );
            out.surfaces.push(Surface {
                id: id.clone(),
                geometry,
                source_object: None,
            });
            Ok(Some(id))
        };
    let surfaces = [emit_support(0, first)?, emit_support(1, second)?];
    let pcurves = embedded.pcurves.map(|pcurve| {
        pcurve.map(|nurbs| {
            cadmpeg_ir::geometry::procedural_curves::SupportPcurve::from(PcurveGeometry::Nurbs {
                nurbs,
            })
        })
    });
    let mut map_formula =
        |path: cadmpeg_ir::ids::IdentityKey,
         formula: EmbeddedLawFormula|
         -> Result<cadmpeg_ir::geometry::laws::FiniteLawFormula, CarrierCurveError> {
            let mapped = map_law_formula(formula, |index, expression| {
                let path_copy = path.clone();
                map_law_expression(
                    &mut *out,
                    format,
                    scope,
                    brep_key!(path_copy, ":", index),
                    expression,
                )
            })?;
            cadmpeg_ir::geometry::laws::FiniteLawFormula::try_new(mapped)
                .map_err(CarrierCurveError::from)
        };
    Ok(
        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Law {
            context: cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
                into_support_sides(surfaces, pcurves),
                parameter_range,
                embedded.discontinuities,
            )?,
            version,
            extension: embedded.extension,
            primary: map_formula(cadmpeg_ir::identity_key!("primary"), embedded.primary)?,
            additional: embedded
                .additional
                .into_iter()
                .enumerate()
                .map(|(index, formula)| map_formula(brep_key!("additional:", index), formula))
                .collect::<Result<Vec<_>, _>>()?,
            cache: None,
        },
    )
}

/// Pass 3: emit surface and curve carriers in `RecordTable` order for
/// deterministic output. Returns per-record `out.surfaces` positions for O(1)
/// loopless face carrier lookup.
pub(super) fn emit_carrier_records_dense(
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    carriers: &mut Carriers,
    reach: &mut ReachableBits,
    id_cache: &mut IdCache,
    format: IdFormat,
) -> Result<Vec<u32>, cadmpeg_core::CodecError> {
    const CARRIER_MASK: u32 = R_SURFACE | R_UNKNOWN_SURFACE | R_CURVE;
    let mut surface_out_idx = vec![NONE_POS; view.indices.len()];
    for (pos, raw) in records.iter().enumerate() {
        let canon = view.canon_pos(pos);
        let bits = reach.bits(canon);
        if (bits & CARRIER_MASK) == 0 {
            continue;
        }
        let r = raw.as_ref();
        out.mark(super::units::Pass::Carriers, r.index);
        let i = view.indices[pos];
        if (bits & R_SURFACE) != 0 {
            let surface_id = <SurfaceId>::from(id_cache.for_pos(canon, i));
            let (out_idx, emitted_proc) = emit_carrier_surface_dense(
                out,
                r,
                i,
                surface_id,
                carriers,
                &reach.cached_unknown_procedural_surfaces,
                format,
            )?;
            if let Some(idx) = out_idx {
                surface_out_idx[canon] = idx;
                reach.insert(canon, R_EMITTED_ENTITY);
            }
            if emitted_proc {
                reach.insert(canon, R_EMITTED_PROC_SURF);
            }
        } else if (bits & R_UNKNOWN_SURFACE) != 0 {
            let out_idx = u32::try_from(out.surfaces.len()).ok();
            out.surfaces.push(Surface {
                id: SurfaceId::from(id_cache.for_pos(canon, i)),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: Some(unknown_record_id(r, format)?),
                }),
                source_object: None,
            });
            if let Some(idx) = out_idx {
                surface_out_idx[canon] = idx;
            }
            reach.insert(canon, R_EMITTED_ENTITY);
        } else if (bits & R_CURVE) != 0 {
            let curve_id = <CurveId>::from(id_cache.for_pos(canon, i));
            let has_reversed = (bits & R_CURVE_REVERSED_USE) != 0;
            let has_forward = (bits & R_CURVE_FORWARD_USE) != 0;
            let (out_idx, emitted_proc) = emit_carrier_curve_dense(
                out,
                i,
                curve_id,
                carriers,
                has_reversed,
                has_forward,
                format,
            )?;
            if let Some(idx) = out_idx {
                surface_out_idx[canon] = idx;
                reach.insert(canon, R_EMITTED_ENTITY);
            }
            if emitted_proc {
                reach.insert(canon, R_EMITTED_PROC_CURVE);
            }
        }
    }
    Ok(surface_out_idx)
}

/// Emit reachable pcurve carriers with their wrapper and fit-tolerance tails.
pub(super) fn emit_pcurves_dense(
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    carriers: &mut Carriers,
    reach: &mut ReachableBits,
    id_cache: &mut IdCache,
) -> Result<(), cadmpeg_core::CodecError> {
    let Carriers { pcurve_geo, .. } = &mut *carriers;
    for (pos, raw) in records.iter().enumerate() {
        let canon = view.canon_pos(pos);
        if !reach.has(canon, R_PCURVE) {
            continue;
        }
        let r = raw.as_ref();
        out.mark(super::units::Pass::Pcurves, r.index);
        let i = view.indices[pos];
        if let Some(geometry) = pcurve_geo.remove(&super::PcurveRecordIndex(i)) {
            if let Some(intcurve_ref) = view.ref_at(pos, r, 4) {
                if let Some(ic_pos) = view.pos_of(intcurve_ref) {
                    reach.insert(ic_pos, R_PCURVE_INTCURVE);
                }
            }
            let wrapper_reversed = match view.chunk(pos, r, 4) {
                Some(Token::True) if matches!(view.chunk(pos, r, 3), Some(Token::Long(0))) => {
                    Some(true)
                }
                Some(Token::False) if matches!(view.chunk(pos, r, 3), Some(Token::Long(0))) => {
                    Some(false)
                }
                _ => None,
            };
            let native_tail_flags = pcurve_inline_tail_flags(r);
            let uv_offset = pcurve_uv_offset(r);
            let fit_tolerance = match (view.chunk(pos, r, 3), view.chunk(pos, r, 4)) {
                (Some(Token::Long(0)), Some(Token::True | Token::False)) => {
                    nurbs::toks::payload_subtype_toks(r, 5, "exp_par_cur")
                        .or_else(|| nurbs::toks::payload_subtype_toks(r, 5, "exppc"))
                        .and_then(nurbs::pcurve::pcurve_fit_tolerance)
                }
                _ => None,
            };
            let uv_offset = uv_offset
                .map(|offset| {
                    cadmpeg_ir::units::FiniteVector::new(offset)
                        .ok_or(PcurveMetadata::NON_FINITE_UV_OFFSET)
                })
                .transpose()
                .map_err(cadmpeg_core::CodecError::malformed)?;
            let fit_tolerance = fit_tolerance
                .map(|value| {
                    cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(value)
                        .map_err(|_| PcurveMetadata::INVALID_FIT_TOLERANCE)
                })
                .transpose()
                .map_err(cadmpeg_core::CodecError::malformed)?;
            let metadata = match (
                wrapper_reversed,
                native_tail_flags,
                uv_offset,
                fit_tolerance,
            ) {
                (
                    Some(wrapper_reversed),
                    Some(native_tail_flags),
                    Some(uv_offset),
                    Some(fit_tolerance),
                ) => PcurveMetadata::AsmInline {
                    form: PcurveInlineForm::new(
                        wrapper_reversed,
                        native_tail_flags,
                        uv_offset,
                        fit_tolerance,
                    ),
                },
                (wrapper_reversed, _, uv_offset, fit_tolerance) => {
                    let mut form = cadmpeg_ir::geometry::pcurve::PcurveGeneralForm::new(
                        wrapper_reversed,
                        None,
                        fit_tolerance,
                    );
                    form.uv_offset = uv_offset;
                    PcurveMetadata::General { form }
                }
            };
            out.pcurves.push(Pcurve {
                id: <PcurveId>::from(id_cache.for_pos(canon, i)),
                geometry,
                metadata,
            });
            reach.insert(canon, R_EMITTED_ENTITY);
        }
    }

    Ok(())
}

const PARALLEL_EMIT_MIN: usize = 1024;

fn emit_point_row(
    out: &mut AsmBrep,
    pos: usize,
    canon: usize,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    id_cache: &IdCache,
) -> Result<(), cadmpeg_core::CodecError> {
    let r = records[pos].as_ref();
    out.mark(super::units::Pass::Points, r.index);
    let c = collect_carrier(r);
    if let Some(p) = c.first_position() {
        let position = cadmpeg_ir::units::FinitePoint3::new(scale_point(p))
            .ok_or(Point::NON_FINITE_POSITION)
            .map_err(cadmpeg_core::CodecError::malformed)?;
        out.points.push(Point::new(
            <PointId>::from(id_cache.for_pos_ro(canon, view.indices[pos])),
            position,
            None,
        ));
    }
    Ok(())
}

/// Emit reachable point carriers, scaled to millimetres.
pub(super) fn emit_points_dense(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record> + Sync],
    view: &RecordTableView,
    reach: &mut ReachableBits,
    id_cache: &IdCache,
    workers: usize,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut positions = Vec::new();
    for pos in 0..records.len() {
        if view.kinds[pos] != RecordKind::Point {
            continue;
        }
        let canon = view.canon_pos(pos);
        if reach.has(canon, R_POINT) {
            positions.push((pos, canon));
        }
    }
    if workers > 1
        && positions.len() >= PARALLEL_EMIT_MIN
        && cadmpeg_core::parallelism::available_helpers() >= 1
    {
        let need_order = out.order.is_some();
        let chunks = positions
            .chunks(positions.len().div_ceil(workers))
            .collect::<Vec<_>>();
        let forks = ctx.fork_each(workers, &chunks, |_local, chunk| {
            let mut local_out = AsmBrep {
                order: need_order.then(Box::default),
                ..AsmBrep::default()
            };
            local_out.points.reserve(chunk.len());
            let mut marked = Vec::with_capacity(chunk.len());
            for &(pos, canon) in *chunk {
                let before = local_out.points.len();
                emit_point_row(&mut local_out, pos, canon, records, view, id_cache).ok()?;
                if local_out.points.len() > before {
                    marked.push(canon);
                }
            }
            Some((local_out, marked))
        });
        if forks.len() == chunks.len() {
            out.flush_order();
            for fork in forks {
                let (local_out, marked) = fork.value;
                out.append_chunk_brep(local_out);
                for canon in marked {
                    reach.insert(canon, R_EMITTED_ENTITY);
                }
            }
            return Ok(());
        }
    }
    for (pos, canon) in positions {
        let before = out.points.len();
        emit_point_row(out, pos, canon, records, view, id_cache)?;
        if out.points.len() > before {
            reach.insert(canon, R_EMITTED_ENTITY);
        }
    }
    Ok(())
}

/// The evaluated tolerant-vertex slot, in the normalized record grammar.
pub(super) fn evaluated_vertex_tolerance(record: &Record) -> Option<f64> {
    if record.head() != "tvertex" {
        return None;
    }
    let slot = if matches!(record.chunk(4), Some(Token::Long(_))) {
        8
    } else {
        5
    };
    double_at(record, slot)
}

fn invalid_vertex_tolerance(record: &Record) -> bool {
    evaluated_vertex_tolerance(record).is_some_and(|value| {
        value != -1.0 && cadmpeg_ir::scalar::PositiveLength::new(value * LEN_TO_MM).is_none()
    })
}

#[derive(Clone, Copy)]
struct EmitReadEnv<'a> {
    view: &'a RecordTableView,
    reach: &'a ReachableBits,
    id_cache: &'a IdCache,
    format: IdFormat,
}

fn emit_vertex_row(
    out: &mut AsmBrep,
    (pos, canon): (usize, usize),
    records: &[impl AsRef<Record>],
    env: EmitReadEnv<'_>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let EmitReadEnv {
        view,
        reach,
        id_cache,
        format,
    } = env;
    let kind = view.kinds[pos];
    let r = records[pos].as_ref();
    out.mark(super::units::Pass::Vertices, r.index);
    let i = view.indices[pos];
    let Some(pi) = vertex_point_ref(r) else {
        return Ok(false);
    };
    if !reach.has_index(view, pi, R_POINT) {
        return Ok(false);
    }
    let vertex_id = <VertexId>::from(id_cache.for_pos_ro(canon, i));
    out.vertices.push(Vertex {
        id: vertex_id.clone(),
        point: <PointId>::from(id_cache.for_index_ro(&view.lookup, pi)),
        tolerance: evaluated_vertex_tolerance(r)
            .and_then(|value| cadmpeg_ir::scalar::PositiveLength::new(value * LEN_TO_MM)),
    });
    if kind == RecordKind::TVertex && !invalid_vertex_tolerance(r) {
        if let (Some(Token::Double(first)), Some(Token::Double(second))) =
            (view.chunk(pos, r, 6), view.chunk(pos, r, 7))
        {
            let [Some(first), Some(second)] =
                [*first, *second].map(cadmpeg_ir::scalar::FiniteReal::new)
            else {
                return Err(cadmpeg_core::CodecError::malformed(
                    "vertex leading tolerance must be finite",
                ));
            };
            if reach.neutral {
                return Ok(true);
            }
            out.tolerant_vertex_tails.push(TolerantVertexTail {
                source_namespace: crate::brep::records::identity::NativeRecordNamespace::new(
                    format,
                ),
                vertex: vertex_id.clone(),
                record_index: u32::try_from(r.index).map_err(|_| {
                    cadmpeg_core::CodecError::malformed(
                        "ASM native record index exceeds the u32 range",
                    )
                })?,
                leading_tolerances: [first, second],
                evaluated_slot: {
                    let trailing = match view.chunk(pos, r, 9) {
                        Some(Token::Long(value)) => Some(*value),
                        _ => None,
                    };
                    match view.chunk(pos, r, 8) {
                        Some(Token::Double(value)) if *value < 0.0 => {
                            EvaluatedToleranceSlot::Unset { trailing }
                        }
                        Some(Token::Double(_)) => EvaluatedToleranceSlot::Evaluated { trailing },
                        _ => EvaluatedToleranceSlot::Absent {},
                    }
                },
            });
        }
    }
    if reach.neutral {
        return Ok(true);
    }
    if let (Some(owning_edge), Some(endpoint_index)) = (
        view.ref_at(pos, r, 3).filter(|&owner| {
            view.pos_of(owner)
                .is_some_and(|ep| view.kinds[ep].is_edge())
        }),
        match view.chunk(pos, r, 4) {
            Some(Token::Long(0)) => Some(EndpointSlot::Start),
            Some(Token::Long(1)) => Some(EndpointSlot::End),
            _ => None,
        },
    ) {
        out.vertex_ownerships.push(VertexOwnership {
            source_namespace: crate::brep::records::identity::NativeRecordNamespace::new(format),
            vertex: vertex_id,
            record_index: u32::try_from(r.index).map_err(|_| {
                cadmpeg_core::CodecError::malformed("ASM native record index exceeds the u32 range")
            })?,
            owning_edge: <EdgeId>::from(id_cache.for_index_ro(&view.lookup, owning_edge)),
            endpoint_index,
        });
    }
    Ok(true)
}

/// Emit reachable vertices with their tolerant tails and ownership records.
pub(super) fn emit_vertices_dense(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record> + Sync],
    view: &RecordTableView,
    reach: &mut ReachableBits,
    id_cache: &IdCache,
    (format, workers): (IdFormat, usize),
) -> Result<(), cadmpeg_core::CodecError> {
    let mut positions = Vec::new();
    for pos in 0..records.len() {
        if !view.kinds[pos].is_vertex() {
            continue;
        }
        let canon = view.canon_pos(pos);
        if reach.has(canon, R_VERTEX) {
            positions.push((pos, canon));
        }
    }
    if workers > 1
        && positions.len() >= PARALLEL_EMIT_MIN
        && cadmpeg_core::parallelism::available_helpers() >= 1
    {
        let need_order = out.order.is_some();
        let env = EmitReadEnv {
            view,
            reach,
            id_cache,
            format,
        };
        let chunks = positions
            .chunks(positions.len().div_ceil(workers))
            .collect::<Vec<_>>();
        let forks = ctx.fork_each(workers, &chunks, |_local, chunk| {
            let mut local_out = AsmBrep {
                order: need_order.then(Box::default),
                ..AsmBrep::default()
            };
            local_out.vertices.reserve(chunk.len());
            let mut marked = Vec::with_capacity(chunk.len());
            for &(pos, canon) in *chunk {
                if emit_vertex_row(&mut local_out, (pos, canon), records, env).ok()? {
                    marked.push(canon);
                }
            }
            Some((local_out, marked))
        });
        if forks.len() == chunks.len() {
            out.flush_order();
            for fork in forks {
                let (local_out, marked) = fork.value;
                out.append_chunk_brep(local_out);
                for canon in marked {
                    reach.insert(canon, R_EMITTED_ENTITY);
                }
            }
            return Ok(());
        }
    }
    for (pos, canon) in positions {
        let env = EmitReadEnv {
            view,
            reach,
            id_cache,
            format,
        };
        if emit_vertex_row(out, (pos, canon), records, env)? {
            reach.insert(canon, R_EMITTED_ENTITY);
        }
    }
    Ok(())
}

/// Model-space tolerance following a tolerant edge's optional continuity.
pub(super) fn edge_tolerance(record: &Record) -> Option<f64> {
    if record.head() != "tedge" {
        return None;
    }
    let slot = if matches!(record.chunk(10), Some(Token::Double(_))) {
        10
    } else {
        11
    };
    double_at(record, slot)
}

fn emit_edge_row(
    out: &mut AsmBrep,
    (pos, canon): (usize, usize),
    records: &[impl AsRef<Record>],
    env: EmitReadEnv<'_>,
) -> Result<(bool, bool), cadmpeg_core::CodecError> {
    let EmitReadEnv {
        view,
        reach,
        id_cache,
        format,
    } = env;
    let r = records[pos].as_ref();
    out.mark(super::units::Pass::Edges, r.index);
    let i = view.indices[pos];
    let (Some(start), Some(end)) = (view.ref_at(pos, r, 3), view.ref_at(pos, r, 5)) else {
        return Ok((false, false));
    };
    if !reach.has_index(view, start, R_VERTEX) || !reach.has_index(view, end, R_VERTEX) {
        return Ok((false, false));
    }
    let curve = view
        .ref_at(pos, r, 8)
        .filter(|&c| reach.has_index(view, c, R_CURVE));
    let param_range = match (view.double_at(pos, r, 4), view.double_at(pos, r, 6)) {
        (Some(mut a), Some(mut b)) => {
            if let Some((c_pos, curve_record)) = curve
                .and_then(|c| view.pos_of(c))
                .map(|cp| (cp, records[cp].as_ref()))
            {
                if view.kinds[c_pos] == RecordKind::Ellipse {
                    let sweep = b - a;
                    let full_period =
                        (sweep.abs() - std::f64::consts::TAU).abs() < EPS_EMIT_EMIT_EDGES_E9;
                    if !full_period {
                        a = a.rem_euclid(std::f64::consts::TAU);
                        if std::f64::consts::TAU - a < EPS_EMIT_EMIT_EDGES_E9 {
                            a = 0.0;
                        }
                        b = a + sweep;
                    }
                } else if view.kinds[c_pos] == RecordKind::Straight {
                    let scale = straight_parameter_scale(curve_record);
                    a *= scale * LEN_TO_MM;
                    b *= scale * LEN_TO_MM;
                }
            }
            Some([a, b])
        }
        _ => None,
    };
    let edge_id = EdgeId::from(id_cache.for_pos_ro(canon, i));
    let record_index = u32::try_from(r.index).map_err(|_| {
        cadmpeg_core::CodecError::malformed("ASM native record index exceeds the u32 range")
    })?;
    if let Some(curve_ref) = view.ref_at(pos, r, 8) {
        if curve.is_none() && reach.has_index(view, curve_ref, R_UNDECODED_CARRIER) {
            if let Some(c_pos) = view.pos_of(curve_ref) {
                out.undecoded_procedural_curve_edges
                    .push(super::UndecodedProceduralCurveEdge {
                        edge: edge_id.clone(),
                        record_index,
                        kind: records[c_pos].as_ref().head().to_owned(),
                    });
            }
        } else if curve.is_some() {
            if let Some(&max_residual) = reach.approximated_procedural_curves.get(&curve_ref) {
                out.approximated_procedural_curve_edges.push(
                    super::ApproximatedProceduralCurveEdge {
                        edge: edge_id.clone(),
                        record_index,
                        max_residual,
                    },
                );
            }
        }
    }
    let curve = curve.map(|c| match view.sense_at(pos, r, 9) {
        Sense::Reversed => {
            if let Some(c_pos) = view.pos_of(c) {
                if reach.has(c_pos, R_CURVE_REVERSED_USE) && reach.has(c_pos, R_CURVE_FORWARD_USE) {
                    return brep_id!(format, CurveId, "entity", brep_key!(c, ":reversed"));
                }
            }
            CurveId::from(id_cache.for_index_ro(&view.lookup, c))
        }
        Sense::Forward => CurveId::from(id_cache.for_index_ro(&view.lookup, c)),
    });
    let tolerance = edge_tolerance(r)
        .and_then(|value| cadmpeg_ir::scalar::PositiveLength::new(value * LEN_TO_MM));
    if edge_tolerance(r).is_some() && tolerance.is_none() {
        count_kind(
            &mut out.stats.other_record_kinds,
            "tedge-tolerance-unresolved",
        );
    }
    let tolerant_tail = if tolerance.is_some() {
        match (view.chunk(pos, r, 12), view.chunk(pos, r, 13)) {
            (Some(Token::Long(revision)), trailing)
                if matches!(view.chunk(pos, r, 11), Some(Token::Double(_))) =>
            {
                Some((
                    *revision,
                    match trailing {
                        Some(Token::Long(value)) => Some(*value),
                        _ => None,
                    },
                ))
            }
            _ => None,
        }
    } else {
        None
    };
    let ranged = param_range.is_some();
    out.edges.push(Edge {
        id: edge_id.clone(),
        carrier: cadmpeg_ir::topology::EdgeCarrier::new(curve, param_range)
            .map_err(cadmpeg_core::CodecError::malformed)?,
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            VertexId::from(id_cache.for_index_ro(&view.lookup, start)),
            VertexId::from(id_cache.for_index_ro(&view.lookup, end)),
        )),
        tolerance,
    });
    if reach.neutral {
        return Ok((ranged, true));
    }
    if let Some((entity_revision, trailing_field)) = tolerant_tail {
        out.tolerant_edge_tails.push(TolerantEdgeTail {
            source_namespace: crate::brep::records::identity::NativeRecordNamespace::new(format),
            edge: edge_id.clone(),
            record_index,
            entity_revision,
            trailing_field,
        });
    }
    out.edge_ownerships.push(EdgeOwnership {
        source_namespace: crate::brep::records::identity::NativeRecordNamespace::new(format),
        edge: edge_id.clone(),
        record_index,
        owner_coedge: view
            .ref_at(pos, r, 7)
            .map(|owner| CoedgeId::from(id_cache.for_index_ro(&view.lookup, owner))),
    });
    if let Some(Token::Str(continuity)) = view.chunk(pos, r, 10) {
        out.edge_continuities.push(EdgeContinuity {
            source_namespace: crate::brep::records::identity::NativeRecordNamespace::new(format),
            edge: edge_id,
            record_index,
            sense: view.sense_at(pos, r, 9),
            continuity: continuity.to_owned(),
        });
    }
    Ok((ranged, true))
}

/// Emit reachable edges with parameter ranges, tolerant tails, ownership, and
/// continuity records, folding reversed senses onto the shared carrier.
pub(super) fn emit_edges_dense(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record> + Sync],
    view: &RecordTableView,
    reach: &mut ReachableBits,
    id_cache: &IdCache,
    (format, workers): (IdFormat, usize),
) -> Result<(), cadmpeg_core::CodecError> {
    let mut positions = Vec::new();
    for &pos in &view.edges {
        let canon = view.canon_pos(pos);
        if reach.has(canon, R_EDGE) {
            positions.push((pos, canon));
        }
    }
    if workers > 1
        && positions.len() >= PARALLEL_EMIT_MIN
        && cadmpeg_core::parallelism::available_helpers() >= 1
    {
        let need_order = out.order.is_some();
        let env = EmitReadEnv {
            view,
            reach,
            id_cache,
            format,
        };
        let chunks = positions
            .chunks(positions.len().div_ceil(workers))
            .collect::<Vec<_>>();
        let forks = ctx.fork_each(workers, &chunks, |_local, chunk| {
            let mut local_out = AsmBrep {
                order: need_order.then(Box::default),
                ..AsmBrep::default()
            };
            local_out.edges.reserve(chunk.len());
            let mut marks = Vec::with_capacity(chunk.len());
            for &(pos, canon) in *chunk {
                let (ranged, emitted) =
                    emit_edge_row(&mut local_out, (pos, canon), records, env).ok()?;
                if emitted {
                    marks.push((canon, ranged));
                }
            }
            Some((local_out, marks))
        });
        if forks.len() == chunks.len() {
            out.flush_order();
            for fork in forks {
                let (local_out, marks) = fork.value;
                out.append_chunk_brep(local_out);
                for (canon, ranged) in marks {
                    if ranged {
                        reach.insert(canon, R_RANGED_EDGE);
                    }
                    reach.insert(canon, R_EMITTED_ENTITY);
                }
            }
            return Ok(());
        }
    }
    for (pos, canon) in positions {
        let env = EmitReadEnv {
            view,
            reach,
            id_cache,
            format,
        };
        let (ranged, emitted) = emit_edge_row(out, (pos, canon), records, env)?;
        if ranged {
            reach.insert(canon, R_RANGED_EDGE);
        }
        if emitted {
            reach.insert(canon, R_EMITTED_ENTITY);
        }
    }
    Ok(())
}

fn emit_coedge_row(
    out: &mut AsmBrep,
    (pos, canon): (usize, usize),
    records: &[impl AsRef<Record>],
    decode_inputs: CoedgeDecodeInputs<'_>,
    carriers: &Carriers,
    env: EmitReadEnv<'_>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let EmitReadEnv {
        view,
        reach,
        id_cache,
        format,
    } = env;
    let CoedgeDecodeInputs {
        token_table,
        save_format_major,
    } = decode_inputs;
    let kind = view.kinds[pos];
    let r = records[pos].as_ref();
    out.mark(super::units::Pass::Coedges, r.index);
    let i = view.indices[pos];
    let (Some(next), Some(prev), Some(edge), Some(owner)) = (
        view.ref_at(pos, r, 3),
        view.ref_at(pos, r, 4),
        view.ref_at(pos, r, 6),
        view.ref_at(pos, r, 8),
    ) else {
        return Ok(false);
    };
    if !reach.has_index(view, next, R_COEDGE)
        || !reach.has_index(view, prev, R_COEDGE)
        || !reach.has_index(view, edge, R_EDGE)
        || !reach.has_index(view, owner, R_LOOP)
    {
        return Ok(false);
    }
    let partner = view
        .ref_at(pos, r, 5)
        .filter(|&p| reach.has_index(view, p, R_COEDGE));
    let tolerant = if kind == RecordKind::TCoedge {
        let parameter_start = if matches!(view.chunk(pos, r, 9), Some(Token::Long(_))) {
            11
        } else {
            10
        };
        match (
            view.chunk(pos, r, parameter_start),
            view.chunk(pos, r, parameter_start + 1),
        ) {
            (Some(Token::Double(start)), Some(Token::Double(end))) => {
                let parameter_range = cadmpeg_ir::units::FiniteVector::new([*start, *end])
                    .ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed(format_args!(
                            "tolerant coedge parameter interval must be finite"
                        ))
                    })?;
                let extension = match save_format_major {
                    Some(218..=224) => {
                        tolerant_coedge_extension(r, parameter_start + 2, ExtensionTail::RecordEnd)
                    }
                    Some(major) if major > 224 => {
                        tolerant_coedge_extension(r, parameter_start + 2, ExtensionTail::LongZero)
                    }
                    Some(214 | 216..=217) => match view.chunk(pos, r, parameter_start + 2) {
                        Some(Token::Ref(target)) => Some(TolerantCoedgeExtension::Reference {
                            target: (*target >= 0).then_some(*target),
                        }),
                        None => Some(TolerantCoedgeExtension::None {}),
                        Some(_) => None,
                    },
                    Some(213 | 215) => {
                        count_kind(
                            &mut out.stats.other_record_kinds,
                            super::stats::TCOEDGE_EXTENSION_UNSETTLED,
                        );
                        Some(TolerantCoedgeExtension::None {})
                    }
                    Some(_) => Some(TolerantCoedgeExtension::None {}),
                    None => None,
                };
                // A record whose extension fields are not read keeps its
                // parsed interval and reports the unread tail.
                let row = match extension {
                    Some(extension) => (parameter_range, extension),
                    None => {
                        count_kind(
                            &mut out.stats.other_record_kinds,
                            super::stats::TCOEDGE_EXTENSION_TAIL_UNREAD,
                        );
                        (parameter_range, TolerantCoedgeExtension::None {})
                    }
                };
                Some(row)
            }
            _ => None,
        }
    } else {
        None
    };
    let use_curve = match tolerant.as_ref() {
        Some((
            range,
            TolerantCoedgeExtension::EmbeddedCurve {
                curve_reversed,
                parameter_range,
                ..
            },
        )) => {
            match cadmpeg_ir::topology::ParameterInterval::from_finite_endpoints(
                parameter_range.unwrap_or(*range),
            ) {
                Ok(parameter_range) => {
                    match nurbs::core::curve_cache_resolving_refs(&r.tokens, token_table) {
                        Some(mut curve) => {
                            if *curve_reversed {
                                curve.reverse_parameterization();
                            }
                            let parameter_range = clamp_to_knot_domain(parameter_range, &curve);
                            let curve_id = brep_id!(format, CurveId, "tolerant-coedge-curve", i);
                            out.curves.push(Curve {
                                parameter_range: None,
                                id: curve_id.clone(),
                                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                                source_object: None,
                            });
                            Some(cadmpeg_ir::topology::CoedgeUseCurve {
                                curve: curve_id,
                                parameter_range,
                            })
                        }
                        None => None,
                    }
                }
                Err(_) => {
                    count_kind(
                        &mut out.stats.other_record_kinds,
                        super::stats::INVALID_USE_CURVE_INTERVAL,
                    );
                    None
                }
            }
        }
        _ => None,
    };
    let coedge_id = <CoedgeId>::from(id_cache.for_pos_ro(canon, i));
    out.coedges.push(Coedge {
        id: coedge_id.clone(),
        owner_loop: <LoopId>::from(id_cache.for_index_ro(&view.lookup, owner)),
        edge: <EdgeId>::from(id_cache.for_index_ro(&view.lookup, edge)),
        radial_next: match partner {
            Some(p) => <CoedgeId>::from(id_cache.for_index_ro(&view.lookup, p)),
            None => coedge_id.clone(),
        },
        sense: view.sense_at(pos, r, 7),
        pcurves: coedge_pcurve_ref(r)
            .filter(|&p| reach.has_index(view, p, R_PCURVE))
            .map(|p| {
                Ok::<_, cadmpeg_core::CodecError>(cadmpeg_ir::topology::PcurveUse {
                    pcurve: <PcurveId>::from(id_cache.for_index_ro(&view.lookup, p)),
                    isoparametric: None,
                    parameter_range: (carriers
                        .pcurve_parameter_ranges
                        .get(&super::CoedgeRecordIndex(i))
                        .copied())
                    .map(cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new)
                    .transpose()
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                })
            })
            .transpose()?
            .into_iter()
            .collect::<Vec<_>>(),
        use_curve,
    });
    if reach.neutral {
        return Ok(true);
    }
    if let Some((parameter_range, extension)) = tolerant {
        out.tolerant_coedge_parameters
            .push(TolerantCoedgeParameters {
                source_namespace: crate::brep::records::identity::NativeRecordNamespace::new(
                    format,
                ),
                coedge: coedge_id,
                record_index: u32::try_from(r.index).map_err(|_| {
                    cadmpeg_core::CodecError::malformed(
                        "ASM native record index exceeds the u32 range",
                    )
                })?,
                parameter_range,
                extension,
            });
    }
    Ok(true)
}

/// Emit reachable coedges with pcurve links, tolerant parameters, and any
/// embedded use-curve carrier.
pub(super) fn emit_coedges_dense(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record> + Sync],
    decode_inputs: CoedgeDecodeInputs<'_>,
    carriers: &Carriers,
    state: &mut super::dense::DenseEmit<'_>,
    (format, workers): (IdFormat, usize),
) -> Result<(), cadmpeg_core::CodecError> {
    let super::dense::DenseEmit {
        view,
        reach,
        id_cache,
        ..
    } = state;
    let mut positions = Vec::new();
    for pos in 0..records.len() {
        if !view.kinds[pos].is_coedge() {
            continue;
        }
        let canon = view.canon_pos(pos);
        if reach.has(canon, R_COEDGE) {
            positions.push((pos, canon));
        }
    }
    if workers > 1
        && positions.len() >= PARALLEL_EMIT_MIN
        && cadmpeg_core::parallelism::available_helpers() >= 1
    {
        let need_order = out.order.is_some();
        let env = EmitReadEnv {
            view,
            reach,
            id_cache,
            format,
        };
        let chunks = positions
            .chunks(positions.len().div_ceil(workers))
            .collect::<Vec<_>>();
        let forks = ctx.fork_each(workers, &chunks, |_local, chunk| {
            let mut local_out = AsmBrep {
                order: need_order.then(Box::default),
                ..AsmBrep::default()
            };
            local_out.coedges.reserve(chunk.len());
            let mut marked = Vec::with_capacity(chunk.len());
            for &(pos, canon) in *chunk {
                if emit_coedge_row(
                    &mut local_out,
                    (pos, canon),
                    records,
                    decode_inputs,
                    carriers,
                    env,
                )
                .ok()?
                {
                    marked.push(canon);
                }
            }
            Some((local_out, marked))
        });
        if forks.len() == chunks.len() {
            out.flush_order();
            for fork in forks {
                let (local_out, marked) = fork.value;
                out.append_chunk_brep(local_out);
                for canon in marked {
                    reach.insert(canon, R_EMITTED_ENTITY);
                }
            }
            return Ok(());
        }
    }
    for (pos, canon) in positions {
        let env = EmitReadEnv {
            view,
            reach,
            id_cache,
            format,
        };
        if emit_coedge_row(out, (pos, canon), records, decode_inputs, carriers, env)? {
            reach.insert(canon, R_EMITTED_ENTITY);
        }
    }
    Ok(())
}

/// Emit reachable loops with their coedge rings filtered to kept coedges.
pub(super) fn emit_loops_dense(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record> + Sync],
    state: &mut super::dense::DenseEmit<'_>,
    workers: usize,
) {
    let super::dense::DenseEmit {
        view,
        reach,
        visited,
        id_cache,
    } = state;
    let mut positions = Vec::new();
    for pos in 0..records.len() {
        if view.kinds[pos] != RecordKind::Loop {
            continue;
        }
        let canon = view.canon_pos(pos);
        if reach.has(canon, R_LOOP) {
            positions.push((pos, canon));
        }
    }
    if workers > 1
        && positions.len() >= PARALLEL_EMIT_MIN
        && cadmpeg_core::parallelism::available_helpers() >= 1
    {
        let need_order = out.order.is_some();
        let reach_ro: &ReachableBits = reach;
        let id_ro: &IdCache = id_cache;
        let chunks = positions
            .chunks(positions.len().div_ceil(workers))
            .collect::<Vec<_>>();
        let forks = ctx.fork_each(workers, &chunks, |_local, chunk| {
            let mut local_out = AsmBrep {
                order: need_order.then(Box::default),
                ..AsmBrep::default()
            };
            local_out.loops.reserve(chunk.len());
            let mut marked = Vec::with_capacity(chunk.len());
            for &(pos, canon) in *chunk {
                let r = records[pos].as_ref();
                local_out.mark(super::units::Pass::Loops, r.index);
                let Some(owner) = view.ref_at(pos, r, 5) else {
                    continue;
                };
                let coedges = ring_coedges_dense_ro(pos, r, records, view, reach_ro, id_ro);
                let Ok(ring) = cadmpeg_ir::topology::LoopRing::new(coedges, Vec::new()) else {
                    continue;
                };
                local_out.loops.push(Loop {
                    id: <LoopId>::from(id_ro.for_pos_ro(canon, view.indices[pos])),
                    face: <FaceId>::from(id_ro.for_index_ro(&view.lookup, owner)),
                    boundary: cadmpeg_ir::topology::LoopBoundary::Ring(ring),
                });
                marked.push(canon);
            }
            Some((local_out, marked))
        });
        if forks.len() == chunks.len() {
            out.flush_order();
            for fork in forks {
                let (local_out, marked) = fork.value;
                out.append_chunk_brep(local_out);
                for canon in marked {
                    reach.insert(canon, R_EMITTED_ENTITY);
                }
            }
            return;
        }
    }
    for (pos, canon) in positions {
        let r = records[pos].as_ref();
        out.mark(super::units::Pass::Loops, r.index);
        let Some(owner) = view.ref_at(pos, r, 5) else {
            continue;
        };
        let coedges = ring_coedges_dense(pos, r, records, view, reach, visited, id_cache);
        let Ok(ring) = cadmpeg_ir::topology::LoopRing::new(coedges, Vec::new()) else {
            continue;
        };
        out.loops.push(Loop {
            id: <LoopId>::from(id_cache.for_pos(canon, view.indices[pos])),
            face: <FaceId>::from(id_cache.for_index(&view.lookup, owner)),
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(ring),
        });
        reach.insert(canon, R_EMITTED_ENTITY);
    }
}

#[derive(Clone, Copy)]
struct FaceEmitRefs<'a> {
    subshell_shells: &'a FastMap<i64, i64>,
    surface_out_idx: &'a [u32],
    surfaces: &'a [Surface],
}

fn emit_face_row(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    (pos, canon): (usize, usize),
    records: &[impl AsRef<Record>],
    refs: FaceEmitRefs<'_>,
    env: EmitReadEnv<'_>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let FaceEmitRefs {
        subshell_shells,
        surface_out_idx,
        surfaces,
    } = refs;
    let EmitReadEnv {
        view,
        reach,
        id_cache,
        format,
    } = env;
    let r = records[pos].as_ref();
    out.mark(super::units::Pass::FaceRows, r.index);
    let i = view.indices[pos];
    let (Some(surface), Some(owner)) = (view.ref_at(pos, r, 7), view.ref_at(pos, r, 5)) else {
        return Ok(false);
    };
    let loops = loop_chain_dense_ro(pos, r, records, view, reach, id_cache);
    let native_sense = view.sense_at(pos, r, 8);
    let mut sense = native_sense;
    let surf_pos = view.pos_of(surface);
    let carrier_flipped = surf_pos.is_some_and(|sp| {
        view.kinds[sp] == RecordKind::Spline && record_reversed(records[sp].as_ref())
    }) ^ surf_pos.is_some_and(|sp| reach.has(sp, R_INWARD_NORMAL));
    if carrier_flipped {
        sense = match sense {
            Sense::Forward => Sense::Reversed,
            Sense::Reversed => Sense::Forward,
        };
    }
    let record_index = u32::try_from(r.index).map_err(|_| {
        cadmpeg_core::CodecError::malformed("ASM native record index exceeds the u32 range")
    })?;
    let surface_id = <SurfaceId>::from(id_cache.for_index_ro(&view.lookup, surface));
    let surfaces = if surfaces.is_empty() && !out.surfaces.is_empty() {
        &out.surfaces
    } else {
        surfaces
    };
    let carrier = if loops.is_empty() {
        surf_pos
            .and_then(|sp| {
                let idx = surface_out_idx[sp];
                (idx != NONE_POS).then(|| super::dense::u32_to_usize(idx))
            })
            .and_then(|idx| surfaces.get(idx))
            .map(|carrier| &carrier.geometry)
    } else {
        None
    };
    let (loops, unbounded) = cadmpeg_ir::topology::FaceLoops::unspecified_on(loops, carrier);
    let face_id = <FaceId>::from(id_cache.for_pos_ro(canon, i));
    if let Some(surface_kind) = unbounded {
        out.unbounded_faces.push(super::UnboundedFace {
            face: face_id.clone(),
            record_index,
            surface_kind,
        });
    }
    let color = attribute_chain_color_carrier(r, records.len(), |idx| {
        view.pos_of(idx).map(|p| records[p].as_ref())
    })
    .map(|(_, decoded)| decoded.color);
    let name = retained_attribute_name_dense(ctx, r, records, view)?;
    let shell_index = subshell_shells.get(&owner).copied().unwrap_or(owner);
    out.faces.push(Face {
        id: face_id.clone(),
        shell: ShellId::from(id_cache.for_index_ro(&view.lookup, shell_index)),
        surface: surface_id,
        sense,
        loops,
        name,
        color,
        tolerance: None,
    });
    let containment = match (view.chunk(pos, r, 9), view.chunk(pos, r, 10)) {
        (Some(Token::True), Some(Token::True)) => Some(FaceContainment::In),
        (Some(Token::True), Some(Token::False)) => Some(FaceContainment::Out),
        _ => None,
    };
    if !reach.neutral || containment.is_some() {
        out.face_sidedness.push(FaceSidedness {
            source_namespace: crate::brep::records::identity::NativeRecordNamespace::new(format),
            face: face_id.clone(),
            record_index,
            native_sense,
            carrier_flipped,
            containment,
        });
    }
    if reach.neutral {
        return Ok(true);
    }
    if let Some(Token::Long(key)) = view.chunk(pos, r, 1) {
        out.face_native_keys.push(FaceNativeKey {
            source_namespace: crate::brep::records::identity::NativeRecordNamespace::new(format),
            face: face_id,
            record_index,
            asm_face_key: u64::try_from(*key).ok(),
        });
    }
    Ok(true)
}

/// Emit reachable faces, folding surface reversal into the normalized sense and
/// recording native sidedness.
pub(super) fn emit_faces_dense(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record> + Sync],
    subshell_shells: &FastMap<i64, i64>,
    surface_out_idx: &[u32],
    state: &mut super::dense::DenseEmit<'_>,
    (format, workers): (IdFormat, usize),
) -> Result<(), cadmpeg_core::CodecError> {
    let super::dense::DenseEmit {
        view,
        reach,
        id_cache,
        ..
    } = state;
    let mut positions = Vec::new();
    for &pos in &view.faces {
        let canon = view.canon_pos(pos);
        if reach.has(canon, R_FACE) {
            positions.push((pos, canon));
        }
    }
    if workers > 1
        && positions.len() >= PARALLEL_EMIT_MIN
        && cadmpeg_core::parallelism::available_helpers() >= 1
    {
        let need_order = out.order.is_some();
        let env = EmitReadEnv {
            view,
            reach,
            id_cache,
            format,
        };
        let surfaces: &[Surface] = &out.surfaces;
        let refs = FaceEmitRefs {
            subshell_shells,
            surface_out_idx,
            surfaces,
        };
        let chunks = positions
            .chunks(positions.len().div_ceil(workers))
            .collect::<Vec<_>>();
        let forks = ctx.fork_each(workers, &chunks, |local, chunk| {
            let mut local_out = AsmBrep {
                order: need_order.then(Box::default),
                ..AsmBrep::default()
            };
            local_out.faces.reserve(chunk.len());
            let mut marked = Vec::with_capacity(chunk.len());
            for &(pos, canon) in *chunk {
                if emit_face_row(local, &mut local_out, (pos, canon), records, refs, env).ok()? {
                    marked.push(canon);
                }
            }
            Some((local_out, marked))
        });
        let mut forks_iter = forks.into_iter();
        let mut fallback = false;
        out.flush_order();
        for chunk in &chunks {
            if !fallback {
                if let Some(fork) = forks_iter.next() {
                    if ctx.commit_fork(&fork) {
                        let (local_out, marked) = fork.value;
                        out.append_chunk_brep(local_out);
                        for canon in marked {
                            reach.insert(canon, R_EMITTED_ENTITY);
                        }
                        continue;
                    }
                }
                fallback = true;
            }
            let refs = FaceEmitRefs {
                subshell_shells,
                surface_out_idx,
                surfaces: &[],
            };
            for &(pos, canon) in *chunk {
                let env = EmitReadEnv {
                    view,
                    reach,
                    id_cache,
                    format,
                };
                if emit_face_row(ctx, out, (pos, canon), records, refs, env)? {
                    reach.insert(canon, R_EMITTED_ENTITY);
                }
            }
        }
        return Ok(());
    }
    let refs = FaceEmitRefs {
        subshell_shells,
        surface_out_idx,
        surfaces: &[],
    };
    for (pos, canon) in positions {
        let env = EmitReadEnv {
            view,
            reach,
            id_cache,
            format,
        };
        if emit_face_row(ctx, out, (pos, canon), records, refs, env)? {
            reach.insert(canon, R_EMITTED_ENTITY);
        }
    }
    Ok(())
}

/// Source records and decode settings for emitting shell containers.
#[derive(Clone, Copy)]
pub struct ContainerInputs<'a, 'record, R> {
    /// Container records and records needed by their chains.
    pub records: &'a [R],
    /// Source bytes for retained records.
    pub shell_bytes: Option<&'a [u8]>,
    /// Records indexed by stable slot.
    pub by_index: &'a FastMap<i64, &'record Record>,
    /// Admitted topology slots.
    pub reach: &'a Reachable,
    /// Wire and free-vertex members for each shell.
    pub wire: &'a WireShellTopology,
    /// Source stream name.
    pub stream: &'a str,
    /// Identity format.
    pub format: IdFormat,
}

/// Emit bodies, regions, and shells from admitted topology and chain records.
pub fn emit_containers(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    inputs: &ContainerInputs<'_, '_, impl AsRef<Record>>,
) -> Result<(), cadmpeg_core::CodecError> {
    let view = RecordTableView::new(Some(ctx), inputs.records)?;
    let mut reach_bits = ReachableBits::from_reachable(&view, inputs.reach);
    let mut visited = VisitedMarks::new(&view);
    let mut id_cache = IdCache::new(inputs.format, &view);
    let mut dense = super::dense::DenseEmit {
        view: &view,
        reach: &mut reach_bits,
        visited: &mut visited,
        id_cache: &mut id_cache,
    };
    let subshell_shells = subshell_ancestor_shells_dense(inputs.records, dense.view);
    emit_containers_dense(
        ctx,
        out,
        inputs.records,
        ContainerDenseMeta {
            shell_bytes: inputs.shell_bytes,
            subshell_shells: &subshell_shells,
            wire: inputs.wire,
            stream: inputs.stream,
            format: inputs.format,
        },
        &mut dense,
    )?;
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) struct ContainerDenseMeta<'a> {
    pub(super) shell_bytes: Option<&'a [u8]>,
    pub(super) subshell_shells: &'a FastMap<i64, i64>,
    pub(super) wire: &'a WireShellTopology,
    pub(super) stream: &'a str,
    pub(super) format: IdFormat,
}

pub(super) fn emit_containers_dense(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    meta: ContainerDenseMeta<'_>,
    state: &mut super::dense::DenseEmit<'_>,
) -> Result<FastMap<usize, usize>, cadmpeg_core::CodecError> {
    let ContainerDenseMeta {
        shell_bytes,
        subshell_shells,
        wire,
        stream,
        format,
    } = meta;
    let WireShellTopology {
        wire_edges_by_shell,
        free_vertices_by_shell,
        saved_free_edges,
    } = wire;
    let mut region_body_pos = FastMap::default();

    for &pos in &state.view.shells {
        let r = records[pos].as_ref();
        out.mark(super::units::Pass::Shells, r.index);
        let canon = state.view.canon_pos(pos);
        let i = state.view.indices[pos];
        let Some(owner) = state.view.ref_at(pos, r, 7) else {
            if let Some(bytes) = shell_bytes {
                retain_record_dense(ctx, out, r, canon, state.reach, bytes, format)?;
            }
            continue;
        };
        let faces = shell_faces_dense(pos, r, records, subshell_shells, state);
        let wire_edges = wire_edges_by_shell
            .get(&i)
            .into_iter()
            .flatten()
            .map(|edge| EdgeId::from(state.id_cache.for_index(&state.view.lookup, *edge)))
            .collect::<Vec<_>>();
        let free_vertices = free_vertices_by_shell
            .get(&i)
            .into_iter()
            .flatten()
            .map(|vertex| VertexId::from(state.id_cache.for_index(&state.view.lookup, *vertex)))
            .collect::<Vec<_>>();
        if faces.is_empty() && wire_edges.is_empty() && free_vertices.is_empty() {
            if let Some(bytes) = shell_bytes {
                retain_record_dense(ctx, out, r, canon, state.reach, bytes, format)?;
            }
            continue;
        }
        let shell = Shell::with_members(
            ShellId::from(state.id_cache.for_pos(canon, i)),
            RegionId::from(state.id_cache.for_index(&state.view.lookup, owner)),
            wire_edges,
            free_vertices,
        );
        out.shells.push(shell);
        out.chain_order.shell_faces.insert(i, faces);
        state
            .reach
            .insert(canon, R_EMITTED_SHELL | R_EMITTED_ENTITY);
    }
    let super::dense::DenseEmit {
        view,
        reach,
        visited,
        id_cache,
    } = state;
    for &pos in &view.containers {
        let r = records[pos].as_ref();
        out.mark(super::units::Pass::Containers, r.index);
        let canon = view.canon_pos(pos);
        let i = view.indices[pos];
        match view.kinds[pos] {
            RecordKind::RegionOrLump => {
                let Some(owner) = view.ref_at(pos, r, 5) else {
                    continue;
                };
                let shells = shell_chain_dense(pos, r, records, view, reach, visited, id_cache);
                out.regions.push(Region::new(
                    <RegionId>::from(id_cache.for_pos(canon, i)),
                    <BodyId>::from(id_cache.for_index(&view.lookup, owner)),
                    shells,
                ));
                if let Some(body_pos) = view.pos_of(owner) {
                    region_body_pos.insert(canon, body_pos);
                }
                reach.insert(canon, R_EMITTED_ENTITY);
            }
            RecordKind::Body => {
                out.chain_order.body_regions.insert(
                    i,
                    region_chain_dense(pos, r, records, view, visited, id_cache),
                );
                let body_id = <BodyId>::from(id_cache.for_pos(canon, i));
                if let Some(Token::Long(key)) = view.chunk(pos, r, 1) {
                    out.body_native_keys.push(BodyNativeKey {
                        source_namespace:
                            crate::brep::records::identity::NativeRecordNamespace::new(format),
                        body: body_id.clone(),
                        record_index: u32::try_from(r.index).map_err(|_| {
                            cadmpeg_core::CodecError::malformed(
                                "ASM native record index exceeds the u32 range",
                            )
                        })?,
                        body_ordinal: u32::try_from(out.body_native_keys.len()).map_err(|_| {
                            cadmpeg_core::CodecError::malformed(
                                "ASM native record index exceeds the u32 range",
                            )
                        })?,
                        source_brep: stream
                            .rsplit('/')
                            .next()
                            .map(std::borrow::ToOwned::to_owned),
                        asm_body_key: u64::try_from(*key).ok(),
                    });
                }
                let transform_pos = view
                    .ref_at(pos, r, 5)
                    .and_then(|reference| view.pos_of(reference));
                if let Some(t_pos) = transform_pos {
                    reach.insert(t_pos, R_KEPT_TRANSFORM);
                }
                let transform_record = transform_pos.map(|tp| records[tp].as_ref());
                if let Some(transform) = transform_record.filter(|_| !reach.neutral) {
                    let mut flags = transform.tokens.iter().filter_map(|token| match token {
                        Token::True => Some(true),
                        Token::False => Some(false),
                        _ => None,
                    });
                    if let (Some(rotation), Some(reflection), Some(shear), None) =
                        (flags.next(), flags.next(), flags.next(), flags.next())
                    {
                        out.transform_hints.push(TransformHints {
                            source_namespace:
                                crate::brep::records::identity::NativeRecordNamespace::new(format),
                            body: body_id.clone(),
                            record_index: u32::try_from(transform.index).map_err(|_| {
                                cadmpeg_core::CodecError::malformed(
                                    "ASM native record index exceeds the u32 range",
                                )
                            })?,
                            rotation,
                            reflection,
                            shear,
                        });
                    }
                }
                let color = attribute_chain_color_carrier(r, records.len(), |idx| {
                    view.pos_of(idx).map(|p| records[p].as_ref())
                })
                .map(|(_, decoded)| decoded.color);
                let name = retained_attribute_name_dense(ctx, r, records, view)?;
                out.bodies.push(Body {
                    id: body_id,
                    kind: cadmpeg_ir::topology::BodyKind::Solid,
                    transform: transform_record.and_then(decode_transform),
                    name,
                    color,
                    visible: None,
                    unstated: None,
                });
                reach.insert(canon, R_EMITTED_BODY | R_EMITTED_ENTITY);
            }
            _ => {}
        }
    }
    for &edge in saved_free_edges {
        let record = usize::try_from(edge)
            .map_err(|_| cadmpeg_core::CodecError::malformed("ASM saved edge index is negative"))?;
        out.mark(super::units::Pass::SavedEdges, record);
        let body_id = BodyId::compose(&format.brep_namespace(&SAVED_EDGE_BODY_ORIGIN), edge);
        let region_id = brep_id!(format, RegionId, "saved-edge-region", edge);
        let shell_id = brep_id!(format, ShellId, "saved-edge-shell", edge);
        out.bodies.push(Body {
            id: body_id.clone(),
            kind: cadmpeg_ir::topology::BodyKind::Wire,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        });
        out.regions.push(Region::new(
            region_id.clone(),
            body_id,
            vec![shell_id.clone()],
        ));
        out.shells.push(Shell::with_wire_edge(
            shell_id,
            region_id,
            <EdgeId>::from(id_cache.for_index(&view.lookup, edge)),
        ));
    }
    Ok(region_body_pos)
}

#[derive(Clone, Copy)]
enum AttrHostKind {
    Body,
    Shell,
    RegionBody,
    Face,
    Loop,
    Coedge,
    Edge,
    Vertex,
}

fn build_attr_target(
    kind: AttrHostKind,
    canon_pos: usize,
    index: i64,
    region_body_pos: &FastMap<usize, usize>,
    view: &RecordTableView,
    id_cache: &mut IdCache,
) -> Option<AttributeTarget> {
    match kind {
        AttrHostKind::Body => Some(AttributeTarget::Body(BodyId::from(
            id_cache.for_pos(canon_pos, index),
        ))),
        AttrHostKind::Shell => Some(AttributeTarget::Shell(ShellId::from(
            id_cache.for_pos(canon_pos, index),
        ))),
        AttrHostKind::RegionBody => {
            let &body_pos = region_body_pos.get(&canon_pos)?;
            Some(AttributeTarget::Body(BodyId::from(
                id_cache.for_pos(body_pos, view.indices[body_pos]),
            )))
        }
        AttrHostKind::Face => Some(AttributeTarget::Face(FaceId::from(
            id_cache.for_pos(canon_pos, index),
        ))),
        AttrHostKind::Loop => Some(AttributeTarget::Loop(LoopId::from(
            id_cache.for_pos(canon_pos, index),
        ))),
        AttrHostKind::Coedge => Some(AttributeTarget::Coedge(<CoedgeId>::from(
            id_cache.for_pos(canon_pos, index),
        ))),
        AttrHostKind::Edge => Some(AttributeTarget::Edge(<EdgeId>::from(
            id_cache.for_pos(canon_pos, index),
        ))),
        AttrHostKind::Vertex => Some(AttributeTarget::Vertex(<VertexId>::from(
            id_cache.for_pos(canon_pos, index),
        ))),
    }
}

pub(super) fn emit_attributes_dense(
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    region_body_pos: &FastMap<usize, usize>,
    reach: &mut ReachableBits,
    id_cache: &mut IdCache,
    format: IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    let has_attribs = !view.attribs.is_empty();
    let mut host_kinds = if has_attribs {
        vec![None; view.indices.len()]
    } else {
        Vec::new()
    };

    for pos in 0..records.len() {
        let canon = view.canon_pos(pos);
        let host = match view.kinds[pos] {
            RecordKind::Body if reach.has(canon, R_EMITTED_BODY) => Some(AttrHostKind::Body),
            RecordKind::Shell if reach.has(canon, R_EMITTED_SHELL) => Some(AttrHostKind::Shell),
            RecordKind::RegionOrLump if region_body_pos.contains_key(&canon) => {
                Some(AttrHostKind::RegionBody)
            }
            RecordKind::Face if reach.has(canon, R_FACE) => Some(AttrHostKind::Face),
            RecordKind::Loop if reach.has(canon, R_LOOP) => Some(AttrHostKind::Loop),
            RecordKind::Coedge | RecordKind::TCoedge if reach.has(canon, R_COEDGE) => {
                Some(AttrHostKind::Coedge)
            }
            RecordKind::Edge | RecordKind::TEdge if reach.has(canon, R_EDGE) => {
                Some(AttrHostKind::Edge)
            }
            RecordKind::Vertex | RecordKind::TVertex if reach.has(canon, R_VERTEX) => {
                Some(AttrHostKind::Vertex)
            }
            _ => None,
        };
        let Some(host_kind) = host else {
            continue;
        };
        let record = records[pos].as_ref();
        out.mark(super::units::Pass::Attributes, record.index);
        if has_attribs {
            host_kinds[canon] = Some(host_kind);
        }
        let Some(first) = view.ref_at(pos, record, 0) else {
            continue;
        };
        let Some(target) = build_attr_target(
            host_kind,
            canon,
            view.indices[pos],
            region_body_pos,
            view,
            id_cache,
        ) else {
            continue;
        };
        collect_attributes_with(
            first,
            &target,
            |idx| view.pos_of(idx).map(|p| records[p].as_ref()),
            |idx, _| {
                if let Some(a_pos) = view.pos_of(idx) {
                    reach.insert(a_pos, R_EMITTED_ATTR)
                } else {
                    false
                }
            },
            &mut out.attributes,
            Some(id_cache),
            format,
        )?;
    }

    if !has_attribs {
        return Ok(());
    }

    for &pos in &view.attribs {
        let canon = view.canon_pos(pos);
        if reach.has(canon, R_EMITTED_ATTR) {
            continue;
        }
        let record = records[pos].as_ref();
        out.mark(super::units::Pass::InheritedAttributes, record.index);
        let Some(mut owner) = attribute_owner(record) else {
            continue;
        };
        let mut target = None;
        for _ in 0..=records.len() {
            let Some(o_pos) = view.pos_of(owner) else {
                break;
            };
            if let Some(host_kind) = host_kinds[o_pos] {
                target =
                    build_attr_target(host_kind, o_pos, owner, region_body_pos, view, id_cache);
                break;
            }
            if (view.flags[o_pos] & FLAG_ENDS_WITH_ATTRIB) == 0 {
                break;
            }
            let Some(next) = attribute_owner(records[o_pos].as_ref()) else {
                break;
            };
            owner = next;
        }
        if let Some(target) = target {
            reach.insert(canon, R_EMITTED_ATTR);
            out.attributes.push(source_attribute_inner(
                record,
                target,
                Some(id_cache),
                format,
            )?);
        }
    }
    Ok(())
}

/// Emit direct and inherited entity attributes and derive the link, tag, and
/// timestamp projections. Returns the set of emitted attribute record indices.
/// An attribute holding a NaN or infinite number refuses the stream.
pub fn emit_attributes(
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    by_index: &std::collections::HashMap<i64, &Record, impl std::hash::BuildHasher>,
    reach: &Reachable,
    format: IdFormat,
) -> Result<FastSet<i64>, cadmpeg_core::CodecError> {
    let Reachable {
        faces: kept_faces,
        loops: kept_loops,
        coedges: kept_coedges,
        edges: kept_edges,
        vertices: kept_vertices,
        ..
    } = reach;
    let entity_prefix = super::annotations::IdPrefix::of(id(format, 0).as_str());
    let emitted_bodies: FastSet<i64> = entity_prefix
        .as_ref()
        .map(|prefix| {
            out.bodies
                .iter()
                .filter_map(|b| prefix.index(b.id.as_str()))
                .collect()
        })
        .unwrap_or_default();
    let emitted_shells: FastSet<i64> = entity_prefix
        .as_ref()
        .map(|prefix| {
            out.shells
                .iter()
                .filter_map(|s| prefix.index(s.id.as_str()))
                .collect()
        })
        .unwrap_or_default();
    let emitted_regions: FastMap<i64, BodyId> = entity_prefix
        .as_ref()
        .map(|prefix| {
            out.regions
                .iter()
                .filter_map(|r| Some((prefix.index(r.id.as_str())?, r.body.clone())))
                .collect()
        })
        .unwrap_or_default();
    let mut emitted_attributes = FastSet::default();
    let mut attribute_targets = FastMap::default();
    for record in records.iter().map(AsRef::as_ref) {
        out.mark(super::units::Pass::Attributes, record.index);
        let index = i64::try_from(record.index).map_err(|_| {
            cadmpeg_core::CodecError::malformed("ASM record index exceeds the i64 range")
        })?;
        let target = match record.head() {
            "body" if emitted_bodies.contains(&index) => {
                Some(AttributeTarget::Body(BodyId::from(id(format, index))))
            }
            "shell" if emitted_shells.contains(&index) => {
                Some(AttributeTarget::Shell(ShellId::from(id(format, index))))
            }
            "region" | "lump" => emitted_regions
                .get(&index)
                .map(|body| AttributeTarget::Body(body.clone())),
            "face" if kept_faces.contains(&index) => {
                Some(AttributeTarget::Face(FaceId::from(id(format, index))))
            }
            "loop" if kept_loops.contains(&index) => {
                Some(AttributeTarget::Loop(LoopId::from(id(format, index))))
            }
            "coedge" | "tcoedge" if kept_coedges.contains(&index) => {
                Some(AttributeTarget::Coedge(<CoedgeId>::from(id(format, index))))
            }
            "edge" | "tedge" if kept_edges.contains(&index) => {
                Some(AttributeTarget::Edge(<EdgeId>::from(id(format, index))))
            }
            "vertex" | "tvertex" if kept_vertices.contains(&index) => {
                Some(AttributeTarget::Vertex(<VertexId>::from(id(format, index))))
            }
            _ => None,
        };
        if let Some(target) = target {
            collect_attributes(
                record,
                &target,
                by_index,
                &mut emitted_attributes,
                &mut out.attributes,
                format,
            )?;
            attribute_targets.insert(index, target);
        }
    }

    for record in records.iter().map(AsRef::as_ref) {
        out.mark(super::units::Pass::InheritedAttributes, record.index);
        let index = i64::try_from(record.index).map_err(|_| {
            cadmpeg_core::CodecError::malformed("ASM record index exceeds the i64 range")
        })?;
        if !record.name.ends_with("-attrib") || emitted_attributes.contains(&index) {
            continue;
        }
        if let Some(target) = attribute_owner(record)
            .and_then(|owner| inherited_attribute_target(owner, by_index, &attribute_targets))
        {
            emitted_attributes.insert(index);
            out.attributes
                .push(source_attribute_inner(record, target, None, format)?);
        }
    }
    Ok(emitted_attributes)
}

fn retain_record_dense(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    r: &Record,
    canon_pos: usize,
    reach: &mut ReachableBits,
    bytes: &[u8],
    format: IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    let retained = r.bytes_in(bytes)?;
    ctx.retain_bytes(
        cadmpeg_core::decode::u64_from_index(retained.len()),
        "retain ASM unknown record",
    )?;
    let retained = retained.to_vec();

    out.unknowns.push(UnknownRecord::retained(
        unknown_record_id(r, format)?,
        cadmpeg_core::decode::u64_from_index(r.offset),
        retained,
        Vec::new(),
    ));
    reach.insert(canon_pos, R_EMITTED_UNKNOWN);
    Ok(())
}

/// Preserve undecoded carriers and opaque cached procedural surfaces referenced
/// by real topology as passthrough unknown records.
pub(super) fn emit_passthrough_unknowns_dense(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    bytes: &[u8],
    reach: &mut ReachableBits,
    format: IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    for (pos, raw) in records.iter().enumerate() {
        let r = raw.as_ref();
        out.mark(super::units::Pass::Unknowns, r.index);
        let canon = view.canon_pos(pos);
        let i = view.indices[pos];
        let keep = reach.has(canon, R_UNDECODED_CARRIER)
            || reach.cached_unknown_procedural_surfaces.contains_key(&i)
            || (view.kinds[pos] == RecordKind::TVertex && invalid_vertex_tolerance(r))
            || (view.kinds[pos] == RecordKind::TEdge
                && edge_tolerance(r).is_some_and(|value| {
                    cadmpeg_ir::scalar::PositiveLength::new(value * LEN_TO_MM).is_none()
                }))
            || (view.flags[pos] & FLAG_EMPTY_HEAD) != 0
            || (view.kinds[pos] == RecordKind::Face && view.ref_at(pos, r, 5).is_none());
        if keep {
            retain_record_dense(ctx, out, r, canon, reach, bytes, format)?;
        }
    }
    Ok(())
}

/// Count record kinds that were neither emitted nor preserved.
pub(super) fn count_other_records_dense(
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    reach: &ReachableBits,
) {
    const TRANSFERRED_OR_UNDECODED: u32 = R_SURFACE
        | R_CURVE
        | R_PCURVE
        | R_KEPT_TRANSFORM
        | R_EMITTED_ATTR
        | R_PCURVE_INTCURVE
        | R_UNDECODED_CARRIER;
    for (pos, raw) in records.iter().enumerate() {
        let canon = view.canon_pos(pos);
        if (reach.bits(canon) & TRANSFERRED_OR_UNDECODED) != 0 {
            continue;
        }
        if view.kinds[pos].is_known_head() || (view.flags[pos] & FLAG_IS_DELIMITER) != 0 {
            continue;
        }
        super::count_kind(&mut out.stats.other_record_kinds, &raw.as_ref().name);
    }
}

#[cfg(test)]
pub(super) fn emit_carrier_records(
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    carriers: &mut Carriers,
    reach: &Reachable,
    senses: CurveSenseRefs<'_>,
    format: IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    let view = RecordTableView::new(None, records)?;
    let mut reach_bits = ReachableBits::from_reachable(&view, reach);
    for &c in senses.reversed_curve_refs {
        if let Some(p) = view.pos_of(c) {
            reach_bits.insert(p, R_CURVE_REVERSED_USE);
        }
    }
    for &c in senses.forward_curve_refs {
        if let Some(p) = view.pos_of(c) {
            reach_bits.insert(p, R_CURVE_FORWARD_USE);
        }
    }
    let mut id_cache = IdCache::new(format, &view);
    let _carrier_out_idx = emit_carrier_records_dense(
        out,
        records,
        &view,
        carriers,
        &mut reach_bits,
        &mut id_cache,
        format,
    )?;
    Ok(())
}

#[cfg(test)]
pub(super) fn emit_vertices(
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    _by_index: &FastMap<i64, &Record>,
    reach: &Reachable,
    format: IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    let view = RecordTableView::new(None, records)?;
    let mut reach_bits = ReachableBits::from_reachable(&view, reach);
    let id_cache = IdCache::new(format, &view);
    for pos in 0..records.len() {
        if !view.kinds[pos].is_vertex() {
            continue;
        }
        let canon = view.canon_pos(pos);
        let env = EmitReadEnv {
            view: &view,
            reach: &reach_bits,
            id_cache: &id_cache,
            format,
        };
        if reach_bits.has(canon, R_VERTEX) && emit_vertex_row(out, (pos, canon), records, env)? {
            reach_bits.insert(canon, R_EMITTED_ENTITY);
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn emit_edges(
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    _by_index: &FastMap<i64, &Record>,
    reach: &Reachable,
    senses: CurveSenseRefs<'_>,
    format: IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    let view = RecordTableView::new(None, records)?;
    let mut reach_bits = ReachableBits::from_reachable(&view, reach);
    for &c in senses.reversed_curve_refs {
        if let Some(p) = view.pos_of(c) {
            reach_bits.insert(p, R_CURVE_REVERSED_USE);
        }
    }
    for &c in senses.forward_curve_refs {
        if let Some(p) = view.pos_of(c) {
            reach_bits.insert(p, R_CURVE_FORWARD_USE);
        }
    }
    let id_cache = IdCache::new(format, &view);
    for &pos in &view.edges {
        let canon = view.canon_pos(pos);
        if !reach_bits.has(canon, R_EDGE) {
            continue;
        }
        let env = EmitReadEnv {
            view: &view,
            reach: &reach_bits,
            id_cache: &id_cache,
            format,
        };
        let (ranged, emitted) = emit_edge_row(out, (pos, canon), records, env)?;
        if ranged {
            reach_bits.insert(canon, R_RANGED_EDGE);
        }
        if emitted {
            reach_bits.insert(canon, R_EMITTED_ENTITY);
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn emit_coedges(
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    decode_inputs: CoedgeDecodeInputs<'_>,
    carriers: &Carriers,
    reach: &Reachable,
    format: IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    let view = RecordTableView::new(None, records)?;
    let mut reach_bits = ReachableBits::from_reachable(&view, reach);
    let id_cache = IdCache::new(format, &view);
    for pos in 0..records.len() {
        if !view.kinds[pos].is_coedge() {
            continue;
        }
        let canon = view.canon_pos(pos);
        let env = EmitReadEnv {
            view: &view,
            reach: &reach_bits,
            id_cache: &id_cache,
            format,
        };
        if reach_bits.has(canon, R_COEDGE)
            && emit_coedge_row(out, (pos, canon), records, decode_inputs, carriers, env)?
        {
            reach_bits.insert(canon, R_EMITTED_ENTITY);
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn emit_faces(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record> + Sync],
    _by_index: &FastMap<i64, &Record>,
    reach: &Reachable,
    inward_normal_surfaces: &FastSet<i64>,
    format: IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    let view = RecordTableView::new(Some(ctx), records)?;
    let mut reach_bits = ReachableBits::from_reachable(&view, reach);
    for &s in inward_normal_surfaces {
        if let Some(p) = view.pos_of(s) {
            reach_bits.insert(p, R_INWARD_NORMAL);
        }
    }
    let subshell_shells = subshell_ancestor_shells_dense(records, &view);
    let mut surface_out_idx = vec![NONE_POS; view.indices.len()];
    for (idx, surface) in out.surfaces.iter().enumerate() {
        if let Some(id_prefix) = super::annotations::IdPrefix::of(id(format, 0).as_str()) {
            if let Some(rec_idx) = id_prefix.index(surface.id.as_str()) {
                if let Some(pos) = view.pos_of(rec_idx) {
                    if let Ok(u) = u32::try_from(idx) {
                        surface_out_idx[pos] = u;
                    }
                }
            }
        }
    }
    let mut visited = VisitedMarks::new(&view);
    let mut id_cache = IdCache::new(format, &view);
    let mut dense = super::dense::DenseEmit {
        view: &view,
        reach: &mut reach_bits,
        visited: &mut visited,
        id_cache: &mut id_cache,
    };
    emit_faces_dense(
        ctx,
        out,
        records,
        &subshell_shells,
        &surface_out_idx,
        &mut dense,
        (format, 1),
    )
}

#[cfg(test)]
pub(super) fn emit_passthrough_unknowns(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    bytes: &[u8],
    reach: &Reachable,
    format: IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    let view = RecordTableView::new(Some(ctx), records)?;
    let mut reach_bits = ReachableBits::from_reachable(&view, reach);
    emit_passthrough_unknowns_dense(ctx, out, records, &view, bytes, &mut reach_bits, format)
}

/// A tolerant-coedge interval whose ends lie outside the knot domain of its
/// embedded curve only by floating-point noise, moved onto that domain.
#[must_use]
pub fn clamp_to_knot_domain(
    interval: cadmpeg_ir::topology::ParameterInterval,
    curve: &NurbsCurve,
) -> cadmpeg_ir::topology::ParameterInterval {
    let Some([lower, upper]) = cadmpeg_ir::eval::nurbs_curve_parameter_domain(curve)
        .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
    else {
        return interval;
    };
    let near = |value: f64, knot: f64| {
        (value - knot).abs() <= EPS_TOLERANT_COEDGE_KNOT_END * knot.abs().max(1.0)
    };
    let [start, end] = interval.endpoints();
    let start = if start < lower && near(start, lower) {
        lower
    } else {
        start
    };
    let end = if end > upper && near(end, upper) {
        upper
    } else {
        end
    };
    cadmpeg_ir::units::FiniteVector::new([start, end])
        .and_then(|endpoints| {
            cadmpeg_ir::topology::ParameterInterval::from_finite_endpoints(endpoints).ok()
        })
        .unwrap_or(interval)
}

#[cfg(test)]
mod tests;
