// SPDX-License-Identifier: Apache-2.0
//! Historical topology rows, shell ranks, and body design links.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::body_closures::stable_ref;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::keyed_rows::KeyedRows;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalBodyDesignLink, AsmHistoricalCarrierBinding, AsmHistoricalCoedge,
    AsmHistoricalEdge, AsmHistoricalFaceSample, AsmHistoricalOptionalCarrierBinding,
    AsmHistoricalPlane, AsmHistoricalPoint, AsmHistoricalRelation, AsmHistoricalRow,
    AsmHistoricalTopology, HistoricalFaceSurface,
};
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::topology::body_recipe::{AsmHistoricalEntityKind, DesignBodyLink};
use cadmpeg_ir::geometry::revolved::apex_height;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::UnitVector3;
use std::collections::{BTreeMap, BTreeSet};

pub(super) const EPS_CONE_SLOPE: f64 = 1.0e-9;

pub(super) fn surface_of_face(topology: &AsmHistoricalTopology, face: i64) -> Option<i64> {
    sole(
        topology
            .face_surfaces
            .iter()
            .filter(|binding| binding.entity == face),
    )
    .map(|binding| binding.carrier)
}

pub(super) fn plane_of_surface(
    topology: &AsmHistoricalTopology,
    surface: i64,
) -> Option<&AsmHistoricalPlane> {
    sole(
        topology
            .surface_planes
            .iter()
            .filter(|plane| plane.surface == surface),
    )
}

/// The plane of a planar face, with the normal that points out of the body.
pub(super) fn outward_plane(sample: &AsmHistoricalFaceSample) -> Option<(Point3, UnitVector3)> {
    let HistoricalFaceSurface::Plane(plane) = &sample.surface else {
        return None;
    };
    Some((plane.origin().get(), outward(sample, *plane.frame().axis())))
}

/// The normal `normal` of the surface of a face, turned out of the body.
pub(super) fn outward(sample: &AsmHistoricalFaceSample, normal: UnitVector3) -> UnitVector3 {
    if sample.reversed {
        normal.reversed()
    } else {
        normal
    }
}

pub(super) fn plane_of_face(
    topology: &AsmHistoricalTopology,
    face: i64,
) -> Option<&AsmHistoricalPlane> {
    plane_of_surface(topology, surface_of_face(topology, face)?)
}

/// Indexed unique surface and plane lookups for one state.
pub(super) struct FacePlanes<'a> {
    surfaces: FastMap<i64, Option<i64>>,
    planes: FastMap<i64, Option<&'a AsmHistoricalPlane>>,
}

impl<'a> FacePlanes<'a> {
    pub(super) fn new(topology: &'a AsmHistoricalTopology) -> Self {
        use cadmpeg_f3d_native::history_records::keyed_rows::sized_unique_rows;
        Self {
            surfaces: sized_unique_rows(
                topology.face_surfaces.len(),
                topology
                    .face_surfaces
                    .iter()
                    .map(|binding| (binding.entity, binding.carrier)),
            ),
            planes: sized_unique_rows(
                topology.surface_planes.len(),
                topology
                    .surface_planes
                    .iter()
                    .map(|plane| (plane.surface, plane)),
            ),
        }
    }

    pub(super) fn surface(&self, face: i64) -> Option<i64> {
        *self.surfaces.get(&face)?
    }

    pub(super) fn plane(&self, face: i64) -> Option<&'a AsmHistoricalPlane> {
        *self.planes.get(&self.surface(face)?)?
    }
}

pub(super) struct ShellRanks {
    pub(super) visits: Vec<usize>,
    pub(super) shell: usize,
    pub(super) ranks: Vec<usize>,
}

impl ShellRanks {
    pub(super) fn new<T: AsmHistoricalRow>(rows: &KeyedRows<'_, T>) -> Self {
        Self {
            visits: vec![0; rows.len()],
            shell: 0,
            ranks: Vec::new(),
        }
    }

    pub(super) fn start_shell(&mut self) {
        match self.shell.checked_add(1) {
            Some(next) => self.shell = next,
            None => {
                self.visits.fill(0);
                self.shell = 1;
            }
        }
        self.ranks.clear();
    }

    pub(super) fn visit(&mut self, rank: usize) {
        if self.visits[rank] != self.shell {
            self.visits[rank] = self.shell;
            self.ranks.push(rank);
        }
    }
}

pub(super) fn historical_topology(
    brep: &cadmpeg_asm::brep::AsmBrep,
) -> Result<Option<AsmHistoricalTopology>, cadmpeg_core::CodecError> {
    macro_rules! topology_some {
        ($value:expr) => {
            match $value {
                Some(value) => value,
                None => return Ok(None),
            }
        };
    }

    fn refs<'a>(ids: impl Iterator<Item = &'a str>) -> Option<Vec<i64>> {
        ids.map(stable_ref).collect::<Option<Vec<_>>>()
    }

    fn relations<'a, M>(
        items: impl Iterator<Item = (&'a str, M)>,
    ) -> Option<Vec<AsmHistoricalRelation>>
    where
        M: Iterator<Item = &'a str>,
    {
        let mut collected = Vec::new();
        for (owner, members) in items {
            let owner_ref = stable_ref(owner)?;
            let member_refs = refs(members)?;

            collected.push(AsmHistoricalRelation {
                owner_ref,
                member_refs,
            });
        }
        Some(collected)
    }

    let mut surface_radii = brep
        .surfaces
        .iter()
        .filter_map(|surface| {
            use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
            let radius = match &surface.geometry {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) => {
                    cylinder_surface.radius().get()
                }
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface)) => {
                    sphere_surface.radius().get()
                }
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)) => {
                    torus_surface.minor_radius().get()
                }
                _ => return None,
            };
            Some(
                cadmpeg_f3d_native::history_records::AsmHistoricalSurfaceRadius {
                    surface: stable_ref(surface.id.as_str())?,
                    radius: radius.abs(),
                },
            )
        })
        .collect::<Vec<_>>();
    let mut blend_radii = FastMap::default();
    for (owner, procedural) in &brep.procedural_surfaces {
        let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Blend(
            definition_payload,
        ) = procedural.definition()
        else {
            continue;
        };
        let radius = definition_payload.radius();

        let cadmpeg_ir::geometry::blends::BlendRadiusLaw::Constant { signed_radius } = radius
        else {
            continue;
        };
        let Some(surface) = stable_ref(owner.as_str()) else {
            continue;
        };
        blend_radii.insert(surface, signed_radius.get().abs());
    }

    surface_radii.retain(|candidate| !blend_radii.contains_key(&candidate.surface));
    for (surface, radius) in blend_radii {
        surface_radii.push(
            cadmpeg_f3d_native::history_records::AsmHistoricalSurfaceRadius { surface, radius },
        );
    }
    surface_radii.sort_by_key(|a| a.surface);
    let mut surface_cylinders = brep
        .surfaces
        .iter()
        .filter_map(|surface| {
            let Some(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) = surface.geometry.solved()
            else {
                return None;
            };
            let origin = cylinder_surface.origin().get();
            let axis = *cylinder_surface.frame().axis().as_raw();
            let radius = cylinder_surface.radius().get();
            Some(cadmpeg_f3d_native::history_records::AsmHistoricalCylinder {
                surface: stable_ref(surface.id.as_str())?,
                origin,
                axis,
                radius: radius.abs(),
            })
        })
        .collect::<Vec<_>>();
    surface_cylinders.sort_by_key(|a| a.surface);
    let mut surface_planes = brep
        .surfaces
        .iter()
        .filter_map(|surface| {
            let Some(SolvedSurfaceGeometry::Plane(plane_surface)) = surface.geometry.solved()
            else {
                return None;
            };
            let origin = plane_surface.origin().get();
            let normal = *plane_surface.frame().axis().as_raw();
            Some(cadmpeg_f3d_native::history_records::AsmHistoricalPlane {
                surface: stable_ref(surface.id.as_str())?,
                origin,
                normal,
            })
        })
        .collect::<Vec<_>>();
    surface_planes.sort_by_key(|a| a.surface);
    let mut surface_cones = brep
        .surfaces
        .iter()
        .filter_map(|surface| {
            use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)) =
                &surface.geometry
            else {
                return None;
            };
            let half_angle = cone_surface.half_angle().get();
            let slope = half_angle.tan();
            if slope.abs() <= EPS_CONE_SLOPE
                || (cone_surface.ratio().get() - 1.0).abs() > EPS_CONE_SLOPE
            {
                return None;
            }
            let origin = cone_surface.origin().get();
            let axis = *cone_surface.frame().axis().as_raw();
            let reach = apex_height(cone_surface.radius().get(), slope)?;
            Some(cadmpeg_f3d_native::history_records::AsmHistoricalCone {
                surface: stable_ref(surface.id.as_str())?,
                apex: Point3::new(
                    origin.x + axis.x * reach,
                    origin.y + axis.y * reach,
                    origin.z + axis.z * reach,
                ),
                axis,
                half_angle,
            })
        })
        .collect::<Vec<_>>();
    surface_cones.sort_by_key(|a| a.surface);
    let mut surface_axes = brep
        .surfaces
        .iter()
        .filter_map(|surface| {
            use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
            let (origin, direction) = match surface.geometry {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) => {
                    let origin = cylinder_surface.origin().get();
                    let axis = *cylinder_surface.frame().axis().as_raw();
                    (origin, axis)
                }
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)) => {
                    let origin = cone_surface.origin().get();
                    let axis = *cone_surface.frame().axis().as_raw();
                    (origin, axis)
                }
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)) => {
                    let center = torus_surface.center().get();
                    let axis = *torus_surface.frame().axis().as_raw();
                    (center, axis)
                }
                _ => return None,
            };
            Some(
                cadmpeg_f3d_native::history_records::AsmHistoricalSurfaceAxis {
                    surface: stable_ref(surface.id.as_str())?,
                    origin,
                    direction,
                },
            )
        })
        .collect::<Vec<_>>();
    surface_axes.sort_by_key(|a| a.surface);

    let mut regions_by_body = FastMap::<&str, Vec<&str>>::default();
    for region in &brep.regions {
        regions_by_body
            .entry(region.body.as_str())
            .or_default()
            .push(region.id.as_str());
    }
    for body in &brep.bodies {
        if let Some(chain) = stable_ref(body.id.as_str())
            .and_then(|record| brep.chain_order.body_regions.get(&record))
        {
            regions_by_body.insert(
                body.id.as_str(),
                chain
                    .iter()
                    .map(cadmpeg_ir::ids::RegionId::as_str)
                    .collect(),
            );
        }
    }
    let mut faces_by_shell = FastMap::<&str, Vec<&str>>::default();
    for face in &brep.faces {
        faces_by_shell
            .entry(face.shell.as_str())
            .or_default()
            .push(face.id.as_str());
    }
    for shell in &brep.shells {
        if let Some(chain) = stable_ref(shell.id.as_str())
            .and_then(|record| brep.chain_order.shell_faces.get(&record))
        {
            faces_by_shell.insert(
                shell.id.as_str(),
                chain.iter().map(cadmpeg_ir::ids::FaceId::as_str).collect(),
            );
        }
    }
    let mut ring_neighbors = FastMap::default();
    for loop_ in &brep.loops {
        let ring = loop_.coedges();
        for (ordinal, coedge) in ring.iter().enumerate() {
            let key = (&loop_.id, coedge);
            let Some(next_ordinal) =
                ordinal
                    .checked_add(1)
                    .map(|next| if next < ring.len() { next } else { 0 })
            else {
                continue;
            };
            let Some(prev_ordinal) = ordinal.checked_sub(1).or_else(|| ring.len().checked_sub(1))
            else {
                continue;
            };

            ring_neighbors
                .entry(key)
                .or_insert((&ring[next_ordinal], &ring[prev_ordinal]));
        }
    }

    let (face_envelopes, edge_envelopes) = super::face_envelopes::derive(brep);
    let mut topology = AsmHistoricalTopology {
        face_envelopes: face_envelopes.into(),
        edge_envelopes: edge_envelopes.into(),
        bodies: topology_some!(refs(brep.bodies.iter().map(|entity| entity.id.as_str()))).into(),
        regions: topology_some!(refs(brep.regions.iter().map(|entity| entity.id.as_str()))).into(),
        shells: topology_some!(refs(brep.shells.iter().map(|entity| entity.id.as_str()))).into(),
        faces: topology_some!(refs(brep.faces.iter().map(|entity| entity.id.as_str()))).into(),
        loops: topology_some!(refs(brep.loops.iter().map(|entity| entity.id.as_str()))).into(),
        coedges: topology_some!(refs(brep.coedges.iter().map(|entity| entity.id.as_str()))).into(),
        edges: topology_some!(refs(brep.edges.iter().map(|entity| entity.id.as_str()))).into(),
        vertices: topology_some!(refs(brep.vertices.iter().map(|entity| entity.id.as_str())))
            .into(),
        points: topology_some!(refs(brep.points.iter().map(|entity| entity.id.as_str()))).into(),
        surfaces: topology_some!(refs(brep.surfaces.iter().map(|entity| entity.id.as_str())))
            .into(),
        surface_radii: surface_radii.into(),
        surface_cylinders: surface_cylinders.into(),
        surface_planes: surface_planes.into(),
        surface_cones: surface_cones.into(),
        surface_axes: surface_axes.into(),
        curves: topology_some!(refs(brep.curves.iter().map(|entity| entity.id.as_str()))).into(),
        curve_axes: brep
            .curves
            .iter()
            .filter_map(|curve| {
                use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
                let (origin, direction) = match curve.geometry {
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) => {
                        let origin = line_curve.origin().get();
                        let direction = *line_curve.direction().as_raw();
                        (origin, direction)
                    }
                    CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) => {
                        let center = circle_curve.center().get();
                        let axis = *circle_curve.frame().axis().as_raw();
                        (center, axis)
                    }
                    CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve)) => {
                        let center = ellipse_curve.center().get();
                        let axis = *ellipse_curve.frame().axis().as_raw();
                        (center, axis)
                    }
                    _ => return None,
                };
                Some(
                    cadmpeg_f3d_native::history_records::AsmHistoricalCurveAxis {
                        curve: stable_ref(curve.id.as_str())?,
                        origin,
                        direction,
                    },
                )
            })
            .collect(),
        pcurves: topology_some!(refs(brep.pcurves.iter().map(|entity| entity.id.as_str()))).into(),
        persistent_subentity_tags: cadmpeg_f3d_native::history_records::SharedVec::default(),
        pick_tags: cadmpeg_f3d_native::history_records::SharedVec::default(),
        body_regions: topology_some!(relations(brep.bodies.iter().map(|body| {
            (
                body.id.as_str(),
                regions_by_body
                    .get(body.id.as_str())
                    .into_iter()
                    .flatten()
                    .copied(),
            )
        })))
        .into(),
        region_shells: topology_some!(relations(brep.regions.iter().map(|region| {
            (
                region.id.as_str(),
                region.stated_shells().map(cadmpeg_ir::ids::ShellId::as_str),
            )
        })))
        .into(),
        shell_faces: topology_some!(relations(brep.shells.iter().map(|shell| {
            (
                shell.id.as_str(),
                faces_by_shell
                    .get(shell.id.as_str())
                    .into_iter()
                    .flatten()
                    .copied(),
            )
        })))
        .into(),
        shell_wire_edges: topology_some!(relations(brep.shells.iter().map(|shell| {
            (
                shell.id.as_str(),
                shell.wire_edges().map(cadmpeg_ir::ids::EdgeId::as_str),
            )
        })))
        .into(),
        shell_free_vertices: topology_some!(relations(brep.shells.iter().map(|shell| {
            (
                shell.id.as_str(),
                shell.free_vertices().map(cadmpeg_ir::ids::VertexId::as_str),
            )
        })))
        .into(),
        face_loops: topology_some!(relations(brep.faces.iter().map(|face| {
            (
                face.id.as_str(),
                face.loops.stated().map(cadmpeg_ir::ids::LoopId::as_str),
            )
        })))
        .into(),
        loop_coedges: topology_some!(relations(brep.loops.iter().map(|loop_| {
            (
                loop_.id.as_str(),
                loop_
                    .coedges()
                    .iter()
                    .map(cadmpeg_ir::ids::CoedgeId::as_str),
            )
        })))
        .into(),
        coedge_topology: topology_some!(brep
            .coedges
            .iter()
            .map(|coedge| {
                let (next, previous) = ring_neighbors
                    .get(&(&coedge.owner_loop, &coedge.id))
                    .copied()?;
                Some(AsmHistoricalCoedge {
                    coedge: stable_ref(coedge.id.as_str())?,
                    owner_loop: stable_ref(coedge.owner_loop.as_str())?,
                    edge: stable_ref(coedge.edge.as_str())?,
                    next: stable_ref(next.as_str())?,
                    previous: stable_ref(previous.as_str())?,
                    radial_next: stable_ref(coedge.radial_next.as_str())?,
                })
            })
            .collect::<Option<Vec<_>>>())
        .into(),
        edge_vertices: topology_some!(brep
            .edges
            .iter()
            .map(|edge| {
                Some(AsmHistoricalEdge {
                    edge: stable_ref(edge.id.as_str())?,
                    start_vertex: stable_ref(edge.start()?.as_str())?,
                    end_vertex: stable_ref(edge.end()?.as_str())?,
                })
            })
            .collect::<Option<Vec<_>>>())
        .into(),
        face_surfaces: topology_some!(brep
            .faces
            .iter()
            .map(|face| {
                Some(AsmHistoricalCarrierBinding {
                    entity: stable_ref(face.id.as_str())?,
                    carrier: stable_ref(face.surface.as_str())?,
                })
            })
            .collect::<Option<Vec<_>>>())
        .into(),
        face_senses: topology_some!(brep
            .faces
            .iter()
            .map(|face| {
                Some(
                    cadmpeg_f3d_native::history_records::AsmHistoricalFaceSense {
                        face: stable_ref(face.id.as_str())?,
                        forward: face.sense == cadmpeg_ir::topology::Sense::Forward,
                    },
                )
            })
            .collect::<Option<Vec<_>>>())
        .into(),
        edge_curves: topology_some!(brep
            .edges
            .iter()
            .map(|edge| {
                Some(AsmHistoricalOptionalCarrierBinding {
                    entity: stable_ref(edge.id.as_str())?,
                    carrier: match edge.curve() {
                        Some(curve) => Some(stable_ref(curve.as_str())?),
                        None => None,
                    },
                })
            })
            .collect::<Option<Vec<_>>>())
        .into(),
        coedge_pcurves: topology_some!(brep
            .coedges
            .iter()
            .map(|coedge| {
                Some(AsmHistoricalOptionalCarrierBinding {
                    entity: stable_ref(coedge.id.as_str())?,
                    carrier: match coedge.pcurves.first() {
                        Some(use_) => Some(stable_ref(use_.pcurve.as_str())?),
                        None => None,
                    },
                })
            })
            .collect::<Option<Vec<_>>>())
        .into(),
        vertex_points: topology_some!(brep
            .vertices
            .iter()
            .map(|vertex| {
                Some(AsmHistoricalCarrierBinding {
                    entity: stable_ref(vertex.id.as_str())?,
                    carrier: stable_ref(vertex.point.as_str())?,
                })
            })
            .collect::<Option<Vec<_>>>())
        .into(),
        point_positions: topology_some!(brep
            .points
            .iter()
            .map(|point| {
                Some(AsmHistoricalPoint {
                    point: stable_ref(point.id.as_str())?,
                    position: point.position().get(),
                })
            })
            .collect::<Option<Vec<_>>>())
        .into(),
        edge_samples: super::edge_samples::historical_edge_samples_compact(brep)?.into(),
        face_samples: super::face_samples::historical_face_samples(brep).into(),
        body_design_links: last_body_design_links(&body_design_links(brep)?).into(),
    };
    topology.bodies.sort_unstable();
    topology.regions.sort_unstable();
    topology.shells.sort_unstable();
    topology.curves.sort_unstable();
    topology.curve_axes.sort_by_key(|axis| axis.curve);
    for family in [
        &mut topology.body_regions,
        &mut topology.region_shells,
        &mut topology.shell_faces,
        &mut topology.shell_wire_edges,
        &mut topology.shell_free_vertices,
    ] {
        family.sort_by_key(|relation| relation.owner_ref);
    }
    Ok(Some(topology))
}

pub(crate) fn historical_topology_with_tags(
    brep: &crate::brep::Brep,
) -> Result<Option<AsmHistoricalTopology>, cadmpeg_core::CodecError> {
    let Some(mut topology) = historical_topology(&brep.asm)? else {
        return Ok(None);
    };
    for tag in &brep.persistent_subentity_tags {
        let (entity_kind, entity_ref) = match &tag.target {
            cadmpeg_ir::attributes::AttributeTarget::Face(face) => {
                (AsmHistoricalEntityKind::Face, stable_ref(face.as_str()))
            }
            cadmpeg_ir::attributes::AttributeTarget::Edge(edge) => {
                (AsmHistoricalEntityKind::Edge, stable_ref(edge.as_str()))
            }
            _ => continue,
        };
        let Some(entity_ref) = entity_ref else {
            continue;
        };
        let design_references = std::sync::Arc::from(tag.design_references.as_slice());
        let token = cadmpeg_f3d_native::history_records::SharedStr::from(tag.token.as_str());

        topology.persistent_subentity_tags.push(
            cadmpeg_f3d_native::history_records::AsmHistoricalPersistentSubentityTag {
                entity_kind,
                entity_ref,
                selector: tag.selector,
                token,
                token_integer: tag.token_integer,
                discriminator: tag.discriminator,
                design_references,
                ordinal: tag.ordinal,
            },
        );
    }
    topology
        .persistent_subentity_tags
        .sort_by_key(|tag| tag.entity_ref);
    topology.pick_tags = pick_tags(&brep.asm).into();
    Ok(Some(topology))
}

/// The Design picks that the attributes of each face and edge of `brep` store,
/// in entity order.
fn pick_tags(
    brep: &cadmpeg_asm::brep::AsmBrep,
) -> Vec<cadmpeg_f3d_native::history_records::AsmHistoricalPickTags> {
    use cadmpeg_ir::attributes::AttributeTarget;

    let mut tagged = BTreeMap::<i64, (AsmHistoricalEntityKind, BTreeSet<u32>)>::new();
    for attribute in &brep.attributes {
        let (entity_kind, entity_ref) = match &attribute.target.entity {
            AttributeTarget::Face(face) => {
                (AsmHistoricalEntityKind::Face, stable_ref(face.as_str()))
            }
            AttributeTarget::Edge(edge) => {
                (AsmHistoricalEntityKind::Edge, stable_ref(edge.as_str()))
            }
            _ => continue,
        };
        if let Some((entity_ref, pick)) = entity_ref.zip(crate::brep::tracked_pick(attribute)) {
            tagged
                .entry(entity_ref)
                .or_insert_with(|| (entity_kind, BTreeSet::new()))
                .1
                .insert(pick);
        }
    }
    tagged
        .into_iter()
        .map(|(entity_ref, (entity_kind, picks))| {
            cadmpeg_f3d_native::history_records::AsmHistoricalPickTags {
                entity_ref,
                entity_kind,
                picks: picks.into_iter().collect(),
            }
        })
        .collect()
}

pub(super) fn body_design_links(
    brep: &cadmpeg_asm::brep::AsmBrep,
) -> Result<Vec<crate::brep::BodyLinkGroup>, cadmpeg_core::CodecError> {
    let mut links = Vec::new();
    for attribute in &brep.attributes {
        let (mut groups, _) = crate::brep::body_link_groups(attribute)?;
        links.append(&mut groups);
    }
    Ok(links)
}

pub(super) fn last_body_design_links(
    groups: &[crate::brep::BodyLinkGroup],
) -> Vec<AsmHistoricalBodyDesignLink> {
    let mut by_body = BTreeMap::<i64, Vec<&crate::brep::BodyLinkGroup>>::new();
    for group in groups {
        let cadmpeg_ir::attributes::AttributeTarget::Body(body) = &group.link.target else {
            continue;
        };
        let Some(body) = stable_ref(body.as_str()) else {
            continue;
        };
        by_body.entry(body).or_default().push(group);
    }
    by_body
        .into_iter()
        .filter_map(|(body, mut groups)| {
            groups.sort_by_key(|group| group.link.ordinal);
            let ordinal = groups.last()?.link.ordinal;
            let at = groups.partition_point(|group| group.link.ordinal < ordinal);
            let last = *groups.get(at)?;
            groups.truncate(at);
            Some(AsmHistoricalBodyDesignLink {
                body,
                design_id: last.link.design_id.as_str().to_owned(),
                design_reference: last.link.design_reference,
                length_assumed: !last.states_length,
                earlier: groups
                    .into_iter()
                    .map(|group| DesignBodyLink {
                        design_id: group.link.design_id.as_str().to_owned(),
                        design_reference: group.link.design_reference,
                    })
                    .collect(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
