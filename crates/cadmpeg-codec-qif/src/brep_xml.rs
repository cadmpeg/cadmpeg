// SPDX-License-Identifier: Apache-2.0
//! Exact ISO 23952 QIF 3.0 B-rep XML parsing (`<GeometrySet>` and `<TopologySet>`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::xml::parse_xml_bool;
use std::collections::BTreeMap;

use roxmltree::Node;

use crate::xml_util::{
    collect_id_list, parse_f64_list, parse_finite_f64, parse_id_ref_child, parse_positive_f64,
    parse_u64_attr, parse_vec3, trimmed_text, MAX_PRODUCT_NODES,
};

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct QifExactBrep {
    pub(crate) points: BTreeMap<u64, [f64; 3]>,
    pub(crate) curves13: BTreeMap<u64, QifCurve13>,
    pub(crate) curves12: BTreeMap<u64, QifCurve12>,
    pub(crate) surfaces: BTreeMap<u64, QifSurface>,
    pub(crate) vertices: BTreeMap<u64, QifVertex>,
    pub(crate) edges: BTreeMap<u64, QifEdge>,
    pub(crate) loops: BTreeMap<u64, QifLoop>,
    pub(crate) faces: BTreeMap<u64, QifFace>,
    pub(crate) shells: BTreeMap<u64, QifShell>,
    pub(crate) bodies: BTreeMap<u64, QifBody>,
    pub(crate) unsupported_elements: Vec<String>,
    pub(crate) invalid_elements: Vec<String>,
}

impl QifExactBrep {
    pub(crate) fn is_empty(&self) -> bool {
        self.points.is_empty()
            && self.curves13.is_empty()
            && self.curves12.is_empty()
            && self.surfaces.is_empty()
            && self.vertices.is_empty()
            && self.edges.is_empty()
            && self.loops.is_empty()
            && self.faces.is_empty()
            && self.shells.is_empty()
            && self.bodies.is_empty()
            && self.unsupported_elements.is_empty()
            && self.invalid_elements.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum QifCurve13 {
    Line {
        origin: [f64; 3],
        direction: [f64; 3],
    },
    Circle {
        center: [f64; 3],
        axis: [f64; 3],
        ref_direction: Option<[f64; 3]>,
        radius: f64,
    },
    Ellipse {
        center: [f64; 3],
        axis: [f64; 3],
        major_direction: [f64; 3],
        major_radius: f64,
        minor_radius: f64,
    },
    Nurbs {
        degree: u32,
        knots: Vec<f64>,
        control_points: Vec<[f64; 3]>,
        weights: Option<Vec<f64>>,
        periodic: bool,
    },
    Unsupported {
        kind: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum QifCurve12 {
    Line {
        origin: [f64; 2],
        direction: [f64; 2],
    },
    Circle {
        center: [f64; 2],
        x_axis: [f64; 2],
        y_axis: [f64; 2],
        radius: f64,
    },
    Nurbs {
        degree: u32,
        knots: Vec<f64>,
        control_points: Vec<[f64; 2]>,
        weights: Option<Vec<f64>>,
        periodic: bool,
    },
    Unsupported {
        kind: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum QifSurface {
    Plane {
        origin: [f64; 3],
        normal: [f64; 3],
        u_axis: Option<[f64; 3]>,
    },
    Cylinder {
        origin: [f64; 3],
        axis: [f64; 3],
        ref_direction: Option<[f64; 3]>,
        radius: f64,
    },
    Cone {
        origin: [f64; 3],
        axis: [f64; 3],
        ref_direction: Option<[f64; 3]>,
        radius: f64,
        ratio: f64,
        half_angle_raw: f64,
        half_angle_unit_attr: Option<String>,
    },
    Sphere {
        center: [f64; 3],
        axis: [f64; 3],
        ref_direction: Option<[f64; 3]>,
        radius: f64,
    },
    Torus {
        center: [f64; 3],
        axis: [f64; 3],
        ref_direction: Option<[f64; 3]>,
        major_radius: f64,
        minor_radius: f64,
    },
    Nurbs {
        u_degree: u32,
        v_degree: u32,
        u_knots: Vec<f64>,
        v_knots: Vec<f64>,
        control_points: Vec<Vec<[f64; 3]>>,
        weights: Option<Vec<Vec<f64>>>,
        u_periodic: bool,
        v_periodic: bool,
    },
    Unsupported {
        kind: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct QifVertex {
    pub(crate) id: u64,
    pub(crate) point_id: Option<u64>,
    pub(crate) tolerance: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct QifEdge {
    pub(crate) id: u64,
    pub(crate) curve_id: Option<u64>,
    pub(crate) vertex_beg: Option<u64>,
    pub(crate) vertex_end: Option<u64>,
    pub(crate) param_range: Option<[f64; 2]>,
    pub(crate) tolerance: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct QifCoedge {
    pub(crate) edge_id: u64,
    pub(crate) turned: bool,
    pub(crate) curve12_id: Option<u64>,
    pub(crate) param_range: Option<[f64; 2]>,
    pub(crate) isoparametric: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct QifLoop {
    pub(crate) id: u64,
    pub(crate) coedges: Vec<QifCoedge>,
    pub(crate) form: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct QifFace {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) surface_id: Option<u64>,
    pub(crate) turned: bool,
    pub(crate) loop_ids: Vec<u64>,
    pub(crate) outer_loop_id: Option<u64>,
    pub(crate) tolerance: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QifShell {
    pub(crate) id: u64,
    pub(crate) closed: Option<bool>,
    pub(crate) face_ids: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QifBody {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) shell_ids: Vec<u64>,
    pub(crate) face_ids: Vec<u64>,
}

pub(crate) fn parse_point_set(node: Node<'_, '_>, brep: &mut QifExactBrep, capped: &mut bool) {
    for child in node.children().filter(Node::is_element) {
        if !matches!(child.tag_name().name(), "Point" | "Point13") {
            continue;
        }
        if brep.points.len() >= MAX_PRODUCT_NODES {
            *capped = true;
            break;
        }
        let Some(id) = parse_u64_attr(child, "id") else {
            continue;
        };
        let xyz = child_node(child, "XYZ")
            .and_then(|n| parse_vec3(n.text().unwrap_or("")))
            .or_else(|| parse_vec3(child.text().unwrap_or("")));
        if let Some(pt) = xyz {
            brep.points.insert(id, pt);
        } else {
            brep.invalid_elements.push(format!("Point id={id}"));
        }
    }
}

pub(crate) fn parse_curve13_set(node: Node<'_, '_>, brep: &mut QifExactBrep, capped: &mut bool) {
    for child in node.children().filter(Node::is_element) {
        if brep.curves13.len() >= MAX_PRODUCT_NODES {
            *capped = true;
            break;
        }
        let Some(id) = parse_u64_attr(child, "id") else {
            continue;
        };
        let kind = child.tag_name().name();
        let parsed = match kind {
            "Line" | "Line13" => parse_line13(child),
            "Circle" | "Circle13" | "Arc" | "ArcCircular" | "ArcCircular13" => {
                parse_circle13(child)
            }
            "Ellipse" | "Ellipse13" | "ArcEllipse" | "ArcEllipse13" => parse_ellipse13(child),
            "Nurbs" | "Nurbs13" | "BSplineCurve" | "BsplineCurve" => parse_nurbs13(child),
            other => {
                brep.unsupported_elements
                    .push(format!("Curve13 `{other}` id={id}"));
                Some(QifCurve13::Unsupported {
                    kind: other.to_owned(),
                })
            }
        };
        if let Some(curve) = parsed {
            brep.curves13.insert(id, curve);
        } else {
            brep.invalid_elements
                .push(format!("Curve13 `{kind}` id={id}"));
        }
    }
}

pub(crate) fn parse_curve12_set(node: Node<'_, '_>, brep: &mut QifExactBrep, capped: &mut bool) {
    for child in node.children().filter(Node::is_element) {
        if brep.curves12.len() >= MAX_PRODUCT_NODES {
            *capped = true;
            break;
        }
        let Some(id) = parse_u64_attr(child, "id") else {
            continue;
        };
        let kind = child.tag_name().name();
        let parsed = match kind {
            "Line" | "Line12" => parse_line12(child),
            "Circle" | "Circle12" | "Arc" | "ArcCircular" | "ArcCircular12" => {
                parse_circle12(child)
            }
            "Nurbs" | "Nurbs12" | "BSplineCurve" | "BsplineCurve" => parse_nurbs12(child),
            other => {
                brep.unsupported_elements
                    .push(format!("Curve12 `{other}` id={id}"));
                Some(QifCurve12::Unsupported {
                    kind: other.to_owned(),
                })
            }
        };
        if let Some(curve) = parsed {
            brep.curves12.insert(id, curve);
        } else {
            brep.invalid_elements
                .push(format!("Curve12 `{kind}` id={id}"));
        }
    }
}

pub(crate) fn parse_surface_element(
    child: Node<'_, '_>,
    id: u64,
    brep: &mut QifExactBrep,
    capped: &mut bool,
) {
    if brep.surfaces.len() >= MAX_PRODUCT_NODES {
        *capped = true;
        return;
    }
    let kind = child.tag_name().name();
    let parsed = match kind {
        "Plane" | "Plane23" => parse_plane(child),
        "Cylinder" | "Cylinder23" => parse_cylinder(child),
        "Cone" | "Cone23" => parse_cone(child),
        "Sphere" | "Sphere23" => parse_sphere(child),
        "Torus" | "Torus23" => parse_torus(child),
        "Nurbs" | "Nurbs23" | "BSplineSurface" | "BsplineSurface" => parse_nurbs23(child),
        other => {
            brep.unsupported_elements
                .push(format!("Surface `{other}` id={id}"));
            Some(QifSurface::Unsupported {
                kind: other.to_owned(),
            })
        }
    };
    if let Some(surface) = parsed {
        brep.surfaces.insert(id, surface);
    } else {
        brep.invalid_elements
            .push(format!("Surface `{kind}` id={id}"));
    }
}

pub(crate) fn parse_vertex_set(node: Node<'_, '_>, brep: &mut QifExactBrep, capped: &mut bool) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() != "Vertex" {
            continue;
        }
        if brep.vertices.len() >= MAX_PRODUCT_NODES {
            *capped = true;
            break;
        }
        let Some(id) = parse_u64_attr(child, "id") else {
            continue;
        };
        let point_id = child_node(child, "Point")
            .or_else(|| child_node(child, "PointId"))
            .and_then(parse_id_ref_child);
        let tolerance = child_node(child, "Tolerance")
            .and_then(trimmed_text)
            .and_then(|s| parse_positive_f64(&s));
        brep.vertices.insert(
            id,
            QifVertex {
                id,
                point_id,
                tolerance,
            },
        );
    }
}

pub(crate) fn parse_edge_set(node: Node<'_, '_>, brep: &mut QifExactBrep, capped: &mut bool) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() != "Edge" {
            continue;
        }
        if brep.edges.len() >= MAX_PRODUCT_NODES {
            *capped = true;
            break;
        }
        let Some(id) = parse_u64_attr(child, "id") else {
            continue;
        };
        let curve_id = child_node(child, "Curve")
            .or_else(|| child_node(child, "Curve13"))
            .or_else(|| child_node(child, "CurveId"))
            .and_then(parse_id_ref_child);
        let vertex_beg = child_node(child, "VertexBeg")
            .or_else(|| child_node(child, "StartVertex"))
            .or_else(|| child_node(child, "VertexStart"))
            .and_then(parse_id_ref_child);
        let vertex_end = child_node(child, "VertexEnd")
            .or_else(|| child_node(child, "EndVertex"))
            .and_then(parse_id_ref_child);
        let param_range = parse_param_range(child);
        let tolerance = child_node(child, "Tolerance")
            .and_then(trimmed_text)
            .and_then(|s| parse_positive_f64(&s));
        brep.edges.insert(
            id,
            QifEdge {
                id,
                curve_id,
                vertex_beg,
                vertex_end,
                param_range,
                tolerance,
            },
        );
    }
}

pub(crate) fn parse_loop_set(node: Node<'_, '_>, brep: &mut QifExactBrep, capped: &mut bool) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() != "Loop" {
            continue;
        }
        if brep.loops.len() >= MAX_PRODUCT_NODES {
            *capped = true;
            break;
        }
        let Some(id) = parse_u64_attr(child, "id") else {
            continue;
        };
        let form = child
            .attribute("form")
            .map(|s| s.trim().to_owned())
            .or_else(|| child_node(child, "Form").and_then(trimmed_text));
        let mut coedges = Vec::new();
        let coedge_parent = child_node(child, "CoEdges").unwrap_or(child);
        for ce in coedge_parent.children().filter(Node::is_element) {
            if ce.tag_name().name() != "CoEdge" {
                continue;
            }
            if coedges.len() >= MAX_PRODUCT_NODES {
                *capped = true;
                break;
            }
            let edge_oriented = child_node(ce, "EdgeOriented");
            let edge_id = edge_oriented.and_then(parse_id_ref_child).or_else(|| {
                child_node(ce, "Edge")
                    .or_else(|| child_node(ce, "EdgeId"))
                    .and_then(parse_id_ref_child)
            });
            let Some(edge_id) = edge_id else {
                brep.invalid_elements
                    .push(format!("CoEdge in Loop id={id} missing edge ref"));
                continue;
            };
            let turned = edge_oriented
                .and_then(|eo| eo.attribute("turned"))
                .or_else(|| ce.attribute("turned"))
                .and_then(parse_xml_bool)
                .or_else(|| {
                    edge_oriented
                        .and_then(|eo| child_node(eo, "Turned"))
                        .or_else(|| child_node(ce, "Turned"))
                        .and_then(trimmed_text)
                        .and_then(|s| parse_xml_bool(&s))
                })
                .unwrap_or(false);
            let curve12_id = child_node(ce, "Curve12")
                .or_else(|| child_node(ce, "Curve12Id"))
                .or_else(|| child_node(ce, "Pcurve"))
                .and_then(parse_id_ref_child);
            let param_range = parse_param_range(ce);
            let isoparametric = ce
                .attribute("isoparametric")
                .and_then(parse_xml_bool)
                .or_else(|| {
                    child_node(ce, "Isoparametric")
                        .and_then(trimmed_text)
                        .and_then(|s| parse_xml_bool(&s))
                });
            coedges.push(QifCoedge {
                edge_id,
                turned,
                curve12_id,
                param_range,
                isoparametric,
            });
        }
        brep.loops.insert(id, QifLoop { id, coedges, form });
    }
}

pub(crate) fn parse_face_element(
    child: Node<'_, '_>,
    id: u64,
    brep: &mut QifExactBrep,
    capped: &mut bool,
) {
    if brep.faces.len() >= MAX_PRODUCT_NODES {
        *capped = true;
        return;
    }
    let turned = child
        .attribute("turned")
        .and_then(parse_xml_bool)
        .or_else(|| {
            child_node(child, "Turned")
                .and_then(trimmed_text)
                .and_then(|s| parse_xml_bool(&s))
        })
        .unwrap_or(false);
    let mut face = QifFace {
        id,
        name: None,
        surface_id: None,
        turned,
        loop_ids: Vec::new(),
        outer_loop_id: None,
        tolerance: None,
    };
    for field in child.children().filter(Node::is_element) {
        match field.tag_name().name() {
            "Name" => face.name = trimmed_text(field),
            "Surface" | "SurfaceId" => face.surface_id = parse_id_ref_child(field),
            "LoopIds" => {
                for id_node in field.children().filter(Node::is_element) {
                    if id_node.tag_name().name() != "Id" {
                        continue;
                    }
                    if face.loop_ids.len() >= MAX_PRODUCT_NODES {
                        *capped = true;
                        break;
                    }
                    if let Some(lid) = trimmed_text(id_node).and_then(|s| s.parse::<u64>().ok()) {
                        if id_node
                            .attribute("outer")
                            .and_then(parse_xml_bool)
                            .unwrap_or(false)
                            || id_node
                                .attribute("form")
                                .is_some_and(|f| f.eq_ignore_ascii_case("OUTER"))
                        {
                            face.outer_loop_id = Some(lid);
                        }
                        face.loop_ids.push(lid);
                    }
                }
            }
            "OuterLoop" | "OuterLoopId" => {
                if let Some(lid) = parse_id_ref_child(field) {
                    face.outer_loop_id = Some(lid);
                    if !face.loop_ids.contains(&lid) {
                        face.loop_ids.push(lid);
                    }
                }
            }
            "InnerLoops" | "InnerLoopIds" => {
                collect_id_list(field, &mut face.loop_ids, capped);
            }
            "Tolerance" => {
                face.tolerance = trimmed_text(field).and_then(|s| parse_positive_f64(&s));
            }
            _ => {}
        }
    }
    brep.faces.insert(id, face);
}

pub(crate) fn parse_shell_element(
    child: Node<'_, '_>,
    id: u64,
    face_ids: &[u64],
    brep: &mut QifExactBrep,
    capped: &mut bool,
) {
    if brep.shells.len() >= MAX_PRODUCT_NODES {
        *capped = true;
        return;
    }
    let closed = child
        .attribute("closed")
        .and_then(parse_xml_bool)
        .or_else(|| {
            child_node(child, "Closed")
                .and_then(trimmed_text)
                .and_then(|s| parse_xml_bool(&s))
        });
    brep.shells.insert(
        id,
        QifShell {
            id,
            closed,
            face_ids: face_ids.to_vec(),
        },
    );
}

pub(crate) fn parse_body_element(
    child: Node<'_, '_>,
    id: u64,
    shell_ids: &[u64],
    face_ids: &[u64],
    brep: &mut QifExactBrep,
    capped: &mut bool,
) {
    if brep.bodies.len() >= MAX_PRODUCT_NODES {
        *capped = true;
        return;
    }
    brep.bodies.insert(
        id,
        QifBody {
            id,
            name: child_node(child, "Name").and_then(trimmed_text),
            shell_ids: shell_ids.to_vec(),
            face_ids: face_ids.to_vec(),
        },
    );
}

fn core_node<'a, 'input>(node: Node<'a, 'input>, names: &[&str]) -> Node<'a, 'input> {
    for name in names {
        if let Some(found) = child_node(node, name) {
            return found;
        }
    }
    node
}

fn parse_axis(core: Node<'_, '_>) -> (Option<[f64; 3]>, Option<[f64; 3]>) {
    if let Some(axis_node) = child_node(core, "Axis") {
        let pt = child_vec3(axis_node, &["AxisPoint", "Origin", "Point"]);
        let dir = child_vec3(
            axis_node,
            &["Direction", "AxisVector", "Vector", "ZDirection"],
        );
        if pt.is_some() || dir.is_some() {
            return (pt, dir);
        }
    }
    let pt = child_vec3(core, &["Origin", "Center", "AxisPoint", "Point"]);
    let dir = child_vec3(
        core,
        &["Axis", "AxisVector", "Normal", "ZDirection", "Direction"],
    );
    (pt, dir)
}

fn parse_plane(node: Node<'_, '_>) -> Option<QifSurface> {
    let core = core_node(node, &["PlaneCore", "Plane23Core", "Core"]);
    let origin = child_vec3(core, &["Origin", "Point", "AxisPoint"])?;
    let normal = child_vec3(core, &["Normal", "ZDirection", "Axis", "Direction"])?;
    let u_axis = child_vec3(core, &["UDirection", "XDirection", "RefDirection", "UAxis"]);
    Some(QifSurface::Plane {
        origin,
        normal,
        u_axis,
    })
}

fn parse_cylinder(node: Node<'_, '_>) -> Option<QifSurface> {
    let core = core_node(node, &["CylinderCore", "Cylinder23Core", "Core"]);
    let (origin, axis) = parse_axis(core);
    let origin = origin?;
    let axis = axis?;
    let ref_direction = child_vec3(core, &["XDirection", "RefDirection", "UDirection"]);
    let radius = child_positive_f64(core, &["Radius"])
        .or_else(|| child_positive_f64(core, &["Diameter"]).map(|d| d * 0.5))?;
    Some(QifSurface::Cylinder {
        origin,
        axis,
        ref_direction,
        radius,
    })
}

fn parse_cone(node: Node<'_, '_>) -> Option<QifSurface> {
    let core = core_node(node, &["ConeCore", "Cone23Core", "Core"]);
    let (origin, axis) = parse_axis(core);
    let origin = origin?;
    let axis = axis?;
    let ref_direction = child_vec3(core, &["XDirection", "RefDirection", "UDirection"]);
    let radius = child_finite_f64(core, &["Radius"])
        .or_else(|| child_finite_f64(core, &["Diameter"]).map(|d| d * 0.5))
        .unwrap_or(0.0);
    if radius < 0.0 {
        return None;
    }
    let ratio = child_positive_f64(core, &["Ratio"]).unwrap_or(1.0);
    let angle_node = child_node(core, "HalfAngle").or_else(|| child_node(core, "SemiAngle"));
    let half_angle_raw = angle_node
        .and_then(trimmed_text)
        .and_then(|s| parse_finite_f64(&s))?;
    let half_angle_unit_attr = angle_node.and_then(|n| {
        n.attribute("angularUnit")
            .or_else(|| n.attribute("unit"))
            .map(|s| s.trim().to_owned())
    });
    Some(QifSurface::Cone {
        origin,
        axis,
        ref_direction,
        radius,
        ratio,
        half_angle_raw,
        half_angle_unit_attr,
    })
}

fn parse_sphere(node: Node<'_, '_>) -> Option<QifSurface> {
    let core = core_node(node, &["SphereCore", "Sphere23Core", "Core"]);
    let center = child_vec3(core, &["Center", "Origin", "Point", "AxisPoint"])?;
    let axis = child_vec3(core, &["Axis", "ZDirection", "Normal"]).unwrap_or([0.0, 0.0, 1.0]);
    let ref_direction = child_vec3(core, &["XDirection", "RefDirection", "UDirection"]);
    let radius = child_finite_f64(core, &["Radius"])
        .or_else(|| child_finite_f64(core, &["Diameter"]).map(|d| d * 0.5))?;
    if radius == 0.0 {
        return None;
    }
    Some(QifSurface::Sphere {
        center,
        axis,
        ref_direction,
        radius,
    })
}

fn parse_torus(node: Node<'_, '_>) -> Option<QifSurface> {
    let core = core_node(node, &["TorusCore", "Torus23Core", "Core"]);
    let (center, axis) = parse_axis(core);
    let center = center?;
    let axis = axis?;
    let ref_direction = child_vec3(core, &["XDirection", "RefDirection", "UDirection"]);
    let major_radius = child_positive_f64(core, &["MajorRadius"])?;
    let minor_radius = child_finite_f64(core, &["MinorRadius"])?;
    if minor_radius == 0.0 {
        return None;
    }
    Some(QifSurface::Torus {
        center,
        axis,
        ref_direction,
        major_radius,
        minor_radius,
    })
}

fn parse_nurbs23(node: Node<'_, '_>) -> Option<QifSurface> {
    let core = core_node(node, &["Nurbs23Core", "NurbsCore", "Core"]);
    let u_degree = parse_degree(core, &["DegreeU", "UDegree"], &["OrderU", "UOrder"])?;
    let v_degree = parse_degree(core, &["DegreeV", "VDegree"], &["OrderV", "VOrder"])?;
    let u_knots = parse_knots_with_mult(
        core,
        &["KnotsU", "UKnots"],
        &["KnotMultiplicitiesU", "UKnotMultiplicities"],
    )?;
    let v_knots = parse_knots_with_mult(
        core,
        &["KnotsV", "VKnots"],
        &["KnotMultiplicitiesV", "VKnotMultiplicities"],
    )?;
    let u_periodic = child_bool(core, &["PeriodicU", "UPeriodic", "ClosedU"]).unwrap_or(false);
    let v_periodic = child_bool(core, &["PeriodicV", "VPeriodic", "ClosedV"]).unwrap_or(false);

    let cp_node = find_child_any(core, &["ControlPoints", "CPs", "Poles"])?;
    let (control_points, u_count, v_count) =
        parse_control_point_grid(cp_node, u_degree, v_degree, u_knots.len(), v_knots.len())?;
    let weights = find_child_any(core, &["Weights"])
        .and_then(|w_node| parse_weight_grid(w_node, u_count, v_count));

    Some(QifSurface::Nurbs {
        u_degree,
        v_degree,
        u_knots,
        v_knots,
        control_points,
        weights,
        u_periodic,
        v_periodic,
    })
}

fn parse_line13(node: Node<'_, '_>) -> Option<QifCurve13> {
    let core = core_node(node, &["LineCore", "Line13Core", "Core"]);
    if let (Some(start), Some(end)) = (
        child_vec3(core, &["StartPoint", "PointBeg"]),
        child_vec3(core, &["EndPoint", "PointEnd"]),
    ) {
        let dir = [end[0] - start[0], end[1] - start[1], end[2] - start[2]];
        return Some(QifCurve13::Line {
            origin: start,
            direction: dir,
        });
    }
    let origin = child_vec3(core, &["Origin", "Point", "AxisPoint"])?;
    let direction = child_vec3(core, &["Direction", "Vector", "Axis"])?;
    Some(QifCurve13::Line { origin, direction })
}

fn parse_circle13(node: Node<'_, '_>) -> Option<QifCurve13> {
    let core = core_node(
        node,
        &[
            "CircleCore",
            "Circle13Core",
            "ArcCircularCore",
            "ArcCircular13Core",
            "Core",
        ],
    );
    let (center, axis) = parse_axis(core);
    let center = center?;
    let axis = axis.or_else(|| child_vec3(core, &["Normal", "ZDirection"]))?;
    let ref_direction = child_vec3(core, &["XDirection", "RefDirection", "StartDirection"]);
    let radius = child_positive_f64(core, &["Radius"])
        .or_else(|| child_positive_f64(core, &["Diameter"]).map(|d| d * 0.5))?;
    Some(QifCurve13::Circle {
        center,
        axis,
        ref_direction,
        radius,
    })
}

fn parse_ellipse13(node: Node<'_, '_>) -> Option<QifCurve13> {
    let core = core_node(
        node,
        &["EllipseCore", "Ellipse13Core", "ArcEllipse13Core", "Core"],
    );
    let (center, axis) = parse_axis(core);
    let center = center?;
    let axis = axis.or_else(|| child_vec3(core, &["Normal", "ZDirection"]))?;
    let major_direction = child_vec3(core, &["MajorAxis", "XDirection", "RefDirection"])?;
    let major_radius = child_positive_f64(core, &["MajorRadius"])?;
    let minor_radius = child_positive_f64(core, &["MinorRadius"])?;
    Some(QifCurve13::Ellipse {
        center,
        axis,
        major_direction,
        major_radius,
        minor_radius,
    })
}

fn parse_nurbs13(node: Node<'_, '_>) -> Option<QifCurve13> {
    let core = core_node(node, &["Nurbs13Core", "NurbsCore", "Core"]);
    let degree = parse_degree(core, &["Degree"], &["Order"])?;
    let knots = parse_knots_with_mult(core, &["Knots"], &["KnotMultiplicities"])?;
    let periodic = child_bool(core, &["Periodic", "Closed"]).unwrap_or(false);
    let cp_node = find_child_any(core, &["ControlPoints", "CPs", "Poles"])?;
    let control_points = parse_vec3_points(cp_node)?;
    let weights = find_child_any(core, &["Weights"]).and_then(|w| parse_all_f64(w));
    Some(QifCurve13::Nurbs {
        degree,
        knots,
        control_points,
        weights,
        periodic,
    })
}

fn parse_line12(node: Node<'_, '_>) -> Option<QifCurve12> {
    let core = core_node(node, &["LineCore", "Line12Core", "Core"]);
    if let (Some(start), Some(end)) = (
        child_vec2(core, &["StartPoint", "PointBeg"]),
        child_vec2(core, &["EndPoint", "PointEnd"]),
    ) {
        return Some(QifCurve12::Line {
            origin: start,
            direction: [end[0] - start[0], end[1] - start[1]],
        });
    }
    let origin = child_vec2(core, &["Origin", "Point"])?;
    let direction = child_vec2(core, &["Direction", "Vector"])?;
    Some(QifCurve12::Line { origin, direction })
}

fn parse_circle12(node: Node<'_, '_>) -> Option<QifCurve12> {
    let core = core_node(
        node,
        &[
            "CircleCore",
            "Circle12Core",
            "ArcCircular12Core",
            "ArcCircularCore",
            "Core",
        ],
    );
    let center = child_vec2(core, &["Center", "Origin", "Point"])?;
    let x_axis = child_vec2(core, &["XDirection", "RefDirection"]).unwrap_or([1.0, 0.0]);
    let y_axis = child_vec2(core, &["YDirection"]).unwrap_or([-x_axis[1], x_axis[0]]);
    let radius = child_positive_f64(core, &["Radius"])
        .or_else(|| child_positive_f64(core, &["Diameter"]).map(|d| d * 0.5))?;
    Some(QifCurve12::Circle {
        center,
        x_axis,
        y_axis,
        radius,
    })
}

fn parse_nurbs12(node: Node<'_, '_>) -> Option<QifCurve12> {
    let core = core_node(node, &["Nurbs12Core", "NurbsCore", "Core"]);
    let degree = parse_degree(core, &["Degree"], &["Order"])?;
    let knots = parse_knots_with_mult(core, &["Knots"], &["KnotMultiplicities"])?;
    let periodic = child_bool(core, &["Periodic", "Closed"]).unwrap_or(false);
    let cp_node = find_child_any(core, &["ControlPoints", "CPs", "Poles"])?;
    let control_points = parse_vec2_points(cp_node)?;
    let weights = find_child_any(core, &["Weights"]).and_then(|w| parse_all_f64(w));
    Some(QifCurve12::Nurbs {
        degree,
        knots,
        control_points,
        weights,
        periodic,
    })
}

fn parse_degree(core: Node<'_, '_>, degree_names: &[&str], order_names: &[&str]) -> Option<u32> {
    for name in degree_names {
        if let Some(val) = child_node(core, name)
            .and_then(trimmed_text)
            .and_then(|s| s.parse::<u32>().ok())
        {
            return (val >= 1).then_some(val);
        }
    }
    for name in order_names {
        if let Some(order) = child_node(core, name)
            .and_then(trimmed_text)
            .and_then(|s| s.parse::<u32>().ok())
        {
            return order.checked_sub(1).filter(|&d| d >= 1);
        }
    }
    None
}

fn parse_knots_with_mult(
    core: Node<'_, '_>,
    knot_names: &[&str],
    mult_names: &[&str],
) -> Option<Vec<f64>> {
    let knots = parse_all_f64(find_child_any(core, knot_names)?)?;
    if let Some(mult_node) = find_child_any(core, mult_names) {
        let mults = parse_all_usize(mult_node)?;
        if mults.len() == knots.len() {
            let mut expanded = Vec::new();
            for (knot, mult) in knots.into_iter().zip(mults) {
                for _ in 0..mult {
                    if expanded.len() >= MAX_PRODUCT_NODES {
                        return None;
                    }
                    expanded.push(knot);
                }
            }
            return Some(expanded);
        }
    }
    Some(knots)
}

type ControlPointGrid = (Vec<Vec<[f64; 3]>>, usize, usize);

fn parse_control_point_grid(
    node: Node<'_, '_>,
    u_degree: u32,
    v_degree: u32,
    u_knot_count: usize,
    v_knot_count: usize,
) -> Option<ControlPointGrid> {
    let mut rows: Vec<Vec<[f64; 3]>> = Vec::new();
    for child in node.children().filter(Node::is_element) {
        if matches!(child.tag_name().name(), "Row" | "V" | "U") {
            let row = parse_vec3_points(child)?;
            if !row.is_empty() {
                rows.push(row);
            }
        }
    }
    if let Some(first_row) = rows.first() {
        let u_count = rows.len();
        let v_count = first_row.len();
        if rows.iter().all(|r| r.len() == v_count) {
            return Some((rows, u_count, v_count));
        }
        return None;
    }

    let flat = parse_vec3_points(node)?;
    if flat.is_empty() {
        return None;
    }
    let expected_u = u_knot_count
        .checked_sub(usize::try_from(u_degree).ok()?)?
        .checked_sub(1)?;
    let expected_v = v_knot_count
        .checked_sub(usize::try_from(v_degree).ok()?)?
        .checked_sub(1)?;
    let u_count = parse_u64_attr(node, "countU")
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(expected_u);
    let v_count = parse_u64_attr(node, "countV")
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(expected_v);
    if u_count == 0 || v_count == 0 || u_count.checked_mul(v_count)? != flat.len() {
        return None;
    }
    let mut grid = Vec::new();
    for chunk in flat.chunks(v_count) {
        grid.push(chunk.to_vec());
    }
    Some((grid, u_count, v_count))
}

fn parse_weight_grid(node: Node<'_, '_>, u_count: usize, v_count: usize) -> Option<Vec<Vec<f64>>> {
    let mut rows = Vec::new();
    for child in node.children().filter(Node::is_element) {
        if matches!(child.tag_name().name(), "Row" | "V" | "U") {
            let row = parse_all_f64(child)?;
            if row.len() == v_count {
                rows.push(row);
            } else {
                return None;
            }
        }
    }
    if !rows.is_empty() {
        return (rows.len() == u_count).then_some(rows);
    }
    let flat = parse_all_f64(node)?;
    if flat.len() != u_count.checked_mul(v_count)? {
        return None;
    }
    Some(flat.chunks(v_count).map(<[f64]>::to_vec).collect())
}

fn parse_vec3_points(node: Node<'_, '_>) -> Option<Vec<[f64; 3]>> {
    let mut out = Vec::new();
    let mut had_children = false;
    for child in node.children().filter(Node::is_element) {
        had_children = true;
        if out.len() >= MAX_PRODUCT_NODES {
            return None;
        }
        let pt = child_node(child, "XYZ")
            .and_then(|n| parse_vec3(n.text().unwrap_or("")))
            .or_else(|| parse_vec3(child.text().unwrap_or("")))?;
        out.push(pt);
    }
    if had_children {
        return Some(out);
    }
    let nums = parse_all_f64(node)?;
    let chunks = nums.chunks_exact(3);
    if !chunks.remainder().is_empty() {
        return None;
    }
    for chunk in chunks {
        let &[x, y, z] = chunk else {
            return None;
        };
        out.push([x, y, z]);
    }
    Some(out)
}

fn parse_vec2_points(node: Node<'_, '_>) -> Option<Vec<[f64; 2]>> {
    let mut out = Vec::new();
    let mut had_children = false;
    for child in node.children().filter(Node::is_element) {
        had_children = true;
        if out.len() >= MAX_PRODUCT_NODES {
            return None;
        }
        let pt = child_node(child, "XY")
            .and_then(|n| parse_vec2(n.text().unwrap_or("")))
            .or_else(|| parse_vec2(child.text().unwrap_or("")))?;
        out.push(pt);
    }
    if had_children {
        return Some(out);
    }
    let nums = parse_all_f64(node)?;
    let chunks = nums.chunks_exact(2);
    if !chunks.remainder().is_empty() {
        return None;
    }
    for chunk in chunks {
        let &[x, y] = chunk else {
            return None;
        };
        out.push([x, y]);
    }
    Some(out)
}

fn parse_param_range(node: Node<'_, '_>) -> Option<[f64; 2]> {
    if let Some(range) =
        child_node(node, "ParamRange").or_else(|| child_node(node, "ParameterRange"))
    {
        let vals = parse_f64_list(range.text().unwrap_or(""), 2)?;
        if let [start, end] = vals.as_slice() {
            return Some([*start, *end]);
        }
    }
    let start = child_finite_f64(node, &["StartParam", "ParamBeg", "TMin"])?;
    let end = child_finite_f64(node, &["EndParam", "ParamEnd", "TMax"])?;
    Some([start, end])
}

fn parse_vec2(text: &str) -> Option<[f64; 2]> {
    let values = parse_f64_list(text, 2)?;
    let [x, y] = values.as_slice() else {
        return None;
    };
    Some([*x, *y])
}

fn parse_all_f64(node: Node<'_, '_>) -> Option<Vec<f64>> {
    let mut out = Vec::new();
    let mut had_children = false;
    for child in node.children().filter(Node::is_element) {
        had_children = true;
        if let Some(val) = trimmed_text(child).and_then(|s| parse_finite_f64(&s)) {
            if out.len() >= MAX_PRODUCT_NODES {
                return None;
            }
            out.push(val);
        }
    }
    if had_children {
        return Some(out);
    }
    for tok in node.text().unwrap_or("").split_ascii_whitespace() {
        if out.len() >= MAX_PRODUCT_NODES {
            return None;
        }
        out.push(parse_finite_f64(tok)?);
    }
    Some(out)
}

fn parse_all_usize(node: Node<'_, '_>) -> Option<Vec<usize>> {
    let mut out = Vec::new();
    for tok in node.text().unwrap_or("").split_ascii_whitespace() {
        if out.len() >= MAX_PRODUCT_NODES {
            return None;
        }
        let val = tok.parse::<usize>().ok()?;
        out.push(val);
    }
    Some(out)
}

fn child_node<'a, 'input>(node: Node<'a, 'input>, local: &str) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|c| c.is_element() && c.tag_name().name() == local)
}

fn find_child_any<'a, 'input>(node: Node<'a, 'input>, names: &[&str]) -> Option<Node<'a, 'input>> {
    for name in names {
        if let Some(found) = child_node(node, name) {
            return Some(found);
        }
    }
    None
}

fn child_vec3(node: Node<'_, '_>, names: &[&str]) -> Option<[f64; 3]> {
    let found = find_child_any(node, names)?;
    child_node(found, "XYZ")
        .and_then(|n| parse_vec3(n.text().unwrap_or("")))
        .or_else(|| parse_vec3(found.text().unwrap_or("")))
}

fn child_vec2(node: Node<'_, '_>, names: &[&str]) -> Option<[f64; 2]> {
    let found = find_child_any(node, names)?;
    child_node(found, "XY")
        .and_then(|n| parse_vec2(n.text().unwrap_or("")))
        .or_else(|| parse_vec2(found.text().unwrap_or("")))
}

fn child_finite_f64(node: Node<'_, '_>, names: &[&str]) -> Option<f64> {
    find_child_any(node, names)
        .and_then(trimmed_text)
        .and_then(|s| parse_finite_f64(&s))
}

fn child_positive_f64(node: Node<'_, '_>, names: &[&str]) -> Option<f64> {
    find_child_any(node, names)
        .and_then(trimmed_text)
        .and_then(|s| parse_positive_f64(&s))
}

fn child_bool(node: Node<'_, '_>, names: &[&str]) -> Option<bool> {
    find_child_any(node, names)
        .and_then(trimmed_text)
        .and_then(|s| parse_xml_bool(&s))
}
