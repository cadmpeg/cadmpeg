// SPDX-License-Identifier: Apache-2.0
//! Writes a joint that slides and has one more freedom as a chain of joints
//! with one freedom each (spec §16.4).
//!
//! `PhysX` locks each translation of a `PhysicsJoint` in an articulation. A
//! light body, the link, is thus between two joints of the chain.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::{DriveAxis, Joint, JointDrive, JointKind, JointMotion};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::physics::PhysicsTarget;
use cadmpeg_ir::queries::joint_sides::ROTATION_TOLERANCE;
use cadmpeg_ir::queries::joint_trees::JointTree;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::super::physx::{joint_placeholder, placeholder};
use super::super::text::{api_schemas, float, Names};
use super::super::{display_name, Placement, Writer};
use super::{joint_type, GenericAxisBounds};
use crate::joint::instance;
use crate::schema::physics::{FILTERED_PAIRS, LINK_API, LINK_INERTIA, LINK_MASS};

/// Whether `joint` slides and has one more freedom, and states no property that
/// only one prim can hold.
fn needs_chain(joint: &Joint) -> bool {
    let JointKind::Motion { motion, .. } = &joint.kind else {
        return false;
    };
    let native = |name: &str| name.starts_with("usd:");
    matches!(
        motion,
        JointMotion::Cylindrical { .. } | JointMotion::Planar { .. } | JointMotion::PinSlot { .. }
    ) && joint_type(joint) == Some("PhysicsJoint")
        && !joint.native_options.keys().any(|key| native(key.as_str()))
}

/// The step of a frame that slides by `length` millimetres along `axis`.
fn slid(axis: FrameAxis, length: f64) -> Option<Transform> {
    let mut rows = Transform::identity().affine_rows();
    let row = match axis {
        FrameAxis::X => 0,
        FrameAxis::Y => 1,
        FrameAxis::Z => 2,
    };
    rows[row][3] = length;
    Transform::affine(rows)
}

/// The joints of `trees` that are written as chains: those of an articulation
/// for which `whole` holds. A joint that holds the root of its articulation is
/// one prim, which has the root schema.
pub(super) fn chained(
    ir: &CadIr,
    trees: &[JointTree<'_>],
    whole: impl Fn(&FeatureId) -> bool,
) -> BTreeSet<FeatureId> {
    let model = &ir.model;
    let prototypes: BTreeMap<_, _> = model
        .occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, &occurrence.prototype))
        .collect();
    let rooted = |tree: &&JointTree<'_>| {
        let mut components = tree.joints.iter().map(|held| held.child);
        let mut holds =
            |test: &dyn Fn(&OccurrenceId) -> bool| test(tree.base) || components.any(test);
        model.articulations.iter().any(|articulation| {
            if let Some(joint) = &articulation.joint {
                return tree.joints.iter().any(|held| held.feature.id == *joint);
            }
            match &articulation.root.entity {
                PhysicsTarget::Occurrence { occurrence } => holds(&|id| id == occurrence),
                PhysicsTarget::Definition { definition } => {
                    holds(&|id| prototypes.get(id) == Some(&definition))
                }
                PhysicsTarget::Body { .. } => false,
            }
        })
    };
    let roots: BTreeSet<&FeatureId> = model
        .articulations
        .iter()
        .filter_map(|articulation| articulation.joint.as_ref())
        .collect();
    trees
        .iter()
        .filter(rooted)
        .flat_map(|tree| &tree.joints)
        .filter(|held| needs_chain(held.joint) && whole(&held.feature.id))
        .filter(|held| !roots.contains(&held.feature.id))
        .map(|held| held.feature.id.clone())
        .collect()
}

/// The property that keeps a component from colliding with those that chains
/// connect it to, as one joint between them does.
pub(super) fn filter_line(others: &BTreeSet<OccurrenceId>) -> String {
    let targets: Vec<String> = others
        .iter()
        .filter_map(|occurrence| {
            placeholder(&cadmpeg_ir::physics::solver::SolverTarget::Occurrence {
                occurrence: occurrence.clone(),
            })
        })
        .map(|key| format!("<{key}>"))
        .collect();
    format!("rel {FILTERED_PAIRS} = [{}]", targets.join(", "))
}

/// A joint as a chain holds it.
pub(super) struct Chain<'a> {
    pub(super) id: &'a FeatureId,
    pub(super) source_name: Option<&'a str>,
    /// The name of the first prim.
    pub(super) name: String,
    pub(super) joint: &'a Joint,
    /// The path of the body and the frame of each side.
    pub(super) sides: [(Option<String>, Transform); 2],
    /// The place of the first body in the document.
    pub(super) place: Transform,
    pub(super) limits: Vec<GenericAxisBounds>,
    pub(super) positions: Vec<(&'static str, f64)>,
    pub(super) drives: Vec<(String, JointDrive)>,
}

impl Chain<'_> {
    fn position(&self, freedom: DriveAxis) -> Option<f64> {
        let mut positions = self.positions.iter();
        let held = positions.find(|(axis, _)| *axis == instance(freedom));
        held.map(|(_, position)| *position)
    }

    /// Whether the limits hold `freedom` at zero, and nothing else is stated
    /// of it.
    fn holds(&self, freedom: DriveAxis) -> bool {
        let name = instance(freedom);
        let mut limits = self.limits.iter();
        limits.any(|(axis, bounds)| *axis == name && *bounds == [Some(0.0); 2])
            && self
                .position(freedom)
                .is_none_or(|position| position == 0.0)
            && !self.drives.iter().any(|(axis, _)| axis == name)
    }
}

impl Writer<'_, '_> {
    /// Writes the joints and the links of `chain`. `false` where the first
    /// frame has no place.
    pub(super) fn chain(&mut self, chain: &Chain<'_>, names: &mut Names) -> bool {
        let JointKind::Motion { motion, .. } = &chain.joint.kind else {
            return false;
        };
        // A cylindrical joint is written about the z axis of its frames.
        let along_z = JointMotion::Cylindrical { axis: FrameAxis::Z };
        let written = match motion {
            JointMotion::Cylindrical { .. } => &along_z,
            other => other,
        };
        // The translations come first, because the first frame measures them.
        let left = |rotation: bool| {
            DriveAxis::ALL.into_iter().filter(move |freedom| {
                freedom.is_rotation() == rotation && written.leaves(*freedom) == Some(true)
            })
        };
        let planar = matches!(written, JointMotion::Planar { .. });
        let turns = left(true).filter(|turn| !(planar && chain.holds(*turn)));
        let mut steps = left(false).chain(turns).peekable();

        let [(first, first_frame), (second, second_frame)] = &chain.sides;
        // The frame of a side on the world is in the coordinates of the stage.
        let (turn, place) = match first {
            None => (None, Some(*first_frame)),
            Some(_) => (self.turn, chain.place.compose(*first_frame).ok()),
        };
        let place = place.and_then(|place| place.scaled_rigid(ROTATION_TOLERANCE));
        let Some((place, _)) = place else {
            return false;
        };
        let mut place = Transform::from(place);
        let mut body = first.clone();
        let mut frame = *first_frame;
        let mut index = 0..;
        while let (Some(freedom), Some(index)) = (steps.next(), index.next()) {
            let position = chain.position(freedom);
            let name = if index == 0 {
                chain.name.clone()
            } else {
                names.unique(&chain.name)
            };
            let (next, next_frame) = if steps.peek().is_none() {
                (second.clone(), *second_frame)
            } else {
                if let (DriveAxis::Translation { axis }, Some(position)) = (freedom, position) {
                    let step = slid(axis, position * self.millimetres_per_unit);
                    let Some(moved) = step.and_then(|step| place.compose(step).ok()) else {
                        return false;
                    };
                    place = moved;
                }
                let link = names.unique(&format!("{name}_Link"));
                (Some(self.link(&link, turn, &place)), Transform::identity())
            };
            self.step(
                chain,
                index,
                &name,
                freedom,
                position,
                [(&body, &frame), (&next, &next_frame)],
            );
            body = next;
            frame = next_frame;
        }
        true
    }

    /// Writes a link at `place` and gives its path.
    fn link(&mut self, name: &str, turn: Option<f64>, place: &Transform) -> String {
        let schemas = ["PhysicsRigidBodyAPI", "PhysicsMassAPI", LINK_API];
        self.prim_head("def Xform", name, &[api_schemas(&schemas)]);
        self.out.open();
        let path = self.out.path();
        self.placement(&Placement {
            resets: true,
            turn,
            transform: Some(place),
            ..Placement::default()
        });
        self.out
            .line(&format!("float physics:mass = {}", float(LINK_MASS)));
        let moment = float(LINK_INERTIA / self.millimetres_per_unit.powi(2));
        self.out.line(&format!(
            "float3 physics:diagonalInertia = ({moment}, {moment}, {moment})"
        ));
        self.out.close();
        path
    }

    fn step(
        &mut self,
        chain: &Chain<'_>,
        index: usize,
        name: &str,
        freedom: DriveAxis,
        position: Option<f64>,
        sides: [(&Option<String>, &Transform); 2],
    ) {
        let (kind, sole, axis) = match freedom {
            DriveAxis::Rotation { axis } => ("PhysicsRevoluteJoint", "angular", axis),
            DriveAxis::Translation { axis } => ("PhysicsPrismaticJoint", "linear", axis),
        };
        let dof = instance(freedom);
        let drives: Vec<&JointDrive> = chain
            .drives
            .iter()
            .filter(|(axis, _)| axis == dof)
            .map(|(_, drive)| drive)
            .collect();
        let mut applied = Vec::new();
        if !drives.is_empty() {
            applied.push(format!("PhysicsDriveAPI:{sole}"));
        }
        if position.is_some() {
            applied.push(format!("PhysicsJointStateAPI:{sole}"));
        }
        let mut metadata = Vec::new();
        if !applied.is_empty() {
            metadata.push(api_schemas(&applied));
        }
        if index == 0 {
            metadata.extend(display_name(chain.source_name, name));
        }
        self.prim_head(&format!("def {kind}"), name, &metadata);
        self.out.open();
        if index == 0 {
            let path = self.out.path();
            self.target_paths
                .insert(joint_placeholder(chain.id.as_str()), path.clone());
            self.scene.hold_prim(chain.id.as_str(), &path);
        }
        for (side, (body, frame)) in sides.into_iter().enumerate() {
            if let Some(body) = body {
                self.out.line(&format!("rel physics:body{side} = <{body}>"));
            }
            self.frame_lines(side, frame);
        }
        if let Some(outside) = chain.joint.outside_articulation {
            self.out.line(&format!(
                "bool physics:excludeFromArticulation = {}",
                u8::from(outside)
            ));
        }
        let axis = match axis {
            FrameAxis::X => "X",
            FrameAxis::Y => "Y",
            FrameAxis::Z => "Z",
        };
        self.out
            .line(&format!("uniform token physics:axis = \"{axis}\""));
        let bounds = chain.limits.iter().find(|(limited, _)| *limited == dof);
        for (bound, limit) in ["lower", "upper"]
            .into_iter()
            .zip(bounds.map(|(_, bounds)| *bounds).unwrap_or_default())
        {
            if let Some(limit) = limit {
                self.emit_joint_float(&format!("float physics:{bound}Limit = "), limit);
            }
        }
        if let Some(position) = position {
            self.emit_joint_float(&format!("float state:{sole}:physics:position = "), position);
        }
        for drive in drives {
            self.drive_lines(sole, drive, 0.0);
        }
        self.out.close();
    }
}
