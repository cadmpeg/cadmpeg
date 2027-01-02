// SPDX-License-Identifier: Apache-2.0
//! Bounded XML parser for `MuJoCo` MJCF models with `<compiler>`, `<default>`
//! class inheritance, `<asset>` resources, `<worldbody>`, `<equality>`,
//! `<actuator>`, and `<keyframe>`.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use roxmltree::{Document, Node};

use crate::loss::MjcfLossCode;
use crate::math::{self, Pose};

// resource-cap: MAX_DEPTH = 4
const MAX_DEPTH: usize = 512;
// resource-cap: MAX_NODES = 4
const MAX_NODES: usize = 100_000;
// resource-cap: MAX_MESH_VERTICES = 4
const MAX_MESH_VERTICES: usize = 500_000;
// resource-cap: MAX_MESH_FACES = 4
const MAX_MESH_FACES: usize = 1_000_000;
// resource-cap: MAX_DEFAULT_CLASSES = 4
const MAX_DEFAULT_CLASSES: usize = 4_096;
/// Tolerance below which higher-order `polycoef` terms are treated as zero.
const NON_LINEAR_COEF_TOL: f64 = 1e-12;
/// Default `fovy` (degrees) for `MuJoCo` cameras.
const DEFAULT_CAMERA_FOVY_DEG: f64 = 45.0;
/// Default `inertiagrouprange` lower and upper bounds in `MuJoCo`.
const DEFAULT_INERTIA_GROUP_RANGE: [u8; 2] = [0, 5];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InertiaFromGeom {
    Auto,
    True,
    False,
}

#[derive(Debug, Clone)]
pub(crate) struct CompilerSettings {
    pub(crate) angle_in_degrees: bool,
    pub(crate) eulerseq: String,
    pub(crate) global_coords: bool,
    pub(crate) autolimits: bool,
    pub(crate) inertiafromgeom: InertiaFromGeom,
    pub(crate) inertiagrouprange: [u8; 2],
}

impl Default for CompilerSettings {
    fn default() -> Self {
        Self {
            angle_in_degrees: true,
            eulerseq: "xyz".to_owned(),
            global_coords: false,
            autolimits: true,
            inertiafromgeom: InertiaFromGeom::Auto,
            inertiagrouprange: DEFAULT_INERTIA_GROUP_RANGE,
        }
    }
}

impl CompilerSettings {
    fn angle_to_radians(&self, value: f64) -> f64 {
        if self.angle_in_degrees {
            value.to_radians()
        } else {
            value
        }
    }
}

#[derive(Debug, Clone, Default)]
struct ClassDefaults {
    geom: BTreeMap<String, String>,
    joint: BTreeMap<String, String>,
    site: BTreeMap<String, String>,
    camera: BTreeMap<String, String>,
    material: BTreeMap<String, String>,
    mesh: BTreeMap<String, String>,
    tendon: BTreeMap<String, String>,
    equality: BTreeMap<String, String>,
    general: BTreeMap<String, String>,
    motor: BTreeMap<String, String>,
    position: BTreeMap<String, String>,
    velocity: BTreeMap<String, String>,
}

impl ClassDefaults {
    fn table(&self, tag: &str) -> Option<&BTreeMap<String, String>> {
        match tag {
            "geom" => Some(&self.geom),
            "joint" => Some(&self.joint),
            "site" => Some(&self.site),
            "camera" => Some(&self.camera),
            "material" => Some(&self.material),
            "mesh" => Some(&self.mesh),
            "tendon" => Some(&self.tendon),
            "general" => Some(&self.general),
            "motor" => Some(&self.motor),
            "position" => Some(&self.position),
            "velocity" => Some(&self.velocity),
            _ => None,
        }
    }

    fn table_mut(&mut self, tag: &str) -> Option<&mut BTreeMap<String, String>> {
        match tag {
            "geom" => Some(&mut self.geom),
            "joint" => Some(&mut self.joint),
            "site" => Some(&mut self.site),
            "camera" => Some(&mut self.camera),
            "material" => Some(&mut self.material),
            "mesh" => Some(&mut self.mesh),
            "tendon" => Some(&mut self.tendon),
            "general" => Some(&mut self.general),
            "motor" => Some(&mut self.motor),
            "position" => Some(&mut self.position),
            "velocity" => Some(&mut self.velocity),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct MjcfMaterial {
    pub(crate) rgba: Option<[f64; 4]>,
    pub(crate) specular: Option<f64>,
    pub(crate) shininess: Option<f64>,
    pub(crate) reflectance: Option<f64>,
    pub(crate) emission: Option<f64>,
}

#[derive(Debug, Clone)]
pub(crate) struct MjcfMesh {
    pub(crate) vertices: Vec<[f64; 3]>,
    pub(crate) faces: Vec<[u32; 3]>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MjcfInertial {
    pub(crate) center: Pose,
    pub(crate) mass: f64,
    pub(crate) moments: [f64; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MjcfJointKind {
    Hinge,
    Slide,
    Ball,
    Free,
}

#[derive(Debug, Clone)]
pub(crate) struct MjcfJoint {
    pub(crate) name: Option<String>,
    pub(crate) kind: MjcfJointKind,
    pub(crate) pos: [f64; 3],
    pub(crate) axis: [f64; 3],
    pub(crate) limited: bool,
    pub(crate) range: Option<[f64; 2]>,
    pub(crate) ref_val: f64,
    pub(crate) damping: f64,
    pub(crate) stiffness: f64,
    pub(crate) armature: f64,
    pub(crate) frictionloss: f64,
    pub(crate) springref: f64,
}

#[derive(Debug, Clone)]
pub(crate) enum MjcfGeomShape {
    Box { half_extents: [f64; 3] },
    Sphere { radius: f64 },
    Capsule { radius: f64, half_length: f64 },
    Cylinder { radius: f64, half_length: f64 },
    Ellipsoid { radii: [f64; 3] },
    Plane { half_extents: [f64; 2] },
    Mesh { name: String },
}

#[derive(Debug, Clone)]
pub(crate) struct MjcfGeom {
    pub(crate) name: Option<String>,
    pub(crate) shape: MjcfGeomShape,
    pub(crate) pose: Pose,
    pub(crate) fromto: Option<[f64; 6]>,
    pub(crate) material: Option<String>,
    pub(crate) rgba: Option<[f64; 4]>,
    pub(crate) group: u8,
    pub(crate) contype: u32,
    pub(crate) conaffinity: u32,
    pub(crate) friction: Option<f64>,
    pub(crate) mass: Option<f64>,
    pub(crate) density: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MjcfCameraMode {
    Fixed,
    Track,
    TrackCom,
    TargetBody,
    TargetBodyCom,
}

#[derive(Debug, Clone)]
pub(crate) struct MjcfCamera {
    pub(crate) name: Option<String>,
    pub(crate) world_pose: Pose,
    pub(crate) fovy_deg: f64,
    pub(crate) mode: MjcfCameraMode,
    pub(crate) target: Option<String>,
    pub(crate) orthographic: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct MjcfSite {
    pub(crate) name: Option<String>,
    pub(crate) owner_body: Option<usize>,
    pub(crate) world_pose: Pose,
    pub(crate) site_type: String,
    pub(crate) size: Vec<f64>,
    pub(crate) rgba: Option<[f64; 4]>,
    pub(crate) material: Option<String>,
    pub(crate) group: u8,
}

#[derive(Debug, Clone)]
pub(crate) struct MjcfBody {
    pub(crate) name: Option<String>,
    pub(crate) parent: Option<usize>,
    pub(crate) world_pose: Pose,
    pub(crate) inertial: Option<MjcfInertial>,
    pub(crate) joints: Vec<MjcfJoint>,
    pub(crate) geoms: Vec<MjcfGeom>,
}

#[derive(Debug, Clone)]
pub(crate) enum MjcfEquality {
    Joint {
        joint1: String,
        joint2: String,
        polycoef: [f64; 5],
    },
    Weld {
        name: Option<String>,
        body1: String,
        body2: String,
        relpose: Option<Pose>,
        anchor: Option<[f64; 3]>,
        active: bool,
    },
    Connect {
        name: Option<String>,
        body1: String,
        body2: String,
        anchor: [f64; 3],
        active: bool,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct MjcfTendonJoint {
    pub(crate) joint: String,
    pub(crate) coef: f64,
}

#[derive(Debug, Clone)]
pub(crate) struct MjcfFixedTendon {
    pub(crate) name: Option<String>,
    pub(crate) joints: Vec<MjcfTendonJoint>,
    pub(crate) range: Option<[f64; 2]>,
    pub(crate) stiffness: Option<f64>,
    pub(crate) damping: Option<f64>,
}

#[derive(Debug, Clone)]
pub(crate) struct MjcfContactExclude {
    pub(crate) name: Option<String>,
    pub(crate) body1: String,
    pub(crate) body2: String,
}

#[derive(Debug, Clone)]
pub(crate) struct MjcfContactPair {
    pub(crate) geom1: String,
    pub(crate) geom2: String,
    pub(crate) extras: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub(crate) struct MjcfSensor {
    pub(crate) kind: String,
    pub(crate) name: Option<String>,
    pub(crate) attrs: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MjcfActuatorKind {
    General,
    Position,
    Velocity,
    Motor,
}

#[derive(Debug, Clone)]
pub(crate) struct MjcfActuator {
    pub(crate) kind: MjcfActuatorKind,
    pub(crate) joint: String,
    pub(crate) gainprm0: Option<f64>,
    pub(crate) biastype: String,
    pub(crate) biasprm: [f64; 3],
    pub(crate) kp: Option<f64>,
    pub(crate) kv: Option<f64>,
    pub(crate) gear: Option<f64>,
    pub(crate) forcerange: Option<[f64; 2]>,
    pub(crate) ctrlrange: Option<[f64; 2]>,
    pub(crate) initial_ctrl: Option<f64>,
}

#[derive(Debug, Clone)]
pub(crate) struct MjcfModel {
    pub(crate) name: Option<String>,
    pub(crate) gravity: [f64; 3],
    pub(crate) compiler: CompilerSettings,
    pub(crate) materials: BTreeMap<String, MjcfMaterial>,
    pub(crate) meshes: BTreeMap<String, MjcfMesh>,
    pub(crate) fixed_geoms: Vec<MjcfGeom>,
    pub(crate) bodies: Vec<MjcfBody>,
    pub(crate) cameras: Vec<MjcfCamera>,
    pub(crate) sites: Vec<MjcfSite>,
    pub(crate) equalities: Vec<MjcfEquality>,
    pub(crate) fixed_tendons: Vec<MjcfFixedTendon>,
    pub(crate) contact_excludes: Vec<MjcfContactExclude>,
    pub(crate) contact_pairs: Vec<MjcfContactPair>,
    pub(crate) sensors: Vec<MjcfSensor>,
    pub(crate) actuators: Vec<MjcfActuator>,
    pub(crate) attributes: BTreeMap<NonBlankString, String>,
    pub(crate) losses: Vec<LossNote>,
}

pub(crate) fn parse(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<MjcfModel, CodecError> {
    if !matches!(cadmpeg_core::xml::root_tag(bytes), Some((b"mujoco", _))) {
        return Err(CodecError::WrongFormat(
            "input is not a model in MJCF: its root element is not <mujoco>".to_owned(),
        ));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::malformed("the MJCF model is not UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = ctx.parse_xml(text, "MJCF")?;
    let root = doc.root_element();
    if !root.has_tag_name("mujoco") {
        return Err(CodecError::WrongFormat(
            "input is not a model in MJCF: its root element is not <mujoco>".to_owned(),
        ));
    }

    let mut parser = Parser::new(doc.tree(), root);
    parser.run()?;
    Ok(parser.model)
}

struct BodyFrame<'a> {
    body_idx: usize,
    world_pose: Pose,
    body_class: &'a str,
    next_depth: usize,
    children: roxmltree::Children<'a, 'a>,
}

struct Parser<'a> {
    doc: &'a Document<'a>,
    root: Node<'a, 'a>,
    defaults: BTreeMap<String, ClassDefaults>,
    visited_nodes: usize,
    model: MjcfModel,
}

impl<'a> Parser<'a> {
    fn new(doc: &'a Document<'a>, root: Node<'a, 'a>) -> Self {
        let mut defaults = BTreeMap::new();
        defaults.insert(String::new(), ClassDefaults::default());
        let name = root.attribute("model").map(str::to_owned);
        Self {
            doc,
            root,
            defaults,
            visited_nodes: 0,
            model: MjcfModel {
                name,
                gravity: [0.0, 0.0, -9.81],
                compiler: CompilerSettings::default(),
                materials: BTreeMap::new(),
                meshes: BTreeMap::new(),
                fixed_geoms: Vec::new(),
                bodies: Vec::new(),
                cameras: Vec::new(),
                sites: Vec::new(),
                equalities: Vec::new(),
                fixed_tendons: Vec::new(),
                contact_excludes: Vec::new(),
                contact_pairs: Vec::new(),
                sensors: Vec::new(),
                actuators: Vec::new(),
                attributes: BTreeMap::new(),
                losses: Vec::new(),
            },
        }
    }

    fn tick_node(&mut self) -> Result<(), CodecError> {
        let Some(next) = self.visited_nodes.checked_add(1) else {
            return Err(CodecError::malformed("MJCF XML element count overflowed"));
        };
        if next > MAX_NODES {
            return Err(CodecError::malformed(format!(
                "MJCF model exceeds maximum element count of {MAX_NODES}"
            )));
        }
        self.visited_nodes = next;
        Ok(())
    }

    fn run(&mut self) -> Result<(), CodecError> {
        self.record_summary_attributes();
        // Pass 1: compiler, option, default classes, and external includes.
        for child in self.root.children().filter(Node::is_element) {
            self.tick_node()?;
            match child.tag_name().name() {
                "compiler" => self.parse_compiler(child),
                "option" => self.parse_option(child),
                "default" => {
                    let base = ClassDefaults::default();
                    self.parse_default(child, &base, 0)?;
                }
                "include" => {
                    let file = child.attribute("file").unwrap_or("<unnamed>");
                    self.model.losses.push(
                        MjcfLossCode::IncludeNotFollowed
                            .note(format!("external <include file=\"{file}\"/> was not read")),
                    );
                }
                _ => {}
            }
        }
        // Pass 2: assets (depend on compiler and defaults).
        for child in self.root.children().filter(Node::is_element) {
            if child.has_tag_name("asset") {
                self.parse_asset(child)?;
            }
        }
        // Pass 3: worldbody (depends on compiler, defaults, assets).
        for child in self.root.children().filter(Node::is_element) {
            if child.has_tag_name("worldbody") {
                self.parse_worldbody(child)?;
            }
        }
        // Pass 4: keyframe controls.
        let initial_ctrl = self.parse_initial_keyframe();
        // Pass 5: equalities, actuators, contact, tendon, sensor sections.
        for child in self.root.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "equality" => self.parse_equality(child)?,
                "actuator" => self.parse_actuator_section(child, &initial_ctrl)?,
                "contact" => self.parse_contact(child)?,
                "tendon" => self.parse_tendon(child)?,
                "sensor" => self.parse_sensor(child)?,
                _ => {}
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
            add("mjcf.model".to_owned(), name.clone());
        }
        for tag in ["body", "joint", "geom", "mesh", "actuator"] {
            let count = self
                .doc
                .descendants()
                .filter(|node| node.has_tag_name(tag))
                .count();
            add(format!("mjcf.{tag}_elements"), count.to_string());
        }
    }

    fn parse_compiler(&mut self, node: Node<'a, 'a>) {
        if let Some(angle) = node.attribute("angle") {
            match angle {
                "degree" => self.model.compiler.angle_in_degrees = true,
                "radian" => self.model.compiler.angle_in_degrees = false,
                other => self.invalid_attr("compiler", "angle", other),
            }
        }
        if let Some(seq) = node.attribute("eulerseq") {
            if seq.len() == 3 && math::quat_from_euler([0.0; 3], seq).is_some() {
                seq.clone_into(&mut self.model.compiler.eulerseq);
            } else {
                self.invalid_attr("compiler", "eulerseq", seq);
            }
        }
        if let Some(coord) = node.attribute("coordinate") {
            match coord {
                "local" => self.model.compiler.global_coords = false,
                "global" => self.model.compiler.global_coords = true,
                other => self.invalid_attr("compiler", "coordinate", other),
            }
        }
        if let Some(auto) = node.attribute("autolimits") {
            if let Some(flag) = parse_bool(auto) {
                self.model.compiler.autolimits = flag;
            } else {
                self.invalid_attr("compiler", "autolimits", auto);
            }
        }
        if let Some(ifg) = node.attribute("inertiafromgeom") {
            match ifg {
                "auto" => self.model.compiler.inertiafromgeom = InertiaFromGeom::Auto,
                "true" => self.model.compiler.inertiafromgeom = InertiaFromGeom::True,
                "false" => self.model.compiler.inertiafromgeom = InertiaFromGeom::False,
                other => self.invalid_attr("compiler", "inertiafromgeom", other),
            }
        }
        if let Some(range) = node.attribute("inertiagrouprange") {
            let nums: Vec<u8> = range
                .split_ascii_whitespace()
                .filter_map(|t| t.parse::<u8>().ok())
                .collect();
            if let [lo, hi] = nums.as_slice() {
                if lo <= hi {
                    self.model.compiler.inertiagrouprange = [*lo, *hi];
                } else {
                    self.invalid_attr("compiler", "inertiagrouprange", range);
                }
            } else {
                self.invalid_attr("compiler", "inertiagrouprange", range);
            }
        }
    }

    fn parse_option(&mut self, node: Node<'a, 'a>) {
        if let Some(raw) = node.attribute("gravity") {
            if let Some(g) = parse_f64_array::<3>(raw) {
                self.model.gravity = g;
            } else {
                self.invalid_attr("option", "gravity", raw);
            }
        }
    }

    fn parse_default(
        &mut self,
        node: Node<'a, 'a>,
        parent: &ClassDefaults,
        depth: usize,
    ) -> Result<(), CodecError> {
        if depth > MAX_DEPTH {
            return Err(CodecError::malformed(format!(
                "MJCF <default> nesting exceeds maximum depth of {MAX_DEPTH}"
            )));
        }
        let mut current = parent.clone();
        for child in node.children().filter(Node::is_element) {
            self.tick_node()?;
            let tag = child.tag_name().name();
            if tag == "default" {
                continue;
            }
            if tag == "equality" {
                // In MuJoCo XML, <equality> defaults hold attributes for equality constraints.
                for attr in child.attributes() {
                    current
                        .equality
                        .insert(attr.name().to_owned(), attr.value().to_owned());
                }
            } else if let Some(table) = current.table_mut(tag) {
                for attr in child.attributes() {
                    table.insert(attr.name().to_owned(), attr.value().to_owned());
                }
            }
        }
        let class_name = node.attribute("class").unwrap_or("").to_owned();
        if !self.defaults.contains_key(&class_name) && self.defaults.len() >= MAX_DEFAULT_CLASSES {
            return Err(CodecError::malformed(format!(
                "MJCF model exceeds maximum default class count of {MAX_DEFAULT_CLASSES}"
            )));
        }
        self.defaults.insert(class_name, current.clone());
        let next_depth = depth
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("MJCF default depth overflowed"))?;
        for child in node.children().filter(Node::is_element) {
            if child.has_tag_name("default") {
                self.parse_default(child, &current, next_depth)?;
            }
        }
        Ok(())
    }

    fn resolve_attrs(
        &self,
        node: Node<'a, 'a>,
        tag: &str,
        inherited_class: &str,
    ) -> BTreeMap<String, String> {
        let mut merged = BTreeMap::new();
        let class = node.attribute("class").unwrap_or(inherited_class);
        if let Some(root_def) = self.defaults.get("").and_then(|d| d.table(tag)) {
            for (k, v) in root_def {
                merged.insert(k.clone(), v.clone());
            }
        }
        if !class.is_empty() {
            if let Some(cls_def) = self.defaults.get(class).and_then(|d| d.table(tag)) {
                for (k, v) in cls_def {
                    merged.insert(k.clone(), v.clone());
                }
            }
        }
        for attr in node.attributes() {
            if attr.name() != "class" {
                merged.insert(attr.name().to_owned(), attr.value().to_owned());
            }
        }
        merged
    }

    fn resolve_equality_attrs(&self, node: Node<'a, 'a>) -> BTreeMap<String, String> {
        let mut merged = BTreeMap::new();
        let class = node.attribute("class").unwrap_or("");
        if let Some(root_def) = self.defaults.get("") {
            for (k, v) in &root_def.equality {
                merged.insert(k.clone(), v.clone());
            }
        }
        if !class.is_empty() {
            if let Some(cls_def) = self.defaults.get(class) {
                for (k, v) in &cls_def.equality {
                    merged.insert(k.clone(), v.clone());
                }
            }
        }
        for attr in node.attributes() {
            if attr.name() != "class" {
                merged.insert(attr.name().to_owned(), attr.value().to_owned());
            }
        }
        merged
    }

    fn parse_asset(&mut self, asset: Node<'a, 'a>) -> Result<(), CodecError> {
        for child in asset.children().filter(Node::is_element) {
            self.tick_node()?;
            match child.tag_name().name() {
                "material" => self.parse_material(child),
                "mesh" => self.parse_mesh(child),
                "include" => {
                    let file = child.attribute("file").unwrap_or("<unnamed>");
                    self.model.losses.push(
                        MjcfLossCode::IncludeNotFollowed
                            .note(format!("external <include file=\"{file}\"/> was not read")),
                    );
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn parse_material(&mut self, node: Node<'a, 'a>) {
        let attrs = self.resolve_attrs(node, "material", "");
        let Some(name) = attrs.get("name").cloned() else {
            return;
        };
        let rgba = attrs.get("rgba").and_then(|raw| {
            let parsed = parse_f64_array::<4>(raw);
            if parsed.is_none() {
                self.invalid_attr("material", "rgba", raw);
            }
            parsed
        });
        let specular = attrs.get("specular").and_then(|raw| parse_f64(raw));
        let shininess = attrs.get("shininess").and_then(|raw| parse_f64(raw));
        let reflectance = attrs.get("reflectance").and_then(|raw| parse_f64(raw));
        let emission = attrs.get("emission").and_then(|raw| parse_f64(raw));
        self.model.materials.insert(
            name,
            MjcfMaterial {
                rgba,
                specular,
                shininess,
                reflectance,
                emission,
            },
        );
    }

    fn parse_mesh(&mut self, node: Node<'a, 'a>) {
        let attrs = self.resolve_attrs(node, "mesh", "");
        let scale = attrs
            .get("scale")
            .and_then(|raw| parse_f64_array::<3>(raw))
            .unwrap_or([1.0, 1.0, 1.0]);
        let name = attrs
            .get("name")
            .cloned()
            .or_else(|| attrs.get("file").cloned())
            .unwrap_or_else(|| format!("mesh_{}", self.model.meshes.len()));

        let external_file = attrs.get("file").cloned();
        let raw_vertices = attrs.get("vertex").map(String::as_str);
        let raw_faces = attrs.get("face").map(String::as_str);

        if external_file.is_some() && raw_vertices.is_none() {
            let file = external_file.as_deref().unwrap_or("<unnamed>");
            self.model
                .losses
                .push(MjcfLossCode::ExternalMeshNotRead.note(format!(
                    "external <mesh name=\"{name}\" file=\"{file}\"/> was not read"
                )));
            self.model.meshes.insert(
                name,
                MjcfMesh {
                    vertices: Vec::new(),
                    faces: Vec::new(),
                },
            );
            return;
        }

        let mut vertices = Vec::new();
        if let Some(raw) = raw_vertices {
            let nums = parse_f64_vec(raw);
            if !nums.len().is_multiple_of(3) {
                self.invalid_attr("mesh", "vertex", raw);
            }
            let tri_count = nums.len() / 3;
            if tri_count > MAX_MESH_VERTICES {
                self.model
                    .losses
                    .push(MjcfLossCode::UnsupportedGeom.note(format!(
                        "MJCF mesh \"{name}\" exceeds maximum vertex count of {MAX_MESH_VERTICES}"
                    )));
                return;
            }
            let [sx, sy, sz] = scale;
            for chunk in nums.chunks_exact(3) {
                if let &[x, y, z] = chunk {
                    vertices.push([x * sx, y * sy, z * sz]);
                }
            }
        }

        let mut faces = Vec::new();
        if let Some(raw) = raw_faces {
            let idxs = parse_u32_vec(raw);
            if !idxs.len().is_multiple_of(3) {
                self.invalid_attr("mesh", "face", raw);
            }
            let face_count = idxs.len() / 3;
            if face_count > MAX_MESH_FACES {
                self.model
                    .losses
                    .push(MjcfLossCode::UnsupportedGeom.note(format!(
                        "MJCF mesh \"{name}\" exceeds maximum face count of {MAX_MESH_FACES}"
                    )));
                return;
            }
            for chunk in idxs.chunks_exact(3) {
                if let &[a, b, c] = chunk {
                    faces.push([a, b, c]);
                }
            }
        }

        self.model.meshes.insert(name, MjcfMesh { vertices, faces });
    }

    fn parse_worldbody(&mut self, world: Node<'a, 'a>) -> Result<(), CodecError> {
        let world_class = world.attribute("childclass").unwrap_or("");
        for child in world.children().filter(Node::is_element) {
            self.tick_node()?;
            match child.tag_name().name() {
                "geom" => {
                    if let Some(geom) = self.parse_geom(child, world_class) {
                        self.model.fixed_geoms.push(geom);
                    }
                }
                "camera" => {
                    let cam = self.parse_camera(child, &Pose::default(), world_class);
                    self.model.cameras.push(cam);
                }
                "site" => {
                    let site = self.parse_site(child, None, &Pose::default(), world_class);
                    self.model.sites.push(site);
                }
                "body" => {
                    self.parse_body(child, None, &Pose::default(), world_class, 1)?;
                }
                "include" => {
                    let file = child.attribute("file").unwrap_or("<unnamed>");
                    self.model.losses.push(
                        MjcfLossCode::IncludeNotFollowed
                            .note(format!("external <include file=\"{file}\"/> was not read")),
                    );
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn enter_body(
        &mut self,
        node: Node<'a, 'a>,
        parent: Option<usize>,
        parent_world: &Pose,
        inherited_class: &'a str,
        depth: usize,
    ) -> Result<BodyFrame<'a>, CodecError> {
        if depth > MAX_DEPTH {
            return Err(CodecError::malformed(format!(
                "MJCF <body> nesting exceeds maximum depth of {MAX_DEPTH}"
            )));
        }
        let body_class = node.attribute("childclass").unwrap_or(inherited_class);
        let name = node.attribute("name").map(str::to_owned);
        let stated_pose = self.parse_pose_from_node(node, "body");
        let world_pose = if self.model.compiler.global_coords {
            stated_pose
        } else {
            parent_world.then(&stated_pose)
        };

        let body_idx = self.model.bodies.len();
        self.model.bodies.push(MjcfBody {
            name,
            parent,
            world_pose,
            inertial: None,
            joints: Vec::new(),
            geoms: Vec::new(),
        });

        let next_depth = depth
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("MJCF body depth overflowed"))?;

        Ok(BodyFrame {
            body_idx,
            world_pose,
            body_class,
            next_depth,
            children: node.children(),
        })
    }

    fn parse_body(
        &mut self,
        node: Node<'a, 'a>,
        parent: Option<usize>,
        parent_world: &Pose,
        inherited_class: &'a str,
        depth: usize,
    ) -> Result<(), CodecError> {
        let mut stack = Vec::new();
        stack.push(self.enter_body(node, parent, parent_world, inherited_class, depth)?);

        while let Some(frame) = stack.last_mut() {
            let Some(child) = frame.children.next() else {
                stack.pop();
                continue;
            };
            if !child.is_element() {
                continue;
            }
            let body_idx = frame.body_idx;
            let world_pose = frame.world_pose;
            let body_class = frame.body_class;
            let next_depth = frame.next_depth;
            self.tick_node()?;
            match child.tag_name().name() {
                "inertial" => {
                    if let Some(inertial) = self.parse_inertial(child) {
                        if let Some(body) = self.model.bodies.get_mut(body_idx) {
                            body.inertial = Some(inertial);
                        }
                    }
                }
                "joint" => {
                    if let Some(joint) = self.parse_joint(child, body_class) {
                        if let Some(body) = self.model.bodies.get_mut(body_idx) {
                            body.joints.push(joint);
                        }
                    }
                }
                "freejoint" => {
                    let jname = child.attribute("name").map(str::to_owned);
                    if let Some(body) = self.model.bodies.get_mut(body_idx) {
                        body.joints.push(MjcfJoint {
                            name: jname,
                            kind: MjcfJointKind::Free,
                            pos: [0.0; 3],
                            axis: [0.0, 0.0, 1.0],
                            limited: false,
                            range: None,
                            ref_val: 0.0,
                            damping: 0.0,
                            stiffness: 0.0,
                            armature: 0.0,
                            frictionloss: 0.0,
                            springref: 0.0,
                        });
                    }
                }
                "geom" => {
                    if let Some(geom) = self.parse_geom(child, body_class) {
                        if let Some(body) = self.model.bodies.get_mut(body_idx) {
                            body.geoms.push(geom);
                        }
                    }
                }
                "camera" => {
                    let cam = self.parse_camera(child, &world_pose, body_class);
                    self.model.cameras.push(cam);
                }
                "site" => {
                    let site = self.parse_site(child, Some(body_idx), &world_pose, body_class);
                    self.model.sites.push(site);
                }
                "body" => {
                    let next = self.enter_body(
                        child,
                        Some(body_idx),
                        &world_pose,
                        body_class,
                        next_depth,
                    )?;
                    stack.push(next);
                }
                "include" => {
                    let file = child.attribute("file").unwrap_or("<unnamed>");
                    self.model.losses.push(
                        MjcfLossCode::IncludeNotFollowed
                            .note(format!("external <include file=\"{file}\"/> was not read")),
                    );
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn parse_pose_from_map(&mut self, attrs: &BTreeMap<String, String>, tag: &str) -> Pose {
        let pos = attrs
            .get("pos")
            .and_then(|raw| {
                let parsed = parse_f64_array::<3>(raw);
                if parsed.is_none() {
                    self.invalid_attr(tag, "pos", raw);
                }
                parsed
            })
            .unwrap_or([0.0; 3]);
        let quat = self.parse_orientation_from_map(attrs, tag);
        Pose { pos, quat }
    }

    fn parse_pose_from_node(&mut self, node: Node<'a, 'a>, tag: &str) -> Pose {
        let mut attrs = BTreeMap::new();
        for attr in node.attributes() {
            attrs.insert(attr.name().to_owned(), attr.value().to_owned());
        }
        self.parse_pose_from_map(&attrs, tag)
    }

    fn parse_orientation_from_map(
        &mut self,
        attrs: &BTreeMap<String, String>,
        tag: &str,
    ) -> [f64; 4] {
        if let Some(raw) = attrs.get("quat") {
            if let Some(q) = parse_f64_array::<4>(raw).and_then(math::quat_normalize) {
                return q;
            }
            self.invalid_attr(tag, "quat", raw);
        } else if let Some(raw) = attrs.get("axisangle") {
            if let Some([ax, ay, az, ang]) = parse_f64_array::<4>(raw) {
                let angle = self.model.compiler.angle_to_radians(ang);
                if let Some(q) = math::quat_from_axis_angle([ax, ay, az], angle) {
                    return q;
                }
            }
            self.invalid_attr(tag, "axisangle", raw);
        } else if let Some(raw) = attrs.get("euler") {
            if let Some(v) = parse_f64_array::<3>(raw) {
                let angles = v.map(|a| self.model.compiler.angle_to_radians(a));
                if let Some(q) = math::quat_from_euler(angles, &self.model.compiler.eulerseq) {
                    return q;
                }
            }
            self.invalid_attr(tag, "euler", raw);
        } else if let Some(raw) = attrs.get("xyaxes") {
            if let Some(q) = parse_f64_array::<6>(raw).and_then(math::quat_from_xyaxes) {
                return q;
            }
            self.invalid_attr(tag, "xyaxes", raw);
        } else if let Some(raw) = attrs.get("zaxis") {
            if let Some(q) = parse_f64_array::<3>(raw).and_then(math::quat_from_zaxis) {
                return q;
            }
            self.invalid_attr(tag, "zaxis", raw);
        }
        [1.0, 0.0, 0.0, 0.0]
    }

    fn parse_inertial(&mut self, node: Node<'a, 'a>) -> Option<MjcfInertial> {
        let mut attrs = BTreeMap::new();
        for attr in node.attributes() {
            attrs.insert(attr.name().to_owned(), attr.value().to_owned());
        }
        let mass = attrs.get("mass").and_then(|raw| parse_f64(raw))?;
        let mut center = self.parse_pose_from_map(&attrs, "inertial");
        let moments = if let Some(raw) = attrs.get("diaginertia") {
            match parse_f64_array::<3>(raw) {
                Some(m) => m.map(|v| v.max(0.0)),
                None => {
                    self.invalid_attr("inertial", "diaginertia", raw);
                    return None;
                }
            }
        } else if let Some(raw) = attrs.get("fullinertia") {
            match parse_f64_array::<6>(raw).and_then(math::eigen_fullinertia) {
                Some((m, q_eig)) => {
                    center.quat =
                        math::quat_normalize(math::quat_mul(center.quat, q_eig)).unwrap_or(q_eig);
                    m
                }
                None => {
                    self.invalid_attr("inertial", "fullinertia", raw);
                    return None;
                }
            }
        } else {
            [0.0; 3]
        };
        Some(MjcfInertial {
            center,
            mass,
            moments,
        })
    }

    fn parse_joint(&mut self, node: Node<'a, 'a>, inherited_class: &str) -> Option<MjcfJoint> {
        let attrs = self.resolve_attrs(node, "joint", inherited_class);
        let kind = match attrs.get("type").map_or("hinge", String::as_str) {
            "hinge" => MjcfJointKind::Hinge,
            "slide" => MjcfJointKind::Slide,
            "ball" => MjcfJointKind::Ball,
            "free" => MjcfJointKind::Free,
            other => {
                self.invalid_attr("joint", "type", other);
                return None;
            }
        };
        let name = attrs.get("name").cloned();
        let pos = attrs
            .get("pos")
            .and_then(|raw| parse_f64_array::<3>(raw))
            .unwrap_or([0.0; 3]);
        let axis = attrs
            .get("axis")
            .and_then(|raw| parse_f64_array::<3>(raw))
            .and_then(math::vec_normalize)
            .unwrap_or([0.0, 0.0, 1.0]);
        let range = attrs.get("range").and_then(|raw| {
            let parsed = parse_f64_array::<2>(raw);
            let Some([lo, hi]) = parsed else {
                self.invalid_attr("joint", "range", raw);
                return None;
            };
            if lo > hi {
                self.invalid_attr("joint", "range", raw);
                return None;
            }
            let conv = |v: f64| {
                if kind == MjcfJointKind::Hinge {
                    self.model.compiler.angle_to_radians(v)
                } else {
                    v
                }
            };
            Some([conv(lo), conv(hi)])
        });
        let limited = match attrs.get("limited").map(String::as_str) {
            Some("true") => true,
            Some("false") => false,
            Some("auto") | None => self.model.compiler.autolimits && range.is_some(),
            Some(other) => {
                self.invalid_attr("joint", "limited", other);
                false
            }
        };
        let ref_val = attrs
            .get("ref")
            .and_then(|raw| parse_f64(raw))
            .map_or(0.0, |v| {
                if kind == MjcfJointKind::Hinge {
                    self.model.compiler.angle_to_radians(v)
                } else {
                    v
                }
            });
        let springref = attrs
            .get("springref")
            .and_then(|raw| parse_f64(raw))
            .map_or(0.0, |v| {
                if kind == MjcfJointKind::Hinge {
                    self.model.compiler.angle_to_radians(v)
                } else {
                    v
                }
            });
        Some(MjcfJoint {
            name,
            kind,
            pos,
            axis,
            limited,
            range,
            ref_val,
            damping: attrs
                .get("damping")
                .and_then(|r| parse_f64(r))
                .unwrap_or(0.0),
            stiffness: attrs
                .get("stiffness")
                .and_then(|r| parse_f64(r))
                .unwrap_or(0.0),
            armature: attrs
                .get("armature")
                .and_then(|r| parse_f64(r))
                .unwrap_or(0.0),
            frictionloss: attrs
                .get("frictionloss")
                .and_then(|r| parse_f64(r))
                .unwrap_or(0.0),
            springref,
        })
    }

    fn parse_geom(&mut self, node: Node<'a, 'a>, inherited_class: &str) -> Option<MjcfGeom> {
        let attrs = self.resolve_attrs(node, "geom", inherited_class);
        let name = attrs.get("name").cloned();
        let geom_type = attrs.get("type").map_or("sphere", String::as_str);
        let size = attrs
            .get("size")
            .map(|raw| parse_f64_vec(raw))
            .unwrap_or_default();
        let fromto = attrs.get("fromto").and_then(|raw| {
            let parsed = parse_f64_array::<6>(raw);
            if parsed.is_none() {
                self.invalid_attr("geom", "fromto", raw);
            }
            parsed
        });
        let ft_frame = fromto.and_then(math::from_to_frame);
        let pose = match ft_frame {
            Some((center, _, quat)) => Pose { pos: center, quat },
            None => self.parse_pose_from_map(&attrs, "geom"),
        };
        let ft_half_len = ft_frame.map(|(_, len, _)| len * 0.5);

        let shape = match geom_type {
            "box" => {
                let s0 = size.first().copied().unwrap_or(0.0);
                let s1 = size.get(1).copied().unwrap_or(s0);
                let s2 = ft_half_len.or_else(|| size.get(2).copied()).unwrap_or(s1);
                if s0 <= 0.0 || s1 <= 0.0 || s2 <= 0.0 {
                    self.model.losses.push(
                        MjcfLossCode::UnsupportedGeom
                            .note(format!("box geom {name:?} has non-positive size")),
                    );
                    return None;
                }
                MjcfGeomShape::Box {
                    half_extents: [s0, s1, s2],
                }
            }
            "sphere" => {
                let radius = size.first().copied().unwrap_or(0.0);
                if radius <= 0.0 {
                    self.model.losses.push(
                        MjcfLossCode::UnsupportedGeom
                            .note(format!("sphere geom {name:?} has non-positive radius")),
                    );
                    return None;
                }
                MjcfGeomShape::Sphere { radius }
            }
            "capsule" => {
                let radius = size.first().copied().unwrap_or(0.0);
                let half_length = ft_half_len.or_else(|| size.get(1).copied()).unwrap_or(0.0);
                if radius <= 0.0 || half_length <= 0.0 {
                    self.model.losses.push(
                        MjcfLossCode::UnsupportedGeom
                            .note(format!("capsule geom {name:?} has non-positive size")),
                    );
                    return None;
                }
                MjcfGeomShape::Capsule {
                    radius,
                    half_length,
                }
            }
            "cylinder" => {
                let radius = size.first().copied().unwrap_or(0.0);
                let half_length = ft_half_len.or_else(|| size.get(1).copied()).unwrap_or(0.0);
                if radius <= 0.0 || half_length <= 0.0 {
                    self.model.losses.push(
                        MjcfLossCode::UnsupportedGeom
                            .note(format!("cylinder geom {name:?} has non-positive size")),
                    );
                    return None;
                }
                MjcfGeomShape::Cylinder {
                    radius,
                    half_length,
                }
            }
            "ellipsoid" => {
                let r0 = size.first().copied().unwrap_or(0.0);
                let r1 = size.get(1).copied().unwrap_or(r0);
                let r2 = size.get(2).copied().unwrap_or(r1);
                if r0 <= 0.0 || r1 <= 0.0 || r2 <= 0.0 {
                    self.model.losses.push(
                        MjcfLossCode::UnsupportedGeom
                            .note(format!("ellipsoid geom {name:?} has non-positive radii")),
                    );
                    return None;
                }
                MjcfGeomShape::Ellipsoid {
                    radii: [r0, r1, r2],
                }
            }
            "plane" => {
                let hx = size.first().copied().filter(|v| *v > 0.0).unwrap_or(10.0);
                let hy = size.get(1).copied().filter(|v| *v > 0.0).unwrap_or(hx);
                MjcfGeomShape::Plane {
                    half_extents: [hx, hy],
                }
            }
            "mesh" => {
                let Some(mesh_name) = attrs.get("mesh").cloned() else {
                    self.model.losses.push(
                        MjcfLossCode::UnsupportedGeom
                            .note(format!("mesh geom {name:?} omits mesh asset name")),
                    );
                    return None;
                };
                MjcfGeomShape::Mesh { name: mesh_name }
            }
            other => {
                self.model.losses.push(
                    MjcfLossCode::UnsupportedGeom
                        .note(format!("geom {name:?} uses unsupported type \"{other}\"")),
                );
                return None;
            }
        };

        let material = attrs.get("material").cloned();
        let explicit_rgba = node.attribute("rgba").is_some();
        let explicit_material = node.attribute("material").is_some();
        let rgba = if explicit_material && !explicit_rgba {
            None
        } else {
            attrs.get("rgba").and_then(|raw| {
                let parsed = parse_f64_array::<4>(raw);
                if parsed.is_none() {
                    self.invalid_attr("geom", "rgba", raw);
                }
                parsed
            })
        };
        let group = attrs
            .get("group")
            .and_then(|raw| raw.trim().parse::<u8>().ok())
            .unwrap_or(0);
        let contype = attrs
            .get("contype")
            .and_then(|raw| raw.trim().parse::<u32>().ok())
            .unwrap_or(1);
        let conaffinity = attrs
            .get("conaffinity")
            .and_then(|raw| raw.trim().parse::<u32>().ok())
            .unwrap_or(1);
        let friction = attrs.get("friction").and_then(|raw| {
            let nums = parse_f64_vec(raw);
            nums.first().copied().filter(|v| v.is_finite() && *v >= 0.0)
        });
        let explicit_mass = node.attribute("mass").is_some();
        let explicit_density = node.attribute("density").is_some();
        let mass = if explicit_density && !explicit_mass {
            None
        } else {
            attrs.get("mass").and_then(|raw| {
                let parsed = parse_f64(raw);
                if parsed.is_none_or(|v| v < 0.0) {
                    self.invalid_attr("geom", "mass", raw);
                    return None;
                }
                parsed
            })
        };
        let density = attrs.get("density").and_then(|raw| {
            let parsed = parse_f64(raw);
            if parsed.is_none_or(|v| v < 0.0) {
                self.invalid_attr("geom", "density", raw);
                return None;
            }
            parsed
        });

        Some(MjcfGeom {
            name,
            shape,
            pose,
            fromto,
            material,
            rgba,
            group,
            contype,
            conaffinity,
            friction,
            mass,
            density,
        })
    }

    fn parse_camera(
        &mut self,
        node: Node<'a, 'a>,
        owner_world: &Pose,
        inherited_class: &str,
    ) -> MjcfCamera {
        let attrs = self.resolve_attrs(node, "camera", inherited_class);
        let name = attrs.get("name").cloned();
        let local_pose = self.parse_pose_from_map(&attrs, "camera");
        let world_pose = if self.model.compiler.global_coords {
            local_pose
        } else {
            owner_world.then(&local_pose)
        };
        let fovy_deg = attrs
            .get("fovy")
            .and_then(|raw| {
                let parsed = parse_f64(raw);
                if parsed.is_none() {
                    self.invalid_attr("camera", "fovy", raw);
                }
                parsed
            })
            .unwrap_or(DEFAULT_CAMERA_FOVY_DEG);
        let mode = match attrs.get("mode").map_or("fixed", String::as_str) {
            "fixed" => MjcfCameraMode::Fixed,
            "track" => MjcfCameraMode::Track,
            "trackcom" => MjcfCameraMode::TrackCom,
            "targetbody" => MjcfCameraMode::TargetBody,
            "targetbodycom" => MjcfCameraMode::TargetBodyCom,
            other => {
                self.invalid_attr("camera", "mode", other);
                MjcfCameraMode::Fixed
            }
        };
        let target = attrs.get("target").cloned();
        let orthographic = attrs
            .get("orthographic")
            .and_then(|raw| {
                let parsed = parse_bool(raw);
                if parsed.is_none() {
                    self.invalid_attr("camera", "orthographic", raw);
                }
                parsed
            })
            .unwrap_or(false);
        MjcfCamera {
            name,
            world_pose,
            fovy_deg,
            mode,
            target,
            orthographic,
        }
    }

    fn parse_site(
        &mut self,
        node: Node<'a, 'a>,
        owner_body: Option<usize>,
        owner_world: &Pose,
        inherited_class: &str,
    ) -> MjcfSite {
        let attrs = self.resolve_attrs(node, "site", inherited_class);
        let name = attrs.get("name").cloned();
        let site_type = attrs
            .get("type")
            .cloned()
            .unwrap_or_else(|| "sphere".to_owned());
        let size = attrs
            .get("size")
            .map(|raw| parse_f64_vec(raw))
            .unwrap_or_default();
        let fromto = attrs.get("fromto").and_then(|raw| {
            let parsed = parse_f64_array::<6>(raw);
            if parsed.is_none() {
                self.invalid_attr("site", "fromto", raw);
            }
            parsed
        });
        let local_pose = match fromto.and_then(math::from_to_frame) {
            Some((center, _, quat)) => Pose { pos: center, quat },
            None => self.parse_pose_from_map(&attrs, "site"),
        };
        let world_pose = if self.model.compiler.global_coords {
            local_pose
        } else {
            owner_world.then(&local_pose)
        };
        let material = attrs.get("material").cloned();
        let explicit_rgba = node.attribute("rgba").is_some();
        let explicit_material = node.attribute("material").is_some();
        let rgba = if explicit_material && !explicit_rgba {
            None
        } else {
            attrs.get("rgba").and_then(|raw| {
                let parsed = parse_f64_array::<4>(raw);
                if parsed.is_none() {
                    self.invalid_attr("site", "rgba", raw);
                }
                parsed
            })
        };
        let group = attrs
            .get("group")
            .and_then(|raw| raw.trim().parse::<u8>().ok())
            .unwrap_or(0);
        MjcfSite {
            name,
            owner_body,
            world_pose,
            site_type,
            size,
            rgba,
            material,
            group,
        }
    }

    fn parse_initial_keyframe(&mut self) -> Vec<f64> {
        for section in self.root.children().filter(|n| n.has_tag_name("keyframe")) {
            for key in section.children().filter(|n| n.has_tag_name("key")) {
                if key.attribute("name") == Some("initial") {
                    if let Some(raw) = key.attribute("ctrl") {
                        return parse_f64_vec(raw);
                    }
                }
            }
        }
        Vec::new()
    }

    fn parse_equality(&mut self, section: Node<'a, 'a>) -> Result<(), CodecError> {
        for child in section.children().filter(Node::is_element) {
            self.tick_node()?;
            let tag = child.tag_name().name();
            match tag {
                "joint" => {
                    let attrs = self.resolve_equality_attrs(child);
                    let (Some(joint1), Some(joint2)) =
                        (attrs.get("joint1").cloned(), attrs.get("joint2").cloned())
                    else {
                        self.model.losses.push(
                            MjcfLossCode::UnsupportedEquality
                                .note("<equality><joint/></equality> omits joint1 or joint2"),
                        );
                        continue;
                    };
                    let mut polycoef = [0.0, 1.0, 0.0, 0.0, 0.0];
                    if let Some(raw) = attrs.get("polycoef") {
                        let nums = parse_f64_vec(raw);
                        for (slot, val) in polycoef.iter_mut().zip(nums) {
                            *slot = val;
                        }
                    }
                    let [_, _, c2, c3, c4] = polycoef;
                    if c2.abs() > NON_LINEAR_COEF_TOL
                        || c3.abs() > NON_LINEAR_COEF_TOL
                        || c4.abs() > NON_LINEAR_COEF_TOL
                    {
                        self.model
                            .losses
                            .push(MjcfLossCode::UnsupportedEquality.note(format!(
                                "non-linear polycoef on equality joint ({joint1}, {joint2}) is not lowered"
                            )));
                        continue;
                    }
                    self.model.equalities.push(MjcfEquality::Joint {
                        joint1,
                        joint2,
                        polycoef,
                    });
                }
                "weld" => {
                    let attrs = self.resolve_equality_attrs(child);
                    let Some(body1) = attrs.get("body1").cloned() else {
                        self.model.losses.push(
                            MjcfLossCode::UnsupportedEquality
                                .note("<equality><weld/></equality> omits body1"),
                        );
                        continue;
                    };
                    let body2 = attrs
                        .get("body2")
                        .cloned()
                        .unwrap_or_else(|| "world".to_owned());
                    let relpose = attrs.get("relpose").and_then(|raw| {
                        let Some([px, py, pz, qw, qx, qy, qz]) = parse_f64_array::<7>(raw) else {
                            self.invalid_attr("weld", "relpose", raw);
                            return None;
                        };
                        let Some(quat) = math::quat_normalize([qw, qx, qy, qz]) else {
                            self.invalid_attr("weld", "relpose", raw);
                            return None;
                        };
                        Some(Pose {
                            pos: [px, py, pz],
                            quat,
                        })
                    });
                    let anchor = attrs.get("anchor").and_then(|raw| {
                        let parsed = parse_f64_array::<3>(raw);
                        if parsed.is_none() {
                            self.invalid_attr("weld", "anchor", raw);
                        }
                        parsed
                    });
                    let active = attrs
                        .get("active")
                        .and_then(|raw| parse_bool(raw))
                        .unwrap_or(true);
                    let name = attrs.get("name").cloned();
                    self.model.equalities.push(MjcfEquality::Weld {
                        name,
                        body1,
                        body2,
                        relpose,
                        anchor,
                        active,
                    });
                }
                "connect" => {
                    let attrs = self.resolve_equality_attrs(child);
                    let Some(body1) = attrs.get("body1").cloned() else {
                        self.model.losses.push(
                            MjcfLossCode::UnsupportedEquality
                                .note("<equality><connect/></equality> omits body1"),
                        );
                        continue;
                    };
                    let body2 = attrs
                        .get("body2")
                        .cloned()
                        .unwrap_or_else(|| "world".to_owned());
                    let Some(anchor) = attrs.get("anchor").and_then(|raw| {
                        let parsed = parse_f64_array::<3>(raw);
                        if parsed.is_none() {
                            self.invalid_attr("connect", "anchor", raw);
                        }
                        parsed
                    }) else {
                        self.model.losses.push(
                            MjcfLossCode::UnsupportedEquality
                                .note("<equality><connect/></equality> omits valid anchor"),
                        );
                        continue;
                    };
                    let active = attrs
                        .get("active")
                        .and_then(|raw| parse_bool(raw))
                        .unwrap_or(true);
                    let name = attrs.get("name").cloned();
                    self.model.equalities.push(MjcfEquality::Connect {
                        name,
                        body1,
                        body2,
                        anchor,
                        active,
                    });
                }
                _ => {
                    self.model
                        .losses
                        .push(MjcfLossCode::UnsupportedEquality.note(format!(
                            "<equality><{tag}/></equality> constraint is not lowered to CADIR"
                        )));
                }
            }
        }
        Ok(())
    }

    fn parse_actuator_section(
        &mut self,
        section: Node<'a, 'a>,
        initial_ctrl: &[f64],
    ) -> Result<(), CodecError> {
        let mut idx: usize = 0;
        for child in section.children().filter(Node::is_element) {
            self.tick_node()?;
            let tag = child.tag_name().name();
            let kind = match tag {
                "general" => MjcfActuatorKind::General,
                "position" => MjcfActuatorKind::Position,
                "velocity" => MjcfActuatorKind::Velocity,
                "motor" => MjcfActuatorKind::Motor,
                other => {
                    self.model.losses.push(
                        MjcfLossCode::UnsupportedElement
                            .note(format!("actuator <{other}> is not lowered to CADIR")),
                    );
                    continue;
                }
            };
            let initial = initial_ctrl.get(idx).copied();
            idx = idx
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("MJCF actuator count overflowed"))?;
            let attrs = self.resolve_attrs(child, tag, "");
            let Some(joint) = attrs.get("joint").cloned() else {
                continue;
            };
            let gainprm0 = attrs
                .get("gainprm")
                .and_then(|r| parse_f64_vec(r).first().copied());
            let biastype = attrs
                .get("biastype")
                .cloned()
                .unwrap_or_else(|| "none".to_owned());
            let mut biasprm = [0.0; 3];
            if let Some(raw) = attrs.get("biasprm") {
                for (slot, val) in biasprm.iter_mut().zip(parse_f64_vec(raw)) {
                    *slot = val;
                }
            }
            let kp = attrs.get("kp").and_then(|r| parse_f64(r));
            let kv = attrs.get("kv").and_then(|r| parse_f64(r));
            let gear = attrs
                .get("gear")
                .and_then(|r| parse_f64_vec(r).first().copied());
            let forcerange = attrs
                .get("forcerange")
                .and_then(|r| parse_f64_array::<2>(r));
            let ctrlrange = attrs.get("ctrlrange").and_then(|r| parse_f64_array::<2>(r));

            self.model.actuators.push(MjcfActuator {
                kind,
                joint,
                gainprm0,
                biastype,
                biasprm,
                kp,
                kv,
                gear,
                forcerange,
                ctrlrange,
                initial_ctrl: initial,
            });
        }
        Ok(())
    }

    fn parse_contact(&mut self, section: Node<'a, 'a>) -> Result<(), CodecError> {
        for child in section.children().filter(Node::is_element) {
            self.tick_node()?;
            match child.tag_name().name() {
                "exclude" => {
                    let (Some(body1), Some(body2)) =
                        (child.attribute("body1"), child.attribute("body2"))
                    else {
                        self.invalid_attr("exclude", "body1/body2", "");
                        continue;
                    };
                    self.model.contact_excludes.push(MjcfContactExclude {
                        name: child.attribute("name").map(str::to_owned),
                        body1: body1.to_owned(),
                        body2: body2.to_owned(),
                    });
                }
                "pair" => {
                    let (Some(geom1), Some(geom2)) =
                        (child.attribute("geom1"), child.attribute("geom2"))
                    else {
                        self.invalid_attr("pair", "geom1/geom2", "");
                        continue;
                    };
                    let mut extras = BTreeMap::new();
                    for attr in child.attributes() {
                        if attr.name() != "geom1" && attr.name() != "geom2" {
                            extras.insert(attr.name().to_owned(), attr.value().to_owned());
                        }
                    }
                    self.model.contact_pairs.push(MjcfContactPair {
                        geom1: geom1.to_owned(),
                        geom2: geom2.to_owned(),
                        extras,
                    });
                }
                other => {
                    self.model
                        .losses
                        .push(MjcfLossCode::UnsupportedElement.note(format!(
                            "<contact><{other}/></contact> is not lowered to CADIR"
                        )));
                }
            }
        }
        Ok(())
    }

    fn parse_tendon(&mut self, section: Node<'a, 'a>) -> Result<(), CodecError> {
        for child in section.children().filter(Node::is_element) {
            self.tick_node()?;
            match child.tag_name().name() {
                "fixed" => {
                    let attrs = self.resolve_attrs(child, "tendon", "");
                    let name = attrs.get("name").cloned();
                    let range = attrs.get("range").and_then(|r| parse_f64_array::<2>(r));
                    let stiffness = attrs.get("stiffness").and_then(|r| parse_f64(r));
                    let damping = attrs.get("damping").and_then(|r| parse_f64(r));
                    let mut joints = Vec::new();
                    for term in child.children().filter(Node::is_element) {
                        self.tick_node()?;
                        if term.has_tag_name("joint") {
                            let Some(joint) = term.attribute("joint") else {
                                continue;
                            };
                            let coef = term.attribute("coef").and_then(parse_f64).unwrap_or(1.0);
                            joints.push(MjcfTendonJoint {
                                joint: joint.to_owned(),
                                coef,
                            });
                        }
                    }
                    self.model.fixed_tendons.push(MjcfFixedTendon {
                        name,
                        joints,
                        range,
                        stiffness,
                        damping,
                    });
                }
                other => {
                    self.model
                        .losses
                        .push(MjcfLossCode::UnsupportedElement.note(format!(
                            "<tendon><{other}/></tendon> is not lowered to CADIR"
                        )));
                }
            }
        }
        Ok(())
    }

    fn parse_sensor(&mut self, section: Node<'a, 'a>) -> Result<(), CodecError> {
        for child in section.children().filter(Node::is_element) {
            self.tick_node()?;
            let kind = child.tag_name().name().to_owned();
            let name = child.attribute("name").map(str::to_owned);
            let mut attrs = BTreeMap::new();
            for attr in child.attributes() {
                if attr.name() != "name" {
                    attrs.insert(attr.name().to_owned(), attr.value().to_owned());
                }
            }
            self.model.sensors.push(MjcfSensor { kind, name, attrs });
        }
        Ok(())
    }

    fn invalid_attr(&mut self, element: &str, attr: &str, value: &str) {
        self.model.losses.push(
            MjcfLossCode::InvalidAttribute.note(format!("invalid {element} {attr}=\"{value}\"")),
        );
    }
}

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn parse_f64(raw: &str) -> Option<f64> {
    let val = raw.trim().parse::<f64>().ok()?;
    val.is_finite().then_some(val)
}

fn parse_f64_vec(raw: &str) -> Vec<f64> {
    raw.split_ascii_whitespace().filter_map(parse_f64).collect()
}

fn parse_u32_vec(raw: &str) -> Vec<u32> {
    raw.split_ascii_whitespace()
        .filter_map(|tok| tok.parse::<u32>().ok())
        .collect()
}

fn parse_f64_array<const N: usize>(raw: &str) -> Option<[f64; N]> {
    let mut out = [0.0; N];
    let mut count: usize = 0;
    for tok in raw.split_ascii_whitespace() {
        if count >= N {
            return None;
        }
        let val = parse_f64(tok)?;
        if let Some(slot) = out.get_mut(count) {
            *slot = val;
        }
        count = count.checked_add(1)?;
    }
    (count == N).then_some(out)
}
