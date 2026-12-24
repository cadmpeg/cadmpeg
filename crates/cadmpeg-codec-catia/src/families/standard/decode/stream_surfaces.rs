// SPDX-License-Identifier: Apache-2.0
//! Surfaces of standard faces that name objects of an object stream.

use std::collections::{BTreeSet, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::blends::{
    RollingBallJetDerivative, RollingBallJetSite, RollingBallJetStation, RollingBallJetStations,
};
use cadmpeg_ir::geometry::placement::{placed_curve, placed_surface};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

use super::{
    standard_surface_evidence, StandardEvidenceStore, StandardRollingBallSource,
    StandardSurfaceEvidence, StandardSurfaceProcedure,
};
use crate::families::b5::graph::surface_copy::{
    surface_copies_from_frames, CopiedBase, SurfaceCopy,
};
use crate::families::b5::graph::{
    closure, targeted_geometry_graph_from_frames, targeted_surfaces_from_frames, B5Graph, B5Surface,
};
use crate::families::b5::transfer::{
    resolved_surface_carrier, resolved_surface_carrier_in_graph, ResolvedExtrusionDirectrix,
    ResolvedExtrusionSupport, ResolvedExtrusionSurface, ResolvedOffsetSupport,
    ResolvedPcurveSurface,
};
use crate::families::object_frames::{object_stream_frames, ObjectFrame};
use crate::nurbs::LaneRefusals;

type AdmittedStation = RollingBallJetStation<FiniteReal, FiniteVector3, FinitePoint3>;

/// Add the evidence of the surfaces that `bindings` name in the frames of
/// `stream`, and answer the geometry graph of those frames. A binding holds the
/// tag of a face and the object id of its surface.
pub(super) fn add_bound_surfaces(
    ctx: &DecodeContext<'_>,
    (store, copied): (&mut StandardEvidenceStore, &mut HashSet<u32>),
    stream: &[u8],
    frames: &[ObjectFrame],
    bindings: &[(u32, u32)],
    refusal: &mut LaneRefusals,
) -> Result<Option<B5Graph>, CodecError> {
    let requested = bindings.iter().map(|&(_, surface)| surface).collect();
    let targeted = targeted_surfaces_from_frames(stream, &requested, frames, refusal)?;
    let graph = targeted_geometry_graph_from_frames(ctx, stream, frames, refusal)?;
    for &(tag, surface_id) in bindings {
        let Some(surface) = targeted.get(&surface_id) else {
            continue;
        };
        if let Some(evidence) =
            object_surface_evidence(ctx, graph.as_ref(), Some(surface), surface_id, refusal)?
        {
            store.add(tag, evidence);
        }
    }
    let mut open = Vec::new();
    for &(tag, surface_id) in bindings {
        if store.surfaces.contains_key(&tag) {
            continue;
        }
        match object_surface_evidence(ctx, graph.as_ref(), None, surface_id, refusal)? {
            Some(evidence) => store.add(tag, evidence),
            None => open.push((tag, surface_id)),
        }
    }
    if open.is_empty() {
        return Ok(graph);
    }
    let copies = surface_copies_from_frames(stream, frames);
    open.retain(|(_, surface_id)| copies.contains_key(surface_id));
    let bases = open
        .iter()
        .filter_map(|(_, surface_id)| match copies[surface_id].base {
            CopiedBase::Surface(base) => Some(base),
            CopiedBase::Ruled(_) => None,
        })
        .collect::<HashSet<_>>();
    if open.is_empty() {
        return Ok(graph);
    }
    let targeted = targeted_surfaces_from_frames(stream, &bases, frames, refusal)?;
    for (tag, surface_id) in open {
        let copy = &copies[&surface_id];
        let base = match &copy.base {
            CopiedBase::Surface(base) => {
                object_surface_evidence(ctx, graph.as_ref(), targeted.get(base), *base, refusal)?
            }
            CopiedBase::Ruled(surface) => Some(StandardSurfaceEvidence::Geometry(
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface.as_ref().clone())),
            )),
        };
        let Some(base) = base else {
            continue;
        };
        if let Some(evidence) = copied_evidence(ctx, base, copy, surface_id)? {
            store.add(tag, evidence);
            copied.insert(tag);
        }
    }
    Ok(graph)
}

/// Add the surfaces that `tags` name and that no one population resolves, from
/// the records of every object run of `stream`.
pub(super) fn add_cross_run_surfaces(
    ctx: &DecodeContext<'_>,
    (store, copied): (&mut StandardEvidenceStore, &mut HashSet<u32>),
    stream: &[u8],
    tags: &BTreeSet<u32>,
    refusal: &mut LaneRefusals,
) -> Result<(), CodecError> {
    let open = tags
        .iter()
        .copied()
        .filter(|tag| !store.surfaces.contains_key(tag))
        .collect::<HashSet<_>>();
    if open.is_empty() {
        return Ok(());
    }
    let Some(closure) = closure::surface_closure(stream, &open) else {
        return Ok(());
    };
    let frames = object_stream_frames(&closure.bytes).collect::<Vec<_>>();
    add_bound_surfaces(
        ctx,
        (store, copied),
        &closure.bytes,
        &frames,
        &closure.bindings,
        refusal,
    )?;
    Ok(())
}

/// The evidence of one surface object: its construction in the graph, or the
/// carrier of the graph or of the resolved record.
fn object_surface_evidence(
    ctx: &DecodeContext<'_>,
    graph: Option<&B5Graph>,
    surface: Option<&B5Surface>,
    surface_id: u32,
    refusal: &mut LaneRefusals,
) -> Result<Option<StandardSurfaceEvidence>, CodecError> {
    if let Some(graph) = graph {
        if let Some(evidence) = standard_surface_evidence(ctx, graph, surface_id, refusal)? {
            return Ok(Some(evidence));
        }
    }
    let Some(surface) = surface else {
        return Ok(None);
    };
    let carrier = match graph {
        Some(graph) => resolved_surface_carrier_in_graph(ctx, graph, surface_id, refusal)?
            .map(|(carrier, _)| carrier),
        None => None,
    };
    let carrier = match carrier {
        Some(carrier) => Some(carrier),
        None => resolved_surface_carrier(surface)?,
    };
    Ok(carrier.map(|carrier| match carrier {
        ResolvedPcurveSurface::Geometry(geometry) => StandardSurfaceEvidence::Geometry(geometry),
        ResolvedPcurveSurface::RollingBall {
            carrier_object_id,
            definition,
        } => StandardSurfaceEvidence::Procedure(StandardSurfaceProcedure::RollingBall {
            carrier_object_id,
            definition: Box::new(*definition),
            source: StandardRollingBallSource::ObjectStreamA8,
        }),
    }))
}

/// Map the evidence of a base surface to its copy, the surface object
/// `surface_id`. The copy of an offset is the offset of the copied support by
/// the scaled distance. Only a base with a solved carrier, a rolling-ball jet,
/// an extrusion, or an offset of a NURBS surface or an extrusion has a copy.
fn copied_evidence(
    ctx: &DecodeContext<'_>,
    base: StandardSurfaceEvidence,
    copy: &SurfaceCopy,
    surface_id: u32,
) -> Result<Option<StandardSurfaceEvidence>, CodecError> {
    let (geometry, procedure) = base.into_parts();
    if let Some(SurfaceGeometry::Solved(geometry)) = geometry {
        return Ok(copied_geometry(ctx, geometry, copy)?
            .map(|geometry| StandardSurfaceEvidence::Geometry(SurfaceGeometry::Solved(geometry))));
    }
    let procedure = match procedure {
        Some(StandardSurfaceProcedure::RollingBall {
            definition, source, ..
        }) => {
            let ProceduralSurfaceDefinition::RollingBallJet(jet) = *definition else {
                return Ok(None);
            };
            jet.stations()
                .iter()
                .map(|station| copied_station(station, copy.scale, copy.placement))
                .collect::<Option<Vec<_>>>()
                .and_then(|stations| {
                    RollingBallJetStations::from_parts(jet.degree(), stations).ok()
                })
                .map(|jet| StandardSurfaceProcedure::RollingBall {
                    carrier_object_id: surface_id,
                    definition: Box::new(ProceduralSurfaceDefinition::RollingBallJet(jet)),
                    source,
                })
        }
        Some(StandardSurfaceProcedure::Offset {
            support:
                ResolvedOffsetSupport::Geometry(SurfaceGeometry::Solved(
                    support @ SolvedSurfaceGeometry::Nurbs(_),
                )),
            distance,
            parameter_bounds,
            ..
        }) => {
            let support = copied_geometry(ctx, support, copy)?;
            support
                .zip(FiniteReal::new(distance.get() * copy.scale.get()))
                .map(|(support, distance)| StandardSurfaceProcedure::Offset {
                    carrier_object_id: surface_id,
                    support_object_id: surface_id,
                    support: ResolvedOffsetSupport::Geometry(SurfaceGeometry::Solved(support)),
                    distance,
                    parameter_bounds,
                })
        }
        Some(StandardSurfaceProcedure::Offset {
            support: ResolvedOffsetSupport::Extrusion(support),
            distance,
            parameter_bounds,
            ..
        }) => {
            let support = copied_extrusion(ctx, *support, copy, surface_id)?;
            support
                .zip(FiniteReal::new(distance.get() * copy.scale.get()))
                .map(|(support, distance)| StandardSurfaceProcedure::Offset {
                    carrier_object_id: surface_id,
                    support_object_id: surface_id,
                    support: ResolvedOffsetSupport::Extrusion(Box::new(support)),
                    distance,
                    parameter_bounds,
                })
        }
        Some(StandardSurfaceProcedure::Extrusion(extrusion)) => {
            copied_extrusion(ctx, *extrusion, copy, surface_id)?
                .map(|extrusion| StandardSurfaceProcedure::Extrusion(Box::new(extrusion)))
        }
        _ => None,
    };
    Ok(procedure.map(StandardSurfaceEvidence::Procedure))
}

/// Map an extrusion over a surface curve to its copy, the surface object
/// `surface_id`. The directrix keeps its parameter, and the sweep distances
/// scale. The parameter of a line is a length, so a scaled line has no copy.
fn copied_extrusion(
    ctx: &DecodeContext<'_>,
    extrusion: ResolvedExtrusionSurface,
    copy: &SurfaceCopy,
    surface_id: u32,
) -> Result<Option<ResolvedExtrusionSurface>, CodecError> {
    let ResolvedExtrusionDirectrix::SurfaceCurve {
        support:
            ResolvedExtrusionSupport {
                surface: SurfaceGeometry::Solved(support),
                ..
            },
        curve: CurveGeometry::Solved(curve),
    } = extrusion.directrix
    else {
        return Ok(None);
    };
    let [parameters, distances] = extrusion.parameter_bounds;
    let scale = copy.scale.get();
    if matches!(curve, SolvedCurveGeometry::Line(_)) && scale.to_bits() != 1.0_f64.to_bits() {
        return Ok(None);
    }
    let curve = curve
        .scaled_owned(ctx, copy.scale)?
        .ok()
        .and_then(|curve| placed_curve(copy.placement, &curve));
    let support = copied_geometry(ctx, support, copy)?;
    let distances =
        IncreasingParameterInterval::new(distances.endpoints().map(|limit| limit * scale));
    let direction = copy.placement.apply_unit_normal(extrusion.direction);
    let (Some(curve), Some(support), Some(distances), Some(direction)) =
        (curve, support, distances, direction)
    else {
        return Ok(None);
    };
    Ok(Some(ResolvedExtrusionSurface {
        surface_object_id: surface_id,
        directrix_object_id: surface_id,
        directrix_parameter_range: extrusion.directrix_parameter_range,
        direction,
        parameter_bounds: [parameters, distances],
        directrix: ResolvedExtrusionDirectrix::SurfaceCurve {
            support: ResolvedExtrusionSupport {
                surface_object_id: surface_id,
                surface: SurfaceGeometry::Solved(support),
            },
            curve: CurveGeometry::Solved(curve),
        },
    }))
}

fn copied_geometry(
    ctx: &DecodeContext<'_>,
    geometry: SolvedSurfaceGeometry,
    copy: &SurfaceCopy,
) -> Result<Option<SolvedSurfaceGeometry>, CodecError> {
    Ok(geometry
        .scaled_owned(ctx, copy.scale)?
        .ok()
        .and_then(|geometry| placed_surface(copy.placement, &geometry)))
}

fn copied_station(
    station: &AdmittedStation,
    scale: PositiveReal,
    placement: Transform,
) -> Option<AdmittedStation> {
    let point = |point: FinitePoint3| placement.apply_point(point.scaled(scale)?.get());
    let vector = |vector: FiniteVector3| {
        let vector = vector.get();
        placement.apply_vector(cadmpeg_ir::math::Vector3::new(
            vector.x * scale.get(),
            vector.y * scale.get(),
            vector.z * scale.get(),
        ))
    };
    let derivative = |derivative: &RollingBallJetDerivative<FiniteReal, FiniteVector3>| {
        Some(RollingBallJetDerivative {
            first_limit: vector(derivative.first_limit)?,
            second_limit: vector(derivative.second_limit)?,
            center: vector(derivative.center)?,
            angle: derivative.angle,
        })
    };
    let site = &station.site;
    Some(RollingBallJetStation {
        knot: station.knot,
        multiplicity: station.multiplicity,
        site: RollingBallJetSite {
            first_limit: point(site.first_limit)?,
            second_limit: point(site.second_limit)?,
            center: point(site.center)?,
            angle: site.angle,
            first_derivative: derivative(&site.first_derivative)?,
            second_derivative: derivative(&site.second_derivative)?,
        },
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::math::Point3;

    use super::{
        copied_evidence, CopiedBase, PositiveReal, ResolvedExtrusionDirectrix,
        ResolvedExtrusionSupport, ResolvedExtrusionSurface, StandardSurfaceEvidence,
        StandardSurfaceProcedure, SurfaceCopy, Transform,
    };
    use crate::families::standard::decode::standard_object_evidence_with_selected_faces;
    use crate::test_support::test_a5a8::a8_freeform_curve_stream;
    use crate::test_support::test_b5::{append_b5_record, b5_closed_triangle_stream};

    #[test]
    fn a_face_takes_the_copy_of_a_surface_of_another_run() {
        let mut copy = vec![0x81, 0xee];
        for bound in [0.0_f64, 0.0, 1.0, 1.0] {
            copy.extend_from_slice(&bound.to_le_bytes());
        }
        copy.extend_from_slice(&[0x05; 4]);
        for value in [
            0.0_f64, 2.0, 0.0, -2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 10.0, 20.0, 30.0,
        ] {
            copy.extend_from_slice(&value.to_le_bytes());
        }
        let mut records = Vec::new();
        append_b5_record(&mut records, 0x3d, 102, &copy);
        append_b5_record(&mut records, 0x5f, 501, &[0x82, 0xe6, 0x18, 231, 3, 0x05]);
        let mut stream = b5_closed_triangle_stream();
        let vertices = stream
            .windows(3)
            .position(|bytes| bytes == [0x05, 0x08, 0x01])
            .expect("vertex run");
        stream.splice(vertices..vertices, records);
        stream.extend_from_slice(&[0; 20]);
        let mut base = a8_freeform_curve_stream();
        base[7..11].copy_from_slice(&110_u32.to_le_bytes());
        stream.extend_from_slice(&base);

        let evidence = crate::test_support::with_service_context(|ctx| {
            standard_object_evidence_with_selected_faces(
                ctx,
                &[stream],
                &HashSet::from([501]),
                &HashSet::new(),
                None,
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("surface evidence");
        assert_eq!(evidence.copied, HashSet::from([501]));
        let Some(StandardSurfaceProcedure::RollingBall {
            carrier_object_id: 102,
            definition,
            ..
        }) = evidence.procedural_surfaces.get(&501)
        else {
            panic!("copied rolling ball");
        };
        let ProceduralSurfaceDefinition::RollingBallJet(jet) = definition.as_ref() else {
            panic!("rolling-ball jet");
        };
        let site = &jet.stations()[0].site;
        for (point, expected) in [
            (site.first_limit, Point3::new(10.0, 22.0, 30.0)),
            (site.second_limit, Point3::new(8.0, 20.0, 30.0)),
            (site.center, Point3::new(10.0, 20.0, 30.0)),
        ] {
            assert!(point.get().distance(expected) <= 1.0e-12);
        }
    }

    #[test]
    fn the_copy_of_an_extrusion_keeps_its_directrix_parameter() {
        use cadmpeg_ir::geometry::analytic::PlaneSurface;
        use cadmpeg_ir::geometry::{
            CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
        };
        use cadmpeg_ir::math::Vector3;
        use cadmpeg_ir::topology::IncreasingParameterInterval;
        use cadmpeg_ir::units::UnitVector3;

        let interval = |limits| IncreasingParameterInterval::new(limits).expect("interval");
        let (x, z) = (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
        let profile = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            1,
            vec![2.0, 2.0, 5.0, 5.0],
            vec![Point3::new(1.0, 0.0, 0.0), Point3::new(4.0, 0.0, 0.0)],
            None,
            false,
        )
        .expect("profile");
        let base = ResolvedExtrusionSurface {
            surface_object_id: 7,
            directrix_object_id: 8,
            directrix_parameter_range: interval([2.0, 5.0]),
            direction: UnitVector3::new(z).expect("direction"),
            parameter_bounds: [interval([2.0, 5.0]), interval([-1.0, 3.0])],
            directrix: ResolvedExtrusionDirectrix::SurfaceCurve {
                support: ResolvedExtrusionSupport {
                    surface_object_id: 9,
                    surface: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                        PlaneSurface::try_new(Point3::new(0.0, 0.0, 0.0), z, x).expect("plane"),
                    )),
                },
                curve: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(profile)),
            },
        };
        let copy = SurfaceCopy {
            base: CopiedBase::Surface(7),
            scale: PositiveReal::new(2.0).expect("scale"),
            placement: Transform::affine([
                [0.0, 0.0, 1.0, 10.0],
                [1.0, 0.0, 0.0, 20.0],
                [0.0, 1.0, 0.0, 30.0],
            ])
            .expect("placement"),
        };
        let evidence = crate::test_support::with_service_context(|ctx| {
            copied_evidence(
                ctx,
                StandardSurfaceEvidence::Procedure(StandardSurfaceProcedure::Extrusion(Box::new(
                    base,
                ))),
                &copy,
                102,
            )
        })
        .expect("copied evidence");
        let Some(StandardSurfaceEvidence::Procedure(StandardSurfaceProcedure::Extrusion(copied))) =
            evidence
        else {
            panic!("copied extrusion");
        };
        assert_eq!(copied.surface_object_id, 102);
        assert_eq!(copied.directrix_parameter_range.endpoints(), [2.0, 5.0]);
        assert_eq!(copied.parameter_bounds[1].endpoints(), [-2.0, 6.0]);
        assert_eq!(*copied.direction.as_raw(), Vector3::new(1.0, 0.0, 0.0));
        let ResolvedExtrusionDirectrix::SurfaceCurve {
            curve: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            ..
        } = &copied.directrix
        else {
            panic!("copied profile");
        };
        let start = curve.control_points()[0].get();
        assert!(start.distance(Point3::new(10.0, 22.0, 30.0)) <= 1.0e-12);
    }
}
