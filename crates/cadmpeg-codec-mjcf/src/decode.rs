// SPDX-License-Identifier: Apache-2.0
//! Lowers a parsed [`MjcfModel`] into neutral [`CadIr`].
//!
//! MJCF uses metres, kilograms, seconds, and radians. Canonical CADIR uses
//! millimetres, kilograms, seconds, and radians, so lengths scale by `1e3` and
//! moments of inertia scale by `1e6`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, TAU};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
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
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::physics::{
    Articulation, Collider, ColliderShape, MassProperties, PhysicalMaterial, PhysicsScene,
    PhysicsTarget, PrincipalInertia, RigidBody,
};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    Angle, FinitePoint3, FiniteReal, Length, NonNegativeReal, PositiveReal, UnitVector3,
};
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, ExternalDocument, SourceFidelity, SourceMeta};

use crate::cameras_sites;
use crate::dialect;
use crate::ids;
use crate::inertia::{self, InertiaOutcome};
use crate::loss::MjcfLossCode;
use crate::math::{self, Pose};
use crate::parse::{
    self, MjcfActuator, MjcfActuatorKind, MjcfBody, MjcfEquality, MjcfGeom, MjcfGeomShape,
    MjcfInertial, MjcfJoint, MjcfJointKind, MjcfModel,
};

const MM_PER_M: f64 = cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get();
const KG_MM2_PER_KG_M2: f64 = 1_000_000.0;
const CYLINDER_SEGMENTS: u32 = 24;
const ELLIPSOID_LON_SEGMENTS: u32 = 16;
const ELLIPSOID_LAT_SEGMENTS: u32 = 10;
const HIDDEN_GROUP: u8 = 3;
/// Tolerance for treating an inertial quaternion as the identity rotation.
const IDENTITY_QUAT_TOL: f64 = 1e-9;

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
    is_hinge: bool,
    ref_val: f64,
    drive_axis: DriveAxis,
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

    let mut lower = Lowerer::new(&model, &mut ir, &mut losses);
    lower.run()?;
    ir.finalize();

    let mut body = DecodeBody::new(DecodeTransfer::at(
        ctx.depth(),
        ir.has_transferred_geometry(),
    ));
    body.losses = losses;
    Ok(Decoded {
        ir,
        source_fidelity: SourceFidelity::for_root(root),
        body,
    })
}

struct Lowerer<'m, 'i, 'l> {
    model: &'m MjcfModel,
    ir: &'i mut CadIr,
    losses: &'l mut Vec<LossNote>,
    geom_counter: usize,
    binding_counter: usize,
    rgba_appearances: BTreeMap<[u64; 4], cadmpeg_ir::ids::AppearanceId>,
    material_appearances: BTreeMap<String, cadmpeg_ir::ids::AppearanceId>,
    bound_definitions: BTreeSet<String>,
    actuators_by_joint: BTreeMap<String, Vec<&'m MjcfActuator>>,
    joint_lookup: BTreeMap<String, JointRecord>,
    joint_features: Vec<Feature>,
    body_defs: Vec<cadmpeg_ir::ids::ProductDefinitionId>,
    body_occs: Vec<cadmpeg_ir::ids::OccurrenceId>,
    body_lookup: BTreeMap<String, usize>,
    resolved_inertials: Vec<Option<MjcfInertial>>,
}

impl<'m, 'i, 'l> Lowerer<'m, 'i, 'l> {
    fn new(model: &'m MjcfModel, ir: &'i mut CadIr, losses: &'l mut Vec<LossNote>) -> Self {
        let mut actuators_by_joint: BTreeMap<String, Vec<&'m MjcfActuator>> = BTreeMap::new();
        for act in &model.actuators {
            actuators_by_joint
                .entry(act.joint.clone())
                .or_default()
                .push(act);
        }
        Self {
            model,
            ir,
            losses,
            geom_counter: 0,
            binding_counter: 0,
            rgba_appearances: BTreeMap::new(),
            material_appearances: BTreeMap::new(),
            bound_definitions: BTreeSet::new(),
            actuators_by_joint,
            joint_lookup: BTreeMap::new(),
            joint_features: Vec::new(),
            body_defs: Vec::new(),
            body_occs: Vec::new(),
            body_lookup: BTreeMap::new(),
            resolved_inertials: Vec::new(),
        }
    }

    fn run(&mut self) -> Result<(), CodecError> {
        self.lower_scene();
        self.lower_materials();

        let root_id = ids::root_definition();
        let mut root_def = ProductDefinition::root(root_id.clone(), ExternalDocument::default());
        root_def.kind = Some(ProductDefinitionKind::Assembly);
        root_def.source_name = self.model.name.clone().filter(|n| !n.trim().is_empty());

        // Lower fixed world geoms directly onto the root definition.
        for geom in &self.model.fixed_geoms {
            self.lower_geom(&root_id, geom)?;
        }

        // Create a ProductDefinition and Occurrence (in world coordinates, mm)
        // for every MJCF body.
        for (idx, body) in self.model.bodies.iter().enumerate() {
            let label = body.name.clone().unwrap_or_else(|| format!("body_{idx}"));
            let def_id = ids::body_definition(idx, &label);
            let occ_id = ids::occurrence(idx, &label);

            let mut def =
                ProductDefinition::new(def_id.clone(), cadmpeg_ir::products::Storage::Embedded);
            def.kind = Some(ProductDefinitionKind::Part);
            def.source_name = Some(label.clone());

            for geom in &body.geoms {
                self.lower_geom(&def_id, geom)?;
            }
            self.ir.model.product_definitions.push(def);

            let mut occ = Occurrence::new(
                occ_id.clone(),
                def_id.clone(),
                Some(pose_to_transform_mm(&body.world_pose)?),
            );
            occ.name = Some(label.clone());
            self.ir.model.occurrences.push(occ);
            root_def.occurrences.push(occ_id.clone());

            self.body_defs.push(def_id);
            self.body_occs.push(occ_id.clone());
            if let Some(name) = &body.name {
                self.body_lookup.insert(name.clone(), idx);
            }

            let inertial_outcome = inertia::resolve_body_inertial(
                body,
                self.model.compiler.inertiafromgeom,
                self.model.compiler.inertiagrouprange,
                &self.model.meshes,
            );
            match inertial_outcome {
                InertiaOutcome::Explicit(inertial) | InertiaOutcome::Derived(inertial) => {
                    self.lower_inertial(idx, &label, &occ_id, inertial)?;
                    self.resolved_inertials.push(Some(inertial));
                }
                InertiaOutcome::Failed => {
                    self.losses
                        .push(MjcfLossCode::InertiaNotDerived.note(format!(
                            "body \"{label}\" mass and inertia could not be derived from its geoms"
                        )));
                    self.resolved_inertials.push(None);
                }
                InertiaOutcome::None => {
                    self.resolved_inertials.push(None);
                }
            }
        }

        self.ir.model.product_definitions.insert(0, root_def);

        // Lower kinematic hierarchy, rigid bodies, articulations, and joints.
        let mut grounded_occs = Vec::new();
        for (idx, body) in self.model.bodies.iter().enumerate() {
            let label = body.name.clone().unwrap_or_else(|| format!("body_{idx}"));
            let Some(occ_id) = self.body_occs.get(idx).cloned() else {
                continue;
            };
            let is_world_child = body.parent.is_none();
            let has_free = body.joints.iter().any(|j| j.kind == MjcfJointKind::Free);
            let non_free_count = body
                .joints
                .iter()
                .filter(|j| j.kind != MjcfJointKind::Free)
                .count();

            if is_world_child && body.joints.is_empty() {
                grounded_occs.push(occ_id);
                continue;
            }

            // Moving body: emit RigidBody record.
            self.ir.model.rigid_bodies.push(RigidBody::new(
                ids::rigid_body(idx, &label),
                PhysicsTarget::Occurrence {
                    occurrence: occ_id.clone(),
                }
                .into(),
                false,
                true,
                false,
            ));

            if is_world_child && has_free {
                self.ir.model.articulations.push(Articulation {
                    id: ids::articulation(idx, &label),
                    root: PhysicsTarget::Occurrence { occurrence: occ_id }.into(),
                    joint: None,
                });
                continue;
            }

            let created_joint_ids = self.lower_body_joints(idx, &label, body, non_free_count)?;
            if is_world_child {
                self.ir.model.articulations.push(Articulation {
                    id: ids::articulation(idx, &label),
                    root: PhysicsTarget::Occurrence { occurrence: occ_id }.into(),
                    joint: created_joint_ids.into_iter().next(),
                });
            }
        }

        // Ground static direct children of <worldbody>.
        if !grounded_occs.is_empty() {
            let scope = self.ir.scope_entry(&root_id);
            for occ_id in grounded_occs {
                scope.occurrences.entry(occ_id).or_default().grounded = Some(true);
            }
        }

        // Lower <equality> couplings and closed-loop constraints.
        self.lower_equalities()?;

        if !self.joint_features.is_empty() {
            let features = std::mem::take(&mut self.joint_features);
            self.ir
                .add_scope_group(&root_id, ids::container("joints"), features);
        }

        // Lower <camera> saved views, <site> datum frames, and structured metadata.
        cameras_sites::lower_cameras(self.model, &self.resolved_inertials, self.ir, self.losses);
        cameras_sites::lower_sites(self.model, &root_id, self.ir);
        cameras_sites::lower_structured_attributes(self.model, self.ir);

        Ok(())
    }

    fn lower_scene(&mut self) {
        let g = self.model.gravity;
        let mag_m = math::vec_norm(g);
        let dir =
            math::vec_normalize(g).and_then(|u| UnitVector3::new(Vector3::new(u[0], u[1], u[2])));
        let mag_mm = held(
            self.losses,
            NonNegativeReal::new(mag_m * MM_PER_M),
            format_args!("the magnitude of the gravity"),
        );
        self.ir.model.physics_scenes.push(PhysicsScene {
            name: self.model.name.clone().filter(|n| !n.trim().is_empty()),
            gravity_direction: dir,
            gravity_magnitude: mag_mm,
            ..PhysicsScene::new(ids::physics_scene())
        });
    }

    fn lower_materials(&mut self) {
        for (name, mat) in &self.model.materials {
            let app_id = ids::appearance(&format!("mat_{name}"));
            let mut app = Appearance::new(app_id.clone());
            app.name = Some(name.clone());
            app.schema = Some("mjcf:material".to_owned());
            if let Some(rgba) = mat.rgba {
                app.base_color = color_from_rgba(rgba);
            }
            for (prop_key, val) in [
                ("specular", mat.specular),
                ("shininess", mat.shininess),
                ("reflectance", mat.reflectance),
                ("emission", mat.emission),
            ] {
                if let (Some(key), Some(real)) = (
                    NonBlankString::new(prop_key.to_owned()),
                    val.and_then(FiniteReal::new),
                ) {
                    app.properties.insert(key, real);
                }
            }
            self.material_appearances.insert(name.clone(), app_id);
            self.ir.model.appearances.push(app);
        }
    }

    fn resolve_appearance(
        &mut self,
        material: Option<&str>,
        rgba: Option<[f64; 4]>,
    ) -> Option<cadmpeg_ir::ids::AppearanceId> {
        if let Some(rgba) = rgba {
            let key = rgba.map(|c| c.clamp(0.0, 1.0).to_bits());
            if let Some(existing) = self.rgba_appearances.get(&key) {
                return Some(existing.clone());
            }
            let color = color_from_rgba(rgba)?;
            let idx = self.rgba_appearances.len();
            let app_id = ids::appearance(&format!("rgba_{idx}"));
            let app = Appearance::of_color(app_id.clone(), "mjcf:rgba", color);
            self.ir.model.appearances.push(app);
            self.rgba_appearances.insert(key, app_id.clone());
            return Some(app_id);
        }
        material.and_then(|name| self.material_appearances.get(name).cloned())
    }

    fn lower_inertial(
        &mut self,
        idx: usize,
        label: &str,
        occ_id: &cadmpeg_ir::ids::OccurrenceId,
        inertial: MjcfInertial,
    ) -> Result<(), CodecError> {
        let mass = PositiveReal::new(inertial.mass);
        let com = held(
            self.losses,
            point_mm(inertial.center.pos),
            format_args!("the centre of mass of body `{label}`"),
        );
        let moments = [
            NonNegativeReal::new(inertial.moments[0] * KG_MM2_PER_KG_M2),
            NonNegativeReal::new(inertial.moments[1] * KG_MM2_PER_KG_M2),
            NonNegativeReal::new(inertial.moments[2] * KG_MM2_PER_KG_M2),
        ];
        let moments = match moments {
            [Some(i0), Some(i1), Some(i2)] => Some([i0, i1, i2]),
            _ => None,
        };
        let inertia = match held(
            self.losses,
            moments,
            format_args!("the inertia of body `{label}`"),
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

    fn lower_geom(
        &mut self,
        def_id: &cadmpeg_ir::ids::ProductDefinitionId,
        geom: &MjcfGeom,
    ) -> Result<(), CodecError> {
        let geom_idx = self.geom_counter;
        self.geom_counter = self
            .geom_counter
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("MJCF geom count overflowed"))?;
        let label = geom
            .name
            .clone()
            .unwrap_or_else(|| format!("geom_{geom_idx}"));
        let enabled = geom.contype != 0 || geom.conaffinity != 0;
        let visible = geom.group != HIDDEN_GROUP;

        let material_id = geom.friction.and_then(|mu| {
            let friction = NonNegativeReal::new(mu)?;
            let id = ids::physical_material(geom_idx);
            self.ir.model.physical_materials.push(PhysicalMaterial {
                static_friction: Some(friction),
                dynamic_friction: Some(friction),
                ..PhysicalMaterial::new(id.clone())
            });
            Some(id)
        });

        let color = geom.rgba.or_else(|| {
            geom.material
                .as_deref()
                .and_then(|m| self.model.materials.get(m))
                .and_then(|m| m.rgba)
        });
        let app_id = self.resolve_appearance(geom.material.as_deref(), geom.rgba);

        let target = PhysicsTarget::Definition {
            definition: def_id.clone(),
        };

        let mut emitted_tess = None;

        match &geom.shape {
            MjcfGeomShape::Box { half_extents } => {
                let placement = pose_to_transform_mm(&geom.pose)?;
                let [x, y, z] = half_extents.map(|h| PositiveReal::new(h * 2.0 * MM_PER_M));
                if let Some(size) = held(
                    self.losses,
                    x.zip(y).zip(z).map(|((x, y), z)| [x, y, z]),
                    format_args!("the size of geom `{label}`"),
                ) {
                    let col_id = ids::collider(geom_idx, &label);
                    self.ir.model.colliders.push(Collider {
                        material: material_id,
                        ..Collider::new(
                            col_id,
                            target.into(),
                            ColliderShape::Cuboid { placement, size },
                            enabled,
                        )
                    });
                }
            }
            MjcfGeomShape::Sphere { radius } => {
                if let Some((center, r)) = held(
                    self.losses,
                    point_mm(geom.pose.pos).zip(PositiveReal::new(*radius * MM_PER_M)),
                    format_args!("the sphere of geom `{label}`"),
                ) {
                    let col_id = ids::collider(geom_idx, &label);
                    self.ir.model.colliders.push(Collider {
                        material: material_id,
                        ..Collider::new(
                            col_id,
                            target.into(),
                            ColliderShape::Sphere { center, radius: r },
                            enabled,
                        )
                    });
                }
            }
            MjcfGeomShape::Capsule {
                radius,
                half_length,
            } => {
                let (p1, p2) = match geom.fromto {
                    Some(ft) => ([ft[0], ft[1], ft[2]], [ft[3], ft[4], ft[5]]),
                    None => {
                        let offset = math::quat_rotate(geom.pose.quat, [0.0, 0.0, *half_length]);
                        (
                            math::vec_sub(geom.pose.pos, offset),
                            math::vec_add(geom.pose.pos, offset),
                        )
                    }
                };
                if let Some(((start, end), r)) = held(
                    self.losses,
                    point_mm(p1)
                        .zip(point_mm(p2))
                        .zip(PositiveReal::new(*radius * MM_PER_M)),
                    format_args!("the capsule of geom `{label}`"),
                ) {
                    if start.get() != end.get() {
                        let col_id = ids::collider(geom_idx, &label);
                        self.ir.model.colliders.push(Collider {
                            material: material_id,
                            ..Collider::new(
                                col_id,
                                target.into(),
                                ColliderShape::Capsule {
                                    start,
                                    end,
                                    radius: r,
                                },
                                enabled,
                            )
                        });
                    }
                }
            }
            MjcfGeomShape::Cylinder {
                radius,
                half_length,
            } => {
                let (verts, faces) = build_cylinder_mesh(*radius, *half_length, &geom.pose);
                let tess_id = self.push_mesh_tessellation(MeshSpec {
                    geom_idx,
                    label: &label,
                    def_id,
                    vertices_mm: verts,
                    triangles: faces,
                    color,
                    visible,
                });
                emitted_tess.clone_from(&tess_id);
                if tess_id.is_some() {
                    self.ir.model.colliders.push(Collider {
                        material: material_id,
                        ..Collider::new(
                            ids::collider(geom_idx, &label),
                            target.into(),
                            ColliderShape::ConvexHull,
                            enabled,
                        )
                    });
                }
            }
            MjcfGeomShape::Ellipsoid { radii } => {
                let (verts, faces) = build_ellipsoid_mesh(*radii, &geom.pose);
                let tess_id = self.push_mesh_tessellation(MeshSpec {
                    geom_idx,
                    label: &label,
                    def_id,
                    vertices_mm: verts,
                    triangles: faces,
                    color,
                    visible,
                });
                emitted_tess.clone_from(&tess_id);
                if tess_id.is_some() {
                    self.ir.model.colliders.push(Collider {
                        material: material_id,
                        ..Collider::new(
                            ids::collider(geom_idx, &label),
                            target.into(),
                            ColliderShape::ConvexHull,
                            enabled,
                        )
                    });
                }
            }
            MjcfGeomShape::Plane { half_extents } => {
                let (verts, faces) = build_plane_mesh(*half_extents, &geom.pose);
                let tess_id = self.push_mesh_tessellation(MeshSpec {
                    geom_idx,
                    label: &label,
                    def_id,
                    vertices_mm: verts,
                    triangles: faces,
                    color,
                    visible,
                });
                emitted_tess.clone_from(&tess_id);
                if tess_id.is_some() {
                    self.ir.model.colliders.push(Collider {
                        material: material_id,
                        ..Collider::new(
                            ids::collider(geom_idx, &label),
                            target.into(),
                            ColliderShape::Exact,
                            enabled,
                        )
                    });
                }
            }
            MjcfGeomShape::Mesh { name } => {
                let Some(mesh) = self.model.meshes.get(name) else {
                    self.losses.push(MjcfLossCode::UnsupportedGeom.note(format!(
                        "geom \"{label}\" references undefined mesh asset \"{name}\""
                    )));
                    return Ok(());
                };
                if mesh.vertices.is_empty() || mesh.faces.is_empty() {
                    // External meshes already emitted `mesh.external-not-read`.
                    return Ok(());
                }
                let verts: Vec<[f64; 3]> = mesh
                    .vertices
                    .iter()
                    .map(|v| {
                        let p = math::vec_add(geom.pose.pos, math::quat_rotate(geom.pose.quat, *v));
                        [p[0] * MM_PER_M, p[1] * MM_PER_M, p[2] * MM_PER_M]
                    })
                    .collect();
                let vert_len = mesh.vertices.len();
                let valid_faces: Vec<[u32; 3]> = mesh
                    .faces
                    .iter()
                    .copied()
                    .filter(|tri| {
                        tri.iter()
                            .all(|&idx| usize::try_from(idx).is_ok_and(|u| u < vert_len))
                    })
                    .collect();
                if valid_faces.len() < mesh.faces.len() {
                    self.losses
                        .push(MjcfLossCode::InvalidAttribute.note(format!(
                            "mesh \"{name}\" contained out-of-range triangle indices"
                        )));
                }
                let tess_id = self.push_mesh_tessellation(MeshSpec {
                    geom_idx,
                    label: name,
                    def_id,
                    vertices_mm: verts,
                    triangles: valid_faces,
                    color,
                    visible,
                });
                emitted_tess.clone_from(&tess_id);
                if tess_id.is_some() {
                    self.ir.model.colliders.push(Collider {
                        material: material_id,
                        ..Collider::new(
                            ids::collider(geom_idx, &label),
                            target.into(),
                            ColliderShape::ConvexHull,
                            enabled,
                        )
                    });
                }
            }
        }

        if let Some(app_id) = app_id {
            if let Some(tess_id) = emitted_tess {
                self.push_appearance_binding(
                    AppearanceTarget::Tessellation(tess_id),
                    app_id,
                    None,
                )?;
            } else if self.bound_definitions.insert(def_id.as_str().to_owned()) {
                let is_root = def_id == &ids::root_definition();
                let precedence = is_root.then_some(AppearancePrecedence::Nearest);
                self.push_appearance_binding(
                    AppearanceTarget::Definition(def_id.clone()),
                    app_id,
                    precedence,
                )?;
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
            self.losses.push(MjcfLossCode::UnsupportedGeom.note(format!(
                "geom \"{label}\" produced an invalid triangle mesh"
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
        precedence: Option<AppearancePrecedence>,
    ) -> Result<(), CodecError> {
        let idx = self.binding_counter;
        self.binding_counter = self
            .binding_counter
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("MJCF binding count overflowed"))?;
        let mut binding = AppearanceBinding::new(ids::appearance_binding(idx), target, appearance);
        binding.precedence = precedence;
        self.ir.model.appearance_bindings.push(binding);
        Ok(())
    }

    fn lower_body_joints(
        &mut self,
        body_idx: usize,
        body_label: &str,
        body: &MjcfBody,
        non_free_count: usize,
    ) -> Result<Vec<FeatureId>, CodecError> {
        let Some(child_occ) = self.body_occs.get(body_idx).cloned() else {
            return Ok(Vec::new());
        };
        let parent_occ = body.parent.and_then(|p| self.body_occs.get(p).cloned());
        let parent_world = body
            .parent
            .and_then(|p| self.model.bodies.get(p))
            .map_or_else(Pose::default, |b| b.world_pose);
        let rel_pose = parent_world.inverse().then(&body.world_pose);

        if non_free_count == 0 {
            // Nested body without joints is rigidly attached to its parent.
            if parent_occ.is_some() {
                let fid = ids::feature(&format!("rigid_{body_idx}_{body_label}"));
                let f_parent = pose_to_transform_mm(&rel_pose)?;
                let f_child = Transform::identity();
                let joint = Joint::new(
                    [
                        connector(parent_occ, f_parent),
                        connector(Some(child_occ), f_child),
                    ],
                    JointKind::Motion {
                        motion: JointMotion::Rigid,
                        axes: None,
                        offset: JointOffset::new(),
                        limits: Vec::new(),
                        drives: Vec::new(),
                    },
                );
                let mut feature = Feature::new(
                    fid.clone(),
                    FeatureDefinition::new(FeatureOperation::Joint(Box::new(joint))),
                );
                feature.name = Some(format!("{body_label}_rigid"));
                self.joint_features.push(feature);
                return Ok(vec![fid]);
            }
            return Ok(Vec::new());
        }

        let mut created = Vec::new();
        for (j_idx, j) in body.joints.iter().enumerate() {
            if j.kind == MjcfJointKind::Free {
                continue;
            }
            let j_label = j
                .name
                .clone()
                .unwrap_or_else(|| format!("{body_label}_joint_{j_idx}"));
            let fid = ids::feature(&format!("joint_{body_idx}_{j_idx}_{j_label}"));
            let z_quat = math::quat_from_zaxis(j.axis).unwrap_or([1.0, 0.0, 0.0, 0.0]);
            let f_child_pose = Pose {
                pos: j.pos,
                quat: z_quat,
            };
            let ref_motion = match j.kind {
                MjcfJointKind::Hinge => Pose {
                    pos: [0.0; 3],
                    quat: math::quat_from_axis_angle([0.0, 0.0, 1.0], -j.ref_val)
                        .unwrap_or([1.0, 0.0, 0.0, 0.0]),
                },
                MjcfJointKind::Slide => Pose {
                    pos: [0.0, 0.0, -j.ref_val],
                    quat: [1.0, 0.0, 0.0, 0.0],
                },
                MjcfJointKind::Ball | MjcfJointKind::Free => Pose::default(),
            };
            let f_parent_pose = rel_pose.then(&f_child_pose).then(&ref_motion);

            let (motion, drive_axis, limits, drives) = self.build_joint_spec(j);
            let mut joint = Joint::new(
                [
                    connector(parent_occ.clone(), pose_to_transform_mm(&f_parent_pose)?),
                    connector(
                        Some(child_occ.clone()),
                        pose_to_transform_mm(&f_child_pose)?,
                    ),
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
            feature.name = Some(j_label.clone());
            self.joint_features.push(feature);
            created.push(fid.clone());

            if let Some(name) = &j.name {
                if matches!(j.kind, MjcfJointKind::Hinge | MjcfJointKind::Slide) {
                    self.joint_lookup.insert(
                        name.clone(),
                        JointRecord {
                            feature_id: fid,
                            is_hinge: j.kind == MjcfJointKind::Hinge,
                            ref_val: j.ref_val,
                            drive_axis,
                        },
                    );
                }
            }
        }
        Ok(created)
    }

    fn build_joint_spec(
        &mut self,
        j: &MjcfJoint,
    ) -> (JointMotion, DriveAxis, Vec<AxisLimits>, Vec<JointDrive>) {
        let mut limits = Vec::new();
        let mut drives = Vec::new();
        let is_hinge = j.kind == MjcfJointKind::Hinge;
        let drive_axis = match j.kind {
            MjcfJointKind::Slide => DriveAxis::Translation { axis: FrameAxis::Z },
            MjcfJointKind::Hinge | MjcfJointKind::Ball | MjcfJointKind::Free => {
                DriveAxis::Rotation { axis: FrameAxis::Z }
            }
        };

        let motion = match j.kind {
            MjcfJointKind::Hinge => {
                let bounds = if j.limited {
                    j.range.and_then(|[lo, hi]| {
                        let min = Angle::new(lo);
                        let max = Angle::new(hi);
                        Bounds::literal(min, max).ok().flatten()
                    })
                } else {
                    None
                };
                let rest = (j.ref_val != 0.0)
                    .then(|| Angle::new(j.ref_val).map(Dimension::Literal))
                    .flatten();
                if bounds.is_some() || rest.is_some() {
                    limits.push(AxisLimits::Rotation {
                        axis: FrameAxis::Z,
                        limits: bounds,
                        rest,
                    });
                }
                JointMotion::Revolute { axis: FrameAxis::Z }
            }
            MjcfJointKind::Slide => {
                let bounds = if j.limited {
                    j.range.and_then(|[lo, hi]| {
                        let min = Length::new(lo * MM_PER_M);
                        let max = Length::new(hi * MM_PER_M);
                        held(
                            self.losses,
                            Bounds::literal(min, max).ok().flatten(),
                            format_args!("the limits of a slide joint"),
                        )
                    })
                } else {
                    None
                };
                let rest = (j.ref_val != 0.0)
                    .then(|| {
                        held(
                            self.losses,
                            Length::new(j.ref_val * MM_PER_M).map(Dimension::Literal),
                            format_args!("the reference position of a slide joint"),
                        )
                    })
                    .flatten();
                if bounds.is_some() || rest.is_some() {
                    limits.push(AxisLimits::Translation {
                        axis: FrameAxis::Z,
                        limits: bounds,
                        rest,
                    });
                }
                JointMotion::Slider { axis: FrameAxis::Z }
            }
            MjcfJointKind::Ball | MjcfJointKind::Free => JointMotion::Ball,
        };

        if let Some(name) = &j.name {
            if let Some(acts) = self.actuators_by_joint.get(name) {
                for act in acts {
                    drives.push(actuator_to_drive(act, drive_axis, is_hinge, self.losses));
                }
            }
        }
        (motion, drive_axis, limits, drives)
    }

    fn resolve_body_endpoint(
        &self,
        name: &str,
    ) -> Option<(Option<cadmpeg_ir::ids::OccurrenceId>, Pose)> {
        if name == "world" {
            return Some((None, Pose::default()));
        }
        let &idx = self.body_lookup.get(name)?;
        let occ = self.body_occs.get(idx)?.clone();
        let world_pose = self.model.bodies.get(idx)?.world_pose;
        Some((Some(occ), world_pose))
    }

    fn lower_equalities(&mut self) -> Result<(), CodecError> {
        let codec = cadmpeg_ir::codec_id!("mjcf");
        for (eq_idx, eq) in self.model.equalities.iter().enumerate() {
            match eq {
                MjcfEquality::Joint {
                    joint1,
                    joint2,
                    polycoef,
                } => {
                    let Some(j1) = self.joint_lookup.get(joint1) else {
                        self.losses
                            .push(MjcfLossCode::UnsupportedEquality.note(format!(
                                "equality joint1 \"{joint1}\" does not name a decoded hinge or slide joint"
                            )));
                        continue;
                    };
                    let Some(j2) = self.joint_lookup.get(joint2) else {
                        self.losses
                            .push(MjcfLossCode::UnsupportedEquality.note(format!(
                                "equality joint2 \"{joint2}\" does not name a decoded hinge or slide joint"
                            )));
                        continue;
                    };
                    let unit1 = if j1.is_hinge { 1.0 } else { MM_PER_M };
                    let unit2 = if j2.is_hinge { 1.0 } else { MM_PER_M };
                    let c0 = polycoef[0];
                    let c1 = polycoef[1];
                    let Some(ratio) = FiniteReal::new(c1 * unit1 / unit2) else {
                        self.losses
                            .push(MjcfLossCode::UnsupportedEquality.note(format!(
                                "equality joint ({joint1}, {joint2}) has non-finite ratio"
                            )));
                        continue;
                    };
                    let Some(offset) = FiniteReal::new((j1.ref_val + c0 - c1 * j2.ref_val) * unit1)
                    else {
                        self.losses
                            .push(MjcfLossCode::UnsupportedEquality.note(format!(
                                "equality joint ({joint1}, {joint2}) has non-finite offset"
                            )));
                        continue;
                    };
                    let picks = vec![
                        Picked::new(PickTarget::Feature(j2.feature_id.clone())),
                        Picked::new(PickTarget::Feature(j1.feature_id.clone())),
                    ];
                    let Ok(selection) = Selection::named(Anchor::Current, picks) else {
                        continue;
                    };
                    let joint = Joint::new(
                        [
                            connector(None, Transform::identity()),
                            connector(None, Transform::identity()),
                        ],
                        JointKind::Coupling {
                            coupling: Coupling::Linear {
                                axes: [j2.drive_axis, j1.drive_axis],
                                ratio,
                                offset,
                            },
                            joints: Some(selection),
                        },
                    );
                    let fid = ids::feature(&format!("eq_{eq_idx}_{joint1}_{joint2}"));
                    let mut feature = Feature::new(
                        fid,
                        FeatureDefinition::new(FeatureOperation::Joint(Box::new(joint))),
                    );
                    feature.name = Some(format!("eq_{joint1}_{joint2}"));
                    self.joint_features.push(feature);
                }
                MjcfEquality::Weld {
                    name,
                    body1,
                    body2,
                    relpose,
                    anchor,
                    active,
                } => {
                    let Some((occ1, w1)) = self.resolve_body_endpoint(body1) else {
                        self.losses
                            .push(MjcfLossCode::UnsupportedEquality.note(format!(
                                "equality weld body1 \"{body1}\" does not name a decoded body"
                            )));
                        continue;
                    };
                    let Some((occ2, w2)) = self.resolve_body_endpoint(body2) else {
                        self.losses
                            .push(MjcfLossCode::UnsupportedEquality.note(format!(
                                "equality weld body2 \"{body2}\" does not name a decoded body"
                            )));
                        continue;
                    };
                    // Frame of body2 expressed in body1's local coordinates.
                    let t12 = relpose.unwrap_or_else(|| w1.inverse().then(&w2));
                    let (f1_pose, f2_pose) = if let Some(anc) = anchor {
                        let a_world = w1.then(&Pose {
                            pos: *anc,
                            quat: [1.0, 0.0, 0.0, 0.0],
                        });
                        let a_in_2 = w2.inverse().then(&a_world);
                        let rel_quat = t12.quat;
                        (
                            Pose {
                                pos: *anc,
                                quat: rel_quat,
                            },
                            Pose {
                                pos: a_in_2.pos,
                                quat: [1.0, 0.0, 0.0, 0.0],
                            },
                        )
                    } else {
                        (t12, Pose::default())
                    };
                    let mut joint = Joint::new(
                        [
                            connector(occ1, pose_to_transform_mm(&f1_pose)?),
                            connector(occ2, pose_to_transform_mm(&f2_pose)?),
                        ],
                        JointKind::Motion {
                            motion: JointMotion::Rigid,
                            axes: None,
                            offset: JointOffset::new(),
                            limits: Vec::new(),
                            drives: Vec::new(),
                        },
                    );
                    if let (Some(k), Some(v)) = (
                        CodecName::new(&codec, "equality"),
                        NonBlankString::new("weld".to_owned()),
                    ) {
                        joint
                            .native_options
                            .insert(k, NativeOption::Text(Dimension::Literal(v)));
                    }
                    if !active {
                        if let Some(k) = CodecName::new(&codec, "active") {
                            joint
                                .native_options
                                .insert(k, NativeOption::Bool(Dimension::Literal(false)));
                        }
                    }
                    let label = name
                        .clone()
                        .unwrap_or_else(|| format!("weld_{body1}_{body2}"));
                    let fid = ids::feature(&format!("weld_{eq_idx}_{label}"));
                    let mut feature = Feature::new(
                        fid,
                        FeatureDefinition::new(FeatureOperation::Joint(Box::new(joint))),
                    );
                    feature.name = Some(label);
                    self.joint_features.push(feature);
                }
                MjcfEquality::Connect {
                    name,
                    body1,
                    body2,
                    anchor,
                    active,
                } => {
                    let Some((occ1, w1)) = self.resolve_body_endpoint(body1) else {
                        self.losses
                            .push(MjcfLossCode::UnsupportedEquality.note(format!(
                                "equality connect body1 \"{body1}\" does not name a decoded body"
                            )));
                        continue;
                    };
                    let Some((occ2, w2)) = self.resolve_body_endpoint(body2) else {
                        self.losses
                            .push(MjcfLossCode::UnsupportedEquality.note(format!(
                                "equality connect body2 \"{body2}\" does not name a decoded body"
                            )));
                        continue;
                    };
                    let anchor_world = w1.then(&Pose {
                        pos: *anchor,
                        quat: [1.0, 0.0, 0.0, 0.0],
                    });
                    let anchor_in_2 = w2.inverse().then(&anchor_world).pos;
                    let f1_pose = Pose {
                        pos: *anchor,
                        quat: [1.0, 0.0, 0.0, 0.0],
                    };
                    let f2_pose = Pose {
                        pos: anchor_in_2,
                        quat: [1.0, 0.0, 0.0, 0.0],
                    };
                    let mut joint = Joint::new(
                        [
                            connector(occ1, pose_to_transform_mm(&f1_pose)?),
                            connector(occ2, pose_to_transform_mm(&f2_pose)?),
                        ],
                        JointKind::Motion {
                            motion: JointMotion::Ball,
                            axes: None,
                            offset: JointOffset::new(),
                            limits: Vec::new(),
                            drives: Vec::new(),
                        },
                    );
                    if let (Some(k), Some(v)) = (
                        CodecName::new(&codec, "equality"),
                        NonBlankString::new("connect".to_owned()),
                    ) {
                        joint
                            .native_options
                            .insert(k, NativeOption::Text(Dimension::Literal(v)));
                    }
                    if !active {
                        if let Some(k) = CodecName::new(&codec, "active") {
                            joint
                                .native_options
                                .insert(k, NativeOption::Bool(Dimension::Literal(false)));
                        }
                    }
                    let label = name
                        .clone()
                        .unwrap_or_else(|| format!("connect_{body1}_{body2}"));
                    let fid = ids::feature(&format!("connect_{eq_idx}_{label}"));
                    let mut feature = Feature::new(
                        fid,
                        FeatureDefinition::new(FeatureOperation::Joint(Box::new(joint))),
                    );
                    feature.name = Some(label);
                    self.joint_features.push(feature);
                }
            }
        }
        Ok(())
    }
}

fn connector(occ: Option<cadmpeg_ir::ids::OccurrenceId>, frame: Transform) -> JointConnector {
    let path: Option<OccurrencePath> = occ.map(|id| [id].into_iter().collect());
    JointConnector::on_component(path, Anchor::Current, frame)
}

fn populate_joint_native_options(options: &mut NativeOptions, j: &MjcfJoint) {
    let codec = cadmpeg_ir::codec_id!("mjcf");
    for (key, value) in [
        ("damping", j.damping),
        ("stiffness", j.stiffness),
        ("armature", j.armature),
        ("frictionloss", j.frictionloss),
        ("springref", j.springref),
    ] {
        if value != 0.0 {
            if let (Some(name), Some(real)) = (CodecName::new(&codec, key), FiniteReal::new(value))
            {
                options.insert(name, NativeOption::Real(Dimension::Literal(real)));
            }
        }
    }
}

/// The gain that an actuator states. A drive holds no negative gain: one is
/// charged and read as zero.
fn gain(losses: &mut Vec<LossNote>, value: f64, field: &str) -> f64 {
    if value < 0.0 {
        losses.push(MjcfLossCode::InvalidAttribute.note(format!(
            "the {field} of an actuator of a joint is negative and is not transferred"
        )));
    }
    value.max(0.0)
}

fn actuator_to_drive(
    act: &MjcfActuator,
    axis: DriveAxis,
    is_hinge: bool,
    losses: &mut Vec<LossNote>,
) -> JointDrive {
    let (stiffness_mj, damping_mj, target_pos_mj, target_vel_mj) = match act.kind {
        MjcfActuatorKind::General => {
            if act.biastype == "affine" {
                let k = gain(losses, -act.biasprm[1], "stiffness");
                let d = gain(losses, -act.biasprm[2], "damping");
                if k > 0.0 {
                    let pos = act.initial_ctrl.unwrap_or(0.0);
                    let vel = if d > 0.0 { act.biasprm[0] / d } else { 0.0 };
                    (k, d, pos, vel)
                } else if d > 0.0 {
                    (0.0, d, 0.0, act.initial_ctrl.unwrap_or(0.0))
                } else {
                    (0.0, 0.0, 0.0, 0.0)
                }
            } else {
                let k = gain(losses, act.gainprm0.unwrap_or(0.0), "stiffness");
                (k, 0.0, act.initial_ctrl.unwrap_or(0.0), 0.0)
            }
        }
        MjcfActuatorKind::Position => (
            gain(losses, act.kp.unwrap_or(1.0), "stiffness"),
            gain(losses, act.kv.unwrap_or(0.0), "damping"),
            act.initial_ctrl.unwrap_or(0.0),
            0.0,
        ),
        MjcfActuatorKind::Velocity => (
            0.0,
            gain(losses, act.kv.unwrap_or(1.0), "damping"),
            0.0,
            act.initial_ctrl.unwrap_or(0.0),
        ),
        MjcfActuatorKind::Motor => (0.0, 0.0, 0.0, 0.0),
    };

    let limit_mj = act
        .forcerange
        .map(|[lo, hi]| lo.abs().max(hi.abs()))
        .or_else(|| {
            if act.kind == MjcfActuatorKind::Motor {
                let gear = act.gear.unwrap_or(1.0).abs();
                act.ctrlrange.map(|[lo, hi]| gear * lo.abs().max(hi.abs()))
            } else {
                None
            }
        })
        .filter(|v| *v > 0.0 && v.is_finite());

    // Exact inverse of cadmpeg-mechanism/src/robot/joint.rs `Drive::of`.
    let (pos_scale, resp_scale, force_scale) = if is_hinge {
        (1.0, KG_MM2_PER_KG_M2, KG_MM2_PER_KG_M2)
    } else {
        (MM_PER_M, 1.0, MM_PER_M)
    };

    let what = |field| format!("the {field} of an actuator of a joint");
    let stiffness = held(
        losses,
        NonNegativeReal::new(stiffness_mj * resp_scale),
        format_args!("{}", what("stiffness")),
    );
    let damping = held(
        losses,
        NonNegativeReal::new(damping_mj * resp_scale),
        format_args!("{}", what("damping")),
    );
    let target_position = held(
        losses,
        FiniteReal::new(target_pos_mj * pos_scale),
        format_args!("{}", what("target position")),
    );
    let target_velocity = held(
        losses,
        FiniteReal::new(target_vel_mj * pos_scale),
        format_args!("{}", what("target velocity")),
    );
    let max_force = limit_mj.and_then(|v| {
        held(
            losses,
            NonNegativeReal::new(v * force_scale),
            format_args!("{}", what("force limit")),
        )
    });

    JointDrive {
        target_position,
        target_velocity,
        stiffness,
        damping,
        max_force,
        ..JointDrive::new(axis, DriveMode::Force)
    }
}

fn pose_to_transform_mm(pose: &Pose) -> Result<Transform, CodecError> {
    let r = math::mat3_rows_from_quat(pose.quat);
    let rows = [
        [r[0][0], r[0][1], r[0][2], pose.pos[0] * MM_PER_M],
        [r[1][0], r[1][1], r[1][2], pose.pos[1] * MM_PER_M],
        [r[2][0], r[2][1], r[2][2], pose.pos[2] * MM_PER_M],
    ];
    Transform::affine(rows)
        .ok_or_else(|| CodecError::malformed("MJCF pose produced non-finite transform"))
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
        losses.push(MjcfLossCode::InvalidAttribute.note(format!(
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

fn build_plane_mesh(half_extents: [f64; 2], pose: &Pose) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
    let [hx, hy] = half_extents;
    let local = [
        [-hx, -hy, 0.0],
        [hx, -hy, 0.0],
        [hx, hy, 0.0],
        [-hx, hy, 0.0],
    ];
    let verts = local
        .into_iter()
        .map(|p| {
            let w = math::vec_add(pose.pos, math::quat_rotate(pose.quat, p));
            [w[0] * MM_PER_M, w[1] * MM_PER_M, w[2] * MM_PER_M]
        })
        .collect();
    (verts, vec![[0, 1, 2], [0, 2, 3]])
}

fn build_cylinder_mesh(
    radius: f64,
    half_length: f64,
    pose: &Pose,
) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
    let mut verts = Vec::new();
    let mut faces = Vec::new();
    let xform = |p: [f64; 3]| -> [f64; 3] {
        let w = math::vec_add(pose.pos, math::quat_rotate(pose.quat, p));
        [w[0] * MM_PER_M, w[1] * MM_PER_M, w[2] * MM_PER_M]
    };
    // Center vertices for bottom (0) and top (1) caps.
    verts.push(xform([0.0, 0.0, -half_length]));
    verts.push(xform([0.0, 0.0, half_length]));
    let seg_f = f64::from(CYLINDER_SEGMENTS);
    for i in 0..CYLINDER_SEGMENTS {
        let angle = TAU * f64::from(i) / seg_f;
        let (sin_a, cos_a) = cadmpeg_ir::math::portable::Portable::portable_sin_cos(angle);
        let x = radius * cos_a;
        let y = radius * sin_a;
        verts.push(xform([x, y, -half_length]));
        verts.push(xform([x, y, half_length]));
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
        // Side quad
        faces.push([b0, b1, t1]);
        faces.push([b0, t1, t0]);
        // Bottom cap (outward normal -Z)
        faces.push([0, b1, b0]);
        // Top cap (outward normal +Z)
        faces.push([1, t0, t1]);
    }
    (verts, faces)
}

fn build_ellipsoid_mesh(radii: [f64; 3], pose: &Pose) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
    let [rx, ry, rz] = radii;
    let mut verts = Vec::new();
    let mut faces = Vec::new();
    let xform = |p: [f64; 3]| -> [f64; 3] {
        let w = math::vec_add(pose.pos, math::quat_rotate(pose.quat, p));
        [w[0] * MM_PER_M, w[1] * MM_PER_M, w[2] * MM_PER_M]
    };
    let lat_f = f64::from(ELLIPSOID_LAT_SEGMENTS);
    let lon_f = f64::from(ELLIPSOID_LON_SEGMENTS);
    for lat in 0..=ELLIPSOID_LAT_SEGMENTS {
        let theta = PI * f64::from(lat) / lat_f;
        let (sin_t, cos_t) = cadmpeg_ir::math::portable::Portable::portable_sin_cos(theta);
        for lon in 0..ELLIPSOID_LON_SEGMENTS {
            let phi = TAU * f64::from(lon) / lon_f;
            let (sin_p, cos_p) = cadmpeg_ir::math::portable::Portable::portable_sin_cos(phi);
            let p = [rx * sin_t * cos_p, ry * sin_t * sin_p, rz * cos_t];
            verts.push(xform(p));
        }
    }
    for lat in 0..ELLIPSOID_LAT_SEGMENTS {
        let Some(row0) = lat.checked_mul(ELLIPSOID_LON_SEGMENTS) else {
            break;
        };
        let Some(row1) = lat
            .checked_add(1)
            .and_then(|r| r.checked_mul(ELLIPSOID_LON_SEGMENTS))
        else {
            break;
        };
        for lon in 0..ELLIPSOID_LON_SEGMENTS {
            let next = if lon == ELLIPSOID_LON_SEGMENTS - 1 {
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
            if lat < ELLIPSOID_LAT_SEGMENTS - 1 {
                faces.push([b, c, d]);
            }
        }
    }
    (verts, faces)
}
