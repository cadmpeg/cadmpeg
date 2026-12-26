// SPDX-License-Identifier: Apache-2.0
//! The `UsdPhysics` schemas (spec §16): joints, rigid bodies, mass,
//! collision, articulation roots, and physics materials, in scene units.

use std::collections::BTreeMap;

use crate::schema::physx::Freedom;
use crate::schema::{boolean, token, vector, Issues};
use crate::stage::Prim;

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
}

impl JointType {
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
    fn read(
        prim: &Prim<'_>,
        [low, high]: [&str; 2],
        issues: &mut Issues,
        unread: &mut Vec<String>,
    ) -> Self {
        let mut end = |name: &str| {
            let value = number(prim, name, issues)?;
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
        matches!((self.low, self.high), (Some(low), Some(high)) if low > high)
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
    pub(crate) bool_options: Vec<(String, bool)>,
    pub(crate) ratio: Option<f64>,
    pub(crate) coupled: Vec<Option<String>>,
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

fn number(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<f64> {
    vector(prim, name, 1, issues)?.first().copied()
}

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

/// Reads a token that must be one of `choices`, and names one that is not.
fn choice<T: Copy>(
    prim: &Prim<'_>,
    name: &str,
    choices: &[(&str, T)],
    issues: &mut Issues,
    unread: &mut Vec<String>,
) -> Option<T> {
    let stated = token(prim, name, issues)?;
    let found = choices.iter().find(|(token, _)| *token == stated);
    if found.is_none() {
        unread.push(format!("{name} ({stated})"));
    }
    found.map(|(_, value)| *value)
}

fn tuple<const N: usize>(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<[f64; N]> {
    let values = vector(prim, name, N, issues)?;
    let mut out = [0.0; N];
    for (slot, value) in out.iter_mut().zip(values) {
        *slot = value;
    }
    Some(out)
}

fn single_target(prim: &Prim<'_>, name: &str) -> Option<String> {
    match prim.relationship_targets(name).as_slice() {
        [target] => Some(target.clone()),
        _ => None,
    }
}

/// The body that a side of a joint names, or the error that it does not name
/// one prim of the stage.
fn body(prim: &Prim<'_>, name: &str) -> Result<Option<String>, ()> {
    match prim.relationship_targets(name).as_slice() {
        [target] => Ok(Some(target.clone())),
        [] if prim.authored_relationship_targets(name).is_empty() => Ok(None),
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
            target_position: number(prim, &name("targetPosition"), issues),
            target_velocity: number(prim, &name("targetVelocity"), issues),
            stiffness: number(prim, &name("stiffness"), issues),
            damping: number(prim, &name("damping"), issues),
            max_force: number(prim, &name("maxForce"), issues)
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
    let carried = |name: &str| {
        schemas.iter().any(|schema| {
            let (base, instance) = crate::schema::physx::split(schema);
            crate::schema::physx::find(base, instance, name).is_some()
        })
    };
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
                && !carried(name)
        })
        .map(str::to_owned)
        .collect();
    dropped.append(&mut unread);
    JointData {
        kind,
        bodies: match ["physics:body0", "physics:body1"].map(|name| body(prim, name)) {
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
        .filter_map(|name| number(prim, name, issues).map(|value| (name.to_owned(), value)))
        .filter(|(_, value)| value.is_finite())
        .collect(),
        bool_options: [
            "physics:collisionEnabled",
            "physics:excludeFromArticulation",
        ]
        .into_iter()
        .filter(|name| prim.property_names().contains(name))
        .filter_map(|name| boolean(prim, name, issues).map(|value| (name.to_owned(), value)))
        .collect(),
        ratio: match kind {
            JointType::Gear => checked(prim, "physics:gearRatio", issues, all_finite),
            JointType::RackPinion => checked(prim, "physics:ratio", issues, all_finite),
            _ => None,
        }
        .map(|[ratio]| ratio),
        coupled: match kind {
            JointType::Gear => vec![
                single_target(prim, "physics:hinge0"),
                single_target(prim, "physics:hinge1"),
            ],
            JointType::RackPinion => vec![
                single_target(prim, "physics:hinge"),
                single_target(prim, "physics:prismatic"),
            ],
            _ => Vec::new(),
        },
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
        .filter(|name| name.starts_with("physics:"))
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
    let carried = |name: &str| {
        name.starts_with("xformOp")
            || PRIMITIVE_PROPERTIES.contains(&name)
            || schemas.iter().any(|schema| {
                let (base, instance) = crate::schema::physx::split(schema);
                crate::schema::physx::find(base, instance, name).is_some()
            })
    };
    schemas.contains("PhysicsCollisionAPI")
        && schemas.iter().all(|schema| collision(schema))
        && prim.property_names().into_iter().all(carried)
        && token(prim, "purpose", issues).as_deref() == Some("guide")
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PrimitiveShape {
    Capsule {
        axis: usize,
        height: f64,
        radius: f64,
    },
    Sphere {
        radius: f64,
    },
    Cube {
        size: f64,
    },
}

pub(crate) fn primitive_shape(
    prim: &Prim<'_>,
    issues: &mut Issues,
) -> Result<PrimitiveShape, &'static str> {
    let mut dimension = |name: &str, fallback: f64| {
        vector(prim, name, 1, issues)
            .and_then(|values| values.first().copied())
            .unwrap_or(fallback)
    };
    let shape = match prim.type_name() {
        Some("Capsule") => {
            let height = dimension("height", 1.0);
            let radius = dimension("radius", 0.5);
            let axis = match token(prim, "axis", issues).as_deref() {
                Some("X") => 0,
                Some("Y") => 1,
                None | Some("Z") => 2,
                Some(_) => return Err("the axis is not X, Y, or Z"),
            };
            PrimitiveShape::Capsule {
                axis,
                height,
                radius,
            }
        }
        Some("Sphere") => PrimitiveShape::Sphere {
            radius: dimension("radius", 1.0),
        },
        Some("Cube") => PrimitiveShape::Cube {
            size: dimension("size", 2.0),
        },
        _ => return Err("the prim is not a capsule, sphere, or cube"),
    };
    let dimensions: &[f64] = match &shape {
        PrimitiveShape::Capsule { height, radius, .. } => &[*height, *radius],
        PrimitiveShape::Sphere { radius } => &[*radius],
        PrimitiveShape::Cube { size } => &[*size],
    };
    if dimensions
        .iter()
        .all(|value| value.is_finite() && *value > 0.0)
    {
        Ok(shape)
    } else {
        Err("a dimension is not positive")
    }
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
