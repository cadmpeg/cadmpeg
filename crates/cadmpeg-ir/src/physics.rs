// SPDX-License-Identifier: Apache-2.0
//! Physical properties for simulation: physics scenes, physical materials,
//! mass properties, rigid bodies, colliders, articulations, and the settings
//! of particular solvers.
//!
//! Masses are kilograms, densities kilograms per cubic millimetre, lengths
//! and positions millimetres, and moments of inertia kilogram square
//! millimetres.

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::design::ids::FeatureId;
use crate::ids::{
    ArticulationId, BodyId, ColliderId, MassPropertiesId, OccurrenceId, PhysicalMaterialId,
    PhysicsSceneId, ProductDefinitionId, RigidBodyId,
};
use crate::physics::material_data::MaterialData;
use crate::references::InstanceTarget;
use crate::scalar::UnitVector3;
use crate::scalar::{FinitePoint3, FiniteVector3};
use crate::scalar::{NonNegativeReal, PositiveReal};
use crate::transform::Transform;

pub mod material_data;
pub mod solver;

/// Conversion factor from kilograms per cubic metre (`kg/m^3`) to CADIR's
/// kilograms per cubic millimetre (`kg/mm^3`).
pub const KG_PER_M3_TO_KG_PER_MM3: f64 = 1.0e-9;

/// Conversion factor from grams per cubic centimetre (`g/cm^3`) to CADIR's
/// kilograms per cubic millimetre (`kg/mm^3`).
pub const G_PER_CM3_TO_KG_PER_MM3: f64 = 1.0e-6;

/// Conversion factor from square metres (`m^2`) to CADIR's square millimetres
/// (`mm^2`).
pub const SQUARE_MM_PER_SQUARE_M: f64 = 1.0e6;

/// Conversion factor from cubic metres (`m^3`) to CADIR's cubic millimetres
/// (`mm^3`).
pub const CUBIC_MM_PER_CUBIC_M: f64 = 1.0e9;

/// Conversion factor from kilogram square metres (`kg*m^2`) to CADIR's
/// kilogram square millimetres (`kg*mm^2`).
pub const KG_MM2_PER_KG_M2: f64 = 1.0e6;

/// The model entity that a physical record describes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum PhysicsTarget {
    /// One body, in its own coordinates.
    Body {
        /// The body.
        body: BodyId,
    },
    /// One placed occurrence, in the coordinates of its prototype.
    Occurrence {
        /// The occurrence.
        occurrence: OccurrenceId,
    },
    /// Every placement of a definition, in the definition's coordinates.
    Definition {
        /// The definition.
        definition: ProductDefinitionId,
    },
}

/// Bulk and contact properties of a material.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct PhysicalMaterial {
    /// Globally unique material identity.
    pub id: PhysicalMaterialId,
    /// Display name stored in the source.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<String>,
    /// Mass per unit volume in kilograms per cubic millimetre.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_density"
    )]
    pub density: Option<PositiveReal>,
    /// Coefficient of static friction.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_static_friction"
    )]
    pub static_friction: Option<NonNegativeReal>,
    /// Coefficient of kinetic friction.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_dynamic_friction"
    )]
    pub dynamic_friction: Option<NonNegativeReal>,
    /// Coefficient of restitution.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_restitution"
    )]
    pub restitution: Option<NonNegativeReal>,
    /// Engineering data of the material.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_data"
    )]
    pub data: Option<Box<MaterialData>>,
}

entity_schema!(PhysicalMaterial, PhysicalMaterial);

/// Principal moments of inertia about the center of mass.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct PrincipalInertia {
    /// Moments about the three principal axes, in kilogram square
    /// millimetres.
    pub moments: [NonNegativeReal; 3],
    /// Rotation from the target's axes to the principal axes. Its
    /// translation is zero. Absent when the principal axes are the target's
    /// axes.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_axes"
    )]
    pub axes: Option<Transform>,
}

/// Mass, density, center of mass, and inertia of a target.
///
/// A stated mass takes precedence over a density; a density takes precedence
/// over the density of the target's material.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct MassProperties {
    /// Globally unique record identity.
    pub id: MassPropertiesId,
    /// The described entity.
    pub target: InstanceTarget<PhysicsTarget>,
    /// Mass in kilograms.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_mass"
    )]
    pub mass: Option<PositiveReal>,
    /// Mass per unit volume in kilograms per cubic millimetre.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_density"
    )]
    pub density: Option<PositiveReal>,
    /// Center of mass in millimetres, in the target's coordinates.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_center_of_mass"
    )]
    pub center_of_mass: Option<FinitePoint3>,
    /// Principal moments of inertia.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_inertia"
    )]
    pub inertia: Option<PrincipalInertia>,
    /// The material of the target.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_material"
    )]
    pub material: Option<PhysicalMaterialId>,
}

entity_schema!(MassProperties, MassProperties);

/// The density that applies to `mass`: its own override when stated,
/// otherwise the density of `material`.
#[must_use]
pub fn effective_density(
    mass: &MassProperties,
    material: Option<&PhysicalMaterial>,
) -> Option<PositiveReal> {
    mass.density.or_else(|| material?.density)
}

impl MassProperties {
    /// A record that states nothing of `target` yet.
    #[must_use]
    pub const fn new(id: MassPropertiesId, target: InstanceTarget<PhysicsTarget>) -> Self {
        Self {
            id,
            target,
            mass: None,
            density: None,
            center_of_mass: None,
            inertia: None,
            material: None,
        }
    }
}

/// A target that moves as one rigid body in a simulation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct RigidBody {
    /// Globally unique record identity.
    pub id: RigidBodyId,
    /// The moving entity: a body, an occurrence, or a definition.
    pub target: InstanceTarget<PhysicsTarget>,
    /// Whether the simulation moves the body only by its animated placement.
    pub kinematic: bool,
    /// Whether the simulation includes the body.
    pub enabled: bool,
    /// Initial linear velocity in millimetres per second, in the
    /// coordinates that the target's placement maps into.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_linear_velocity"
    )]
    pub linear_velocity: Option<FiniteVector3>,
    /// Initial angular velocity in radians per second, in the coordinates
    /// that the target's placement maps into.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_angular_velocity"
    )]
    pub angular_velocity: Option<FiniteVector3>,
    /// Whether the body starts at rest until a contact or a force wakes it.
    pub starts_asleep: bool,
}

entity_schema!(RigidBody, RigidBody);

/// The shape a collider gives its target's geometry, or a primitive shape
/// stated in the target's coordinates in place of its geometry.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::Nodes)]
pub enum ColliderShape {
    /// The geometry itself.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Exact,
    /// The convex hull of the geometry.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    ConvexHull,
    /// A union of convex parts that approximates the geometry.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    ConvexDecomposition,
    /// The bounding box of the geometry.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    BoundingBox,
    /// The bounding sphere of the geometry.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    BoundingSphere,
    /// A mesh with fewer faces that approximates the geometry.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Simplified,
    /// An application-defined approximation.
    Native {
        /// Application-defined approximation name.
        name: String,
    },
    /// The points within `radius` of the segment from `start` to `end`.
    /// The two points are distinct.
    Capsule {
        /// One end of the axis segment, in millimetres.
        start: FinitePoint3,
        /// The other end of the axis segment, in millimetres.
        end: FinitePoint3,
        /// Radius in millimetres.
        radius: PositiveReal,
    },
    /// The points within `radius` of `center`.
    Sphere {
        /// Center in millimetres.
        center: FinitePoint3,
        /// Radius in millimetres.
        radius: PositiveReal,
    },
    /// A box with its center at the origin of `placement` and its edges
    /// along the axes of `placement`.
    Cuboid {
        /// Rigid placement of the box frame in the target's coordinates,
        /// with its translation in millimetres.
        placement: Transform,
        /// Edge lengths along the x, y, and z axes of the box frame, in
        /// millimetres.
        size: [PositiveReal; 3],
    },
}

impl ColliderShape {
    /// Whether the shape is a primitive stated in the target's coordinates,
    /// not a shape of the target's geometry.
    #[must_use]
    pub const fn is_primitive(&self) -> bool {
        matches!(
            self,
            Self::Capsule { .. } | Self::Sphere { .. } | Self::Cuboid { .. }
        )
    }
}

/// Geometry that a simulation uses for contact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct Collider {
    /// Globally unique record identity.
    pub id: ColliderId,
    /// The geometry: a body, or the bodies of an occurrence or a definition.
    /// For a primitive shape, the entity whose coordinates state the shape
    /// and that the shape moves with.
    pub target: InstanceTarget<PhysicsTarget>,
    /// The contact shape.
    pub shape: ColliderShape,
    /// Whether the simulation includes the collider.
    pub enabled: bool,
    /// The contact material.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_material"
    )]
    pub material: Option<PhysicalMaterialId>,
}

entity_schema!(Collider, Collider);

/// A tree of rigid bodies that the joints connect and that a simulation
/// solves as one system.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct Articulation {
    /// Globally unique record identity.
    pub id: ArticulationId,
    /// The root: a body in the tree, or an occurrence or a definition that
    /// holds the tree.
    pub root: InstanceTarget<PhysicsTarget>,
    /// The joint that holds the root to the world as a joint of the tree;
    /// `None` where the source states the root alone.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_joint"
    )]
    pub joint: Option<FeatureId>,
}

entity_schema!(Articulation, Articulation);

/// A simulated world: the gravity that acts on its rigid bodies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct PhysicsScene {
    /// Globally unique scene identity.
    pub id: PhysicsSceneId,
    /// Display name stored in the source.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<String>,
    /// The direction of gravity in model coordinates. Absent when the
    /// source states no direction: gravity then acts against the up axis.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_gravity_direction"
    )]
    pub gravity_direction: Option<UnitVector3>,
    /// The magnitude of gravity in millimetres per square second. Absent
    /// when the source states none: gravity is then standard gravity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_gravity_magnitude"
    )]
    pub gravity_magnitude: Option<NonNegativeReal>,
}

entity_schema!(PhysicsScene, PhysicsScene);

impl crate::nodes::Entity for PhysicsTarget {
    fn topology(&self) -> Option<(&str, &str)> {
        match self {
            Self::Body { body } => Some(("bodies", body.as_str())),
            Self::Occurrence { .. } | Self::Definition { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests;

cadmpeg_core::named_optional_field!(deserialize_data<T>, T, "data");
cadmpeg_core::named_optional_field!(deserialize_name, String, "name");
cadmpeg_core::named_optional_field!(deserialize_joint, FeatureId, "joint");
cadmpeg_core::named_optional_field!(deserialize_density, PositiveReal, "density");
cadmpeg_core::named_optional_field!(
    deserialize_static_friction,
    NonNegativeReal,
    "static_friction"
);
cadmpeg_core::named_optional_field!(
    deserialize_dynamic_friction,
    NonNegativeReal,
    "dynamic_friction"
);
cadmpeg_core::named_optional_field!(deserialize_restitution, NonNegativeReal, "restitution");
cadmpeg_core::named_optional_field!(deserialize_axes, Transform, "axes");
cadmpeg_core::named_optional_field!(deserialize_mass, PositiveReal, "mass");
cadmpeg_core::named_optional_field!(deserialize_center_of_mass, FinitePoint3, "center_of_mass");
cadmpeg_core::named_optional_field!(deserialize_inertia, PrincipalInertia, "inertia");
cadmpeg_core::named_optional_field!(deserialize_material, PhysicalMaterialId, "material");
cadmpeg_core::named_optional_field!(
    deserialize_linear_velocity,
    FiniteVector3,
    "linear_velocity"
);
cadmpeg_core::named_optional_field!(
    deserialize_angular_velocity,
    FiniteVector3,
    "angular_velocity"
);
cadmpeg_core::named_optional_field!(
    deserialize_gravity_direction,
    UnitVector3,
    "gravity_direction"
);
cadmpeg_core::named_optional_field!(
    deserialize_gravity_magnitude,
    NonNegativeReal,
    "gravity_magnitude"
);
