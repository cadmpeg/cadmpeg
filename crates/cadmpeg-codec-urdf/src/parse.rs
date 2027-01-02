// SPDX-License-Identifier: Apache-2.0
//! Bounded XML parser for ROS URDF robot models.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use roxmltree::{Document, Node};

use crate::loss::UrdfLossCode;
use crate::math::{self, Pose};

// resource-cap: MAX_NODES = 4
const MAX_NODES: usize = 100_000;
// resource-cap: MAX_LINKS = 4
const MAX_LINKS: usize = 16_384;
// resource-cap: MAX_JOINTS = 4
const MAX_JOINTS: usize = 16_384;
// resource-cap: MAX_MATERIALS = 4
const MAX_MATERIALS: usize = 8_192;
// resource-cap: MAX_GEOMS_PER_LINK = 4
const MAX_GEOMS_PER_LINK: usize = 4_096;
// resource-cap: MAX_WORK_UNITS = 4
const MAX_WORK_UNITS: usize = 200_000;

#[derive(Debug, Clone)]
pub(crate) struct UrdfMaterial {
    pub(crate) rgba: Option<[f64; 4]>,
    pub(crate) has_texture: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct UrdfInertial {
    pub(crate) center: Pose,
    pub(crate) mass: Option<f64>,
    pub(crate) moments: Option<[f64; 3]>,
}

#[derive(Debug, Clone)]
pub(crate) enum UrdfGeometry {
    Box { size: [f64; 3] },
    Cylinder { radius: f64, length: f64 },
    Sphere { radius: f64 },
}

#[derive(Debug, Clone)]
pub(crate) struct UrdfVisual {
    pub(crate) name: Option<String>,
    pub(crate) origin: Pose,
    pub(crate) geometry: UrdfGeometry,
    pub(crate) material_ref: Option<String>,
    pub(crate) inline_rgba: Option<[f64; 4]>,
}

#[derive(Debug, Clone)]
pub(crate) struct UrdfCollision {
    pub(crate) name: Option<String>,
    pub(crate) origin: Pose,
    pub(crate) geometry: UrdfGeometry,
}

#[derive(Debug, Clone)]
pub(crate) struct UrdfLink {
    pub(crate) name: String,
    pub(crate) inertial: Option<UrdfInertial>,
    pub(crate) visuals: Vec<UrdfVisual>,
    pub(crate) collisions: Vec<UrdfCollision>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UrdfJointKind {
    Revolute,
    Continuous,
    Prismatic,
    Fixed,
    Floating,
    Planar,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct UrdfLimit {
    pub(crate) lower: Option<f64>,
    pub(crate) upper: Option<f64>,
    pub(crate) effort: Option<f64>,
    pub(crate) velocity: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct UrdfDynamics {
    pub(crate) damping: f64,
    pub(crate) friction: f64,
}

#[derive(Debug, Clone)]
pub(crate) struct UrdfMimic {
    pub(crate) joint: String,
    pub(crate) multiplier: f64,
    pub(crate) offset: f64,
}

#[derive(Debug, Clone)]
pub(crate) struct UrdfJoint {
    pub(crate) name: String,
    pub(crate) kind: UrdfJointKind,
    pub(crate) parent: String,
    pub(crate) child: String,
    pub(crate) origin: Pose,
    pub(crate) axis: [f64; 3],
    pub(crate) limit: Option<UrdfLimit>,
    pub(crate) dynamics: Option<UrdfDynamics>,
    pub(crate) mimic: Option<UrdfMimic>,
}

#[derive(Debug, Clone)]
pub(crate) struct UrdfModel {
    pub(crate) name: Option<String>,
    pub(crate) materials: BTreeMap<String, UrdfMaterial>,
    pub(crate) links: Vec<UrdfLink>,
    pub(crate) joints: Vec<UrdfJoint>,
    pub(crate) attributes: BTreeMap<NonBlankString, String>,
    pub(crate) losses: Vec<LossNote>,
}

pub(crate) fn parse(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<UrdfModel, CodecError> {
    if !matches!(cadmpeg_core::xml::root_tag(bytes), Some((b"robot", _))) {
        return Err(CodecError::WrongFormat(
            "input is not a model in URDF: its root element is not <robot>".to_owned(),
        ));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed("the URDF model is not UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = ctx.parse_xml(text, "URDF")?;
    let root = doc.root_element();
    if !root.has_tag_name("robot") {
        return Err(CodecError::WrongFormat(
            "input is not a model in URDF: its root element is not <robot>".to_owned(),
        ));
    }

    let mut parser = Parser::new(doc.tree(), root);
    parser.run()?;
    Ok(parser.model)
}

struct Parser<'a> {
    doc: &'a Document<'a>,
    root: Node<'a, 'a>,
    visited_nodes: usize,
    budget: WorkBudget,
    seen_links: BTreeMap<String, usize>,
    model: UrdfModel,
}

impl<'a> Parser<'a> {
    fn new(doc: &'a Document<'a>, root: Node<'a, 'a>) -> Self {
        let name = root.attribute("name").map(str::to_owned);
        Self {
            doc,
            root,
            visited_nodes: 0,
            budget: WorkBudget::new(MAX_WORK_UNITS),
            seen_links: BTreeMap::new(),
            model: UrdfModel {
                name,
                materials: BTreeMap::new(),
                links: Vec::new(),
                joints: Vec::new(),
                attributes: BTreeMap::new(),
                losses: Vec::new(),
            },
        }
    }

    fn tick_node(&mut self) -> Result<(), CodecError> {
        if !self.budget.charge() {
            return Err(CodecError::malformed(format!(
                "URDF model exceeds work budget of {MAX_WORK_UNITS} steps"
            )));
        }
        let next = self
            .visited_nodes
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("URDF XML element count overflowed"))?;
        if next > MAX_NODES {
            return Err(CodecError::malformed(format!(
                "URDF model exceeds maximum element count of {MAX_NODES}"
            )));
        }
        self.visited_nodes = next;
        Ok(())
    }

    fn run(&mut self) -> Result<(), CodecError> {
        self.record_summary_attributes();
        // Pass 1: top-level <material> definitions so links can reference them regardless of order.
        for child in self.root.children().filter(Node::is_element) {
            if child.has_tag_name("material") {
                self.tick_node()?;
                self.parse_top_level_material(child)?;
            }
        }
        // Pass 2: <link>, <joint>, and unsupported top-level elements.
        for child in self.root.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "material" => {}
                "link" => {
                    self.tick_node()?;
                    self.parse_link(child)?;
                }
                "joint" => {
                    self.tick_node()?;
                    self.parse_joint(child)?;
                }
                other => {
                    self.tick_node()?;
                    self.model
                        .losses
                        .push(UrdfLossCode::UnsupportedElement.note(format!(
                            "top-level <{other}> element is not lowered to CADIR"
                        )));
                }
            }
        }
        Ok(())
    }

    fn record_summary_attributes(&mut self) {
        let mut add = |key: String, value: String| {
            if let Some(key) = NonBlankString::new(key) {
                self.model.attributes.insert(key, value);
            }
        };
        if let Some(name) = &self.model.name {
            add("urdf.name".to_owned(), name.clone());
        }
        for tag in ["link", "joint", "visual", "collision", "mesh"] {
            let count = self
                .doc
                .descendants()
                .filter(|node| node.has_tag_name(tag))
                .count();
            add(format!("urdf.{tag}_elements"), count.to_string());
        }
    }

    fn parse_top_level_material(&mut self, node: Node<'a, 'a>) -> Result<(), CodecError> {
        let Some(name) = node
            .attribute("name")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            self.model.losses.push(
                UrdfLossCode::InvalidAttribute
                    .note("top-level <material> is missing a non-empty name attribute"),
            );
            return Ok(());
        };
        if self.model.materials.contains_key(name) {
            self.model
                .losses
                .push(UrdfLossCode::InvalidAttribute.note(format!(
                "duplicate top-level <material name=\"{name}\"> ignored; keeping first definition"
            )));
            return Ok(());
        }
        if self.model.materials.len() >= MAX_MATERIALS {
            return Err(CodecError::malformed(format!(
                "URDF model exceeds maximum material count of {MAX_MATERIALS}"
            )));
        }
        let mat = self.parse_material_body(node, name)?;
        self.model.materials.insert(name.to_owned(), mat);
        Ok(())
    }

    fn parse_material_body(
        &mut self,
        node: Node<'a, 'a>,
        label: &str,
    ) -> Result<UrdfMaterial, CodecError> {
        let mut rgba = None;
        let mut has_texture = false;
        for child in node.children().filter(Node::is_element) {
            self.tick_node()?;
            match child.tag_name().name() {
                "color" => {
                    if let Some(raw) = child.attribute("rgba") {
                        match parse_f64_array::<4>(raw) {
                            Some(parsed) => rgba = Some(parsed),
                            None => self.invalid_attr("color", "rgba", raw),
                        }
                    } else {
                        self.model
                            .losses
                            .push(UrdfLossCode::InvalidAttribute.note(format!(
                                "<material name=\"{label}\"> <color> is missing rgba"
                            )));
                    }
                }
                "texture" => {
                    has_texture = true;
                    let filename = child.attribute("filename").unwrap_or("<unnamed>");
                    self.model.losses.push(
                        UrdfLossCode::ExternalTextureNotRead.note(format!(
                            "material \"{label}\" references external <texture filename=\"{filename}\"/> which is not read"
                        )),
                    );
                }
                other => {
                    self.model
                        .losses
                        .push(UrdfLossCode::UnsupportedElement.note(format!(
                            "<{other}> inside <material name=\"{label}\"> is not lowered to CADIR"
                        )));
                }
            }
        }
        Ok(UrdfMaterial { rgba, has_texture })
    }

    fn parse_link(&mut self, node: Node<'a, 'a>) -> Result<(), CodecError> {
        let Some(name) = node
            .attribute("name")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            self.model.losses.push(
                UrdfLossCode::InvalidAttribute.note("<link> is missing a non-empty name attribute"),
            );
            return Ok(());
        };
        if self.seen_links.contains_key(name) {
            self.model
                .losses
                .push(UrdfLossCode::InvalidGraph.note(format!(
                    "duplicate <link name=\"{name}\"> ignored; keeping first definition"
                )));
            return Ok(());
        }
        if self.model.links.len() >= MAX_LINKS {
            return Err(CodecError::malformed(format!(
                "URDF model exceeds maximum link count of {MAX_LINKS}"
            )));
        }
        let mut link = UrdfLink {
            name: name.to_owned(),
            inertial: None,
            visuals: Vec::new(),
            collisions: Vec::new(),
        };
        let mut geom_count: usize = 0;

        for child in node.children().filter(Node::is_element) {
            self.tick_node()?;
            match child.tag_name().name() {
                "inertial" => {
                    if let Some(inertial) = self.parse_inertial(child, name)? {
                        link.inertial = Some(inertial);
                    }
                }
                "visual" => {
                    let next = geom_count
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("URDF geom count overflowed"))?;
                    if next > MAX_GEOMS_PER_LINK {
                        return Err(CodecError::malformed(format!(
                            "URDF link \"{name}\" exceeds maximum visual/collision count of {MAX_GEOMS_PER_LINK}"
                        )));
                    }
                    geom_count = next;
                    if let Some(visual) = self.parse_visual(child, name)? {
                        link.visuals.push(visual);
                    }
                }
                "collision" => {
                    let next = geom_count
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("URDF geom count overflowed"))?;
                    if next > MAX_GEOMS_PER_LINK {
                        return Err(CodecError::malformed(format!(
                            "URDF link \"{name}\" exceeds maximum visual/collision count of {MAX_GEOMS_PER_LINK}"
                        )));
                    }
                    geom_count = next;
                    if let Some(collision) = self.parse_collision(child, name)? {
                        link.collisions.push(collision);
                    }
                }
                other => {
                    self.model
                        .losses
                        .push(UrdfLossCode::UnsupportedElement.note(format!(
                            "<{other}> inside <link name=\"{name}\"> is not lowered to CADIR"
                        )));
                }
            }
        }

        let idx = self.model.links.len();
        self.seen_links.insert(link.name.clone(), idx);
        self.model.links.push(link);
        Ok(())
    }

    fn parse_origin(&mut self, node: Node<'a, 'a>, owner: &str) -> Pose {
        let pos = match node.attribute("xyz") {
            Some(raw) => match parse_f64_array::<3>(raw) {
                Some(p) => p,
                None => {
                    self.invalid_attr(owner, "xyz", raw);
                    [0.0; 3]
                }
            },
            None => [0.0; 3],
        };
        let quat = match node.attribute("rpy") {
            Some(raw) => match parse_f64_array::<3>(raw).and_then(math::quat_from_rpy) {
                Some(q) => q,
                None => {
                    self.invalid_attr(owner, "rpy", raw);
                    [1.0, 0.0, 0.0, 0.0]
                }
            },
            None => [1.0, 0.0, 0.0, 0.0],
        };
        Pose { pos, quat }
    }

    fn parse_inertial(
        &mut self,
        node: Node<'a, 'a>,
        link_name: &str,
    ) -> Result<Option<UrdfInertial>, CodecError> {
        let mut origin = Pose::default();
        let mut mass = None;
        let mut tensor = None;
        for child in node.children().filter(Node::is_element) {
            self.tick_node()?;
            match child.tag_name().name() {
                "origin" => origin = self.parse_origin(child, "inertial/origin"),
                "mass" => {
                    if let Some(raw) = child.attribute("value") {
                        match parse_f64(raw) {
                            Some(val) if val > 0.0 => mass = Some(val),
                            Some(0.0) => mass = None,
                            _ => self.invalid_attr("inertial/mass", "value", raw),
                        }
                    } else {
                        self.model
                            .losses
                            .push(UrdfLossCode::InvalidAttribute.note(format!(
                                "<link name=\"{link_name}\"> <mass> is missing value"
                            )));
                    }
                }
                "inertia" => {
                    let parsed = [
                        self.parse_required_f64(child, "inertia", "ixx"),
                        self.parse_required_f64(child, "inertia", "ixy"),
                        self.parse_required_f64(child, "inertia", "ixz"),
                        self.parse_required_f64(child, "inertia", "iyy"),
                        self.parse_required_f64(child, "inertia", "iyz"),
                        self.parse_required_f64(child, "inertia", "izz"),
                    ];
                    if let [Some(ixx), Some(ixy), Some(ixz), Some(iyy), Some(iyz), Some(izz)] =
                        parsed
                    {
                        tensor = Some([ixx, ixy, ixz, iyy, iyz, izz]);
                    }
                }
                other => {
                    self.model.losses.push(UrdfLossCode::UnsupportedElement.note(
                        format!("<{other}> inside <inertial> of link \"{link_name}\" is not lowered to CADIR"),
                    ));
                }
            }
        }
        let mut center = origin;
        let mut moments = None;
        if let Some(t) = tensor {
            if let Some((principal, q_axes)) = math::eigen_inertia(t) {
                center = origin.then(&Pose {
                    pos: [0.0; 3],
                    quat: q_axes,
                });
                moments = Some(principal);
            } else {
                self.model
                    .losses
                    .push(UrdfLossCode::InvalidAttribute.note(format!(
                        "<link name=\"{link_name}\"> inertia tensor could not be diagonalized"
                    )));
            }
        }
        if mass.is_none() && moments.is_none() {
            return Ok(None);
        }
        Ok(Some(UrdfInertial {
            center,
            mass,
            moments,
        }))
    }

    fn parse_required_f64(&mut self, node: Node<'a, 'a>, owner: &str, attr: &str) -> Option<f64> {
        let Some(raw) = node.attribute(attr) else {
            self.model.losses.push(
                UrdfLossCode::InvalidAttribute
                    .note(format!("<{owner}> is missing attribute {attr}")),
            );
            return None;
        };
        let parsed = parse_f64(raw);
        if parsed.is_none() {
            self.invalid_attr(owner, attr, raw);
        }
        parsed
    }

    fn parse_visual(
        &mut self,
        node: Node<'a, 'a>,
        link_name: &str,
    ) -> Result<Option<UrdfVisual>, CodecError> {
        let name = node.attribute("name").map(str::to_owned);
        let mut origin = Pose::default();
        let mut geometry = None;
        let mut material_ref = None;
        let mut inline_rgba = None;

        for child in node.children().filter(Node::is_element) {
            self.tick_node()?;
            match child.tag_name().name() {
                "origin" => origin = self.parse_origin(child, "visual/origin"),
                "geometry" => geometry = self.parse_geometry(child, link_name, "visual")?,
                "material" => {
                    let mat_name = child
                        .attribute("name")
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    let label = mat_name.as_deref().unwrap_or(link_name);
                    let body = self.parse_material_body(child, label)?;
                    if let Some(rgba) = body.rgba {
                        inline_rgba = Some(rgba);
                        // Remember inline named materials only if not already registered.
                        if let Some(ref mname) = mat_name {
                            self.model.materials.entry(mname.clone()).or_insert(body);
                            material_ref = Some(mname.clone());
                        }
                    } else if body.has_texture {
                        material_ref = mat_name;
                    } else if let Some(ref mname) = mat_name {
                        material_ref = Some(mname.clone());
                    }
                }
                other => {
                    self.model
                        .losses
                        .push(UrdfLossCode::UnsupportedElement.note(format!(
                        "<{other}> inside <visual> of link \"{link_name}\" is not lowered to CADIR"
                    )));
                }
            }
        }
        let Some(geometry) = geometry else {
            return Ok(None);
        };
        Ok(Some(UrdfVisual {
            name,
            origin,
            geometry,
            material_ref,
            inline_rgba,
        }))
    }

    fn parse_collision(
        &mut self,
        node: Node<'a, 'a>,
        link_name: &str,
    ) -> Result<Option<UrdfCollision>, CodecError> {
        let name = node.attribute("name").map(str::to_owned);
        let mut origin = Pose::default();
        let mut geometry = None;
        for child in node.children().filter(Node::is_element) {
            self.tick_node()?;
            match child.tag_name().name() {
                "origin" => origin = self.parse_origin(child, "collision/origin"),
                "geometry" => geometry = self.parse_geometry(child, link_name, "collision")?,
                other => {
                    self.model.losses.push(UrdfLossCode::UnsupportedElement.note(
                        format!("<{other}> inside <collision> of link \"{link_name}\" is not lowered to CADIR"),
                    ));
                }
            }
        }
        let Some(geometry) = geometry else {
            return Ok(None);
        };
        Ok(Some(UrdfCollision {
            name,
            origin,
            geometry,
        }))
    }

    fn parse_geometry(
        &mut self,
        node: Node<'a, 'a>,
        link_name: &str,
        role: &str,
    ) -> Result<Option<UrdfGeometry>, CodecError> {
        let mut result = None;
        for child in node.children().filter(Node::is_element) {
            self.tick_node()?;
            match child.tag_name().name() {
                "box" => {
                    if let Some(raw) = child.attribute("size") {
                        match parse_f64_array::<3>(raw) {
                            Some(size) if size.iter().all(|v| *v > 0.0) => {
                                result = Some(UrdfGeometry::Box { size });
                            }
                            _ => self.invalid_attr("box", "size", raw),
                        }
                    } else {
                        self.model
                            .losses
                            .push(UrdfLossCode::InvalidAttribute.note(format!(
                                "<{role}> <box> on link \"{link_name}\" is missing size"
                            )));
                    }
                }
                "cylinder" => {
                    let radius = self.parse_positive_f64(child, "cylinder", "radius");
                    let length = self.parse_positive_f64(child, "cylinder", "length");
                    if let (Some(radius), Some(length)) = (radius, length) {
                        result = Some(UrdfGeometry::Cylinder { radius, length });
                    }
                }
                "sphere" => {
                    if let Some(radius) = self.parse_positive_f64(child, "sphere", "radius") {
                        result = Some(UrdfGeometry::Sphere { radius });
                    }
                }
                "mesh" => {
                    let filename = child.attribute("filename").unwrap_or("<unnamed>");
                    let scale = match child.attribute("scale") {
                        Some(raw) => match parse_f64_array::<3>(raw) {
                            Some(s) if s.iter().all(|v| *v > 0.0) => Some(s),
                            _ => {
                                self.invalid_attr("mesh", "scale", raw);
                                None
                            }
                        },
                        None => None,
                    };
                    let scale_note = scale
                        .map(|[x, y, z]| format!(" (scale {x} {y} {z})"))
                        .unwrap_or_default();
                    self.model
                        .losses
                        .push(UrdfLossCode::ExternalMeshNotRead.note(format!(
                            "external <mesh filename=\"{filename}\"/>{scale_note} on link \"{link_name}\" ({role}) was not read"
                        )));
                    result = None;
                }
                other => {
                    self.model.losses.push(UrdfLossCode::UnsupportedElement.note(
                        format!("<{other}> inside <{role}>/<geometry> on link \"{link_name}\" is not lowered to CADIR"),
                    ));
                }
            }
        }
        Ok(result)
    }

    fn parse_positive_f64(&mut self, node: Node<'a, 'a>, owner: &str, attr: &str) -> Option<f64> {
        let Some(raw) = node.attribute(attr) else {
            self.model.losses.push(
                UrdfLossCode::InvalidAttribute
                    .note(format!("<{owner}> is missing attribute {attr}")),
            );
            return None;
        };
        match parse_f64(raw) {
            Some(v) if v > 0.0 => Some(v),
            _ => {
                self.invalid_attr(owner, attr, raw);
                None
            }
        }
    }

    fn parse_joint(&mut self, node: Node<'a, 'a>) -> Result<(), CodecError> {
        let Some(name) = node
            .attribute("name")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            self.model.losses.push(
                UrdfLossCode::InvalidAttribute
                    .note("<joint> is missing a non-empty name attribute"),
            );
            return Ok(());
        };
        let Some(raw_type) = node.attribute("type") else {
            self.model.losses.push(
                UrdfLossCode::InvalidAttribute
                    .note(format!("<joint name=\"{name}\"> is missing type attribute")),
            );
            return Ok(());
        };
        let kind = match raw_type {
            "revolute" => UrdfJointKind::Revolute,
            "continuous" => UrdfJointKind::Continuous,
            "prismatic" => UrdfJointKind::Prismatic,
            "fixed" => UrdfJointKind::Fixed,
            "floating" => UrdfJointKind::Floating,
            "planar" => UrdfJointKind::Planar,
            other => {
                self.invalid_attr("joint", "type", other);
                return Ok(());
            }
        };
        if self.model.joints.len() >= MAX_JOINTS {
            return Err(CodecError::malformed(format!(
                "URDF model exceeds maximum joint count of {MAX_JOINTS}"
            )));
        }

        let mut parent = None;
        let mut child_link = None;
        let mut origin = Pose::default();
        // Per ROS URDF XML specification, default joint axis is (1, 0, 0).
        let mut axis = [1.0, 0.0, 0.0];
        let mut limit = None;
        let mut dynamics = None;
        let mut mimic = None;

        for child in node.children().filter(Node::is_element) {
            self.tick_node()?;
            match child.tag_name().name() {
                "parent" => {
                    parent = child
                        .attribute("link")
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    if parent.is_none() {
                        self.model
                            .losses
                            .push(UrdfLossCode::InvalidGraph.note(format!(
                            "<joint name=\"{name}\"> <parent> is missing a non-empty link attribute"
                        )));
                    }
                }
                "child" => {
                    child_link = child
                        .attribute("link")
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    if child_link.is_none() {
                        self.model
                            .losses
                            .push(UrdfLossCode::InvalidGraph.note(format!(
                            "<joint name=\"{name}\"> <child> is missing a non-empty link attribute"
                        )));
                    }
                }
                "origin" => origin = self.parse_origin(child, "joint/origin"),
                "axis" => {
                    if let Some(raw) = child.attribute("xyz") {
                        match parse_f64_array::<3>(raw).and_then(math::vec_normalize) {
                            Some(unit) => axis = unit,
                            None => self.invalid_attr("joint/axis", "xyz", raw),
                        }
                    }
                }
                "limit" => {
                    let lower = self.parse_optional_f64(child, "joint/limit", "lower");
                    let upper = self.parse_optional_f64(child, "joint/limit", "upper");
                    let effort = self.parse_optional_f64(child, "joint/limit", "effort");
                    let velocity = self.parse_optional_f64(child, "joint/limit", "velocity");
                    if let (Some(lo), Some(hi)) = (lower, upper) {
                        if lo > hi {
                            self.model.losses.push(UrdfLossCode::InvalidAttribute.note(format!(
                                "<joint name=\"{name}\"> has inverted limits lower={lo} > upper={hi}"
                            )));
                            limit = Some(UrdfLimit {
                                lower: None,
                                upper: None,
                                effort,
                                velocity,
                            });
                            continue;
                        }
                    }
                    limit = Some(UrdfLimit {
                        lower,
                        upper,
                        effort,
                        velocity,
                    });
                }
                "dynamics" => {
                    let damping = self
                        .parse_optional_f64(child, "joint/dynamics", "damping")
                        .unwrap_or(0.0);
                    let friction = self
                        .parse_optional_f64(child, "joint/dynamics", "friction")
                        .unwrap_or(0.0);
                    dynamics = Some(UrdfDynamics { damping, friction });
                }
                "mimic" => {
                    let target = child
                        .attribute("joint")
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    let multiplier = self
                        .parse_optional_f64(child, "joint/mimic", "multiplier")
                        .unwrap_or(1.0);
                    let offset = self
                        .parse_optional_f64(child, "joint/mimic", "offset")
                        .unwrap_or(0.0);
                    if let Some(target_joint) = target {
                        mimic = Some(UrdfMimic {
                            joint: target_joint,
                            multiplier,
                            offset,
                        });
                    } else {
                        self.model
                            .losses
                            .push(UrdfLossCode::InvalidAttribute.note(format!(
                            "<joint name=\"{name}\"> <mimic> is missing a non-empty joint attribute"
                        )));
                    }
                }
                other => {
                    self.model
                        .losses
                        .push(UrdfLossCode::UnsupportedElement.note(format!(
                            "<{other}> inside <joint name=\"{name}\"> is not lowered to CADIR"
                        )));
                }
            }
        }

        let (Some(parent), Some(child)) = (parent, child_link) else {
            self.model
                .losses
                .push(UrdfLossCode::InvalidGraph.note(format!(
                    "<joint name=\"{name}\"> skipped because <parent> or <child> link is missing"
                )));
            return Ok(());
        };

        self.model.joints.push(UrdfJoint {
            name: name.to_owned(),
            kind,
            parent,
            child,
            origin,
            axis,
            limit,
            dynamics,
            mimic,
        });
        Ok(())
    }

    fn parse_optional_f64(&mut self, node: Node<'a, 'a>, owner: &str, attr: &str) -> Option<f64> {
        let raw = node.attribute(attr)?;
        let parsed = parse_f64(raw);
        if parsed.is_none() {
            self.invalid_attr(owner, attr, raw);
        }
        parsed
    }

    fn invalid_attr(&mut self, tag: &str, attr: &str, raw: &str) {
        self.model
            .losses
            .push(UrdfLossCode::InvalidAttribute.note(format!("invalid {tag} {attr}=\"{raw}\"")));
    }
}

fn parse_f64(raw: &str) -> Option<f64> {
    let val = raw.trim().parse::<f64>().ok()?;
    val.is_finite().then_some(val)
}

fn parse_f64_array<const N: usize>(raw: &str) -> Option<[f64; N]> {
    let mut out = [0.0; N];
    let mut iter = raw.split_ascii_whitespace();
    for slot in &mut out {
        *slot = parse_f64(iter.next()?)?;
    }
    if iter.next().is_some() {
        return None;
    }
    Some(out)
}
