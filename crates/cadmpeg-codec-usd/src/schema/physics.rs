// SPDX-License-Identifier: Apache-2.0
//! The `UsdPhysics` schemas (spec §16): joints, rigid bodies, mass,
//! collision, articulation roots, and physics materials, in scene units.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_ir::design::ops::joint::bounds_reversed;

use crate::schema::physx::Freedom;
use crate::schema::{boolean, choice, real, token, vector, Issues};
use crate::stage::Prim;

/// The schema of the body between two joints that together are one joint
/// (spec §16.4).
pub(crate) const LINK_API: &str = "CadmpegJointLinkAPI";
/// The mass of a link in kilograms: small beside that of a part, and large
/// enough for the solvers, which refuse a body without a mass.
pub(crate) const LINK_MASS: f64 = 1e-6;
/// The moments of inertia of a link in kilogram square millimetres.
pub(crate) const LINK_INERTIA: f64 = 1e-4;
/// The schema of a body that does not collide with the bodies it names.
pub(crate) const FILTERED_PAIRS_API: &str = "PhysicsFilteredPairsAPI";
pub(crate) const FILTERED_PAIRS: &str = "physics:filteredPairs";

/// A joint coordinate that is smaller is zero, in degrees or millimetres: a
/// source states placements with six digits.
pub(crate) const STILL: f64 = 1e-3;

/// The joint prim types (spec §16.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JointType {
    Fixed,
    Revolute,
    Prismatic,
    Spherical,
    Distance,
    Generic,
    Gear,
    RackPinion,
}

impl JointType {
    pub(crate) fn of(type_name: &str) -> Option<Self> {
        Some(match type_name {
            "PhysicsFixedJoint" => Self::Fixed,
            "PhysicsRevoluteJoint" => Self::Revolute,
            "PhysicsPrismaticJoint" => Self::Prismatic,
            "PhysicsSphericalJoint" => Self::Spherical,
            "PhysicsDistanceJoint" => Self::Distance,
            "PhysicsJoint" => Self::Generic,
            "PhysxPhysicsGearJoint" => Self::Gear,
            "PhysxPhysicsRackAndPinionJoint" => Self::RackPinion,
            _ => return None,
        })
    }

    /// The kind of the one freedom that a solver value of the joint is
    /// about, where the value does not name it (spec §16.8).
    pub(crate) fn freedom(self) -> Freedom {
        match self {
            Self::Prismatic | Self::Distance => Freedom::Linear,
            Self::Revolute
            | Self::Spherical
            | Self::Fixed
            | Self::Generic
            | Self::Gear
            | Self::RackPinion => Freedom::Angular,
        }
    }
}

/// One drive of a joint (spec §16.5), in scene units and degrees. Its
/// numbers are the authored ones, but no maximum force stands for infinity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Drive {
    pub(crate) instance: String,
    pub(crate) acceleration: bool,
    pub(crate) target_position: Option<f64>,
    pub(crate) target_velocity: Option<f64>,
    pub(crate) stiffness: Option<f64>,
    pub(crate) damping: Option<f64>,
    pub(crate) max_force: Option<f64>,
}

/// The two ends of a joint limit (spec §16.4, §16.5), in scene units or
/// degrees.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Limit {
    pub(crate) low: Option<f64>,
    pub(crate) high: Option<f64>,
}

impl Limit {
    pub(crate) const FREE: Self = Self {
        low: None,
        high: None,
    };
    pub(crate) const LOCKED: Self = Self {
        low: Some(1.0),
        high: Some(-1.0),
    };

    fn read(
        prim: &Prim<'_>,
        [low, high]: [&str; 2],
        issues: &mut Issues,
        unread: &mut Vec<String>,
    ) -> Self {
        let mut end = |name: &str| {
            let value = real(prim, name, issues)?;
            if value.is_nan() {
                unread.push(format!("{name} (NaN)"));
                return None;
            }
            Some(value)
        };
        Self {
            low: end(low),
            high: end(high),
        }
    }

    /// Whether the ends are reversed, which locks the freedom of a
    /// `PhysicsLimitAPI`.
    pub(crate) fn locks(&self) -> bool {
        matches!((self.low, self.high), (Some(low), Some(high)) if bounds_reversed(&low, &high))
    }

    /// The ends that bound the freedom; an infinite end does not.
    pub(crate) fn range(&self) -> [Option<f64>; 2] {
        [self.low, self.high].map(|end| end.filter(|value| value.is_finite()))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct JointData {
    pub(crate) kind: JointType,
    /// The body of each side, where none is the world. Absent when a side
    /// does not name one prim of the stage.
    pub(crate) bodies: Option<[Option<String>; 2]>,
    pub(crate) positions: [[f64; 3]; 2],
    pub(crate) rotations: [[f64; 4]; 2],
    pub(crate) axis: char,
    pub(crate) cone_axis: Option<&'static str>,
    pub(crate) limit: Limit,
    pub(crate) distance: Limit,
    pub(crate) enabled: bool,
    pub(crate) drives: Vec<Drive>,
    pub(crate) limits: BTreeMap<String, Limit>,
    pub(crate) real_options: Vec<(String, f64)>,
    /// The value of `physics:collisionEnabled`.
    pub(crate) collision: Option<bool>,
    /// The value of `physics:excludeFromArticulation`.
    pub(crate) outside_articulation: Option<bool>,
    pub(crate) ratio: Option<f64>,
    pub(crate) coupled: Vec<Option<String>>,
    pub(crate) coupled_ambiguous: bool,
    pub(crate) dropped: Vec<String>,
}

const JOINT_PROPERTIES: &[&str] = &[
    "physics:body0",
    "physics:body1",
    "physics:localPos0",
    "physics:localPos1",
    "physics:localRot0",
    "physics:localRot1",
    "physics:axis",
    "physics:lowerLimit",
    "physics:upperLimit",
    "physics:minDistance",
    "physics:maxDistance",
    "physics:jointEnabled",
];

const COUPLING_PROPERTIES: &[&str] = &[
    "physics:gearRatio",
    "physics:ratio",
    "physics:hinge0",
    "physics:hinge1",
    "physics:hinge",
    "physics:prismatic",
];

/// Reads a tuple that must be `valid`, and reports one that is not.
fn checked<const N: usize>(
    prim: &Prim<'_>,
    name: &str,
    issues: &mut Issues,
    valid: impl Fn(&[f64; N]) -> bool,
) -> Option<[f64; N]> {
    let values = tuple(prim, name, issues)?;
    if !valid(&values) {
        issues.malformed(prim, name, "the value is out of range");
        return None;
    }
    Some(values)
}

fn all_finite<const N: usize>(values: &[f64; N]) -> bool {
    values.iter().all(|value| value.is_finite())
}

fn nonnegative<const N: usize>(values: &[f64; N]) -> bool {
    all_finite(values) && values.iter().all(|value| *value >= 0.0)
}

fn magnitude(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<f64> {
    checked(prim, name, issues, nonnegative).map(|[value]| value)
}

fn tuple<const N: usize>(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<[f64; N]> {
    let values = vector(prim, name, N, issues)?;
    let mut out = [0.0; N];
    for (slot, value) in out.iter_mut().zip(values) {
        *slot = value;
    }
    Some(out)
}

/// The single prim target that a relationship names, or `Err(())` when it
/// names more than one target or leaves an authored target unmapped.
fn single_target(prim: &Prim<'_>, name: &str) -> Result<Option<String>, ()> {
    let (targets, unmapped) = prim.relationship_targets_checked(name);
    if unmapped {
        return Err(());
    }
    match targets.as_slice() {
        [target] => Ok(Some(target.clone())),
        [] => Ok(None),
        _ => Err(()),
    }
}

pub(crate) fn joint(prim: &Prim<'_>, kind: JointType, issues: &mut Issues) -> JointData {
    let mut unread = Vec::new();
    let mut drives = Vec::new();
    for schema in prim.api_schemas() {
        let Some(instance) = schema.strip_prefix("PhysicsDriveAPI:") else {
            continue;
        };
        let name = |field: &str| format!("drive:{instance}:physics:{field}");
        drives.push(Drive {
            instance: instance.to_owned(),
            acceleration: choice(
                prim,
                &name("type"),
                &[("force", false), ("acceleration", true)],
                issues,
                &mut unread,
            )
            .unwrap_or(false),
            target_position: real(prim, &name("targetPosition"), issues),
            target_velocity: real(prim, &name("targetVelocity"), issues),
            stiffness: real(prim, &name("stiffness"), issues),
            damping: real(prim, &name("damping"), issues),
            max_force: real(prim, &name("maxForce"), issues)
                .filter(|value| *value != f64::INFINITY),
        });
    }
    let mut limits = BTreeMap::new();
    for schema in prim.api_schemas() {
        let Some(instance) = schema.strip_prefix("PhysicsLimitAPI:") else {
            continue;
        };
        let [low, high] = ["low", "high"].map(|end| format!("limit:{instance}:physics:{end}"));
        limits.insert(
            instance.to_owned(),
            Limit::read(prim, [&low, &high], issues, &mut unread),
        );
    }
    let limit = Limit::read(
        prim,
        ["physics:lowerLimit", "physics:upperLimit"],
        issues,
        &mut unread,
    );
    let mut distance = Limit::read(
        prim,
        ["physics:minDistance", "physics:maxDistance"],
        issues,
        &mut unread,
    );
    for end in [&mut distance.low, &mut distance.high] {
        *end = end.filter(|value| *value >= 0.0);
    }
    let instances: Vec<String> = drives.iter().map(|drive| drive.instance.clone()).collect();
    let coupling = matches!(kind, JointType::Gear | JointType::RackPinion);
    let authored_axis = choice(
        prim,
        "physics:axis",
        &["X", "Y", "Z"].map(|axis| (axis, axis)),
        issues,
        &mut unread,
    );
    let schemas = crate::schema::physx::applied(prim);
    let carried = crate::schema::physx::Carried::by(&schemas);
    let mut dropped: Vec<String> = prim
        .property_names()
        .into_iter()
        .filter(|name| {
            let drive = name
                .strip_prefix("drive:")
                .and_then(|rest| rest.split_once(':'))
                .is_some_and(|(instance, _)| instances.iter().any(|known| known == instance));
            (!JOINT_PROPERTIES.contains(name)
                || (name == &"physics:axis"
                    && kind == JointType::Spherical
                    && authored_axis.is_some()))
                && (!coupling || !COUPLING_PROPERTIES.contains(name))
                && !drive
                && name.contains("physics:")
                && !carried.holds(name)
        })
        .map(str::to_owned)
        .collect();
    dropped.append(&mut unread);
    let couple = |names: [&str; 2]| {
        let pair = names.map(|name| single_target(prim, name));
        let ambiguous = pair.iter().any(Result::is_err);
        (
            pair.into_iter().map(|r| r.ok().flatten()).collect(),
            ambiguous,
        )
    };
    let (coupled, coupled_ambiguous) = match kind {
        JointType::Gear => couple(["physics:hinge0", "physics:hinge1"]),
        JointType::RackPinion => couple(["physics:hinge", "physics:prismatic"]),
        _ => (Vec::new(), false),
    };
    JointData {
        kind,
        bodies: match ["physics:body0", "physics:body1"].map(|name| single_target(prim, name)) {
            [Ok(first), Ok(second)] => Some([first, second]),
            _ => None,
        },
        positions: [
            tuple(prim, "physics:localPos0", issues).unwrap_or_default(),
            tuple(prim, "physics:localPos1", issues).unwrap_or_default(),
        ],
        rotations: [
            tuple(prim, "physics:localRot0", issues).unwrap_or([1.0, 0.0, 0.0, 0.0]),
            tuple(prim, "physics:localRot1", issues).unwrap_or([1.0, 0.0, 0.0, 0.0]),
        ],
        axis: authored_axis
            .and_then(|axis| axis.chars().next())
            .unwrap_or('X'),
        cone_axis: authored_axis.filter(|_| kind == JointType::Spherical),
        limit,
        distance,
        enabled: boolean(prim, "physics:jointEnabled", issues).unwrap_or(true),
        drives,
        limits,
        real_options: [
            "physics:breakForce",
            "physics:breakTorque",
            "physics:coneAngle0Limit",
            "physics:coneAngle1Limit",
        ]
        .into_iter()
        .filter(|name| prim.property_names().contains(name))
        .filter_map(|name| real(prim, name, issues).map(|value| (name.to_owned(), value)))
        .filter(|(_, value)| value.is_finite())
        .collect(),
        collision: boolean(prim, "physics:collisionEnabled", issues),
        outside_articulation: boolean(prim, "physics:excludeFromArticulation", issues),
        ratio: match kind {
            JointType::Gear => checked(prim, "physics:gearRatio", issues, all_finite),
            JointType::RackPinion => checked(prim, "physics:ratio", issues, all_finite),
            _ => None,
        }
        .map(|[ratio]| ratio),
        coupled,
        coupled_ambiguous,
        dropped,
    }
}

/// The `PhysicsRigidBodyAPI` state of a prim (spec §16.2), in scene units
/// and degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RigidBodyData {
    pub(crate) kinematic: bool,
    pub(crate) enabled: bool,
    pub(crate) velocity: Option<[f64; 3]>,
    pub(crate) angular_velocity: Option<[f64; 3]>,
    pub(crate) starts_asleep: bool,
}

pub(crate) fn rigid_body(prim: &Prim<'_>, issues: &mut Issues) -> RigidBodyData {
    RigidBodyData {
        kinematic: boolean(prim, "physics:kinematicEnabled", issues).unwrap_or(false),
        enabled: boolean(prim, "physics:rigidBodyEnabled", issues).unwrap_or(true),
        velocity: checked(prim, "physics:velocity", issues, all_finite),
        angular_velocity: checked(prim, "physics:angularVelocity", issues, all_finite),
        starts_asleep: boolean(prim, "physics:startsAsleep", issues).unwrap_or(false),
    }
}

const BODY_PROPERTIES: &[(&str, &[&str])] = &[
    (
        "PhysicsRigidBodyAPI",
        &[
            "physics:rigidBodyEnabled",
            "physics:kinematicEnabled",
            "physics:velocity",
            "physics:angularVelocity",
            "physics:startsAsleep",
        ],
    ),
    (
        "PhysicsMassAPI",
        &[
            "physics:mass",
            "physics:density",
            "physics:centerOfMass",
            "physics:diagonalInertia",
            "physics:principalAxes",
        ],
    ),
    ("PhysicsCollisionAPI", &["physics:collisionEnabled"]),
    ("PhysicsMeshCollisionAPI", &["physics:approximation"]),
];

pub(crate) fn unread_body_properties(prim: &Prim<'_>) -> Vec<String> {
    let schemas = crate::schema::physx::applied(prim);
    let applied: Vec<&[&str]> = BODY_PROPERTIES
        .iter()
        .filter(|(schema, _)| schemas.contains(schema))
        .map(|(_, properties)| *properties)
        .collect();
    if applied.is_empty() {
        return Vec::new();
    }
    prim.property_names()
        .into_iter()
        // A filter is read with the joints.
        .filter(|name| name.starts_with("physics:") && *name != FILTERED_PAIRS)
        .filter(|name| !applied.iter().any(|properties| properties.contains(name)))
        .map(str::to_owned)
        .collect()
}

/// The `PhysicsMassAPI` values of a prim (spec §16.3), in scene units. A
/// zero mass, density, inertia, or principal frame, and a centre of mass at
/// negative infinity, are unauthored.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MassData {
    pub(crate) mass: Option<f64>,
    pub(crate) density: Option<f64>,
    pub(crate) center_of_mass: Option<[f64; 3]>,
    pub(crate) diagonal_inertia: Option<[f64; 3]>,
    pub(crate) principal_axes: Option<[f64; 4]>,
}

pub(crate) fn mass(prim: &Prim<'_>, issues: &mut Issues) -> MassData {
    let positive = |value: Option<f64>| value.filter(|value| *value > 0.0);
    MassData {
        mass: positive(magnitude(prim, "physics:mass", issues)),
        density: positive(magnitude(prim, "physics:density", issues)),
        center_of_mass: checked(prim, "physics:centerOfMass", issues, |point| {
            all_finite(point) || *point == [f64::NEG_INFINITY; 3]
        })
        .filter(all_finite),
        diagonal_inertia: checked(prim, "physics:diagonalInertia", issues, nonnegative)
            .filter(|moments: &[f64; 3]| moments.iter().any(|value| *value > 0.0)),
        principal_axes: checked(prim, "physics:principalAxes", issues, all_finite)
            .filter(|quaternion: &[f64; 4]| quaternion.iter().any(|value| *value != 0.0)),
    }
}

/// The values of a `PhysicsScene` prim (spec §16.7), in scene units. A
/// magnitude of `-inf` is standard gravity and reads as `None`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SceneData {
    pub(crate) gravity_direction: Option<[f64; 3]>,
    pub(crate) gravity_magnitude: Option<f64>,
}

pub(crate) fn scene(prim: &Prim<'_>, issues: &mut Issues) -> SceneData {
    SceneData {
        gravity_direction: checked(prim, "physics:gravityDirection", issues, all_finite)
            .filter(|direction: &[f64; 3]| direction.iter().any(|value| *value != 0.0)),
        gravity_magnitude: checked(prim, "physics:gravityMagnitude", issues, |[value]| {
            value.is_finite() || *value == f64::NEG_INFINITY
        })
        .map(|[value]| value)
        .filter(|value| value.is_finite()),
    }
}

/// The `PhysicsMaterialAPI` values of a material prim (spec §16.6), in
/// scene units.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MaterialData {
    pub(crate) density: Option<f64>,
    pub(crate) static_friction: Option<f64>,
    pub(crate) dynamic_friction: Option<f64>,
    pub(crate) restitution: Option<f64>,
}

pub(crate) fn material(prim: &Prim<'_>, issues: &mut Issues) -> MaterialData {
    MaterialData {
        density: magnitude(prim, "physics:density", issues).filter(|value| *value > 0.0),
        static_friction: magnitude(prim, "physics:staticFriction", issues),
        dynamic_friction: magnitude(prim, "physics:dynamicFriction", issues),
        restitution: magnitude(prim, "physics:restitution", issues),
    }
}

/// The `PhysicsCollisionAPI` and `PhysicsMeshCollisionAPI` values of a
/// prim (spec §16.3). Without the second schema a prim states no
/// approximation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CollisionData {
    pub(crate) enabled: bool,
    pub(crate) approximation: Option<String>,
}

const PRIMITIVE_PROPERTIES: &[&str] = &[
    "axis",
    "extent",
    "height",
    "material:binding:physics",
    "physics:collisionEnabled",
    "purpose",
    "radius",
    "size",
];

pub(crate) fn is_primitive_collider(prim: &Prim<'_>, issues: &mut Issues) -> bool {
    if !matches!(prim.type_name(), Some("Capsule" | "Sphere" | "Cube"))
        || !prim.children.is_empty()
        || !prim.external.is_empty()
    {
        return false;
    }
    let schemas = prim.api_schemas();
    let collision = |schema: &str| {
        matches!(schema, "PhysicsCollisionAPI" | "MaterialBindingAPI")
            || crate::schema::physx::holder(crate::schema::physx::split(schema).0)
                == Some(crate::schema::physx::Holder::Collision)
    };
    let carried = crate::schema::physx::Carried::by(&schemas);
    schemas.contains("PhysicsCollisionAPI")
        && schemas.iter().all(|schema| collision(schema))
        && prim.property_names().into_iter().all(|name| {
            name.starts_with("xformOp")
                || PRIMITIVE_PROPERTIES.contains(&name)
                || carried.holds(name)
        })
        && token(prim, "purpose", issues).as_deref() == Some("guide")
}

pub(crate) fn collision(prim: &Prim<'_>, issues: &mut Issues) -> CollisionData {
    CollisionData {
        enabled: boolean(prim, "physics:collisionEnabled", issues).unwrap_or(true),
        approximation: prim
            .api_schemas()
            .contains("PhysicsMeshCollisionAPI")
            .then(|| token(prim, "physics:approximation", issues))
            .flatten(),
    }
}
