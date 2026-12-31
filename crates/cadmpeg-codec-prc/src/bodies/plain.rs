// SPDX-License-Identifier: Apache-2.0
//! Converts decoded plain ISO 14739-1 B-rep and wire bodies (`154`/`153`) and
//! their context-scoped reference tables into normalized [`BodyInput`].
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::topology::BodyKind;

use crate::model::common::{Parameterization, Transform2d, Transform3d, UvParameterization};
use crate::model::geom::{
    Curve, CurveTransform, MathFn3d, PlainGeomTables, Surface, TopoBody, TopoContext, TopoItem,
};
use crate::space::{transform_2d_to_ir, transform_3d_to_ir};

use super::input::{
    Affine2, Affine3, BallRadius, BallSupport, Blend03StationInput, BodyInput, BodyLoss,
    CoedgeInput, CurveInput, CurveInputKind, CurveParam, EdgeInput, FaceInput, LoopInput,
    PcurveInput, PcurveInputKind, PcurveUseInput, SurfaceInput, SurfaceInputKind, UvParam,
    VertexInput, WireEdgeInput, RADIUS_TOLERANCE,
};
use super::math::{
    affine3_from_col_major, carrier_reverses_normal, dist3, identity_affine3, index_sum,
};

/// Normalizes one plain body at 0-based `body_idx` inside `ctx`.
/// Returns `Ok(None)` when the slot holds a compressed body rather than a plain
/// body. Every reference a connex, shell, face or loop lists is charged to
/// `decode`, because the same member can be listed any number of times.
pub(crate) fn plain_body_to_input(
    decode: &DecodeContext<'_>,
    ctx: &TopoContext,
    body_idx: usize,
    losses: &mut Vec<BodyLoss>,
) -> Result<Option<BodyInput>, CodecError> {
    let Some(body) = ctx.bodies.get(body_idx) else {
        return Ok(None);
    };
    let mut b = PlainBuilder::new(decode, &ctx.plain_tables, losses);
    match body {
        TopoBody::BrepData {
            base, connex_refs, ..
        } => {
            let mut input = BodyInput {
                kind_hint: None,
                name: base_name(base),
                ..BodyInput::default()
            };
            let mut next_shell: usize = 0;
            for (connex_idx, connex_opt) in connex_refs.iter().enumerate() {
                b.charge_member()?;
                let Some(connex_ref) = *connex_opt else {
                    b.losses.push(BodyLoss::TopologyMalformed(format!(
                        "connex {connex_idx} of the body is a null reference"
                    )));
                    continue;
                };
                let Some(TopoItem::Connex { shells, .. }) = b.topo(connex_ref) else {
                    b.losses.push(BodyLoss::TopologyMalformed(format!(
                        "connex ref #{connex_ref} missing or unexpected kind"
                    )));
                    continue;
                };
                for shell_opt in shells {
                    b.charge_member()?;
                    let Some(shell_ref) = *shell_opt else {
                        b.losses.push(BodyLoss::TopologyMalformed(format!(
                            "connex ref #{connex_ref} lists a null shell"
                        )));
                        continue;
                    };
                    let Some(TopoItem::Shell {
                        is_closed, faces, ..
                    }) = b.topo(shell_ref)
                    else {
                        b.losses.push(BodyLoss::TopologyMalformed(format!(
                            "shell ref #{shell_ref} missing or unexpected kind"
                        )));
                        continue;
                    };
                    let shell_idx = next_shell;
                    next_shell = next_shell
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("PRC shell count overflow"))?;
                    input.shell_closed.push(Some(*is_closed));
                    input.shell_connex.push(connex_idx);
                    for &(face_opt, face_orient) in faces {
                        b.charge_member()?;
                        let face = match face_opt.map(|face_ref| (face_ref, b.topo(face_ref))) {
                            Some((_, Some(item))) => b.build_face(shell_idx, item, face_orient)?,
                            Some((face_ref, None)) => {
                                b.losses.push(BodyLoss::FaceIncomplete(format!(
                                    "face ref #{face_ref} missing"
                                )));
                                None
                            }
                            None => {
                                b.losses.push(BodyLoss::FaceIncomplete(format!(
                                    "shell ref #{shell_ref} lists a null face"
                                )));
                                None
                            }
                        };
                        // A face that is not read keeps its place: face
                        // styles, meshes, and markups count faces by position.
                        input.faces.push(face.unwrap_or_else(|| FaceInput {
                            shell_index: shell_idx,
                            ..FaceInput::default()
                        }));
                    }
                }
            }
            if b.unoriented_faces > 0 {
                b.losses.push(BodyLoss::OrientationUnstated(format!(
                    "{} faces of the body state no orientation in their shell; each is taken as the surface normal",
                    b.unoriented_faces
                )));
            }
            input.vertices = b.vertices;
            input.edges = b.edges;
            input.curves = b.curves;
            input.pcurves = b.pcurves;
            input.surfaces = b.surfaces;
            Ok(Some(input))
        }
        TopoBody::SingleWire {
            base,
            wire_edge_ref,
            ..
        } => {
            let mut input = BodyInput {
                kind_hint: Some(BodyKind::Wire),
                name: base_name(base),
                ..BodyInput::default()
            };
            if let Some(wref) = *wire_edge_ref {
                if let Some(item) = b.topo(wref).cloned() {
                    match item {
                        TopoItem::WireEdge {
                            curve_3d, domain, ..
                        } => {
                            let ci = curve_3d.and_then(|r| b.intern_curve(r, 0));
                            input.wire_edges.push(WireEdgeInput {
                                curve: ci,
                                trim: domain.map(|d| [d.min, d.max]),
                                start_vertex: None,
                                end_vertex: None,
                                tolerance: None,
                            });
                        }
                        TopoItem::Edge {
                            curve_3d,
                            domain,
                            start_vertex,
                            end_vertex,
                            tolerance,
                            ..
                        } => {
                            let ci = curve_3d.and_then(|r| b.intern_curve(r, 0));
                            let sv = start_vertex.and_then(|r| b.intern_vertex(r));
                            let ev = end_vertex.and_then(|r| b.intern_vertex(r));
                            input.wire_edges.push(WireEdgeInput {
                                curve: ci,
                                trim: domain.map(|d| [d.min, d.max]),
                                start_vertex: sv,
                                end_vertex: ev,
                                tolerance: positive_opt(tolerance),
                            });
                        }
                        other => {
                            b.losses.push(BodyLoss::WireAdjusted(format!(
                                "SingleWireBody references unexpected item {other:?}"
                            )));
                        }
                    }
                }
            } else {
                b.losses.push(BodyLoss::WireAdjusted(
                    "SingleWireBody has NULL wire edge target".to_owned(),
                ));
            }
            input.vertices = b.vertices;
            input.edges = b.edges;
            input.curves = b.curves;
            input.pcurves = b.pcurves;
            input.surfaces = b.surfaces;
            Ok(Some(input))
        }
        TopoBody::SingleWireCompressed(_) | TopoBody::BrepDataCompressed(_) => Ok(None),
    }
}

// resource-cap: MAX_REF_DEPTH = 1
const MAX_REF_DEPTH: usize = 32;

struct PlainBuilder<'a> {
    decode: &'a DecodeContext<'a>,
    tables: &'a PlainGeomTables,
    losses: &'a mut Vec<BodyLoss>,
    vertex_map: HashMap<u32, usize>,
    edge_map: HashMap<u32, usize>,
    curve_map: HashMap<u32, usize>,
    pcurve_map: HashMap<u32, usize>,
    surface_map: HashMap<u32, usize>,
    visiting_curves: HashSet<u32>,
    visiting_pcurves: HashSet<u32>,
    visiting_surfaces: HashSet<u32>,
    vertices: Vec<VertexInput>,
    edges: Vec<EdgeInput>,
    curves: Vec<CurveInput>,
    pcurves: Vec<PcurveInput>,
    surfaces: Vec<SurfaceInput>,
    /// Faces whose shell states no orientation for them.
    unoriented_faces: usize,
}

impl<'a> PlainBuilder<'a> {
    fn new(
        decode: &'a DecodeContext<'a>,
        tables: &'a PlainGeomTables,
        losses: &'a mut Vec<BodyLoss>,
    ) -> Self {
        Self {
            decode,
            tables,
            losses,
            vertex_map: HashMap::new(),
            edge_map: HashMap::new(),
            curve_map: HashMap::new(),
            pcurve_map: HashMap::new(),
            surface_map: HashMap::new(),
            visiting_curves: HashSet::new(),
            visiting_pcurves: HashSet::new(),
            visiting_surfaces: HashSet::new(),
            vertices: Vec::new(),
            edges: Vec::new(),
            curves: Vec::new(),
            pcurves: Vec::new(),
            surfaces: Vec::new(),
            unoriented_faces: 0,
        }
    }

    /// Charges one listed member of the topology.
    fn charge_member(&self) -> Result<(), CodecError> {
        self.decode.charge_entities(1, "PRC topology member")
    }

    fn topo(&self, ref_id: u32) -> Option<&'a TopoItem> {
        ref_id
            .checked_sub(1)
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| self.tables.topo_items.get(i))
    }

    fn raw_curve(&self, ref_id: u32) -> Option<&'a Curve> {
        ref_id
            .checked_sub(1)
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| self.tables.curves.get(i))
    }

    fn raw_surface(&self, ref_id: u32) -> Option<&'a Surface> {
        ref_id
            .checked_sub(1)
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| self.tables.surfaces.get(i))
    }

    fn build_face(
        &mut self,
        shell_index: usize,
        item: &'a TopoItem,
        face_orient: u8,
    ) -> Result<Option<FaceInput>, CodecError> {
        let TopoItem::Face {
            base,
            surface,
            trim_domain,
            tolerance,
            outer_loop_index,
            loops,
        } = item
        else {
            self.losses.push(BodyLoss::FaceIncomplete(
                "shell member is not a TOPO_Face".to_owned(),
            ));
            return Ok(None);
        };
        if face_orient > 1 {
            self.unoriented_faces = index_sum(self.unoriented_faces, 1)?;
        }
        let surf_idx = surface.and_then(|r| self.intern_surface(r, 0));
        let mut out_loops = Vec::with_capacity(loops.len());
        let mut mapped_outer: Option<usize> = None;
        for (li, loop_opt) in loops.iter().enumerate() {
            self.charge_member()?;
            let Some(loop_ref) = *loop_opt else {
                self.losses
                    .push(BodyLoss::LoopMalformed("face lists a null loop".to_owned()));
                continue;
            };
            let Some(TopoItem::Loop {
                orientation_with_surface,
                coedges,
                ..
            }) = self.topo(loop_ref)
            else {
                self.losses.push(BodyLoss::LoopMalformed(format!(
                    "loop ref #{loop_ref} missing or unexpected kind"
                )));
                continue;
            };
            let ori = match orientation_with_surface {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            };
            let mut out_coedges = Vec::with_capacity(coedges.len());
            for &(ce_opt, _neighbor) in coedges {
                self.charge_member()?;
                let Some(ce_ref) = ce_opt else {
                    self.losses.push(BodyLoss::LoopMalformed(format!(
                        "loop ref #{loop_ref} lists a null coedge"
                    )));
                    continue;
                };
                let Some(TopoItem::CoEdge {
                    edge,
                    curve_uv,
                    orientation_with_loop,
                    orientation_uv_with_loop,
                    ..
                }) = self.topo(ce_ref)
                else {
                    self.losses.push(BodyLoss::LoopMalformed(format!(
                        "coedge ref #{ce_ref} missing or unexpected kind"
                    )));
                    continue;
                };
                let Some(edge_ref) = *edge else {
                    self.losses.push(BodyLoss::LoopMalformed(format!(
                        "coedge ref #{ce_ref} has no edge"
                    )));
                    continue;
                };
                let Some(edge_index) = self.intern_edge(edge_ref) else {
                    continue;
                };
                let pcurve = curve_uv.and_then(|pc_ref| {
                    let pc_idx = self.intern_pcurve(pc_ref, 0)?;
                    Some(PcurveUseInput {
                        pcurve: pc_idx,
                        same_sense: *orientation_uv_with_loop != 0,
                        isoparametric: None,
                        interval: None,
                    })
                });
                if *orientation_with_loop > 1
                    || (curve_uv.is_some() && *orientation_uv_with_loop > 1)
                {
                    self.losses.push(BodyLoss::LoopMalformed(format!(
                        "coedge ref #{ce_ref} states no orientation; taken as forward"
                    )));
                }
                out_coedges.push(CoedgeInput {
                    edge_index,
                    same_sense: *orientation_with_loop != 0,
                    pcurve,
                });
            }
            // Coedges run about the loop, the loop about the surface and the
            // face about the shell. A face of unknown orientation follows the
            // surface.
            if ori.is_some_and(|with_surface| with_surface != (face_orient != 0)) {
                out_coedges.reverse();
                for coedge in &mut out_coedges {
                    coedge.same_sense = !coedge.same_sense;
                    if let Some(pcurve) = &mut coedge.pcurve {
                        pcurve.same_sense = !pcurve.same_sense;
                    }
                }
            }
            if outer_loop_index.and_then(|i| usize::try_from(i).ok()) == Some(li) {
                mapped_outer = Some(out_loops.len());
            }
            out_loops.push(LoopInput {
                vertex_only: None,
                coedges: out_coedges,
            });
        }
        Ok(Some(FaceInput {
            shell_index,
            surface: surf_idx,
            same_sense: (face_orient != 0)
                != surf_idx.is_some_and(|si| carrier_reverses_normal(&self.surfaces, si)),
            tolerance: positive_opt(*tolerance),
            name: base_name(base),
            trim: trim_domain.map(|d| [d.min, d.max]),
            outer_loop: mapped_outer,
            lists_loops: !loops.is_empty(),
            loops: out_loops,
        }))
    }

    fn intern_vertex(&mut self, ref_id: u32) -> Option<usize> {
        if let Some(&idx) = self.vertex_map.get(&ref_id) {
            return Some(idx);
        }
        let item = self.topo(ref_id)?;
        let vi = match item {
            TopoItem::UniqueVertex {
                point, tolerance, ..
            } => VertexInput {
                position: *point,
                tolerance: positive_opt(*tolerance),
                spread_tolerance: None,
            },
            TopoItem::MultipleVertex { points, .. } => {
                if points.is_empty() {
                    self.losses.push(BodyLoss::TopologyMalformed(format!(
                        "MultipleVertex ref #{ref_id} has zero points"
                    )));
                    return None;
                }
                let inv = f64::from(u32::try_from(points.len()).ok()?).recip();
                let mut mean = [0.0; 3];
                for p in points {
                    mean[0] += p[0] * inv;
                    mean[1] += p[1] * inv;
                    mean[2] += p[2] * inv;
                }
                let mut spread = 0.0_f64;
                for p in points {
                    let d = dist3(*p, mean);
                    if d > spread {
                        spread = d;
                    }
                }
                VertexInput {
                    position: mean,
                    tolerance: None,
                    spread_tolerance: positive_opt(Some(spread)),
                }
            }
            _ => {
                self.losses.push(BodyLoss::TopologyMalformed(format!(
                    "vertex ref #{ref_id} has unexpected topology kind"
                )));
                return None;
            }
        };
        let idx = self.vertices.len();
        self.vertices.push(vi);
        self.vertex_map.insert(ref_id, idx);
        Some(idx)
    }

    fn intern_edge(&mut self, ref_id: u32) -> Option<usize> {
        if let Some(&idx) = self.edge_map.get(&ref_id) {
            return Some(idx);
        }
        let item = self.topo(ref_id)?.clone();
        let TopoItem::Edge {
            curve_3d,
            domain,
            start_vertex,
            end_vertex,
            tolerance,
            ..
        } = item
        else {
            self.losses.push(BodyLoss::LoopMalformed(format!(
                "edge ref #{ref_id} has unexpected topology kind"
            )));
            return None;
        };
        let curve = curve_3d.and_then(|r| self.intern_curve(r, 0));
        let start_v = start_vertex.and_then(|r| self.intern_vertex(r));
        let end_v = end_vertex.and_then(|r| self.intern_vertex(r));
        let idx = self.edges.len();
        self.edges.push(EdgeInput {
            curve,
            trim: domain.map(|d| [d.min, d.max]),
            start_vertex: start_v,
            end_vertex: end_v,
            tolerance: positive_opt(tolerance),
            degenerate: false,
        });
        self.edge_map.insert(ref_id, idx);
        Some(idx)
    }

    fn intern_curve(&mut self, ref_id: u32, depth: usize) -> Option<usize> {
        if depth > MAX_REF_DEPTH {
            self.losses.push(BodyLoss::CurveUnsupported(format!(
                "curve ref #{ref_id} exceeds nesting depth {MAX_REF_DEPTH}"
            )));
            return None;
        }
        if let Some(&idx) = self.curve_map.get(&ref_id) {
            return Some(idx);
        }
        let raw = self.raw_curve(ref_id)?;
        if !self.visiting_curves.insert(ref_id) {
            self.losses.push(BodyLoss::CurveUnsupported(format!(
                "cyclic curve ref #{ref_id}"
            )));
            return None;
        }
        let next = depth.checked_add(1)?;
        let built = self.convert_curve(ref_id, raw, next);
        self.visiting_curves.remove(&ref_id);
        let idx = self.curves.len();
        self.curves.push(built);
        self.curve_map.insert(ref_id, idx);
        Some(idx)
    }

    fn convert_curve(&mut self, ref_id: u32, raw: &Curve, next: usize) -> CurveInput {
        match raw {
            Curve::Line {
                transform, param, ..
            } => CurveInput {
                transform: curve_tx_to_affine3(transform.as_ref(), self.losses),
                param: Some(to_curve_param(*param)),
                kind: CurveInputKind::Line,
            },
            Curve::Circle {
                transform,
                param,
                radius,
                ..
            } => CurveInput {
                transform: curve_tx_to_affine3(transform.as_ref(), self.losses),
                param: Some(to_curve_param(*param)),
                kind: CurveInputKind::Circle { radius: *radius },
            },
            Curve::Ellipse {
                transform,
                param,
                radius_at_x,
                radius_at_y,
                ..
            } => CurveInput {
                transform: curve_tx_to_affine3(transform.as_ref(), self.losses),
                param: Some(to_curve_param(*param)),
                kind: CurveInputKind::Ellipse {
                    rx: *radius_at_x,
                    ry: *radius_at_y,
                },
            },
            Curve::Parabola {
                transform,
                param,
                focal_length,
                parametrization_type,
                ..
            } => CurveInput {
                transform: curve_tx_to_affine3(transform.as_ref(), self.losses),
                param: Some(to_curve_param(*param)),
                kind: CurveInputKind::Parabola {
                    focal_length: *focal_length,
                    parameterization_type: *parametrization_type,
                },
            },
            Curve::Hyperbola {
                transform,
                param,
                semi_axis,
                semi_image_axis,
                parametrization_type,
                ..
            } => CurveInput {
                transform: curve_tx_to_affine3(transform.as_ref(), self.losses),
                param: Some(to_curve_param(*param)),
                kind: CurveInputKind::Hyperbola {
                    semi_axis: *semi_axis,
                    semi_image_axis: *semi_image_axis,
                    parameterization_type: *parametrization_type,
                },
            },
            Curve::Nurbs {
                is_rational,
                degree,
                control_points,
                knots,
                ..
            } => {
                let mut poles = Vec::with_capacity(control_points.len());
                let mut weights = if *is_rational {
                    Some(Vec::with_capacity(control_points.len()))
                } else {
                    None
                };
                for p in control_points {
                    if *is_rational {
                        let w = p[3];
                        if !w.is_finite() || w == 0.0 {
                            return CurveInput {
                                transform: None,
                                param: None,
                                kind: CurveInputKind::Unsupported {
                                    source_kind: "CRV_NURBS",
                                    detail: format!(
                                        "curve #{ref_id} has invalid rational weight {w}"
                                    ),
                                },
                            };
                        }
                        poles.push([p[0] / w, p[1] / w, p[2] / w]);
                        if let Some(ws) = &mut weights {
                            ws.push(w);
                        }
                    } else {
                        poles.push([p[0], p[1], p[2]]);
                    }
                }
                CurveInput {
                    transform: None,
                    param: None,
                    kind: CurveInputKind::Nurbs {
                        degree: *degree,
                        knots: knots.clone(),
                        poles,
                        weights,
                        closed: false,
                    },
                }
            }
            Curve::PolyLine {
                transform,
                param,
                points,
                ..
            } => CurveInput {
                transform: curve_tx_to_affine3(transform.as_ref(), self.losses),
                param: Some(to_curve_param(*param)),
                kind: CurveInputKind::Polyline {
                    points: points.clone(),
                    chord_error: None,
                },
            },
            Curve::Composite {
                transform,
                param,
                curves,
                ..
            } => {
                let mut segments = Vec::with_capacity(curves.len());
                for &(sub_opt, sense) in curves {
                    if let Some(sub_ref) = sub_opt {
                        if let Some(sub_idx) = self.intern_curve(sub_ref, next) {
                            segments.push((sub_idx, sense));
                        }
                    }
                }
                CurveInput {
                    transform: curve_tx_to_affine3(transform.as_ref(), self.losses),
                    param: Some(to_curve_param(*param)),
                    kind: CurveInputKind::Composite { segments },
                }
            }
            Curve::OnSurf {
                transform,
                param,
                tolerance,
                curve_uv,
                surface,
                ..
            } => {
                let surf_idx = surface.and_then(|r| self.intern_surface(r, next));
                let pc_idx = curve_uv.and_then(|r| self.intern_pcurve(r, next));
                let kind = match (surf_idx, pc_idx) {
                    (Some(s), Some(p)) => CurveInputKind::OnSurface {
                        surface: s,
                        pcurve: p,
                        tolerance: positive_opt(Some(*tolerance)),
                    },
                    _ => CurveInputKind::Unsupported {
                        source_kind: "CRV_OnSurf",
                        detail: format!("curve #{ref_id} missing support surface or UV curve"),
                    },
                };
                CurveInput {
                    transform: curve_tx_to_affine3(transform.as_ref(), self.losses),
                    param: Some(to_curve_param(*param)),
                    kind,
                }
            }
            Curve::Offset {
                transform,
                param,
                base_curve,
                offset_direction,
                offset_distance,
                ..
            } => {
                let kind = match base_curve.and_then(|r| self.intern_curve(r, next)) {
                    Some(base) => CurveInputKind::Offset {
                        base,
                        plane_normal: *offset_direction,
                        distance: *offset_distance,
                    },
                    None => CurveInputKind::Unsupported {
                        source_kind: "CRV_Offset",
                        detail: format!("curve #{ref_id} missing base curve"),
                    },
                };
                CurveInput {
                    transform: curve_tx_to_affine3(transform.as_ref(), self.losses),
                    param: Some(to_curve_param(*param)),
                    kind,
                }
            }
            Curve::HelixConst {
                transform,
                param,
                right_handed,
                start,
                origin,
                direction,
                pitch,
                radius_evolution,
                ..
            } => CurveInput {
                transform: curve_tx_to_affine3(transform.as_ref(), self.losses),
                param: Some(to_curve_param(*param)),
                kind: CurveInputKind::HelixConst {
                    origin: *origin,
                    direction: *direction,
                    start: *start,
                    pitch: *pitch,
                    radius_rate: *radius_evolution,
                    right_handed: *right_handed,
                },
            },
            Curve::HelixVariable {
                transform, param, ..
            } => CurveInput {
                transform: curve_tx_to_affine3(transform.as_ref(), self.losses),
                param: Some(to_curve_param(*param)),
                kind: CurveInputKind::HelixVariable {
                    detail: format!("variable helix curve #{ref_id} uses law functions"),
                },
            },
            Curve::Intersection {
                transform,
                param,
                surface_1,
                surface_2,
                crossings,
                chord_error,
                ..
            } => {
                let s1 = surface_1.and_then(|r| self.intern_surface(r, next));
                let s2 = surface_2.and_then(|r| self.intern_surface(r, next));
                let kind = match (s1, s2) {
                    (Some(surface_1), Some(surface_2)) => CurveInputKind::Intersection {
                        surface_1,
                        surface_2,
                        crossings: crossings.iter().map(|c| c.position).collect(),
                        crossing_params: crossings.iter().map(|c| c.param).collect(),
                        chord_error: non_neg_opt(*chord_error),
                    },
                    _ => CurveInputKind::Sampled {
                        points: crossings.iter().map(|c| c.position).collect(),
                        tolerance: non_neg_opt(*chord_error).unwrap_or(0.0),
                        source_kind: "CRV_Intersection",
                    },
                };
                CurveInput {
                    transform: curve_tx_to_affine3(transform.as_ref(), self.losses),
                    param: Some(to_curve_param(*param)),
                    kind,
                }
            }
            Curve::Equation {
                transform, param, ..
            } => CurveInput {
                transform: curve_tx_to_affine3(transform.as_ref(), self.losses),
                param: Some(to_curve_param(*param)),
                kind: CurveInputKind::Equation {
                    detail: format!("equation curve #{ref_id} uses 1D math laws"),
                    samples: None,
                    tolerance: None,
                },
            },
            Curve::Transform {
                transform,
                param,
                base_curve,
                math_fn,
                ..
            } => {
                let (affine, nonlinear) = math_fn_to_affine3(math_fn);
                let kind = match base_curve.and_then(|r| self.intern_curve(r, next)) {
                    Some(base) => CurveInputKind::Transformed {
                        base,
                        affine,
                        nonlinear,
                    },
                    None => CurveInputKind::Unsupported {
                        source_kind: "CRV_Transform",
                        detail: format!("curve #{ref_id} missing base curve"),
                    },
                };
                CurveInput {
                    transform: curve_tx_to_affine3(transform.as_ref(), self.losses),
                    param: Some(to_curve_param(*param)),
                    kind,
                }
            }
            Curve::Blend02Boundary {
                transform,
                param,
                surface,
                crossing_points,
                chord_error,
                ..
            } => {
                let surf = surface.and_then(|r| self.intern_surface(r, next));
                let kind = match surf {
                    Some(surface) => CurveInputKind::Blend02Boundary {
                        surface,
                        crossing_points: crossing_points.clone(),
                        chord_error: non_neg_opt(*chord_error),
                    },
                    None => CurveInputKind::Sampled {
                        points: crossing_points.clone(),
                        tolerance: non_neg_opt(*chord_error).unwrap_or(0.0),
                        source_kind: "CRV_Blend02Boundary",
                    },
                };
                CurveInput {
                    transform: curve_tx_to_affine3(transform.as_ref(), self.losses),
                    param: Some(to_curve_param(*param)),
                    kind,
                }
            }
        }
    }

    fn intern_pcurve(&mut self, ref_id: u32, depth: usize) -> Option<usize> {
        if depth > MAX_REF_DEPTH {
            self.losses.push(BodyLoss::PcurveUnsupported(format!(
                "pcurve ref #{ref_id} exceeds nesting depth {MAX_REF_DEPTH}"
            )));
            return None;
        }
        if let Some(&idx) = self.pcurve_map.get(&ref_id) {
            return Some(idx);
        }
        let raw = self.raw_curve(ref_id)?;
        if !self.visiting_pcurves.insert(ref_id) {
            self.losses.push(BodyLoss::PcurveUnsupported(format!(
                "cyclic pcurve ref #{ref_id}"
            )));
            return None;
        }
        let built = self.convert_pcurve(ref_id, raw);
        self.visiting_pcurves.remove(&ref_id);
        let idx = self.pcurves.len();
        self.pcurves.push(built);
        self.pcurve_map.insert(ref_id, idx);
        Some(idx)
    }

    fn convert_pcurve(&mut self, ref_id: u32, raw: &Curve) -> PcurveInput {
        match raw {
            Curve::Line { transform, .. } => PcurveInput {
                transform2d: curve_tx_to_affine2(transform.as_ref()),
                kind: PcurveInputKind::Line,
            },
            Curve::Circle {
                transform, radius, ..
            } => PcurveInput {
                transform2d: curve_tx_to_affine2(transform.as_ref()),
                kind: PcurveInputKind::Circle { radius: *radius },
            },
            Curve::Ellipse {
                transform,
                radius_at_x,
                radius_at_y,
                ..
            } => PcurveInput {
                transform2d: curve_tx_to_affine2(transform.as_ref()),
                kind: PcurveInputKind::Ellipse {
                    rx: *radius_at_x,
                    ry: *radius_at_y,
                },
            },
            Curve::Parabola {
                transform,
                focal_length,
                ..
            } => PcurveInput {
                transform2d: curve_tx_to_affine2(transform.as_ref()),
                kind: PcurveInputKind::Parabola {
                    focal_length: *focal_length,
                },
            },
            Curve::Hyperbola {
                transform,
                semi_axis,
                semi_image_axis,
                ..
            } => PcurveInput {
                transform2d: curve_tx_to_affine2(transform.as_ref()),
                kind: PcurveInputKind::Hyperbola {
                    semi_axis: *semi_axis,
                    semi_image_axis: *semi_image_axis,
                },
            },
            Curve::Nurbs {
                is_rational,
                degree,
                control_points,
                knots,
                ..
            } => {
                let mut poles = Vec::with_capacity(control_points.len());
                let mut weights = if *is_rational {
                    Some(Vec::with_capacity(control_points.len()))
                } else {
                    None
                };
                for p in control_points {
                    if *is_rational {
                        let w = p[3];
                        if !w.is_finite() || w == 0.0 {
                            return PcurveInput {
                                transform2d: None,
                                kind: PcurveInputKind::Unsupported {
                                    source_kind: "2D CRV_NURBS",
                                },
                            };
                        }
                        poles.push([p[0] / w, p[1] / w]);
                        if let Some(ws) = &mut weights {
                            ws.push(w);
                        }
                    } else {
                        poles.push([p[0], p[1]]);
                    }
                }
                PcurveInput {
                    transform2d: None,
                    kind: PcurveInputKind::Nurbs {
                        degree: *degree,
                        knots: knots.clone(),
                        poles,
                        weights,
                        closed: false,
                    },
                }
            }
            Curve::PolyLine {
                transform, points, ..
            } => PcurveInput {
                transform2d: curve_tx_to_affine2(transform.as_ref()),
                kind: PcurveInputKind::Polyline {
                    points: points.iter().map(|p| [p[0], p[1]]).collect(),
                },
            },
            Curve::Composite { transform, .. } => PcurveInput {
                transform2d: curve_tx_to_affine2(transform.as_ref()),
                kind: PcurveInputKind::Composite,
            },
            _ => {
                self.losses.push(BodyLoss::PcurveUnsupported(format!(
                    "2D curve ref #{ref_id} kind not mapped"
                )));
                PcurveInput {
                    transform2d: None,
                    kind: PcurveInputKind::Unsupported {
                        source_kind: "CRV_2D",
                    },
                }
            }
        }
    }

    fn intern_surface(&mut self, ref_id: u32, depth: usize) -> Option<usize> {
        if depth > MAX_REF_DEPTH {
            self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                "surface ref #{ref_id} exceeds nesting depth {MAX_REF_DEPTH}"
            )));
            return None;
        }
        if let Some(&idx) = self.surface_map.get(&ref_id) {
            return Some(idx);
        }
        let raw = self.raw_surface(ref_id)?;
        if !self.visiting_surfaces.insert(ref_id) {
            self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                "cyclic surface ref #{ref_id}"
            )));
            return None;
        }
        let next = depth.checked_add(1)?;
        let built = self.convert_surface(ref_id, raw, next);
        self.visiting_surfaces.remove(&ref_id);
        let idx = self.surfaces.len();
        self.surfaces.push(built);
        self.surface_map.insert(ref_id, idx);
        Some(idx)
    }

    fn convert_surface(&mut self, ref_id: u32, raw: &Surface, next: usize) -> SurfaceInput {
        match raw {
            Surface::Plane(p) => SurfaceInput {
                transform: tx3d_to_affine3(&p.transform, self.losses),
                uv_param: Some(UvParam {
                    swap_uv: false,
                    domain: [p.domain.min, p.domain.max],
                    u_coeff_a: p.u_coeff_a,
                    v_coeff_a: p.v_coeff_a,
                    u_coeff_b: p.u_coeff_b,
                    v_coeff_b: p.v_coeff_b,
                }),
                kind: SurfaceInputKind::Plane,
            },
            Surface::Cylinder {
                transform,
                uv,
                radius,
                ..
            } => SurfaceInput {
                transform: opt_tx3d_to_affine3(transform.as_ref(), self.losses),
                uv_param: Some(to_uv_param(*uv)),
                kind: SurfaceInputKind::Cylinder { radius: *radius },
            },
            Surface::Cone {
                transform,
                uv,
                bottom_radius,
                semi_angle,
                ..
            } => SurfaceInput {
                transform: opt_tx3d_to_affine3(transform.as_ref(), self.losses),
                uv_param: Some(to_uv_param(*uv)),
                kind: SurfaceInputKind::Cone {
                    radius_at_origin: *bottom_radius,
                    semi_angle: *semi_angle,
                },
            },
            Surface::Sphere {
                transform,
                uv,
                radius,
                ..
            } => SurfaceInput {
                transform: opt_tx3d_to_affine3(transform.as_ref(), self.losses),
                uv_param: Some(to_uv_param(*uv)),
                kind: SurfaceInputKind::Sphere { radius: *radius },
            },
            Surface::Torus {
                transform,
                uv,
                major_radius,
                minor_radius,
                ..
            } => SurfaceInput {
                transform: opt_tx3d_to_affine3(transform.as_ref(), self.losses),
                uv_param: Some(to_uv_param(*uv)),
                kind: SurfaceInputKind::Torus {
                    major_radius: *major_radius,
                    minor_radius: *minor_radius,
                },
            },
            Surface::Nurbs {
                is_rational,
                degree_u,
                degree_v,
                control_points,
                knots_u,
                knots_v,
                ..
            } => {
                let mut poles_u_major = Vec::with_capacity(control_points.len());
                let mut weights = if *is_rational {
                    Some(Vec::with_capacity(control_points.len()))
                } else {
                    None
                };
                for p in control_points {
                    if *is_rational {
                        let w = p[3];
                        if !w.is_finite() || w == 0.0 {
                            return SurfaceInput {
                                transform: None,
                                uv_param: None,
                                kind: SurfaceInputKind::Unsupported {
                                    source_kind: "SURF_NURBS",
                                    detail: format!(
                                        "surface #{ref_id} has invalid rational weight {w}"
                                    ),
                                },
                            };
                        }
                        poles_u_major.push([p[0] / w, p[1] / w, p[2] / w]);
                        if let Some(ws) = &mut weights {
                            ws.push(w);
                        }
                    } else {
                        poles_u_major.push([p[0], p[1], p[2]]);
                    }
                }
                SurfaceInput {
                    transform: None,
                    uv_param: None,
                    kind: SurfaceInputKind::Nurbs {
                        degree_u: *degree_u,
                        degree_v: *degree_v,
                        knots_u: knots_u.clone(),
                        knots_v: knots_v.clone(),
                        poles_u_major,
                        weights,
                        closed_u: false,
                        closed_v: false,
                    },
                }
            }
            Surface::Extrusion {
                transform,
                uv,
                sweep_vector,
                base_curve,
                ..
            } => {
                let kind = match base_curve.and_then(|r| self.intern_curve(r, next)) {
                    Some(base) => SurfaceInputKind::Extrusion {
                        base_curve: base,
                        sweep_vector: *sweep_vector,
                    },
                    None => SurfaceInputKind::Unsupported {
                        source_kind: "SURF_Extrusion",
                        detail: format!("surface #{ref_id} missing base curve"),
                    },
                };
                SurfaceInput {
                    transform: opt_tx3d_to_affine3(transform.as_ref(), self.losses),
                    uv_param: Some(to_uv_param(*uv)),
                    kind,
                }
            }
            Surface::Revolution {
                transform,
                uv,
                origin,
                x_dir,
                y_dir,
                base_curve,
                ..
            } => {
                let kind = match base_curve.and_then(|r| self.intern_curve(r, next)) {
                    Some(base) => SurfaceInputKind::Revolution {
                        base_curve: base,
                        origin: *origin,
                        x_axis: *x_dir,
                        y_axis: *y_dir,
                    },
                    None => SurfaceInputKind::Unsupported {
                        source_kind: "SURF_Revolution",
                        detail: format!("surface #{ref_id} missing base curve"),
                    },
                };
                SurfaceInput {
                    transform: opt_tx3d_to_affine3(transform.as_ref(), self.losses),
                    uv_param: Some(to_uv_param(*uv)),
                    kind,
                }
            }
            Surface::Ruled {
                transform,
                uv,
                first_curve,
                second_curve,
                ..
            } => {
                let c1 = first_curve.and_then(|r| self.intern_curve(r, next));
                let c2 = second_curve.and_then(|r| self.intern_curve(r, next));
                let kind = match (c1, c2) {
                    (Some(first), Some(second)) => SurfaceInputKind::Ruled { first, second },
                    _ => SurfaceInputKind::Unsupported {
                        source_kind: "SURF_Ruled",
                        detail: format!("surface #{ref_id} missing directrix curve"),
                    },
                };
                SurfaceInput {
                    transform: opt_tx3d_to_affine3(transform.as_ref(), self.losses),
                    uv_param: Some(to_uv_param(*uv)),
                    kind,
                }
            }
            Surface::FromCurves {
                transform,
                uv,
                origin,
                first_curve,
                second_curve,
                ..
            } => {
                let c1 = first_curve.and_then(|r| self.intern_curve(r, next));
                let c2 = second_curve.and_then(|r| self.intern_curve(r, next));
                let kind = match (c1, c2) {
                    (Some(first), Some(second)) => SurfaceInputKind::FromCurves {
                        origin: *origin,
                        first,
                        second,
                    },
                    _ => SurfaceInputKind::Unsupported {
                        source_kind: "SURF_FromCurves",
                        detail: format!("surface #{ref_id} missing directrix curve"),
                    },
                };
                SurfaceInput {
                    transform: opt_tx3d_to_affine3(transform.as_ref(), self.losses),
                    uv_param: Some(to_uv_param(*uv)),
                    kind,
                }
            }
            Surface::Offset {
                transform,
                uv,
                base_surface,
                offset_distance,
                ..
            } => {
                let kind = match base_surface.and_then(|r| self.intern_surface(r, next)) {
                    Some(base) => SurfaceInputKind::Offset {
                        base,
                        distance: *offset_distance,
                    },
                    None => SurfaceInputKind::Unsupported {
                        source_kind: "SURF_Offset",
                        detail: format!("surface #{ref_id} missing base surface"),
                    },
                };
                SurfaceInput {
                    transform: opt_tx3d_to_affine3(transform.as_ref(), self.losses),
                    uv_param: Some(to_uv_param(*uv)),
                    kind,
                }
            }
            Surface::Pipe {
                transform,
                uv,
                center_curve,
                radius,
                ..
            } => {
                let c = center_curve.and_then(|r| self.intern_curve(r, next));
                let kind = match c {
                    Some(center_curve) => SurfaceInputKind::Pipe {
                        center_curve,
                        radius: *radius,
                    },
                    None => SurfaceInputKind::Unsupported {
                        source_kind: "SURF_Pipe",
                        detail: format!("surface #{ref_id} missing center curve"),
                    },
                };
                SurfaceInput {
                    transform: opt_tx3d_to_affine3(transform.as_ref(), self.losses),
                    uv_param: Some(to_uv_param(*uv)),
                    kind,
                }
            }
            Surface::Cylindrical {
                transform,
                uv,
                base_surface,
                tolerance,
                ..
            } => {
                let kind = match base_surface.and_then(|r| self.intern_surface(r, next)) {
                    Some(base) => SurfaceInputKind::Cylindrical {
                        base,
                        tolerance: positive_opt(Some(*tolerance)),
                    },
                    None => SurfaceInputKind::Unsupported {
                        source_kind: "SURF_Cylindrical",
                        detail: format!("surface #{ref_id} missing base surface"),
                    },
                };
                SurfaceInput {
                    transform: opt_tx3d_to_affine3(transform.as_ref(), self.losses),
                    uv_param: Some(to_uv_param(*uv)),
                    kind,
                }
            }
            Surface::Transform {
                transform,
                uv,
                base_surface,
                math_fn,
                ..
            } => {
                let (affine, nonlinear) = math_fn_to_affine3(math_fn);
                let kind = match base_surface.and_then(|r| self.intern_surface(r, next)) {
                    Some(base) => SurfaceInputKind::Transformed {
                        base,
                        affine,
                        nonlinear,
                    },
                    None => SurfaceInputKind::Unsupported {
                        source_kind: "SURF_Transform",
                        detail: format!("surface #{ref_id} missing base surface"),
                    },
                };
                SurfaceInput {
                    transform: opt_tx3d_to_affine3(transform.as_ref(), self.losses),
                    uv_param: Some(to_uv_param(*uv)),
                    kind,
                }
            }
            Surface::Blend01 {
                transform,
                uv,
                center_curve,
                origin_curve,
                ..
            } => {
                let spine = center_curve.and_then(|r| self.intern_curve(r, next));
                let origin = origin_curve.and_then(|r| self.intern_curve(r, next));
                let kind = match (spine, origin) {
                    (Some(spine), Some(origin)) => SurfaceInputKind::RollingBall {
                        spine,
                        radius: BallRadius::Through(origin),
                        supports: [None, None],
                    },
                    _ => SurfaceInputKind::Unsupported {
                        source_kind: "SURF_Blend01",
                        detail: format!("surface #{ref_id} misses its center or origin curve"),
                    },
                };
                SurfaceInput {
                    transform: opt_tx3d_to_affine3(transform.as_ref(), self.losses),
                    uv_param: Some(to_uv_param(*uv)),
                    kind,
                }
            }
            Surface::Blend02 {
                transform,
                uv,
                bound_surface_0,
                bound_surface_1,
                center_curve,
                bound_surface_0_sense,
                bound_surface_1_sense,
                radius_0,
                radius_1,
                ..
            } => {
                // The centre lies `radius` along the normal of a support whose
                // sense flag is set, and against it otherwise.
                let offset = |radius: f64, sense: bool| if sense { radius } else { -radius };
                let first = offset(*radius_0, *bound_surface_0_sense);
                let second = offset(*radius_1, *bound_surface_1_sense);
                let one_radius = first.abs() > 0.0
                    && (first.abs() - second.abs()).abs() <= RADIUS_TOLERANCE * first.abs();
                let spine = center_curve.and_then(|r| self.intern_curve(r, next));
                let kind = match spine {
                    Some(spine) if one_radius => {
                        let mut support = |surface: Option<u32>, offset: f64| {
                            surface
                                .and_then(|r| self.intern_surface(r, next))
                                .map(|surface| BallSupport {
                                    surface,
                                    reversed: offset.is_sign_negative(),
                                })
                        };
                        SurfaceInputKind::RollingBall {
                            spine,
                            radius: BallRadius::Stated(first),
                            supports: [
                                support(*bound_surface_0, first),
                                support(*bound_surface_1, second),
                            ],
                        }
                    }
                    _ => SurfaceInputKind::Unsupported {
                        source_kind: "SURF_Blend02",
                        detail: if one_radius {
                            format!("surface #{ref_id} misses its center curve")
                        } else {
                            format!("surface #{ref_id} states radii {radius_0} and {radius_1}")
                        },
                    },
                };
                SurfaceInput {
                    transform: opt_tx3d_to_affine3(transform.as_ref(), self.losses),
                    uv_param: Some(to_uv_param(*uv)),
                    kind,
                }
            }
            Surface::Blend03 {
                transform,
                uv,
                stations,
                reserved_int,
                rail_2_parameter_v,
                ..
            } => {
                let deg = u32::try_from(reserved_int[0]).ok().filter(|&d| d > 0);
                let mult_ok = stations.iter().all(|st| st.multiplicity > 0);
                let kind = match (deg, mult_ok) {
                    (Some(degree), true) => SurfaceInputKind::Blend03 {
                        degree,
                        v_span: *rail_2_parameter_v,
                        stations: stations
                            .iter()
                            .map(|st| Blend03StationInput {
                                knot: st.parameter,
                                multiplicity: u32::try_from(st.multiplicity).unwrap_or(1),
                                rail_1: st.rail_1,
                                rail_2: st.rail_2,
                                center: st.center,
                                angle: st.angle,
                                d_rail_1: st.d_rail_1,
                                d_rail_2: st.d_rail_2,
                                d_center: st.d_center,
                                d_angle: st.d_angle,
                                d2_rail_1: st.d2_rail_1,
                                d2_rail_2: st.d2_rail_2,
                                d2_center: st.d2_center,
                                d2_angle: st.d2_angle,
                            })
                            .collect(),
                    },
                    _ => SurfaceInputKind::Blend {
                        source_kind: "SURF_Blend03",
                        detail: "invalid rolling-ball jet degree or multiplicity".to_owned(),
                    },
                };
                SurfaceInput {
                    transform: opt_tx3d_to_affine3(transform.as_ref(), self.losses),
                    uv_param: Some(to_uv_param(*uv)),
                    kind,
                }
            }
        }
    }
}

fn base_name(base: &crate::model::geom::BaseTopology) -> Option<String> {
    let name = base.base.as_ref()?.name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

fn positive_opt(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite() && *x > 0.0)
}

fn non_neg_opt(v: f64) -> Option<f64> {
    (v.is_finite() && v >= 0.0).then_some(v)
}

fn to_curve_param(p: Parameterization) -> CurveParam {
    CurveParam {
        interval: [p.interval.min, p.interval.max],
        coeff_a: p.coeff_a,
        coeff_b: p.coeff_b,
    }
}

fn to_uv_param(uv: UvParameterization) -> UvParam {
    UvParam {
        swap_uv: uv.swap_uv,
        domain: [uv.domain.min, uv.domain.max],
        u_coeff_a: uv.u_coeff_a,
        v_coeff_a: uv.v_coeff_a,
        u_coeff_b: uv.u_coeff_b,
        v_coeff_b: uv.v_coeff_b,
    }
}

fn tx3d_to_affine3(tx: &Transform3d, losses: &mut Vec<BodyLoss>) -> Option<Affine3> {
    match transform_3d_to_ir(tx, 1.0) {
        Ok(ir_tx) => Some(ir_tx.affine_rows()),
        Err(err) => {
            losses.push(BodyLoss::TopologyMalformed(format!(
                "invalid Transformation3D: {err}"
            )));
            None
        }
    }
}

fn opt_tx3d_to_affine3(tx: Option<&Transform3d>, losses: &mut Vec<BodyLoss>) -> Option<Affine3> {
    tx.and_then(|t| tx3d_to_affine3(t, losses))
}

fn tx2d_to_affine2(tx: &Transform2d) -> Option<Affine2> {
    transform_2d_to_ir(tx)
        .ok()
        .map(cadmpeg_ir::transform::Transform2::affine_rows)
}

fn curve_tx_to_affine3(tx: Option<&CurveTransform>, losses: &mut Vec<BodyLoss>) -> Option<Affine3> {
    match tx? {
        CurveTransform::D3(t) => tx3d_to_affine3(t, losses),
        CurveTransform::D2(t) => {
            let a2 = tx2d_to_affine2(t)?;
            Some([
                [a2[0][0], a2[0][1], 0.0, a2[0][2]],
                [a2[1][0], a2[1][1], 0.0, a2[1][2]],
                [0.0, 0.0, 1.0, 0.0],
            ])
        }
    }
}

fn curve_tx_to_affine2(tx: Option<&CurveTransform>) -> Option<Affine2> {
    match tx? {
        CurveTransform::D2(t) => tx2d_to_affine2(t),
        CurveTransform::D3(_) => None,
    }
}

fn math_fn_to_affine3(math_fn: &MathFn3d) -> (Affine3, bool) {
    match math_fn {
        MathFn3d::Root => (identity_affine3(), false),
        MathFn3d::Linear {
            matrix,
            translation,
        } => (affine3_from_col_major(*matrix, *translation), false),
        MathFn3d::NonLinear { .. } => (identity_affine3(), true),
    }
}
