// SPDX-License-Identifier: Apache-2.0
//! Writes a body's B-rep as a `BrepArray` prim (spec §17).

use cadmpeg_ir::topology::Body;

use super::brep::FaceMeshes;
use super::text::{quoted, Integers, Reals};
use super::{records, Placement, Writer, AHEAD_FACES};
use crate::brep::convert::{evaluate, nurbs_only, surface_domain};
use crate::brep::solid::{
    Curves, Packed, EDGE_CURVE_API, SURFACE_API, TRIM_CURVE_API, VERTEX_POINT_API,
};
use crate::brep::{Brep, Catalog};
use cadmpeg_ir::math::portable::Portable;

/// The arrays of a `BrepArray` prim and the IR face of each of its faces.
pub(super) struct BrepPrim {
    bounds: Option<[[f64; 3]; 2]>,
    trimmed: bool,
    properties: Result<super::text::Finished, Box<Packed>>,
    pub(super) faces: Vec<cadmpeg_ir::ids::FaceId>,
}

/// The `BrepArray` prim name of a body written with fallback prims.
pub(super) const PRIM_NAME: &str = "Brep";

/// The largest distance between two trim curves of a loop that join, as a
/// fraction of the larger side of the parameter domain of the face surface.
const TRIM_JOIN: f64 = 1e-9;

/// Whether the trim curves of each loop of `brep`, a NURBS form with a trim
/// curve for each oriented edge, join end to start within [`TRIM_JOIN`].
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

fn tokens(values: impl Iterator<Item = &'static str>) -> Vec<String> {
    values.map(quoted).collect()
}

/// The binary32 value nearest `value` that does not lie on the inner side
/// of it: below for a lower bound, above for an upper bound.
fn outward(value: f64, upper: bool) -> f32 {
    let rounded = crate::text::value::round_f32(value);
    let inside = if upper {
        f64::from(rounded) < value
    } else {
        f64::from(rounded) > value
    };
    if !inside {
        return if rounded == 0.0 { 0.0 } else { rounded };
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

/// Geometry and losses in body order. Naming, placement and material paths
/// depend on the parent prim and are resolved only at emission.
pub(super) struct Prepared<'ir> {
    pub(super) body: &'ir cadmpeg_ir::ids::BodyId,
    pub(super) prims: Vec<super::Geometry<'ir>>,
    pub(super) breps: Vec<String>,
    pub(super) untrimmed_breps: Vec<String>,
    pub(super) pole_breps: Vec<String>,
    pub(super) unmeshed: Vec<String>,
    pub(super) tessellated: bool,
}

impl<'ir> Prepared<'ir> {
    fn build(
        job: &Job<'ir>,
        index: &cadmpeg_ir::index::ModelIndex<'ir>,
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
            unmeshed: Vec::new(),
            tessellated: false,
        };
        let mut meshes = FaceMeshes::new();
        if exact_brep && !job.faces.is_empty() {
            batch.set_options(super::brep::pcurve_options(index, job.display));
            if let Some(mut exported) = records::export(index.ir(), index, body, batch) {
                if exported.placed_skipped && Self::joined_trims(units, &exported).is_none() {
                    let placed =
                        records::export_placed(index.ir(), index, body, exported.meshes.clone());
                    if let Some(placed) =
                        placed.filter(|placed| Self::joined_trims(units, placed) == Some(true))
                    {
                        exported = placed;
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
                if let Some(packed) = result.packed(units, body, exported, holding, brep_depth) {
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
                match nurbs {
                    Some(surface) if whole || !exact => {
                        result.prims.push(Geometry::Patch(face, surface));
                    }
                    _ => meshed.push(&face.id),
                }
            }
            if !meshed.is_empty() {
                batch.set_options(job.display);
                let (mesh, unmeshed) = super::brep::mesh(body, &meshed, batch, meshes);
                result.unmeshed = unmeshed;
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
                        && mesh.colors().is_none()
                        && mesh.texture_coordinates().is_empty()
                        && mesh.channels().is_empty()
                        && mesh.texture_assignments().is_empty()
                        && mesh.triangle_groups().is_empty()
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

    /// Whether the trim curves of each loop of the NURBS form of `exported`
    /// join end to start, or `None` when `exported` has no NURBS form with
    /// trim curves.
    fn joined_trims(units: f64, exported: &records::Exported) -> Option<bool> {
        let records = exported.brep.divided(units);
        let converted = nurbs_only(&records)
            .ok()
            .filter(|converted| converted.trimmed)?;
        Some(loops_join(&converted.brep))
    }

    /// The `BrepArray` arrays of the exported B-rep of `body`.
    fn packed(
        &mut self,
        units: f64,
        body: &Body,
        exported: records::Exported,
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
        let records = exported.brep.divided(units);
        let converted = match crate::brep::convert::nurbs_only(&records) {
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
        let mut packed = Packed::default();
        if let Err(reason) = packed.push(&converted.brep, converted.trimmed) {
            self.breps.push(format!("{name}: {reason}"));
            return None;
        }
        Some(Box::new(BrepPrim {
            bounds: packed.bounds(),
            trimmed: packed.trim_curves.is_some(),
            properties: super::Emitter::properties_at_depth(target_depth, holding, |out| {
                brep_properties(out, &packed);
            })
            .ok_or_else(|| Box::new(packed)),
            faces: exported.faces,
        }))
    }
}

struct BodyJobPrep<'w, 'ir> {
    index: &'w cadmpeg_ir::index::ModelIndex<'ir>,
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
                        || super::whole_domain_of(self.index, face, nurbs)
                });
                let patch = nurbs
                    .filter(|_| whole || super::trims::trim_loops_of(self.index, face).is_some());
                (face, patch, whole)
            })
            .collect();
        let display = self
            .mesh_options
            .get(&body.id)
            .copied()
            .unwrap_or_else(|| super::brep::mesh_options(self.index, body));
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
    /// Batch whole bodies up to and including the one that reaches the face target.
    pub(super) fn mesh_ahead(&mut self, bodies: &[QueuedBody<'ir>], target: usize) -> usize {
        self.mesh_ahead_with_workers(bodies, target, cadmpeg_core::parallelism::parallelism())
    }

    pub(super) fn mesh_ahead_with_workers(
        &mut self,
        bodies: &[QueuedBody<'ir>],
        target: usize,
        workers: usize,
    ) -> usize {
        // Every body of a batch may run at once, a large one beside others.
        const IN_FLIGHT: u64 = 256 << 20;
        const FACE_WEIGHT: u64 = 64 << 10;
        let mut jobs = Vec::new();
        let mut face_count = 0;
        if workers <= 1 || bodies.len() < 4 {
            for &queued in bodies {
                let job = BodyJobPrep {
                    index: &self.index,
                    positions: &self.positions,
                    body_tessellations: &self.body_tessellations,
                    mesh_options: &self.mesh_options,
                }
                .prepare(queued);
                face_count += job.faces.len();
                self.mesh_options
                    .entry(queued.body.id.clone())
                    .or_insert(job.display);
                jobs.push(job);
                if face_count >= target {
                    break;
                }
            }
        } else {
            self.index.child_lists();
            let wave_len = workers.checked_mul(2).unwrap_or(workers).max(16);
            for chunk in bodies.chunks(wave_len) {
                let next = std::sync::atomic::AtomicUsize::new(0);
                let collected = std::sync::Mutex::new(Vec::new());
                let prep = BodyJobPrep {
                    index: &self.index,
                    positions: &self.positions,
                    body_tessellations: &self.body_tessellations,
                    mesh_options: &self.mesh_options,
                };
                let worker = || {
                    let mut local = Vec::new();
                    loop {
                        let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&queued) = chunk.get(idx) else {
                            break;
                        };
                        local.push((idx, prep.prepare(queued)));
                    }
                    collected
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push(local);
                };
                let helpers = workers.min(chunk.len()).max(1) - 1;
                cadmpeg_core::parallelism::join_pool(helpers, &worker, worker);
                let mut ordered: Vec<Option<Job<'ir>>> = (0..chunk.len()).map(|_| None).collect();
                for part in collected
                    .into_inner()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                {
                    for (idx, job) in part {
                        ordered[idx] = Some(job);
                    }
                }
                for job in ordered.into_iter().flatten() {
                    face_count += job.faces.len();
                    self.mesh_options
                        .entry(job.body.id.clone())
                        .or_insert(job.display);
                    jobs.push(job);
                    if face_count >= target {
                        break;
                    }
                }
                if face_count >= target {
                    break;
                }
            }
        }
        let index = &self.index;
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
                |job, batch| Prepared::build(job, index, batch, units, exact, holding),
            )
            .into();
        jobs.len()
    }

    /// Writes `packed` as a `BrepArray` prim named `name`.
    pub(super) fn brep_array_prim(
        &mut self,
        brep: BrepPrim,
        name: &str,
        body: &Body,
        placement: &Placement<'_>,
    ) {
        let mut schemas = vec![VERTEX_POINT_API, EDGE_CURVE_API, SURFACE_API];
        if brep.trimmed {
            schemas.push(TRIM_CURVE_API);
        }
        let mut placement = placement.clone();
        placement.metadata.push(format!(
            "prepend apiSchemas = [{}]",
            schemas
                .iter()
                .map(|schema| quoted(schema))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        let binding = self.binding_path(&body.id.to_string());
        self.geometry_head(
            crate::brep::solid::PRIM_TYPE,
            name,
            &placement,
            binding.as_deref(),
        );
        if let Some([min, max]) = brep.bounds {
            let low = min.map(|value| outward(value, false));
            let high = max.map(|value| outward(value, true));
            super::extent(&mut self.out, Some((low, high)));
        }
        self.color_primvars(body.color);
        match brep.properties {
            Ok(properties) => self.out.append(properties),
            Err(packed) => brep_properties(&mut self.out, &packed),
        }
        self.face_subsets(&brep.faces);
        self.out.close();
    }
}

fn brep_properties(out: &mut super::Emitter, packed: &Packed) {
    out.values(
        "uniform double[] brep:intersectTol3d",
        &packed.intersect_tol,
        "",
        &Reals,
    );
    out.values("uniform double3[] brep:extent", &packed.extent, "", &Reals);
    out.values(
        "uniform uint[] brep:regionCount",
        &packed.region_count,
        "",
        &Integers,
    );
    out.values(
        "uniform uint[] region:shellCount",
        &packed.region_shell_count,
        "",
        &Integers,
    );
    out.array(
        "uniform token[] region:type",
        &tokens(packed.region_solid.iter().map(
            |solid| {
                if *solid {
                    "solidRegion"
                } else {
                    "voidRegion"
                }
            },
        )),
        "",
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
    out.array(
        "uniform token[] shell:pointType",
        &tokens(
            packed
                .shell_point
                .iter()
                .map(|point| if *point { "BrepPointAPI" } else { "none" }),
        ),
        "",
    );
    out.values(
        "uniform uint[] faceuse:faceIndex",
        &packed.faceuse_face,
        "",
        &Integers,
    );
    out.array(
        "uniform token[] faceuse:orientationType",
        &tokens(
            packed
                .faceuse_same
                .iter()
                .map(|same| if *same { "same" } else { "opposite" }),
        ),
        "",
    );
    out.values(
        "uniform uint[] face:loopCount",
        &packed.face_loop_count,
        "",
        &Integers,
    );
    out.array(
        "uniform token[] face:surfaceType",
        &tokens(packed.face_loop_count.iter().map(|_| SURFACE_API)),
        "",
    );
    out.array(
        "uniform token[] face:trimType",
        &tokens(packed.face_loop_count.iter().map(|_| "general")),
        "",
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
    out.array(
        "uniform token[] edgeuse:orientationType",
        &tokens(
            packed
                .edgeuse_same
                .iter()
                .map(|same| if *same { "same" } else { "opposite" }),
        ),
        "",
    );
    out.values(
        "uniform uint[] edgeuse:nextRadialEUIndex",
        &packed.edgeuse_next_radial,
        "",
        &Integers,
    );
    out.array(
        "uniform token[] edgeuse:thisRadialEntryType",
        &tokens(packed.edgeuse_top_entry.iter().map(
            |top| {
                if *top {
                    "topEntry"
                } else {
                    "bottomEntry"
                }
            },
        )),
        "",
    );
    out.array(
        "uniform token[] edge:curveType",
        &tokens(packed.edge_vertices.iter().map(|_| "BrepCurve3dNurbAPI")),
        "",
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
    out.array(
        "uniform token[] vertex:pointType",
        &tokens(packed.vertices.iter().map(|_| "BrepPointAPI")),
        "",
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
}
impl Writer<'_> {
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
            self.prim_head(
                "def GeomSubset",
                &name,
                &["prepend apiSchemas = [\"MaterialBindingAPI\"]".to_owned()],
            );
            self.out.open();
            self.out.line("uniform token elementType = \"face\"");
            self.out.line("uniform token familyName = \"materialBind\"");
            self.out.array(
                "int[] indices",
                &indices.iter().map(ToString::to_string).collect::<Vec<_>>(),
                "",
            );
            self.out.line(&format!("rel material:binding = <{path}>"));
            self.out.close();
        }
    }
}

/// Writes packed NURBS curves under `prefix`, with control vertices of
/// `point_type`.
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
