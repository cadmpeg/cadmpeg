//! Sketch projection from B-rep geometry.

use super::assembly::contains_ascii_case_insensitive;
use super::names::configuration;
use super::sketch_edges::{
    nurbs_edge_trim_range, project_edge, project_endpoint_constraints, project_point,
    EndpointConstraintSource,
};
use crate::container::ContainerScan;
use crate::design_read::relations::SketchConstraint;
use crate::design_read::sketches::{
    Sketch, SketchEntity, SketchEntityUse, SketchGeometry, SketchGeometryDefinition,
};
use cadmpeg_core::decode::{u64_from_index, ArenaClass};
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::unknown::part::{DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::Exactness;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use std::collections::{HashMap, HashSet};

/// Largest distance, in millimetres, from a line end to the end of the arc or
/// bounded ellipse at the same vertex over which the line end moves to that
/// curve end.
const LINE_END_JOIN_MM: f64 = 1.0e-2;

/// Largest deviation of the direction of one axis from another axis parallel
/// to it.
const AXIS_ALONG: f64 = 1.0e-8;

/// Largest distance from a point to a plane that holds it, as a fraction of the
/// coordinate scale of the point and the plane origin.
const ORIGIN_ON_PLANE: f64 = 1.0e-9;

/// Sketches and their projected entities and constraints.
#[derive(Default)]
pub(crate) struct ProjectedSketches {
    pub(crate) sketches: Vec<Sketch>,
    pub(crate) entities: Vec<SketchEntity>,
    pub(crate) constraints: Vec<SketchConstraint>,
    /// The retained support-face snapshots, whose planes a later stage sets
    /// against the planes of the decoded sketches.
    pub(crate) support_faces: Vec<SupportFace>,
}

/// The planes of the faces of a retained support-face snapshot, and where its
/// native stream sits.
pub(crate) struct SupportFace {
    native_ref: String,
    stream_ordinal: usize,
    stream_offset: usize,
    /// The count of the snapshot's faces, planar or not.
    faces: usize,
    /// The plane of each planar face.
    planes: Vec<FacePlane>,
}

/// The plane of one planar face: a point on it and its unit normal.
#[derive(Clone, Copy)]
struct FacePlane {
    origin: Point3,
    normal: Vector3,
}

impl FacePlane {
    /// Whether this plane holds the frame of `origin` and `normal`: the two
    /// normals are parallel, either way, and `origin` lies on this plane.
    fn holds(&self, origin: Point3, normal: Vector3) -> bool {
        let axis = self.normal;
        let alignment = axis.x * normal.x + axis.y * normal.y + axis.z * normal.z;
        if (alignment.abs() - 1.0).abs() > AXIS_ALONG {
            return false;
        }
        let distance = (origin.x - self.origin.x) * axis.x
            + (origin.y - self.origin.y) * axis.y
            + (origin.z - self.origin.z) * axis.z;
        let scale = [
            self.origin.x,
            self.origin.y,
            self.origin.z,
            origin.x,
            origin.y,
            origin.z,
        ]
        .into_iter()
        .fold(1.0_f64, |scale, value| scale.max(value.abs()));
        distance.abs() <= LINEAR_RESOLUTION_MM.max(ORIGIN_ON_PLANE * scale)
    }
}

impl SupportFace {
    /// The snapshot of `brep`, whose stream is transmit `stream_ordinal` at
    /// `stream_offset` in `native_ref`.
    fn of(
        brep: &crate::brep::site::Brep,
        stream_ordinal: usize,
        stream_offset: usize,
        native_ref: &str,
    ) -> Self {
        let surfaces = brep
            .surfaces
            .iter()
            .map(|surface| (&surface.id, &surface.geometry))
            .collect::<HashMap<_, _>>();
        let planes = brep
            .faces
            .iter()
            .filter_map(|face| {
                let Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane))) =
                    surfaces.get(&face.surface).copied()
                else {
                    return None;
                };
                Some(FacePlane {
                    origin: plane.origin().get(),
                    normal: *plane.frame().axis().as_raw(),
                })
            })
            .collect();
        Self {
            native_ref: native_ref.to_owned(),
            stream_ordinal,
            stream_offset,
            faces: brep.faces.len(),
            planes,
        }
    }

    /// Whether every face of the snapshot is planar on one plane, and that
    /// plane is the plane of a sketch of the part.
    fn on_sketch_plane(&self, sketches: &[Sketch]) -> bool {
        let Some(first) = self.planes.first() else {
            return false;
        };
        if self.planes.len() != self.faces
            || !self
                .planes
                .iter()
                .all(|plane| first.holds(plane.origin, plane.normal))
        {
            return false;
        }
        sketches
            .iter()
            .any(|sketch| match sketch.resolved_placement() {
                Some((origin, normal, _)) => first.holds(origin.get(), normal.get()),
                None => false,
            })
    }

    /// What the retained snapshot states where no sketch of the part lies on
    /// its plane.
    fn retained_message(&self) -> String {
        format!(
            "Nested support-face transmit {} at offset {} is retained in {}; its faces are not sketch profiles and do not all lie on the plane of a sketch of the part.",
            self.stream_ordinal, self.stream_offset, self.native_ref
        )
    }
}

/// Charge `feature.input-support-face-retained` for each retained support-face
/// snapshot whose faces do not all lie on the plane of a sketch of the part.
/// The sketch states that plane wherever they do.
pub(crate) fn note_support_faces(
    snapshots: &[SupportFace],
    sketches: &[Sketch],
    losses: &mut Vec<LossNote>,
) {
    for snapshot in snapshots {
        if snapshot.on_sketch_plane(sketches) {
            continue;
        }
        losses.push(
            crate::loss::SldprtLossCode::FeatureInputSupportFaceRetained
                .note(snapshot.retained_message()),
        );
    }
}

/// Worker threads that decode the nested streams of one section.
// resource-cap: MAX_STREAM_WORKERS = N
const MAX_STREAM_WORKERS: usize = 8;

/// Decode nested feature-input Parasolid streams as placed planar sketches.
/// A nested stream that does not decode is given up into `given_up`.
pub(crate) fn sketches(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    annotations: &mut Annotations,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<ProjectedSketches, cadmpeg_core::CodecError> {
    let mut projected = ProjectedSketches::default();
    for source in scan.sections() {
        let Some(section) = source.name() else {
            continue;
        };
        if crate::container::is_stock_bodies_section(section) {
            let count = source
                .ps_streams()
                .iter()
                .filter(|stream| crate::parasolid::is_body_stream(&stream.header))
                .count();
            if count > 0 {
                losses.push(crate::loss::SldprtLossCode::FeatureInputSolidBodyRetained.note(
                    format!(
                        "{count} stock-body partition stream(s) remain in {} as derived-feature inputs.",
                        source.native_id()
                    ),
                ));
            }
            continue;
        }
        if !contains_ascii_case_insensitive(section, "resolvedfeatures") {
            continue;
        }
        let source_stream = source.source_stream();
        let native_ref = format!(
            "sldprt:feature-input:resolved-features#{}",
            source.ordinal()
        );
        let streams = source.ps_streams();
        let decode = |ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                      stream: &crate::parasolid::ExtractedStream| {
            crate::brep::xt_host::decode_bodies_for_sketch(
                ctx,
                &crate::brep::xt_host::BodyStream::new(
                    stream.payload.as_slice(),
                    &stream.header,
                    source_stream
                        .clone()
                        .with_suffix(format_args!("@{}", stream.offset)),
                ),
                source_stream,
            )
        };
        // The streams decode on forks; each fork commits where its stream
        // comes in order, and from the first fork that does not commit the
        // streams decode here.
        let workers = cadmpeg_core::parallelism().min(MAX_STREAM_WORKERS);
        let mut forked = ctx
            .fork_each(workers, streams, |ctx, stream| decode(ctx, stream).ok())
            .into_iter();
        let mut committing = true;
        for (stream_ordinal, stream) in streams.iter().enumerate() {
            let committed = forked
                .next()
                .filter(|fork| committing && ctx.commit_fork(fork));
            committing = committed.is_some();
            let decoded = match committed {
                Some(fork) => Ok(fork.value),
                None => ctx.run_part(|| decode(ctx, stream))?,
            };
            let brep = match decoded {
                Ok(brep) => brep,
                Err(error) => {
                    let part = Part::at(
                        "sldprt",
                        "feature-input-parasolid-stream",
                        u64_from_index(stream.offset),
                        &stream.payload,
                        [ArenaClass::Design],
                    )
                    .named(stream.header.description.as_str())
                    .in_stream(source_stream.clone())
                    .costing(format!("{native_ref} states no sketch from this stream"))
                    .digest_only();
                    let cause = cadmpeg_ir::unknown::part::Cause::Unreadable.of(&error);
                    given_up.push(ctx.give_up_part(part, cause, error)?);
                    continue;
                }
            };
            match kernel_snapshot_kind(
                &stream.header,
                &brep.bodies,
                brep.stats.synthetic_body_grouping,
            ) {
                Some(cadmpeg_ir::topology::BodyKind::Solid) => {
                    losses.push(crate::loss::SldprtLossCode::FeatureInputSolidBodyRetained.note(
                        format!(
                            "Nested solid-body transmit {stream_ordinal} at offset {} is retained in {native_ref}; its faces are not sketch profiles.",
                            stream.offset
                        ),
                    ));
                    continue;
                }
                Some(cadmpeg_ir::topology::BodyKind::Sheet) => {
                    projected.support_faces.push(SupportFace::of(
                        &brep,
                        stream_ordinal,
                        stream.offset,
                        &native_ref,
                    ));
                    continue;
                }
                _ => {}
            }
            let configuration = configuration(section);
            let node_indices = stream_node_indices(&stream.payload, &brep.annotations);
            project_brep(
                ctx,
                &brep,
                &BrepSketchSource {
                    block_offset: source.ordinal(),
                    stream_ordinal,
                    stream_offset: stream.offset,
                    source_stream,
                    sketch_name: &stream.header.description,
                    configuration: configuration.as_deref(),
                    native_ref: &native_ref,
                    node_indices: &node_indices,
                },
                annotations,
                losses,
                &mut projected,
            )?;
        }
    }
    Ok(projected)
}

/// Whether a nested stream's Parasolid description is the kernel transmit
/// header, which names no sketch.
fn is_kernel_transmit_header(description: &str) -> bool {
    description.starts_with(": TRANSMIT FILE")
}

/// Whether `schema` is a numeric Parasolid kernel schema (`SCH_<n>_...`) rather
/// than a `SolidWorks` profile schema (`SCH_SW_...`).
fn is_numeric_kernel_schema(schema: &str) -> bool {
    schema
        .strip_prefix("SCH_")
        .is_some_and(|rest| rest.as_bytes().first().is_some_and(u8::is_ascii_digit))
}

/// Returns the retained body kind when a nested kernel transmit in
/// `ResolvedFeatures` is a body or support-face snapshot rather than a
/// sketch profile.
pub(crate) fn kernel_snapshot_kind(
    header: &crate::parasolid::StreamHeader,
    bodies: &[cadmpeg_ir::topology::Body],
    synthetic_body_grouping: bool,
) -> Option<cadmpeg_ir::topology::BodyKind> {
    if !is_kernel_transmit_header(&header.description) || synthetic_body_grouping {
        return None;
    }
    if bodies
        .iter()
        .any(|body| body.kind == cadmpeg_ir::topology::BodyKind::Solid)
    {
        Some(cadmpeg_ir::topology::BodyKind::Solid)
    } else if is_numeric_kernel_schema(header.schema.value())
        && bodies
            .iter()
            .any(|body| body.kind == cadmpeg_ir::topology::BodyKind::Sheet)
    {
        Some(cadmpeg_ir::topology::BodyKind::Sheet)
    } else {
        None
    }
}

/// The id of the sketch that planar face `face_ordinal` of nested stream
/// `stream_ordinal` in the section at `block_offset` gives.
fn profile_stream_sketch_id(
    block_offset: usize,
    stream_ordinal: usize,
    face_ordinal: usize,
) -> Option<SketchId> {
    SketchId::mint(format!(
        "sldprt:model:sketch#{block_offset}:{stream_ordinal}:{face_ordinal}"
    ))
    .ok()
}

/// Whether `id` is the id of a sketch that a planar face of a nested profile
/// stream gives.
pub(crate) fn is_profile_stream_sketch(id: &SketchId) -> bool {
    id.as_str()
        .strip_prefix("sldprt:model:sketch#")
        .is_some_and(|key| {
            key.split(':').count() == 3 && key.split(':').all(|part| part.parse::<usize>().is_ok())
        })
}

/// Where one decoded B-rep stream sits in its section and how its sketch is named.
struct BrepSketchSource<'a> {
    block_offset: usize,
    stream_ordinal: usize,
    stream_offset: usize,
    source_stream: &'a cadmpeg_ir::StreamName,
    sketch_name: &'a str,
    configuration: Option<&'a str>,
    native_ref: &'a str,
    /// The stream node index of each decoded entity, by entity id.
    node_indices: &'a HashMap<String, u32>,
}

/// The stream node index of each entity the decode of `payload` annotates
/// with a source offset, by entity id.
fn stream_node_indices(
    payload: &[u8],
    annotations: &cadmpeg_ir::Annotations,
) -> HashMap<String, u32> {
    let graph = cadmpeg_parasolid::xt::topology::Graph::parse(
        payload,
        &cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout,
    );
    annotations
        .provenance
        .iter()
        .filter_map(|(id, provenance)| {
            let node = graph.at_pos(usize::try_from(provenance.offset?).ok()?)?;
            Some((id.to_string(), node.xmt()))
        })
        .collect()
}

/// The write-back reference of entity `id` in stream `stream_ordinal`: its
/// node index when the decode located it, else its entity id.
fn node_ref(stream_ordinal: usize, id: &str, node_indices: &HashMap<String, u32>) -> String {
    match node_indices.get(id) {
        Some(xmt) => format!("{stream_ordinal}:xt#{xmt}"),
        None => format!("{stream_ordinal}:{id}"),
    }
}

fn project_brep(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    model: &crate::brep::site::Brep,
    source: &BrepSketchSource<'_>,
    annotations: &mut Annotations,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    projected: &mut ProjectedSketches,
) -> Result<(), cadmpeg_core::CodecError> {
    let ProjectedSketches {
        sketches,
        entities,
        constraints,
        ..
    } = projected;
    let BrepSketchSource {
        block_offset,
        stream_ordinal,
        stream_offset,
        source_stream,
        sketch_name,
        configuration,
        native_ref,
        node_indices,
    } = *source;
    let surfaces = model
        .surfaces
        .iter()
        .map(|surface| (&surface.id, &surface.geometry))
        .collect::<HashMap<_, _>>();
    let loops = model
        .loops
        .iter()
        .map(|loop_| (&loop_.id, loop_))
        .collect::<HashMap<_, _>>();
    let coedges = model
        .coedges
        .iter()
        .map(|coedge| (&coedge.id, coedge))
        .collect::<HashMap<_, _>>();
    let edges = model
        .edges
        .iter()
        .map(|edge| (&edge.id, edge))
        .collect::<HashMap<_, _>>();
    let vertices = model
        .vertices
        .iter()
        .map(|vertex| (&vertex.id, &vertex.point))
        .collect::<HashMap<_, _>>();
    let vertex_tolerances = model
        .vertices
        .iter()
        .map(|vertex| {
            (
                &vertex.id,
                vertex
                    .tolerance
                    .map(cadmpeg_ir::scalar::PositiveLength::get),
            )
        })
        .collect::<HashMap<_, _>>();
    let points = model
        .points
        .iter()
        .map(|point| (&point.id, point.position().get()))
        .collect::<HashMap<_, _>>();
    let curves = model
        .curves
        .iter()
        .map(|curve| (&curve.id, &curve.geometry))
        .collect::<HashMap<_, _>>();

    for (face_ordinal, face) in model.faces.iter().enumerate() {
        let Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface))) =
            surfaces.get(&face.surface).copied()
        else {
            continue;
        };
        let origin = plane_surface.origin().get();
        let normal = plane_surface.frame().axis().as_raw();
        let u_axis = plane_surface.frame().reference().as_raw();
        let Some(sketch_id) = profile_stream_sketch_id(block_offset, stream_ordinal, face_ordinal)
        else {
            continue;
        };
        let Ok(placement) =
            crate::design_read::sketches::SketchPlacement::try_resolved(origin, *normal, *u_axis)
        else {
            continue;
        };
        let v_axis = normal.cross(*u_axis);
        let first_entity = entities.len();
        let mut edge_entities = HashMap::<&cadmpeg_ir::ids::EdgeId, (SketchEntityId, bool)>::new();
        let mut used_vertices = HashSet::<&cadmpeg_ir::ids::VertexId>::new();
        let mut profiles = Vec::new();
        // Each refused edge with its loop and the entity it would have been.
        // The face's profiles end before the first refused loop, so no later
        // loop takes its position.
        let mut refusals = Vec::new();
        let mut refused_edges = HashSet::<&cadmpeg_ir::ids::EdgeId>::new();
        // The next entity ordinal of the face's edges. A refused edge keeps
        // its ordinal, so no later edge takes it.
        let mut minted = 0_usize;
        let Some(face_loops) = face.loops.boundary() else {
            continue;
        };
        for loop_id in face_loops {
            let Some(loop_) = loops.get(loop_id) else {
                continue;
            };
            let mut profile = Vec::new();
            for coedge_id in loop_.coedges() {
                let Some(coedge) = coedges.get(coedge_id) else {
                    continue;
                };
                let Some(edge) = edges.get(&coedge.edge) else {
                    continue;
                };
                for vertex_id in edge.vertices() {
                    used_vertices.insert(vertex_id);
                }
                if refused_edges.contains(&edge.id) {
                    continue;
                }
                let (entity_id, start_aligned) = if let Some((id, start_aligned)) =
                    edge_entities.get(&edge.id)
                {
                    let id = id.as_str().to_owned();
                    (
                        SketchEntityId::mint(id).map_err(cadmpeg_core::CodecError::malformed)?,
                        *start_aligned,
                    )
                } else {
                    let ordinal = minted;
                    let Ok(id) = SketchEntityId::mint(format!(
                        "sldprt:model:sketch-entity#{block_offset}:{stream_ordinal}:{face_ordinal}:{ordinal}"
                    )) else { continue };
                    let mut edge_refusal =
                        cadmpeg_parasolid::xt::emitted::lane_refusal::LaneRefusals::new();
                    let nurbs_trim = nurbs_edge_trim_range(
                        ctx,
                        edge,
                        &vertices,
                        &vertex_tolerances,
                        &points,
                        &curves,
                    )?;
                    let projected = project_edge(
                        edge,
                        &vertices,
                        &points,
                        &curves,
                        super::sketch_edges::SketchPlaneFrame {
                            origin,
                            u_axis: *u_axis,
                            v_axis,
                        },
                        nurbs_trim,
                        &mut edge_refusal,
                    );
                    let edge_refusals = edge_refusal.take_records();
                    if !edge_refusals.is_empty() {
                        let record = edge_refusals.join("; ");
                        refusals.push((record, loop_id, id));
                        refused_edges.insert(&edge.id);
                        minted += 1;
                        continue;
                    }
                    let Some((geometry, start_aligned)) = projected else {
                        continue;
                    };
                    let Some(start_point) = edge.start().and_then(|start| vertices.get(start))
                    else {
                        continue;
                    };
                    let Some(end_point) = edge.end().and_then(|end| vertices.get(end)) else {
                        continue;
                    };
                    crate::annotations::derived(annotations, &id);
                    let native_edge_ref = format!("{stream_ordinal}:{}", edge.id.as_str());
                    let geometry_ref = edge
                        .curve()
                        .map(|curve_id| node_ref(stream_ordinal, curve_id.as_str(), node_indices));
                    let endpoint_refs = if start_aligned {
                        [start_point, end_point]
                    } else {
                        [end_point, start_point]
                    }
                    .map(|point| node_ref(stream_ordinal, point.as_str(), node_indices))
                    .into();
                    let entity_id = id.clone();
                    let entity_sketch_id = sketch_id.clone();
                    entities.push(
                        SketchEntity::new(entity_id, entity_sketch_id, geometry)
                            .with_native_ref(Some(native_edge_ref))
                            .with_geometry_ref(geometry_ref)
                            .with_endpoint_refs(endpoint_refs),
                    );
                    let index_id = id.clone();
                    edge_entities.insert(&edge.id, (index_id, start_aligned));
                    minted += 1;
                    (id, start_aligned)
                };
                if edge.curve().is_some()
                    || edge
                        .ends
                        .as_ref()
                        .is_some_and(|ends| ends.start != ends.end)
                {
                    profile.push(SketchEntityUse {
                        entity: entity_id,
                        reversed: (coedge.sense == Sense::Reversed) == start_aligned,
                    });
                }
            }
            if refusals.is_empty() && !profile.is_empty() {
                orient_closed_profile_by_topology(&mut profile, &entities[first_entity..]);
                profiles.push(profile);
            }
        }
        join_line_ends_to_curves(&mut entities[first_entity..])?;
        for vertex in &model.vertices {
            if used_vertices.contains(&vertex.id) {
                continue;
            }
            let Some(position) = points.get(&vertex.point) else {
                continue;
            };
            let Ok(id) = SketchEntityId::mint(format!(
                "sldprt:model:sketch-entity#{block_offset}:{stream_ordinal}:{face_ordinal}:{}",
                minted + (entities.len() - first_entity)
            )) else {
                continue;
            };
            let Ok(geometry) = SketchGeometry::try_from(SketchGeometryDefinition::Point {
                position: project_point(*position, origin, *u_axis, v_axis),
            }) else {
                continue;
            };
            crate::annotations::derived(annotations, &id);
            let entity_sketch_id = sketch_id.clone();
            let native_vertex_ref = format!("{stream_ordinal}:{}", vertex.id.as_str());
            let endpoint_refs = vec![node_ref(
                stream_ordinal,
                vertex.point.as_str(),
                node_indices,
            )];
            entities.push(
                SketchEntity::new(id, entity_sketch_id, geometry)
                    .with_native_ref(Some(native_vertex_ref))
                    .with_endpoint_refs(endpoint_refs),
            );
        }
        let profiles = crate::design_read::sketches::SketchProfiles::try_from(profiles)
            .ok()
            .filter(|profiles| !profiles.is_empty() || entities.len() > first_entity);
        // An edge that does not project is a form the projection does not
        // read, so each give-up here is undecoded.
        if profiles.is_none() && !refusals.is_empty() {
            losses.push(
                cadmpeg_ir::unknown::part::GivenUpRecord::new(
                    sketch_id.clone(),
                    cadmpeg_ir::unknown::part::Cause::Undecoded,
                    "no edge of its face projects to a sketch entity",
                )
                .at(cadmpeg_ir::SourceProvenance::in_stream(
                    "sldprt",
                    source_stream.clone(),
                    cadmpeg_core::decode::u64_from_index(stream_offset),
                ))
                .dropping(refusals.iter().map(|(_, _, entity)| entity.clone()))
                .loss(),
            );
        }
        let Some(profiles) = profiles else {
            continue;
        };
        for (record, loop_id, entity) in refusals {
            losses.push(
                cadmpeg_ir::unknown::part::GivenUpRecord::new(
                    entity,
                    cadmpeg_ir::unknown::part::Cause::Undecoded,
                    format_args!(
                        "{record}; sketch {sketch_id} states no entity for the edge and no \
                         profile for loop {loop_id} or a later loop of face {}",
                        face.id
                    ),
                )
                .loss(),
            );
        }
        crate::annotations::note(
            annotations,
            &sketch_id,
            source_stream,
            cadmpeg_core::decode::u64_from_index(stream_offset),
            "feature_input_profile",
            Exactness::Derived,
        )?;
        project_endpoint_constraints(
            EndpointConstraintSource {
                sketch: &sketch_id,
                entities: &entities[first_entity..],
                block_offset,
                stream_ordinal,
                face_ordinal,
            },
            annotations,
            constraints,
            losses,
        )?;
        let name = (!sketch_name.is_empty() && !is_kernel_transmit_header(sketch_name))
            .then(|| sketch_name.to_owned());
        let configuration = configuration.map(str::to_owned);
        let native_ref = native_ref.to_owned();
        sketches.push(Sketch {
            id: sketch_id,
            name,
            configuration,
            placement,
            profiles,
            native_ref: Some(native_ref),
        });
    }
    Ok(())
}

/// Move each line end that shares its vertex with an arc or bounded ellipse to
/// that curve's end, so one vertex gives one profile point.
fn join_line_ends_to_curves(entities: &mut [SketchEntity]) -> Result<(), cadmpeg_core::CodecError> {
    let mut curve_ends = HashMap::<String, cadmpeg_ir::math::Point2>::new();
    for entity in entities.iter() {
        let ends = match entity.geometry.definition() {
            SketchGeometryDefinition::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => [start_angle.get(), end_angle.get()].map(|angle| {
                cadmpeg_ir::math::Point2::new(
                    center.get().u + radius.get() * angle.cos(),
                    center.get().v + radius.get() * angle.sin(),
                )
            }),
            SketchGeometryDefinition::Ellipse {
                center,
                major_angle,
                radii,
                bounds: Some(bounds),
            } => {
                let (center, angle) = (center.get(), major_angle.get());
                let (major, minor) = (radii.major().get(), radii.minor().get());
                bounds.map(|parameter| {
                    let parameter = parameter.get();
                    cadmpeg_ir::math::Point2::new(
                        center.u + angle.cos() * major * parameter.cos()
                            - angle.sin() * minor * parameter.sin(),
                        center.v
                            + angle.sin() * major * parameter.cos()
                            + angle.cos() * minor * parameter.sin(),
                    )
                })
            }
            _ => continue,
        };
        for (reference, end) in entity.endpoint_refs.iter().zip(ends) {
            curve_ends.entry(reference.clone()).or_insert(end);
        }
    }
    for entity in entities.iter_mut() {
        let SketchGeometryDefinition::Line { start, end } = entity.geometry.definition() else {
            continue;
        };
        let mut ends = [start.get(), end.get()];
        let mut moved = false;
        for (reference, point) in entity.endpoint_refs.iter().zip(ends.iter_mut()) {
            let Some(curve_end) = curve_ends.get(reference) else {
                continue;
            };
            let distance = (point.u - curve_end.u).hypot(point.v - curve_end.v);
            if distance > 0.0 && distance <= LINE_END_JOIN_MM {
                *point = *curve_end;
                moved = true;
            }
        }
        if moved {
            entity.geometry = SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: ends[0],
                end: ends[1],
            })
            .map_err(cadmpeg_core::CodecError::malformed)?;
        }
    }
    Ok(())
}

fn orient_closed_profile_by_topology(profile: &mut [SketchEntityUse], entities: &[SketchEntity]) {
    if profile.len() < 2 {
        return;
    }
    let entities = entities
        .iter()
        .map(|entity| (entity.id(), entity))
        .collect::<HashMap<_, _>>();
    let mut orientations = Vec::new();
    for (index, use_) in profile.iter().enumerate() {
        let Some(current) = entities.get(&use_.entity) else {
            return;
        };
        let Some(next) = entities.get(&profile[(index + 1) % profile.len()].entity) else {
            return;
        };
        let [start, end] = current.endpoint_refs.as_slice() else {
            return;
        };
        let mut shared = current
            .endpoint_refs
            .iter()
            .filter(|endpoint| next.endpoint_refs.contains(endpoint));
        let Some(first) = shared.next() else {
            return;
        };
        if shared.next().is_some() {
            return;
        }
        orientations.push(if first == end {
            false
        } else if first == start {
            true
        } else {
            return;
        });
    }
    for (use_, reversed) in profile.iter_mut().zip(orientations) {
        use_.reversed = reversed;
    }
}

#[cfg(test)]
mod projected_profile_orientation_tests {
    use super::orient_closed_profile_by_topology;
    use crate::design_read::sketches::{
        SketchEntity, SketchEntityUse, SketchGeometry, SketchGeometryDefinition,
    };
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;

    fn line(id: &str, start_ref: &str, end_ref: &str) -> SketchEntity {
        SketchEntity::new(
            SketchEntityId::mint(id).unwrap(),
            SketchId::mint("synthetic:test:id#sketch").unwrap(),
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(0.0, 0.0),
                end: Point2::new(1.0, 0.0),
            })
            .unwrap(),
        )
        .with_endpoint_refs(vec![start_ref.into(), end_ref.into()])
    }

    #[test]
    fn orients_each_closed_profile_edge_toward_its_topological_successor() {
        let entities = [
            line("synthetic:test:id#a", "p0", "p1"),
            line("synthetic:test:id#b", "p1", "p2"),
            line("synthetic:test:id#c", "p0", "p2"),
        ];
        let mut profile = entities
            .iter()
            .map(|entity| SketchEntityUse {
                entity: entity.id().clone(),
                reversed: true,
            })
            .collect::<Vec<_>>();

        orient_closed_profile_by_topology(&mut profile, &entities);

        assert_eq!(
            profile.iter().map(|use_| use_.reversed).collect::<Vec<_>>(),
            [false, false, true]
        );
    }

    #[test]
    fn preserves_all_orientations_when_endpoint_incidence_is_ambiguous() {
        let entities = [
            line("synthetic:test:id#a", "p0", "p1"),
            line("synthetic:test:id#b", "p1", "p2"),
            line("synthetic:test:id#c", "p3", "p4"),
        ];
        let mut profile = entities
            .iter()
            .map(|entity| SketchEntityUse {
                entity: entity.id().clone(),
                reversed: true,
            })
            .collect::<Vec<_>>();

        orient_closed_profile_by_topology(&mut profile, &entities);

        assert!(profile.iter().all(|use_| use_.reversed));
    }
}

#[cfg(test)]
mod projected_brep_output_tests {
    use super::{project_brep, BrepSketchSource, ProjectedSketches};
    use cadmpeg_ir::geometry::{
        analytic::PlaneSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{FaceId, PointId, ShellId, SurfaceId, VertexId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Face, FaceLoops, Point, Sense, Vertex};

    fn point_brep() -> crate::brep::site::Brep {
        let surface_id = SurfaceId::mint("test:model:surface#plane").expect("surface ID");
        let point_id = PointId::mint("test:model:point#free").expect("point ID");
        crate::brep::site::Brep {
            surfaces: vec![Surface {
                id: surface_id.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .expect("plane frame"),
                )),
                source_object: None,
            }],
            faces: vec![Face {
                non_boundary_wires: Vec::new(),
                id: FaceId::mint("test:model:face#plane").expect("face ID"),
                shell: ShellId::mint("test:model:shell#one").expect("shell ID"),
                surface: surface_id,
                sense: Sense::Forward,
                loops: FaceLoops::unspecified(Vec::new()),
                name: None,
                color: None,
                tolerance: None,
            }],
            vertices: vec![Vertex {
                id: VertexId::mint("test:model:vertex#free").expect("vertex ID"),
                point: point_id.clone(),
                tolerance: None,
            }],
            points: vec![Point::new(
                point_id,
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0))
                    .expect("finite position"),
                None,
            )],
            ..Default::default()
        }
    }

    #[test]
    fn projected_point_ids_use_only_entities_emitted_for_the_current_face() {
        use crate::design_read::sketches::{
            SketchEntity, SketchGeometry, SketchGeometryDefinition,
        };
        use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

        let mut brep = point_brep();
        for ordinal in 1..32 {
            brep.vertices.push(Vertex {
                id: VertexId::mint(format!("test:model:vertex#{ordinal}")).unwrap(),
                point: brep.points[0].id.clone(),
                tolerance: None,
            });
        }
        // A missing point must not consume a projected entity ordinal.
        brep.vertices.insert(
            1,
            Vertex {
                id: VertexId::mint("test:model:vertex#missing").unwrap(),
                point: PointId::mint("test:model:point#missing").unwrap(),
                tolerance: None,
            },
        );
        let mut second_face = brep.faces[0].clone();
        second_face.id = FaceId::mint("test:model:face#second").unwrap();
        brep.faces.push(second_face);
        let prior = SketchEntity::new(
            SketchEntityId::mint("test:model:sketch-entity#prior").unwrap(),
            SketchId::mint("test:model:sketch#prior").unwrap(),
            SketchGeometry::try_from(SketchGeometryDefinition::Point {
                position: cadmpeg_ir::math::Point2::new(0.0, 0.0),
            })
            .unwrap(),
        );
        let mut projected = ProjectedSketches {
            entities: vec![prior],
            ..ProjectedSketches::default()
        };
        let mut annotations = cadmpeg_ir::annotations::Annotations::default();
        let stream = cadmpeg_ir::stream_name!("test:sketch-projection");
        project_brep(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &brep,
            &BrepSketchSource {
                block_offset: 7,
                stream_ordinal: 2,
                stream_offset: 0,
                source_stream: &stream,
                sketch_name: "point sketches",
                configuration: None,
                native_ref: "native:points",
                node_indices: &std::collections::HashMap::new(),
            },
            &mut annotations,
            &mut Vec::new(),
            &mut projected,
        )
        .unwrap();
        let ProjectedSketches {
            sketches, entities, ..
        } = projected;

        assert_eq!(sketches.len(), 2);
        assert_eq!(entities.len(), 65);
        for (face, sketch) in sketches.iter().enumerate() {
            for ordinal in 0..32 {
                let entity = &entities[1 + face * 32 + ordinal];
                assert_eq!(entity.sketch, sketch.id);
                assert_eq!(
                    entity.id().as_str(),
                    format!("sldprt:model:sketch-entity#7:2:{face}:{ordinal}")
                );
            }
        }
    }

    #[test]
    fn sketch_projection_output_projects_point_sketch() {
        let brep = point_brep();
        let stream = cadmpeg_ir::stream_name!("test:sketch-projection");
        let mut annotations = cadmpeg_ir::annotations::Annotations::default();
        let mut projected = ProjectedSketches::default();
        project_brep(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &brep,
            &BrepSketchSource {
                block_offset: 0,
                stream_ordinal: 0,
                stream_offset: 0,
                source_stream: &stream,
                sketch_name: "point sketch",
                configuration: None,
                native_ref: "native:point",
                node_indices: &std::collections::HashMap::new(),
            },
            &mut annotations,
            &mut Vec::new(),
            &mut projected,
        )
        .expect("project B-rep");
        let ProjectedSketches {
            sketches, entities, ..
        } = projected;
        assert_eq!(sketches.len(), 1);
        assert_eq!(entities.len(), 1);
        assert_eq!(sketches[0].name.as_deref(), Some("point sketch"));
        assert_eq!(entities[0].endpoint_refs, ["0:test:model:point#free"]);
    }
}

#[cfg(test)]
mod sketch_projection_tests;

#[cfg(test)]
mod stream_sketch_id_tests {
    use super::{is_profile_stream_sketch, profile_stream_sketch_id};
    use cadmpeg_ir::design::ids::SketchId;

    #[test]
    fn a_stream_face_id_is_a_profile_stream_sketch_and_reader_ids_are_not() {
        assert!(is_profile_stream_sketch(
            &profile_stream_sketch_id(184_117, 0, 3).unwrap()
        ));
        for other in [
            "sldprt:model:sketch#markers:184117:31",
            "sldprt:model:sketch#compact:184117:31",
            "sldprt:model:sketch#184117:0",
            "sldprt:model:sketch#184117:0:0:1",
        ] {
            assert!(!is_profile_stream_sketch(&SketchId::mint(other).unwrap()));
        }
    }
}
