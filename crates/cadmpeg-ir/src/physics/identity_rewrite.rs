// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::{
    Articulation, Collider, ColliderShape, MassProperties, PhysicalMaterial, PhysicsScene,
    PhysicsTarget, PrincipalInertia, RigidBody,
};

rewrite_enum!(PhysicsTarget, []; {
    Body {body},
    Occurrence {occurrence},
    Definition {definition},
});
rewrite_record!(PhysicalMaterial, []; {id, name, density, static_friction, dynamic_friction, restitution});
rewrite_record!(PrincipalInertia, []; {moments, axes});
rewrite_record!(MassProperties, []; {id, target, mass, density, center_of_mass, inertia, material});
rewrite_record!(RigidBody, []; {id, target, kinematic, enabled, linear_velocity, angular_velocity, starts_asleep});
rewrite_record!(Articulation, []; {id, root});
rewrite_scalar!(ColliderShape);
rewrite_record!(Collider, []; {id, target, shape, enabled, material});
rewrite_record!(PhysicsScene, []; {id, name, gravity_direction, gravity_magnitude});

one_zero_enum!(ColliderShape; {
    Exact,
    ConvexHull,
    ConvexDecomposition,
    BoundingBox,
    BoundingSphere,
    Simplified,
    Native {name},
    Capsule {start, end, radius},
    Sphere {center, radius},
    Cuboid {placement, size},
});
