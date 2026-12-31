// SPDX-License-Identifier: Apache-2.0
//! The packed arrays of a B-rep prim (spec §17): encoded from NURBS B-rep
//! records and decoded into them.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_ir::unknown::part::Cause;

use super::{
    Brep, Catalog, EdgeRecord, FaceRecord, Form, LoopRecord, NurbsCurveRecord, NurbsSurfaceRecord,
    OrientedEdgeRecord, ShellRecord, SolidRecord, DEFAULT_TOLERANCE,
};
use crate::schema::{integer_tuples, integers, reals, tokens, vector, vectors3, Issues};
use crate::stage::Prim;

pub(crate) mod exact;

pub(crate) const PRIM_TYPE: &str = "PrelimBrep";
/// The type of a prim that holds more than one B-rep (spec §17.6).
const ARRAY_TYPE: &str = "BrepArray";
/// The API schema of a mesh that shows a B-rep prim, and the relationship
/// that names the prim (spec §17.5).
pub(crate) const MESH_API: &str = "CadmpegBrepMeshAPI";
pub(crate) const MESH_SOURCE: &str = "cadmpeg:brepMesh:source";
pub(crate) const VERTEX_POINT_API: &str = "BrepPointAPI:vertexPoint";
pub(crate) const EDGE_CURVE_API: &str = "BrepCurve3dNurbAPI:edge3dNurb";
pub(crate) const SURFACE_API: &str = "BrepSurfaceNurbAPI";
pub(crate) const TRIM_CURVE_API: &str = "BrepCurveUvNurbAPI";
const CURVE_TYPE: &str = "BrepCurve3dNurbAPI";
const POINT_TYPE: &str = "BrepPointAPI";
/// The `customData` key of a prim that is a fallback of a sibling
/// `BrepArray` prim (spec §17.6).
pub(crate) const FALLBACK_KEY: &str = "brepArray";
pub(crate) const NO_VERTEX: u32 = u32::MAX;

pub(crate) type Refusal = String;

/// Whether a prim type holds B-reps (spec §17, §17.6).
pub(crate) fn is_brep_type(type_name: Option<&str>) -> bool {
    matches!(type_name, Some(PRIM_TYPE | "Brep" | ARRAY_TYPE))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fault {
    pub(crate) cause: Cause,
    pub(crate) reason: String,
}

impl Fault {
    /// The arrays break a rule of §17.
    fn broken(reason: impl Into<String>) -> Self {
        Self {
            cause: Cause::Unreadable,
            reason: reason.into(),
        }
    }

    fn unread(reason: impl Into<String>) -> Self {
        Self {
            cause: Cause::Undecoded,
            reason: reason.into(),
        }
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.reason)
    }
}

type FaceUses = Vec<(usize, bool)>;

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Curves<const N: usize> {
    pub(crate) control_vertices: Vec<[f64; N]>,
    pub(crate) vertex_count: Vec<u32>,
    pub(crate) order: Vec<u32>,
    pub(crate) knots: Vec<f64>,
    pub(crate) weights: Vec<f64>,
}

impl<const N: usize> Curves<N> {
    fn push(&mut self, curve: &NurbsCurveRecord<N>) -> Result<(), Refusal> {
        self.control_vertices.extend(curve.points.iter());
        self.vertex_count.push(count(curve.points.len())?);
        self.order.push(count(curve.order)?);
        self.knots.extend(curve.knots.iter());
        self.weights.extend(curve.weights.iter());
        Ok(())
    }

    fn len(&self) -> usize {
        self.vertex_count.len()
    }

    /// The curves, with `None` for one whose order and vertex count are 0.
    fn unpack_stated(&self, name: &str) -> Result<Vec<Option<NurbsCurveRecord<N>>>, Fault> {
        if self.order.len() != self.vertex_count.len() {
            return Err(Fault::broken(format!(
                "{name}: order and vertexCount differ in length"
            )));
        }
        let total: usize = self.vertex_count.iter().map(|value| as_index(*value)).sum();
        if self.control_vertices.len() != total || self.weights.len() != total {
            return Err(Fault::broken(format!(
                "{name}: control vertices or weights do not match vertexCount"
            )));
        }
        let mut out = Vec::with_capacity(self.vertex_count.len());
        let (mut point, mut knot) = (0_usize, 0_usize);
        for (vertices, order) in self.vertex_count.iter().zip(&self.order) {
            let (vertices, order) = (as_index(*vertices), as_index(*order));
            if order == 0 && vertices == 0 {
                out.push(None);
                continue;
            }
            if order == 0 || order > vertices {
                return Err(Fault::broken(format!(
                    "{name}: an order is 0 or above its vertex count"
                )));
            }
            let knot_end = knot
                .checked_add(vertices)
                .and_then(|end| end.checked_add(order))
                .ok_or_else(|| Fault::broken(format!("{name}: the knot offset overflows")))?;
            let point_end = point
                .checked_add(vertices)
                .ok_or_else(|| Fault::broken(format!("{name}: the vertex offset overflows")))?;
            let knots = self
                .knots
                .get(knot..knot_end)
                .ok_or_else(|| Fault::broken(format!("{name}: the knots end early")))?;
            out.push(Some(NurbsCurveRecord {
                order,
                points: self.control_vertices[point..point_end].to_vec(),
                weights: self.weights[point..point_end].to_vec(),
                knots: knots.to_vec(),
                form: Form::Open,
            }));
            point = point_end;
            knot = knot_end;
        }
        if knot != self.knots.len() {
            return Err(Fault::broken(format!(
                "{name}: the knots do not match the curves"
            )));
        }
        Ok(out)
    }

    fn unpack(&self, name: &str) -> Result<Vec<NurbsCurveRecord<N>>, Fault> {
        self.unpack_stated(name)?
            .into_iter()
            .map(|curve| {
                curve.ok_or_else(|| Fault::broken(format!("{name}: a curve has no control vertex")))
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Surfaces {
    pub(crate) control_vertices: Vec<[f64; 3]>,
    pub(crate) u_vertex_count: Vec<u32>,
    pub(crate) v_vertex_count: Vec<u32>,
    pub(crate) u_order: Vec<u32>,
    pub(crate) v_order: Vec<u32>,
    pub(crate) u_knots: Vec<f64>,
    pub(crate) v_knots: Vec<f64>,
    pub(crate) weights: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Packed {
    pub(crate) intersect_tol: Vec<f64>,
    pub(crate) extent: Vec<[f64; 3]>,
    pub(crate) region_count: Vec<u32>,
    pub(crate) region_shell_count: Vec<u32>,
    pub(crate) region_solid: Vec<bool>,
    pub(crate) shell_faceuse_count: Vec<u32>,
    pub(crate) shell_wire_edge_count: Vec<u32>,
    pub(crate) shell_point: Vec<bool>,
    pub(crate) faceuse_face: Vec<u32>,
    pub(crate) faceuse_same: Vec<bool>,
    pub(crate) face_loop_count: Vec<u32>,
    pub(crate) face_range: Vec<[f64; 2]>,
    pub(crate) loop_edgeuse_count: Vec<u32>,
    pub(crate) loop_vertex: Vec<u32>,
    pub(crate) edgeuse_edge: Vec<u32>,
    pub(crate) edgeuse_same: Vec<bool>,
    pub(crate) edgeuse_next_radial: Vec<u32>,
    pub(crate) edgeuse_top_entry: Vec<bool>,
    pub(crate) edge_range: Vec<f64>,
    pub(crate) edge_vertices: Vec<[u32; 2]>,
    pub(crate) wire_edge_count: usize,
    pub(crate) vertices: Vec<[f64; 3]>,
    pub(crate) shell_points: Vec<[f64; 3]>,
    pub(crate) edge_curves: Curves<3>,
    pub(crate) surfaces: Surfaces,
    pub(crate) trim_curves: Option<Curves<2>>,
    pub(crate) exact: exact::Carriers,
}

fn count(value: usize) -> Result<u32, Refusal> {
    u32::try_from(value).map_err(|_| "a B-rep count exceeds 32 bits".to_owned())
}

fn as_index(value: u32) -> usize {
    cadmpeg_core::decode::index_from_u32(value)
}

fn bounds(points: impl Iterator<Item = [f64; 3]>) -> Option<[[f64; 3]; 2]> {
    let mut out: Option<[[f64; 3]; 2]> = None;
    for point in points {
        let [min, max] = out.get_or_insert([point, point]);
        for axis in 0..3 {
            if point[axis] < min[axis] {
                min[axis] = point[axis];
            }
            if point[axis] > max[axis] {
                max[axis] = point[axis];
            }
        }
    }
    out
}

fn domain(knots: &[f64], order: usize, count: usize) -> Option<[f64; 2]> {
    Some([*knots.get(order.checked_sub(1)?)?, *knots.get(count)?])
}

fn surface_loop(brep: &Brep, loop_: &LoopRecord, same_sense: bool) -> Vec<(usize, bool)> {
    let edges = loop_.oriented_edges.iter().filter_map(|index| {
        brep.oriented_edges
            .get(*index)
            .map(|record| (*index, record.orientation))
    });
    if same_sense {
        edges.collect()
    } else {
        let mut reversed: Vec<(usize, bool)> = edges
            .map(|(index, orientation)| (index, !orientation))
            .collect();
        reversed.reverse();
        reversed
    }
}

impl Packed {
    pub(crate) fn push(&mut self, brep: &Brep, trimmed: bool) -> Result<(), Refusal> {
        let face_base = self.face_loop_count.len();
        let vertex_base = self.vertices.len();
        let edge_base = self.edge_vertices.len();
        if trimmed != self.trim_curves.is_some() && face_base > 0 {
            return Err("trim curves are written for every B-rep of a prim or for none".to_owned());
        }
        if trimmed {
            self.trim_curves.get_or_insert_with(Curves::default);
        }
        let offset = |base: usize, index: usize| {
            base.checked_add(index)
                .ok_or_else(|| "an array offset overflows".to_owned())
                .and_then(count)
        };

        let mut in_solid = vec![false; brep.shells.len()];
        for solid in &brep.solids {
            for shell in std::iter::once(&solid.outer).chain(&solid.voids) {
                if let Some(flag) = in_solid.get_mut(*shell) {
                    *flag = true;
                }
            }
        }
        let void_side = |face: usize| brep.faces.get(face).is_some_and(|face| face.same_sense);
        let mut regions: Vec<(bool, Vec<FaceUses>)> = Vec::new();
        let mut outside = Vec::new();
        for solid in &brep.solids {
            let shell = brep
                .shells
                .get(solid.outer)
                .ok_or("a solid names no shell")?;
            outside.push(
                shell
                    .faces
                    .iter()
                    .map(|face| (*face, void_side(*face)))
                    .collect(),
            );
        }
        for (index, shell) in brep.shells.iter().enumerate() {
            if !in_solid[index] {
                outside.push(
                    shell
                        .faces
                        .iter()
                        .flat_map(|face| [(*face, void_side(*face)), (*face, !void_side(*face))])
                        .collect(),
                );
            }
        }
        regions.push((false, outside));
        for solid in &brep.solids {
            let mut shells = Vec::new();
            for shell in std::iter::once(&solid.outer).chain(&solid.voids) {
                let shell = brep.shells.get(*shell).ok_or("a solid names no shell")?;
                shells.push(
                    shell
                        .faces
                        .iter()
                        .map(|face| (*face, !void_side(*face)))
                        .collect(),
                );
            }
            regions.push((true, shells));
            for void in &solid.voids {
                let shell = brep.shells.get(*void).ok_or("a solid names no shell")?;
                regions.push((
                    false,
                    vec![shell
                        .faces
                        .iter()
                        .map(|face| (*face, void_side(*face)))
                        .collect()],
                ));
            }
        }
        self.region_count.push(count(regions.len())?);
        for (solid, shells) in &regions {
            self.region_solid.push(*solid);
            self.region_shell_count.push(count(shells.len())?);
            for faceuses in shells {
                self.shell_faceuse_count.push(count(faceuses.len())?);
                self.shell_wire_edge_count.push(0);
                self.shell_point.push(false);
                for (face, same) in faceuses {
                    self.faceuse_face.push(offset(face_base, *face)?);
                    self.faceuse_same.push(*same);
                }
            }
        }

        let mut edge_uses: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for face in &brep.faces {
            let (Catalog::Nurbs, surface) = face.surface else {
                return Err("a face has no NURBS surface".to_owned());
            };
            let record = brep
                .nurbs_surfaces
                .get(surface)
                .ok_or("a face names no surface")?;
            self.push_surface(record)?;
            let u = domain(&record.u_knots, record.u_order, record.u_count)
                .ok_or("a surface has no domain")?;
            let v = domain(&record.v_knots, record.v_order, record.v_count)
                .ok_or("a surface has no domain")?;
            self.face_range.push([u[0], v[0]]);
            self.face_range.push([u[1], v[1]]);
            self.face_loop_count.push(count(face.loops.len())?);
            for loop_index in &face.loops {
                let loop_ = brep.loops.get(*loop_index).ok_or("a face names no loop")?;
                let uses = surface_loop(brep, loop_, face.same_sense);
                self.loop_edgeuse_count.push(count(uses.len())?);
                self.loop_vertex.push(match loop_.vertex {
                    Some(vertex) if uses.is_empty() => offset(vertex_base, vertex)?,
                    _ => NO_VERTEX,
                });
                for (oriented, same) in uses {
                    let record = brep
                        .oriented_edges
                        .get(oriented)
                        .ok_or("a loop names no oriented edge")?;
                    edge_uses
                        .entry(record.edge)
                        .or_default()
                        .push(self.edgeuse_edge.len());
                    self.edgeuse_edge.push(offset(edge_base, record.edge)?);
                    self.edgeuse_same.push(same);
                    self.edgeuse_top_entry.push(!same);
                    if let Some(curves) = &mut self.trim_curves {
                        if trimmed {
                            let (Catalog::Nurbs, pcurve) =
                                record.pcurve.ok_or("an oriented edge has no pcurve")?
                            else {
                                return Err("a pcurve is not NURBS".to_owned());
                            };
                            let curve = brep
                                .nurbs_pcurves
                                .get(pcurve)
                                .ok_or("an oriented edge names no pcurve")?;
                            let written = if same == record.orientation {
                                curve.clone()
                            } else {
                                super::convert::reversed(curve)
                            };
                            curves.push(&written)?;
                        }
                    }
                }
            }
        }
        self.edgeuse_next_radial.resize(self.edgeuse_edge.len(), 0);
        for uses in edge_uses.values() {
            for (position, edgeuse) in uses.iter().enumerate() {
                let next_pos = position
                    .checked_add(1)
                    .and_then(|next| next.checked_rem(uses.len()))
                    .ok_or_else(|| "edgeuse index overflows".to_owned())?;
                let next = uses[next_pos];
                self.edgeuse_next_radial[*edgeuse] = count(next)?;
            }
        }

        for (index, edge) in brep.edges.iter().enumerate() {
            let EdgeRecord {
                vertices,
                curve,
                range,
                same_sense,
                ..
            } = edge;
            if *curve != Some((Catalog::Nurbs, index)) || !same_sense {
                return Err("an edge curve is not its own NURBS curve in its direction".to_owned());
            }
            let record = brep
                .nurbs_curves
                .get(index)
                .ok_or("an edge names no curve")?;
            self.edge_curves.push(record)?;
            self.edge_range.extend(range.iter());
            self.edge_vertices.push([
                offset(vertex_base, vertices[0])?,
                offset(vertex_base, vertices[1])?,
            ]);
        }
        self.vertices.extend(brep.vertices.iter());

        self.intersect_tol.push(brep.tolerance);
        let box_ = bounds(
            brep.vertices
                .iter()
                .chain(
                    brep.nurbs_curves
                        .iter()
                        .flat_map(|curve| curve.points.iter()),
                )
                .chain(
                    brep.nurbs_surfaces
                        .iter()
                        .flat_map(|surface| surface.points.iter()),
                )
                .copied(),
        )
        .ok_or("a B-rep has no point")?;
        self.extent.extend(box_);
        Ok(())
    }

    fn push_surface(&mut self, record: &NurbsSurfaceRecord) -> Result<(), Refusal> {
        let surfaces = &mut self.surfaces;
        surfaces.control_vertices.extend(record.points.iter());
        surfaces.u_vertex_count.push(count(record.u_count)?);
        surfaces.v_vertex_count.push(count(record.v_count)?);
        surfaces.u_order.push(count(record.u_order)?);
        surfaces.v_order.push(count(record.v_order)?);
        surfaces.u_knots.extend(record.u_knots.iter());
        surfaces.v_knots.extend(record.v_knots.iter());
        surfaces.weights.extend(record.weights.iter());
        Ok(())
    }

    pub(crate) fn bounds(&self) -> Option<[[f64; 3]; 2]> {
        bounds(self.extent.iter().copied())
    }
}

fn unpack_surfaces(surfaces: &Surfaces) -> Result<Vec<NurbsSurfaceRecord>, Fault> {
    let n = surfaces.u_vertex_count.len();
    if [
        &surfaces.v_vertex_count,
        &surfaces.u_order,
        &surfaces.v_order,
    ]
    .iter()
    .any(|values| values.len() != n)
    {
        return Err(Fault::broken("the surface count arrays differ in length"));
    }
    let mut out = Vec::with_capacity(n);
    let (mut point, mut u_knot, mut v_knot) = (0_usize, 0_usize, 0_usize);
    for index in 0..n {
        let (u_count, v_count) = (
            as_index(surfaces.u_vertex_count[index]),
            as_index(surfaces.v_vertex_count[index]),
        );
        let (u_order, v_order) = (
            as_index(surfaces.u_order[index]),
            as_index(surfaces.v_order[index]),
        );
        if u_order == 0 || v_order == 0 || u_order > u_count || v_order > v_count {
            return Err(Fault::broken(
                "a surface order is 0 or above its vertex count",
            ));
        }
        let points = u_count
            .checked_mul(v_count)
            .ok_or_else(|| Fault::unread("a surface vertex count overflows"))?;
        let point_end = point
            .checked_add(points)
            .ok_or_else(|| Fault::unread("a surface vertex offset overflows"))?;
        let u_knot_end = u_knot
            .checked_add(u_count)
            .and_then(|end| end.checked_add(u_order))
            .ok_or_else(|| Fault::unread("a surface U knot offset overflows"))?;
        let v_knot_end = v_knot
            .checked_add(v_count)
            .and_then(|end| end.checked_add(v_order))
            .ok_or_else(|| Fault::unread("a surface V knot offset overflows"))?;
        let range = point..point_end;
        out.push(NurbsSurfaceRecord {
            u_order,
            v_order,
            u_count,
            v_count,
            u_form: Form::Open,
            v_form: Form::Open,
            points: surfaces
                .control_vertices
                .get(range.clone())
                .ok_or_else(|| Fault::broken("the surface control vertices end early"))?
                .to_vec(),
            weights: surfaces
                .weights
                .get(range)
                .ok_or_else(|| Fault::broken("the surface weights end early"))?
                .to_vec(),
            u_knots: surfaces
                .u_knots
                .get(u_knot..u_knot_end)
                .ok_or_else(|| Fault::broken("the surface U knots end early"))?
                .to_vec(),
            v_knots: surfaces
                .v_knots
                .get(v_knot..v_knot_end)
                .ok_or_else(|| Fault::broken("the surface V knots end early"))?
                .to_vec(),
        });
        point = point_end;
        u_knot = u_knot_end;
        v_knot = v_knot_end;
    }
    if point != surfaces.control_vertices.len()
        || point != surfaces.weights.len()
        || u_knot != surfaces.u_knots.len()
        || v_knot != surfaces.v_knots.len()
    {
        return Err(Fault::broken(
            "the surface arrays do not match the surface counts",
        ));
    }
    Ok(out)
}

pub(crate) fn read(prim: &Prim<'_>, issues: &mut Issues) -> Result<Packed, Fault> {
    let indices = |issues: &mut Issues, name: &str| -> Result<Vec<u32>, Fault> {
        integers(prim, name, issues)
            .unwrap_or_default()
            .into_iter()
            .map(|value| {
                u32::try_from(value)
                    .map_err(|_| Fault::broken(format!("{name}: an index is not a uint")))
            })
            .collect()
    };
    let flags =
        |issues: &mut Issues, name: &str, yes: &str, no: &str| -> Result<Vec<bool>, Fault> {
            tokens(prim, name, issues)
                .unwrap_or_default()
                .into_iter()
                .map(|token| match token.as_str() {
                    value if value == yes => Ok(true),
                    value if value == no => Ok(false),
                    _ => Err(Fault::broken(format!("{name}: unknown token `{token}`"))),
                })
                .collect()
        };
    let pairs = |issues: &mut Issues, name: &str| -> Vec<[f64; 2]> {
        reals(prim, name, 2, issues)
            .unwrap_or_default()
            .chunks_exact(2)
            .map(|pair| [pair[0], pair[1]])
            .collect()
    };
    let only = |issues: &mut Issues, name: &str, token: &str| -> Result<usize, Fault> {
        let values = tokens(prim, name, issues).unwrap_or_default();
        if let Some(other) = values.iter().find(|value| *value != token) {
            return Err(Fault::unread(format!("{name}: unsupported type `{other}`")));
        }
        Ok(values.len())
    };
    let curves3 = |issues: &mut Issues, instance: &str| -> Result<Curves<3>, Fault> {
        let name = |field: &str| format!("brep:{instance}:curve3d:nurb:{field}");
        Ok(Curves {
            control_vertices: vectors3(prim, &name("controlVertices"), issues).unwrap_or_default(),
            vertex_count: indices(issues, &name("vertexCount"))?,
            order: indices(issues, &name("order"))?,
            knots: reals(prim, &name("knots"), 1, issues).unwrap_or_default(),
            weights: reals(prim, &name("weights"), 1, issues).unwrap_or_default(),
        })
    };
    let index_pairs = |issues: &mut Issues, name: &str| -> Result<Vec<[u32; 2]>, Fault> {
        let index = |value: i128| {
            u32::try_from(value).map_err(|_| Fault::broken(format!("{name}: an index is negative")))
        };
        integer_tuples(prim, name, 2, issues)
            .unwrap_or_default()
            .chunks_exact(2)
            .map(|pair| Ok([index(pair[0])?, index(pair[1])?]))
            .collect()
    };
    let schemas = prim.api_schemas();
    let edge_curve_count = only(issues, "edge:curveType", CURVE_TYPE)?;
    let face_count = only(issues, "face:surfaceType", SURFACE_API)?;
    let wire_edge_count = only(issues, "wireEdge:curveType", CURVE_TYPE)?;
    let vertex_count = only(issues, "vertex:pointType", POINT_TYPE)?;
    let shell_point = tokens(prim, "shell:pointType", issues)
        .unwrap_or_default()
        .into_iter()
        .map(|token| match token.as_str() {
            POINT_TYPE => Ok(true),
            "none" => Ok(false),
            _ => Err(Fault::unread(format!(
                "shell:pointType: unsupported type `{token}`"
            ))),
        })
        .collect::<Result<Vec<bool>, Fault>>()?;
    let trim_curves = if schemas.contains(TRIM_CURVE_API) {
        let name = |field: &str| format!("brep:curveUv:nurb:{field}");
        Some(Curves {
            control_vertices: pairs(issues, &name("controlVertices")),
            vertex_count: indices(issues, &name("vertexCount"))?,
            order: indices(issues, &name("order"))?,
            knots: reals(prim, &name("knots"), 1, issues).unwrap_or_default(),
            weights: reals(prim, &name("weights"), 1, issues).unwrap_or_default(),
        })
    } else {
        None
    };
    let region_shell_count = indices(issues, "region:shellCount")?;
    let (intersect_tol, region_count) = if prim.type_name() == Some(ARRAY_TYPE) {
        (
            reals(prim, "brep:intersectTol3d", 1, issues).unwrap_or_default(),
            indices(issues, "brep:regionCount")?,
        )
    } else {
        (
            vector(prim, "brep:intersectTol3d", 1, issues).unwrap_or_default(),
            vec![count(region_shell_count.len()).map_err(Fault::unread)?],
        )
    };
    let packed = Packed {
        intersect_tol,
        extent: Vec::new(),
        region_count,
        region_shell_count,
        region_solid: flags(issues, "region:type", "solidRegion", "voidRegion")?,
        shell_faceuse_count: indices(issues, "shell:faceuseCount")?,
        shell_wire_edge_count: indices(issues, "shell:wireEdgeCount")?,
        shell_point,
        faceuse_face: indices(issues, "faceuse:faceIndex")?,
        faceuse_same: flags(issues, "faceuse:orientationType", "same", "opposite")?,
        face_loop_count: indices(issues, "face:loopCount")?,
        face_range: pairs(issues, "face:range"),
        loop_edgeuse_count: indices(issues, "loop:edgeuseCount")?,
        loop_vertex: indices(issues, "loop:vertexIndex")?,
        edgeuse_edge: indices(issues, "edgeuse:edgeIndex")?,
        edgeuse_same: flags(issues, "edgeuse:orientationType", "same", "opposite")?,
        edgeuse_next_radial: indices(issues, "edgeuse:nextRadialEUIndex")?,
        edgeuse_top_entry: flags(
            issues,
            "edgeuse:thisRadialEntryType",
            "topEntry",
            "bottomEntry",
        )?,
        edge_range: reals(prim, "edge:range", 1, issues).unwrap_or_default(),
        edge_vertices: index_pairs(issues, "edge:vertexIndices")?,
        wire_edge_count,
        vertices: vectors3(prim, "brep:vertexPoint:point:position", issues).unwrap_or_default(),
        shell_points: vectors3(prim, "brep:shellPoint:point:position", issues).unwrap_or_default(),
        edge_curves: curves3(issues, "edge3dNurb")?,
        surfaces: Surfaces {
            control_vertices: vectors3(prim, "brep:surface:nurb:controlVertices", issues)
                .unwrap_or_default(),
            u_vertex_count: indices(issues, "brep:surface:nurb:uVertexCount")?,
            v_vertex_count: indices(issues, "brep:surface:nurb:vVertexCount")?,
            u_order: indices(issues, "brep:surface:nurb:uOrder")?,
            v_order: indices(issues, "brep:surface:nurb:vOrder")?,
            u_knots: reals(prim, "brep:surface:nurb:uKnots", 1, issues).unwrap_or_default(),
            v_knots: reals(prim, "brep:surface:nurb:vKnots", 1, issues).unwrap_or_default(),
            weights: reals(prim, "brep:surface:nurb:weights", 1, issues).unwrap_or_default(),
        },
        trim_curves,
        exact: exact::read(prim, issues),
    };
    if packed.edge_curves.len() != edge_curve_count
        || packed.edge_vertices.len() != edge_curve_count
    {
        return Err(Fault::broken("the edge arrays differ in length"));
    }
    if packed.face_loop_count.len() != face_count {
        return Err(Fault::broken("the face arrays differ in length"));
    }
    if packed.vertices.len() != vertex_count {
        return Err(Fault::broken("the vertex arrays differ in length"));
    }
    Ok(packed)
}

/// Whether the NURBS geometry of `brep` breaks §17.3: a weight that is not
/// positive, or a knot vector that decreases.
pub(crate) fn breaks_rules(brep: &Brep) -> bool {
    let weights_break = |weights: &[f64]| !weights.iter().all(|weight| *weight > 0.0);
    let knots_break = |knots: &[f64]| knots.windows(2).any(|pair| pair[1] < pair[0]);
    brep.nurbs_curves
        .iter()
        .any(|curve| weights_break(&curve.weights) || knots_break(&curve.knots))
        || brep
            .nurbs_pcurves
            .iter()
            .any(|curve| weights_break(&curve.weights) || knots_break(&curve.knots))
        || brep.nurbs_surfaces.iter().any(|surface| {
            weights_break(&surface.weights)
                || knots_break(&surface.u_knots)
                || knots_break(&surface.v_knots)
        })
}

/// The place in the arrays of each record face, edge, and vertex of one
/// B-rep.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Places {
    pub(crate) faces: Vec<usize>,
    pub(crate) edges: Vec<usize>,
    pub(crate) vertices: Vec<usize>,
}

#[derive(Debug, Default)]
pub(crate) struct Decoded {
    pub(crate) breps: Vec<Brep>,
    pub(crate) places: Vec<Places>,
    pub(crate) untransferred: usize,
    /// Exact carriers that are unread or do not agree with their NURBS form.
    pub(crate) carriers: usize,
    pub(crate) underived_pcurves: usize,
    /// Stated trim curves that do not have the parameters of the exact
    /// surface that the face took.
    pub(crate) untraced_pcurves: usize,
}

fn ranges(counts: &[u32]) -> Result<Vec<std::ops::Range<usize>>, Fault> {
    let mut start = 0_usize;
    counts
        .iter()
        .map(|value| {
            let end = start
                .checked_add(as_index(*value))
                .ok_or_else(|| Fault::broken("an array range overflows"))?;
            let range = start..end;
            start = end;
            Ok(range)
        })
        .collect()
}

fn check_total(counts: &[u32], len: usize, name: &str) -> Result<(), Fault> {
    let total: usize = counts.iter().map(|value| as_index(*value)).sum();
    if total == len {
        Ok(())
    } else {
        Err(Fault::broken(format!(
            "{name} does not match the length of its partner arrays"
        )))
    }
}

pub(crate) fn decode(packed: &Packed) -> Result<Decoded, Fault> {
    let breps = packed.region_count.len();
    if packed.intersect_tol.len() != breps && !packed.intersect_tol.is_empty() {
        return Err(Fault::broken(
            "brep:intersectTol3d does not have one value for each B-rep",
        ));
    }
    check_total(
        &packed.region_count,
        packed.region_shell_count.len(),
        "brep:regionCount",
    )?;
    if packed.region_solid.len() != packed.region_shell_count.len() {
        return Err(Fault::broken(
            "region:type does not have one token for each region",
        ));
    }
    check_total(
        &packed.region_shell_count,
        packed.shell_faceuse_count.len(),
        "region:shellCount",
    )?;
    check_total(
        &packed.shell_faceuse_count,
        packed.faceuse_face.len(),
        "shell:faceuseCount",
    )?;
    if packed.faceuse_same.len() != packed.faceuse_face.len() {
        return Err(Fault::broken("the faceuse arrays differ in length"));
    }
    check_total(
        &packed.face_loop_count,
        packed.loop_edgeuse_count.len(),
        "face:loopCount",
    )?;
    check_total(
        &packed.loop_edgeuse_count,
        packed.edgeuse_edge.len(),
        "loop:edgeuseCount",
    )?;
    if packed.loop_vertex.len() != packed.loop_edgeuse_count.len() {
        return Err(Fault::broken(
            "loop:vertexIndex does not have one index for each loop",
        ));
    }
    if packed.edgeuse_same.len() != packed.edgeuse_edge.len() {
        return Err(Fault::broken("the edgeuse arrays differ in length"));
    }
    if Some(packed.edge_range.len()) != packed.edge_vertices.len().checked_mul(2) {
        return Err(Fault::broken(
            "edge:range does not have two values for each edge",
        ));
    }
    let surfaces = unpack_surfaces(&packed.surfaces)?;
    if surfaces.len() != packed.face_loop_count.len() {
        return Err(Fault::broken(
            "BrepSurfaceNurbAPI does not have one surface for each face",
        ));
    }
    let curves = packed.edge_curves.unpack("BrepCurve3dNurbAPI:edge3dNurb")?;
    let trims = match &packed.trim_curves {
        Some(trims) => {
            let unpacked = trims.unpack_stated("BrepCurveUvNurbAPI")?;
            if unpacked.len() != packed.edgeuse_edge.len() {
                return Err(Fault::broken(
                    "BrepCurveUvNurbAPI does not have one curve for each edgeuse",
                ));
            }
            Some(unpacked)
        }
        None => None,
    };
    let loops = ranges(&packed.face_loop_count)?;
    let uses = ranges(&packed.loop_edgeuse_count)?;
    let faceuses = ranges(&packed.shell_faceuse_count)?;
    let shells_of = ranges(&packed.region_shell_count)?;
    let regions_of = ranges(&packed.region_count)?;
    // A carrier for an element past the arrays of the file has no face or edge.
    let carriers = packed
        .exact
        .faces
        .range(surfaces.len()..)
        .count()
        .checked_add(
            packed
                .exact
                .edges
                .range(packed.edge_vertices.len()..)
                .count(),
        )
        .and_then(|strays| strays.checked_add(packed.exact.unread))
        .ok_or_else(|| Fault::unread("carrier counter overflows"))?;
    let mut out = Decoded {
        untransferred: packed
            .wire_edge_count
            .checked_add(packed.shell_point.iter().filter(|point| **point).count())
            .ok_or_else(|| Fault::unread("untransferred counter overflows"))?,
        carriers,
        ..Decoded::default()
    };

    for (brep_index, regions) in regions_of.into_iter().enumerate() {
        let mut sides: BTreeMap<usize, Vec<(usize, bool)>> = BTreeMap::new();
        for region in regions.clone() {
            for shell in shells_of[region].clone() {
                for faceuse in faceuses[shell].clone() {
                    let face = as_index(packed.faceuse_face[faceuse]);
                    if face >= surfaces.len() {
                        return Err(Fault::broken("faceuse:faceIndex names no face"));
                    }
                    sides
                        .entry(face)
                        .or_default()
                        .push((region, packed.faceuse_same[faceuse]));
                }
            }
        }
        let mut brep = Brep {
            tolerance: packed
                .intersect_tol
                .get(brep_index)
                .copied()
                .unwrap_or(DEFAULT_TOLERANCE),
            angle_scale: 1.0,
            valid: true,
            ..Brep::default()
        };
        let mut face_map: BTreeMap<usize, usize> = BTreeMap::new();
        let mut same_sense: BTreeMap<usize, bool> = BTreeMap::new();
        for (face, uses) in &sides {
            let [(first, first_same), (second, second_same)] = uses.as_slice() else {
                return Err(Fault::broken(format!(
                    "face {face} does not have two faceuses"
                )));
            };
            if first_same == second_same {
                return Err(Fault::broken(format!(
                    "both faceuses of face {face} have one orientation"
                )));
            }
            let (first_solid, second_solid) =
                (packed.region_solid[*first], packed.region_solid[*second]);
            let sense = match (first_solid, second_solid) {
                (true, true) => {
                    return Err(Fault::unread(format!(
                        "face {face} bounds two solid regions"
                    )));
                }
                (false, true) => *first_same,
                (true, false) => *second_same,
                (false, false) => *first_same,
            };
            same_sense.insert(*face, sense);
            face_map.insert(*face, face_map.len());
        }
        let mut vertex_map: BTreeMap<usize, usize> = BTreeMap::new();
        let mut edge_map: BTreeMap<usize, usize> = BTreeMap::new();
        let mut vertex = |brep: &mut Brep, index: u32| -> Result<usize, Fault> {
            let index = as_index(index);
            let position = *packed
                .vertices
                .get(index)
                .ok_or_else(|| Fault::broken("an index names no vertex"))?;
            Ok(*vertex_map.entry(index).or_insert_with(|| {
                let id = brep.vertices.len();
                brep.vertices.push(position);
                id
            }))
        };
        let mut faces_in_order: Vec<usize> = face_map.keys().copied().collect();
        faces_in_order.sort_unstable();
        for (written, face) in faces_in_order.iter().enumerate() {
            face_map.insert(*face, written);
            let sense = same_sense[face];
            let mut loop_indices = Vec::new();
            for loop_ in loops[*face].clone() {
                let mut oriented: Vec<usize> = Vec::new();
                for edgeuse in uses[loop_].clone() {
                    let edge = as_index(packed.edgeuse_edge[edgeuse]);
                    let [start, end] = *packed
                        .edge_vertices
                        .get(edge)
                        .ok_or_else(|| Fault::broken("edgeuse:edgeIndex names no edge"))?;
                    let record_edge = match edge_map.get(&edge) {
                        Some(index) => *index,
                        None => {
                            let (start, end) = (vertex(&mut brep, start)?, vertex(&mut brep, end)?);
                            let curve = curves
                                .get(edge)
                                .ok_or_else(|| Fault::broken("an edge has no curve"))?
                                .clone();
                            let curve_id = brep.nurbs_curves.len();
                            brep.nurbs_curves.push(curve);
                            let range_start = edge
                                .checked_mul(2)
                                .ok_or_else(|| Fault::broken("an edge range overflows"))?;
                            let range_end = range_start
                                .checked_add(1)
                                .ok_or_else(|| Fault::broken("an edge range overflows"))?;
                            let edge_id = brep.edges.len();
                            brep.edges.push(EdgeRecord {
                                vertices: [start, end],
                                curve: Some((Catalog::Nurbs, curve_id)),
                                range: [
                                    packed.edge_range[range_start],
                                    packed.edge_range[range_end],
                                ],
                                same_sense: true,
                                tolerance: None,
                            });
                            edge_map.insert(edge, edge_id);
                            edge_id
                        }
                    };
                    let same = packed.edgeuse_same[edgeuse];
                    let pcurve = match trims.as_ref().and_then(|trims| trims[edgeuse].as_ref()) {
                        Some(curve) => {
                            let pcurve_id = brep.nurbs_pcurves.len();
                            brep.nurbs_pcurves.push(if sense {
                                curve.clone()
                            } else {
                                super::convert::reversed(curve)
                            });
                            Some((Catalog::Nurbs, pcurve_id))
                        }
                        None => None,
                    };
                    let oriented_id = brep.oriented_edges.len();
                    brep.oriented_edges.push(OrientedEdgeRecord {
                        edge: record_edge,
                        orientation: if sense { same } else { !same },
                        pcurve,
                    });
                    oriented.push(oriented_id);
                }
                if !sense {
                    oriented.reverse();
                }
                let loop_vertex = if oriented.is_empty() {
                    Some(vertex(&mut brep, packed.loop_vertex[loop_])?)
                } else {
                    None
                };
                let loop_id = brep.loops.len();
                brep.loops.push(LoopRecord {
                    oriented_edges: oriented,
                    vertex: loop_vertex,
                    poles: Vec::new(),
                });
                loop_indices.push(loop_id);
            }
            let surface_id = brep.nurbs_surfaces.len();
            brep.nurbs_surfaces.push(surfaces[*face].clone());
            brep.faces.push(FaceRecord {
                loops: loop_indices,
                surface: (Catalog::Nurbs, surface_id),
                same_sense: sense,
                id: i64::try_from(*face).unwrap_or(-1),
            });
        }
        for region in regions.clone() {
            if !packed.region_solid[region] {
                continue;
            }
            let mut shells = Vec::new();
            for shell in shells_of[region].clone() {
                let mut faces: Vec<usize> = faceuses[shell]
                    .clone()
                    .map(|faceuse| face_map[&as_index(packed.faceuse_face[faceuse])])
                    .collect();
                faces.dedup();
                if faces.is_empty() {
                    continue;
                }
                let shell_id = brep.shells.len();
                brep.shells.push(ShellRecord {
                    faces,
                    closed: true,
                });
                shells.push(shell_id);
            }
            if let Some((outer, voids)) = shells.split_first() {
                brep.solids.push(SolidRecord {
                    outer: *outer,
                    voids: voids.to_vec(),
                });
            }
        }
        for region in regions {
            if packed.region_solid[region] {
                continue;
            }
            for shell in shells_of[region].clone() {
                let mut faces: Vec<usize> = Vec::new();
                let mut seen = std::collections::HashSet::new();
                for faceuse in faceuses[shell].clone() {
                    let face = as_index(packed.faceuse_face[faceuse]);
                    let sheet = sides[&face]
                        .iter()
                        .all(|(region, _)| !packed.region_solid[*region]);
                    let written = face_map[&face];
                    if sheet && seen.insert(written) {
                        faces.push(written);
                    }
                }
                if !faces.is_empty() {
                    brep.shells.push(ShellRecord {
                        faces,
                        closed: false,
                    });
                }
            }
        }
        let stated: Vec<bool> = brep
            .oriented_edges
            .iter()
            .map(|record| record.pcurve.is_some())
            .collect();
        if stated.contains(&false) {
            out.underived_pcurves = out
                .underived_pcurves
                .checked_add(super::convert::derive_pcurves(&mut brep))
                .ok_or_else(|| Fault::unread("underived pcurve counter overflows"))?;
        }
        let places = |map: BTreeMap<usize, usize>| {
            let mut places: Vec<(usize, usize)> = map
                .into_iter()
                .map(|(place, record)| (record, place))
                .collect();
            places.sort_unstable();
            places.into_iter().map(|(_, place)| place).collect()
        };
        let places = Places {
            faces: faces_in_order,
            edges: places(edge_map),
            vertices: places(vertex_map),
        };
        let (refused, untrimmed) = packed.exact.apply(&mut brep, &places.faces, &places.edges);
        out.carriers = out
            .carriers
            .checked_add(refused)
            .ok_or_else(|| Fault::unread("carrier counter overflows"))?;
        out.untraced_pcurves = out
            .untraced_pcurves
            .checked_add(untrimmed.iter().filter(|use_| stated[**use_]).count())
            .ok_or_else(|| Fault::unread("untraced pcurve counter overflows"))?;
        out.places.push(places);
        out.breps.push(brep);
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
