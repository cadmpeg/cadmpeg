//! Sketch record patching in native streams.

use super::SKETCH_POINT_TOLERANCE;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId,
    VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::sketches::{Sketch, SketchGeometry, SketchGeometryDefinition};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, Face, Loop, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::units::FinitePoint2;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;

const EPS_SKETCH_WRITE_GEOMETRY: f64 = 1.0e-9;

/// The namespace every identity a written sketch generates is composed under.
fn sketch_namespace() -> cadmpeg_ir::ids::IdentityNamespace {
    cadmpeg_ir::identity_namespace!("sldprt", "generated", "sketch")
}

pub(super) fn sketch_brep(
    source: &cadmpeg_ir::CadIr,
    sketch: &Sketch,
) -> Result<cadmpeg_ir::CadIr, cadmpeg_core::CodecError> {
    let (origin, normal, u_axis) = sketch
        .resolved_placement()
        .map(|(origin, normal, u_axis)| (origin.get(), normal.get(), u_axis.get()))
        .ok_or_else(|| {
            cadmpeg_core::CodecError::NotImplemented(format!(
                "source-less SLDPRT sketch {} requires resolved model-space placement",
                sketch.id.as_str()
            ))
        })?;
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.tolerances = source.tolerances;
    // The sketch identity is escaped into one key here, once, and every
    // generated id below is that key with a `:`-separated part appended.
    let prefix = cadmpeg_ir::ids::IdentityKey::try_new(
        sketch.id.as_str().replace('%', "%25").replace('#', "%23"),
    )
    .map_err(|error| {
        cadmpeg_core::CodecError::malformed(format_args!(
            "SLDPRT sketch identity is not identity key text: {error}"
        ))
    })?;
    let body_id = BodyId::compose(
        &sketch_namespace(),
        prefix.clone().colon(cadmpeg_ir::identity_key!("body")),
    );
    let region_id = RegionId::compose(
        &sketch_namespace(),
        prefix.clone().colon(cadmpeg_ir::identity_key!("region")),
    );
    let shell_id = ShellId::compose(
        &sketch_namespace(),
        prefix.clone().colon(cadmpeg_ir::identity_key!("shell")),
    );
    let face_id = FaceId::compose(
        &sketch_namespace(),
        prefix.clone().colon(cadmpeg_ir::identity_key!("face")),
    );
    let surface_id = SurfaceId::compose(
        &sketch_namespace(),
        prefix.clone().colon(cadmpeg_ir::identity_key!("surface")),
    );
    let v_axis = normal.cross(u_axis);
    ir.geometry.surfaces.push(Surface {
        id: surface_id.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin, normal, u_axis)
                .map_err(cadmpeg_core::CodecError::malformed)?,
        )),
        source_object: None,
        native_ref: None,
    });
    let ordered_entities = source
        .model
        .sketch_entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id)
        .collect::<Vec<_>>();
    let entities = ordered_entities
        .iter()
        .copied()
        .map(|entity| (entity.id().clone(), entity))
        .collect::<HashMap<_, _>>();
    let referenced = sketch
        .profiles
        .iter()
        .flatten()
        .map(|entity_use| entity_use.entity.clone())
        .collect::<HashSet<_>>();
    if let Some(entity) = ordered_entities.iter().find(|entity| {
        !referenced.contains(entity.id())
            && !matches!(
                *entity.geometry.definition(),
                SketchGeometryDefinition::Point { .. }
            )
    }) {
        return Err(cadmpeg_core::CodecError::NotImplemented(format!(
            "source-less SLDPRT sketch writing cannot encode unprofiled curve {}",
            entity.id()
        )));
    }
    let profiles = sketch.profiles.clone();
    let mut face_loops = Vec::new();
    let mut vertex_by_position = HashMap::<(u64, u64), VertexId>::new();
    let mut vertex_count = 0usize;
    // A curve that bounds several profiles is one edge, used once by each.
    let mut written_edges = HashMap::<&cadmpeg_ir::sketches::SketchEntityId, EdgeId>::new();
    for (profile_index, profile) in profiles.iter().enumerate() {
        let endpoints = profile
            .iter()
            .map(|entity_use| {
                let entity = entities.get(&entity_use.entity).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed(format_args!(
                        "sketch {} references missing entity {}",
                        sketch.id.as_str(),
                        entity_use.entity.as_str()
                    ))
                })?;
                let generated = generated_sketch_curve(&entity.geometry, sketch, v_axis)?;
                Ok(if entity_use.reversed {
                    (generated.end, generated.start)
                } else {
                    (generated.start, generated.end)
                })
            })
            .collect::<Result<Vec<_>, cadmpeg_core::CodecError>>()?;
        if endpoints.iter().enumerate().any(|(index, (_, end))| {
            let (next_start, _) = endpoints[(index + 1) % endpoints.len()];
            !same_sketch_point(*end, next_start)
        }) {
            return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                "source-less SLDPRT sketch profile {profile_index} is not a closed endpoint chain"
            )));
        }
        let loop_id = LoopId::compose(
            &sketch_namespace(),
            prefix
                .clone()
                .colon(cadmpeg_ir::identity_key!("loop"))
                .colon(profile_index),
        );
        face_loops.push(loop_id.clone());
        let mut ring: Option<cadmpeg_ir::topology::LoopRing> = None;
        for (use_index, entity_use) in profile.iter().enumerate() {
            let entity = entities.get(&entity_use.entity).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(format_args!(
                    "sketch {} references missing entity {}",
                    sketch.id.as_str(),
                    entity_use.entity.as_str()
                ))
            })?;
            let coedge_id = CoedgeId::compose(
                &sketch_namespace(),
                prefix
                    .clone()
                    .colon(cadmpeg_ir::identity_key!("coedge"))
                    .colon(profile_index)
                    .colon(use_index),
            );
            let edge_id = if let Some(edge_id) = written_edges.get(&entity_use.entity) {
                edge_id.clone()
            } else {
                let generated = generated_sketch_curve(&entity.geometry, sketch, v_axis)?;
                // A closed curve's seam vertex is its own: a vertex shared with
                // another curve states that the two curves meet there.
                let closed = same_sketch_point(generated.start, generated.end);
                let start_vertex = sketch_vertex(
                    &mut ir,
                    (!closed).then_some(&mut vertex_by_position),
                    &mut vertex_count,
                    &prefix,
                    generated.start,
                    (origin, u_axis, v_axis),
                )?;
                let end_vertex = if closed {
                    start_vertex.clone()
                } else {
                    sketch_vertex(
                        &mut ir,
                        Some(&mut vertex_by_position),
                        &mut vertex_count,
                        &prefix,
                        generated.end,
                        (origin, u_axis, v_axis),
                    )?
                };
                let start_3d = lift_point(generated.start, origin, u_axis, v_axis);
                let end_3d = lift_point(generated.end, origin, u_axis, v_axis);
                let delta = Vector3::new(
                    end_3d.x - start_3d.x,
                    end_3d.y - start_3d.y,
                    end_3d.z - start_3d.z,
                );
                let length = delta.norm();
                if length == 0.0
                    && matches!(
                        *entity.geometry.definition(),
                        SketchGeometryDefinition::Line { .. }
                    )
                {
                    return Err(cadmpeg_core::CodecError::malformed(format_args!(
                        "sketch entity {} has zero length",
                        entity.id()
                    )));
                }
                let curve_id = CurveId::compose(
                    &sketch_namespace(),
                    prefix
                        .clone()
                        .colon(cadmpeg_ir::identity_key!("curve"))
                        .colon(profile_index)
                        .colon(use_index),
                );
                let edge_id = EdgeId::compose(
                    &sketch_namespace(),
                    prefix
                        .clone()
                        .colon(cadmpeg_ir::identity_key!("edge"))
                        .colon(profile_index)
                        .colon(use_index),
                );
                ir.geometry.curves.push(Curve {
                    parameter_range: None,
                    id: curve_id.clone(),
                    geometry: generated.curve,
                    source_object: None,
                    native_ref: None,
                });
                ir.geometry.edges.push(Edge {
                    id: edge_id.clone(),
                    carrier: cadmpeg_ir::topology::EdgeCarrier::new(
                        Some(curve_id),
                        Some(generated.param_range),
                    )
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                    ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                        start_vertex,
                        end_vertex,
                    )),
                    tolerance: None,
                    native_ref: None,
                });
                written_edges.insert(&entity_use.entity, edge_id.clone());
                edge_id
            };
            match &mut ring {
                Some(ring) => ring
                    .try_push(coedge_id.clone())
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                None => ring = Some(cadmpeg_ir::topology::LoopRing::single(coedge_id.clone())),
            }
            ir.geometry.coedges.push(Coedge {
                id: coedge_id.clone(),
                owner_loop: loop_id.clone(),
                edge: edge_id,
                radial_next: coedge_id,
                sense: if entity_use.reversed {
                    Sense::Reversed
                } else {
                    Sense::Forward
                },
                use_curve: None,
                pcurves: Vec::new(),
                native_ref: None,
            });
        }
        ir.geometry.loops.push(Loop {
            id: loop_id,
            face: face_id.clone(),
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(ring.ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("sketch profile has no coedges")
            })?),
            native_ref: None,
        });
    }
    // The coedges of a shared edge are radial partners, in profile order.
    let mut radial = BTreeMap::<EdgeId, Vec<usize>>::new();
    for (index, coedge) in ir.geometry.coedges.iter().enumerate() {
        radial.entry(coedge.edge.clone()).or_default().push(index);
    }
    for uses in radial.values().filter(|uses| uses.len() > 1) {
        for (position, &index) in uses.iter().enumerate() {
            let next = ir.geometry.coedges[uses[(position + 1) % uses.len()]]
                .id
                .clone();
            ir.geometry.coedges[index].radial_next = next;
        }
    }
    for (ordinal, entity) in ordered_entities.iter().enumerate() {
        let SketchGeometryDefinition::Point { position } = *entity.geometry.definition() else {
            continue;
        };
        let point_id = PointId::compose(
            &sketch_namespace(),
            prefix
                .clone()
                .colon(cadmpeg_ir::identity_key!("free-point"))
                .colon(ordinal),
        );
        let vertex_id = VertexId::compose(
            &sketch_namespace(),
            prefix
                .clone()
                .colon(cadmpeg_ir::identity_key!("free-vertex"))
                .colon(ordinal),
        );
        let finite_position = cadmpeg_ir::features::geometry::FinitePoint3::new(lift_point(
            position.get(),
            origin,
            u_axis,
            v_axis,
        ))
        .ok_or(Point::NON_FINITE_POSITION)
        .map_err(cadmpeg_core::CodecError::malformed)?;
        ir.geometry
            .points
            .push(Point::new(point_id.clone(), finite_position, None));
        ir.geometry.vertices.push(Vertex {
            id: vertex_id.clone(),
            point: point_id,
            tolerance: None,
            native_ref: None,
        });
        let edge_id = EdgeId::compose(
            &sketch_namespace(),
            prefix
                .clone()
                .colon(cadmpeg_ir::identity_key!("point-edge"))
                .colon(ordinal),
        );
        let loop_id = LoopId::compose(
            &sketch_namespace(),
            prefix
                .clone()
                .colon(cadmpeg_ir::identity_key!("point-loop"))
                .colon(ordinal),
        );
        let coedge_id = CoedgeId::compose(
            &sketch_namespace(),
            prefix
                .clone()
                .colon(cadmpeg_ir::identity_key!("point-coedge"))
                .colon(ordinal),
        );
        ir.geometry.edges.push(Edge {
            id: edge_id.clone(),
            carrier: cadmpeg_ir::topology::EdgeCarrier::unbounded(None),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                vertex_id.clone(),
                vertex_id,
            )),
            tolerance: None,
            native_ref: None,
        });
        ir.geometry.coedges.push(Coedge {
            id: coedge_id.clone(),
            owner_loop: loop_id.clone(),
            edge: edge_id,
            radial_next: coedge_id.clone(),
            sense: Sense::Forward,
            use_curve: None,
            pcurves: Vec::new(),
            native_ref: None,
        });
        ir.geometry.loops.push(Loop {
            id: loop_id.clone(),
            face: face_id.clone(),
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                cadmpeg_ir::topology::LoopRing::single(coedge_id),
            ),
            native_ref: None,
        });
        face_loops.push(loop_id);
    }
    if face_loops.is_empty() {
        return Err(cadmpeg_core::CodecError::NotImplemented(format!(
            "source-less SLDPRT sketch {} has no profiles",
            sketch.id.as_str()
        )));
    }
    ir.geometry.faces.push(Face {
        id: face_id.clone(),
        shell: shell_id.clone(),
        surface: surface_id,
        sense: Sense::Forward,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(face_loops),
        name: sketch.name.clone(),
        color: None,
        tolerance: None,
        native_ref: None,
    });
    ir.geometry
        .shells
        .push(Shell::new(shell_id.clone(), region_id.clone()));
    ir.geometry.regions.push(Region::new(
        region_id.clone(),
        body_id.clone(),
        vec![shell_id],
    ));
    ir.geometry.bodies.push(Body {
        id: body_id,
        kind: BodyKind::Sheet,
        transform: None,
        name: sketch.name.clone(),
        color: None,
        visible: None,
        native_ref: None,
        unstated: None,
    });
    ir.finalize();
    Ok(ir)
}

struct GeneratedSketchCurve {
    curve: CurveGeometry,
    start: Point2,
    end: Point2,
    param_range: [f64; 2],
}

fn generated_sketch_curve(
    geometry: &SketchGeometry,
    sketch: &Sketch,
    v_axis: Vector3,
) -> Result<GeneratedSketchCurve, cadmpeg_core::CodecError> {
    let (origin, normal, u_axis) = sketch
        .resolved_placement()
        .map(|(origin, normal, u_axis)| (origin.get(), normal.get(), u_axis.get()))
        .ok_or_else(|| {
            cadmpeg_core::CodecError::NotImplemented(format!(
                "source-less SLDPRT sketch {} requires resolved model-space placement",
                sketch.id.as_str()
            ))
        })?;
    let lift = |point| lift_point(point, origin, u_axis, v_axis);
    let vector = |u: f64, v: f64| {
        Vector3::new(
            u_axis.x * u + v_axis.x * v,
            u_axis.y * u + v_axis.y * v,
            u_axis.z * u + v_axis.z * v,
        )
    };
    match geometry.definition() {
        SketchGeometryDefinition::Line { start, end } => {
            let origin = lift(start.get());
            let target = lift(end.get());
            let delta = Vector3::new(
                target.x - origin.x,
                target.y - origin.y,
                target.z - origin.z,
            );
            let length = delta.norm();
            if length == 0.0 {
                return Err(cadmpeg_core::CodecError::Malformed(
                    "source-less SLDPRT sketch contains a zero-length line".into(),
                ));
            }
            Ok(GeneratedSketchCurve {
                curve: CurveGeometry::Solved(SolvedCurveGeometry::Line(cadmpeg_ir::geometry::analytic::LineCurve::try_new(origin, Vector3::new(
                        delta.x / length,
                        delta.y / length,
                        delta.z / length,
                    )).map_err(cadmpeg_core::CodecError::malformed)?)),
                start: start.get(),
                end: end.get(),
                param_range: [0.0, length],
            })
        }
        SketchGeometryDefinition::Circle { center, radius } => {
            let point = offset_point(center.get(), Point2::new(radius.get(), 0.0));
            Ok(GeneratedSketchCurve {
                curve: CurveGeometry::Solved(
                    SolvedCurveGeometry::Circle(
                        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                            lift(center.get()), normal, u_axis, radius.get()
                        ).map_err(cadmpeg_core::CodecError::malformed)?
                    )
                ),
                start: point,
                end: point,
                param_range: [0.0, std::f64::consts::TAU],
            })
        }
        SketchGeometryDefinition::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => Ok(GeneratedSketchCurve {
            curve: CurveGeometry::Solved(
                SolvedCurveGeometry::Circle(
                    cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                        lift(center.get()), normal, u_axis, radius.get()
                    ).map_err(cadmpeg_core::CodecError::malformed)?
                )
            ),
            start: offset_point(center.get(), polar(radius.get(), start_angle.get())),
            end: offset_point(center.get(), polar(radius.get(), end_angle.get())),
            param_range: [start_angle.get(), end_angle.get()],
        }),
        SketchGeometryDefinition::Ellipse {
            center,
            major_angle,
            radii,
            bounds,
        } => {
            let major_radius = radii.major();
            let minor_radius = radii.minor();
            let point = |parameter: f64| {
                Point2::new(
                    center.u + major_angle.get().cos() * major_radius.get() * parameter.cos()
                        - major_angle.get().sin() * minor_radius.get() * parameter.sin(),
                    center.v
                        + major_angle.get().sin() * major_radius.get() * parameter.cos()
                        + major_angle.get().cos() * minor_radius.get() * parameter.sin(),
                )
            };
            let [start, end] = bounds
                .as_ref()
                .map_or([0.0, std::f64::consts::TAU], |[start, end]| {
                    [start.get(), end.get()]
                });
            let full = bounds.is_none();
            let frame = cadmpeg_ir::units::OrthonormalFrame3::new(
                normal,
                vector(major_angle.get().cos(), major_angle.get().sin()),
            )
            .ok_or_else(|| cadmpeg_core::CodecError::malformed("EllipseCurve.axis/major_direction must form an orthonormal frame"))?;
            let center_3d = cadmpeg_ir::features::geometry::FinitePoint3::new(lift(center.get()))
                .ok_or_else(|| cadmpeg_core::CodecError::malformed("EllipseCurve.center must be finite"))?;
            Ok(GeneratedSketchCurve {
                curve: CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(cadmpeg_ir::geometry::analytic::EllipseCurve::new(center_3d, frame, *radii))),
                start: point(start),
                end: if full { point(start) } else { point(end) },
                param_range: [start, end],
            })
        }
        SketchGeometryDefinition::Nurbs { curve } => {
            if curve.periodic() {
                return Err(cadmpeg_core::CodecError::NotImplemented(
                    "source-less SLDPRT sketch writing requires a non-periodic NURBS with at least two poles".into(),
                ));
            }
            let control_points = curve.control_points();
            let start = control_points[0];
            let end = control_points[control_points.len() - 1];
            let knots = curve.knots();
            Ok(GeneratedSketchCurve {
                curve: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve.lift(lift).map_err(|error| {
                    cadmpeg_core::CodecError::malformed(format_args!(
                        "source-less SLDPRT sketch NURBS lift is invalid: {error}"
                    ))
                })?)),
                start: start.get(),
                end: end.get(),
                param_range: [knots[cadmpeg_core::decode::index_from_u32(curve.degree())], knots[control_points.len()]],
            })
        }
        SketchGeometryDefinition::Point { .. }
        | SketchGeometryDefinition::Text { .. }
        | SketchGeometryDefinition::ReferenceLine { .. }
        | SketchGeometryDefinition::Hyperbola { .. }
        | SketchGeometryDefinition::Parabola { .. }
        | SketchGeometryDefinition::ExternalReference { .. }
        | SketchGeometryDefinition::Native { .. } => Err(
            cadmpeg_core::CodecError::NotImplemented(
                "source-less SLDPRT sketch writing does not support point or native-only profile entities".into(),
            ),
        ),
    }
}

/// The vertex at `position`: the one of `shared` there, else a new one, which
/// joins `shared` when it is given.
fn sketch_vertex(
    ir: &mut cadmpeg_ir::CadIr,
    shared: Option<&mut HashMap<(u64, u64), VertexId>>,
    count: &mut usize,
    prefix: &cadmpeg_ir::ids::IdentityKey,
    position: Point2,
    (origin, u_axis, v_axis): (Point3, Vector3, Vector3),
) -> Result<VertexId, cadmpeg_core::CodecError> {
    if let Some((_, id)) = shared.as_ref().and_then(|vertices| {
        vertices.iter().find(|((u, v), _)| {
            same_sketch_point(
                Point2::new(f64::from_bits(*u), f64::from_bits(*v)),
                position,
            )
        })
    }) {
        return Ok(id.clone());
    }
    let key = (position.u.to_bits(), position.v.to_bits());
    let ordinal = *count;
    *count = ordinal.checked_add(1).ok_or_else(|| {
        cadmpeg_core::CodecError::malformed("source-less SLDPRT sketch vertex count overflows")
    })?;
    let point_id = PointId::compose(
        &sketch_namespace(),
        prefix
            .clone()
            .colon(cadmpeg_ir::identity_key!("point"))
            .colon(ordinal),
    );
    let vertex_id = VertexId::compose(
        &sketch_namespace(),
        prefix
            .clone()
            .colon(cadmpeg_ir::identity_key!("vertex"))
            .colon(ordinal),
    );
    let finite_position = cadmpeg_ir::features::geometry::FinitePoint3::new(lift_point(
        position, origin, u_axis, v_axis,
    ))
    .ok_or(Point::NON_FINITE_POSITION)
    .map_err(cadmpeg_core::CodecError::malformed)?;
    ir.geometry
        .points
        .push(Point::new(point_id.clone(), finite_position, None));
    ir.geometry.vertices.push(Vertex {
        id: vertex_id.clone(),
        point: point_id,
        tolerance: None,
        native_ref: None,
    });
    if let Some(vertices) = shared {
        vertices.insert(key, vertex_id.clone());
    }
    Ok(vertex_id)
}

pub(super) fn same_sketch_point(left: Point2, right: Point2) -> bool {
    (left.u - right.u).abs() <= SKETCH_POINT_TOLERANCE
        && (left.v - right.v).abs() <= SKETCH_POINT_TOLERANCE
}

pub(super) fn sketch_geometry_differs(
    ir: &cadmpeg_ir::CadIr,
    native: &crate::native::SldprtNative,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<bool, cadmpeg_core::CodecError> {
    use cadmpeg_core::decode::View;

    let mut sketches_by_lane = HashMap::<&str, Vec<_>>::new();
    for sketch in &ir.model.sketches {
        if let (Some(lane_id), Some(placement)) =
            (sketch.native_ref.as_deref(), sketch.resolved_placement())
        {
            sketches_by_lane
                .entry(lane_id)
                .or_default()
                .push((sketch, placement));
        }
    }
    for lane in &native.feature_input_lanes {
        let Some(sketches) = sketches_by_lane.get(lane.id.as_str()) else {
            continue;
        };
        let sketch_ids = sketches
            .iter()
            .map(|(sketch, _)| &sketch.id)
            .collect::<HashSet<_>>();
        let streams = crate::parasolid::extract_streams_with_offsets(&lane.native_payload, ctx)?;
        let tables = streams
            .streams
            .iter()
            .map(|stream| {
                let body = stream
                    .payload
                    .get(stream.header.body_offset..)
                    .unwrap_or_default();
                (body, crate::brep::topology::scan(body))
            })
            .collect::<Vec<_>>();
        let mut wanted = HashSet::<usize>::new();
        for entity in ir
            .model
            .sketch_entities
            .iter()
            .filter(|entity| sketch_ids.contains(&entity.sketch))
        {
            if matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Circle { .. }
                    | SketchGeometryDefinition::Arc { .. }
                    | SketchGeometryDefinition::Ellipse { .. }
                    | SketchGeometryDefinition::Nurbs { .. }
            ) {
                if let Some((ordinal, _)) = entity
                    .geometry_ref
                    .as_deref()
                    .and_then(|reference| parse_point_ref(reference).ok())
                {
                    wanted.insert(ordinal);
                }
            }
        }
        let mut carriers = HashMap::new();
        for ordinal in wanted {
            if let Some((body, _)) = tables.get(ordinal) {
                carriers.insert(ordinal, crate::brep::CurveLookup::new(ctx, body)?);
            }
        }
        for (sketch, (origin, normal, u_axis)) in sketches {
            let v_axis = normal.get().cross(u_axis.get());
            for entity in ir
                .model
                .sketch_entities
                .iter()
                .filter(|entity| entity.sketch == sketch.id)
            {
                let carrier = || -> Option<&CurveGeometry> {
                    let (ordinal, attr) = entity
                        .geometry_ref
                        .as_deref()
                        .and_then(|reference| parse_point_ref(reference).ok())?;
                    carriers.get(&ordinal)?.get(attr)
                };
                let points = match entity.geometry.definition() {
                    SketchGeometryDefinition::Point { position } => [Some(position.get()), None],
                    SketchGeometryDefinition::Line { start, end } => {
                        [Some(start.get()), Some(end.get())]
                    }
                    SketchGeometryDefinition::Circle { center, radius }
                    | SketchGeometryDefinition::Arc { center, radius, .. } => {
                        let Some(carrier) = carrier() else {
                            continue;
                        };
                        if let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = carrier
                        {
                            let desired =
                                lift_point(center.get(), origin.get(), u_axis.get(), v_axis);
                            if Point3::distance(circle.center().get(), desired)
                                > EPS_SKETCH_WRITE_GEOMETRY
                                || (circle.radius().get() - radius.get()).abs()
                                    > EPS_SKETCH_WRITE_GEOMETRY
                            {
                                return Ok(true);
                            }
                        }
                        bounded_endpoints(&entity.geometry)
                            .map_or([None, None], |[start, end]| [Some(start), Some(end)])
                    }
                    SketchGeometryDefinition::Ellipse {
                        center,
                        major_angle,
                        radii,
                        ..
                    } => {
                        let Some(carrier) = carrier() else {
                            continue;
                        };
                        if let CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)) =
                            carrier
                        {
                            let desired =
                                lift_point(center.get(), origin.get(), u_axis.get(), v_axis);
                            let direction = u_axis.get().scale(major_angle.get().cos())
                                + v_axis.scale(major_angle.get().sin());
                            if !ellipse_carrier_matches(ellipse, desired, direction, *radii) {
                                return Ok(true);
                            }
                        }
                        bounded_endpoints(&entity.geometry)
                            .map_or([None, None], |[start, end]| [Some(start), Some(end)])
                    }
                    SketchGeometryDefinition::Nurbs { curve } => {
                        let Some(carrier) = carrier() else {
                            continue;
                        };
                        if let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(native_curve)) =
                            carrier
                        {
                            let desired_points = curve.control_points();
                            let native_points = native_curve.control_points();
                            if curve.degree() != native_curve.degree()
                                || curve.knots() != native_curve.knots()
                                || curve.weights() != native_curve.weights()
                                || curve.periodic() != native_curve.periodic()
                                || desired_points.len() != native_points.len()
                                || desired_points.iter().zip(&native_points).any(
                                    |(desired, current)| {
                                        let desired = lift_point(
                                            desired.get(),
                                            origin.get(),
                                            u_axis.get(),
                                            v_axis,
                                        );
                                        Point3::distance(current.get(), desired)
                                            > EPS_SKETCH_WRITE_GEOMETRY
                                    },
                                )
                            {
                                return Ok(true);
                            }
                        }
                        bounded_endpoints(&entity.geometry)
                            .map_or([None, None], |[start, end]| [Some(start), Some(end)])
                    }
                    _ => continue,
                };
                for (reference, point) in entity
                    .endpoint_refs
                    .iter()
                    .zip(points.into_iter().flatten())
                {
                    let Ok((ordinal, attr)) = parse_point_ref(reference) else {
                        continue;
                    };
                    let Some((body, tables)) = tables.get(ordinal) else {
                        continue;
                    };
                    let Some(point_record) = tables.points().get(&attr) else {
                        continue;
                    };
                    let at = point_record.xyz_offset;
                    let (Some(x), Some(y), Some(z)) = (
                        View::f64_be_at(body, at),
                        View::f64_be_at(body, at + 8),
                        View::f64_be_at(body, at + 16),
                    ) else {
                        continue;
                    };
                    let desired = lift_point(point, origin.get(), u_axis.get(), v_axis);
                    let current = Point3::new(x * 1000.0, y * 1000.0, z * 1000.0);
                    if Point3::distance(current, desired) > EPS_SKETCH_WRITE_GEOMETRY {
                        return Ok(true);
                    }
                }
            }
        }
    }
    Ok(false)
}

pub(super) fn patch_line_profiles(
    ir: &cadmpeg_ir::CadIr,
    native: &mut crate::native::SldprtNative,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    source: Option<&crate::container::ContainerScan<'_>>,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut requested = BTreeMap::<(String, usize, u32), Point3>::new();
    let mut streams = BTreeMap::<(String, usize), StreamPatches>::new();
    for sketch in &ir.model.sketches {
        let lane_id = sketch.native_ref.as_ref().ok_or_else(|| {
            cadmpeg_core::CodecError::NotImplemented(
                "SLDPRT sketch write-back requires native sketch provenance".into(),
            )
        })?;
        let (origin, normal, u_axis) = sketch.resolved_placement().ok_or_else(|| {
            cadmpeg_core::CodecError::NotImplemented(format!(
                "SLDPRT sketch write-back requires resolved placement for {}",
                sketch.id.as_str()
            ))
        })?;
        let v_axis = normal.get().cross(u_axis.get());
        for entity in ir
            .model
            .sketch_entities
            .iter()
            .filter(|entity| entity.sketch == sketch.id)
        {
            if entity.endpoint_refs.len() != 2 {
                return Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "SLDPRT sketch entity {} lacks two endpoint references",
                    entity.id()
                )));
            }
            match entity.geometry.definition() {
                SketchGeometryDefinition::Point { position } => {
                    let reference = &entity.endpoint_refs[0];
                    let (stream, attr) = parse_point_ref(reference)?;
                    let point = lift_point(position.get(), origin.get(), u_axis.get(), v_axis);
                    let key = (lane_id.clone(), stream, attr);
                    if let Some(previous) = requested.insert(key, point) {
                        if Point3::distance(previous, point) > EPS_SKETCH_WRITE_GEOMETRY {
                            return Err(cadmpeg_core::CodecError::malformed(format_args!(
                                "SLDPRT shared sketch point {reference} has conflicting positions"
                            )));
                        }
                    }
                }
                SketchGeometryDefinition::Line { start, end } => {
                    for (reference, point) in entity.endpoint_refs.iter().zip([start, end]) {
                        let (stream, attr) = parse_point_ref(reference)?;
                        let point = lift_point(point.get(), origin.get(), u_axis.get(), v_axis);
                        let key = (lane_id.clone(), stream, attr);
                        if let Some(previous) = requested.insert(key, point) {
                            if Point3::distance(previous, point) > EPS_SKETCH_WRITE_GEOMETRY {
                                return Err(cadmpeg_core::CodecError::malformed(format_args!(
                                    "SLDPRT shared sketch point {reference} has conflicting positions"
                                )));
                            }
                        }
                    }
                }
                _ => {
                    let geometry = &entity.geometry;
                    let patch_geometry = PatchCurve::try_from(geometry)?;
                    let geometry_ref = entity.geometry_ref.as_deref().ok_or_else(|| {
                        cadmpeg_core::CodecError::Malformed(
                            "SLDPRT sketch curve lacks native carrier provenance".into(),
                        )
                    })?;
                    let (stream, carrier_attr) = parse_point_ref(geometry_ref)?;
                    let (_, start_attr) = parse_point_ref(&entity.endpoint_refs[0])?;
                    let (_, end_attr) = parse_point_ref(&entity.endpoint_refs[1])?;
                    if let Some(endpoints) = bounded_endpoints(geometry) {
                        for (reference, point) in entity.endpoint_refs.iter().zip(endpoints) {
                            let (point_stream, attr) = parse_point_ref(reference)?;
                            let point = lift_point(point, origin.get(), u_axis.get(), v_axis);
                            let key = (lane_id.clone(), point_stream, attr);
                            if let Some(previous) = requested.insert(key, point) {
                                if Point3::distance(previous, point) > EPS_SKETCH_WRITE_GEOMETRY {
                                    return Err(cadmpeg_core::CodecError::malformed(format_args!(
                                        "SLDPRT shared sketch point {reference} has conflicting positions"
                                    )));
                                }
                            }
                        }
                    }
                    streams
                        .entry((lane_id.clone(), stream))
                        .or_default()
                        .curves
                        .push(CurvePatch {
                            carrier_attr,
                            start_attr,
                            end_attr,
                            geometry: patch_geometry,
                            origin,
                            u_axis,
                            v_axis,
                        });
                }
            }
        }
    }
    for ((lane_id, stream, attr), point) in requested {
        streams
            .entry((lane_id, stream))
            .or_default()
            .points
            .push((attr, [point.x * 0.001, point.y * 0.001, point.z * 0.001]));
    }
    let mut lanes = BTreeMap::<_, Vec<_>>::new();
    for ((lane, ordinal), patches) in streams {
        lanes.entry(lane).or_default().push((ordinal, patches));
    }
    for (lane_id, patches) in lanes {
        let lane = native
            .feature_input_lanes
            .iter_mut()
            .find(|lane| lane.id == lane_id)
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(format_args!(
                    "SLDPRT sketch lane {lane_id} is missing"
                ))
            })?;
        let ordinal = lane_id
            .rsplit_once('#')
            .and_then(|(_, ordinal)| ordinal.parse().ok());
        let existing = source.and_then(|source| {
            source.sections().find(|member| {
                Some(member.ordinal()) == ordinal
                    && member.payload() == lane.native_payload.as_slice()
            })
        });
        let arena = cadmpeg_core::decode::DecodeArena::new();
        ctx.with_arena(&arena, |ctx| {
            let extracted;
            let streams = if let Some(member) = existing {
                member.ps_streams()
            } else {
                ctx.charge_input(
                    cadmpeg_core::decode::u64_from_index(lane.native_payload.len()),
                    "SLDPRT sketch lane payload",
                )?;
                extracted =
                    crate::parasolid::extract_streams_with_offsets(&lane.native_payload, ctx)?;
                &extracted.streams
            };
            for (ordinal, patches) in patches.into_iter().rev() {
                let stream = streams.get(ordinal).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("SLDPRT sketch stream is missing")
                })?;
                edit_stream(ctx, &mut lane.native_payload, stream, &patches)?;
            }
            Ok::<_, cadmpeg_core::CodecError>(())
        })?;
    }
    Ok(())
}

/// The edits of one stream: its points in metres, then its curves in
/// sketch order.
#[derive(Default)]
struct StreamPatches {
    points: Vec<(u32, [f64; 3])>,
    curves: Vec<CurvePatch>,
}

fn bounded_endpoints(geometry: &SketchGeometry) -> Option<[Point2; 2]> {
    match geometry.definition() {
        SketchGeometryDefinition::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => Some([
            offset_point(center.get(), polar(radius.get(), start_angle.get())),
            offset_point(center.get(), polar(radius.get(), end_angle.get())),
        ]),
        SketchGeometryDefinition::Ellipse {
            center,
            major_angle,
            radii,
            bounds: Some([start, end]),
        } => {
            let major_radius = radii.major();
            let minor_radius = radii.minor();
            let point = |parameter: f64| {
                Point2::new(
                    center.u + major_angle.get().cos() * major_radius.get() * parameter.cos()
                        - major_angle.get().sin() * minor_radius.get() * parameter.sin(),
                    center.v
                        + major_angle.get().sin() * major_radius.get() * parameter.cos()
                        + major_angle.get().cos() * minor_radius.get() * parameter.sin(),
                )
            };
            Some([point(start.get()), point(end.get())])
        }
        SketchGeometryDefinition::Nurbs { curve } if !curve.periodic() => {
            let control_points = curve.control_points();
            Some([
                control_points[0].get(),
                control_points[control_points.len() - 1].get(),
            ])
        }
        _ => None,
    }
}

enum PatchCurve {
    Circle {
        center: FinitePoint2,
        radius: PositiveLength,
    },
    Arc {
        center: FinitePoint2,
        radius: PositiveLength,
        start_angle: Angle,
        end_angle: Angle,
    },
    Ellipse(PatchEllipse),
    Nurbs(cadmpeg_ir::geometry::pcurve::PcurveNurbs),
}

struct PatchEllipse {
    center: FinitePoint2,
    major_angle: Angle,
    radii: cadmpeg_ir::sketches::OrderedMajorRadius,
    bounds: Option<[Angle; 2]>,
}

impl TryFrom<&SketchGeometry> for PatchCurve {
    type Error = cadmpeg_core::CodecError;

    fn try_from(geometry: &SketchGeometry) -> Result<Self, Self::Error> {
        match geometry.definition() {
            SketchGeometryDefinition::Circle { center, radius } => Ok(Self::Circle {
                center: *center,
                radius: *radius,
            }),
            SketchGeometryDefinition::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => Ok(Self::Arc {
                center: *center,
                radius: *radius,
                start_angle: *start_angle,
                end_angle: *end_angle,
            }),
            SketchGeometryDefinition::Ellipse {
                center,
                major_angle,
                radii,
                bounds,
            } => Ok(Self::Ellipse(PatchEllipse {
                center: *center,
                major_angle: *major_angle,
                radii: *radii,
                bounds: *bounds,
            })),
            SketchGeometryDefinition::Nurbs { curve } => Ok(Self::Nurbs(curve.clone())),
            _ => Err(cadmpeg_core::CodecError::NotImplemented(
                "SLDPRT sketch write-back does not support this curve family".into(),
            )),
        }
    }
}

struct CurvePatch {
    carrier_attr: u32,
    start_attr: u32,
    end_attr: u32,
    geometry: PatchCurve,
    origin: cadmpeg_ir::features::geometry::FinitePoint3,
    u_axis: cadmpeg_ir::features::geometry::FiniteVector3,
    v_axis: Vector3,
}

fn parse_point_ref(reference: &str) -> Result<(usize, u32), cadmpeg_core::CodecError> {
    let (stream, id) = reference.split_once(':').ok_or_else(|| {
        cadmpeg_core::CodecError::malformed(format_args!(
            "invalid SLDPRT sketch endpoint reference {reference}"
        ))
    })?;
    let attr = id.rsplit('#').next().and_then(|value| value.parse().ok());
    match (stream.parse().ok(), attr) {
        (Some(stream), Some(attr)) => Ok((stream, attr)),
        _ => Err(cadmpeg_core::CodecError::malformed(format_args!(
            "invalid SLDPRT sketch endpoint reference {reference}"
        ))),
    }
}

fn lift_point(point: Point2, origin: Point3, u_axis: Vector3, v_axis: Vector3) -> Point3 {
    Point3::new(
        origin.x + point.u * u_axis.x + point.v * v_axis.x,
        origin.y + point.u * u_axis.y + point.v * v_axis.y,
        origin.z + point.u * u_axis.z + point.v * v_axis.z,
    )
}

fn patch_direct_curve_body(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    body: &mut [u8],
    request: &CurvePatch,
) -> Result<(), cadmpeg_core::CodecError> {
    let (center_2d, radius, angles) = match &request.geometry {
        PatchCurve::Circle { center, radius } => (*center, *radius, None),
        PatchCurve::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => (*center, *radius, Some((*start_angle, *end_angle))),
        PatchCurve::Ellipse(ellipse) => return patch_direct_ellipse(ctx, body, request, ellipse),
        PatchCurve::Nurbs(curve) => return patch_direct_nurbs(ctx, body, request, curve),
    };
    let frame = match crate::brep::curve_by_attr(ctx, body, request.carrier_attr)? {
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve))) => {
            *circle_curve.frame()
        }
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_))) => {
            return Err(cadmpeg_core::CodecError::Malformed(
                "SLDPRT sketch carrier family changed".into(),
            ));
        }
        _ => {
            return Err(cadmpeg_core::CodecError::Malformed(
                "SLDPRT sketch analytic carrier is missing".into(),
            ));
        }
    };
    let center = cadmpeg_ir::features::geometry::FinitePoint3::new(lift_point(
        center_2d.get(),
        request.origin.get(),
        request.u_axis.get(),
        request.v_axis,
    ))
    .ok_or_else(|| cadmpeg_core::CodecError::malformed("CircleCurve.center must be finite"))?;
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::new(center, frame, radius),
    ));
    let (_, values) = crate::writer::curve_values(&curve, 0.001)?;
    if !crate::brep::patch_compact_values(ctx, body, request.carrier_attr, &values)? {
        return Err(cadmpeg_core::CodecError::Malformed(
            "SLDPRT sketch circle carrier cannot be patched".into(),
        ));
    }
    let center_2d = center_2d.get();
    let radius = radius.get();
    let endpoints = angles.map_or(
        [offset_point(center_2d, polar(radius, 0.0)); 2],
        |(start, end)| {
            [
                offset_point(center_2d, polar(radius, start.get())),
                offset_point(center_2d, polar(radius, end.get())),
            ]
        },
    );
    for (attr, endpoint) in [request.start_attr, request.end_attr]
        .into_iter()
        .zip(endpoints)
    {
        let point = lift_point(
            endpoint,
            request.origin.get(),
            request.u_axis.get(),
            request.v_axis,
        );
        if !crate::brep::topology::patch_point(
            body,
            attr,
            [point.x * 0.001, point.y * 0.001, point.z * 0.001],
        ) {
            return Err(cadmpeg_core::CodecError::Malformed(
                "SLDPRT sketch curve endpoint is missing".into(),
            ));
        }
    }
    Ok(())
}

/// Applies `edit` to the body of stream `stream_ordinal` of `payload`. The
/// read of `payload` charges `ctx`.
fn edit_stream(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    payload: &mut Vec<u8>,
    stream: &crate::parasolid::ExtractedStream,
    patches: &StreamPatches,
) -> Result<(), cadmpeg_core::CodecError> {
    use crate::parasolid::StreamCarrier;
    let body_offset = stream.header.body_offset;
    let edit_body = |body: &mut [u8]| {
        crate::brep::topology::patch_points(body, &patches.points).map_err(|attr| {
            cadmpeg_core::CodecError::malformed(format_args!(
                "SLDPRT sketch point {attr} is missing"
            ))
        })?;
        patches
            .curves
            .iter()
            .try_for_each(|request| patch_direct_curve_body(ctx, body, request))
    };

    let span = match &stream.carrier {
        StreamCarrier::Direct => {
            let start = stream.offset + body_offset;
            let end = stream.offset + stream.payload.len();
            let body = payload.get_mut(start..end).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("SLDPRT direct sketch stream leaves its lane")
            })?;
            return edit_body(body);
        }
        StreamCarrier::Zlib(span) => span.clone(),
        StreamCarrier::Wrapped { frame, .. } => {
            frame.start + crate::layout::parasolid_chain_frame_header::LEN..frame.end
        }
        StreamCarrier::Unwritable => {
            return Err(cadmpeg_core::CodecError::NotImplemented(
                "SLDPRT sketch stream has no independently writable frame".into(),
            ));
        }
    };
    let mut inflated = stream.payload.clone();
    edit_body(&mut inflated[body_offset..])?;
    if inflated == stream.payload {
        return Ok(());
    }
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&inflated)?;
    let compressed = encoder.finish()?;

    if let StreamCarrier::Wrapped {
        frame,
        chain_len_at,
    } = &stream.carrier
    {
        let size = u32::try_from(compressed.len()).map_err(|_| {
            cadmpeg_core::CodecError::malformed(
                "SLDPRT sketch compressed member exceeds its size field",
            )
        })?;
        let at = frame.start + crate::layout::parasolid_chain_frame_header::ZLIB_MEMBER_SIZE;
        payload[at..at + 4].copy_from_slice(&size.to_le_bytes());
        if let Some(at) = *chain_len_at {
            let old = cadmpeg_core::decode::View::u32_le_at(payload, at).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("SLDPRT sketch chain length is missing")
            })?;
            let length = u64::from(old)
                .checked_sub(cadmpeg_core::decode::u64_from_index(span.len()))
                .and_then(|len| len.checked_add(u64::from(size)))
                .and_then(|len| u32::try_from(len).ok())
                .ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed(
                        "SLDPRT sketch chain exceeds its length field",
                    )
                })?;
            payload[at..at + 4].copy_from_slice(&length.to_le_bytes());
        }
    }
    payload.splice(span, compressed);
    Ok(())
}

fn patch_direct_nurbs(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    body: &mut [u8],
    request: &CurvePatch,
    curve: &cadmpeg_ir::geometry::pcurve::PcurveNurbs,
) -> Result<(), cadmpeg_core::CodecError> {
    let curve = curve
        .lift(|point| {
            lift_point(
                point,
                request.origin.get(),
                request.u_axis.get(),
                request.v_axis,
            )
        })
        .map_err(|error| {
            cadmpeg_core::CodecError::malformed(format_args!(
                "SLDPRT sketch NURBS lift is invalid: {error}"
            ))
        })?;
    if !crate::brep::patch_nurbs_by_attr(ctx, body, request.carrier_attr, &curve)? {
        return Err(cadmpeg_core::CodecError::NotImplemented(
            "SLDPRT sketch NURBS edit changes native storage shape".into(),
        ));
    }
    Ok(())
}

fn patch_direct_ellipse(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    body: &mut [u8],
    request: &CurvePatch,
    ellipse: &PatchEllipse,
) -> Result<(), cadmpeg_core::CodecError> {
    let existing = match crate::brep::curve_by_attr(ctx, body, request.carrier_attr)? {
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve))) => ellipse_curve,
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))) => {
            return Err(cadmpeg_core::CodecError::Malformed(
                "SLDPRT sketch carrier family changed".into(),
            ));
        }
        _ => {
            return Err(cadmpeg_core::CodecError::Malformed(
                "SLDPRT sketch analytic carrier is missing".into(),
            ));
        }
    };
    let PatchEllipse {
        center,
        major_angle,
        radii,
        bounds,
    } = *ellipse;
    let center_3d = lift_point(
        center.get(),
        request.origin.get(),
        request.u_axis.get(),
        request.v_axis,
    );
    let major_angle_value = major_angle.get();
    let u_axis = request.u_axis.get();
    let major_direction = Vector3::new(
        u_axis.x * major_angle_value.cos() + request.v_axis.x * major_angle_value.sin(),
        u_axis.y * major_angle_value.cos() + request.v_axis.y * major_angle_value.sin(),
        u_axis.z * major_angle_value.cos() + request.v_axis.z * major_angle_value.sin(),
    );
    if !ellipse_carrier_matches(&existing, center_3d, major_direction, radii) {
        let frame = cadmpeg_ir::units::UnitVector3::new(major_direction)
            .and_then(|major_direction| {
                cadmpeg_ir::units::OrthonormalFrame3::from_units(
                    *existing.frame().axis(),
                    major_direction,
                )
            })
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(
                    "EllipseCurve.axis/major_direction must form an orthonormal frame",
                )
            })?;
        let center_3d =
            cadmpeg_ir::features::geometry::FinitePoint3::new(center_3d).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("EllipseCurve.center must be finite")
            })?;
        let curve = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
            cadmpeg_ir::geometry::analytic::EllipseCurve::new(center_3d, frame, radii),
        ));
        let (_, values) = crate::writer::curve_values(&curve, 0.001)?;
        if !crate::brep::patch_compact_values(ctx, body, request.carrier_attr, &values)? {
            return Err(cadmpeg_core::CodecError::Malformed(
                "SLDPRT sketch ellipse carrier cannot be patched".into(),
            ));
        }
    }
    let parameters = bounds.map_or([0.0, 0.0], |bounds| bounds.map(Angle::get));
    let center = center.get();
    let major_radius = radii.major().get();
    let minor_radius = radii.minor().get();
    for (attr, parameter) in [request.start_attr, request.end_attr]
        .into_iter()
        .zip(parameters)
    {
        let local = Point2::new(
            center.u + major_angle_value.cos() * major_radius * parameter.cos()
                - major_angle_value.sin() * minor_radius * parameter.sin(),
            center.v
                + major_angle_value.sin() * major_radius * parameter.cos()
                + major_angle_value.cos() * minor_radius * parameter.sin(),
        );
        let point = lift_point(
            local,
            request.origin.get(),
            request.u_axis.get(),
            request.v_axis,
        );
        if !patch_sketch_point(body, attr, point) {
            return Err(cadmpeg_core::CodecError::Malformed(
                "SLDPRT sketch ellipse endpoint is missing".into(),
            ));
        }
    }
    Ok(())
}

fn ellipse_carrier_matches(
    ellipse: &cadmpeg_ir::geometry::analytic::EllipseCurve,
    center: Point3,
    direction: Vector3,
    radii: cadmpeg_ir::sketches::OrderedMajorRadius,
) -> bool {
    let axis = *ellipse.frame().reference().as_raw();
    Point3::distance(ellipse.center().get(), center) <= EPS_SKETCH_WRITE_GEOMETRY
        && (ellipse.major_radius().get() - radii.major().get()).abs() <= EPS_SKETCH_WRITE_GEOMETRY
        && (ellipse.minor_radius().get() - radii.minor().get()).abs() <= EPS_SKETCH_WRITE_GEOMETRY
        && ((radii.major().get() - radii.minor().get()).abs() <= EPS_SKETCH_WRITE_GEOMETRY
            || 1.0 - direction.dot(axis).abs() <= EPS_SKETCH_WRITE_GEOMETRY)
}

fn patch_sketch_point(body: &mut [u8], attr: u32, point: Point3) -> bool {
    use cadmpeg_core::decode::View;

    let tables = crate::brep::topology::scan(body);
    let Some(record) = tables.points().get(&attr) else {
        return false;
    };
    let at = record.xyz_offset;
    let (Some(x), Some(y), Some(z)) = (
        View::f64_be_at(body, at),
        View::f64_be_at(body, at + 8),
        View::f64_be_at(body, at + 16),
    ) else {
        return false;
    };
    let current = Point3::new(x * 1000.0, y * 1000.0, z * 1000.0);
    Point3::distance(current, point) <= EPS_SKETCH_WRITE_GEOMETRY
        || crate::brep::topology::patch_point_values(
            body,
            at,
            [x, y, z],
            [point.x * 0.001, point.y * 0.001, point.z * 0.001],
        )
}

fn polar(radius: f64, angle: f64) -> Point2 {
    Point2::new(radius * angle.cos(), radius * angle.sin())
}

fn offset_point(origin: Point2, delta: Point2) -> Point2 {
    Point2::new(origin.u + delta.u, origin.v + delta.v)
}
