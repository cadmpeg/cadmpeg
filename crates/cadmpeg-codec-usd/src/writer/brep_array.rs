// SPDX-License-Identifier: Apache-2.0
//! Writes a body's B-rep as a `PrelimBrep` prim (spec §17).

use cadmpeg_core::parallelism::Schedule;
use cadmpeg_ir::topology::Body;

use super::brep::FaceMeshes;
use super::text::{api_schemas, quoted, Integers, Reals};
use super::{records, Patch, Placement, Writer, AHEAD_FACES};
use crate::brep::convert::{evaluate, nurbs_only, surface_domain};
use crate::brep::solid::{
    exact, Curves, Packed, EDGE_CURVE_API, SURFACE_API, TRIM_CURVE_API, VERTEX_POINT_API,
};
use crate::brep::{Brep, Catalog};
use cadmpeg_ir::math::portable::Portable;

pub(super) struct BrepPrim {
    bounds: Option<[[f64; 3]; 2]>,
    trimmed: bool,
    carriers: Vec<&'static str>,
    properties: Result<super::text::Finished, Box<(Packed, Vec<exact::Instance>)>>,
    pub(super) faces: Vec<cadmpeg_ir::ids::FaceId>,
    edges: Vec<(cadmpeg_ir::ids::EdgeId, usize)>,
    vertices: Vec<(cadmpeg_ir::ids::VertexId, usize)>,
}

/// The records of a body, and the same B-rep with NURBS carriers only.
struct Conversion {
    records: Brep,
    nurbs: crate::brep::convert::Converted,
}

pub(super) const PRIM_NAME: &str = "Brep";

const TRIM_JOIN: f64 = 1e-9;

fn loops_join(brep: &Brep) -> bool {
    let ends = |oriented: usize| {
        let (Catalog::Nurbs, index) = brep.oriented_edges.get(oriented)?.pcurve? else {
            return None;
        };
        let curve = brep.nurbs_pcurves.get(index)?;
        let low = *curve.knots.get(curve.order.checked_sub(1)?)?;
        let high = *curve.knots.get(curve.points.len())?;
        Some([evaluate(curve, low)?, evaluate(curve, high)?])
    };
    brep.faces.iter().all(|face| {
        let (Catalog::Nurbs, surface) = face.surface else {
            return false;
        };
        let Some(domain) = brep.nurbs_surfaces.get(surface).and_then(surface_domain) else {
            return false;
        };
        let reach = TRIM_JOIN * (domain[0][1] - domain[0][0]).max(domain[1][1] - domain[1][0]);
        face.loops.iter().all(|loop_| {
            let Some(loop_) = brep.loops.get(*loop_) else {
                return false;
            };
            let uses = &loop_.oriented_edges;
            (0..uses.len()).all(|at| {
                let next = uses[(at + 1) % uses.len()];
                match (ends(uses[at]), ends(next)) {
                    (Some([_, end]), Some([start, _])) => {
                        (end[0] - start[0]).portable_hypot(end[1] - start[1]) <= reach
                    }
                    _ => false,
                }
            })
        })
    })
}

fn outward(value: f64, upper: bool) -> f32 {
    let rounded = crate::text::value::round_f32(value);
    let inside = if upper {
        f64::from(rounded) < value
    } else {
        f64::from(rounded) > value
    };
    if !inside {
        return rounded + 0.0;
    }
    let bits = rounded.to_bits();
    let away = (rounded >= 0.0) == upper;
    let step = if away { bits + 1 } else { bits - 1 };
    if rounded == 0.0 {
        return if upper {
            f32::from_bits(1)
        } else {
            -f32::from_bits(1)
        };
    }
    f32::from_bits(step)
}

#[derive(Clone, Copy)]
pub(super) struct QueuedBody<'ir> {
    pub(super) body: &'ir Body,
    pub(super) parent_depth: usize,
}

struct Job<'ir> {
    body: &'ir Body,
    display: cadmpeg_tessellate::Options,
    faces: Vec<(
        &'ir cadmpeg_ir::topology::Face,
        Option<&'ir cadmpeg_ir::geometry::nurbs::NurbsSurface>,
        bool,
    )>,
    meshes: Vec<&'ir cadmpeg_ir::tessellation::Tessellation>,
    parent_depth: usize,
    has_wires: bool,
}

pub(super) struct Prepared<'ir> {
    pub(super) body: &'ir cadmpeg_ir::ids::BodyId,
    pub(super) prims: Vec<super::Geometry<'ir>>,
    pub(super) breps: Vec<String>,
    pub(super) untrimmed_breps: Vec<String>,
    pub(super) pole_breps: Vec<String>,
    pub(super) unprojected_guides: usize,
    pub(super) outside_pcurve_ranges: usize,
    pub(super) faults: super::brep::FaceFaults,
    /// The resource limit that stopped the export of the body's B-rep.
    pub(super) refusal: Option<cadmpeg_core::decode::ResourceLimit>,
    pub(super) tessellated: bool,
}

impl<'ir> Prepared<'ir> {
    fn build(
        job: &Job<'ir>,
        index: &cadmpeg_ir::index::ModelIndex<'ir>,
        records: &cadmpeg_ir::index::ModelIndex<'_>,
        batch: &mut cadmpeg_tessellate::FaceBatch<'_, 'ir>,
        units: f64,
        exact_brep: bool,
        holding: bool,
    ) -> Self {
        use super::Geometry;
        let body = job.body;
        let mut result = Self {
            body: &body.id,
            prims: Vec::new(),
            breps: Vec::new(),
            untrimmed_breps: Vec::new(),
            pole_breps: Vec::new(),
            unprojected_guides: 0,
            outside_pcurve_ranges: 0,
            faults: super::brep::FaceFaults::default(),
            refusal: None,
            tessellated: false,
        };
        let mut meshes = FaceMeshes::new();
        if exact_brep && !job.faces.is_empty() {
            batch.set_options(super::brep::pcurve_options(index, job.display));
            let exported = match records::export(records, index, body, batch) {
                Ok(exported) => exported,
                Err(limit) => {
                    result.refusal = Some(limit);
                    return result;
                }
            };
            if let Some(mut exported) = exported {
                let mut converted = Self::convert_exported(units, &exported);
                if exported.placed_skipped && !Self::joined(&converted) {
                    match records::export_placed(records, body, exported.meshes.clone()) {
                        Ok(Some(placed)) => {
                            let placed_converted = Self::convert_exported(units, &placed);
                            if Self::joined(&placed_converted) {
                                exported = placed;
                                converted = placed_converted;
                            }
                        }
                        Ok(None) => {}
                        Err(limit) => {
                            result.refusal = Some(limit);
                            return result;
                        }
                    }
                }
                meshes = std::mem::take(&mut exported.meshes);
                let has_fallback = !job.meshes.is_empty() || !job.faces.is_empty();
                let brep_depth = if holding {
                    0
                } else {
                    job.parent_depth
                        + if body.transform.is_none() && !job.has_wires && !has_fallback {
                            1
                        } else {
                            2
                        }
                };
                if let Some(packed) = result.packed(body, exported, converted, holding, brep_depth)
                {
                    result.prims.push(Geometry::Brep(packed));
                }
            }
        }
        let exact = !result.prims.is_empty();
        if (exact || job.faces.is_empty()) && !job.meshes.is_empty() {
            result
                .prims
                .extend(job.meshes.iter().copied().map(Geometry::Mesh));
        } else if !job.faces.is_empty() {
            let mut meshed = Vec::new();
            for &(face, nurbs, whole) in &job.faces {
                let positive = nurbs.is_some_and(|surface| {
                    surface.weights().is_none_or(|rows| {
                        rows.iter()
                            .flatten()
                            .copied()
                            .all(|weight| records::positive_weight(weight).is_some())
                    })
                });
                let patch = match nurbs.filter(|_| positive) {
                    Some(surface) if whole => Some((surface, None)),
                    Some(surface) if !exact => super::trims::trim_loops(records, face, surface)
                        .map(|loops| (surface, Some(loops))),
                    _ => None,
                };
                match patch {
                    Some((surface, trims)) => result.prims.push(Geometry::Patch(Patch {
                        face,
                        surface,
                        trims,
                    })),
                    None => meshed.push(&face.id),
                }
            }
            if !meshed.is_empty() {
                batch.set_options(job.display);
                let (mesh, faults) = super::brep::mesh(body, &meshed, batch, meshes);
                result.faults = faults;
                if let Some((mesh, faces)) = mesh {
                    result.tessellated = !exact;
                    let prim_count = result.prims.len() + 1 + usize::from(job.has_wires);
                    let target_depth = if holding {
                        0
                    } else {
                        job.parent_depth
                            + if body.transform.is_none() && prim_count == 1 {
                                1
                            } else {
                                2
                            }
                    };
                    let properties =
                        super::Emitter::properties_at_depth(target_depth, holding, |out| {
                            super::mesh_properties(out, units, &mesh);
                        })
                        .map(Box::new);
                    let can_drop_mesh = properties.is_some()
                        && !mesh.stated_properties().any(super::read_from_the_mesh)
                        && matches!(mesh.of, cadmpeg_ir::tessellation::Meshed::Body { .. })
                        && mesh.state.is_none();
                    let tessellation_id = mesh.id.clone();
                    let kept_mesh = (!can_drop_mesh).then(|| Box::new(mesh));
                    result.prims.push(Geometry::Meshed(
                        kept_mesh,
                        tessellation_id,
                        faces,
                        properties,
                    ));
                }
            }
        }
        result
    }

    fn convert_exported(units: f64, exported: &records::Exported) -> Result<Conversion, String> {
        let records = exported.brep.divided(units);
        let nurbs = nurbs_only(&records)?;
        Ok(Conversion { records, nurbs })
    }

    fn joined(converted: &Result<Conversion, String>) -> bool {
        matches!(converted, Ok(Conversion { nurbs, .. }) if nurbs.trimmed && loops_join(&nurbs.brep))
    }

    fn packed(
        &mut self,
        body: &Body,
        exported: records::Exported,
        converted: Result<Conversion, String>,
        holding: bool,
        target_depth: usize,
    ) -> Option<Box<BrepPrim>> {
        let name = body.name.clone().unwrap_or_else(|| body.id.to_string());
        if exported.unwritten.faces > 0 || exported.unwritten.edges > 0 {
            self.breps.push(format!(
                "{name}: {} faces and {} edges have no carrier record",
                exported.unwritten.faces, exported.unwritten.edges
            ));
            return None;
        }
        if exported.unwritten.outer_loops > 0 {
            self.breps.push(format!(
                "{name}: {} faces do not tell which of their loops is the outer one",
                exported.unwritten.outer_loops
            ));
            return None;
        }
        let Conversion {
            records,
            nurbs: converted,
        } = match converted {
            Ok(converted) => converted,
            Err(reason) => {
                self.breps.push(format!("{name}: {reason}"));
                return None;
            }
        };
        if !converted.trimmed {
            self.untrimmed_breps.push(name.clone());
        }
        if exported.unwritten.pole_uses > 0 {
            self.pole_breps.push(name.clone());
        }
        self.unprojected_guides += converted.unprojected_guides;
        self.outside_pcurve_ranges += exported.unwritten.outside_pcurve_ranges;
        let mut packed = Packed::default();
        if let Err(reason) = packed.push(&converted.brep, converted.trimmed) {
            self.breps.push(format!("{name}: {reason}"));
            return None;
        }
        let carriers = exact::instances(&records, &converted.brep);
        Some(Box::new(BrepPrim {
            carriers: carriers.iter().map(|instance| instance.name).collect(),
            bounds: packed.bounds(),
            trimmed: packed.trim_curves.is_some(),
            properties: super::Emitter::properties_at_depth(target_depth, holding, |out| {
                brep_properties(out, &packed, &carriers);
            })
            .ok_or_else(|| Box::new((packed, carriers))),
            faces: exported.faces,
            edges: exported.edges,
            vertices: exported.vertices,
        }))
    }
}

struct BodyJobPrep<'w, 'ir> {
    index: &'w cadmpeg_ir::index::ModelIndex<'ir>,
    records: &'w cadmpeg_ir::index::ModelIndex<'ir>,
    positions: &'w super::FastMap<&'ir str, u32>,
    body_tessellations: &'w std::collections::BTreeMap<
        &'ir cadmpeg_ir::ids::BodyId,
        Vec<&'ir cadmpeg_ir::tessellation::Tessellation>,
    >,
    mesh_options:
        &'w std::collections::BTreeMap<cadmpeg_ir::ids::BodyId, cadmpeg_tessellate::Options>,
}

impl<'ir> BodyJobPrep<'_, 'ir> {
    fn prepare(&self, queued: QueuedBody<'ir>) -> Job<'ir> {
        let body = queued.body;
        let meshes = self
            .body_tessellations
            .get(&body.id)
            .cloned()
            .unwrap_or_default();
        let has_wires = {
            let lists = self.index.child_lists();
            lists.stated_body_regions(&body.id).iter().any(|region| {
                region.stated_shells().any(|shell_id| {
                    self.index
                        .shells(shell_id.as_str(), cadmpeg_ir::index::StandardIndex)
                        .is_some_and(|shell| shell.wire_edges().next().is_some())
                })
            })
        };
        let faces: Vec<_> = super::body_faces_of(self.index, self.positions, body)
            .into_iter()
            .map(|(face, surface)| {
                let nurbs = surface.and_then(super::nurbs_surface);
                let whole = nurbs.is_some_and(|nurbs| {
                    face.loops
                        .boundary()
                        .is_some_and(cadmpeg_ir::topology::FaceBoundary::is_empty)
                        || super::whole_domain_of(self.records, face, nurbs)
                });
                (face, nurbs, whole)
            })
            .collect();
        let display = self
            .mesh_options
            .get(&body.id)
            .copied()
            .unwrap_or_else(|| cadmpeg_tessellate::display_options(self.index, &body.id));
        Job {
            body,
            display,
            faces,
            meshes,
            parent_depth: queued.parent_depth,
            has_wires,
        }
    }
}

impl<'ir> Writer<'ir> {
    pub(super) fn mesh_ahead(&mut self, bodies: &[QueuedBody<'ir>], target: usize) -> usize {
        self.mesh_ahead_with_workers(bodies, target, cadmpeg_core::parallelism::parallelism())
    }

    pub(super) fn mesh_ahead_with_workers(
        &mut self,
        bodies: &[QueuedBody<'ir>],
        target: usize,
        workers: usize,
    ) -> usize {
        const IN_FLIGHT: u64 = 256 << 20;
        const FACE_WEIGHT: u64 = 16 << 10;
        let mut jobs = Vec::new();
        let mut face_count = 0;
        let wave_len = if workers <= 1 || bodies.len() < 4 {
            1
        } else {
            self.index.child_lists();
            workers.checked_mul(2).unwrap_or(workers).max(16)
        };
        'waves: for wave in bodies.chunks(wave_len) {
            let prep = BodyJobPrep {
                index: &self.index,
                records: self.drawn.as_ref().unwrap_or(&self.index),
                positions: &self.positions,
                body_tessellations: &self.body_tessellations,
                mesh_options: &self.mesh_options,
            };
            let prepared = Schedule::at_once(workers).map(wave.len(), |at| prep.prepare(wave[at]));
            for job in prepared {
                face_count += job.faces.len();
                self.mesh_options
                    .entry(job.body.id.clone())
                    .or_insert(job.display);
                jobs.push(job);
                if face_count >= target {
                    break 'waves;
                }
            }
        }
        let index = &self.index;
        let records = self.drawn.as_ref().unwrap_or(index);
        let units = self.millimetres_per_unit;
        let exact = self.exact_brep;
        let holding = self.out.holds_arrays();
        self.prepared = self
            .tessellator
            .map_batches(
                &jobs,
                IN_FLIGHT,
                |job| {
                    cadmpeg_core::decode::u64_from_index(job.faces.len().clamp(1, AHEAD_FACES))
                        * FACE_WEIGHT
                },
                |job, batch| Prepared::build(job, index, records, batch, units, exact, holding),
            )
            .into();
        jobs.len()
    }

    pub(super) fn brep_array_prim(
        &mut self,
        brep: BrepPrim,
        name: &str,
        body: &Body,
        placement: &Placement<'_>,
    ) {
        let mut schemas = [VERTEX_POINT_API, EDGE_CURVE_API, SURFACE_API]
            .map(str::to_owned)
            .to_vec();
        if brep.trimmed {
            schemas.push(TRIM_CURVE_API.to_owned());
        }
        for name in &brep.carriers {
            schemas.push(format!("{}{name}", exact::API_PREFIX));
        }
        let mut placement = placement.clone();
        placement.metadata.push(api_schemas(&schemas));
        let binding = self.binding_path(&body.id);
        self.geometry_head(
            crate::brep::solid::PRIM_TYPE,
            name,
            &placement,
            binding.as_deref(),
        );
        if self.tracks {
            self.hold_elements(&brep);
        }
        if let Some([min, max]) = brep.bounds {
            let low = min.map(|value| outward(value, false));
            let high = max.map(|value| outward(value, true));
            super::extent(&mut self.out, Some((low, high)));
        }
        self.color_primvars(self.display.color(&body.id));
        match brep.properties {
            Ok(properties) => self.out.append(properties),
            Err(arrays) => brep_properties(&mut self.out, &arrays.0, &arrays.1),
        }
        self.drain_stream();
        self.face_subsets(&brep.faces);
        self.out.close();
        self.drain_stream();
    }
}

fn brep_properties(out: &mut super::Emitter, packed: &Packed, carriers: &[exact::Instance]) {
    use super::text::{BoolToken, ConstToken};
    if let [tolerance] = packed.intersect_tol.as_slice() {
        out.line(&format!(
            "uniform double brep:intersectTol3d = {}",
            super::real(*tolerance)
        ));
    }
    out.values(
        "uniform uint[] region:shellCount",
        &packed.region_shell_count,
        "",
        &Integers,
    );
    out.values(
        "uniform token[] region:type",
        &packed.region_solid,
        "",
        &BoolToken("\"solidRegion\"", "\"voidRegion\""),
    );
    out.values(
        "uniform uint[] shell:faceuseCount",
        &packed.shell_faceuse_count,
        "",
        &Integers,
    );
    out.values(
        "uniform uint[] shell:wireEdgeCount",
        &packed.shell_wire_edge_count,
        "",
        &Integers,
    );
    out.values(
        "uniform token[] shell:pointType",
        &packed.shell_point,
        "",
        &BoolToken("\"BrepPointAPI\"", "\"none\""),
    );
    out.values(
        "uniform uint[] faceuse:faceIndex",
        &packed.faceuse_face,
        "",
        &Integers,
    );
    out.values(
        "uniform token[] faceuse:orientationType",
        &packed.faceuse_same,
        "",
        &BoolToken("\"same\"", "\"opposite\""),
    );
    out.values(
        "uniform uint[] face:loopCount",
        &packed.face_loop_count,
        "",
        &Integers,
    );
    out.values(
        "uniform token[] face:surfaceType",
        &packed.face_loop_count,
        "",
        &ConstToken("\"BrepSurfaceNurbAPI\""),
    );
    out.values(
        "uniform token[] face:trimType",
        &packed.face_loop_count,
        "",
        &ConstToken("\"general\""),
    );
    out.values(
        "uniform double2[] face:range",
        &packed.face_range,
        "",
        &Reals,
    );
    out.values(
        "uniform uint[] loop:edgeuseCount",
        &packed.loop_edgeuse_count,
        "",
        &Integers,
    );
    out.values(
        "uniform uint[] loop:vertexIndex",
        &packed.loop_vertex,
        "",
        &Integers,
    );
    out.values(
        "uniform uint[] edgeuse:edgeIndex",
        &packed.edgeuse_edge,
        "",
        &Integers,
    );
    out.values(
        "uniform token[] edgeuse:orientationType",
        &packed.edgeuse_same,
        "",
        &BoolToken("\"same\"", "\"opposite\""),
    );
    out.values(
        "uniform uint[] edgeuse:nextRadialEUIndex",
        &packed.edgeuse_next_radial,
        "",
        &Integers,
    );
    out.values(
        "uniform token[] edgeuse:thisRadialEntryType",
        &packed.edgeuse_top_entry,
        "",
        &BoolToken("\"topEntry\"", "\"bottomEntry\""),
    );
    out.values(
        "uniform token[] edge:curveType",
        &packed.edge_vertices,
        "",
        &ConstToken("\"BrepCurve3dNurbAPI\""),
    );
    out.values(
        "uniform double[] edge:range",
        &packed.edge_range,
        "",
        &Reals,
    );
    out.values(
        "uniform int2[] edge:vertexIndices",
        &packed.edge_vertices,
        "",
        &Integers,
    );
    out.array("uniform token[] wireEdge:curveType", &[], "");
    out.array("uniform double[] wireEdge:range", &[], "");
    out.array("uniform int2[] wireEdge:vertexIndices", &[], "");
    out.values(
        "uniform token[] vertex:pointType",
        &packed.vertices,
        "",
        &ConstToken("\"BrepPointAPI\""),
    );
    out.values(
        "uniform point3d[] brep:vertexPoint:point:position",
        &packed.vertices,
        "",
        &Reals,
    );
    curves(
        out,
        "brep:edge3dNurb:curve3d:nurb",
        &packed.edge_curves,
        "point3d",
    );
    let surfaces = &packed.surfaces;
    let prefix = "brep:surface:nurb";
    out.values(
        &format!("uniform point3d[] {prefix}:controlVertices"),
        &surfaces.control_vertices,
        "",
        &Reals,
    );
    out.values(
        &format!("uniform uint[] {prefix}:uVertexCount"),
        &surfaces.u_vertex_count,
        "",
        &Integers,
    );
    out.values(
        &format!("uniform uint[] {prefix}:vVertexCount"),
        &surfaces.v_vertex_count,
        "",
        &Integers,
    );
    out.values(
        &format!("uniform uint[] {prefix}:uOrder"),
        &surfaces.u_order,
        "",
        &Integers,
    );
    out.values(
        &format!("uniform uint[] {prefix}:vOrder"),
        &surfaces.v_order,
        "",
        &Integers,
    );
    out.values(
        &format!("uniform double[] {prefix}:uKnots"),
        &surfaces.u_knots,
        "",
        &Reals,
    );
    out.values(
        &format!("uniform double[] {prefix}:vKnots"),
        &surfaces.v_knots,
        "",
        &Reals,
    );
    out.values(
        &format!("uniform double[] {prefix}:weights"),
        &surfaces.weights,
        "",
        &Reals,
    );
    if let Some(trims) = &packed.trim_curves {
        curves(out, "brep:curveUv:nurb", trims, "double2");
    }
    for carrier in carriers {
        exact_carriers(out, carrier);
    }
}

fn exact_carriers(out: &mut super::Emitter, carrier: &exact::Instance) {
    for (field, value) in [
        ("elementType", carrier.element),
        ("carrierType", carrier.carrier),
    ] {
        out.line(&format!(
            "uniform token {} = {}",
            carrier.property(field),
            quoted(value)
        ));
    }
    out.values(
        &format!("uniform int[] {}", carrier.property("elementIndices")),
        &carrier.elements,
        "",
        &Integers,
    );
    for (type_name, field, values) in [
        ("point3d", "origin", &carrier.origin),
        ("vector3d", "axis", &carrier.axis),
        ("vector3d", "refDirection", &carrier.reference),
    ] {
        if !values.is_empty() {
            let name = format!("uniform {type_name}[] {}", carrier.property(field));
            out.values(&name, values, "", &Reals);
        }
    }
    for (field, values) in [
        ("radius", &carrier.radius),
        ("secondaryRadius", &carrier.second_radius),
        ("semiAngle", &carrier.semi_angle),
    ] {
        if !values.is_empty() {
            let name = format!("uniform double[] {}", carrier.property(field));
            out.values(&name, values, "", &Reals);
        }
    }
}

impl Writer<'_> {
    fn hold_elements(&mut self, brep: &BrepPrim) {
        use crate::design::{EDGE, FACE, VERTEX};
        let path = self.out.path();
        for (index, face) in brep.faces.iter().enumerate() {
            self.scene.hold(face.as_str(), &path, FACE, Some(index));
        }
        for (edge, index) in &brep.edges {
            self.scene.hold(edge.as_str(), &path, EDGE, Some(*index));
        }
        for (vertex, index) in &brep.vertices {
            self.scene
                .hold(vertex.as_str(), &path, VERTEX, Some(*index));
        }
    }

    /// Writes a `GeomSubset` of the faces of each material that an
    /// appearance binding binds to faces (spec §17.4).
    fn face_subsets(&mut self, faces: &[cadmpeg_ir::ids::FaceId]) {
        let mut groups: std::collections::BTreeMap<String, Vec<usize>> =
            std::collections::BTreeMap::new();
        for (index, face) in faces.iter().enumerate() {
            if let Some(path) = self.face_binding_path(face) {
                groups.entry(path).or_default().push(index);
            }
        }
        let mut names = super::Names::default();
        for (path, indices) in groups {
            let name = names.unique(path.rsplit('/').next().unwrap_or("Faces"));
            self.geom_subset(&name, "materialBind", &indices, Some(&path));
        }
    }
}

fn curves<const N: usize>(
    out: &mut super::Emitter,
    prefix: &str,
    curves: &Curves<N>,
    point_type: &str,
) {
    out.values(
        &format!("uniform {point_type}[] {prefix}:controlVertices"),
        &curves.control_vertices,
        "",
        &Reals,
    );
    out.values(
        &format!("uniform uint[] {prefix}:vertexCount"),
        &curves.vertex_count,
        "",
        &Integers,
    );
    out.values(
        &format!("uniform uint[] {prefix}:order"),
        &curves.order,
        "",
        &Integers,
    );
    out.values(
        &format!("uniform double[] {prefix}:knots"),
        &curves.knots,
        "",
        &Reals,
    );
    out.values(
        &format!("uniform double[] {prefix}:weights"),
        &curves.weights,
        "",
        &Reals,
    );
}

#[cfg(test)]
mod tests;
