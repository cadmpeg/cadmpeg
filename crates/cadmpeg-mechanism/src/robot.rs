// SPDX-License-Identifier: Apache-2.0
//! A document as a robot model: links that joints hold in trees.
//!
//! Robot formats state each link in the coordinates of the link that holds it.
//! All values are in metres, kilograms, seconds, and radians, and gravity
//! acts against z.

mod joint;
mod pose;
mod shape;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::codec::write::{
    ArenaDisposition, ArenaDispositions, DesignArenaDispositions, ProcessArenaDispositions,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::shared::DriveAxis;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::queries::followers::{applied_coupling, followers, Coordinate};
use cadmpeg_ir::queries::joint_sides::{JointSides, ROTATION_TOLERANCE};
use cadmpeg_ir::queries::joint_trees::{applied_motion, link_trees, TreeJoint};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteVector3;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::up_axis::UpAxis;
use cadmpeg_ir::CadIr;

use crate::loss::MechanismLossCode;
use crate::mass::{Properties, Stated};
use crate::parts::{Assembly, Part};
use crate::{complete, hold_still, parts_of, still, MechanismError};

pub use joint::{Drive, Freedom, Joint, Motion};
pub use pose::Pose;
pub use shape::{Contact, Form, Mesh, Shape};

/// Metres per millimetre.
const METRE: f64 = 1e-3;

/// The gravity of a scene that states none, in metres per second squared.
const GRAVITY: f64 = 9.81;

/// The density of water, in kilograms per cubic metre.
const WATER: f64 = 1000.0;

/// The mass of a link that has none, in kilograms. No simulator moves a link
/// without a mass.
const LIGHT: f64 = 1e-3;

/// The share by which the sum of two moments of inertia is more than the third.
/// The two are equal in a flat body, and a rounded sum can then be less, which
/// a simulator refuses.
const THICKNESS: f64 = 1e-9;

/// The parts of a document as links, and what holds them.
#[derive(Debug, Clone, Default)]
pub struct Robot {
    /// A name of ASCII letters, digits, and underscores.
    pub name: String,
    /// The links. The link that holds another comes before it.
    pub links: Vec<Link>,
    /// The geometry of the fixed world.
    pub fixed: Vec<Shape>,
    /// The meshes that the shapes name.
    pub meshes: Vec<Mesh>,
    /// The links that a joint holds beside the one that is in the tree, each
    /// with that joint.
    pub loops: Vec<(usize, Hold)>,
    /// The coordinates that follow others.
    pub followers: Vec<Follower>,
    /// The acceleration of a falling body, against z.
    pub gravity: f64,
}

/// A part that moves as one body.
#[derive(Debug, Clone)]
pub struct Link {
    /// A name of ASCII letters, digits, and underscores that no other link has.
    pub name: String,
    /// What holds the link.
    pub held: Held,
    /// The mass.
    pub inertial: Inertial,
    /// The geometry of the link in its coordinates.
    pub shapes: Vec<Shape>,
}

/// What holds a link.
#[derive(Debug, Clone)]
pub enum Held {
    /// Nothing: the link starts at this place in the world.
    Free(Pose),
    /// A joint.
    By(Hold),
}

/// A joint on another link or on the world.
#[derive(Debug, Clone)]
pub struct Hold {
    /// The index of the other link; `None` is the world.
    pub parent: Option<usize>,
    /// The place of the held link in the other where the document has it.
    pub place: Pose,
    /// The joint.
    pub joint: Joint,
}

/// The mass of a link.
#[derive(Debug, Clone, Copy)]
pub struct Inertial {
    /// The mass.
    pub mass: f64,
    /// The center of mass, on the principal axes of the inertia.
    pub center: Pose,
    /// The inertia about the principal axes. The sum of each two is more than
    /// the third.
    pub moments: [f64; 3],
}

/// A joint of a robot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum On {
    /// The joint that holds the link at an index.
    Link(usize),
    /// The joint of the loop at an index.
    Loop(usize),
}

/// The place of one coordinate: a joint and the index of a freedom of it.
pub type At = (On, usize);

/// A coordinate that is `rate` times that of `leader`, plus `offset`.
#[derive(Debug, Clone, Copy)]
pub struct Follower {
    /// The coordinate that follows.
    pub follower: At,
    /// The coordinate that it follows, which follows none.
    pub leader: At,
    /// The change of the follower per unit of the leader.
    pub rate: f64,
    /// The follower where the leader is zero.
    pub offset: f64,
}

/// What a writer of a [`Robot`] does with the arenas of a document.
pub const COVERAGE: ArenaDispositions = {
    use ArenaDisposition::{Omitted, Reported, Written};
    ArenaDispositions {
        bodies: Reported,
        regions: Reported,
        shells: Reported,
        faces: Reported,
        loops: Reported,
        coedges: Reported,
        edges: Reported,
        vertices: Reported,
        points: Reported,
        surfaces: Reported,
        curves: Reported,
        subds: Omitted,
        pcurves: Reported,
        procedural_surfaces: Reported,
        procedural_curves: Reported,
        assets: Omitted,
        product_definitions: Written,
        occurrences: Written,
        drawings: Omitted,
        tessellations: Reported,
        point_clouds: Omitted,
        saved_views: Omitted,
        appearances: Reported,
        appearance_bindings: Reported,
        attributes: Omitted,
        pmi: Omitted,
        presentation_layers: Reported,
        physical_materials: Reported,
        mass_properties: Written,
        rigid_bodies: Reported,
        colliders: Reported,
        articulations: Written,
        physics_scenes: Written,
        solver_settings: Omitted,
        declared_measures: Omitted,
        design: DesignArenaDispositions {
            scopes: Reported,
            containers: Reported,
            features: Reported,
            ..DesignArenaDispositions::uniform(Omitted)
        },
        process: ProcessArenaDispositions::uniform(Omitted),
    }
};

impl Robot {
    /// The freedom that `at` names.
    #[must_use]
    pub fn freedom(&self, (on, index): At) -> Option<&Freedom> {
        let hold = match on {
            On::Link(link) => match &self.links.get(link)?.held {
                Held::By(hold) => hold,
                Held::Free(_) => return None,
            },
            On::Loop(index) => &self.loops.get(index)?.1,
        };
        hold.joint.freedoms.get(index)
    }

    /// The robot model of `ir` with the records that [`complete`] derives, and
    /// what they assume or leave out.
    ///
    /// # Errors
    ///
    /// Refuses what [`complete`] refuses.
    pub fn of(
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
    ) -> Result<(Self, Vec<LossNote>), MechanismError> {
        let mut ir = ir.clone();
        let mut losses = complete(ctx, &mut ir, None)?;
        let assembly = Assembly::of(&ir).map_err(MechanismError::Placement)?;
        let still = still(&ir, &assembly);
        hold_still(&mut ir, &assembly, &still);
        // The links of a robot hold each other by either side of a joint.
        losses.retain(|loss| !MechanismLossCode::JointOutsideTree.names(loss));
        let robot = Self::of_complete(&ir, &assembly, still, &mut losses);
        Ok((robot, losses))
    }

    fn of_complete(
        ir: &CadIr,
        assembly: &Assembly,
        still: BTreeSet<usize>,
        losses: &mut Vec<LossNote>,
    ) -> Self {
        let (world, gravity) = gravity(ir);
        let mut definitions = ir.model.product_definitions.iter();
        let root = definitions.find(|definition| definition.is_root());
        let name = root.and_then(|root| root.name());
        let mut shapes = shape::Shapes::new(ir, assembly, losses);
        let mut builder = Builder {
            ir,
            parts: &assembly.parts,
            still,
            titles: titles(ir, assembly),
            sides: JointSides::new(ir),
            world,
            of: parts_of(&assembly.parts),
            at: BTreeMap::new(),
            freedoms: BTreeMap::new(),
            // Robot formats have a body or a link of this name.
            names: Names::of(["world"]),
            joint_names: Names::default(),
            robot: Self {
                name: Names::default().unique(name, "robot"),
                gravity,
                ..Self::default()
            },
            unread: Vec::new(),
            open: Vec::new(),
            undriven: Vec::new(),
            uncoupled: Vec::new(),
        };
        builder.trees();
        builder.follow();
        let (light, raised) = builder.masses(assembly);
        if !light.is_empty() {
            losses.push(MechanismLossCode::MassAssumed.note(format!(
                "{} link(s) have no mass and take {LIGHT} kg: {}",
                light.len(),
                light.join(", ")
            )));
        }
        if !raised.is_empty() {
            losses.push(MechanismLossCode::InertiaRaised.note(format!(
                "{} link(s) state moments of inertia that no body has, and take the least that one can have: {}",
                raised.len(),
                raised.join(", ")
            )));
        }
        for (&part, &link) in &builder.at {
            let part = &assembly.parts[part];
            builder.robot.links[link].shapes = shapes.of(part, Upright::of(part.placement).place);
        }
        for part in assembly.parts.iter().filter(|part| part.target.is_none()) {
            builder.robot.fixed.extend(shapes.of(part, world));
        }
        builder.robot.meshes = shapes.meshes;
        let moving = ir.model.rigid_bodies.iter().filter(|body| {
            let speeds = [body.linear_velocity, body.angular_velocity];
            let mut speeds = speeds.iter().flatten();
            body.enabled && speeds.any(|speed| speed.get().norm() > 0.0)
        });
        let moving: Vec<_> = moving.map(|body| body.id.as_str()).collect();
        let materials = ir.model.physical_materials.iter();
        let responses = materials.filter(|material| shape::loses_response(material));
        let responses: Vec<_> = responses.map(|material| material.id.as_str()).collect();
        for (records, code, what) in [
            (
                &builder.unread,
                MechanismLossCode::JointNotInModel,
                "joint(s) have a motion or a component that a link model does not state, and hold nothing",
            ),
            (
                &builder.open,
                MechanismLossCode::JointLimitOmitted,
                "joint(s) have a limit that a link model does not state, and move further",
            ),
            (
                &builder.uncoupled,
                MechanismLossCode::CouplingNotInModel,
                "coupling(s) relate no two free coordinates of a link model, or state no ratio",
            ),
            (
                &builder.undriven,
                MechanismLossCode::JointDriveOmitted,
                "joint(s) have a drive that states an acceleration or is on no free coordinate",
            ),
            (
                &moving,
                MechanismLossCode::BodyVelocityOmitted,
                "body(ies) state a speed and start at rest",
            ),
            (
                &shapes.hulls.into_iter().collect(),
                MechanismLossCode::ColliderHull,
                "body(ies) state another collider than their convex hull and collide as the hull",
            ),
            (
                &shapes.flat.into_iter().collect(),
                MechanismLossCode::ColliderFlat,
                "body(ies) enclose no volume and do not collide",
            ),
            (
                &shapes.stretched.into_iter().collect(),
                MechanismLossCode::ColliderStretched,
                "collider(s) are stretched to a shape that is no primitive, and do not collide",
            ),
            (
                &shapes.bare.into_iter().collect(),
                MechanismLossCode::BodyWithoutSurface,
                "body(ies) have no surface and are not shown",
            ),
            (
                &shapes.colored.into_iter().collect(),
                MechanismLossCode::FaceColorOmitted,
                "body(ies) have faces with a color of their own, which take that of the body",
            ),
            (
                &responses,
                MechanismLossCode::MaterialResponseOmitted,
                "material(s) state a restitution or a second friction, and keep one friction",
            ),
        ] {
            if !records.is_empty() {
                losses.push(code.note(format!("{} {what}: {}", records.len(), records.join(", "))));
            }
        }
        let features = ir.design.features.iter();
        let history = features.filter(|feature| {
            let operation = &feature.definition.operation;
            !matches!(
                operation,
                FeatureOperation::Joint(_) | FeatureOperation::RigidGroup(_)
            )
        });
        let history = history.count();
        if history > 0 {
            losses.push(MechanismLossCode::FeatureNotInModel.note(format!(
                "a link model has no design history: {history} feature(s) are left out"
            )));
        }
        builder.robot
    }
}

/// The place in the document of a world where gravity acts against z, and the
/// gravity.
fn gravity(ir: &CadIr) -> (Transform, f64) {
    let scene = ir.model.physics_scenes.first();
    let stated = scene.and_then(|scene| scene.gravity_direction);
    let up = stated.map_or(
        match ir.up_axis {
            Some(UpAxis::Y) => Vector3::new(0.0, 1.0, 0.0),
            _ => Vector3::new(0.0, 0.0, 1.0),
        },
        |down| down.as_raw().scale(-1.0),
    );
    let Vector3 { x, y, z } = up;
    // The least turn from z to `up` keeps the axes of a document with z up.
    let world = if z < ROTATION_TOLERANCE - 1.0 {
        Transform::affine([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, -1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
        ])
    } else {
        let share = 1.0 / (1.0 + z);
        Transform::affine([
            [1.0 - share * x * x, -share * x * y, x, 0.0],
            [-share * x * y, 1.0 - share * y * y, y, 0.0],
            [-x, -y, z, 0.0],
        ])
    };
    let magnitude = scene.and_then(|scene| scene.gravity_magnitude);
    let magnitude = magnitude.map_or(GRAVITY, |stated| stated.get() * METRE);
    (world.unwrap_or_default(), magnitude)
}

/// `placement` without its scale. `None` where it mirrors or shears.
fn rigid(placement: Transform) -> Option<Transform> {
    Some(Transform::from(
        placement.scaled_rigid(ROTATION_TOLERANCE)?.0,
    ))
}

/// The coordinates of a link: those of its part without their scale, and with
/// x turned back where the placement of the part mirrors it.
struct Upright {
    place: Transform,
    /// The scale along each axis. `None` where the placement shears.
    scale: Option<[f64; 3]>,
    mirrored: bool,
}

impl Upright {
    fn of(placement: Transform) -> Self {
        let sizes = placement.linear_columns().map(|column| column.get().norm());
        let mirror = |placement: Transform| placement.compose(mirror()?).ok();
        let unscaled = || {
            let mut columns = placement.linear_columns().map(FiniteVector3::get);
            for (column, size) in columns.iter_mut().zip(sizes) {
                *column = column.scale(1.0 / size);
            }
            let turned = Transform::from_columns(columns)?;
            Some(turned.with_translation(placement.translation()))
        };
        for (unscale, mirrored) in [(false, false), (false, true), (true, false), (true, true)] {
            let found = if unscale { unscaled() } else { Some(placement) };
            let found = if mirrored {
                found.and_then(mirror)
            } else {
                found
            };
            if let Some(place) = found.and_then(rigid) {
                return Self {
                    place,
                    scale: Some(sizes),
                    mirrored,
                };
            }
        }
        // The axes of a sheared part are no axes of a link.
        let place = Transform::identity().with_translation(placement.translation());
        Self {
            place,
            scale: None,
            mirrored: false,
        }
    }
}

/// The transform that turns x around.
fn mirror() -> Option<Transform> {
    Transform::affine([
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
}

/// Names of ASCII letters, digits, and underscores, each given once. Each name
/// has the last count that was added to it.
#[derive(Debug, Default)]
pub struct Names(BTreeMap<String, u64>);

impl Names {
    /// The names `given`, and no other.
    pub fn of<'a>(given: impl IntoIterator<Item = &'a str>) -> Self {
        Self(given.into_iter().map(|name| (name.to_owned(), 1)).collect())
    }

    /// The name `stated`, or `kind` where it has no letter or digit, with a
    /// count where it is given already.
    pub fn unique(&mut self, stated: Option<&str>, kind: &str) -> String {
        let mut base: String = stated
            .unwrap_or_default()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        if !base.contains(|c: char| c.is_ascii_alphanumeric()) {
            kind.clone_into(&mut base);
        }
        let mut name = base.clone();
        let mut count = self.0.get(&base).copied().unwrap_or(1);
        while self.0.contains_key(&name) {
            count += 1;
            name = format!("{base}_{count}");
        }
        self.0.insert(base, count);
        self.0.insert(name.clone(), 1);
        name
    }
}

struct Builder<'ir> {
    ir: &'ir CadIr,
    parts: &'ir [Part],
    /// The parts that stay in place.
    still: BTreeSet<usize>,
    /// The names that the source shows, by what has them.
    titles: BTreeMap<&'ir str, &'ir str>,
    sides: JointSides<'ir>,
    /// From the coordinates of the world to those of the document.
    world: Transform,
    /// The part of each component that is one.
    of: BTreeMap<&'ir OccurrenceId, usize>,
    /// The link of each part.
    at: BTreeMap<usize, usize>,
    /// The freedoms of the joints that hold links.
    freedoms: BTreeMap<(&'ir str, DriveAxis), At>,
    names: Names,
    joint_names: Names,
    robot: Robot,
    /// The joints that the model leaves out.
    unread: Vec<&'ir str>,
    /// The joints with a limit that the model leaves out.
    open: Vec<&'ir str>,
    /// The joints with a drive that the model leaves out.
    undriven: Vec<&'ir str>,
    /// The couplings that the model leaves out.
    uncoupled: Vec<&'ir str>,
}

/// The name that the source shows for each component, definition, and body.
fn titles<'ir>(ir: &'ir CadIr, assembly: &Assembly) -> BTreeMap<&'ir str, &'ir str> {
    let definitions = ir.model.product_definitions.iter();
    let mut titles: BTreeMap<_, _> = definitions
        .filter_map(|definition| Some((definition.id.as_str(), definition.name()?)))
        .collect();
    let components = assembly.components.values();
    let prototypes: BTreeMap<_, _> = components
        .filter_map(|component| Some((component.occurrence()?, component.definition.as_str())))
        .collect();
    let occurrences = ir.model.occurrences.iter();
    let occurrences: Vec<_> = occurrences
        .filter_map(|placed| {
            let prototype = prototypes.get(&placed.id);
            let of_definition = prototype.and_then(|prototype| titles.get(prototype).copied());
            Some((
                placed.id.as_str(),
                placed.name.as_deref().or(of_definition)?,
            ))
        })
        .collect();
    let bodies = ir.geometry.bodies.iter();
    let bodies = bodies.filter_map(|body| Some((body.id.as_str(), body.name.as_deref()?)));
    titles.extend(occurrences.into_iter().chain(bodies));
    titles
}

impl<'ir> Builder<'ir> {
    fn trees(&mut self) {
        let trees = link_trees(self.ir, |feature| self.placed(feature).is_some());
        for tree in &trees {
            let grounded = tree
                .joints
                .first()
                .is_some_and(|held| held.parent.is_none());
            if let (Some(&base), false) = (self.of.get(tree.base), grounded) {
                self.loose(base);
            }
            for held in &tree.joints {
                self.hold(held);
            }
        }
        for (index, part) in self.parts.iter().enumerate() {
            if part.target.is_some() && !self.at.contains_key(&index) {
                self.loose(index);
            }
        }
        for feature in trees.into_iter().flat_map(|tree| tree.closing) {
            if self.close(feature).is_none() {
                self.unread.push(feature.id.as_str());
            }
        }
        let ranges = self.ir.design.features.iter().filter(|feature| {
            let stated =
                feature.unstated.is_none() && feature.suppressed != Some(Dimension::Literal(true));
            stated
                && matches!(&feature.definition.operation, FeatureOperation::Joint(joint)
                    if crate::parts::ranges(joint))
        });
        self.unread
            .extend(ranges.map(|feature| feature.id.as_str()));
    }

    /// Adds the link that `held` holds, or lets it loose where the joint is not
    /// read.
    fn hold(&mut self, held: &TreeJoint<'ir>) {
        let Some(&child) = self.of.get(held.child) else {
            return;
        };
        let parent = held.parent.map(|parent| self.of.get(parent).copied());
        let read = parent.map_or(Some(None), |parent| parent.map(Some));
        let read = read.and_then(|parent| {
            let link = match parent {
                Some(parent) => Some(*self.at.get(&parent)?),
                None => None,
            };
            let place = self.within(parent, child)?;
            let (joint, freedoms) = self.joint(held.feature, held.child_side)?;
            Some((link, place, joint, freedoms))
        });
        let Some((parent, place, joint, freedoms)) = read else {
            self.unread.push(held.feature.id.as_str());
            self.loose(child);
            return;
        };
        let link = On::Link(self.robot.links.len());
        self.register(held.feature, link, &joint, freedoms);
        self.link(
            child,
            Held::By(Hold {
                parent,
                place,
                joint,
            }),
        );
    }

    /// Adds the link of the part at `index`, which no joint holds.
    fn loose(&mut self, index: usize) {
        let Some(place) = self.within(None, index) else {
            return;
        };
        let held = if self.still.contains(&index) {
            let joint = Joint::fixed(self.joint_names.unique(None, "fixed"), place);
            Held::By(Hold {
                parent: None,
                place,
                joint,
            })
        } else {
            Held::Free(place)
        };
        self.link(index, held);
    }

    fn link(&mut self, index: usize, held: Held) {
        let part = &self.parts[index];
        let target = part.target.as_ref();
        let title = target.and_then(|target| self.titles.get(crate::name(target)));
        let name = self.names.unique(title.copied(), "link");
        self.at.insert(index, self.robot.links.len());
        self.robot.links.push(Link {
            name,
            held,
            inertial: Inertial::ball(LIGHT),
            shapes: Vec::new(),
        });
    }

    /// Notes where the coordinates of `joint` are. No other coordinate follows
    /// or leads a ball.
    fn register(&mut self, feature: &'ir Feature, on: On, joint: &Joint, freedoms: Vec<DriveAxis>) {
        let own = joint.freedoms.iter().zip(freedoms).enumerate();
        let own = own.filter(|(_, (freedom, _))| freedom.motion != Motion::Ball);
        self.freedoms
            .extend(own.map(|(index, (_, axis))| ((feature.id.as_str(), axis), (on, index))));
    }

    /// The place in the document of the link of a part; `None` is the world.
    fn place(&self, part: Option<usize>) -> Transform {
        part.map_or(self.world, |part| {
            Upright::of(self.parts[part].placement).place
        })
    }

    /// The place of the link of `part` in that of `above`.
    fn within(&self, above: Option<usize>, part: usize) -> Option<Pose> {
        let inward = self.place(above).try_inverse_affine().ok()?;
        Some(Pose::of(inward.compose(self.place(Some(part))).ok()?))
    }

    /// Adds a joint between two components that joints hold already.
    fn close(&mut self, feature: &'ir Feature) -> Option<()> {
        let (joint, _) = applied_motion(feature)?;
        let pair = self.sides.of(feature, joint)?;
        let mut parts = [None; 2];
        for (part, side) in parts.iter_mut().zip(pair) {
            if let Some(component) = side.component {
                *part = Some(*self.of.get(component)?);
            }
        }
        let (above, part, side) = match parts {
            [above, Some(part)] => (above, part, 1),
            [Some(part), None] => (None, part, 0),
            [None, None] => return None,
        };
        if above == Some(part) {
            return Some(());
        }
        let parent = match above {
            Some(above) => Some(*self.at.get(&above)?),
            None => None,
        };
        let link = *self.at.get(&part)?;
        let place = self.within(above, part)?;
        let (joint, freedoms) = self.joint(feature, side)?;
        let on = On::Loop(self.robot.loops.len());
        self.register(feature, on, &joint, freedoms);
        let hold = Hold {
            parent,
            place,
            joint,
        };
        self.robot.loops.push((link, hold));
        Some(())
    }

    fn follow(&mut self) {
        let at = |end: &Coordinate<'_>| {
            let key = (end.feature.id.as_str(), end.freedom);
            self.freedoms.get(&key).copied()
        };
        let metres = |end: &Coordinate<'_>| {
            if end.freedom.is_rotation() {
                1.0
            } else {
                METRE
            }
        };
        let found = followers(self.ir, |end| at(end).is_some());
        let held: BTreeSet<_> = found.iter().map(|follower| &follower.coupling.id).collect();
        let features = self.ir.design.features.iter();
        let couplings = features.filter(|feature| applied_coupling(feature).is_some());
        let uncoupled = couplings.filter(|feature| !held.contains(&feature.id));
        let uncoupled = uncoupled.map(|feature| feature.id.as_str()).collect();
        let found = found.iter().filter_map(|follower| {
            let own = metres(&follower.follower);
            Some(Follower {
                follower: at(&follower.follower)?,
                leader: at(&follower.leader)?,
                rate: follower.rate * own / metres(&follower.leader),
                offset: follower.offset * own,
            })
        });
        self.robot.followers = found.collect();
        self.uncoupled = uncoupled;
    }

    /// Gives the links their mass, and returns the names of those without one,
    /// and of those whose moments of inertia it raises.
    fn masses(&mut self, assembly: &Assembly) -> (Vec<&str>, Vec<&str>) {
        let stated = Stated::of(self.ir, assembly);
        let (mut light, mut raised) = (Vec::new(), Vec::new());
        for (&index, &at) in &self.at {
            let part = &self.parts[index];
            let properties = part.target.as_ref().map(|target| stated.part(part, target));
            let upright = Upright::of(part.placement);
            let inertial = properties
                .and_then(|properties| Inertial::of(&properties, part.placement, &upright));
            match inertial {
                Some(mut inertial) => {
                    if inertial.thicken() {
                        raised.push(at);
                    }
                    self.robot.links[at].inertial = inertial;
                }
                None => light.push(at),
            }
        }
        let links = &self.robot.links;
        let named = |mut at: Vec<usize>| -> Vec<&str> {
            at.sort_unstable();
            let names = at.into_iter().map(|at| links[at].name.as_str());
            names.collect()
        };
        (named(light), named(raised))
    }
}

impl Inertial {
    /// A ball of water.
    fn ball(mass: f64) -> Self {
        let radius = (0.75 * mass / (WATER * std::f64::consts::PI)).portable_powf(1.0 / 3.0);
        Self {
            mass,
            center: Pose::default(),
            moments: [0.4 * mass * radius * radius; 3],
        }
    }

    /// Raises the two smaller moments until their sum is above the greatest
    /// one, and returns whether they were too small by more than a rounding.
    fn thicken(&mut self) -> bool {
        let [mut least, mut middle, mut greatest] = self.moments.each_mut();
        if *least > *middle {
            std::mem::swap(&mut least, &mut middle);
        }
        if *middle > *greatest {
            std::mem::swap(&mut middle, &mut greatest);
        }
        if *least > *middle {
            std::mem::swap(&mut least, &mut middle);
        }
        let share = THICKNESS * *greatest;
        let short = *greatest - *least - *middle + share;
        if short <= 0.0 {
            return false;
        }
        // The middle one stays the middle one.
        let raised = (short / 2.0).min(*greatest - *middle);
        *middle += raised;
        *least += short - raised;
        short > 2.0 * share
    }

    /// The properties of a part at `placement` in the coordinates of its link.
    /// A mass without an inertia is a ball of water.
    fn of(properties: &Properties, placement: Transform, upright: &Upright) -> Option<Self> {
        let ball = Self::ball(properties.mass?.get());
        let center = match properties.center {
            Some(center) => {
                let inward = upright.place.try_inverse_affine().ok()?;
                let center = inward.compose(placement).ok()?.apply_point(center.get())?;
                let Point3 { x, y, z } = center.get();
                [x, y, z].map(|value| value * METRE)
            }
            None => [0.0; 3],
        };
        let inertia = properties.inertia.as_ref();
        let inertia =
            inertia.filter(|inertia| inertia.moments.iter().any(|moment| moment.get() > 0.0));
        let mut axes = inertia.and_then(|inertia| inertia.axes).unwrap_or_default();
        if upright.mirrored {
            let mirror = mirror()?;
            axes = mirror.compose(axes).ok()?.compose(mirror).ok()?;
        }
        Some(Self {
            center: Pose {
                position: center,
                rotation: Pose::of(axes).rotation,
            },
            moments: inertia.map_or(ball.moments, |inertia| {
                inertia.moments.map(|moment| moment.get() * METRE * METRE)
            }),
            ..ball
        })
    }
}

#[cfg(test)]
mod tests;
