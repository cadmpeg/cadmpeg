// SPDX-License-Identifier: Apache-2.0
//! Lowers a parsed [`UrdfModel`] into neutral [`CadIr`].
//!
//! URDF uses metres, kilograms, seconds, and radians. Canonical CADIR uses
//! millimetres, kilograms, seconds, and radians, so lengths scale by `1e3` and
//! moments of inertia scale by `1e6`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::f64::consts::{PI, TAU};

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::shared::{
    AxisLimits, Bounds, Coupling, DriveAxis, DriveMode, Joint, JointConnector, JointDrive,
    JointKind, JointMotion, JointOffset,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Anchor, OccurrencePath, PickTarget, Picked, Selection};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::physics::{
    Articulation, Collider, ColliderShape, MassProperties, PhysicsTarget, PrincipalInertia,
    RigidBody,
};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FinitePoint3, FiniteReal, Length, NonNegativeReal, PositiveReal};
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, ExternalDocument, SourceFidelity, SourceMeta};

use crate::dialect;
use crate::ids;
use crate::loss::UrdfLossCode;
use crate::math::{self, Pose};
use crate::parse::{
    self, UrdfCollision, UrdfGeometry, UrdfInertial, UrdfJoint, UrdfJointKind, UrdfLink, UrdfModel,
    UrdfVisual,
};

const MM_PER_M: f64 = cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get();
const KG_MM2_PER_KG_M2: f64 = 1_000_000.0;
const CYLINDER_SEGMENTS: u32 = 24;
const SPHERE_LON_SEGMENTS: u32 = 16;
const SPHERE_LAT_SEGMENTS: u32 = 10;
const WORLD_LINK_NAME: &str = "world";
/// Tolerance for treating an inertial quaternion as the identity rotation.
const IDENTITY_QUAT_TOL: f64 = 1e-9;
// resource-cap: MAX_GRAPH_WORK = 4
const MAX_GRAPH_WORK: usize = 200_000;

struct MeshSpec<'a> {
    geom_idx: usize,
    label: &'a str,
    def_id: &'a cadmpeg_ir::ids::ProductDefinitionId,
    vertices_mm: Vec<[f64; 3]>,
    triangles: Vec<[u32; 3]>,
    color: Option<[f64; 4]>,
    visible: bool,
}

#[derive(Debug, Clone)]
struct JointRecord {
    feature_id: FeatureId,
    is_rotation: bool,
    drive_axis: DriveAxis,
}

struct KinematicTree {
    /// For each link index, its world pose in metres.
    world_poses: Vec<Pose>,
    /// Indices of links with no incoming parent joint.
    roots: Vec<usize>,
    /// Indices of accepted joints (valid endpoints, no self-loop, single parent, acyclic).
    active_joints: Vec<usize>,
}

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let model = parse::parse(ctx, root.window())?;
    let mut losses = model.losses.clone();
    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(
        dialect::layers(),
        model.attributes.clone(),
    ));

    if ctx.container_only() {
        return Ok(Decoded {
            ir,
            source_fidelity: SourceFidelity::for_root(root),
            body: DecodeBody::new(DecodeTransfer::at(ctx.depth(), false)),
        });
    }

    let entity_count = u64::try_from(model.links.len())
        .ok()
        .and_then(|links| {
            u64::try_from(model.joints.len())
                .ok()
                .and_then(|joints| links.checked_add(joints))
        })
        .ok_or_else(|| CodecError::malformed("URDF entity count overflowed"))?;
    ctx.charge_entities(entity_count, "urdf links and joints")?;

    let mut lower = Lowerer::new(&model, &mut ir, &mut losses);
    lower.run(ctx)?;
    ir.finalize();

    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = losses;
    Ok(Decoded {
        ir,
        source_fidelity: SourceFidelity::for_root(root),
        body,
    })
}

struct Lowerer<'m, 'i, 'l> {
    model: &'m UrdfModel,
    ir: &'i mut CadIr,
    losses: &'l mut Vec<LossNote>,
    geom_counter: usize,
    binding_counter: usize,
    rgba_appearances: BTreeMap<[u64; 4], cadmpeg_ir::ids::AppearanceId>,
    material_appearances: BTreeMap<String, cadmpeg_ir::ids::AppearanceId>,
    joint_lookup: BTreeMap<String, JointRecord>,
    joint_features: Vec<Feature>,
    link_occs: Vec<cadmpeg_ir::ids::OccurrenceId>,
}

impl<'m, 'i, 'l> Lowerer<'m, 'i, 'l> {
    fn new(model: &'m UrdfModel, ir: &'i mut CadIr, losses: &'l mut Vec<LossNote>) -> Self {
        Self {
            model,
            ir,
            losses,
            geom_counter: 0,
            binding_counter: 0,
            rgba_appearances: BTreeMap::new(),
            material_appearances: BTreeMap::new(),
            joint_lookup: BTreeMap::new(),
            joint_features: Vec::new(),
            link_occs: Vec::new(),
        }
    }

    fn run(&mut self, ctx: &DecodeContext<'_>) -> Result<(), CodecError> {
        self.lower_materials();

        let link_index: BTreeMap<&str, usize> = self
            .model
            .links
            .iter()
            .enumerate()
            .map(|(i, l)| (l.name.as_str(), i))
            .collect();
        let tree = self.build_kinematic_tree(ctx, &link_index)?;

        let root_id = ids::root_definition();
        let mut root_def = ProductDefinition::root(root_id.clone(), ExternalDocument::default());
        root_def.kind = Some(ProductDefinitionKind::Assembly);
        root_def.source_name = self.model.name.clone().filter(|n| !n.trim().is_empty());

        for (idx, link) in self.model.links.iter().enumerate() {
            let def_id = ids::link_definition(idx, &link.name);
            let occ_id = ids::occurrence(idx, &link.name);
            let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
            def.kind = Some(ProductDefinitionKind::Part);
            def.source_name = Some(link.name.clone());

            self.lower_link_geometry(&def_id, link)?;
            self.ir.model.product_definitions.push(def);

            let world_pose = tree.world_poses.get(idx).copied().unwrap_or_default();
            let mut occ = Occurrence::new(
                occ_id.clone(),
                def_id,
                Some(pose_to_transform_mm(&world_pose)?),
            );
            occ.name = Some(link.name.clone());
            self.ir.model.occurrences.push(occ);
            root_def.occurrences.push(occ_id.clone());
            self.link_occs.push(occ_id.clone());

            if let Some(inertial) = link.inertial {
                self.lower_inertial(idx, &link.name, &occ_id, inertial)?;
            }
        }

        self.ir.model.product_definitions.insert(0, root_def);

        // Ground the synthetic `world` root link when present.
        let mut grounded_occs = Vec::new();
        let mut articulated_roots: BTreeSet<usize> = BTreeSet::new();
        for &root_idx in &tree.roots {
            let Some(link) = self.model.links.get(root_idx) else {
                continue;
            };
            let Some(occ_id) = self.link_occs.get(root_idx).cloned() else {
                continue;
            };
            if link.name == WORLD_LINK_NAME {
                grounded_occs.push(occ_id);
            } else {
                self.ir.model.rigid_bodies.push(RigidBody::new(
                    ids::rigid_body(root_idx, &link.name),
                    PhysicsTarget::Occurrence {
                        occurrence: occ_id.clone(),
                    }
                    .into(),
                    false,
                    true,
                    false,
                ));
                self.ir.model.articulations.push(Articulation {
                    id: ids::articulation(root_idx, &link.name),
                    root: PhysicsTarget::Occurrence { occurrence: occ_id }.into(),
                    joint: None,
                });
                articulated_roots.insert(root_idx);
            }
        }

        // Lower all accepted joints and attach RigidBody records to child links.
        for &j_idx in &tree.active_joints {
            let Some(joint) = self.model.joints.get(j_idx) else {
                continue;
            };
            let Some(&parent_idx) = link_index.get(joint.parent.as_str()) else {
                continue;
            };
            let Some(&child_idx) = link_index.get(joint.child.as_str()) else {
                continue;
            };
            let Some(child_link) = self.model.links.get(child_idx) else {
                continue;
            };
            let Some(parent_link) = self.model.links.get(parent_idx) else {
                continue;
            };
            let Some(child_occ) = self.link_occs.get(child_idx).cloned() else {
                continue;
            };
            let Some(parent_occ) = self.link_occs.get(parent_idx).cloned() else {
                continue;
            };

            self.ir.model.rigid_bodies.push(RigidBody::new(
                ids::rigid_body(child_idx, &child_link.name),
                PhysicsTarget::Occurrence {
                    occurrence: child_occ.clone(),
                }
                .into(),
                false,
                true,
                false,
            ));

            let parent_is_world = parent_link.name == WORLD_LINK_NAME;
            if joint.kind == UrdfJointKind::Floating && parent_is_world {
                // Free-floating child of `world`: ungrounded with Articulation { joint: None }.
                self.ir.model.articulations.push(Articulation {
                    id: ids::articulation(child_idx, &child_link.name),
                    root: PhysicsTarget::Occurrence {
                        occurrence: child_occ,
                    }
                    .into(),
                    joint: None,
                });
                articulated_roots.insert(child_idx);
                continue;
            }

            let fid = self.lower_joint(j_idx, joint, parent_occ, child_occ.clone())?;
            if parent_is_world && !articulated_roots.contains(&child_idx) {
                self.ir.model.articulations.push(Articulation {
                    id: ids::articulation(child_idx, &child_link.name),
                    root: PhysicsTarget::Occurrence {
                        occurrence: child_occ,
                    }
                    .into(),
                    joint: Some(fid),
                });
                articulated_roots.insert(child_idx);
            }
        }

        if !grounded_occs.is_empty() {
            let scope = self.ir.scope_entry(&root_id);
            for occ_id in grounded_occs {
                scope.occurrences.entry(occ_id).or_default().grounded = Some(true);
            }
        }

        // Resolve <mimic> couplings after all active joints are registered.
        self.lower_mimics(&tree.active_joints);

        if !self.joint_features.is_empty() {
            let features = std::mem::take(&mut self.joint_features);
            self.ir
                .add_scope_group(&root_id, ids::container("joints"), features);
        }

        Ok(())
    }

    fn build_kinematic_tree(
        &mut self,
        ctx: &DecodeContext<'_>,
        link_index: &BTreeMap<&str, usize>,
    ) -> Result<KinematicTree, CodecError> {
        let link_count = self.model.links.len();
        let mut parent_joint: Vec<Option<usize>> =
            ctx.alloc_filled(link_count, None, "urdf parent joints")?;
        let mut active_set = BTreeSet::new();
        let budget = WorkBudget::new(MAX_GRAPH_WORK);
        let mut seen_joint_names = BTreeSet::new();

        for (j_idx, joint) in self.model.joints.iter().enumerate() {
            if !budget.charge() {
                return Err(CodecError::malformed(format!(
                    "URDF kinematic graph exceeds work budget of {MAX_GRAPH_WORK} steps"
                )));
            }
            if !seen_joint_names.insert(joint.name.as_str()) {
                self.losses.push(
                    UrdfLossCode::InvalidGraph
                        .note(format!("duplicate <joint name=\"{}\"> skipped", joint.name)),
                );
                continue;
            }
            let Some(&parent_idx) = link_index.get(joint.parent.as_str()) else {
                self.losses.push(UrdfLossCode::InvalidGraph.note(format!(
                    "<joint name=\"{}\"> references missing parent link \"{}\"",
                    joint.name, joint.parent
                )));
                continue;
            };
            let Some(&child_idx) = link_index.get(joint.child.as_str()) else {
                self.losses.push(UrdfLossCode::InvalidGraph.note(format!(
                    "<joint name=\"{}\"> references missing child link \"{}\"",
                    joint.name, joint.child
                )));
                continue;
            };
            if parent_idx == child_idx {
                self.losses.push(UrdfLossCode::InvalidGraph.note(format!(
                    "<joint name=\"{}\"> forms a self-loop on link \"{}\"",
                    joint.name, joint.child
                )));
                continue;
            }
            if parent_joint.get(child_idx).is_some_and(Option::is_some) {
                self.losses.push(UrdfLossCode::InvalidGraph.note(format!(
                    "link \"{}\" already has a parent joint; skipping <joint name=\"{}\">",
                    joint.child, joint.name
                )));
                continue;
            }
            if let Some(slot) = parent_joint.get_mut(child_idx) {
                *slot = Some(j_idx);
            }
            active_set.insert(j_idx);
        }

        // Detect and break cycles cleanly without unbounded recursion.
        let mut reported_cycle_joints = BTreeSet::new();
        for start in 0..link_count {
            if parent_joint.get(start).is_none_or(Option::is_none) {
                continue;
            }
            let mut visited: BTreeMap<usize, usize> = BTreeMap::new();
            let mut cur = start;
            let mut step: usize = 0;
            loop {
                if !budget.charge() {
                    return Err(CodecError::malformed(format!(
                        "URDF cycle check exceeds work budget of {MAX_GRAPH_WORK} steps"
                    )));
                }
                if visited.contains_key(&cur) {
                    if let Some(j_idx) = parent_joint.get_mut(cur).and_then(Option::take) {
                        active_set.remove(&j_idx);
                        if reported_cycle_joints.insert(j_idx) {
                            let jname = self
                                .model
                                .joints
                                .get(j_idx)
                                .map_or("<unknown>", |j| j.name.as_str());
                            self.losses.push(UrdfLossCode::InvalidGraph.note(format!(
                                "kinematic cycle detected at <joint name=\"{jname}\">; edge removed"
                            )));
                        }
                    }
                    break;
                }
                visited.insert(cur, step);
                let Some(j_idx) = parent_joint.get(cur).copied().flatten() else {
                    break;
                };
                let Some(joint) = self.model.joints.get(j_idx) else {
                    break;
                };
                let Some(&next) = link_index.get(joint.parent.as_str()) else {
                    break;
                };
                cur = next;
                step = step
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("URDF cycle check depth overflowed"))?;
                if step > link_count {
                    break;
                }
            }
        }

        // Build adjacency list from accepted tree edges.
        let mut children: Vec<Vec<(usize, usize)>> =
            ctx.alloc_filled(link_count, Vec::new(), "urdf child adjacency")?;
        for (child_idx, maybe_j) in parent_joint.iter().enumerate() {
            if let Some(j_idx) = *maybe_j {
                if let Some(joint) = self.model.joints.get(j_idx) {
                    if let Some(&parent_idx) = link_index.get(joint.parent.as_str()) {
                        if let Some(list) = children.get_mut(parent_idx) {
                            list.push((child_idx, j_idx));
                        }
                    }
                }
            }
        }

        let roots: Vec<usize> = parent_joint
            .iter()
            .enumerate()
            .filter_map(|(i, pj)| pj.is_none().then_some(i))
            .collect();

        // BFS topological propagation of world poses.
        let mut world_poses = ctx.alloc_filled(link_count, Pose::default(), "urdf world poses")?;
        let mut queue: VecDeque<usize> = roots.iter().copied().collect();
        while let Some(parent_idx) = queue.pop_front() {
            if !budget.charge() {
                return Err(CodecError::malformed(format!(
                    "URDF pose propagation exceeds work budget of {MAX_GRAPH_WORK} steps"
                )));
            }
            let Some(&parent_pose) = world_poses.get(parent_idx) else {
                continue;
            };
            let Some(child_list) = children.get(parent_idx) else {
                continue;
            };
            for &(child_idx, j_idx) in child_list {
                if let Some(joint) = self.model.joints.get(j_idx) {
                    if let Some(slot) = world_poses.get_mut(child_idx) {
                        *slot = parent_pose.then(&joint.origin);
                    }
                    queue.push_back(child_idx);
                }
            }
        }

        let active_joints: Vec<usize> = active_set.into_iter().collect();
        Ok(KinematicTree {
            world_poses,
            roots,
            active_joints,
        })
    }

    fn lower_materials(&mut self) {
        for (name, mat) in &self.model.materials {
            if mat.rgba.is_none() {
                continue;
            }
            let app_id = ids::appearance(&format!("mat_{name}"));
            let mut app = Appearance::new(app_id.clone());
            app.name = Some(name.clone());
            app.schema = Some("urdf:material".to_owned());
            if let Some(rgba) = mat.rgba {
                app.base_color = color_from_rgba(rgba);
            }
            self.material_appearances.insert(name.clone(), app_id);
            self.ir.model.appearances.push(app);
        }
    }

    fn resolve_visual_appearance(
        &mut self,
        visual: &UrdfVisual,
        link_name: &str,
    ) -> Option<cadmpeg_ir::ids::AppearanceId> {
        if let Some(ref mat_name) = visual.material_ref {
            if let Some(existing) = self.material_appearances.get(mat_name) {
                return Some(existing.clone());
            }
            if let Some(mat) = self.model.materials.get(mat_name) {
                if mat.has_texture {
                    // External texture loss already emitted during parsing.
                    return None;
                }
            } else if visual.inline_rgba.is_none() {
                self.losses
                    .push(UrdfLossCode::InvalidAttribute.note(format!(
                    "<visual> on link \"{link_name}\" references undefined material \"{mat_name}\""
                )));
                return None;
            }
        }
        if let Some(rgba) = visual.inline_rgba {
            let key = rgba.map(|c| c.clamp(0.0, 1.0).to_bits());
            if let Some(existing) = self.rgba_appearances.get(&key) {
                return Some(existing.clone());
            }
            let color = color_from_rgba(rgba)?;
            let idx = self.rgba_appearances.len();
            let app_id = ids::appearance(&format!("rgba_{idx}"));
            let app = Appearance::of_color(app_id.clone(), "urdf:rgba", color);
            self.ir.model.appearances.push(app);
            self.rgba_appearances.insert(key, app_id.clone());
            return Some(app_id);
        }
        None
    }

    fn lower_inertial(
        &mut self,
        idx: usize,
        label: &str,
        occ_id: &cadmpeg_ir::ids::OccurrenceId,
        inertial: UrdfInertial,
    ) -> Result<(), CodecError> {
        let mass = inertial.mass.and_then(PositiveReal::new);
        let com = held(
            self.losses,
            point_mm(inertial.center.pos),
            format_args!("the centre of mass of link `{label}`"),
        );
        let inertia = match inertial.moments {
            Some(m) => {
                let converted = [
                    NonNegativeReal::new(m[0] * KG_MM2_PER_KG_M2),
                    NonNegativeReal::new(m[1] * KG_MM2_PER_KG_M2),
                    NonNegativeReal::new(m[2] * KG_MM2_PER_KG_M2),
                ];
                let converted = match converted {
                    [Some(i0), Some(i1), Some(i2)] => Some([i0, i1, i2]),
                    _ => None,
                };
                match held(
                    self.losses,
                    converted,
                    format_args!("the inertia of link `{label}`"),
                ) {
                    Some(moments) => {
                        let q = inertial.center.quat;
                        let is_identity = (q[0] - 1.0).abs() < IDENTITY_QUAT_TOL
                            && q[1].abs() < IDENTITY_QUAT_TOL
                            && q[2].abs() < IDENTITY_QUAT_TOL
                            && q[3].abs() < IDENTITY_QUAT_TOL;
                        let axes = if is_identity {
                            None
                        } else {
                            Some(pose_to_transform_mm(&Pose {
                                pos: [0.0; 3],
                                quat: q,
                            })?)
                        };
                        Some(PrincipalInertia {
                            axes,
                            ..PrincipalInertia::new(moments)
                        })
                    }
                    None => None,
                }
            }
            None => None,
        };
        let mut mp = MassProperties::new(
            ids::mass_properties(idx, label),
            PhysicsTarget::Occurrence {
                occurrence: occ_id.clone(),
            }
            .into(),
        );
        mp.mass = mass;
        mp.center_of_mass = com;
        mp.inertia = inertia;
        self.ir.model.mass_properties.push(mp);
        Ok(())
    }

    fn lower_link_geometry(
        &mut self,
        def_id: &cadmpeg_ir::ids::ProductDefinitionId,
        link: &UrdfLink,
    ) -> Result<(), CodecError> {
        for visual in &link.visuals {
            self.lower_visual(def_id, &link.name, visual)?;
        }
        for collision in &link.collisions {
            self.lower_collision(def_id, &link.name, collision)?;
        }
        Ok(())
    }

    fn next_geom_idx(&mut self) -> Result<usize, CodecError> {
        let idx = self.geom_counter;
        self.geom_counter = self
            .geom_counter
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("URDF geometry count overflowed"))?;
        Ok(idx)
    }

    fn lower_visual(
        &mut self,
        def_id: &cadmpeg_ir::ids::ProductDefinitionId,
        link_name: &str,
        visual: &UrdfVisual,
    ) -> Result<(), CodecError> {
        let (verts, faces) = match &visual.geometry {
            UrdfGeometry::Box { size } => build_box_mesh(*size, &visual.origin),
            UrdfGeometry::Cylinder { radius, length } => {
                build_cylinder_mesh(*radius, *length * 0.5, &visual.origin)
            }
            UrdfGeometry::Sphere { radius } => build_sphere_mesh(*radius, &visual.origin),
        };
        let geom_idx = self.next_geom_idx()?;
        let label = visual
            .name
            .clone()
            .unwrap_or_else(|| format!("{link_name}_visual_{geom_idx}"));
        let color = visual.inline_rgba.or_else(|| {
            visual
                .material_ref
                .as_deref()
                .and_then(|name| self.model.materials.get(name))
                .and_then(|mat| mat.rgba)
        });
        let tess_id = self.push_mesh_tessellation(MeshSpec {
            geom_idx,
            label: &label,
            def_id,
            vertices_mm: verts,
            triangles: faces,
            color,
            visible: true,
        });
        if let Some(tess_id) = tess_id {
            if let Some(app_id) = self.resolve_visual_appearance(visual, link_name) {
                self.push_appearance_binding(AppearanceTarget::Tessellation(tess_id), app_id)?;
            }
        }
        Ok(())
    }

    fn lower_collision(
        &mut self,
        def_id: &cadmpeg_ir::ids::ProductDefinitionId,
        link_name: &str,
        collision: &UrdfCollision,
    ) -> Result<(), CodecError> {
        let geom_idx = self.next_geom_idx()?;
        let label = collision
            .name
            .clone()
            .unwrap_or_else(|| format!("{link_name}_collision_{geom_idx}"));
        let target = PhysicsTarget::Definition {
            definition: def_id.clone(),
        };

        match &collision.geometry {
            UrdfGeometry::Box { size } => {
                let placement = pose_to_transform_mm(&collision.origin)?;
                let [x, y, z] = size.map(|s| PositiveReal::new(s * MM_PER_M));
                if let Some(size) = held(
                    self.losses,
                    x.zip(y).zip(z).map(|((x, y), z)| [x, y, z]),
                    format_args!("the size of collision `{label}`"),
                ) {
                    self.ir.model.colliders.push(Collider::new(
                        ids::collider(geom_idx, &label),
                        target.into(),
                        ColliderShape::Cuboid { placement, size },
                        true,
                    ));
                }
            }
            UrdfGeometry::Sphere { radius } => {
                if let Some((center, r)) = held(
                    self.losses,
                    point_mm(collision.origin.pos).zip(PositiveReal::new(*radius * MM_PER_M)),
                    format_args!("the sphere of collision `{label}`"),
                ) {
                    self.ir.model.colliders.push(Collider::new(
                        ids::collider(geom_idx, &label),
                        target.into(),
                        ColliderShape::Sphere { center, radius: r },
                        true,
                    ));
                }
            }
            UrdfGeometry::Cylinder { radius, length } => {
                let (verts, faces) = build_cylinder_mesh(*radius, *length * 0.5, &collision.origin);
                let tess_id = self.push_mesh_tessellation(MeshSpec {
                    geom_idx,
                    label: &label,
                    def_id,
                    vertices_mm: verts,
                    triangles: faces,
                    color: None,
                    visible: false,
                });
                if tess_id.is_some() {
                    self.ir.model.colliders.push(Collider::new(
                        ids::collider(geom_idx, &label),
                        target.into(),
                        ColliderShape::ConvexHull,
                        true,
                    ));
                }
            }
        }
        Ok(())
    }

    fn push_mesh_tessellation(
        &mut self,
        spec: MeshSpec<'_>,
    ) -> Option<cadmpeg_ir::ids::TessellationId> {
        let MeshSpec {
            geom_idx,
            label,
            def_id,
            vertices_mm,
            triangles,
            color,
            visible,
        } = spec;
        if vertices_mm.is_empty() || triangles.is_empty() {
            return None;
        }
        let points: Vec<Point3> = vertices_mm
            .into_iter()
            .map(|p| Point3::new(p[0], p[1], p[2]))
            .collect();
        let tess_id = ids::tessellation(geom_idx, label);
        let mesh = TessellationMesh::List {
            vertices: points,
            triangles,
        };
        let Ok(mut tess) = Tessellation::new(tess_id.clone(), mesh, Vec::new()) else {
            self.losses
                .push(UrdfLossCode::UnsupportedElement.note(format!(
                    "geometry \"{label}\" produced an invalid triangle mesh"
                )));
            return None;
        };
        tess.of = Meshed::Definition {
            definition: def_id.clone(),
            name: NonBlankString::new(label.to_owned()),
            color: color.and_then(color_from_rgba),
            visible: Some(visible),
        };
        self.ir.model.tessellations.push(tess);
        Some(tess_id)
    }

    fn push_appearance_binding(
        &mut self,
        target: AppearanceTarget,
        appearance: cadmpeg_ir::ids::AppearanceId,
    ) -> Result<(), CodecError> {
        let idx = self.binding_counter;
        self.binding_counter = self
            .binding_counter
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("URDF binding count overflowed"))?;
        self.ir
            .model
            .appearance_bindings
            .push(AppearanceBinding::new(
                ids::appearance_binding(idx),
                target,
                appearance,
            ));
        Ok(())
    }

    fn lower_joint(
        &mut self,
        j_idx: usize,
        j: &UrdfJoint,
        parent_occ: cadmpeg_ir::ids::OccurrenceId,
        child_occ: cadmpeg_ir::ids::OccurrenceId,
    ) -> Result<FeatureId, CodecError> {
        let fid = ids::feature(&format!("joint_{j_idx}_{}", j.name));
        let (f_parent_pose, f_child_pose) = match j.kind {
            UrdfJointKind::Fixed | UrdfJointKind::Floating => (j.origin, Pose::default()),
            UrdfJointKind::Revolute
            | UrdfJointKind::Continuous
            | UrdfJointKind::Prismatic
            | UrdfJointKind::Planar => {
                let z_quat = math::quat_from_zaxis(j.axis).unwrap_or([1.0, 0.0, 0.0, 0.0]);
                let f_child = Pose {
                    pos: [0.0; 3],
                    quat: z_quat,
                };
                (j.origin.then(&f_child), f_child)
            }
        };

        let (motion, drive_axis, limits, drives) = build_joint_spec(j, self.losses);
        let mut joint = Joint::new(
            [
                connector(parent_occ, pose_to_transform_mm(&f_parent_pose)?),
                connector(child_occ, pose_to_transform_mm(&f_child_pose)?),
            ],
            JointKind::Motion {
                motion,
                axes: None,
                offset: JointOffset::new(),
                limits,
                drives,
            },
        );
        populate_joint_native_options(&mut joint.native_options, j);

        let mut feature = Feature::new(
            fid.clone(),
            FeatureDefinition::new(FeatureOperation::Joint(Box::new(joint))),
        );
        feature.name = Some(j.name.clone());
        self.joint_features.push(feature);

        if let Some(axis) = drive_axis {
            self.joint_lookup.insert(
                j.name.clone(),
                JointRecord {
                    feature_id: fid.clone(),
                    is_rotation: matches!(
                        j.kind,
                        UrdfJointKind::Revolute | UrdfJointKind::Continuous
                    ),
                    drive_axis: axis,
                },
            );
        }
        Ok(fid)
    }

    fn lower_mimics(&mut self, active_joints: &[usize]) {
        for &j_idx in active_joints {
            let Some(j) = self.model.joints.get(j_idx) else {
                continue;
            };
            let Some(ref mimic) = j.mimic else {
                continue;
            };
            let Some(follower) = self.joint_lookup.get(&j.name).cloned() else {
                self.losses.push(UrdfLossCode::InvalidGraph.note(format!(
                    "<joint name=\"{}\"> <mimic> requires a revolute, continuous, or prismatic joint",
                    j.name
                )));
                continue;
            };
            let Some(leader) = self.joint_lookup.get(&mimic.joint).cloned() else {
                self.losses.push(UrdfLossCode::InvalidGraph.note(format!(
                    "<joint name=\"{}\"> <mimic joint=\"{}\"> does not name a decoded 1-DOF joint",
                    j.name, mimic.joint
                )));
                continue;
            };
            if leader.feature_id == follower.feature_id {
                self.losses.push(UrdfLossCode::InvalidGraph.note(format!(
                    "<joint name=\"{}\"> <mimic> cannot reference itself",
                    j.name
                )));
                continue;
            }

            let unit_follower = if follower.is_rotation { 1.0 } else { MM_PER_M };
            let unit_leader = if leader.is_rotation { 1.0 } else { MM_PER_M };
            let Some(ratio) = FiniteReal::new(mimic.multiplier * unit_follower / unit_leader)
            else {
                self.losses
                    .push(UrdfLossCode::InvalidAttribute.note(format!(
                        "<joint name=\"{}\"> <mimic> produced non-finite ratio",
                        j.name
                    )));
                continue;
            };
            let Some(offset) = FiniteReal::new(mimic.offset * unit_follower) else {
                self.losses
                    .push(UrdfLossCode::InvalidAttribute.note(format!(
                        "<joint name=\"{}\"> <mimic> produced non-finite offset",
                        j.name
                    )));
                continue;
            };

            let picks = vec![
                Picked::new(PickTarget::Feature(leader.feature_id)),
                Picked::new(PickTarget::Feature(follower.feature_id)),
            ];
            let Ok(selection) = Selection::named(Anchor::Current, picks) else {
                continue;
            };
            let joint = Joint::new(
                [
                    JointConnector::on_component(None, Anchor::Current, Transform::identity()),
                    JointConnector::on_component(None, Anchor::Current, Transform::identity()),
                ],
                JointKind::Coupling {
                    coupling: Coupling::Linear {
                        axes: [leader.drive_axis, follower.drive_axis],
                        ratio,
                        offset,
                    },
                    joints: Some(selection),
                },
            );
            let fid = ids::feature(&format!("mimic_{j_idx}_{}_{}", j.name, mimic.joint));
            let mut feature = Feature::new(
                fid,
                FeatureDefinition::new(FeatureOperation::Joint(Box::new(joint))),
            );
            feature.name = Some(format!("mimic_{}_{}", j.name, mimic.joint));
            self.joint_features.push(feature);
        }
    }
}

fn build_joint_spec(
    j: &UrdfJoint,
    losses: &mut Vec<LossNote>,
) -> (
    JointMotion,
    Option<DriveAxis>,
    Vec<AxisLimits>,
    Vec<JointDrive>,
) {
    let mut limits = Vec::new();
    let mut drives = Vec::new();

    let (motion, drive_axis, is_rotation) = match j.kind {
        UrdfJointKind::Revolute => {
            if let Some(lim) = j.limit {
                if let (Some(lo), Some(hi)) = (lim.lower, lim.upper) {
                    if let Some(bounds) = Bounds::literal(Angle::new(lo), Angle::new(hi))
                        .ok()
                        .flatten()
                    {
                        limits.push(AxisLimits::Rotation {
                            axis: FrameAxis::Z,
                            limits: Some(bounds),
                            rest: None,
                        });
                    }
                }
            }
            (
                JointMotion::Revolute { axis: FrameAxis::Z },
                Some(DriveAxis::Rotation { axis: FrameAxis::Z }),
                true,
            )
        }
        UrdfJointKind::Continuous => (
            JointMotion::Revolute { axis: FrameAxis::Z },
            Some(DriveAxis::Rotation { axis: FrameAxis::Z }),
            true,
        ),
        UrdfJointKind::Prismatic => {
            if let Some(lim) = j.limit {
                if let (Some(lo), Some(hi)) = (lim.lower, lim.upper) {
                    if let Some(bounds) = held(
                        losses,
                        Bounds::literal(Length::new(lo * MM_PER_M), Length::new(hi * MM_PER_M))
                            .ok()
                            .flatten(),
                        format_args!("the limits of joint `{}`", j.name),
                    ) {
                        limits.push(AxisLimits::Translation {
                            axis: FrameAxis::Z,
                            limits: Some(bounds),
                            rest: None,
                        });
                    }
                }
            }
            (
                JointMotion::Slider { axis: FrameAxis::Z },
                Some(DriveAxis::Translation { axis: FrameAxis::Z }),
                false,
            )
        }
        UrdfJointKind::Fixed => (JointMotion::Rigid, None, false),
        UrdfJointKind::Planar => (JointMotion::Planar { axis: FrameAxis::Z }, None, false),
        UrdfJointKind::Floating => {
            let native = NonBlankString::new("urdf:floating".to_owned());
            let motion = native.map_or(JointMotion::Rigid, JointMotion::Native);
            (motion, None, false)
        }
    };

    if let (Some(axis), Some(dyn_params)) = (drive_axis, j.dynamics) {
        if dyn_params.damping < 0.0 {
            losses.push(UrdfLossCode::InvalidAttribute.note(format!(
                "the damping of joint `{}` is negative and is not transferred as a drive",
                j.name
            )));
        } else if dyn_params.damping > 0.0 {
            // Exact inverse of cadmpeg-mechanism/src/robot/joint.rs `Drive::of`.
            let scale = if is_rotation { KG_MM2_PER_KG_M2 } else { 1.0 };
            if let Some(damping) = held(
                losses,
                NonNegativeReal::new(dyn_params.damping * scale),
                format_args!("the damping of joint `{}`", j.name),
            ) {
                drives.push(JointDrive {
                    target_position: FiniteReal::new(0.0),
                    target_velocity: FiniteReal::new(0.0),
                    stiffness: NonNegativeReal::new(0.0),
                    damping: Some(damping),
                    max_force: None,
                    ..JointDrive::new(axis, DriveMode::Force)
                });
            }
        }
    }

    (motion, drive_axis, limits, drives)
}

fn populate_joint_native_options(options: &mut NativeOptions, j: &UrdfJoint) {
    let codec = cadmpeg_ir::codec_id!("urdf");
    let mut insert = |key: &str, val: f64| {
        if val != 0.0 {
            if let (Some(name), Some(real)) = (CodecName::new(&codec, key), FiniteReal::new(val)) {
                options.insert(name, NativeOption::Real(Dimension::Literal(real)));
            }
        }
    };
    if let Some(lim) = j.limit {
        if let Some(effort) = lim.effort {
            insert("effort", effort);
        }
        if let Some(velocity) = lim.velocity {
            insert("velocity", velocity);
        }
    }
    if let Some(dyn_params) = j.dynamics {
        insert("damping", dyn_params.damping);
        insert("friction", dyn_params.friction);
    }
}

fn connector(occ: cadmpeg_ir::ids::OccurrenceId, frame: Transform) -> JointConnector {
    let path: OccurrencePath = [occ].into_iter().collect();
    JointConnector::on_component(Some(path), Anchor::Current, frame)
}

fn pose_to_transform_mm(pose: &Pose) -> Result<Transform, CodecError> {
    let r = math::mat3_rows_from_quat(pose.quat);
    let rows = [
        [r[0][0], r[0][1], r[0][2], pose.pos[0] * MM_PER_M],
        [r[1][0], r[1][1], r[1][2], pose.pos[1] * MM_PER_M],
        [r[2][0], r[2][1], r[2][2], pose.pos[2] * MM_PER_M],
    ];
    Transform::affine(rows)
        .ok_or_else(|| CodecError::malformed("URDF pose produced non-finite transform"))
}

fn point_mm(p: [f64; 3]) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::new(
        p[0] * MM_PER_M,
        p[1] * MM_PER_M,
        p[2] * MM_PER_M,
    ))
}

/// `value`, made in the document units from a stated value. A value that the
/// units do not hold is not transferred and is charged.
fn held<T>(
    losses: &mut Vec<LossNote>,
    value: Option<T>,
    what: std::fmt::Arguments<'_>,
) -> Option<T> {
    if value.is_none() {
        losses.push(UrdfLossCode::InvalidAttribute.note(format!(
            "{what} has no value in the document units and is not transferred"
        )));
    }
    value
}

fn color_from_rgba(rgba: [f64; 4]) -> Option<Color> {
    Color::new(
        rgba[0].clamp(0.0, 1.0),
        rgba[1].clamp(0.0, 1.0),
        rgba[2].clamp(0.0, 1.0),
        rgba[3].clamp(0.0, 1.0),
    )
}

fn transform_point_mm(pose: &Pose, p: [f64; 3]) -> [f64; 3] {
    let w = math::vec_add(pose.pos, math::quat_rotate(pose.quat, p));
    [w[0] * MM_PER_M, w[1] * MM_PER_M, w[2] * MM_PER_M]
}

fn build_box_mesh(size: [f64; 3], pose: &Pose) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
    let hx = size[0] * 0.5;
    let hy = size[1] * 0.5;
    let hz = size[2] * 0.5;
    let corners = [
        [-hx, -hy, -hz],
        [hx, -hy, -hz],
        [hx, hy, -hz],
        [-hx, hy, -hz],
        [-hx, -hy, hz],
        [hx, -hy, hz],
        [hx, hy, hz],
        [-hx, hy, hz],
    ];
    let verts = corners
        .into_iter()
        .map(|p| transform_point_mm(pose, p))
        .collect();
    // Outward-wound triangles for the 6 box faces.
    let faces = vec![
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [2, 3, 7],
        [2, 7, 6],
        [1, 2, 6],
        [1, 6, 5],
        [3, 0, 4],
        [3, 4, 7],
    ];
    (verts, faces)
}

fn build_cylinder_mesh(
    radius: f64,
    half_length: f64,
    pose: &Pose,
) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
    let mut verts = Vec::new();
    let mut faces = Vec::new();
    verts.push(transform_point_mm(pose, [0.0, 0.0, -half_length]));
    verts.push(transform_point_mm(pose, [0.0, 0.0, half_length]));
    let seg_f = f64::from(CYLINDER_SEGMENTS);
    for i in 0..CYLINDER_SEGMENTS {
        let angle = TAU * f64::from(i) / seg_f;
        let (sin_a, cos_a) = cadmpeg_ir::math::portable::Portable::portable_sin_cos(angle);
        let x = radius * cos_a;
        let y = radius * sin_a;
        verts.push(transform_point_mm(pose, [x, y, -half_length]));
        verts.push(transform_point_mm(pose, [x, y, half_length]));
    }
    for i in 0..CYLINDER_SEGMENTS {
        let next = if i == CYLINDER_SEGMENTS - 1 {
            0
        } else if let Some(n) = i.checked_add(1) {
            n
        } else {
            break;
        };
        let (Some(i2), Some(n2)) = (i.checked_mul(2), next.checked_mul(2)) else {
            break;
        };
        let (Some(b0), Some(b1)) = (2u32.checked_add(i2), 2u32.checked_add(n2)) else {
            break;
        };
        let (Some(t0), Some(t1)) = (b0.checked_add(1), b1.checked_add(1)) else {
            break;
        };
        faces.push([b0, b1, t1]);
        faces.push([b0, t1, t0]);
        faces.push([0, b1, b0]);
        faces.push([1, t0, t1]);
    }
    (verts, faces)
}

fn build_sphere_mesh(radius: f64, pose: &Pose) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
    let mut verts = Vec::new();
    let mut faces = Vec::new();
    let lat_f = f64::from(SPHERE_LAT_SEGMENTS);
    let lon_f = f64::from(SPHERE_LON_SEGMENTS);
    for lat in 0..=SPHERE_LAT_SEGMENTS {
        let theta = PI * f64::from(lat) / lat_f;
        let (sin_t, cos_t) = cadmpeg_ir::math::portable::Portable::portable_sin_cos(theta);
        for lon in 0..SPHERE_LON_SEGMENTS {
            let phi = TAU * f64::from(lon) / lon_f;
            let (sin_p, cos_p) = cadmpeg_ir::math::portable::Portable::portable_sin_cos(phi);
            let p = [
                radius * sin_t * cos_p,
                radius * sin_t * sin_p,
                radius * cos_t,
            ];
            verts.push(transform_point_mm(pose, p));
        }
    }
    for lat in 0..SPHERE_LAT_SEGMENTS {
        let Some(row0) = lat.checked_mul(SPHERE_LON_SEGMENTS) else {
            break;
        };
        let Some(row1) = lat
            .checked_add(1)
            .and_then(|r| r.checked_mul(SPHERE_LON_SEGMENTS))
        else {
            break;
        };
        for lon in 0..SPHERE_LON_SEGMENTS {
            let next = if lon == SPHERE_LON_SEGMENTS - 1 {
                0
            } else if let Some(n) = lon.checked_add(1) {
                n
            } else {
                break;
            };
            let (Some(a), Some(b), Some(c), Some(d)) = (
                row0.checked_add(lon),
                row0.checked_add(next),
                row1.checked_add(lon),
                row1.checked_add(next),
            ) else {
                break;
            };
            if lat > 0 {
                faces.push([a, c, b]);
            }
            if lat < SPHERE_LAT_SEGMENTS - 1 {
                faces.push([b, c, d]);
            }
        }
    }
    (verts, faces)
}
