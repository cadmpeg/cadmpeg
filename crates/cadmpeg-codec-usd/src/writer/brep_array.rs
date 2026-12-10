// SPDX-License-Identifier: Apache-2.0
//! Writes a body's B-rep as a `BrepArray` prim (spec §17).

use std::collections::BTreeMap;

use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::Body;

use super::brep::FaceMeshes;
use super::text::{push_formatted, push_real, push_tuple, quoted};
use super::{records, Placement, Writer};
use crate::brep::convert::{evaluate, nurbs_only, surface_domain};
use crate::brep::solid::{
    Curves, Packed, EDGE_CURVE_API, SURFACE_API, TRIM_CURVE_API, VERTEX_POINT_API,
};
use crate::brep::{Brep, Catalog};
use cadmpeg_ir::math::portable::Portable;

/// The arrays of a `BrepArray` prim and the IR face of each of its faces.
pub(super) struct BrepPrim {
    pub(super) packed: Packed,
    pub(super) faces: Vec<cadmpeg_ir::ids::FaceId>,
}

/// The `BrepArray` prim name of a body written with fallback prims.
pub(super) const PRIM_NAME: &str = "Brep";

/// Most faces that [`Writer::mesh_ahead`] meshes at once.
const AHEAD_FACES: usize = 512;

/// The largest distance between two trim curves of a loop that join, as a
/// fraction of the larger side of the parameter domain of the face surface.
const TRIM_JOIN: f64 = 1e-9;

/// The bodies whose B-rep export faces the tessellator meshed ahead.
#[derive(Default)]
pub(super) struct Ahead<'ir> {
    /// The face count of each body not yet exported.
    bodies: BTreeMap<&'ir BodyId, usize>,
    /// The faces of the bodies exported since the faces were meshed.
    taken: usize,
}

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

/// `value` with a negative zero written as zero.
fn unsigned_zero(value: f64) -> f64 {
    if value == 0.0 {
        0.0
    } else {
        value
    }
}

fn real_item(line: &mut String, value: f64) {
    push_real(line, unsigned_zero(value));
}

fn tuple_item<const N: usize>(line: &mut String, value: [f64; N]) {
    push_tuple(line, &value.map(unsigned_zero));
}

fn count_item(line: &mut String, value: u32) {
    push_formatted(line, format_args!("{value}"));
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

impl Writer<'_> {
    /// The `BrepArray` arrays of `body`, in metres, or `None` when a face or
    /// edge of the body has no NURBS form, and the tessellation of each face
    /// meshed on the way.
    pub(super) fn brep_packed(&mut self, body: &Body) -> (Option<Box<BrepPrim>>, FaceMeshes) {
        self.mesh_ahead(body);
        let display = self.mesh_options(body);
        self.tessellator
            .set_options(super::brep::pcurve_options(&self.index, display));
        let Some(mut exported) = records::export(self.ir, &self.index, body, &mut self.tessellator)
        else {
            return (None, FaceMeshes::new());
        };
        if exported.placed_skipped && self.joined_trims(&exported).is_none() {
            let meshes = exported.meshes.clone();
            let placed = records::export_placed(self.ir, &self.index, body, meshes);
            if let Some(placed) = placed.filter(|placed| self.joined_trims(placed) == Some(true)) {
                exported = placed;
            }
        }
        let meshes = std::mem::take(&mut exported.meshes);
        (self.packed(body, exported), meshes)
    }

    /// Meshes on worker threads, before `body` is exported, the faces its
    /// B-rep export meshes and those of the bodies after it in arena
    /// order, unless an earlier call meshed those of `body`. The bodies
    /// after it hold up to twice the faces exported from the previous
    /// call's bodies, and at most [`AHEAD_FACES`], so that bodies exported
    /// out of arena order waste little work. The faces of each body that
    /// its fallback mesh meshes besides those, on carriers other than
    /// NURBS surfaces, are meshed in the same call under the display
    /// limits.
    fn mesh_ahead(&mut self, body: &Body) {
        if let Some(faces) = self.ahead.bodies.remove(&body.id) {
            self.ahead.taken += faces;
            return;
        }
        let Some(start) = self
            .ir
            .geometry
            .bodies
            .iter()
            .position(|next| next.id == body.id)
        else {
            return;
        };
        let target = (2 * self.ahead.taken).min(AHEAD_FACES);
        let mut bodies = BTreeMap::new();
        let mut batches = Vec::new();
        let mut total = 0;
        for next in &self.ir.geometry.bodies[start..] {
            if total > 0 && total >= target {
                break;
            }
            let meshed = records::export_meshed(self.ir, &self.index, next);
            let faces: Vec<_> = meshed.iter().map(|(face, _)| *face).collect();
            let fallback = self.fallback_meshed(next, &faces);
            total += faces.len();
            bodies.insert(&next.id, faces.len());
            let used = |use_: records::DerivedUse| -> Vec<_> {
                meshed
                    .iter()
                    .filter(|(_, derived)| *derived == use_)
                    .map(|(face, _)| *face)
                    .collect()
            };
            let display = self.mesh_options(next);
            let pcurves = super::brep::pcurve_options(&self.index, display);
            batches.push((used(records::DerivedUse::Trim), pcurves));
            batches.push((used(records::DerivedUse::Guide), display));
            batches.push((fallback, display));
        }
        let taken = bodies.remove(&body.id).unwrap_or_default();
        self.ahead = Ahead { bodies, taken };
        let batches: Vec<_> = batches
            .iter()
            .map(|(faces, options)| (faces.as_slice(), *options))
            .collect();
        self.tessellator.mesh_ahead(&batches);
    }

    /// Whether the trim curves of each loop of the NURBS form of `exported`
    /// join end to start, or `None` when `exported` has no NURBS form with
    /// trim curves.
    fn joined_trims(&self, exported: &records::Exported) -> Option<bool> {
        let records = exported.brep.divided(self.millimetres_per_unit);
        let converted = nurbs_only(&records)
            .ok()
            .filter(|converted| converted.trimmed)?;
        Some(loops_join(&converted.brep))
    }

    /// The `BrepArray` arrays of the exported B-rep of `body`.
    fn packed(&mut self, body: &Body, exported: records::Exported) -> Option<Box<BrepPrim>> {
        let name = body.name.clone().unwrap_or_else(|| body.id.to_string());
        if exported.unwritten.faces > 0 || exported.unwritten.edges > 0 {
            self.unwritten.breps.push(format!(
                "{name}: {} faces and {} edges have no carrier record",
                exported.unwritten.faces, exported.unwritten.edges
            ));
            return None;
        }
        let records = exported.brep.divided(self.millimetres_per_unit);
        let converted = match crate::brep::convert::nurbs_only(&records) {
            Ok(converted) => converted,
            Err(reason) => {
                self.unwritten.breps.push(format!("{name}: {reason}"));
                return None;
            }
        };
        if !converted.trimmed {
            self.unwritten.untrimmed_breps.push(name.clone());
        }
        if exported.unwritten.pole_uses > 0 {
            self.unwritten.pole_breps.push(name.clone());
        }
        let mut packed = Packed::default();
        if let Err(reason) = packed.push(&converted.brep, converted.trimmed) {
            self.unwritten.breps.push(format!("{name}: {reason}"));
            return None;
        }
        Some(Box::new(BrepPrim {
            packed,
            faces: exported.faces,
        }))
    }

    /// Writes `packed` as a `BrepArray` prim named `name`.
    pub(super) fn brep_array_prim(
        &mut self,
        brep: &BrepPrim,
        name: &str,
        body: &Body,
        placement: &Placement<'_>,
    ) {
        let packed = &brep.packed;
        let mut schemas = vec![VERTEX_POINT_API, EDGE_CURVE_API, SURFACE_API];
        if packed.trim_curves.is_some() {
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
        if let Some([min, max]) = packed.bounds() {
            let low = min.map(|value| outward(value, false));
            let high = max.map(|value| outward(value, true));
            self.extent(Some((low, high)));
        }
        self.color_primvars(body.color);
        let out = &mut self.out;
        out.values(
            "uniform double[] brep:intersectTol3d",
            &packed.intersect_tol,
            "",
            real_item,
        );
        out.values(
            "uniform double3[] brep:extent",
            &packed.extent,
            "",
            tuple_item,
        );
        out.values(
            "uniform uint[] brep:regionCount",
            &packed.region_count,
            "",
            count_item,
        );
        out.values(
            "uniform uint[] region:shellCount",
            &packed.region_shell_count,
            "",
            count_item,
        );
        out.array(
            "uniform token[] region:type",
            &tokens(packed.region_solid.iter().map(|solid| {
                if *solid {
                    "solidRegion"
                } else {
                    "voidRegion"
                }
            })),
            "",
        );
        out.values(
            "uniform uint[] shell:faceuseCount",
            &packed.shell_faceuse_count,
            "",
            count_item,
        );
        out.values(
            "uniform uint[] shell:wireEdgeCount",
            &packed.shell_wire_edge_count,
            "",
            count_item,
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
            count_item,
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
            count_item,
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
            tuple_item,
        );
        out.values(
            "uniform uint[] loop:edgeuseCount",
            &packed.loop_edgeuse_count,
            "",
            count_item,
        );
        out.values(
            "uniform uint[] loop:vertexIndex",
            &packed.loop_vertex,
            "",
            count_item,
        );
        out.values(
            "uniform uint[] edgeuse:edgeIndex",
            &packed.edgeuse_edge,
            "",
            count_item,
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
            count_item,
        );
        out.array(
            "uniform token[] edgeuse:thisRadialEntryType",
            &tokens(packed.edgeuse_top_entry.iter().map(|top| {
                if *top {
                    "topEntry"
                } else {
                    "bottomEntry"
                }
            })),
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
            real_item,
        );
        out.values(
            "uniform int2[] edge:vertexIndices",
            &packed.edge_vertices,
            "",
            |line, [start, end]| push_formatted(line, format_args!("({start}, {end})")),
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
            tuple_item,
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
            tuple_item,
        );
        out.values(
            &format!("uniform uint[] {prefix}:uVertexCount"),
            &surfaces.u_vertex_count,
            "",
            count_item,
        );
        out.values(
            &format!("uniform uint[] {prefix}:vVertexCount"),
            &surfaces.v_vertex_count,
            "",
            count_item,
        );
        out.values(
            &format!("uniform uint[] {prefix}:uOrder"),
            &surfaces.u_order,
            "",
            count_item,
        );
        out.values(
            &format!("uniform uint[] {prefix}:vOrder"),
            &surfaces.v_order,
            "",
            count_item,
        );
        out.values(
            &format!("uniform double[] {prefix}:uKnots"),
            &surfaces.u_knots,
            "",
            real_item,
        );
        out.values(
            &format!("uniform double[] {prefix}:vKnots"),
            &surfaces.v_knots,
            "",
            real_item,
        );
        out.values(
            &format!("uniform double[] {prefix}:weights"),
            &surfaces.weights,
            "",
            real_item,
        );
        if let Some(trims) = &packed.trim_curves {
            curves(out, "brep:curveUv:nurb", trims, "double2");
        }
        self.face_subsets(&brep.faces);
        self.out.close();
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
        tuple_item,
    );
    out.values(
        &format!("uniform uint[] {prefix}:vertexCount"),
        &curves.vertex_count,
        "",
        count_item,
    );
    out.values(
        &format!("uniform uint[] {prefix}:order"),
        &curves.order,
        "",
        count_item,
    );
    out.values(
        &format!("uniform double[] {prefix}:knots"),
        &curves.knots,
        "",
        real_item,
    );
    out.values(
        &format!("uniform double[] {prefix}:weights"),
        &curves.weights,
        "",
        real_item,
    );
}

impl<'ir> Writer<'ir> {
    /// The faces of `body` on carriers other than NURBS surfaces that its
    /// fallback mesh meshes and its B-rep export, which meshes `exported`,
    /// does not.
    fn fallback_meshed(
        &self,
        body: &Body,
        exported: &[&'ir cadmpeg_ir::ids::FaceId],
    ) -> Vec<&'ir cadmpeg_ir::ids::FaceId> {
        if !self.tessellations(&body.id).is_empty() {
            return Vec::new();
        }
        let exported: std::collections::HashSet<_> = exported.iter().copied().collect();
        self.body_faces(body)
            .into_iter()
            .filter(|(face, surface)| {
                surface.and_then(super::nurbs_surface).is_none() && !exported.contains(&face.id)
            })
            .map(|(face, _)| &face.id)
            .collect()
    }
}

#[cfg(test)]
mod tests;
